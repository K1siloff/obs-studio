//! Importateurs de collections de scènes d'OBS (`frontend/importers`) :
//! OBS Studio, OBS Classic (`.xconfig`), Streamlabs (JSON de
//! `slobs-client`) et XSplit Broadcaster (`.bpres`, XML). Chaque fichier est
//! traduit en collection d'OBS Studio comme le fait OBS, bizarreries
//! comprises (noms dédoublés, nombres, clés vides), puis passe par
//! `TranslateOSStudio` et `TranslatePaths`.

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

static NULL: Value = Value::Null;

/// Programme reconnu (`Importer::Prog`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prog {
    Studio,
    Classic,
    Streamlabs,
    XSplit,
}

impl Prog {
    /// Ordre de `ImportersInit` : le premier qui reconnaît le fichier gagne.
    pub const ALL: [Prog; 4] = [Prog::Studio, Prog::Classic, Prog::Streamlabs, Prog::XSplit];

    /// Libellé de la colonne « Application détectée ».
    pub fn label(self) -> &'static str {
        match self {
            Prog::Studio => "OBS Studio",
            Prog::Classic => "OBS Classic",
            Prog::Streamlabs => "Streamlabs",
            Prog::XSplit => "XSplit Broadcaster",
        }
    }

    fn check(self, path: &Path) -> bool {
        let Some(text) = read_utf8(path) else { return false };
        match self {
            Prog::Studio => crate::manage::studio_check(&text).is_some(),
            Prog::Classic => text.as_bytes().starts_with(b"scenes : {\r\n"),
            Prog::Streamlabs => {
                serde_json::from_str::<Value>(&text).is_ok_and(|v| sv(at(&v, "nodeType")) == "RootNode")
            }
            Prog::XSplit => xsplit_check(&text),
        }
    }

    /// Nom proposé (`Importer::Name`).
    pub fn name(self, path: &Path) -> String {
        match self {
            Prog::Studio => read_utf8(path)
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| sv(at(&v, "name")).to_owned())
                .unwrap_or_default(),
            Prog::Classic => file_name_from_path(&slash(path)),
            Prog::Streamlabs => sl_name(&slash(path)),
            Prog::XSplit => "XSplit Import".into(),
        }
    }
}

/// Chemin comme le donne Qt : barres obliques avant.
fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// `os_quick_read_utf8_file` : contenu sans marque d'ordre des octets.
fn read_utf8(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Some(String::from_utf8_lossy(bytes).into_owned())
}

/// `DetectProgram`
pub fn detect(path: &Path) -> Option<Prog> {
    if !path.exists() {
        return None;
    }
    Prog::ALL.into_iter().find(|p| p.check(path))
}

/// `ImportSC` : la collection traduite, nommée `name` (ou le nom par
/// défaut de l'importateur). `base` : résolution de base (XSplit).
pub fn import(path: &Path, name: &str, base: (u32, u32)) -> Result<Value, String> {
    if !path.exists() {
        return Err("fichier introuvable".into());
    }
    let prog = detect(path).ok_or("fichier non reconnu")?;
    let text = read_utf8(path).ok_or("fichier illisible")?;
    let mut res = match prog {
        Prog::Studio => {
            let mut v = crate::manage::studio_check(&text).ok_or("fichier non reconnu")?;
            let n = if name.is_empty() { "OBS Studio Import" } else { name };
            translate_os_studio(&mut v);
            translate_paths_of(&mut v, path);
            if let Some(o) = v.as_object_mut() {
                o.insert("name".into(), n.into());
            }
            return Ok(v);
        }
        Prog::Streamlabs => {
            let data: Value = serde_json::from_str(&text).map_err(|_| "erreur de conversion")?;
            if sv(at(&data, "nodeType")) != "RootNode" {
                return Err("erreur de conversion".into());
            }
            let n = if name.is_empty() { prog.name(path) } else { name.to_owned() };
            sl_attempt_import(&data, &n)?
        }
        Prog::XSplit => {
            let n = if name.is_empty() { "XSplit Import" } else { name };
            let mut r = xsplit_parse(&text, base);
            r.insert("name".into(), n.into());
            Value::Object(r)
        }
        Prog::Classic => {
            let n = if name.is_empty() { file_name_from_path(&slash(path)) } else { name.to_owned() };
            classic_import(&text, &n).ok_or("erreur de conversion")?
        }
    };
    translate_os_studio(&mut res);
    translate_paths_of(&mut res, path);
    Ok(res)
}

fn translate_os_studio(v: &mut Value) {
    crate::manage::translate_studio(v);
    // `TranslateOSStudio` écrit toujours `sources`.
    if let Some(o) = v.as_object_mut()
        && !o.get("sources").is_some_and(Value::is_array)
    {
        o.insert("sources".into(), Value::Array(Vec::new()));
    }
}

/// `TranslatePaths(res, QDir::cleanPath(dir.filePath("..")))`
fn translate_paths_of(v: &mut Value, path: &Path) {
    let root = path.parent().map(slash).unwrap_or_default();
    crate::manage::translate_paths(v, &root);
}

/// Dossiers où chercher les collections des autres logiciels.
#[derive(Clone, Debug)]
pub struct Roots {
    /// `%APPDATA%` (`os_get_config_path`).
    pub config: PathBuf,
    /// `%PROGRAMDATA%` (`os_get_program_data_path`).
    pub program_data: PathBuf,
}

impl Roots {
    pub fn system() -> Option<Self> {
        Some(Self {
            config: std::env::var_os("APPDATA")?.into(),
            program_data: std::env::var_os("ProgramData").unwrap_or_else(|| "C:\\ProgramData".into()).into(),
        })
    }
}

fn dir_files(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    names
}

/// `ImportersFindFiles` : collections d'OBS Classic, de Streamlabs et de
/// XSplit à leurs emplacements habituels.
pub fn find_files(roots: &Roots) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let classic = roots.config.join("OBS").join("sceneCollection");
    for n in dir_files(&classic) {
        if n.len() >= 8 && n.find(".xconfig") == Some(n.len() - 8) {
            out.push(classic.join(n));
        }
    }
    let sl = roots.config.join("slobs-client").join("SceneCollections");
    for n in dir_files(&sl) {
        // `find_last_of(".json")` : le dernier caractère est l'un de « .json ».
        if n != "manifest.json" && n.ends_with(['.', 'j', 's', 'o', 'n']) {
            out.push(sl.join(n));
        }
    }
    let xs = roots.program_data.join("SplitMediaLabs").join("XSplit").join("Presentation2.0");
    if dir_files(&xs).iter().any(|n| n == "Placements.bpres") {
        out.push(xs.join("Placements.bpres"));
    }
    out
}

// ------------------------------------------------------------ json11

fn at<'a>(v: &'a Value, k: &str) -> &'a Value {
    v.get(k).unwrap_or(&NULL)
}

