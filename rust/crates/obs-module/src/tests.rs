use super::*;
use obs_source::{SourceImpl, SourceKind, flags};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

struct Tree(PathBuf);

impl Tree {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("obs-module-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    fn path(&self) -> String {
        self.0.to_string_lossy().replace('\\', "/")
    }

    fn file(&self, rel: &str, content: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Texte;

impl SourceType for Texte {
    fn id(&self) -> &str {
        "texte_rs"
    }
    fn version(&self) -> u32 {
        2
    }
    fn kind(&self) -> SourceKind {
        SourceKind::Input
    }
    fn output_flags(&self) -> u32 {
        flags::VIDEO
    }
    fn display_name(&self) -> String {
        "Texte".into()
    }
    fn create(&self, _: &Data) -> Option<Box<dyn SourceImpl>> {
        None
    }
}

type Journal = Arc<Mutex<Vec<String>>>;

struct Essai {
    nom: &'static str,
    journal: Journal,
    reussit: bool,
    version: u32,
}

impl Module for Essai {
    fn load(&mut self, ctx: &mut ModuleContext<'_>) -> bool {
        ctx.use_default_locale("en-US", "fr-FR");
        let titre = ctx.text("Titre").to_owned();
        let absent = ctx.text("Absente").to_owned();
        self.journal.lock().unwrap().push(format!("load {} {titre} {absent}", self.nom));
        if self.nom == "alpha" {
            ctx.register_source(Texte).unwrap();
        }
        self.reussit
    }
    fn post_load(&mut self, _: &mut ModuleContext<'_>) {
        self.journal.lock().unwrap().push(format!("post {}", self.nom));
    }
    fn unload(&mut self) {
        self.journal.lock().unwrap().push(format!("unload {}", self.nom));
    }
    fn name(&self) -> Option<&str> {
        Some(self.nom)
    }
    fn api_version(&self) -> u32 {
        self.version
    }
}

fn essai(m: &mut ModuleManager, nom: &'static str, journal: &Journal, reussit: bool, version: u32) {
    let journal = journal.clone();
    m.add_builtin(nom, move || Box::new(Essai { nom, journal: journal.clone(), reussit, version }));
}

#[test]
fn decisions_de_chargement() {
    let t = Tree::new("decisions");
    for n in ["alpha", "beta", "gamma", "delta", "natif", "rate", "futur", "base"] {
        t.file(&format!("bin/{n}{MODULE_EXTENSION}"), "");
    }
    t.file("data/alpha/locale/en-US.ini", "Titre=\"Title\"\nAutre=\"Other\"\n");
    t.file("data/alpha/locale/fr-FR.ini", "Titre=\"Titre FR\"\n");
    t.file(
        "data/alpha/manifest.json",
        r#"{"display_name":"Alpha affiché","id":"a.b","version":"1.2","urls":{"website":"https://exemple.invalid"},"has_icon":true}"#,
    );

    let obs = Obs::new();
    let journal: Journal = Arc::default();
    let mut m = ModuleManager::new();
    m.set_check_binaries(false);
    m.set_config_path("C:/cfg/plugin_config/");
    m.set_core_modules(&["base"]);
    m.add_disabled_module("gamma");
    for n in ["alpha", "beta", "gamma", "base"] {
        essai(&mut m, n, &journal, true, LIBOBS_API_VER_TEST);
    }
    essai(&mut m, "rate", &journal, false, LIBOBS_API_VER_TEST);
    essai(&mut m, "futur", &journal, true, obs_source::LIBOBS_API_VER + 0x0001_0000);

    let root = t.path();
    let path = ModulePath {
        bin: format!("{root}/bin"),
        data: format!("{root}/data/%module%"),
        kind: ModuleType::LegacyPlugin,
    };
    let report = m.load_path(&obs, &path);
    let get = |n: &str| report.modules.iter().find(|(x, _)| x == n).map(|(_, o)| o.clone()).unwrap();
    assert_eq!(get("alpha"), Outcome::Loaded);
    assert_eq!(get("beta"), Outcome::Loaded);
    assert_eq!(get("gamma"), Outcome::Skipped(Skip::Disabled));
    assert_eq!(get("base"), Outcome::Skipped(Skip::LegacyCoreModule));
    assert_eq!(get("natif"), Outcome::NotLoaded(LoadState::FailedToOpen));
    assert_eq!(get("rate"), Outcome::NotLoaded(LoadState::FailedToInitialize));
    assert_eq!(get("futur"), Outcome::NotLoaded(LoadState::FailedToOpen));
    let mut failed = report.failed.clone();
    failed.sort();
    assert_eq!(failed, ["delta", "futur", "natif"]);
    assert_eq!(m.disabled_module("natif").unwrap().failure, Some(OpenFailure::NativeUnsupported));
    assert_eq!(m.disabled_module("futur").unwrap().failure, Some(OpenFailure::IncompatibleVersion));
    assert_eq!(m.disabled_module("rate").unwrap().kind, Some(ModuleType::LegacyPlugin));
    assert_eq!(m.disabled_module("gamma").unwrap().state, Some(LoadState::Disabled));
    assert!(!m.allow_disable("base") && m.allow_disable("alpha"));

    // Traductions : la langue demandée par-dessus la langue par défaut.
    let alpha = m.module("alpha").unwrap();
    assert!(journal.lock().unwrap().contains(&"load alpha Titre FR Absente".to_owned()));
    assert_eq!(alpha.locale.as_ref().unwrap().get("Autre"), Some("Other"));
    assert!(journal.lock().unwrap().contains(&"load beta Titre Absente".to_owned()));

    // Métadonnées et chemins.
    let md = alpha.metadata.as_ref().unwrap();
    assert_eq!((md.display_name.as_str(), md.id.as_str(), md.version.as_str()), ("Alpha affiché", "a.b", "1.2"));
    assert_eq!(md.website_url, "https://exemple.invalid");
    assert!(md.has_icon && !md.has_banner);
    assert_eq!(alpha.display_name(), Some("Alpha affiché"));
    assert_eq!(m.module("beta").unwrap().display_name(), Some("beta"));
    assert_eq!(alpha.sources, ["texte_rs_v2"]);
    assert!(obs.registry().find("texte_rs_v2").is_some());
    assert_eq!(m.config_path("alpha", "x.json").unwrap(), "C:/cfg/plugin_config/alpha/x.json");
    assert_eq!(alpha.find_file("locale/fr-FR.ini"), Some(format!("{root}/data/alpha/locale/fr-FR.ini")));
    assert_eq!(alpha.find_file("absent.txt"), None);
    assert_eq!(alpha.kind, Some(ModuleType::LegacyPlugin));

    // Déjà chargé : un second chemin du même module est ignoré.
    let again = m.load_path(&obs, &ModulePath { kind: ModuleType::Plugin, ..path.clone() });
    assert!(again.modules.iter().any(|(n, o)| n == "alpha" && *o == Outcome::Skipped(Skip::AlreadyLoaded)));
    // Un module de base n'est écarté que s'il vient d'un ancien chemin.
    assert!(again.modules.contains(&("base".into(), Outcome::Loaded)));

    m.post_load(&obs);
    drop(m);
    let j = journal.lock().unwrap();
    let posts: Vec<_> = j.iter().filter(|l| l.starts_with("post")).collect();
    assert_eq!(posts, ["post alpha", "post beta", "post base"].map(String::from).iter().collect::<Vec<_>>());
    let unloads: Vec<_> = j.iter().filter(|l| l.starts_with("unload")).cloned().collect();
    assert_eq!(unloads, ["unload base", "unload beta", "unload alpha"]);
}

const LIBOBS_API_VER_TEST: u32 = obs_source::LIBOBS_API_VER;

#[test]
fn liste_sure() {
    let t = Tree::new("sure");
    t.file(&format!("bin/a{MODULE_EXTENSION}"), "");
    t.file(&format!("bin/b{MODULE_EXTENSION}"), "");
    let obs = Obs::new();
    let journal: Journal = Arc::default();
    let mut m = ModuleManager::new();
    m.set_check_binaries(false);
    m.add_safe_module("a");
    essai(&mut m, "a", &journal, true, LIBOBS_API_VER_TEST);
    essai(&mut m, "b", &journal, true, LIBOBS_API_VER_TEST);
    let root = t.path();
    let r = m.load_path(
        &obs,
        &ModulePath { bin: format!("{root}/bin"), data: format!("{root}/d/%module%"), kind: ModuleType::Plugin },
    );
    assert!(r.modules.contains(&("b".into(), Outcome::Skipped(Skip::NotOnSafeList))));
    assert!(m.module("a").is_some() && m.module("b").is_none());
    assert_eq!(m.disabled_module("b").unwrap().state, Some(LoadState::DisabledSafe));
    assert!(m.module("a").unwrap().metadata.is_none());
}

#[test]
fn binaires_non_plugins() {
    let t = Tree::new("pe");
    t.file(&format!("bin/vide{MODULE_EXTENSION}"), "");
    t.file(&format!("bin/texte{MODULE_EXTENSION}"), "pas un exécutable");
    let obs = Obs::new();
    let mut m = ModuleManager::new();
    m.set_check_binaries(true);
    let root = t.path();
    let r = m.load_path(
        &obs,
        &ModulePath { bin: format!("{root}/bin"), data: format!("{root}/d/%module%"), kind: ModuleType::Plugin },
    );
    assert_eq!(r.modules.len(), 2);
    assert!(r.modules.iter().all(|(_, o)| *o == Outcome::Skipped(Skip::NotAPlugin)));
    assert!(r.failed.is_empty());
}
