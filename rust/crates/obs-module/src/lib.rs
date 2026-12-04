//! Modules d'OBS (`obs-module.c`).
//!
//! Le C charge des bibliothèques natives (`.dll`) et appelle leurs fonctions
//! exportées. Ici les modules sont des types Rust ([`Module`]) inscrits
//! auprès du [`ModuleManager`] ; la découverte sur le disque, les listes
//! sûre et désactivée, les métadonnées (`manifest.json`), les traductions
//! (`locale/*.ini`) et l'ordre des décisions de `load_all_callback` sont
//! ceux du C.
//!
//! Un plugin natif trouvé sur le disque sans module Rust du même nom est
//! enregistré comme « impossible à ouvrir » ([`LoadState::FailedToOpen`],
//! [`OpenFailure::NativeUnsupported`]) : il n'est jamais exécuté.

pub mod find;
pub mod pe;

pub use find::{FoundModule, MODULE_EXTENSION, ModulePath, ModuleType, find_modules_in_path, make_data_directory};
pub use pe::{is_obs_plugin, is_obs_plugin_bytes};

use obs_data::Data;
use obs_source::{Obs, RegisterError, SourceType};
use obs_util::text_lookup::TextLookup;
use std::collections::HashMap;

/// État d'un module (`enum obs_module_load_state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LoadState {
    Invalid,
    Enabled,
    Missing,
    Disabled,
    DisabledSafe,
    FailedToOpen,
    FailedToInitialize,
}

/// Pourquoi un module n'a pas pu être ouvert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenFailure {
    /// Plugin natif sans équivalent Rust : il n'est pas exécuté.
    NativeUnsupported,
    /// Compilé pour une version de libobs plus récente
    /// (`MODULE_INCOMPATIBLE_VER`).
    IncompatibleVersion,
}

/// `manifest.json` du dossier de données (`struct obs_module_metadata`).
/// Un fichier illisible donne des champs vides, comme en C.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleMetadata {
    pub display_name: String,
    pub id: String,
    pub version: String,
    pub os_arch: String,
    pub name: String,
    pub description: String,
    pub long_description: String,
    pub repository_url: String,
    pub website_url: String,
    pub support_url: String,
    pub has_banner: bool,
    pub has_icon: bool,
}

/// `path` + `/` (si `path` n'est pas vide et n'en finit pas déjà) + `file`.
fn join(path: &str, file: &str) -> String {
    let mut out = path.to_owned();
    if !out.is_empty() && !out.ends_with('/') && !file.is_empty() {
        out.push('/');
    }
    out.push_str(file);
    out
}

impl ModuleMetadata {
    /// `obs_module_load_metadata` : `None` sans `manifest.json`.
    pub fn load(data_path: &str) -> Option<Self> {
        let mut path = data_path.to_owned();
        if !path.is_empty() && !path.ends_with('/') {
            path.push('/');
        }
        path.push_str("manifest.json");
        if !find::file_exists(&path) {
            return None;
        }
        let d = Data::from_json_file(&path).unwrap_or_default();
        let s = |d: &Data, k: &str| d.get_string(k).to_owned();
        let urls = d.get_obj("urls").cloned().unwrap_or_default();
        Some(Self {
            display_name: s(&d, "display_name"),
            id: s(&d, "id"),
            version: s(&d, "version"),
            os_arch: s(&d, "os_arch"),
            name: s(&d, "name"),
            description: s(&d, "description"),
            long_description: s(&d, "long_description"),
            repository_url: s(&urls, "repository"),
            website_url: s(&urls, "website"),
            support_url: s(&urls, "support"),
            has_banner: d.get_bool("has_banner"),
            has_icon: d.get_bool("has_icon"),
        })
    }
}