/// `string_value`
fn sv(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// `number_value`
fn nv(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// Conversion `(int)` d'un double (hors limites : 0x80000000, comme x86).
fn c_int(x: f64) -> i32 {
    if x.is_nan() || x >= 2_147_483_648.0 || x <= -2_147_483_649.0 { i32::MIN } else { x as i32 }
}

/// `int_value`
fn iv(v: &Value) -> i32 {
    match v.as_i64() {
        Some(i) => i as i32,
        None => c_int(nv(v)),
    }
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn objm(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// `operator[]` d'un `Json::object` : la clé absente est créée (nulle).
fn entry<'a>(m: &'a mut Map<String, Value>, k: &str) -> &'a mut Value {
    m.entry(k.to_owned()).or_insert(Value::Null)
}

// ------------------------------------------------------------ chemins

/// `GetFilenameFromPath` (Windows), sans extension.
fn file_name_from_path(path: &str) -> String {
    let b = path.as_bytes();
    let last = |c: u8| b.iter().rposition(|&x| x == c);
    let fwd = last(b'/');
    // `pos == -1 || pos < find_last_of('/')` (npos est le plus grand).
    let pos = match last(b'\\') {
        Some(p) if fwd.is_none_or(|f| p >= f) => Some(p),
        _ => fwd,
    };
    let start = pos.map_or(0, |p| p + 1);
    let ext = last(b'.');
    match (ext, pos) {
        (Some(e), Some(p)) if e < p => path[start..].to_owned(),
        (Some(e), _) if e >= start => path[start..e].to_owned(),
        (Some(e), None) => path[..e].to_owned(),
        _ => path[start..].to_owned(),
    }
}

/// `GetFolderFromPath` (Windows), séparateur final compris.
fn folder_from_path(path: &str) -> String {
    let b = path.as_bytes();
    let last = |c: u8| b.iter().rposition(|&x| x == c);
    let fwd = last(b'/');
    let pos = match last(b'\\') {
        Some(p) if fwd.is_none_or(|f| p >= f) => Some(p),
        _ => fwd,
    };
    pos.map_or(String::new(), |p| path[..=p].to_owned())
}

/// `ReadLine` : une ligne (`\r\n` devenu `\n`) ; la dernière ligne sans fin
/// de ligne n'est jamais rendue.
fn read_line(s: &mut String) -> String {
    if s.contains("\r\n") {
        *s = s.replace("\r\n", "\n");
    }
    let b = s.as_bytes();
    let pos = b.iter().position(|&c| c == b'\n').or_else(|| b.iter().position(|&c| c == 0xFF || c == 0));
    let Some(pos) = pos else { return String::new() };
    let line = String::from_utf8_lossy(&b[..pos]).into_owned();
    *s = String::from_utf8_lossy(&b[pos + 1..]).into_owned();
    line
}

// ------------------------------------------------------------ Streamlabs

fn sl_translate_key(k: &str) -> String {
    if k.is_empty() {
        return "IGNORE".into();
    }
    if k.starts_with("Numpad") && k.len() == 7 {
        return format!("OBS_KEY_NUM{}", &k[6..]);
    } else if let Some(r) = k.strip_prefix("Key") {
        return format!("OBS_KEY_{r}");
    } else if let Some(r) = k.strip_prefix("Digit") {
        return format!("OBS_KEY_{r}");
    } else if k.starts_with('F') && k.len() < 4 {
        return format!("OBS_KEY_{k}");
    }
    let t = match k {
        "Backquote" => "OBS_KEY_ASCIITILDE",
        "Backspace" => "OBS_KEY_BACKSPACE",
        "Tab" => "OBS_KEY_TAB",
        "Space" => "OBS_KEY_SPACE",
        "Period" => "OBS_KEY_PERIOD",
        "Slash" => "OBS_KEY_SLASH",
        "Backslash" => "OBS_KEY_BACKSLASH",
        "Minus" => "OBS_KEY_MINUS",
        "Comma" => "OBS_KEY_COMMA",
        "Plus" => "OBS_KEY_PLUS",
        "Quote" => "OBS_KEY_APOSTROPHE",
        "Semicolon" => "OBS_KEY_SEMICOLON",
        "NumpadSubtract" => "OBS_KEY_NUMMINUS",
        "NumpadAdd" => "OBS_KEY_NUMPLUS",
        "NumpadDecimal" => "OBS_KEY_NUMPERIOD",
        "NumpadDivide" => "OBS_KEY_NUMSLASH",
        "NumpadMultiply" => "OBS_KEY_NUMASTERISK",
        "Enter" => "OBS_KEY_RETURN",
        "CapsLock" => "OBS_KEY_CAPSLOCK",
        "NumLock" => "OBS_KEY_NUMLOCK",
        "ScrollLock" => "OBS_KEY_SCROLLLOCK",
        "Pause" => "OBS_KEY_PAUSE",
        "Insert" => "OBS_KEY_INSERT",
        "Home" => "OBS_KEY_HOME",
        "End" => "OBS_KEY_END",
        "Escape" => "OBS_KEY_ESCAPE",
        "Delete" => "OBS_KEY_DELETE",
        "ArrowUp" => "OBS_KEY_UP",
        "ArrowDown" => "OBS_KEY_DOWN",
        "ArrowLeft" => "OBS_KEY_LEFT",
        "ArrowRight" => "OBS_KEY_RIGHT",
        "PageUp" => "OBS_KEY_PAGEUP",
        "PageDown" => "OBS_KEY_PAGEDOWN",
        "BracketLeft" => "OBS_KEY_BRACKETLEFT",
        "BracketRight" => "OBS_KEY_BRACKETRIGHT",
        _ => "",
    };
    t.into()
}

fn sl_translate_hotkey(hotkey: &Value, source: &str) -> String {
    match sv(at(hotkey, "actionName")) {
        "TOGGLE_SOURCE_VISIBILITY_SHOW" => format!("libobs.show_scene_item.{source}"),
        "TOGGLE_SOURCE_VISIBILITY_HIDE" => format!("libobs.hide_scene_item.{source}"),
        "SWITCH_TO_SCENE" => "OBSBasic.SelectScene".into(),
        "TOGGLE_MUTE" => "libobs.mute".into(),
        "TOGGLE_UNMUTE" => "libobs.unmute".into(),
        "PUSH_TO_MUTE" => "libobs.push-to-mute".into(),
        "PUSH_TO_TALK" => "libobs.push-to-talk".into(),
        "GAME_CAPTURE_HOTKEY_START" => "hotkey_start".into(),
        "GAME_CAPTURE_HOTKEY_STOP" => "hotkey_stop".into(),
        _ => String::new(),
    }
}

fn name_exists(sources: &[Value], name: &str) -> bool {
    sources.iter().any(|s| sv(at(s, "name")) == name)
}

fn sl_source_name_from_id(root: &Value, sources: &[Value], id: &str) -> String {
    if let Some(s) = sources.iter().find(|s| sv(at(s, "sl_id")) == id) {
        return sv(at(s, "name")).to_owned();
    }
    for item in arr(at(at(root, "scenes"), "items")) {
        if sv(at(item, "id")) == id {
            let name = sv(at(item, "name"));
            let mut copy = 1;
            let mut out = name.to_owned();
            while name_exists(sources, &out) {
                out = format!("{name}({copy})");
                copy += 1;
            }
            return out;
        }
    }
    String::new()
}

fn sl_hotkey_bindings(out: &mut Map<String, Value>, in_hotkeys: &Value, name: &str) {
    for hotkey in arr(in_hotkeys) {
        let hotkey_name = sl_translate_hotkey(hotkey, name);
        let mut out_hotkey = Vec::new();
        for binding in arr(at(hotkey, "bindings")) {
            let m = at(binding, "modifiers");
            let key = sl_translate_key(sv(at(binding, "key")));
            if key == "IGNORE" {
                continue;
            }
            out_hotkey.push(json!({
                "control": at(m, "ctrl"), "shift": at(m, "shift"), "command": at(m, "meta"),
                "alt": at(m, "alt"), "key": key,
            }));
        }
        out.insert(hotkey_name, Value::Array(out_hotkey));
    }
}

fn sl_scene_items(root: &Value, out_sources: &[Value], scene: &mut Map<String, Value>, items: &[Value]) {
    let mut length = 0;
    let mut hotkeys = objm(entry(scene, "hotkeys"));
    let mut out_items = Vec::new();
    for item in items {
        let crop = at(item, "crop");
        let name = sl_source_name_from_id(root, out_sources, sv(at(item, "sourceId")));
        sl_hotkey_bindings(&mut hotkeys, at(at(item, "hotkeys"), "items"), &name);
        out_items.push(json!({
            "name": name,
            "id": length,
            "pos": {"x": at(item, "x"), "y": at(item, "y")},
            "scale": {"x": at(item, "scaleX"), "y": at(item, "scaleY")},
            "rot": at(item, "rotation"),
            "visible": at(item, "visible"),
            "crop_top": at(crop, "top"),
            "crop_bottom": at(crop, "bottom"),
            "crop_left": at(crop, "left"),
            "crop_right": at(crop, "right"),
        }));
        length += 1;
    }
    scene.insert("hotkeys".into(), Value::Object(hotkeys));
    scene.insert("settings".into(), json!({"items": out_items, "id_counter": length}));
}

fn sl_screen_capture(s: &mut Map<String, Value>, kind: &mut String) -> Result<(), String> {
    let info = sv(entry(s, "capture_source_list")).to_owned();
    let pos = info.find(':');
    let subtype = &info[..pos.unwrap_or(info.len())];
    match subtype {
        "game" => *kind = "game_capture".into(),
        "monitor" => {
            *kind = "monitor_capture".into();
            // `substr(pos)` : deux-points compris ; sans deux-points, OBS lève
            // une exception.
            let p = pos.ok_or("erreur de conversion")?;
            s.insert("monitor".into(), info[p..].into());
        }
        "window" => {
            *kind = "window_capture".into();
            let cursor = entry(s, "capture_cursor").clone();
            s.insert("cursor".into(), cursor);
            let line = sv(entry(s, "capture_window_line")).to_owned();
            s.insert("window".into(), line.into());
            s.insert("capture_cursor".into(), Value::Null);
        }
        _ => {}
    }
    for k in [
        "auto_capture_rules_path",
        "auto_placeholder_image",
        "auto_placeholder_message",
        "capture_source_list",
        "capture_window_line",
    ] {
        s.insert(k.into(), Value::Null);
    }
    Ok(())
}

fn sl_filters(filters: &Value) -> Vec<Value> {
    arr(at(filters, "items"))
        .iter()
        .map(|f| {
            let mut filter = objm(f);
            let kind = sv(entry(&mut filter, "type")).to_owned();
            filter.insert("id".into(), kind.into());
            Value::Object(filter)
        })
        .collect()
}

fn dedupe(sources: &[Value], name: &str) -> String {
    let mut copy = 1;
    let mut out = name.to_owned();
    while name_exists(sources, &out) {
        out = format!("{name}({copy})");
        copy += 1;
    }
    out
}

fn sl_attempt_import(root: &Value, name: &str) -> Result<Value, String> {
    let mut out_sources: Vec<Value> = Vec::new();
    for source in arr(at(at(root, "sources"), "items")) {
        let sync_in = at(source, "syncOffset");
        let sync = c_int(nv(at(sync_in, "sec")) * 1_000_000_000.0 + nv(at(sync_in, "nsec")));
        let mut out_hotkeys = Map::new();
        sl_hotkey_bindings(&mut out_hotkeys, at(at(source, "hotkeys"), "items"), "");
        let out_name = dedupe(&out_sources, sv(at(source, "name")));
        let mut kind = sv(at(source, "type")).to_owned();
        let mut settings = objm(at(source, "settings"));
        if kind == "screen_capture" {
            sl_screen_capture(&mut settings, &mut kind)?;
        }
        out_sources.push(json!({
            "filters": sl_filters(at(source, "filters")),
            "hotkeys": out_hotkeys,
            "id": kind,
            "sl_id": sv(at(source, "id")),
            "settings": settings,
            "sync": sync,
            "volume": nv(at(source, "volume")),
            "muted": at(source, "muted").as_bool().unwrap_or(false),
            "name": out_name,
            "monitoring_type": iv(at(source, "monitoringType")),
        }));
    }
    let mut scene_name = String::new();
    for scene in arr(at(at(root, "scenes"), "items")) {
        let mut out_hotkeys = Map::new();
        sl_hotkey_bindings(&mut out_hotkeys, at(at(scene, "hotkeys"), "items"), "");
        let out_name = dedupe(&out_sources, sv(at(scene, "name")));
        if scene_name.is_empty() {
            scene_name = out_name.clone();
        }
        let mut out = json!({
            "filters": sl_filters(at(scene, "filters")),
            "hotkeys": out_hotkeys,
            "id": "scene",
            "sl_id": sv(at(scene, "id")),
            "settings": at(scene, "settings"),
            "volume": 1.0,
            "name": out_name,
            "private_settings": {},
        });
        let items = arr(at(at(scene, "sceneItems"), "items")).to_vec();
        if let Some(o) = out.as_object_mut() {
            sl_scene_items(root, &out_sources, o, &items);
        }
        out_sources.push(out);
    }
    let t_id = sv(at(at(root, "transitions"), "defaultTransitionId"));
    let mut transition_name = String::new();
    let mut out_transitions = Vec::new();
    for t in arr(at(at(root, "transitions"), "transitions")) {
        let name = sv(at(t, "name"));
        if sv(at(t, "id")) == t_id {
            transition_name = name.to_owned();
        }
        out_transitions.push(json!({
            "id": at(t, "type"), "settings": at(t, "settings"), "name": name, "duration": iv(at(t, "duration")),
        }));
    }
    Ok(json!({
        "sources": out_sources,
        "transitions": out_transitions,
        "current_scene": scene_name,
        "current_program_scene": scene_name,
        "current_transition": transition_name,
        "name": if name.is_empty() { "Streamlabs Import" } else { name },
    }))
}

/// `SLImporter::Name` : nom de la collection dans `manifest.json`.
fn sl_name(path: &str) -> String {
    let manifest = format!("{}manifest.json", folder_from_path(path));
    let id = file_name_from_path(path);
    let Some(text) = read_utf8(Path::new(&manifest)) else { return "Unknown Streamlabs Import".into() };
    let Ok(data) = serde_json::from_str::<Value>(&text) else { return String::new() };
    arr(at(&data, "collections"))
        .iter()
        .find(|c| sv(at(c, "id")) == id)
        .map_or("Unknown Streamlabs Import".into(), |c| sv(at(c, "name")).to_owned())
}

// ------------------------------------------------------------ XSplit

fn xsplit_check(text: &str) -> bool {
    let mut pos = text.to_owned();
    let mut line = read_line(&mut pos);
    while !line.is_empty() {
        if line.starts_with("<?xml") {
            line = read_line(&mut pos);
        } else {
            return line.starts_with("<configuration");
        }
    }
    false
}

/// `hex_string_to_int` (majuscules seulement, comme OBS).
fn hex_string_to_int(s: &str) -> i32 {
    let s = s.strip_prefix('#').unwrap_or(s);
    let mut res: i32 = 0;
    for c in s.bytes() {
        res = res.wrapping_mul(16);
        let d = if c.is_ascii_digit() { i32::from(c - b'0') } else { i32::from(c) - i32::from(b'A') + 10 };
        res = res.wrapping_add(d);
    }
    res
}

/// `QString::toDouble` / `toInt` : blancs ignorés, 0 si invalide.
fn q_double(s: &str) -> f64 {
    s.trim().parse().ok().filter(|x: &f64| x.is_finite()).unwrap_or(0.0)
}

fn q_int(s: &str) -> i32 {
    s.trim().parse().unwrap_or(0)
}

/// Nœuds enfants comme les voit `QDomDocument` (pas de texte fait de blancs).
fn dom_children<'a, 'i>(n: roxmltree::Node<'a, 'i>) -> Vec<roxmltree::Node<'a, 'i>> {
    n.children().filter(|c| !(c.is_text() && c.text().is_some_and(|t| t.trim().is_empty()))).collect()
}

fn attr<'a>(n: &roxmltree::Node<'a, '_>, k: &str) -> &'a str {
    n.attribute(k).unwrap_or("")
}

/// Attributs de l'élément racine d'un petit document XML (vide si invalide).
fn xml_root_attrs(text: &str) -> Vec<(String, String)> {
    roxmltree::Document::parse(text)
        .map(|d| d.root_element().attributes().map(|a| (a.name().to_owned(), a.value().to_owned())).collect())
        .unwrap_or_default()
}

fn get_attr(attrs: &[(String, String)], k: &str) -> String {
    attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default()
}

fn xsplit_text(config: &str) -> Map<String, Value> {
    let start = config.find("*{").map_or(0, |s| s + 1);
    let config = config[start..].replace('\\', "/");
    let Ok(data) = serde_json::from_str::<Value>(&config) else { return Map::new() };
    let out = match sv(at(&data, "outline")) {
        "thick" => 20,
        "thicker" => 40,
        "thinner" => 5,
        "thin" => 10,
        _ => 0,
    };
    let mut valign = sv(at(&data, "vertAlign")).to_owned();
    if valign == "middle" {
        valign = "center".into();
    }
    objm(&json!({
        "text": at(&data, "text"),
        "font": {"face": at(&data, "fontStyle"), "size": 200},
        "outline": out > 0,
        "outline_size": out,
        "outline_color": hex_string_to_int(sv(at(&data, "outlineColor"))),
        "color": hex_string_to_int(sv(at(&data, "color"))),
        "align": at(&data, "textAlign"),
        "valign": valign,
        "alpha": at(&data, "opacity"),
    }))
}

fn xsplit_playlist(playlist: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut p = playlist;
    loop {
        let path = p.find('*').map_or(p, |e| &p[..e]);
        out.push(json!({"value": path}));
        let Some(next) = p.find('|') else { break };
        p = &p[next + 1..];
    }
    out
}

fn xsplit_slideshow(config: &str) -> Map<String, Value> {
    let Some(start) = config.find("images\":[") else { return Map::new() };
    let config = config[start + 8..].replace("\\\\", "/");
    let Some(end) = config.find(']') else { return Map::new() };
    let Ok(files) = serde_json::from_str::<Value>(&config[..=end]) else { return Map::new() };
    let files_out: Vec<Value> = arr(&files).iter().map(|f| json!({"value": sv(f)})).collect();
    let rest = &config[end + 1..];
    let mut chars = rest.chars();
    if chars.next().is_none() {
        return Map::new();
    }
    let options = format!("{{{}", chars.as_str());
    let Ok(opt) = serde_json::from_str::<Value>(&options) else { return Map::new() };
    objm(&json!({
        "randomize": at(&opt, "random"),
        "slide_time": nv(at(&opt, "delay")) * 1000.0 + 700.0,
        "files": files_out,
    }))
}

fn source_with_id<'a>(id: &str, sources: &'a [Value]) -> &'a Value {
    sources.iter().find(|s| sv(at(s, "src_id")) == id).unwrap_or(&NULL)
}

