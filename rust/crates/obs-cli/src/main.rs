//! `obs-rs` : outil en ligne de commande du moteur Rust.
//!
//! ```text
//! obs-rs scenes <collection.json>      arbre des scènes et de leurs éléments
//! obs-rs ini <fichier.ini> [section]   sections et clés d'un fichier .ini
//! obs-rs verify <fichier>...           relecture + réécriture identiques ?
//! obs-rs diff <a.json> <b.json>        différences entre deux documents
//! obs-rs modules [dossier d'OBS]       modules trouvés sur le disque
//! ```
//!
//! `verify` et `diff` n'affichent jamais les valeurs, seulement les chemins :
//! on peut les lancer sur des fichiers qui contiennent des clés de stream.

use obs_config::{Config, OpenType};
use obs_data::{Data, DataType, Item, Slot, Value};
use obs_scene::{SceneCollection, Source};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
obs-rs — moteur OBS en Rust

utilisation :
  obs-rs scenes <collection.json>      arbre des scènes et de leurs éléments
  obs-rs ini <fichier.ini> [section]   sections et clés d'un fichier .ini
  obs-rs verify <fichier>...           vérifie que relire puis réécrire donne le même fichier
  obs-rs diff <a.json> <b.json>        chemins qui diffèrent entre deux documents
  obs-rs modules [dossier d'OBS]       modules trouvés comme le ferait OBS (plugins, données, traductions)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("scenes") if args.len() == 2 => cmd_scenes(&args[1]),
        Some("ini") if (2..=3).contains(&args.len()) => cmd_ini(&args[1], args.get(2).map(String::as_str)),
        Some("verify") if args.len() >= 2 => cmd_verify(&args[1..]),
        Some("diff") if args.len() == 3 => cmd_diff(&args[1], &args[2]),
        Some("modules") if args.len() <= 2 => cmd_modules(args.get(1).map(String::as_str)),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("erreur : {e}");
            ExitCode::FAILURE
        }
    }
}

type Res = Result<bool, Box<dyn std::error::Error>>;

// ------------------------------------------------------------------ modules

/// Les chemins que l'interface d'OBS ajoute sous Windows : l'ancien dossier
/// `obs-plugins/64bit` de l'installation, puis `%ProgramData%`.
fn module_paths(install: &str) -> Vec<obs_module::ModulePath> {
    use obs_module::{ModulePath, ModuleType};
    let install = install.replace('\\', "/").trim_end_matches('/').to_owned();
    let mut paths = vec![ModulePath {
        bin: format!("{install}/obs-plugins/64bit"),
        data: format!("{install}/data/obs-plugins/%module%"),
        kind: ModuleType::LegacyPlugin,
    }];
    if let Ok(pd) = std::env::var("ProgramData") {
        let pd = pd.replace('\\', "/");
        paths.push(ModulePath {
            bin: format!("{pd}/obs-studio/plugins/%module%/bin/64bit"),
            data: format!("{pd}/obs-studio/plugins/%module%/data"),
            kind: ModuleType::Plugin,
        });
    }
    paths
}

fn cmd_modules(install: Option<&str>) -> Res {
    use obs_module::{ModuleMetadata, ModuleType, find_modules_in_path, is_obs_plugin};
    let install = install.unwrap_or("C:/Program Files/obs-studio");
    let mut total = 0;
    for path in module_paths(install) {
        let found = find_modules_in_path(&path);
        let kind = match path.kind {
            ModuleType::LegacyPlugin => "ancien emplacement",
            ModuleType::Plugin => "plugins tiers",
            ModuleType::Core => "modules de base",
            ModuleType::Undefined => "autre",
        };
        println!("{} — {kind} : {} module(s)", path.bin, found.len());
        for m in &found {
            let plugin = if is_obs_plugin(&m.bin_path) { "plugin" } else { "pas un plugin" };
            let locales = std::fs::read_dir(format!("{}/locale", m.data_path)).map_or(0, |rd| rd.count());
            let manifest = ModuleMetadata::load(&m.data_path)
                .map(|md| format!(", manifeste « {} »", md.display_name))
                .unwrap_or_default();
            let data = if Path::new(&m.data_path).is_dir() { "données" } else { "sans données" };
            println!("  {:<32} {plugin}, {data}, {locales} langue(s){manifest}", m.name);
        }
        total += found.len();
    }
    println!("{total} module(s) au total. Les plugins natifs (C/C++) ne sont pas exécutés par le moteur Rust.");
    Ok(true)
}