/// Un module Rust : l'équivalent des fonctions qu'exporte un plugin
/// (`obs_module_load`, `obs_module_post_load`, `obs_module_unload`…).
pub trait Module: Send + 'static {
    /// `obs_module_load` : `false` si l'initialisation échoue.
    fn load(&mut self, ctx: &mut ModuleContext<'_>) -> bool;
    /// `obs_module_post_load` : appelé quand tous les modules sont chargés.
    fn post_load(&mut self, _ctx: &mut ModuleContext<'_>) {}
    /// `obs_module_unload`
    fn unload(&mut self) {}
    /// `obs_module_name`
    fn name(&self) -> Option<&str> {
        None
    }
    /// `obs_module_description`
    fn description(&self) -> Option<&str> {
        None
    }
    /// `obs_module_author`
    fn author(&self) -> Option<&str> {
        None
    }
    /// `obs_module_ver` : la version de libobs visée.
    fn api_version(&self) -> u32 {
        obs_source::LIBOBS_API_VER
    }
}

/// Ce qu'un module voit de lui-même et d'OBS pendant `load`.
pub struct ModuleContext<'a> {
    obs: &'a Obs,
    record: &'a mut ModuleRecord,
    config_root: &'a str,
}

impl ModuleContext<'_> {
    pub fn obs(&self) -> &Obs {
        self.obs
    }

    /// `obs_register_source` depuis ce module (`obs_module_add_source`).
    pub fn register_source(&mut self, info: impl SourceType) -> Result<(), RegisterError> {
        let id = match info.version() {
            0 => info.id().to_owned(),
            v => format!("{}_v{v}", info.id()),
        };
        self.obs.register_source(info)?;
        self.record.sources.push(id);
        Ok(())
    }

    /// `obs_module_text` : la traduction, sinon la clé elle-même.
    pub fn text<'k>(&'k self, key: &'k str) -> &'k str {
        self.record.locale.as_ref().and_then(|l| l.get(key)).unwrap_or(key)
    }

    /// `obs_module_get_string`
    pub fn get_string(&self, key: &str) -> Option<&str> {
        self.record.locale.as_ref().and_then(|l| l.get(key))
    }

    /// `OBS_MODULE_USE_DEFAULT_LOCALE` : charge `locale/<défaut>.ini` puis la
    /// langue demandée par-dessus.
    pub fn use_default_locale(&mut self, default_locale: &str, locale: &str) {
        self.record.locale = self.record.load_locale(default_locale, locale);
    }

    /// `obs_module_file`
    pub fn find_file(&self, file: &str) -> Option<String> {
        self.record.find_file(file)
    }

    /// `obs_module_config_path`
    pub fn config_path(&self, file: &str) -> String {
        self.record.config_path(self.config_root, file)
    }

    pub fn record(&self) -> &ModuleRecord {
        self.record
    }
}

/// Un module connu du gestionnaire, chargé ou non (`struct obs_module`).
#[derive(Debug, Default)]
pub struct ModuleRecord {
    /// Nom du fichier (`file`).
    pub file: String,
    /// Nom du module (`mod_name`) : le fichier sans son extension.
    pub name: String,
    pub bin_path: String,
    pub data_path: String,
    pub kind: Option<ModuleType>,
    pub state: Option<LoadState>,
    pub failure: Option<OpenFailure>,
    pub metadata: Option<ModuleMetadata>,
    /// Identifiants des types de sources enregistrés par le module.
    pub sources: Vec<String>,
    pub locale: Option<TextLookup>,
    display_name: Option<String>,
    description: Option<String>,
    author: Option<String>,
}

impl ModuleRecord {
    fn new(bin_path: &str, data_path: &str, state: LoadState) -> Self {
        let file = bin_path.rsplit_once('/').map_or(bin_path, |(_, f)| f).to_owned();
        // `get_module_name` retire la longueur de l'extension sans la vérifier.
        let cut = file.len().saturating_sub(MODULE_EXTENSION.len());
        let name = file.get(..cut).unwrap_or_default().to_owned();
        let metadata = ModuleMetadata::load(data_path);
        Self {
            file,
            name,
            bin_path: bin_path.to_owned(),
            data_path: data_path.to_owned(),
            state: Some(state),
            metadata,
            ..Self::default()
        }
    }