fn xsplit_items(nodes: &[roxmltree::Node], items: &mut Vec<Value>, sources: &mut Vec<Value>, base: (u32, u32)) {
    for item in nodes {
        let srcid = attr(item, "srcid");
        let vol = q_double(attr(item, "volume"));
        let kind = q_int(attr(item, "type"));
        let exists = source_with_id(srcid, sources);
        let name = if !exists.is_null() {
            sv(at(exists, "name")).to_owned()
        } else {
            let mut name = attr(item, "cname").to_owned();
            if name.is_empty() {
                name = attr(item, "name").to_owned();
            }
            let mut temp = name.clone();
            let mut x = 0;
            while name_exists(sources, &temp) {
                temp = format!("{name} {x}");
                x += 1;
            }
            let name = temp;
            let mut settings = Map::new();
            let mut source = objm(&json!({"name": name, "src_id": srcid, "volume": vol}));
            let mut skip = None;
            match kind {
                1 => xsplit_media(item, &mut source, &mut settings),
                2 => {
                    let audio = attr(item, "itemaudio");
                    if audio.is_empty() {
                        source.insert("id".into(), "dshow_input".into());
                    } else {
                        source.insert("id".into(), "wasapi_input_capture".into());
                        let dev = audio.find("\\wave:").map_or(5, |p| p + 6);
                        let rest: String = audio.chars().skip(dev).collect();
                        settings.insert("device_id".into(), format!("{{0.0.1.00000000}}.{rest}").to_lowercase().into());
                    }
                }
                4 => {
                    source.insert("id".into(), "image_source".into());
                    settings.insert("file".into(), attr(item, "item").replace('\\', "/").into());
                }
                5 => {
                    let o = xml_root_attrs(attr(item, "item"));
                    if !get_attr(&o, "desktop").is_empty() {
                        source.insert("id".into(), "monitor_capture".into());
                        settings.insert("capture_cursor".into(), (q_int(attr(item, "ScrCapShowMouse")) == 1).into());
                    } else {
                        source.insert("id".into(), "window_capture".into());
                        let exec = get_attr(&o, "module");
                        let window = get_attr(&o, "window");
                        let mut class = get_attr(&o, "class");
                        let tail = exec.rfind('\\').map_or(exec.as_str(), |p| &exec[p + 1..]);
                        if class.is_empty() {
                            class = "class".into();
                        }
                        settings.insert("window".into(), format!("{window}:{class}:{tail}").into());
                        settings.insert("priority".into(), 2.into());
                    }
                }
                7 => {
                    let opt = attr(item, "item").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"");
                    let o = xml_root_attrs(&opt);
                    // `QString res = name = "::" + exec;`
                    let res = format!("::{}", get_attr(&o, "imagename"));
                    source.insert("id".into(), "game_capture".into());
                    settings.insert("window".into(), res.into());
                    settings.insert("capture_mode".into(), "window".into());
                }
                8 => {
                    let plugin = attr(item, "item");
                    if plugin.starts_with("html:plugin:imageslideshowplg*") {
                        source.insert("id".into(), "slideshow".into());
                        settings = xsplit_slideshow(plugin);
                    } else if plugin.starts_with("html:plugin:titleplg") {
                        source.insert("id".into(), "text_gdiplus".into());
                        settings = xsplit_text(plugin);
                    } else if plugin.starts_with("http") {
                        source.insert("id".into(), "browser_source".into());
                        let url = plugin.find('*').map_or(plugin, |e| &plugin[..e]);
                        settings.insert("url".into(), url.into());
                    }
                }
                11 => skip = Some(sv(at(source_with_id(attr(item, "item"), sources), "name")).to_owned()),
                _ => {}
            }
            match skip {
                Some(n) => n,
                None => {
                    source.insert("settings".into(), Value::Object(settings));
                    sources.push(Value::Object(source));
                    name
                }
            }
        };
        let (w, h) = (f64::from(base.0 as i32), f64::from(base.1 as i32));
        let left = q_double(attr(item, "pos_left"));
        let right = q_double(attr(item, "pos_right"));
        let top = q_double(attr(item, "pos_top"));
        let bottom = q_double(attr(item, "pos_bottom"));
        items.push(json!({
            "bounds_type": 2,
            "pos": {"x": left * w, "y": top * h},
            "bounds": {"x": (right - left) * w, "y": (bottom - top) * h},
            "name": name,
            "visible": attr(item, "visible") == "1",
        }));
    }
}