// ------------------------------------------------------------------ scenes

fn cmd_scenes(path: &str) -> Res {
    let collection = SceneCollection::load(path)?;
    let base = collection.base_canvas();
    let sources = collection.sources();
    let scenes = collection.scenes();

    println!("Collection « {} » — canevas {}×{}", collection.name(), base.width, base.height);
    println!(
        "{} sources, {} scènes, {} groupes — scène active : « {} », transition : « {} » ({} ms)",
        sources.len(),
        scenes.iter().filter(|(s, _)| s.is_scene()).count(),
        scenes.iter().filter(|(s, _)| s.is_group()).count(),
        collection.current_program_scene(),
        collection.current_transition(),
        collection.transition_duration()
    );

    let by_uuid = |uuid: &str| sources.iter().find(|s| s.uuid == uuid);
    for name in collection.scene_order() {
        let Some((_, scene)) = scenes.iter().find(|(s, _)| s.name == name) else { continue };
        let canvas = scene.canvas(base);
        println!("\n▸ {name} ({} éléments)", scene.items.len());
        // Le haut de la liste d'OBS est le dernier élément dessiné.
        for item in scene.items.iter().rev() {
            let kind = by_uuid(&item.source_uuid).map_or("?", |s: &Source| s.id.as_str());
            let pos = item.absolute_pos(canvas);
            let scale = item.canvas_scale(canvas);
            let mut flags = Vec::new();
            if !item.visible {
                flags.push("masqué".to_owned());
            }
            if item.locked {
                flags.push("verrouillé".to_owned());
            }
            if item.rot != 0.0 {
                flags.push(format!("rotation {}°", item.rot));
            }
            if !item.crop.is_empty() {
                let c = item.crop;
                flags.push(format!("rognage {}/{}/{}/{}", c.left, c.top, c.right, c.bottom));
            }
            if item.bounds_type != obs_scene::BoundsType::None {
                let b = item.absolute_bounds(canvas);
                flags.push(format!("cadre {:?} {}×{}", item.bounds_type, b.x, b.y));
            }
            println!(
                "   {:<28} {:<22} pos ({}, {}) échelle {:.3}×{:.3} ancre {}{}",
                item.name,
                kind,
                pos.x,
                pos.y,
                scale.x,
                scale.y,
                item.align.label(),
                if flags.is_empty() { String::new() } else { format!(" — {}", flags.join(", ")) }
            );
        }
    }

    let audio: Vec<&Source> = sources.iter().filter(|s| !s.is_scene() && !s.is_group()).collect();
    println!("\nSources ({}) :", audio.len());
    for s in audio {
        let filters = if s.filters.is_empty() {
            String::new()
        } else {
            format!(" — filtres : {}", s.filters.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", "))
        };
        println!(
            "   {:<28} {:<22} volume {:.0} %{}{}",
            s.name,
            s.versioned_id,
            s.volume * 100.0,
            if s.muted { " (muet)" } else { "" },
            filters
        );
    }
    Ok(true)
}

// --------------------------------------------------------------------- ini

fn cmd_ini(path: &str, section: Option<&str>) -> Res {
    let config = Config::open(path, OpenType::Existing)?;
    for name in config.section_names() {
        if section.is_some_and(|s| s != name) {
            continue;
        }
        println!("[{name}]");
        for (k, v) in config.section_items(name) {
            println!("{k}={v}");
        }
        println!();
    }
    Ok(true)
}

// ------------------------------------------------------------------ verify

