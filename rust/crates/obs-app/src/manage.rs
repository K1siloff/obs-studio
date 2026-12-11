//! Collections de scènes et profils, comme `OBSBasic_SceneCollections.cpp`
//! et `OBSBasic_Profiles.cpp` : nouveau, dupliquer, renommer, supprimer,
//! importer, exporter, changer ; noms tirés des fichiers (`name` de la
//! collection, `[General] Name` du profil) et choix gardé dans `user.ini`.
//!
//! L'import de collections lit les fichiers d'OBS Studio (`StudioImporter`,
//! avec ses traductions de types et de chemins) ; ceux de Streamlabs,
//! XSplit et OBS Classic ne sont pas encore portés.

use crate::App;
use crate::theme::*;
use eframe::egui::{self, Align, Key, Layout, RichText};
use egui_phosphor::regular as icon;
use obs_config::{Config, OpenType};
use obs_data::{Data, DataArray};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Longueur maximale d'un nom (`NameDialog`, 170 caractères).
const MAX_NAME: usize = 170;

/// Une collection (fichier) ou un profil (dossier).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
}

// ------------------------------------------------------------ fichiers

/// `GetFileSafeName` : blancs en `_`, ni lettre ni chiffre retirés.
pub fn file_safe_name(name: &str) -> String {
    let out: String = name
        .chars()
        .filter_map(|c| {
            if c.is_whitespace() {
                Some('_')
            } else if c == '_' || c.is_alphanumeric() {
                Some(c)
            } else {
                None
            }
        })
        .collect();
    if out.is_empty() { "characters_only".to_owned() } else { out }
}

/// `GetClosestUnusedFileName` : `base.ext`, sinon `base2.ext`, `base3.ext`…
pub fn closest_unused(base: &Path, ext: Option<&str>) -> PathBuf {
    let with = |suffix: &str| {
        let mut s = base.as_os_str().to_owned();
        s.push(suffix);
        if let Some(e) = ext {
            s.push(".");
            s.push(e);
        }
        PathBuf::from(s)
    };
    let first = with("");
    if !first.exists() {
        return first;
    }
    (2..).map(|i| with(&i.to_string())).find(|p| !p.exists()).expect("nom libre")
}

/// Ordre des menus d'OBS (`localeAwareCompare` des noms en minuscules).
fn sort(list: &mut [Entry]) {
    list.sort_by_key(|e| e.name.to_lowercase());
}