fn xsplit_media(item: &roxmltree::Node, source: &mut Map<String, Value>, settings: &mut Map<String, Value>) {
    let playlist = attr(item, "FilePlaylist");
    if !playlist.is_empty() {
        source.insert("id".into(), "vlc_source".into());
        settings.insert("playlist".into(), Value::Array(xsplit_playlist(playlist)));
        if attr(item, "OpWhenFinished") == "2" {
            settings.insert("loop".into(), true.into());
        }
        return;
    }
    let url = attr(item, "item");
    match url.find("://") {
        Some(sep) => {
            if &url[..sep] == "smlndi" {
                source.insert("id".into(), "ndi_source".into());
            } else {
                source.insert("id".into(), "ffmpeg_source".into());
                let input = url.find('\\').map_or(url, |i| &url[..i]);
                settings.insert("input".into(), input.into());
                settings.insert("is_local_file".into(), false.into());
            }
        }
        None => {
            source.insert("id".into(), "ffmpeg_source".into());
            settings.insert("local_file".into(), url.replace('\\', "/").into());
            settings.insert("is_local_file".into(), true.into());
        }
    }
}

fn xsplit_parse(text: &str, base: (u32, u32)) -> Map<String, Value> {
    let doc = roxmltree::Document::parse(text).ok();
    let children = doc.as_ref().map(|d| dom_children(d.root_element())).unwrap_or_default();
    let mut sources: Vec<Value> = Vec::new();
    let mut first = String::new();
    for n in &children {
        if n.is_element() && n.tag_name().name() == "placement" {
            let name = attr(n, "name");
            if first.is_empty() {
                first = name.to_owned();
            }
            sources.push(json!({"id": "scene", "name": name, "src_id": attr(n, "id")}));
        }
    }
    // Comme OBS : la i-ème scène lit le i-ème nœud enfant, quel qu'il soit.
    for i in 0..sources.len() {
        let mut items = Vec::new();
        let nodes = children.get(i).map(|n| dom_children(*n)).unwrap_or_default();
        xsplit_items(&nodes, &mut items, &mut sources, base);
        let count = items.len() as i32;
        if let Some(o) = sources[i].as_object_mut() {
            o.insert("settings".into(), json!({"items": items, "id_counter": count}));
        }
    }
    objm(&json!({"sources": sources, "current_scene": first, "current_program_scene": first}))
}