    /// `obs_get_module_name` : le nom du manifeste, sinon celui du module.
    pub fn display_name(&self) -> Option<&str> {
        match &self.metadata {
            Some(m) => Some(m.display_name.as_str()),
            None => self.display_name.as_deref(),
        }
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn author(&self) -> Option<&str> {
        self.author.as_deref()
    }

    /// `obs_find_module_file` : `None` si le fichier n'existe pas.
    pub fn find_file(&self, file: &str) -> Option<String> {
        let out = join(&self.data_path, file);
        find::file_exists(&out).then_some(out)
    }

    /// `obs_module_get_config_path`
    pub fn config_path(&self, root: &str, file: &str) -> String {
        let mut out = root.to_owned();
        if !out.is_empty() && !out.ends_with('/') {
            out.push('/');
        }
        format!("{out}{}/{file}", self.name)
    }

    /// `obs_module_load_locale`
    pub fn load_locale(&self, default_locale: &str, locale: &str) -> Option<TextLookup> {
        let file = self.find_file(&format!("locale/{default_locale}.ini"));
        let Some(mut lookup) = file.and_then(TextLookup::from_file) else {
            log::warn!("Failed to load '{default_locale}' text for module: '{}'", self.file);
            return None;
        };
        if locale.eq_ignore_ascii_case(default_locale) {
            return Some(lookup);
        }
        let file = self.find_file(&format!("/locale/{locale}.ini"));
        if !file.is_some_and(|f| lookup.add_file(f)) {
            log::warn!("Failed to load '{locale}' text for module: '{}'", self.file);
        }
        Some(lookup)
    }
}

/// Pourquoi `load_all_callback` a ignoré un module trouvé.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// Le binaire n'exporte pas `obs_module_load`.
    NotAPlugin,
    /// Absent de la liste sûre (le module est gardé comme désactivé).
    NotOnSafeList,
    /// Dans la liste désactivée (le module est gardé comme désactivé).
    Disabled,
    /// Ancien module de base laissé dans `obs-plugins`.
    LegacyCoreModule,
    /// Un module du même nom est déjà chargé.
    AlreadyLoaded,
}

/// Ce qu'est devenu un module trouvé.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Loaded,
    Skipped(Skip),
    /// Gardé dans la liste des modules désactivés avec cet état.
    NotLoaded(LoadState),
}

/// Résultat d'un chargement (`struct fail_info`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadReport {
    /// (nom, décision), dans l'ordre de découverte.
    pub modules: Vec<(String, Outcome)>,
    /// Modules en échec (`fail_modules`) : impossibles à ouvrir ou de
    /// version incompatible.
    pub failed: Vec<String>,
}

type Factory = Box<dyn Fn() -> Box<dyn Module> + Send + Sync>;

struct Loaded {
    record: ModuleRecord,
    module: Box<dyn Module>,
}

/// Les modules d'OBS (champs `first_module`, `safe_modules`… d'`obs_core`).
pub struct ModuleManager {
    builtins: HashMap<String, Factory>,
    loaded: Vec<Loaded>,
    disabled: Vec<ModuleRecord>,
    paths: Vec<ModulePath>,
    safe_modules: Vec<String>,
    disabled_modules: Vec<String>,
    core_modules: Vec<String>,
    config_root: String,
    locale: String,
    check_binaries: bool,
}

impl ModuleManager {
    /// Gestionnaire vide. Par défaut les binaires trouvés sont vérifiés
    /// comme le fait le C (`get_plugin_info` sous Windows).
    pub fn new() -> Self {
        Self {
            builtins: HashMap::new(),
            loaded: Vec::new(),
            disabled: Vec::new(),
            paths: Vec::new(),
            safe_modules: Vec::new(),
            disabled_modules: Vec::new(),
            core_modules: Vec::new(),
            config_root: String::new(),
            locale: "en-US".into(),
            check_binaries: cfg!(windows),
        }
    }

    /// Désactive la vérification des exports (`get_plugin_info` n'existe
    /// que sous Windows en C).
    pub fn set_check_binaries(&mut self, check: bool) {
        self.check_binaries = check;
    }

    /// Inscrit un module Rust sous le nom d'un module OBS (nom de fichier
    /// sans extension, ex. `obs-text`).
    pub fn add_builtin(&mut self, name: &str, factory: impl Fn() -> Box<dyn Module> + Send + Sync + 'static) {
        self.builtins.insert(name.to_owned(), Box::new(factory));
    }

    /// `obs_add_module_path`
    pub fn add_path(&mut self, bin: &str, data: &str, kind: ModuleType) {
        self.paths.push(ModulePath { bin: bin.to_owned(), data: data.to_owned(), kind });
    }