fn cmd_verify(paths: &[String]) -> Res {
    let mut all_ok = true;
    for p in paths {
        let path = Path::new(p);
        let ok = match path.extension().and_then(|e| e.to_str()) {
            Some("ini") => verify_ini(path),
            _ => verify_json(path),
        };
        match ok {
            Ok(true) => {}
            Ok(false) => all_ok = false,
            Err(e) => {
                println!("ÉCHEC {} : {e}", path.display());
                all_ok = false;
            }
        }
    }
    Ok(all_ok)
}

fn verify_json(path: &Path) -> Res {
    let original = obs_util::fs::read_utf8(path)?;
    let data = Data::from_json(&original)?;
    let pretty = original.contains('\n');
    let written = if pretty { data.to_json_pretty() } else { data.to_json() };
    let mut ok = report_bytes(path, if pretty { "JSON indenté" } else { "JSON compact" }, &original, &written);

    // Collection de scènes : passage par le modèle typé.
    if data.contains("sources") && data.contains("scene_order") {
        let collection = SceneCollection::from_data(data.clone());
        let resaved = collection.resave();
        let mut all = Vec::new();
        diff_data(&data, &resaved, "", &mut all);
        // OBS 33 remplace monitoring_type par monitoring_enabled : un fichier
        // plus ancien gagne ce champ, c'est la migration attendue.
        let (migrated, diffs): (Vec<String>, Vec<String>) =
            all.into_iter().partition(|d| d.starts_with('+') && d.contains(".monitoring_enabled "));
        let scenes = collection.scenes();
        let items: usize = scenes.iter().map(|(_, s)| s.items.len()).sum();
        if diffs.is_empty() {
            println!(
                "  OK  modèle typé : {} sources, {} scènes/groupes, {} éléments relus et réécrits sans écart",
                collection.sources().len(),
                scenes.len(),
                items
            );
            if !migrated.is_empty() {
                println!("      + migration OBS 33 : monitoring_enabled ajouté à {} sources/filtres", migrated.len());
            }
        } else {
            println!("  ÉCART modèle typé : {} différence(s)", diffs.len());
            for d in diffs.iter().take(20) {
                println!("        {d}");
            }
            ok = false;
        }
        ok &= verify_runtime(&data);
    }
    Ok(ok)
}

/// Aller-retour par le moteur : chaque source est recréée (registre,
/// signaux, filtres), chargée, puis enregistrée comme le ferait libobs.
fn verify_runtime(data: &Data) -> bool {
    // libobs écrit sa propre version dans prev_ver : on reprend celle du fichier.
    let prev_ver = data
        .get_array("sources")
        .and_then(|a| a.get(0))
        .map(|s| s.get_int("prev_ver") as u32)
        .unwrap_or(obs_source::LIBOBS_API_VER);
    let obs = obs_source::Obs::with_api_version(prev_ver);
    // Comme l'interface d'OBS (OBSBasic::SourceCreated puis AddScene) :
    // chaque scène reçoit, dès sa création, le raccourci « SelectScene ».
    obs.signals().connect("source_create", |cd| {
        if let Some(s) = obs_source::source_param(cd, "source")
            && s.id() == "scene"
        {
            s.hotkeys().register("OBSBasic.SelectScene", "Basic.Hotkeys.SelectScene", |_, _| {});
        }
    });
    let mut collection = SceneCollection::from_data(data.clone());
    let loaded = obs.load_collection(&collection);
    obs.save_collection(&mut collection);
    let mut all = Vec::new();
    diff_data(data, &collection.data, "", &mut all);
    let (migrated, diffs): (Vec<String>, Vec<String>) =
        all.into_iter().partition(|d| d.starts_with('+') && d.contains(".monitoring_enabled "));
    let filters: usize = loaded.iter().map(|s| s.filters().len()).sum();
    if diffs.is_empty() {
        println!(
            "  OK  moteur : {} sources chargées ({} filtres, {} types inconnus gardés tels quels, {} raccourcis) puis réenregistrées sans écart",
            loaded.len(),
            filters,
            loaded.iter().filter(|s| s.is_missing_type()).count(),
            obs.hotkeys().hotkeys().len()
        );
        if !migrated.is_empty() {
            println!("      + migration OBS 33 : monitoring_enabled ajouté à {} sources/filtres", migrated.len());
        }
        true
    } else {
        println!("  ÉCART moteur : {} différence(s)", diffs.len());
        for d in diffs.iter().take(20) {
            println!("        {d}");
        }
        false
    }
}