// ------------------------------------------------------------ OBS Classic

const OBS_FONT_BOLD: i32 = 1 << 0;
const OBS_FONT_ITALIC: i32 = 1 << 1;
const OBS_FONT_UNDERLINE: i32 = 1 << 2;

fn red_blue_swap(color: i32) -> i32 {
    let r = color / 256 / 256;
    let b = color % 256;
    color.wrapping_sub(r.wrapping_mul(65536)).wrapping_sub(b).wrapping_add(b.wrapping_mul(65536)).wrapping_add(r)
}

/// `color = red_blue_swap(x) + 4278190080` rangé dans un `int`.
fn classic_color(x: i32) -> i32 {
    (i64::from(red_blue_swap(x)) + 4_278_190_080) as i32
}

/// `QByteArray::fromBase64` : les caractères invalides sont ignorés.
fn from_base64(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let d = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        buf = (buf << 6) | u32::from(d);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

fn classic_scene_item(input: &Value, source: &Value) -> Map<String, Value> {
    let mut item = Map::new();
    item.insert("name".into(), at(source, "name").clone());
    item.insert("crop_top".into(), iv(at(input, "crop.top")).into());
    item.insert("crop_bottom".into(), iv(at(input, "crop.bottom")).into());
    item.insert("crop_left".into(), iv(at(input, "crop.left")).into());
    item.insert("crop_right".into(), iv(at(input, "crop.right")).into());
    item.insert("pos".into(), json!({"x": iv(at(input, "x")), "y": iv(at(input, "y"))}));
    item.insert("bounds".into(), json!({"x": iv(at(input, "cx")), "y": iv(at(input, "cy"))}));
    item.insert("bounds_type".into(), 2.into());
    item.insert("visible".into(), true.into());
    item
}

fn classic_source(input: &Value, sources: &[Value]) -> Map<String, Value> {
    let id = sv(at(input, "class"));
    let name = sv(at(input, "name"));
    if id == "GlobalSource"
        && let Some(s) = sources.iter().find(|s| sv(at(s, "name")) == name)
    {
        let mut obj = objm(s);
        obj.insert("preexist".into(), true.into());
        return obj;
    }
    let d = at(input, "data");
    let mut settings = Map::new();
    let mut out = Map::new();
    let mut i = 0;
    let mut new_name = name.to_owned();
    while name_exists(sources, &new_name) {
        i += 1;
        new_name = format!("{name}{i}");
    }
    out.insert("name".into(), new_name.into());
    let int = |k: &str| Value::from(iv(at(d, k)));
    let boolean = |k: &str| Value::from(iv(at(d, k)) == 1);
    match id {
        "TextSource" => {
            out.insert("id".into(), "text_gdiplus".into());
            settings.insert("color".into(), classic_color(iv(at(d, "color")).wrapping_add(16_777_216)).into());
            settings
                .insert("bk_color".into(), classic_color(iv(at(d, "backgroundColor")).wrapping_add(16_777_216)).into());
            settings.insert(
                "outline_color".into(),
                classic_color(iv(at(d, "outlineColor")).wrapping_add(16_777_216)).into(),
            );
            settings.insert("text".into(), at(d, "text").clone());
            settings.insert("bk_opacity".into(), int("backgroundOpacity"));
            settings.insert("vertical".into(), boolean("vertical"));
            settings.insert("opacity".into(), int("textOpacity"));
            settings.insert("outline".into(), boolean("useOutline"));
            settings.insert("outline_opacity".into(), int("outlineOpacity"));
            settings.insert("outline_size".into(), int("outlineSize"));
            settings.insert("extents".into(), boolean("useTextExtents"));
            settings.insert("extents_cx".into(), int("extentWidth"));
            settings.insert("extents_cy".into(), int("extentHeight"));
            settings.insert("read_from_file".into(), boolean("mode"));
            settings.insert("extents_wrap".into(), boolean("wrap"));
            settings.insert("file".into(), sv(at(d, "file")).replace("\\\\", "/").into());
            let align = match iv(at(d, "align")) {
                0 => "left",
                1 => "center",
                _ => "right",
            };
            settings.insert("align".into(), align.into());
            let bold = iv(at(d, "bold")) == 1;
            let italic = iv(at(d, "italic")) == 1;
            let underline = iv(at(d, "underline")) == 1;
            let mut flags = if bold { OBS_FONT_BOLD } else { 0 };
            flags |= if italic { OBS_FONT_ITALIC } else { 0 };
            flags |= if underline { OBS_FONT_UNDERLINE } else { 0 };
            let style = match (bold, italic) {
                (true, true) => "Bold Italic",
                (true, false) => "Bold",
                (false, true) => "Italic",
                _ => "Regular",
            };
            settings.insert(
                "font".into(),
                json!({"flags": flags, "size": iv(at(d, "fontSize")), "face": at(d, "font"), "style": style}),
            );
        }
        "MonitorCaptureSource" => {
            out.insert("id".into(), "monitor_capture".into());
            settings.insert("monitor".into(), int("monitor"));
            settings.insert("capture_cursor".into(), boolean("captureMouse"));
        }
        "BitmapImageSource" => {
            out.insert("id".into(), "image_source".into());
            settings.insert("file".into(), sv(at(d, "path")).replace("\\\\", "/").into());
        }
        "BitmapTransitionSource" => {
            out.insert("id".into(), "slideshow".into());
            let files = at(d, "bitmap");
            let files = if files.is_array() { files.clone() } else { Value::Array(vec![files.clone()]) };
            settings.insert("files".into(), files);
        }
        "WindowCaptureSource" => {
            out.insert("id".into(), "window_capture".into());
            let win = sv(at(d, "window")).replace('/', "\\\\").replace(':', "#3A");
            let class = sv(at(d, "windowClass")).replace(':', "#3A");
            settings.insert("window".into(), format!("{win}:{class}:").into());
            settings.insert("priority".into(), 0.into());
        }
        "CLRBrowserSource" => {
            out.insert("id".into(), "browser_source".into());
            let dec = from_base64(sv(at(d, "sourceSettings")));
            let Ok(browser) = serde_json::from_slice::<Value>(&dec) else { return Map::new() };
            settings.insert("css".into(), at(&browser, "CSS").clone());
            settings.insert("height".into(), iv(at(&browser, "Height")).into());
            settings.insert("width".into(), iv(at(&browser, "Width")).into());
            settings.insert("url".into(), at(&browser, "Url").clone());
        }
        "DeviceCapture" => {
            out.insert("id".into(), "dshow_input".into());
            let (dev_id, dev_name) = (sv(at(d, "deviceID")), sv(at(d, "deviceName")));
            settings.insert("video_device_id".into(), format!("{dev_name}:{dev_id}").into());
            let (w, h) = (iv(at(d, "resolutionWidth")), iv(at(d, "resolutionHeight")));
            settings.insert("resolution".into(), format!("{w}x{h}").into());
        }
        "GraphicsCapture" => {
            // OBS n'écrit pas d'`id` ici.
            let mode = if iv(at(d, "useHotkey")) == 1 { "hotkey" } else { "window" };
            settings.insert("capture_mode".into(), mode.into());
            let (class, exec) = (sv(at(d, "windowClass")), sv(at(d, "executable")));
            settings.insert("window".into(), format!(":{class}:{exec}").into());
            settings.insert("capture_cursor".into(), boolean("captureMouse"));
        }
        _ => {}
    }
    out.insert("settings".into(), Value::Object(settings));
    out
}

fn classic_translate(input: &Value) -> Value {
    let mut out_sources: Vec<Value> = Vec::new();
    for g in arr(at(input, "globals")) {
        let s = classic_source(g, &out_sources);
        out_sources.push(Value::Object(s));
    }
    let mut first = String::new();
    for scene in arr(at(input, "scenes")) {
        if first.is_empty() {
            first = sv(at(scene, "name")).to_owned();
        }
        let mut items = Vec::new();
        let sources = arr(at(scene, "sources"));
        for x in (1..=sources.len()).rev() {
            let source = &sources[x - 1];
            let out_source = classic_source(source, &out_sources);
            let mut item = classic_scene_item(source, &Value::Object(out_source.clone()));
            item.insert("id".into(), ((x - 1) as i32).into());
            items.push(Value::Object(item));
            if !out_source.contains_key("preexist") {
                out_sources.push(Value::Object(out_source));
            }
        }
        let count = items.len() as i32;
        out_sources.push(json!({
            "id": "scene", "name": at(scene, "name"), "settings": {"items": items, "id_counter": count},
        }));
    }
    json!({
        "current_scene": first, "current_program_scene": first, "sources": out_sources, "name": at(input, "name"),
    })
}

/// Sous-chaîne à la `std::string::substr` (`None` : exception d'OBS).
fn substr(s: &str, pos: usize, n: usize) -> Option<String> {
    let b = s.as_bytes();
    if pos > b.len() {
        return None;
    }
    let end = pos.saturating_add(n).min(b.len());
    Some(String::from_utf8_lossy(&b[pos..end]).into_owned())
}

fn byte_at(s: &str, i: usize) -> u8 {
    s.as_bytes().get(i).copied().unwrap_or(0)
}

fn skip_spaces(s: &str) -> usize {
    s.bytes().take_while(|&c| c == b' ').count()
}

/// `atoi`
fn atoi(s: &str) -> i32 {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let mut v: i64 = 0;
    for c in digits.bytes().take_while(u8::is_ascii_digit) {
        v = (v * 10 + i64::from(c - b'0')).min(i64::from(u32::MAX) + 1);
    }
    let v = if neg { -v } else { v };
    v as i32
}

/// `atof` : le plus long préfixe qui forme un nombre.
fn atof(s: &str) -> f64 {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let b = t.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let s = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i > s
    };
    let mut any = digits(&mut i);
    if b.get(i) == Some(&b'.') {
        i += 1;
        any |= digits(&mut i);
    }
    if !any {
        return 0.0;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if digits(&mut j) {
            i = j;
        }
    }
    t[..i].parse().unwrap_or(0.0)
}