/// `RefreshSceneCollectionCache` : `basic/scenes/*.json`, nom lu dans le
/// fichier (sinon celui du fichier), premier fichier gardé à nom égal.
pub fn scan_collections(dir: &Path) -> Vec<Entry> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir.join("basic/scenes"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    let mut out: Vec<Entry> = Vec::new();
    for p in paths {
        let name = Data::from_json_file_safe(&p, Some("bak"))
            .ok()
            .map(|d| d.get_string("name").to_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        if !out.iter().any(|e| e.name == name) {
            out.push(Entry { name, path: p });
        }
    }
    sort(&mut out);
    out
}

/// `RefreshProfileCache` : dossiers de `basic/profiles` qui ont un
/// `basic.ini`, nommés par `[General] Name`.
pub fn scan_profiles(dir: &Path) -> Vec<Entry> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir.join("basic/profiles"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    paths.sort();
    let mut out: Vec<Entry> = Vec::new();
    for p in paths {
        let Ok(c) = Config::open(p.join("basic.ini"), OpenType::Existing) else { continue };
        let name = c
            .get_string("General", "Name")
            .map(str::to_owned)
            .unwrap_or_else(|| p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        if !out.iter().any(|e| e.name == name) {
            out.push(Entry { name, path: p });
        }
    }
    sort(&mut out);
    out
}

/// Écrit des clés de `[Basic]` dans `user.ini` (ou `global.ini` d'un OBS
/// plus ancien), le reste du fichier tel quel.
pub fn set_user(dir: &Path, values: &[(&str, &str)]) -> Result<(), String> {
    let user = dir.join("user.ini");
    let file = if !user.exists() && dir.join("global.ini").exists() { dir.join("global.ini") } else { user };
    let mut c = Config::open(&file, OpenType::Always).map_err(|e| e.to_string())?;
    for (k, v) in values {
        c.set_string("Basic", k, v);
    }
    c.save_safe("tmp", None).map_err(|e| e.to_string())
}

/// `cleanBackupCollision`
fn clean_backup(path: &Path) {
    let _ = std::fs::remove_file(path.with_extension("json.bak"));
}

fn new_collection_path(dir: &Path, name: &str) -> PathBuf {
    closest_unused(&dir.join("basic/scenes").join(file_safe_name(name)), Some("json"))
}

/// Collection neuve (`CreateDefaultScene`) : une scène « Scène », le fondu
/// de 300 ms et les transitions rapides d'OBS.
pub fn new_collection(dir: &Path, name: &str, base: (u32, u32)) -> Result<PathBuf, String> {
    let path = new_collection_path(dir, name);
    std::fs::create_dir_all(dir.join("basic/scenes")).map_err(|e| e.to_string())?;
    let mut d = Data::new();
    d.set_string("name", name);
    d.set_array("sources", DataArray::new());
    d.set_array("groups", DataArray::new());
    let mut res = Data::new();
    res.set_int("x", i64::from(base.0));
    res.set_int("y", i64::from(base.1));
    d.set_obj("resolution", res);
    let mut doc = crate::doc::Doc::from_collection(&path, obs_scene::SceneCollection::from_data(d), false);
    doc.skip_backup();
    let scene = doc.add_scene("Scène", None);
    doc.set_current(&scene, &scene);
    let mut data = doc.coll.data.clone();
    data.set_string("current_transition", "Fondu");
    data.set_int("transition_duration", 300);
    data.set_array("transitions", DataArray::new());
    let mut quick = DataArray::new();
    // `CreateDefaultQuickTransitions`
    for def in crate::studio_options::default_quick() {
        let mut q = Data::new();
        q.set_string("name", &def.name);
        q.set_int("duration", def.duration);
        q.set_array("hotkeys", DataArray::new());
        q.set_int("id", def.id);
        q.set_bool("fade_to_black", def.ftb);
        quick.push(q);
    }
    data.set_array("quick_transitions", quick);
    data.set_array("saved_projectors", DataArray::new());
    data.set_bool("preview_locked", false);
    data.set_bool("scaling_enabled", false);
    data.set_int("version", 2);
    clean_backup(&path);
    data.save_json_safe(&path, "tmp", None).map_err(|e| e.to_string())?;
    Ok(path)
}

/// `SetupDuplicateSceneCollection` : copie, nouveau nom, nouveaux `uuid`.
pub fn duplicate_collection(dir: &Path, current: &Path, name: &str) -> Result<PathBuf, String> {
    let path = new_collection_path(dir, name);
    std::fs::copy(current, &path).map_err(|e| e.to_string())?;
    let mut d = Data::from_json_file(&path).map_err(|e| e.to_string())?;
    d.set_string("name", name);
    if let Some(mut sources) = d.get_array("sources").cloned() {
        d.erase("sources");
        for s in sources.iter_mut() {
            s.set_string("uuid", &uuid::Uuid::new_v4().to_string());
        }
        d.set_array("sources", sources);
    }
    d.save_json_safe(&path, "tmp", None).map_err(|e| e.to_string())?;
    clean_backup(&path);
    Ok(path)
}

/// `SetupRenameSceneCollection` : copie sous le nouveau nom, puis
/// l'ancien fichier part.
pub fn rename_collection(dir: &Path, current: &Path, name: &str) -> Result<PathBuf, String> {
    let path = new_collection_path(dir, name);
    std::fs::copy(current, &path).map_err(|e| e.to_string())?;
    let mut d = Data::from_json_file(&path).map_err(|e| e.to_string())?;
    d.set_string("name", name);
    d.save_json_safe(&path, "tmp", None).map_err(|e| e.to_string())?;
    clean_backup(&path);
    std::fs::remove_file(current).map_err(|e| e.to_string())?;
    Ok(path)
}

/// `on_actionExportSceneCollection_triggered` : sources rangées par nom
/// (`astrcmpi`), écrites en JSON indenté.
pub fn export_collection(current: &Path, dest: &Path) -> Result<(), String> {
    let mut d = Data::from_json_file(current).map_err(|e| e.to_string())?;
    let Some(sources) = d.get_array("sources").cloned() else { return Err("aucune source à exporter".into()) };
    d.erase("sources");
    let mut items: Vec<Data> = sources.iter().cloned().collect();
    items.sort_by(|a, b| astrcmpi(a.get_string("name"), b.get_string("name")));
    let mut out = DataArray::new();
    for it in items {
        out.push(it);
    }
    d.set_array("sources", out);
    d.save_json_pretty_safe(dest, "tmp", Some("bak")).map_err(|e| e.to_string())
}

/// `astrcmpi` : comparaison octet par octet, lettres ASCII en minuscules.
fn astrcmpi(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes().map(|c| c.to_ascii_lowercase()).cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

// ------------------------------------------------------------ import

/// `StudioImporter::Check` : JSON avec `sources`, `name` et `current_scene`.
pub(crate) fn studio_check(text: &str) -> Option<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?;
    (["sources", "name", "current_scene"].iter().all(|k| o.get(*k).is_some_and(|x| !x.is_null()))).then_some(v)
}

/// `TranslateOSStudio` (branche Windows).
pub(crate) fn translate_studio(v: &mut serde_json::Value) {
    use serde_json::{Map, Value};
    let Some(sources) = v.get_mut("sources").and_then(Value::as_array_mut) else { return };
    for s in sources {
        let Some(o) = s.as_object_mut() else { continue };
        let id = o.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        let mut settings = o.get("settings").and_then(Value::as_object).cloned().unwrap_or_default();
        // `obs_get_latest_input_type_id`
        let latest = |t: &str| crate::doc::ADDABLE.iter().find(|a| a.0 == t).map_or(t, |a| a.1).to_owned();
        if id == "text_ft2_source" {
            o.insert("id".into(), "text_gdiplus".into());
            o.insert("versioned_id".into(), latest("text_gdiplus").into());
        }
        let clear = [
            ("syphon-input", "game_capture"),
            ("coreaudio_input_capture", "wasapi_input_capture"),
            ("coreaudio_output_capture", "wasapi_output_capture"),
            ("pulse_input_capture", "wasapi_input_capture"),
            ("pulse_output_capture", "wasapi_output_capture"),
            ("jack_output_capture", "wasapi_output_capture"),
            ("alsa_input_capture", "wasapi_input_capture"),
            ("av_capture_input", "dshow_input"),
            ("v4l2_input", "dshow_input"),
            ("xcomposite_input", "window_capture"),
        ];
        for (before, after) in clear {
            if id == before {
                o.insert("id".into(), after.into());
                settings = Map::new();
                o.insert("versioned_id".into(), latest(after).into());
            }
        }
        if id == "monitor_capture" || id == "xshm_input" {
            if let Some(c) = settings.get("show_cursor").filter(|c| !c.is_null()) {
                let cursor = c.as_bool().unwrap_or(false);
                settings.insert("capture_cursor".into(), cursor.into());
            }
            o.insert("id".into(), "monitor_capture".into());
        }
        o.insert("settings".into(), Value::Object(settings));
    }
}

/// `CheckPath` : un chemin `./…` devient absolu s'il reste dans le dossier
/// du fichier importé (`root` sans séparateur final, comme dans OBS).
fn check_path(path: &str, root: &str) -> String {
    let Ok(root_abs) = std::path::absolute(root) else { return path.to_owned() };
    let Ok(abs) = std::path::absolute(format!("{root}{path}")) else { return path.to_owned() };
    let (r, a) = (root_abs.to_string_lossy().into_owned(), abs.to_string_lossy().into_owned());
    if !a.starts_with(&r) || a.as_bytes().get(r.len()) != Some(&std::path::MAIN_SEPARATOR_STR.as_bytes()[0]) {
        return path.to_owned();
    }
    a
}

/// `TranslatePaths`
pub(crate) fn translate_paths(v: &mut serde_json::Value, root: &str) {
    use serde_json::Value;
    match v {
        Value::Object(o) => {
            for (_, val) in o.iter_mut() {
                match val {
                    Value::String(s) if s.starts_with("./") => *s = check_path(s, root),
                    Value::Array(_) | Value::Object(_) => translate_paths(val, root),
                    _ => {}
                }
            }
        }
        Value::Array(a) => {
            for val in a.iter_mut() {
                match val {
                    Value::String(s) if s.starts_with("./") => *s = check_path(s, root),
                    Value::Array(_) | Value::Object(_) => translate_paths(val, root),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// `printf("%.17g")`
fn fmt_g17(x: f64) -> String {
    if x == 0.0 {
        return if x.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let e = format!("{x:.16e}");
    let (mant, exp) = e.split_once('e').expect("notation scientifique");
    let exp: i32 = exp.parse().expect("exposant");
    let strip = |s: String| {
        if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_owned() } else { s }
    };
    if (-4..17).contains(&exp) {
        strip(format!("{x:.*}", (16 - exp).max(0) as usize))
    } else {
        let m = strip(mant.to_owned());
        format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
    }
}

/// `Json::dump` de json11 : clés triées, « , » et « : » suivis d'une
/// espace, entiers de 9 caractères au plus gardés entiers, le reste en
/// `%.17g`.
fn dump_json11(v: &serde_json::Value, out: &mut String) {
    use serde_json::Value;
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let text = n.to_string();
            let int = (n.is_i64() || n.is_u64()) && text.len() <= 9;
            if int {
                out.push_str(&text);
            } else {
                let x = n.as_f64().unwrap_or(0.0);
                if x.is_finite() { out.push_str(&fmt_g17(x)) } else { out.push_str("null") }
            }
        }
        Value::String(s) => {
            out.push('"');
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    '\u{8}' => out.push_str("\\b"),
                    '\u{c}' => out.push_str("\\f"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) <= 0x1f => out.push_str(&format!("\\u{:04x}", c as u32)),
                    '\u{2028}' => out.push_str("\\u2028"),
                    '\u{2029}' => out.push_str("\\u2029"),
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dump_json11(x, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dump_json11(&Value::String(k.clone()), out);
                out.push_str(": ");
                dump_json11(&o[k], out);
            }
            out.push('}');
        }
    }
}

/// `ImportSC` puis `OBSImporter::importCollections` : écrit la collection
/// importée (OBS Studio, OBS Classic, Streamlabs, XSplit) sous un nom libre ;
/// renvoie son chemin. `base` : résolution de base (positions de XSplit).
pub fn import_file(dir: &Path, file: &Path, name: &str, taken: &[String], base: (u32, u32)) -> Result<PathBuf, String> {
    let mut v = crate::importers::import(file, name, base)?;
    let mut name = v.get("name").and_then(|n| n.as_str()).unwrap_or("").to_owned();
    // `GetUnusedName`
    if taken.contains(&name) {
        let base = name.clone();
        name = (2..).map(|i| format!("{base} {i}")).find(|n| !taken.contains(n)).expect("nom libre");
    }
    if let Some(o) = v.as_object_mut() {
        o.insert("name".into(), name.clone().into());
    }
    std::fs::create_dir_all(dir.join("basic/scenes")).map_err(|e| e.to_string())?;
    let path = new_collection_path(dir, &name);
    let mut out = String::new();
    dump_json11(&v, &mut out);
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Question de la recherche automatique (`Importer.AutomaticCollectionPrompt`).
fn auto_search_question(ctx: &egui::Context) -> Option<bool> {
    let mut answer = None;
    crate::fenetre::Modal::new(egui::Id::unique("import-recherche-auto")).show(ctx, |ui| {
        ui.set_width(460.0);
        crate::fenetre::heading(ui, "Recherche automatique de collections de scènes", 15.0);
        ui.add_space(8.0);
        ui.label(
            "OBS peut automatiquement trouver des collections de scènes importables à partir de programmes \
             tiers pris en charge. Voulez-vous que OBS trouve automatiquement ces collections pour vous?",
        );
        ui.add_space(6.0);
        ui.label("Vous pourrez modifier cela plus tard dans Paramètres > Général > Importation.");
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if crate::fenetre::cancel(ui, "Non") {
                answer = Some(false);
            }
            if ui.add(egui::Button::new(RichText::new("Oui").color(TITLE())).fill(PRIMARY())).clicked() {
                answer = Some(true);
            }
        });
    });
    answer
}

// ------------------------------------------------------------ profils

/// Fichiers d'un profil copiés à l'import et à l'export.
const PROFILE_FILES: [(&str, bool); 4] =
    [("basic.ini", true), ("service.json", false), ("streamEncoder.json", false), ("recordEncoder.json", false)];

/// `CreateProfile` : dossier libre d'après le nom.
fn create_profile_dir(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let path = closest_unused(&dir.join("basic/profiles").join(file_safe_name(name)), None);
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// `ActivateProfile` : le nom est réécrit dans `basic.ini`.
fn write_profile_name(path: &Path, name: &str) -> Result<(), String> {
    let mut c = Config::open(path.join("basic.ini"), OpenType::Always).map_err(|e| e.to_string())?;
    c.set_string("General", "Name", name);
    c.save_safe("tmp", None).map_err(|e| e.to_string())
}

pub fn new_profile(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let path = create_profile_dir(dir, name)?;
    write_profile_name(&path, name)?;
    Ok(path)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// `SetupDuplicateProfile` : tout le dossier est copié.
pub fn duplicate_profile(dir: &Path, current: &Path, name: &str) -> Result<PathBuf, String> {
    let path = create_profile_dir(dir, name)?;
    copy_dir(current, &path).map_err(|e| e.to_string())?;
    write_profile_name(&path, name)?;
    Ok(path)
}

/// `SetupRenameProfile` : copie, puis l'ancien dossier part.
pub fn rename_profile(dir: &Path, current: &Path, name: &str) -> Result<PathBuf, String> {
    let path = duplicate_profile(dir, current, name)?;
    std::fs::remove_dir_all(current).map_err(|e| e.to_string())?;
    Ok(path)
}

/// `on_actionImportProfile_triggered`
pub fn import_profile(dir: &Path, source: &Path, existing: &[Entry]) -> Result<PathBuf, String> {
    let name = source.file_name().ok_or("dossier invalide")?.to_string_lossy().into_owned();
    if existing.iter().any(|e| e.path.file_name().is_some_and(|f| f.to_string_lossy() == name)) {
        return Err("Ce profil existe déjà".into());
    }
    if !source.join("basic.ini").exists() {
        return Err("basic.ini manquant dans ce dossier".into());
    }
    let dest = dir.join("basic/profiles").join(&name);
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    for (file, _) in PROFILE_FILES {
        let from = source.join(file);
        if from.exists() {
            std::fs::copy(&from, dest.join(file)).map_err(|e| e.to_string())?;
        }
    }
    Ok(dest)
}

/// `on_actionExportProfile_triggered` : `dest/<dossier du profil>/…`.
pub fn export_profile(current: &Path, dest: &Path) -> Result<(), String> {
    let target = dest.join(current.file_name().ok_or("profil invalide")?);
    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    for (file, _) in PROFILE_FILES {
        let from = current.join(file);
        if from.exists() {
            std::fs::copy(&from, target.join(file)).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------ interface

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Collection,
    Profile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    New,
    Duplicate,
    Rename,
}

/// Fenêtre ouverte par les menus.
/// Ligne de l'importateur (`ImporterEntry`).
#[derive(Clone, Debug)]
pub struct ImportRow {
    pub path: PathBuf,
    pub prog: Option<crate::importers::Prog>,
    pub name: String,
    pub selected: bool,
}

impl ImportRow {
    /// `checkInputPath` : application et nom détectés ; une ligne trouvée
    /// automatiquement n'est pas cochée.
    pub fn new(path: PathBuf, automatic: bool) -> Self {
        let prog = crate::importers::detect(&path);
        let name = prog.map(|p| p.name(&path)).unwrap_or_default();
        Self { path, prog, name, selected: prog.is_some() && !automatic }
    }
}

pub enum Dialog {
    /// `PromptForName`
    Name { kind: Kind, action: Action, text: String, error: Option<(&'static str, &'static str)>, focus: bool },
    /// `ConfirmRemove`
    Remove { kind: Kind, name: String },
    /// `OBSImporter` : fichiers ajoutés, application détectée, nom
    /// modifiable, case à cocher ; `ask` : question de la recherche
    /// automatique (première ouverture).
    Import { rows: Vec<ImportRow>, ask: bool },
}

impl App {
    fn entries(&self, kind: Kind) -> Vec<Entry> {
        let Some(dir) = self.dir.as_deref() else { return Vec::new() };
        match kind {
            Kind::Collection => scan_collections(dir),
            Kind::Profile => scan_profiles(dir),
        }
    }

    /// Les menus de gestion écrivent dans le dossier d'OBS : pas pendant
    /// une capture, ni quand OBS est ouvert (il réécrirait tout en se
    /// fermant).
    pub(crate) fn can_manage(&self) -> bool {
        self.dir.is_some() && self.shot.is_none() && !self.obs_open
    }

    fn current_name(&self, kind: Kind) -> Option<String> {
        let list = self.entries(kind);
        let cur = match kind {
            Kind::Collection => self.collection.clone()?,
            Kind::Profile => self.dir.as_ref()?.join("basic/profiles").join(self.profile_dir.as_ref()?),
        };
        list.into_iter().find(|e| e.path == cur).map(|e| e.name)
    }

    /// `ActivateSceneCollection`
    pub(crate) fn activate_collection(&mut self, e: &Entry) {
        if let Some(dir) = self.dir.clone()
            && self.can_manage()
        {
            let file = e.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            if let Err(err) = set_user(&dir, &[("SceneCollection", &e.name), ("SceneCollectionFile", &file)]) {
                self.notify(format!("user.ini non écrit : {err}"));
            }
        }
        self.open(e.path.clone());
        self.reload_lists();
        let file = e.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        log::info!("Switched to scene collection '{}' ({file})", e.name);
        log::info!("------------------------------------------------");
    }

    /// `ActivateProfile`
    pub(crate) fn activate_profile(&mut self, e: &Entry) {
        let Some(dir) = self.dir.clone() else { return };
        let folder = e.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        if self.can_manage() {
            let _ = write_profile_name(&e.path, &e.name);
            if let Err(err) = set_user(&dir, &[("Profile", &e.name), ("ProfileDir", &folder)]) {
                self.notify(format!("user.ini non écrit : {err}"));
            }
        }
        self.profile = crate::model::profile(&dir, &folder);
        self.profile_dir = Some(folder);
        self.settings = None;
        self.load_frontend_hotkeys();
        self.output_channels = self.profile.as_ref().map_or(2, |p| crate::channels_of(&p.channels));
        self.strips.clear();
        self.refresh();
        self.reload_lists();
        log::info!("Switched to profile '{}' ({})", e.name, self.profile_dir.as_deref().unwrap_or(""));
        log::info!("------------------------------------------------");
    }

    pub(crate) fn reload_lists(&mut self) {
        if let Some(dir) = self.dir.as_deref() {
            self.collections = scan_collections(dir).into_iter().map(|e| (e.name, e.path)).collect();
            self.profiles = scan_profiles(dir);
        }
    }

    /// Menu « Collection de scènes » ou « Profil » d'OBS.
    pub(crate) fn manage_menu(&mut self, ui: &mut egui::Ui, kind: Kind) {
        ui.set_min_width(240.0);
        let ok = self.can_manage();
        let tip = if self.obs_open {
            "OBS est ouvert : il réécrirait ces fichiers en se fermant."
        } else {
            "Indisponible pendant une capture de vérification."
        };
        let count = match kind {
            Kind::Collection => self.collections.len(),
            Kind::Profile => self.profiles.len(),
        };
        let has_current = self.current_name(kind).is_some();
        let item = |ui: &mut egui::Ui, label: &str, enabled: bool| {
            let r = ui.add_enabled(ok && enabled, egui::Button::new(label));
            if !ok { r.on_disabled_hover_text(tip).clicked() } else { r.clicked() }
        };
        let mut open: Option<Dialog> = None;
        for (label, action) in
            [("Nouveau", Action::New), ("Dupliquer", Action::Duplicate), ("Renommer", Action::Rename)]
        {
            let enabled = action == Action::New || has_current;
            if item(ui, label, enabled) {
                let text =
                    if action == Action::Rename { self.current_name(kind).unwrap_or_default() } else { String::new() };
                open = Some(Dialog::Name { kind, action, text, error: None, focus: true });
            }
        }
        if item(ui, "Supprimer", count > 1 && has_current)
            && let Some(name) = self.current_name(kind)
        {
            open = Some(Dialog::Remove { kind, name });
        }
        if item(ui, "Importer...", true) {
            self.import(kind);
        }
        if item(ui, "Exporter...", has_current) {
            self.export(kind);
        }
        if kind == Kind::Collection {
            ui.separator();
            if item(ui, "Vérifier les fichiers manquants", self.doc.is_some()) {
                self.check_missing_files(true);
            }
        }
        ui.separator();
        let entries: Vec<Entry> = match kind {
            Kind::Collection => {
                self.collections.iter().map(|(n, p)| Entry { name: n.clone(), path: p.clone() }).collect()
            }
            Kind::Profile => self.profiles.clone(),
        };
        let current = self.current_name(kind);
        for e in entries {
            let checked = current.as_deref() == Some(e.name.as_str());
            let label = if checked { format!("{}  {}", icon::CHECK, e.name) } else { format!("      {}", e.name) };
            if ui.button(label).clicked() && !checked {
                match kind {
                    Kind::Collection => self.activate_collection(&e),
                    Kind::Profile => self.activate_profile(&e),
                }
            }
        }
        if open.is_some() {
            self.manage = open;
            self.manage_at = Instant::now();
        }
    }

    pub(crate) fn import(&mut self, kind: Kind) {
        let Some(dir) = self.dir.clone() else { return };
        match kind {
            Kind::Collection => {
                let user = Config::open(dir.join("user.ini"), OpenType::Existing).ok();
                let prompted = user.as_ref().is_some_and(|c| c.get_bool("General", "AutoSearchPrompt"));
                let auto = user.as_ref().is_some_and(|c| c.get_bool("General", "AutomaticCollectionSearch"));
                let rows = if prompted && auto { self.found_collections() } else { Vec::new() };
                self.manage = Some(Dialog::Import { rows, ask: !prompted });
                self.manage_at = Instant::now();
            }
            Kind::Profile => {
                let Some(src) = rfd::FileDialog::new().set_title(crate::langue::tr("Importer un profil")).pick_folder()
                else {
                    return;
                };
                match import_profile(&dir, &src, &self.profiles) {
                    Ok(_) => self.reload_lists(),
                    Err(e) => self.notify(e),
                }
            }
        }
    }

    /// `ImportersFindFiles` aux emplacements habituels (dossier de test en
    /// mode test, pour ne pas lire ceux de la machine).
    fn found_collections(&self) -> Vec<ImportRow> {
        let roots = if self.test {
            self.dir.as_ref().map(|d| crate::importers::Roots {
                config: d.join("autres/roaming"),
                program_data: d.join("autres/programdata"),
            })
        } else {
            crate::importers::Roots::system()
        };
        roots
            .map(|r| crate::importers::find_files(&r))
            .unwrap_or_default()
            .into_iter()
            .map(|p| ImportRow::new(p, true))
            .collect()
    }

    /// Réponse à la question de la recherche automatique : retenue dans
    /// user.ini (`AutomaticCollectionSearch`, `AutoSearchPrompt`).
    fn answer_auto_search(&mut self, yes: bool) {
        if let Some(dir) = self.dir.clone() {
            let res = Config::open(dir.join("user.ini"), OpenType::Always).and_then(|mut c| {
                c.set_bool("General", "AutomaticCollectionSearch", yes);
                c.set_bool("General", "AutoSearchPrompt", true);
                c.save_safe("tmp", None)
            });
            if let Err(e) = res {
                self.notify(format!("user.ini non écrit : {e:?}"));
            }
        }
        let found = if yes { self.found_collections() } else { Vec::new() };
        if let Some(Dialog::Import { rows, ask }) = self.manage.as_mut() {
            *ask = false;
            rows.extend(found);
        }
    }

    fn export(&mut self, kind: Kind) {
        if let Some(d) = self.doc.as_mut() {
            d.save_now();
        }
        match kind {
            Kind::Collection => {
                let Some(cur) = self.collection.clone() else { return };
                let file = cur.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                let mut dlg = rfd::FileDialog::new()
                    .set_title(crate::langue::tr("Exporter une collection de scènes"))
                    .add_filter("Fichiers JSON", &["json"])
                    .set_file_name(file);
                if let Some(home) = std::env::var_os("USERPROFILE") {
                    dlg = dlg.set_directory(home);
                }
                if let Some(dest) = dlg.save_file()
                    && let Err(e) = export_collection(&cur, &dest)
                {
                    self.notify(format!("Export impossible : {e}"));
                }
            }
            Kind::Profile => {
                let (Some(dir), Some(p)) = (self.dir.clone(), self.profile_dir.clone()) else { return };
                let Some(dest) =
                    rfd::FileDialog::new().set_title(crate::langue::tr("Exporter un profil")).pick_folder()
                else {
                    return;
                };
                if let Err(e) = export_profile(&dir.join("basic/profiles").join(p), &dest) {
                    self.notify(format!("Export impossible : {e}"));
                }
            }
        }
    }

    /// Valide un nom saisi : `Err` porte l'avertissement d'OBS.
    fn submit_name(&mut self, kind: Kind, action: Action, name: &str) -> Result<(), (&'static str, &'static str)> {
        if name.is_empty() {
            return Err(("Veuillez saisir un nom valide", "Vous ne pouvez pas utiliser de noms vides."));
        }
        if self.entries(kind).iter().any(|e| e.name == name) {
            return Err(("Ce nom existe déjà", "Ce nom est déjà utilisé."));
        }
        let Some(dir) = self.dir.clone() else { return Ok(()) };
        if let Some(d) = self.doc.as_mut() {
            d.save_now();
        }
        let result = match kind {
            Kind::Collection => {
                let base = self.loaded.as_ref().map_or((1920, 1080), |l| (l.base.width, l.base.height));
                let cur = self.collection.clone();
                match (action, cur) {
                    (Action::New, _) => new_collection(&dir, name, base),
                    (Action::Duplicate, Some(c)) => duplicate_collection(&dir, &c, name),
                    (Action::Rename, Some(c)) => rename_collection(&dir, &c, name),
                    _ => Err("aucune collection ouverte".into()),
                }
                .map(|path| self.activate_collection(&Entry { name: name.to_owned(), path }))
            }
            Kind::Profile => {
                let cur = self.profile_dir.as_ref().map(|p| dir.join("basic/profiles").join(p));
                match (action, cur) {
                    (Action::New, _) => new_profile(&dir, name),
                    (Action::Duplicate, Some(c)) => duplicate_profile(&dir, &c, name),
                    (Action::Rename, Some(c)) => rename_profile(&dir, &c, name),
                    _ => Err("aucun profil ouvert".into()),
                }
                .map(|path| self.activate_profile(&Entry { name: name.to_owned(), path }))
            }
        };
        if let Err(e) = result {
            self.notify(format!("Opération impossible : {e}"));
        }
        Ok(())
    }

    /// Supprime la collection ou le profil en cours, puis ouvre le premier
    /// qui reste (`on_actionRemove…_triggered`).
    pub(crate) fn remove_current(&mut self, kind: Kind, name: &str) {
        let list = self.entries(kind);
        if list.len() < 2 {
            return;
        }
        let Some(cur) = list.iter().find(|e| e.name == name).cloned() else { return };
        let Some(next) = list.into_iter().find(|e| e.name != name) else { return };
        match kind {
            Kind::Collection => {
                // L'enregistrement en attente ne doit pas recréer le fichier.
                self.doc = None;
                self.activate_collection(&next);
                if let Err(e) = std::fs::remove_file(&cur.path) {
                    self.notify(format!("Suppression impossible : {e}"));
                }
            }
            Kind::Profile => {
                self.activate_profile(&next);
                if let Err(e) = std::fs::remove_dir_all(&cur.path) {
                    self.notify(format!("Suppression impossible : {e}"));
                }
            }
        }
        self.reload_lists();
    }

    pub(crate) fn manage_window(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.manage.as_mut() else { return };
        let t = appear(self.manage_at.elapsed().as_secs_f32());
        let mut done = false;
        let mut submit: Option<(Kind, Action, String)> = None;
        let mut remove: Option<(Kind, String)> = None;
        let mut import: Option<Vec<(PathBuf, String)>> = None;
        let mut ask_answer: Option<bool> = None;
        crate::fenetre::Modal::new(egui::Id::unique("gestion-collections-profils")).show(ctx, |ui| {
            ui.multiply_opacity(t);
            ui.set_width(380.0);
            match dialog {
                Dialog::Name { kind, action, text, error, focus } => {
                    let title = match (*kind, *action) {
                        (Kind::Collection, Action::Rename) => "Renommer la collection de scènes",
                        (Kind::Collection, _) => "Ajouter une collection de scènes",
                        (Kind::Profile, Action::Rename) => "Renommer le profil",
                        (Kind::Profile, _) => "Ajouter un profil",
                    };
                    let prompt = match kind {
                        Kind::Collection => "Veuillez entrer le nom de la collection de scènes",
                        Kind::Profile => "Veuillez entrer le nom du profil",
                    };
                    crate::fenetre::heading(ui, title, 15.0);
                    ui.add_space(8.0);
                    ui.label(prompt);
                    let r = ui.add(egui::TextEdit::singleline(text).char_limit(MAX_NAME).desired_width(f32::INFINITY));
                    if *focus {
                        r.request_focus();
                        *focus = false;
                    }
                    if let Some((title, body)) = error {
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("{}  {title}", icon::WARNING)).color(WARNING()));
                        ui.label(RichText::new(*body).small().color(PARAGRAPH()));
                    }
                    ui.add_space(12.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let ok = egui::Button::new(RichText::new("OK").color(TITLE())).fill(PRIMARY());
                        if ui.add(ok).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            // `CleanWhitespace` : espaces et tabulations aux bouts.
                            let name = text.trim_matches([' ', '\t']).to_owned();
                            submit = Some((*kind, *action, name));
                        }
                        if crate::fenetre::cancel(ui, "Annuler") || ui.input(|i| i.key_pressed(Key::Escape)) {
                            done = true;
                        }
                    });
                }
                Dialog::Remove { kind, name } => {
                    crate::fenetre::heading(ui, "Confirmer la suppression", 15.0);
                    ui.add_space(8.0);
                    ui.label(format!("Êtes-vous sûr de vouloir supprimer '{name}' ?"));
                    ui.add_space(12.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if crate::fenetre::cancel(ui, "Non") || ui.input(|i| i.key_pressed(Key::Escape)) {
                            done = true;
                        }
                        let yes = egui::Button::new(RichText::new("Oui").color(TITLE())).fill(PRIMARY());
                        if ui.add(yes).clicked() {
                            remove = Some((*kind, name.clone()));
                        }
                    });
                }
                Dialog::Import { rows, ask } => {
                    ui.set_width(760.0);
                    crate::fenetre::heading(ui, "Importateur de Collections de Scènes", 15.0);
                    ui.add_space(4.0);
                    ui.label(
                        "Ajoutez des fichiers à cette fenêtre pour importer des collections de scènes provenant \
                         d'OBS ou d'autres programmes pris en charge.",
                    );
                    ui.add_space(8.0);
                    // Fichiers ou dossiers déposés sur la fenêtre (`dropEvent`).
                    for f in ui.input(|i| i.raw.dropped_files.clone()) {
                        let p = f.path().to_path_buf();
                        if p.as_os_str().is_empty() {
                            continue;
                        }
                        if p.is_dir() {
                            let mut files: Vec<PathBuf> = std::fs::read_dir(&p)
                                .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|x| x.is_file()).collect())
                                .unwrap_or_default();
                            files.sort();
                            rows.extend(files.into_iter().map(|x| ImportRow::new(x, false)));
                        } else {
                            rows.push(ImportRow::new(p, false));
                        }
                    }
                    egui::Frame::new().fill(WRAPPER()).corner_radius(4).inner_margin(6).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(120.0);
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            egui::Grid::new("import-lignes").num_columns(5).spacing([10.0, 6.0]).striped(true).show(
                                ui,
                                |ui| {
                                    ui.label("");
                                    for h in ["Chemin de la collection", "Application détectée", "Nom", ""] {
                                        ui.label(RichText::new(h).color(ICON()).font(medium(12.5)));
                                    }
                                    ui.end_row();
                                    let mut drop_row = None;
                                    for (i, r) in rows.iter_mut().enumerate() {
                                        let path = r.path.to_string_lossy().replace('\\', "/");
                                        let file = r
                                            .path
                                            .file_name()
                                            .map(|f| f.to_string_lossy().into_owned())
                                            .unwrap_or_default();
                                        let c = ui.add_enabled(
                                            r.prog.is_some(),
                                            egui::Checkbox::without_text(&mut r.selected),
                                        );
                                        let on = r.selected;
                                        c.widget_info(|| {
                                            egui::WidgetInfo::selected(
                                                egui::Role::CheckBox,
                                                true,
                                                on,
                                                format!("Importer : {file}"),
                                            )
                                        });
                                        ui.label(file).on_hover_text(&path);
                                        match r.prog {
                                            Some(p) => ui.label(p.label()),
                                            None => ui.label(RichText::new("Non reconnu").color(WARNING())),
                                        };
                                        ui.add_enabled_ui(r.prog.is_some(), |ui| {
                                            ui.add_sized(
                                                [240.0, 22.0],
                                                egui::TextEdit::singleline(&mut r.name).char_limit(MAX_NAME),
                                            )
                                        });
                                        let x = ui.button(icon::X).on_hover_text("Retirer");
                                        x.widget_info(|| {
                                            egui::WidgetInfo::labeled(
                                                egui::Role::Button,
                                                true,
                                                format!("Retirer : {path}"),
                                            )
                                        });
                                        if x.clicked() {
                                            drop_row = Some(i);
                                        }
                                        ui.end_row();
                                    }
                                    if let Some(i) = drop_row {
                                        rows.remove(i);
                                    }
                                },
                            );
                        });
                    });
                    ui.add_space(12.0);
                    let mut browse = false;
                    egui::Sides::new().show(
                        ui,
                        |ui| {
                            browse = ui.button(format!("{}  Parcourir...", icon::FOLDER_OPEN)).clicked();
                        },
                        |ui| {
                            if crate::fenetre::cancel(ui, "Annuler") || ui.input(|i| i.key_pressed(Key::Escape)) {
                                done = true;
                            }
                            let any = rows.iter().any(|r| r.selected && r.prog.is_some());
                            let go = egui::Button::new(RichText::new("Importer").color(TITLE())).fill(PRIMARY());
                            if ui.add_enabled(any, go).clicked() {
                                import = Some(
                                    rows.iter()
                                        .filter(|r| r.selected && r.prog.is_some())
                                        .map(|r| (r.path.clone(), r.name.clone()))
                                        .collect(),
                                );
                            }
                        },
                    );
                    if browse
                        && let Some(files) = rfd::FileDialog::new()
                            .set_title(crate::langue::tr("Choisissez une Collection de Scènes"))
                            .add_filter("Collection de Scènes", &["json", "bpres", "xml", "xconfig"])
                            .pick_files()
                    {
                        rows.extend(files.into_iter().map(|f| ImportRow::new(f, false)));
                    }
                    if *ask {
                        ask_answer = auto_search_question(ui.ctx());
                    }
                }
            }
        });
        if let Some((kind, action, name)) = submit {
            match self.submit_name(kind, action, &name) {
                Ok(()) => done = true,
                Err(e) => {
                    if let Some(Dialog::Name { error, .. }) = self.manage.as_mut() {
                        *error = Some(e);
                    }
                }
            }
        }
        if let Some((kind, name)) = remove {
            self.remove_current(kind, &name);
            done = true;
        }
        if let Some(yes) = ask_answer {
            self.answer_auto_search(yes);
        }
        if let Some(rows) = import
            && let Some(dir) = self.dir.clone()
        {
            let base = self.loaded.as_ref().map_or((1920, 1080), |l| (l.base.width, l.base.height));
            let mut ok = 0;
            for (file, name) in rows {
                let taken: Vec<String> = scan_collections(&dir).into_iter().map(|e| e.name).collect();
                match import_file(&dir, &file, name.trim(), &taken, base) {
                    Ok(_) => ok += 1,
                    Err(e) => self.notify(format!("Import impossible : {e}")),
                }
            }
            if ok > 0 {
                self.notify(format!("{ok} collection(s) importée(s)"));
            }
            self.reload_lists();
            done = true;
        }
        if done {
            self.manage = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("obs-rs-gestion-{tag}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("basic/scenes")).unwrap();
        std::fs::create_dir_all(d.join("basic/profiles")).unwrap();
        d
    }

    #[test]
    fn noms_de_fichiers_d_obs() {
        assert_eq!(file_safe_name("Sans nom"), "Sans_nom");
        assert_eq!(file_safe_name("Jeu / Live #2!"), "Jeu__Live_2");
        assert_eq!(file_safe_name("Scène été"), "Scène_été");
        assert_eq!(file_safe_name("***"), "characters_only");
        let d = tmp("noms");
        let base = d.join("basic/scenes/Jeu");
        assert_eq!(closest_unused(&base, Some("json")), d.join("basic/scenes/Jeu.json"));
        std::fs::write(d.join("basic/scenes/Jeu.json"), "{}").unwrap();
        assert_eq!(closest_unused(&base, Some("json")), d.join("basic/scenes/Jeu2.json"));
        assert_eq!(fmt_g17(0.1), "0.10000000000000001");
        assert_eq!(fmt_g17(1.0), "1");
        assert_eq!(fmt_g17(4294967295.0), "4294967295");
        assert_eq!(fmt_g17(1e300), "1.0000000000000001e+300");
        assert_eq!(fmt_g17(2.5e-7), "2.4999999999999999e-07");
        let mut s = String::new();
        dump_json11(&serde_json::json!({"b": [1, 2.5, "x\n"], "a": 1234567890, "c": null}), &mut s);
        assert_eq!(s, r#"{"a": 1234567890, "b": [1, 2.5, "x\n"], "c": null}"#);
    }

    #[test]
    fn collections_nouvelle_dupliquer_renommer_exporter() {
        let d = tmp("coll");
        let a = new_collection(&d, "Live été", (2560, 1440)).unwrap();
        assert_eq!(a.file_name().unwrap(), "Live_été.json");
        let coll = obs_scene::SceneCollection::load(&a).unwrap();
        assert_eq!(coll.scene_order(), vec!["Scène"]);
        assert_eq!(coll.data.get_string("name"), "Live été");
        assert_eq!(coll.data.get_string("current_scene"), "Scène");
        assert_eq!(coll.data.get_array("quick_transitions").unwrap().len(), 3);
        let b = duplicate_collection(&d, &a, "Copie").unwrap();
        let (ca, cb) = (Data::from_json_file(&a).unwrap(), Data::from_json_file(&b).unwrap());
        let uuid = |c: &Data| c.get_array("sources").unwrap().get(0).unwrap().get_string("uuid").to_owned();
        assert_ne!(uuid(&ca), uuid(&cb));
        assert_eq!(cb.get_string("name"), "Copie");
        let names: Vec<String> = scan_collections(&d).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Copie", "Live été"]);
        let r = rename_collection(&d, &b, "Autre").unwrap();
        assert!(!b.exists() && r.exists());
        let out = d.join("export.json");
        export_collection(&a, &out).unwrap();
        assert!(Data::from_json_file(&out).unwrap().get_array("sources").is_some());
    }

    #[test]
    fn import_d_une_collection_obs() {
        let d = tmp("import");
        let src = d.join("ailleurs");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("img.png"), "x").unwrap();
        let file = src.join("Ma collection.json");
        std::fs::write(
            &file,
            r#"{"name":"Live","current_scene":"S","sources":[
                {"id":"coreaudio_input_capture","settings":{"device":"x"}},
                {"id":"image_source","settings":{"file":"./img.png"}},
                {"id":"xshm_input","settings":{"show_cursor":true}}]}"#,
        )
        .unwrap();
        let taken = vec!["Live".to_owned()];
        let out = import_file(&d, &file, "Live", &taken, (1920, 1080)).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(v["name"], "Live 2");
        assert_eq!(v["sources"][0]["id"], "wasapi_input_capture");
        assert_eq!(v["sources"][0]["settings"], serde_json::json!({}));
        let img = v["sources"][1]["settings"]["file"].as_str().unwrap();
        assert!(img.ends_with("img.png") && !img.starts_with("./"), "{img}");
        assert_eq!(v["sources"][2]["id"], "monitor_capture");
        assert_eq!(v["sources"][2]["settings"]["capture_cursor"], true);
        assert!(studio_check("{\"name\":\"x\"}").is_none());
    }

    #[test]
    fn profils_nouveau_dupliquer_renommer_importer() {
        let d = tmp("profils");
        let p = new_profile(&d, "Stream").unwrap();
        assert_eq!(
            Config::open(p.join("basic.ini"), OpenType::Existing).unwrap().get_string("General", "Name"),
            Some("Stream")
        );
        std::fs::write(p.join("service.json"), "{}").unwrap();
        let q = duplicate_profile(&d, &p, "Enregistrement").unwrap();
        assert!(q.join("service.json").exists());
        let names: Vec<String> = scan_profiles(&d).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Enregistrement", "Stream"]);
        let r = rename_profile(&d, &q, "Local").unwrap();
        assert!(!q.exists() && r.exists());
        let out = d.join("export");
        export_profile(&p, &out).unwrap();
        assert!(out.join("Stream/basic.ini").exists());
        // Même nom de dossier : refusé comme dans OBS.
        assert!(import_profile(&d, &out.join("Stream"), &scan_profiles(&d)).is_err());
        let set = d.join("user.ini");
        std::fs::write(&set, "[General]\nKeep=1\n").unwrap();
        set_user(&d, &[("Profile", "Local")]).unwrap();
        let c = Config::open(&set, OpenType::Existing).unwrap();
        assert_eq!((c.get_string("General", "Keep"), c.get_string("Basic", "Profile")), (Some("1"), Some("Local")));
    }
}