fn verify_ini(path: &Path) -> Res {
    let bytes = std::fs::read(path)?;
    let had_bom = bytes.starts_with(b"\xEF\xBB\xBF");
    let original = String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).into_owned();
    let config = Config::open(path, OpenType::Existing)?;
    let written = config.to_ini_string();
    let ok = report_bytes(path, "ini", &original, &written);
    if had_bom != cfg!(windows) {
        println!("  note : BOM {} dans l'original", if had_bom { "présent" } else { "absent" });
    }
    Ok(ok)
}

fn report_bytes(path: &Path, fmt: &str, original: &str, written: &str) -> bool {
    if original == written {
        println!("OK    {} — {} octets réécrits à l'identique ({fmt})", path.display(), written.len());
        return true;
    }
    let at = original.bytes().zip(written.bytes()).take_while(|(a, b)| a == b).count();
    let line = original[..at.min(original.len())].matches('\n').count() + 1;
    println!(
        "ÉCART {} — {} octets lus, {} écrits ; première différence ligne {line} (octet {at})",
        path.display(),
        original.len(),
        written.len()
    );
    false
}

// -------------------------------------------------------------------- diff

fn cmd_diff(a: &str, b: &str) -> Res {
    let a = Data::from_json_file(a)?;
    let b = Data::from_json_file(b)?;
    let mut diffs = Vec::new();
    diff_data(&a, &b, "", &mut diffs);
    for d in &diffs {
        println!("{d}");
    }
    println!("{} différence(s)", diffs.len());
    Ok(diffs.is_empty())
}

fn type_name(t: DataType) -> &'static str {
    match t {
        DataType::Null => "null",
        DataType::String => "texte",
        DataType::Number => "nombre",
        DataType::Boolean => "booléen",
        DataType::Object => "objet",
        DataType::Array => "tableau",
    }
}

/// Compare les valeurs utilisateur ; ne liste que des chemins, jamais de valeurs.
fn diff_data(a: &Data, b: &Data, prefix: &str, out: &mut Vec<String>) {
    let user = |i: &Item| i.value(Slot::User).cloned();
    for (name, ia) in a.iter() {
        let path = if prefix.is_empty() { name.to_owned() } else { format!("{prefix}.{name}") };
        let Some(ib) = b.item(name) else {
            out.push(format!("- {path} (absent à droite)"));
            continue;
        };
        match (user(ia), user(ib)) {
            (Some(Value::Object(Some(oa))), Some(Value::Object(Some(ob)))) => diff_data(&oa, &ob, &path, out),
            (Some(Value::Array(Some(aa))), Some(Value::Array(Some(ab)))) => {
                if aa.len() != ab.len() {
                    out.push(format!("~ {path} ({} objets contre {})", aa.len(), ab.len()));
                }
                for (i, (oa, ob)) in aa.iter().zip(ab.iter()).enumerate() {
                    diff_data(oa, ob, &format!("{path}[{i}]"), out);
                }
            }
            (va, vb) if va == vb => {}
            (va, vb) => {
                let t = |v: &Option<Value>| v.as_ref().map_or("absent", |v| type_name(v.data_type()));
                out.push(format!("~ {path} ({} / {})", t(&va), t(&vb)));
            }
        }
    }
    for (name, _) in b.iter() {
        if !a.contains(name) {
            let path = if prefix.is_empty() { name.to_owned() } else { format!("{prefix}.{name}") };
            out.push(format!("+ {path} (absent à gauche)"));
        }
    }
}