fn create_string_obj(data: &str, arr: &mut Vec<Value>) {
    arr.push(json!({"value": data.replace("\\\\", "/")}));
}

fn create_data_item(out: &mut Map<String, Value>, line: &str) -> Option<()> {
    let colon = line.find(':').unwrap_or(usize::MAX);
    let end_pos = colon.wrapping_sub(1);
    if end_pos == usize::MAX {
        return Some(());
    }
    let start = skip_spaces(line);
    let name = substr(line, start, end_pos.wrapping_sub(start))?;
    let first = substr(line, end_pos.wrapping_add(3), usize::MAX)?;
    let c = byte_at(&first, 0);
    let append = |out: &mut Map<String, Value>, value: &str| {
        if let Some(old) = out.get(&name) {
            let mut a = arr(old).to_vec();
            if let Some(s) = old.as_str() {
                a = Vec::new();
                create_string_obj(s, &mut a);
            }
            create_string_obj(value, &mut a);
            out.insert(name.clone(), Value::Array(a));
        } else {
            out.insert(name.clone(), value.replace("\\\\", "/").into());
        }
    };
    if c.is_ascii_alphabetic() || c == b'\\' || c == b'/' {
        append(out, &first);
    } else if c == b'"' {
        let s = substr(&first, 1, first.len().wrapping_sub(2))?;
        append(out, &s);
    } else if first.contains('.') {
        out.insert(name, atof(&first).into());
    } else {
        out.insert(name, atoi(&first).into());
    }
    Some(())
}