    pub fn paths(&self) -> &[ModulePath] {
        &self.paths
    }

    /// `obs_add_safe_module` : si la liste n'est pas vide, seuls ses modules
    /// sont chargés.
    pub fn add_safe_module(&mut self, name: &str) {
        self.safe_modules.push(name.to_owned());
    }

    /// `obs_add_disabled_module`
    pub fn add_disabled_module(&mut self, name: &str) {
        self.disabled_modules.push(name.to_owned());
    }

    /// La liste des modules de base (`obs_core_modules`, générée par CMake).
    pub fn set_core_modules<S: AsRef<str>>(&mut self, names: &[S]) {
        self.core_modules = names.iter().map(|s| s.as_ref().to_owned()).collect();
    }

    pub fn is_core_module(&self, name: &str) -> bool {
        self.core_modules.iter().any(|m| m == name)
    }

    /// `obs_get_module_allow_disable`
    pub fn allow_disable(&self, name: &str) -> bool {
        !self.is_core_module(name)
    }

    /// Dossier des réglages des modules (`module_config_path`).
    pub fn set_config_path(&mut self, path: &str) {
        self.config_root = path.to_owned();
    }

    /// Langue passée aux modules (`obs->locale`).
    pub fn set_locale(&mut self, locale: &str) {
        self.locale = locale.to_owned();
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    fn is_safe(&self, name: &str) -> bool {
        self.safe_modules.is_empty() || self.safe_modules.iter().any(|m| m == name)
    }

    fn is_disabled(&self, name: &str) -> bool {
        self.disabled_modules.iter().any(|m| m == name)
    }

    /// `obs_get_module`
    pub fn module(&self, name: &str) -> Option<&ModuleRecord> {
        self.loaded.iter().map(|l| &l.record).find(|r| r.name == name)
    }

    /// `obs_get_disabled_module` : le plus récent d'abord, comme la liste
    /// chaînée du C.
    pub fn disabled_module(&self, name: &str) -> Option<&ModuleRecord> {
        self.disabled.iter().rev().find(|r| r.name == name)
    }

    /// Modules chargés, dans l'ordre de chargement.
    pub fn modules(&self) -> impl Iterator<Item = &ModuleRecord> {
        self.loaded.iter().map(|l| &l.record)
    }

    /// Modules gardés sans être chargés, dans l'ordre où ils ont été vus.
    pub fn disabled_modules(&self) -> impl Iterator<Item = &ModuleRecord> {
        self.disabled.iter()
    }

    fn add_disabled(&mut self, info: &FoundModule, state: LoadState, failure: Option<OpenFailure>) {
        let mut r = ModuleRecord::new(&info.bin_path, &info.data_path, state);
        r.failure = failure;
        if state == LoadState::FailedToInitialize {
            r.kind = Some(info.kind);
        }
        self.disabled.push(r);
    }

    /// `load_all_callback` pour un module trouvé.
    pub fn load_found(&mut self, obs: &Obs, info: &FoundModule, report: &mut LoadReport) -> Outcome {
        let outcome = self.decide_and_load(obs, info, report);
        report.modules.push((info.name.clone(), outcome.clone()));
        outcome
    }

    fn decide_and_load(&mut self, obs: &Obs, info: &FoundModule, report: &mut LoadReport) -> Outcome {
        let builtin = self.builtins.contains_key(&info.name);
        if self.check_binaries && !builtin && !is_obs_plugin(&info.bin_path) {
            log::warn!("Skipping module '{}', not an OBS plugin", info.bin_path);
            return Outcome::Skipped(Skip::NotAPlugin);
        }
        if !self.is_safe(&info.name) {
            self.add_disabled(info, LoadState::DisabledSafe, None);
            log::warn!("Skipping module '{}', not on safe list", info.name);
            return Outcome::Skipped(Skip::NotOnSafeList);
        }
        if info.kind != ModuleType::Core && self.is_disabled(&info.name) {
            self.add_disabled(info, LoadState::Disabled, None);
            log::warn!("Skipping module '{}', is disabled", info.name);
            return Outcome::Skipped(Skip::Disabled);
        }
        if info.kind == ModuleType::LegacyPlugin && self.is_core_module(&info.name) {
            log::warn!("Skipping module '{}', is a legacy core module", info.name);
            return Outcome::Skipped(Skip::LegacyCoreModule);
        }
        if info.kind != ModuleType::Core && self.module(&info.name).is_some() {
            log::warn!("Skipping plugin '{}' at '{}', already loaded", info.name, info.bin_path);
            return Outcome::Skipped(Skip::AlreadyLoaded);
        }

        // `obs_open_module`
        let Some(factory) = self.builtins.get(&info.name) else {
            log::warn!("Module '{}' not loaded (native plugin)", info.bin_path);
            self.add_disabled(info, LoadState::FailedToOpen, Some(OpenFailure::NativeUnsupported));
            report.failed.push(info.name.clone());
            return Outcome::NotLoaded(LoadState::FailedToOpen);
        };
        let mut module = factory();
        let ver = module.api_version() & 0xFFFF_0000;
        if ver > obs_source::LIBOBS_API_VER {
            log::warn!(
                "Module '{}' compiled with newer libobs {}.{}",
                info.bin_path,
                (ver >> 24) & 0xFF,
                (ver >> 16) & 0xFF
            );
            self.add_disabled(info, LoadState::FailedToOpen, Some(OpenFailure::IncompatibleVersion));
            report.failed.push(info.name.clone());
            return Outcome::NotLoaded(LoadState::FailedToOpen);
        }
        let mut record = ModuleRecord::new(&info.bin_path, &info.data_path, LoadState::Enabled);
        record.display_name = module.name().map(str::to_owned);
        record.description = module.description().map(str::to_owned);
        record.author = module.author().map(str::to_owned);

        // `obs_init_module`
        let ok = module.load(&mut ModuleContext { obs, record: &mut record, config_root: &self.config_root });
        if !ok {
            // `free_module` n'appelle `unload` que pour un module chargé.
            log::warn!("Failed to initialize module '{}'", record.file);
            self.add_disabled(info, LoadState::FailedToInitialize, None);
            return Outcome::NotLoaded(LoadState::FailedToInitialize);
        }
        record.kind = Some(info.kind);
        self.loaded.push(Loaded { record, module });
        Outcome::Loaded
    }

    /// `obs_load_plugins` : charge tous les modules d'un chemin.
    pub fn load_path(&mut self, obs: &Obs, path: &ModulePath) -> LoadReport {
        let mut report = LoadReport::default();
        for info in find_modules_in_path(path) {
            self.load_found(obs, &info, &mut report);
        }
        report
    }

    /// Charge les modules de tous les chemins ajoutés, dans leur ordre.
    pub fn load_all(&mut self, obs: &Obs) -> LoadReport {
        let paths = self.paths.clone();
        let mut report = LoadReport::default();
        for p in &paths {
            for info in find_modules_in_path(p) {
                self.load_found(obs, &info, &mut report);
            }
        }
        report
    }

    /// Charge un module Rust sans passer par le disque.
    pub fn load_builtin(&mut self, obs: &Obs, name: &str, data_path: &str, kind: ModuleType) -> Outcome {
        let info = FoundModule {
            name: name.to_owned(),
            bin_path: format!("{name}{MODULE_EXTENSION}"),
            data_path: data_path.to_owned(),
            kind,
        };
        let mut report = LoadReport::default();
        self.load_found(obs, &info, &mut report)
    }

    /// `obs_post_load_modules`
    pub fn post_load(&mut self, obs: &Obs) {
        let root = self.config_root.clone();
        for l in &mut self.loaded {
            l.module.post_load(&mut ModuleContext { obs, record: &mut l.record, config_root: &root });
        }
    }

    /// `obs_module_get_config_path` pour un module chargé.
    pub fn config_path(&self, name: &str, file: &str) -> Option<String> {
        self.module(name).map(|r| r.config_path(&self.config_root, file))
    }
}

impl Default for ModuleManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ModuleManager {
    /// `free_module` : les modules sont déchargés du plus récent au plus
    /// ancien, comme la liste chaînée du C.
    fn drop(&mut self) {
        for l in self.loaded.iter_mut().rev() {
            l.module.unload();
        }
    }
}

#[cfg(test)]
mod tests;