fn create_sources(out: &mut Map<String, Value>, line: &mut String, src: &mut String) -> Option<Vec<Value>> {
    let mut res = Vec::new();
    *line = read_line(src);
    while !line.is_empty() && !line.ends_with('}') {
        let Some(end_pos) = line.find(':') else { return Some(Vec::new()) };
        let start = skip_spaces(line);
        let name = substr(line, start, end_pos.wrapping_sub(start).wrapping_sub(1))?;
        let mut nul = Map::new();
        let mut source = create_object(&mut nul, line, src)?;
        source.insert("name".into(), name.into());
        res.push(Value::Object(source));
        *line = read_line(src);
    }
    if !out.is_empty() {
        out.insert("sources".into(), Value::Array(res.clone()));
    }
    Some(res)
}

fn create_object(out: &mut Map<String, Value>, line: &mut String, src: &mut String) -> Option<Map<String, Value>> {
    let Some(end_pos) = line.find(':') else { return Some(Map::new()) };
    let start = skip_spaces(line);
    let name = substr(line, start, end_pos.wrapping_sub(start).wrapping_sub(1))?;
    let mut res = Map::new();
    *line = read_line(src);
    while !line.is_empty() && !line.ends_with('}') {
        let start = skip_spaces(line);
        if substr(line, start, 7).as_deref() == Some("sources") {
            create_sources(&mut res, line, src)?;
        } else if line.ends_with('{') {
            create_object(&mut res, line, src)?;
        } else {
            create_data_item(&mut res, line)?;
        }
        *line = read_line(src);
    }
    if !out.is_empty() {
        out.insert(name, Value::Object(res.clone()));
    }
    Some(res)
}

fn classic_import(text: &str, name: &str) -> Option<Value> {
    let mut data = Map::new();
    data.insert("name".into(), name.into());
    let mut file = text.to_owned();
    let mut line = read_line(&mut file);
    while !line.is_empty() && !line.starts_with('\0') {
        let key = if line != "global sources : {" { "scenes" } else { "globals" };
        let arr = create_sources(&mut data, &mut line, &mut file)?;
        data.insert(key.into(), Value::Array(arr));
        line = read_line(&mut file);
    }
    Some(classic_translate(&Value::Object(data)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("obs-rs-import-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn chemins_comme_obs() {
        assert_eq!(file_name_from_path("C:/a/b/collection.json"), "collection");
        assert_eq!(file_name_from_path("C:/a.b/sans"), "sans");
        assert_eq!(folder_from_path("C:/a/b/c.json"), "C:/a/b/");
        assert_eq!(folder_from_path("C:\\a/b\\c.json"), "C:\\a/b\\");
        let mut s = "a\r\nb\nc".to_owned();
        assert_eq!(read_line(&mut s), "a");
        assert_eq!(read_line(&mut s), "b");
        // Dernière ligne sans fin de ligne : jamais rendue.
        assert_eq!(read_line(&mut s), "");
        assert_eq!(hex_string_to_int("#FF8000"), 0xFF8000);
        assert_eq!(atoi("  42abc"), 42);
        assert_eq!(atof("1.5e2x"), 150.0);
        assert_eq!(from_base64("eyJVcmwiOiJodHRwOi8vYSJ9"), br#"{"Url":"http://a"}"#);
        assert_eq!(red_blue_swap(0x112233), 0x332211);
    }

    #[test]
    fn streamlabs() {
        let d = tmp("sl");
        let file = d.join("abc.json");
        std::fs::write(d.join("manifest.json"), r#"{"collections": [{"id": "abc", "name": "Ma scène SL"}]}"#).unwrap();
        std::fs::write(
            &file,
            r#"{"nodeType": "RootNode",
            "sources": {"items": [
                {"id": "s1", "name": "Cam", "type": "dshow_input", "volume": 0.5, "muted": true,
                 "syncOffset": {"sec": 1, "nsec": 5}, "monitoringType": 1, "settings": {"a": 1},
                 "filters": {"items": [{"name": "F", "type": "color_filter", "settings": {}}]},
                 "hotkeys": {"items": [{"actionName": "TOGGLE_MUTE", "bindings": [
                    {"key": "KeyM", "modifiers": {"ctrl": true, "shift": false, "alt": false, "meta": false}}]}]}},
                {"id": "s2", "name": "Cam", "type": "screen_capture",
                 "settings": {"capture_source_list": "monitor:1", "capture_window_line": "x"}}]},
            "scenes": {"items": [
                {"id": "sc1", "name": "Scène", "settings": {}, "sceneItems": {"items": [
                    {"sourceId": "s1", "x": 10, "y": 20, "scaleX": 1, "scaleY": 1, "rotation": 0, "visible": true,
                     "crop": {"top": 1, "bottom": 2, "left": 3, "right": 4}}]}}]},
            "transitions": {"defaultTransitionId": "t1", "transitions": [
                {"id": "t1", "type": "fade_transition", "name": "Fondu", "duration": 300, "settings": {}}]}}"#,
        )
        .unwrap();
        assert_eq!(detect(&file), Some(Prog::Streamlabs));
        assert_eq!(Prog::Streamlabs.name(&file), "Ma scène SL");
        let v = import(&file, "", (1920, 1080)).unwrap();
        assert_eq!(v["name"], "Ma scène SL");
        assert_eq!(v["current_scene"], "Scène");
        assert_eq!(v["current_transition"], "Fondu");
        let s = arr(&v["sources"]);
        assert_eq!(s[0]["name"], "Cam");
        assert_eq!(s[1]["name"], "Cam(1)");
        assert_eq!(s[1]["id"], "monitor_capture");
        assert_eq!(s[1]["settings"]["monitor"], ":1");
        assert!(s[1]["settings"]["capture_source_list"].is_null());
        assert_eq!(s[0]["sync"], 1_000_000_005);
        assert_eq!(s[0]["filters"][0]["id"], "color_filter");
        assert_eq!(s[0]["hotkeys"]["libobs.mute"][0]["key"], "OBS_KEY_M");
        assert_eq!(s[2]["settings"]["items"][0]["name"], "Cam");
        assert_eq!(s[2]["settings"]["items"][0]["crop_right"], 4);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn xsplit() {
        let d = tmp("xs");
        let file = d.join("Placements.bpres");
        std::fs::write(
            &file,
            "<?xml version=\"1.0\"?>\r\n<configuration>\r\n\
             <placement name=\"Jeu\" id=\"p1\">\r\n\
               <item srcid=\"a\" type=\"4\" cname=\"Logo\" item=\"C:\\img\\logo.png\" visible=\"1\" \
                     pos_left=\"0.5\" pos_right=\"1\" pos_top=\"0\" pos_bottom=\"0.5\" volume=\"1\"/>\r\n\
               <item srcid=\"b\" type=\"8\" name=\"Site\" item=\"https://exemple.fr*opts\" visible=\"0\"/>\r\n\
             </placement>\r\n\
             <placement name=\"Pause\" id=\"p2\">\r\n\
               <item srcid=\"a\" type=\"4\" visible=\"1\"/>\r\n\
             </placement>\r\n</configuration>\r\n",
        )
        .unwrap();
        assert_eq!(detect(&file), Some(Prog::XSplit));
        let v = import(&file, "", (1920, 1080)).unwrap();
        assert_eq!(v["name"], "XSplit Import");
        assert_eq!(v["current_scene"], "Jeu");
        let s = arr(&v["sources"]);
        let logo = s.iter().find(|x| x["name"] == "Logo").unwrap();
        assert_eq!(logo["id"], "image_source");
        assert_eq!(logo["settings"]["file"], "C:/img/logo.png");
        let site = s.iter().find(|x| x["name"] == "Site").unwrap();
        assert_eq!(site["settings"]["url"], "https://exemple.fr");
        let jeu = &s[0]["settings"]["items"];
        assert_eq!(jeu[0]["pos"]["x"], 960.0);
        assert_eq!(jeu[0]["bounds"]["y"], 540.0);
        assert_eq!(jeu[1]["visible"], false);
        // Même srcid dans la deuxième scène : la source est réutilisée.
        assert_eq!(s[1]["settings"]["items"][0]["name"], "Logo");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn obs_classic() {
        let d = tmp("classic");
        let file = d.join("Ma collection.xconfig");
        let text = "scenes : {\r\n\
            \x20 Principale : {\r\n\
            \x20   class : Scene\r\n\
            \x20   sources : {\r\n\
            \x20     Texte : {\r\n\
            \x20       class : TextSource\r\n\
            \x20       x : 10\r\n\
            \x20       cx : 400\r\n\
            \x20       data : {\r\n\
            \x20         text : \"Bonjour\"\r\n\
            \x20         color : 255\r\n\
            \x20         bold : 1\r\n\
            \x20       }\r\n\
            \x20     }\r\n\
            \x20   }\r\n\
            \x20 }\r\n\
            }\r\n";
        std::fs::write(&file, text).unwrap();
        assert_eq!(detect(&file), Some(Prog::Classic));
        assert_eq!(Prog::Classic.name(&file), "Ma collection");
        let v = import(&file, "", (1920, 1080)).unwrap();
        assert_eq!(v["name"], "Ma collection");
        assert_eq!(v["current_scene"], "Principale");
        let s = arr(&v["sources"]);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0]["id"], "text_gdiplus");
        assert_eq!(s[0]["settings"]["text"], "Bonjour");
        assert_eq!(s[0]["settings"]["font"]["style"], "Bold");
        // Rouge 255 (BGR) devient 0xFF0000FF une fois inversé, opaque.
        assert_eq!(s[0]["settings"]["color"], classic_color(255 + 16_777_216));
        assert_eq!(s[1]["settings"]["items"][0]["pos"]["x"], 10);
        assert_eq!(s[1]["settings"]["items"][0]["bounds"]["x"], 400);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn recherche_aux_emplacements_connus() {
        let d = tmp("trouver");
        let roots = Roots { config: d.join("roaming"), program_data: d.join("programdata") };
        let sl = roots.config.join("slobs-client/SceneCollections");
        std::fs::create_dir_all(&sl).unwrap();
        for n in ["a.json", "manifest.json", "b.bak"] {
            std::fs::write(sl.join(n), "{}").unwrap();
        }
        let classic = roots.config.join("OBS/sceneCollection");
        std::fs::create_dir_all(&classic).unwrap();
        std::fs::write(classic.join("x.xconfig"), "").unwrap();
        let xs = roots.program_data.join("SplitMediaLabs/XSplit/Presentation2.0");
        std::fs::create_dir_all(&xs).unwrap();
        std::fs::write(xs.join("Placements.bpres"), "").unwrap();
        let names: Vec<String> =
            find_files(&roots).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["x.xconfig", "a.json", "Placements.bpres"]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
