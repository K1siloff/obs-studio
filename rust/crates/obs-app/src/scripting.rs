//! Scripts (`obs-scripting.c`, `obs-scripting-lua.c` et `scripts.cpp` des
//! outils d'OBS) : chargement, appels, minuteurs, événements de
//! l'interface, signaux des sources et des sorties, raccourcis, et les
//! fonctions d'`obslua` qui lisent ou changent la collection.
//!
//! Chaque appel dans un script se fait dans une portée où la fonction
//! d'hôte (`obs.host` du registre Lua) a accès à l'application ; les
//! événements et signaux levés pendant un appel attendent sa fin, puis
//! partent dans l'ordre d'OBS (événements du plus récent rappel au plus
//! ancien, signaux dans l'ordre des connexions).
//!
//! Scripts rangés dans la collection : `modules` > `scripts-tool`, un
//! tableau de `{path, settings}` (`save_script_data`).

use crate::App;
use crate::scripting_lua::{
    self as sl, A, CdVal, HkQueue, Kind, LCd, LData, LItem, LOutput, LProc, LProps, LScene, LSignal, LSource, LVec2,
    Node, ScriptLog, St, event,
};
use crate::ws_server::{Reply, Request};
use obs_data::{Data, DataArray};
use obs_platform::lua::mlua::{self, Function, IntoLuaMulti, Lua, MultiValue, Value};
use serde_json::{Value as Json, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

pub const MODULE: &str = "scripts-tool";
/// `SCRIPT_DIR` d'OBS sous Windows (modules C des scripts).
const SCRIPT_DIR: &str = "../../data/obs-scripting/64bit";
/// `obs_scripting_supported_formats`
pub const FORMATS: &[&str] = &["lua", "py"];

/// Un script (`struct obs_lua_script`).
pub(crate) struct Script {
    pub uid: u64,
    pub path: String,
    pub file: String,
    /// Dossier, avec la barre finale (`script_path()`).
    pub dir: String,
    pub settings: Rc<RefCell<Node>>,
    pub desc: String,
    /// Script Python (`OBS_SCRIPT_LANG_PYTHON`) : son état Lua est caché
    /// sous `obspython`.
    pub python: bool,
    /// Chargé : son état Lua.
    pub lua: Option<Lua>,
    f_props: Option<Function>,
    f_update: Option<Function>,
    f_save: Option<Function>,
    f_tick: Option<Function>,
    /// Ordre de chargement (`first_tick_script` : le plus récent d'abord).
    tick_seq: u64,
}

impl Script {
    pub fn settings_data(&self) -> Data {
        match &*self.settings.borrow() {
            Node::Obj(d) => d.clone(),
            Node::Arr(_) => Data::new(),
        }
    }
}

/// Ce qui part après l'appel en cours.
#[derive(Clone, Debug)]
pub(crate) enum Emit {
    Event(i64),
    Signal(LSignal, String, Vec<(String, CdVal)>),
    Hotkey(u64, u64, bool),
}

/// État observé d'une image à l'autre (signaux et événements déduits).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Watch {
    sources: Vec<WSrc>,
    items: Vec<(String, Vec<WItem>)>,
    active: Vec<String>,
    showing: Vec<String>,
    program: String,
    preview: String,
    studio: bool,
    scenes: Vec<String>,
    transition: String,
    transitions: Vec<String>,
    duration: i64,
    collections: Vec<String>,
    profile: String,
    profiles: Vec<String>,
    tbar: i32,
}

#[derive(Clone, Debug, PartialEq)]
struct WSrc {
    uuid: String,
    name: String,
    settings: Data,
    muted: bool,
    volume: f32,
    balance: f32,
    sync: i64,
    mixers: u32,
    enabled: bool,
    filters: Vec<String>,
    /// Filtre (pas de signal global, comme une source privée).
    private: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct WItem {
    id: i64,
    visible: bool,
    locked: bool,
    xform: String,
}

/// Les scripts de la collection et ce qui les entoure.
pub(crate) struct Scripts {
    pub list: Vec<Script>,
    pub log: Rc<RefCell<ScriptLog>>,
    pub hk_queue: HkQueue,
    queue: Vec<Emit>,
    depth: u32,
    watch: Option<Watch>,
    last_tick: Option<u64>,
    /// Requêtes demandées par un script, faites après son appel
    /// (changement de collection ou de profil).
    deferred: Vec<(String, Json)>,
    next_uid: u64,
    /// La diffusion a été lancée (sa sortie existe, comme dans OBS).
    pub stream_seen: bool,
    /// Premier chargement de collection fait (`FINISHED_LOADING`).
    pub started: bool,
    /// Passage d'image en cours : son heure vaut pour tous les rappels.
    ticking: bool,
    /// Sources des types définis par les scripts, par UUID.
    pub insts: std::collections::HashMap<String, crate::scripting_sources::Inst>,
    /// Collection tout juste lue : les instances créées reçoivent `load`.
    pub loading_sources: bool,
    /// Sources rendues par `obs_source_video_render` dans chaque rendu
    /// de script de l'image.
    pub frame_refs: std::collections::HashMap<String, Vec<String>>,
    /// Propriétés de la source de script montrée dans sa fenêtre.
    pub source_props: Option<(String, LProps)>,
    /// Chargement de Python déjà tenté au démarrage.
    pub python_tried: bool,
}

impl Default for Scripts {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            log: Rc::new(RefCell::new(ScriptLog::default())),
            hk_queue: Arc::new(Mutex::new(Vec::new())),
            queue: Vec::new(),
            depth: 0,
            watch: None,
            last_tick: None,
            deferred: Vec::new(),
            next_uid: 1,
            stream_seen: false,
            started: false,
            ticking: false,
            insts: std::collections::HashMap::new(),
            loading_sources: false,
            frame_refs: std::collections::HashMap::new(),
            source_props: None,
            python_tried: false,
        }
    }
}

/// Une source vue par les scripts.
#[derive(Clone, Debug)]
pub(crate) struct SInfo {
    pub s: obs_scene::Source,
    pub kind: SKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SKind {
    Input,
    Scene,
    Group,
    Filter(String),
    Transition,
}

fn monitoring_int(s: &str) -> i64 {
    match s {
        "OBS_MONITORING_TYPE_MONITOR_ONLY" => 1,
        "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT" => 2,
        _ => 0,
    }
}

fn media_state_int(s: &str) -> i64 {
    match s {
        "OBS_MEDIA_STATE_PLAYING" => 1,
        "OBS_MEDIA_STATE_OPENING" => 2,
        "OBS_MEDIA_STATE_BUFFERING" => 3,
        "OBS_MEDIA_STATE_PAUSED" => 4,
        "OBS_MEDIA_STATE_STOPPED" => 5,
        "OBS_MEDIA_STATE_ENDED" => 6,
        "OBS_MEDIA_STATE_ERROR" => 7,
        _ => 0,
    }
}

/// Lit un fichier comme `os_quick_read_utf8_file` (BOM retiré, arrêt au
/// premier octet nul comme `strlen`).
fn read_utf8(path: &str) -> Option<Vec<u8>> {
    let mut b = std::fs::read(path).ok()?;
    if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        b.drain(..3);
    }
    if let Some(i) = b.iter().position(|&c| c == 0) {
        b.truncate(i);
    }
    Some(b)
}

/// Départ d'un script chargé (`load_lua_script` / `load_python_script`) :
/// `script_defaults`, `script_description`, `script_tick` retenu, puis
/// `script_load`. Rend les fonctions gardées et la description.
fn script_start(l: &Lua, settings: &LData, python: bool) -> ([Option<Function>; 4], String) {
    let warn = |m: String| sl::log_from(l, sl::LOG_WARNING, &m);
    let g = l.globals();
    let func = |n: &str| match g.get::<Value>(n) {
        Ok(Value::Function(f)) => Some(f),
        _ => None,
    };
    let mut funcs = [func("script_properties"), func("script_update"), func("script_save"), None];
    if let Some(f) = func("script_defaults")
        && let Err(e) = f.call::<()>(settings.clone())
    {
        warn(format!("Error calling script_defaults: {}", sl::error_text(&e)));
    }
    let mut desc = String::new();
    if let Some(f) = func("script_description") {
        match f.call::<Value>(()) {
            // `lua_tostring` : texte ou nombre ; Python : texte seulement
            // (`PyUnicode_AsUTF8String`).
            Ok(Value::String(s)) => desc = s.to_string_lossy(),
            Ok(v @ (Value::Integer(_) | Value::Number(_))) if !python => {
                desc = l.coerce_string(v).ok().flatten().map(|s| s.to_string_lossy()).unwrap_or_default()
            }
            Ok(_) => {}
            Err(e) => warn(format!("Error calling script_defaults: {}", sl::error_text(&e))),
        }
    }
    // Python retient `script_tick` avant `script_load`, Lua après.
    if python {
        funcs[3] = func("script_tick");
    }
    if let Some(f) = func("script_load")
        && let Err(e) = f.call::<()>(settings.clone())
    {
        warn(format!("Error calling script_load: {}", sl::error_text(&e)));
    }
    if !python {
        funcs[3] = func("script_tick");
    }
    (funcs, desc)
}

impl App {
    /// Python chargé au démarrage si son dossier est réglé (`InitScripts`),
    /// une seule fois.
    pub(crate) fn python_autoload(&mut self) {
        if self.scripts.python_tried || crate::scripting_python::loaded() {
            return;
        }
        self.scripts.python_tried = true;
        let path = self.python_path();
        if !path.is_empty() {
            crate::scripting_python::load(&path);
        }
    }

    /// Appels venus des autres fils Python, servis avec l'état d'un script
    /// Python chargé.
    pub(crate) fn python_serve_threads(&mut self) {
        let Some(lua) = self.scripts.list.iter().find(|s| s.python && s.lua.is_some()).and_then(|s| s.lua.clone())
        else {
            return;
        };
        for p in crate::scripting_python::take_pending() {
            self.in_scope(&lua, |l| p.answer(Some(l)));
        }
    }

    /// `[Python] Path64bit` de `user.ini`.
    pub(crate) fn python_path(&self) -> String {
        self.dir
            .as_ref()
            .and_then(|d| obs_config::Config::open(d.join("user.ini"), obs_config::OpenType::Existing).ok())
            .and_then(|c| c.get_string("Python", crate::scripting_python::CONFIG_KEY).map(str::to_owned))
            .unwrap_or_default()
    }

    // ------------------------------------------------------------ portée

    /// Appel dans un script : l'hôte est branché le temps de l'appel ;
    /// les événements levés partent ensuite.
    pub(crate) fn in_scope<R>(&mut self, lua: &Lua, f: impl FnOnce(&Lua) -> R) -> R {
        // Hors d'un passage d'image, `obs_get_video_frame_time` reste à
        // moins d'une image de l'heure réelle, comme le fil vidéo d'OBS.
        if self.scripts.depth == 0 && !self.scripts.ticking {
            sl::set_frame_time(sl::gettime_ns());
        }
        self.scripts.depth += 1;
        let mut f = Some(f);
        let mut out = None;
        let res = lua.scope(|scope| {
            let host =
                scope.create_function_mut(|lua, (op, args): (String, MultiValue)| self.script_op(lua, &op, args))?;
            lua.set_named_registry_value("obs.host", host)?;
            out = Some((f.take().expect("appel unique"))(lua));
            lua.unset_named_registry_value("obs.host")?;
            Ok(())
        });
        if let Err(e) = res {
            log::warn!("[obs-scripting]: {}", sl::error_text(&e));
        }
        self.scripts.depth -= 1;
        if self.scripts.depth == 0 {
            self.scripts_flush();
            self.scripts_baseline();
        }
        out.expect("appel fait")
    }

    /// Premier rappel d'événement ou de signal : l'état de départ est pris
    /// tout de suite, un changement avant la prochaine image est donc vu
    /// (OBS les envoie sur le moment).
    fn scripts_baseline(&mut self) {
        if self.scripts.watch.is_none()
            && !self.callbacks(|k| matches!(k, Kind::Signal(..) | Kind::SignalGlobal(_) | Kind::Event)).is_empty()
        {
            self.scripts.watch = Some(self.watch_state());
        }
    }

    /// Nom et type des sorties que l'interface d'OBS crée selon le profil
    /// (`SimpleOutput`, `AdvancedOutput`, `BasicOutputHandler`).
    pub(crate) fn script_output_names(&self, o: LOutput) -> (String, &'static str) {
        let c = self.profile_ini().and_then(|p| obs_config::Config::open(p, obs_config::OpenType::Existing).ok());
        let get = |s: &str, k: &str| c.as_ref().and_then(|c| c.get_string(s, k).map(str::to_owned)).unwrap_or_default();
        let advanced = get("Output", "Mode").eq_ignore_ascii_case("Advanced");
        // `RecFormat2` vaut `hybrid_mp4` par défaut (`DEFAULT_CONTAINER`).
        let mux = |format: &str| match format {
            "hybrid_mp4" | "" => "mp4_output",
            "hybrid_mov" => "mov_output",
            _ => "ffmpeg_muxer",
        };
        match o {
            LOutput::Stream => {
                let service = self.profile_ini().and_then(|p| {
                    obs_data::Data::from_json_file_safe(p.with_file_name("service.json"), Some("bak")).ok()
                });
                let kind = service.as_ref().map(|s| s.get_string("type").to_owned()).unwrap_or_default();
                let settings = service.as_ref().and_then(|s| s.get_obj("settings").cloned()).unwrap_or_default();
                let protocol = match kind.as_str() {
                    "whip_custom" => "WHIP".to_owned(),
                    "rtmp_custom" => {
                        let server = settings.get_string("server");
                        if server.starts_with("srt://") {
                            "SRT".to_owned()
                        } else if server.starts_with("rist://") {
                            "RIST".to_owned()
                        } else {
                            "RTMP".to_owned()
                        }
                    }
                    _ => {
                        let plugin = self.dir.as_deref().map(crate::services::config_dir);
                        crate::services::Catalog::load(plugin.as_deref()).protocol(settings.get_string("service"))
                    }
                };
                // `GetStreamOutputType`
                let id = match protocol.as_str() {
                    "SRT" | "RIST" => "ffmpeg_mpegts_muxer",
                    "WHIP" => "whip_output",
                    "HLS" => "ffmpeg_hls_muxer",
                    _ => "rtmp_output",
                };
                ((if advanced { "adv_stream" } else { "simple_stream" }).to_owned(), id)
            }
            LOutput::Record if advanced => {
                if get("AdvOut", "RecType") == "FFmpeg" {
                    ("adv_ffmpeg_output".to_owned(), "ffmpeg_output")
                } else {
                    ("adv_file_output".to_owned(), mux(&get("AdvOut", "RecFormat2")))
                }
            }
            LOutput::Record => {
                if get("SimpleOutput", "RecQuality") == "Lossless" {
                    ("simple_ffmpeg_output".to_owned(), "ffmpeg_output")
                } else {
                    ("simple_file_output".to_owned(), mux(&get("SimpleOutput", "RecFormat2")))
                }
            }
            // `Str("ReplayBuffer")`, traduit comme dans l'interface.
            LOutput::Replay => ("Tampon de relecture (Replay Buffer)".to_owned(), "replay_buffer"),
            LOutput::VirtualCam => ("virtualcam_output".to_owned(), "virtualcam_output"),
        }
    }

    pub(crate) fn script_lua(&self, uid: u64) -> Option<Lua> {
        self.scripts.list.iter().find(|s| s.uid == uid)?.lua.clone()
    }

    /// Lève un événement de l'interface pour les scripts.
    pub(crate) fn scripts_event(&mut self, ev: i64) {
        if self.scripts.list.iter().all(|s| s.lua.is_none()) {
            return;
        }
        self.scripts.queue.push(Emit::Event(ev));
        if self.scripts.depth == 0 {
            self.scripts_flush();
        }
    }

    fn scripts_signal(&mut self, h: LSignal, name: &str, cd: Vec<(String, CdVal)>) {
        self.scripts.queue.push(Emit::Signal(h, name.to_owned(), cd));
    }

    fn scripts_flush(&mut self) {
        loop {
            let q = std::mem::take(&mut self.scripts.queue);
            let deferred = std::mem::take(&mut self.scripts.deferred);
            if q.is_empty() && deferred.is_empty() {
                break;
            }
            for e in q {
                match e {
                    Emit::Event(ev) => self.dispatch_event(ev),
                    Emit::Signal(h, name, cd) => self.dispatch_signal(&h, &name, cd),
                    Emit::Hotkey(uid, id, pressed) => {
                        if let Some(lua) = self.script_lua(uid) {
                            self.in_scope(&lua, |l| sl::call_cb::<()>(l, id, pressed, "hotkey_pressed"));
                        }
                    }
                }
            }
            for (kind, data) in deferred {
                self.ws_call(&kind, data);
            }
        }
    }

    /// Rappels d'un genre, sur tous les scripts chargés : (rappel, script).
    fn callbacks(&self, ok: impl Fn(&Kind) -> bool) -> Vec<(u64, u64)> {
        let mut v = Vec::new();
        for s in &self.scripts.list {
            let Some(lua) = &s.lua else { continue };
            if let Some(st) = lua.app_data_ref::<St>() {
                v.extend(st.cbs.iter().filter(|c| ok(&c.kind)).map(|c| (c.id, s.uid)));
            }
        }
        v
    }

    /// `OBSStudioAPI::on_event` : du dernier rappel inscrit au premier.
    fn dispatch_event(&mut self, ev: i64) {
        let mut cbs = self.callbacks(|k| *k == Kind::Event);
        cbs.sort_by_key(|c| std::cmp::Reverse(c.0));
        for (id, uid) in cbs {
            if let Some(lua) = self.script_lua(uid) {
                self.in_scope(&lua, |l| sl::call_cb::<()>(l, id, ev, "frontend_event_callback"));
            }
        }
    }

    /// `signal_handler_signal` : connexions dans l'ordre, puis rappels
    /// globaux.
    fn dispatch_signal(&mut self, h: &LSignal, name: &str, cd: Vec<(String, CdVal)>) {
        let cd = LCd::from(cd);
        let mut cbs = self.callbacks(|k| matches!(k, Kind::Signal(x, s) if x == h && s == name));
        cbs.sort();
        for (id, uid) in cbs {
            if let Some(lua) = self.script_lua(uid) {
                let cd = cd.clone();
                self.in_scope(&lua, |l| sl::call_cb::<()>(l, id, cd, "calldata_signal_callback"));
            }
        }
        let mut cbs = self.callbacks(|k| matches!(k, Kind::SignalGlobal(x) if x == h));
        cbs.sort();
        for (id, uid) in cbs {
            if let Some(lua) = self.script_lua(uid) {
                let cd = cd.clone();
                let name = name.to_owned();
                self.in_scope(&lua, |l| sl::call_cb::<()>(l, id, (name, cd), "calldata_signal_callback_global"));
            }
        }
    }

    /// Requête obs-websocket faite pour un script.
    pub(crate) fn ws_call(&mut self, kind: &str, data: Json) -> Reply {
        let req = Request::new(kind, data, crate::ws_server::exec::NONE);
        let session = crate::ws_server::Session::local();
        self.ws_handle(&req, &session)
    }

    fn ws_data(&mut self, kind: &str, data: Json) -> Option<Json> {
        let r = self.ws_call(kind, data);
        (r.code == crate::ws_server::status::SUCCESS).then(|| r.data.unwrap_or(Json::Null))
    }

    // ------------------------------------------------------------ cycle de vie

    /// `obs_script_create`
    pub(crate) fn script_create(&mut self, path: &str, settings: Option<&Data>) -> Option<Script> {
        let ext = path.rfind('.').map(|i| &path[i + 1..]);
        if ext != Some("lua") && ext != Some("py") {
            log::warn!("Unsupported/unknown script type: {path}");
            return None;
        }
        let python = ext == Some("py");
        let (file, dir) = match path.rfind('/') {
            Some(i) if !path.is_empty() => (path[i + 1..].to_owned(), path[..=i].to_owned()),
            _ => (path.to_owned(), String::new()),
        };
        let mut data = Data::new();
        if let Some(s) = settings {
            data.apply(s);
        }
        let uid = self.scripts.next_uid;
        self.scripts.next_uid += 1;
        let mut s = Script {
            uid,
            path: path.to_owned(),
            file,
            dir,
            settings: Rc::new(RefCell::new(Node::Obj(data))),
            desc: String::new(),
            python,
            lua: None,
            f_props: None,
            f_update: None,
            f_save: None,
            f_tick: None,
            tick_seq: 0,
        };
        self.script_load(&mut s);
        Some(s)
    }

    /// `obs_lua_script_load` / `obs_python_script_load` : chargé, puis
    /// `script_update` ; un script Python attend que Python soit chargé.
    fn script_load(&mut self, s: &mut Script) {
        if s.lua.is_some() || (s.python && !crate::scripting_python::loaded()) {
            return;
        }
        let loaded = if s.python { self.load_python_script(s) } else { self.load_lua_script(s) };
        let Some((lua, funcs, desc)) = loaded else { return };
        s.lua = Some(lua);
        [s.f_props, s.f_update, s.f_save, s.f_tick] = funcs;
        s.desc = desc;
        s.tick_seq = sl::next_seq_pub();
        log::info!("[obs-scripting]: Loaded {} script: {}", if s.python { "python" } else { "lua" }, s.file);
        self.script_update_with(s, None);
    }

    /// État Lua d'un script (`obslua` pas encore installé).
    fn script_state(&self, s: &Script) -> Lua {
        let lua = obs_platform::lua::new_state();
        lua.set_app_data(St {
            uid: s.uid,
            file: s.file.clone(),
            lang: if s.python { "Python" } else { "Lua" },
            cbs: Vec::new(),
            current: None,
            log: self.scripts.log.clone(),
            hotkeys: self.hotkeys.clone(),
            hk_queue: self.scripts.hk_queue.clone(),
            recorder: Arc::new(Mutex::new(Vec::new())),
            sources: Vec::new(),
            gfx: Default::default(),
        });
        lua
    }

    /// `load_python_script` : module importé dans Python, ses fonctions
    /// `script_*` posées dans l'état Lua caché, puis le même départ qu'un
    /// script Lua.
    fn load_python_script(&mut self, s: &Script) -> Option<(Lua, [Option<Function>; 4], String)> {
        let lua = self.script_state(s);
        let (file, dir) = (s.file.clone(), s.dir.clone());
        let settings = LData::shared(s.settings.clone());
        let ok = self.in_scope(&lua, |l| {
            if let Err(e) = sl::install(l) {
                sl::log_from(l, sl::LOG_WARNING, &format!("Error executing startup script: {}", sl::error_text(&e)));
                return None;
            }
            if !crate::scripting_python::load_module(l, &file, &dir) {
                return None;
            }
            Some(script_start(l, &settings, true))
        });
        let (funcs, desc) = ok?;
        Some((lua, funcs, desc))
    }

    /// `load_lua_script`
    fn load_lua_script(&mut self, s: &Script) -> Option<(Lua, [Option<Function>; 4], String)> {
        let lua = self.script_state(s);
        let (path, dir) = (s.path.clone(), s.dir.clone());
        let settings = LData::shared(s.settings.clone());
        let ok = self.in_scope(&lua, |l| {
            let warn = |m: String| sl::log_from(l, sl::LOG_WARNING, &m);
            if let Err(e) = sl::install(l) {
                warn(format!("Error executing startup script 1: {}", sl::error_text(&e)));
                return None;
            }
            let startup = format!(
                "for val in pairs(package.preload) do\n\tpackage.preload[val] = nil\nend\npackage.cpath = package.cpath .. \";\" .. \"./\" .. \"/?.dll\" .. \";\" .. \"{SCRIPT_DIR}\" .. \"/?.dll\"\nrequire \"obslua\"\n"
            );
            if let Err(e) = l.load(startup.as_str()).set_name(startup.as_str()).exec() {
                warn(format!("Error executing startup script 1: {}", sl::error_text(&e)));
                return None;
            }
            let path_func = format!(
                "function script_path()\n\t return \"{dir}\"\nend\npackage.cpath = package.cpath .. \";\" .. script_path() .. \"/?.dll\"\npackage.path = package.path .. \";\" .. script_path() .. \"/?.lua\"\n"
            );
            if let Err(e) = l.load(path_func.as_str()).set_name(path_func.as_str()).exec() {
                warn(format!("Error executing startup script 2: {}", sl::error_text(&e)));
                return None;
            }
            if let Err(e) = sl::install_hooks(l) {
                warn(format!("Error executing startup script 2: {}", sl::error_text(&e)));
                return None;
            }
            let Some(bytes) = read_utf8(&path) else {
                warn("Error opening file: (null)".into());
                return None;
            };
            let func = match l.load(&bytes[..]).set_name(path.as_str()).into_function() {
                Ok(f) => f,
                Err(e) => {
                    warn(format!("Error loading file: {}", sl::error_text(&e)));
                    return None;
                }
            };
            let rets: MultiValue = match func.call(()) {
                Ok(r) => r,
                Err(e) => {
                    warn(format!("Error running file: {}", sl::error_text(&e)));
                    return None;
                }
            };
            if rets.len() == 1 && matches!(rets.front(), Some(Value::Boolean(false))) {
                return None;
            }
            Some(script_start(l, &settings, false))
        });
        let (funcs, desc) = ok?;
        Some((lua, funcs, desc))
    }

    /// `obs_lua_script_unload`
    fn script_unload(&mut self, s: &mut Script) {
        let Some(lua) = s.lua.take() else { return };
        [s.f_props, s.f_update, s.f_save, s.f_tick] = [None, None, None, None];
        // `undef_lua_script_sources`, avant `script_unload`.
        self.script_sources_undef(&lua, s.uid);
        self.in_scope(&lua, |l| {
            if let Ok(Value::Function(f)) = l.globals().get::<Value>("script_unload") {
                let _ = f.call::<()>(());
            }
        });
        let ids: Vec<u64> =
            lua.app_data_ref::<St>().map(|st| st.cbs.iter().map(|c| c.id).collect()).unwrap_or_default();
        for id in ids {
            sl::remove_cb(&lua, id);
        }
        let uid = s.uid;
        self.scripts.hk_queue.lock().unwrap_or_else(|e| e.into_inner()).retain(|e| e.0 != uid);
        drop(lua);
        if s.python {
            crate::scripting_python::unloaded(uid);
        }
        log::info!("[obs-scripting]: Unloaded {} script: {}", if s.python { "python" } else { "lua" }, s.file);
    }

    /// `obs_script_reload` : déchargé, file vidée, rechargé.
    pub(crate) fn script_reload(&mut self, uid: u64) -> bool {
        let Some(i) = self.scripts.list.iter().position(|s| s.uid == uid) else { return false };
        let mut s = self.scripts.list.remove(i);
        self.script_unload(&mut s);
        self.script_load(&mut s);
        let loaded = s.lua.is_some();
        self.scripts.list.insert(i, s);
        self.scripts_baseline();
        loaded
    }

    /// `obs_script_destroy`
    fn script_destroy(&mut self, mut s: Script) {
        self.script_unload(&mut s);
        if s.python {
            crate::scripting_python::destroyed(s.uid);
        }
    }

    /// `obs_lua_script_update`
    fn script_update_with(&mut self, s: &Script, settings: Option<&Data>) {
        let (Some(lua), Some(f)) = (s.lua.clone(), s.f_update.clone()) else { return };
        if let Some(new) = settings
            && let Node::Obj(d) = &mut *s.settings.borrow_mut()
        {
            d.apply(new);
        }
        let data = LData::shared(s.settings.clone());
        self.in_scope(&lua, |l| sl::call::<()>(l, &f, data, "script_update", "obs_lua_script_update"));
    }

    /// Le script reste dans la liste pendant l'appel : ses propres rappels
    /// reçoivent ce que `script_update` déclenche.
    pub(crate) fn script_update(&mut self, uid: u64, settings: Option<&Data>) {
        let Some(s) = self.scripts.list.iter().find(|s| s.uid == uid) else { return };
        let (Some(lua), Some(f)) = (s.lua.clone(), s.f_update.clone()) else { return };
        let node = s.settings.clone();
        if let Some(new) = settings
            && let Node::Obj(d) = &mut *node.borrow_mut()
        {
            d.apply(new);
        }
        let data = LData::shared(node);
        self.in_scope(&lua, |l| sl::call::<()>(l, &f, data, "script_update", "obs_lua_script_update"));
    }

    /// `obs_script_get_properties` : liste vide si le script n'en donne pas.
    pub(crate) fn script_properties(&mut self, uid: u64) -> LProps {
        let s = self.scripts.list.iter().find(|s| s.uid == uid);
        let (Some(lua), Some(f)) = (s.and_then(|s| s.lua.clone()), s.and_then(|s| s.f_props.clone())) else {
            return LProps::new();
        };
        let r =
            self.in_scope(&lua, |l| sl::call::<Value>(l, &f, (), "script_properties", "obs_lua_script_get_properties"));
        match r {
            Some(Value::UserData(u)) => u.borrow::<LProps>().map(|p| p.clone()).unwrap_or_else(|_| LProps::new()),
            _ => LProps::new(),
        }
    }

    /// `obs_properties_apply_settings` avec les rappels « modifié » du
    /// script, dans l'ordre d'OBS.
    pub(crate) fn script_apply_settings(&mut self, uid: u64, props: &LProps) {
        let Some(lua) = self.script_lua(uid) else { return };
        let rec = lua.app_data_ref::<St>().map(|s| s.recorder.clone());
        let Some(rec) = rec else { return };
        rec.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let mut scratch = Data::new();
        props.root.borrow_mut().apply_settings(&mut scratch);
        let names = std::mem::take(&mut *rec.lock().unwrap_or_else(|e| e.into_inner()));
        for n in names {
            self.script_modified(uid, props, &n);
        }
    }

    /// `obs_properties_apply_settings` d'une liste de propriétés d'une
    /// source avec ses réglages.
    pub(crate) fn script_props_apply(&mut self, uid: u64, props: &LProps, settings: &LData) {
        let Some(lua) = self.script_lua(uid) else { return };
        let rec = lua.app_data_ref::<St>().map(|s| s.recorder.clone());
        let Some(rec) = rec else { return };
        rec.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let mut scratch = Data::new();
        props.root.borrow_mut().apply_settings(&mut scratch);
        let names = std::mem::take(&mut *rec.lock().unwrap_or_else(|e| e.into_inner()));
        for n in names {
            self.script_modified_with(uid, props, &n, settings.clone());
        }
    }

    /// `obs_property_modified` : vrai si la vue doit se recharger.
    pub(crate) fn script_modified(&mut self, uid: u64, props: &LProps, name: &str) -> bool {
        let settings = self.scripts.list.iter().find(|s| s.uid == uid).map(|s| LData::shared(s.settings.clone()));
        let Some(settings) = settings else { return false };
        self.script_modified_with(uid, props, name, settings)
    }

    /// Rappel « modifié » d'une propriété avec ces réglages (ceux du
    /// script, ou ceux d'une source d'un type de script).
    pub(crate) fn script_modified_with(&mut self, uid: u64, props: &LProps, name: &str, settings: LData) -> bool {
        let Some(lua) = self.script_lua(uid) else { return false };
        let Some(id) = lua
            .app_data_ref::<St>()
            .and_then(|s| s.cbs.iter().rev().find(|c| c.kind == Kind::Modified(name.to_owned())).map(|c| c.id))
        else {
            return false;
        };
        if props.root.borrow().get(name).is_none_or(|p| !p.has_modified_callback()) {
            return false;
        }
        let prop = sl::LProp { root: props.root.clone(), name: name.to_owned() };
        let p2 = props.clone();
        let r = self.in_scope(&lua, |l| sl::call_cb::<Value>(l, id, (p2, prop, settings), "modified_callback"));
        matches!(r, Some(Value::Boolean(true)))
    }

    /// `obs_property_button_clicked` : vrai si la vue doit se recharger.
    pub(crate) fn script_button(&mut self, uid: u64, props: &LProps, name: &str) -> bool {
        let Some(lua) = self.script_lua(uid) else { return false };
        let Some(id) = lua
            .app_data_ref::<St>()
            .and_then(|s| s.cbs.iter().rev().find(|c| c.kind == Kind::Button(name.to_owned())).map(|c| c.id))
        else {
            return false;
        };
        let prop = sl::LProp { root: props.root.clone(), name: name.to_owned() };
        let p2 = props.clone();
        let r = self.in_scope(&lua, |l| sl::call_cb::<Value>(l, id, (p2, prop), "button_prop_clicked"));
        matches!(r, Some(Value::Boolean(true)))
    }

    /// `obs_script_save` : `script_save`, puis les réglages.
    fn script_save(&mut self, i: usize) -> Data {
        let s = &self.scripts.list[i];
        if let (Some(lua), Some(f)) = (s.lua.clone(), s.f_save.clone()) {
            let data = LData::shared(s.settings.clone());
            self.in_scope(&lua, |l| sl::call::<()>(l, &f, data, "script_save", "obs_lua_script_save"));
        }
        self.scripts.list[i].settings_data()
    }

    /// `ScriptsTool::on_addScripts_clicked` pour un fichier.
    pub(crate) fn script_add(&mut self, path: &str) -> Option<u64> {
        if self.scripts.list.iter().any(|s| s.path == path) {
            return None;
        }
        let s = self.script_create(path, None)?;
        let uid = s.uid;
        self.scripts.list.push(s);
        self.scripts_baseline();
        let props = self.script_properties(uid);
        self.script_apply_settings(uid, &props);
        Some(uid)
    }

    /// `ScriptsTool::RemoveScript`
    pub(crate) fn script_remove(&mut self, uid: u64) {
        if let Some(i) = self.scripts.list.iter().position(|s| s.uid == uid) {
            let s = self.scripts.list.remove(i);
            self.script_destroy(s);
        }
    }

    /// `ScriptsTool::SetScriptDefaults` : réglages vidés, mise à jour,
    /// rechargement.
    pub(crate) fn script_defaults(&mut self, uid: u64) {
        let Some(s) = self.scripts.list.iter().find(|s| s.uid == uid) else { return };
        if let Node::Obj(d) = &mut *s.settings.borrow_mut() {
            d.clear();
        }
        self.script_update(uid, None);
        self.script_reload_and_apply(uid);
    }

    /// `ScriptsTool::ReloadScript`
    pub(crate) fn script_reload_and_apply(&mut self, uid: u64) {
        self.script_reload(uid);
        let props = self.script_properties(uid);
        self.script_apply_settings(uid, &props);
    }

    // ------------------------------------------------------------ collection

    /// `load_script_data` (avant les sources, `on_preload`), puis les
    /// rappels d'enregistrement avec `saving = false` (`on_load`).
    pub(crate) fn load_scripts(&mut self) {
        // `obs_module_load` des outils : pas de scripts en mode sans échec,
        // leurs données restent dans la collection.
        if self.safe_mode {
            log::warn!("Scripting is disabled in Safe Mode");
            return;
        }
        self.python_autoload();
        let modules = self.doc.as_ref().and_then(|d| d.coll.data.get_obj("modules").cloned()).unwrap_or_default();
        let entries: Vec<(String, Data)> = modules
            .get_array(MODULE)
            .map(|a| {
                a.iter()
                    .map(|o| (o.get_string("path").to_owned(), o.get_obj("settings").cloned().unwrap_or_default()))
                    .collect()
            })
            .unwrap_or_default();
        for (path, settings) in entries {
            if let Some(s) = self.script_create(&path, Some(&settings)) {
                self.scripts.list.push(s);
            }
        }
        self.scripts_save_callbacks(false);
        self.scripts.watch = None;
    }

    /// `OBS_FRONTEND_EVENT_SCENE_COLLECTION_CLEANUP` : journal vidé,
    /// scripts détruits.
    pub(crate) fn unload_scripts(&mut self) {
        self.scripts.log.borrow_mut().clear();
        self.scripts.log.borrow_mut().popup = false;
        self.scripts_log_open = false;
        for s in std::mem::take(&mut self.scripts.list) {
            self.script_destroy(s);
        }
        self.scripts.watch = None;
        self.scripts_dialog = None;
    }

    /// Changement de collection : `SCENE_COLLECTION_CHANGING`, sauvegarde,
    /// `SCENE_COLLECTION_CLEANUP`, puis destruction des scripts.
    pub(crate) fn scripts_collection_leaving(&mut self) {
        if self.scripts.list.is_empty() {
            return;
        }
        self.scripts_event(event("SCENE_COLLECTION_CHANGING"));
        self.save_scripts();
        self.scripts_event(event("SCENE_COLLECTION_CLEANUP"));
        self.unload_scripts();
    }

    /// Collection chargée : scripts créés, puis les événements d'OBS.
    pub(crate) fn scripts_collection_loaded(&mut self) {
        self.scripts.loading_sources = true;
        self.load_scripts();
        self.scripts_event(event("SCENE_CHANGED"));
        self.scripts_event(event("PREVIEW_SCENE_CHANGED"));
        if self.scripts.started {
            self.scripts_event(event("SCENE_COLLECTION_LIST_CHANGED"));
            self.scripts_event(event("SCENE_COLLECTION_CHANGED"));
        } else {
            self.scripts.started = true;
            self.scripts_event(event("FINISHED_LOADING"));
        }
        self.scripts_baseline();
    }

    /// `save_script_data`, avec les rappels d'enregistrement des scripts
    /// (`on_save`).
    pub(crate) fn save_scripts(&mut self) {
        if self.doc.is_none() || self.safe_mode {
            return;
        }
        self.script_sources_save();
        let mut arr = DataArray::new();
        for i in 0..self.scripts.list.len() {
            let settings = self.script_save(i);
            let mut o = Data::new();
            o.set_string("path", &self.scripts.list[i].path);
            o.set_obj("settings", settings);
            arr.push(o);
        }
        let had = self.doc.as_ref().and_then(|d| d.coll.data.get_obj("modules")).is_some_and(|m| m.contains(MODULE));
        if !arr.is_empty() || had {
            let mut m = Data::new();
            m.set_array(MODULE, arr);
            if let Some(d) = self.doc.as_mut() {
                d.set_module_array(MODULE, m.get_array(MODULE).cloned().unwrap_or_default());
            }
        }
        self.scripts_save_callbacks(true);
    }

    /// Rappels `obs_frontend_add_save_callback` : du dernier au premier,
    /// avec l'objet `modules` de la collection.
    fn scripts_save_callbacks(&mut self, saving: bool) {
        let mut cbs = self.callbacks(|k| *k == Kind::Save);
        if cbs.is_empty() {
            return;
        }
        cbs.sort_by_key(|c| std::cmp::Reverse(c.0));
        let modules = self.doc.as_ref().and_then(|d| d.coll.data.get_obj("modules").cloned()).unwrap_or_default();
        let data = LData::new(modules.clone());
        for (id, uid) in cbs {
            if let Some(lua) = self.script_lua(uid) {
                let d = data.clone();
                self.in_scope(&lua, |l| sl::call_cb::<()>(l, id, (d, saving), "frontend_save_callback"));
            }
        }
        let after = data.get();
        if saving && after != modules {
            for (k, item) in after.iter() {
                let _ = item;
                if let Some(o) = after.get_obj(k)
                    && modules.get_obj(k) != Some(o)
                    && let Some(d) = self.doc.as_mut()
                {
                    d.set_module(k, o.clone());
                }
            }
        }
    }

    /// Fermeture : `SCRIPTING_SHUTDOWN`, sauvegarde, `EXIT`, déchargement.
    pub(crate) fn scripts_exit(&mut self) {
        if self.scripts.list.is_empty() {
            return;
        }
        self.scripts_event(event("SCRIPTING_SHUTDOWN"));
        self.save_scripts();
        if let Some(d) = self.doc.as_mut() {
            d.save_now();
        }
        self.scripts_event(event("EXIT"));
        for s in std::mem::take(&mut self.scripts.list) {
            self.script_destroy(s);
        }
    }

    // ------------------------------------------------------------ image

    /// À chaque image : raccourcis, signaux et événements, `script_tick`,
    /// rappels d'image et minuteurs (`lua_tick`).
    pub(crate) fn scripts_tick(&mut self, ctx: &eframe::egui::Context) {
        self.python_serve_threads();
        if self.scripts.list.iter().all(|s| s.lua.is_none()) {
            self.scripts.watch = None;
            self.scripts.last_tick = None;
            if let Some(v) = self.video.as_mut()
                && !v.script_frames.is_empty()
            {
                v.script_frames.clear();
            }
            return;
        }
        let ts = sl::gettime_ns();
        let seconds = self.scripts.last_tick.map_or(0.0, |t| (ts - t) as f64 / 1e9) as f32;
        self.scripts.last_tick = Some(ts);
        sl::set_frame_time(ts);
        self.scripts.ticking = true;
        let presses = std::mem::take(&mut *self.scripts.hk_queue.lock().unwrap_or_else(|e| e.into_inner()));
        for (uid, id, pressed) in presses {
            self.scripts.queue.push(Emit::Hotkey(uid, id, pressed));
        }
        self.scripts_watch();
        self.scripts_flush();
        // Rappels `obs_add_tick_callback` (du plus récent au plus ancien).
        let mut ticks = self.callbacks(|k| *k == Kind::Tick);
        ticks.sort_by_key(|c| std::cmp::Reverse(c.0));
        for (id, uid) in ticks {
            if let Some(lua) = self.script_lua(uid) {
                self.in_scope(&lua, |l| sl::call_cb::<()>(l, id, seconds, "obs_lua_tick_callback"));
            }
        }
        // `script_tick` : le dernier script chargé d'abord.
        let mut order: Vec<(u64, u64)> =
            self.scripts.list.iter().filter(|s| s.f_tick.is_some()).map(|s| (s.tick_seq, s.uid)).collect();
        order.sort_by_key(|c| std::cmp::Reverse(c.0));
        for (_, uid) in order {
            let Some(s) = self.scripts.list.iter().find(|s| s.uid == uid) else { continue };
            let (Some(lua), Some(f)) = (s.lua.clone(), s.f_tick.clone()) else { continue };
            self.in_scope(&lua, |l| sl::call::<()>(l, &f, seconds, "tick", "lua_tick"));
        }
        // Minuteurs : le plus récent d'abord, un passage au plus par image.
        let mut timers = self.callbacks(|k| matches!(k, Kind::Timer { .. }));
        timers.sort_by_key(|c| std::cmp::Reverse(c.0));
        for (id, uid) in timers {
            let Some(lua) = self.script_lua(uid) else { continue };
            let due = lua.app_data_ref::<St>().and_then(|st| {
                st.cbs.iter().find(|c| c.id == id).and_then(|c| match c.kind {
                    Kind::Timer { interval, last_ts } => Some(ts.wrapping_sub(last_ts) >= interval),
                    _ => None,
                })
            });
            if due != Some(true) {
                continue;
            }
            self.in_scope(&lua, |l| sl::call_cb::<()>(l, id, (), "timer_call"));
            if let Some(mut st) = lua.app_data_mut::<St>()
                && let Some(c) = st.cbs.iter_mut().find(|c| c.id == id)
                && let Kind::Timer { interval, last_ts } = &mut c.kind
            {
                *last_ts = last_ts.wrapping_add(*interval);
            }
        }
        self.scripts.ticking = false;
        // Sources des types de scripts (`tick_sources` puis rendu).
        self.script_sources_frame(seconds);
        // Une image par intervalle vidéo tant que des scripts tournent.
        let fps = self.profile.as_ref().map_or((30, 1), |p| p.fps_frac);
        let frame = std::time::Duration::from_nanos(1_000_000_000 * u64::from(fps.1.max(1)) / u64::from(fps.0.max(1)));
        ctx.request_repaint_after(frame);
    }

    /// Sorties de l'interface : événements et signaux (`ws_output`).
    pub(crate) fn scripts_output(&mut self, kind: &str, data: &Json) {
        if self.scripts.list.is_empty() {
            if kind == "StreamStateChanged" {
                self.scripts.stream_seen = true;
            }
            return;
        }
        use crate::ws_requests::out_state::*;
        let state = data.get("outputState").and_then(Json::as_str).unwrap_or("");
        let (out, events): (Option<LOutput>, &[(&str, &str)]) = match kind {
            "StreamStateChanged" => {
                self.scripts.stream_seen = true;
                (
                    Some(LOutput::Stream),
                    &[
                        (STARTING, "STREAMING_STARTING"),
                        (STARTED, "STREAMING_STARTED"),
                        (STOPPING, "STREAMING_STOPPING"),
                        (STOPPED, "STREAMING_STOPPED"),
                    ],
                )
            }
            "RecordStateChanged" => (
                Some(LOutput::Record),
                &[
                    (STARTING, "RECORDING_STARTING"),
                    (STARTED, "RECORDING_STARTED"),
                    (STOPPING, "RECORDING_STOPPING"),
                    (STOPPED, "RECORDING_STOPPED"),
                    (PAUSED, "RECORDING_PAUSED"),
                    (RESUMED, "RECORDING_UNPAUSED"),
                ],
            ),
            "ReplayBufferStateChanged" => (
                Some(LOutput::Replay),
                &[
                    (STARTING, "REPLAY_BUFFER_STARTING"),
                    (STARTED, "REPLAY_BUFFER_STARTED"),
                    (STOPPING, "REPLAY_BUFFER_STOPPING"),
                    (STOPPED, "REPLAY_BUFFER_STOPPED"),
                ],
            ),
            "VirtualcamStateChanged" => {
                (Some(LOutput::VirtualCam), &[(STARTED, "VIRTUALCAM_STARTED"), (STOPPED, "VIRTUALCAM_STOPPED")])
            }
            "ReplayBufferSaved" => {
                let h = LSignal::Output(LOutput::Replay);
                self.scripts_signal(h, "saved", Vec::new());
                self.scripts_event(event("REPLAY_BUFFER_SAVED"));
                return;
            }
            _ => (None, &[]),
        };
        let Some(out) = out else { return };
        // Signaux de la sortie (`output_signals`).
        let h = LSignal::Output(out);
        let o = vec![("output".to_owned(), CdVal::Output(out))];
        let sigs: &[&str] = match state {
            s if s == STARTING => &["starting"],
            s if s == STARTED => &["activate", "start"],
            s if s == STOPPING => &["stopping"],
            s if s == STOPPED => &["stop", "deactivate"],
            s if s == PAUSED => &["pause"],
            s if s == RESUMED => &["unpause"],
            s if s == RECONNECTING => &["reconnect"],
            s if s == RECONNECTED => &["reconnect_success"],
            _ => &[],
        };
        for sig in sigs {
            let mut cd = o.clone();
            if *sig == "stop" {
                cd.push(("code".into(), CdVal::Int(0)));
            }
            self.scripts_signal(h.clone(), sig, cd);
        }
        if let Some((_, ev)) = events.iter().find(|(s, _)| *s == state) {
            self.scripts_event(event(ev));
        } else if self.scripts.depth == 0 {
            self.scripts_flush();
        }
    }

    // ------------------------------------------------------------ sources

    /// Toutes les sources vues par les scripts : audio globales, sources et
    /// scènes de la collection, groupes, filtres, transitions.
    pub(crate) fn script_sources(&mut self) -> Vec<SInfo> {
        let mut v = Vec::new();
        if let Some(d) = &self.doc {
            for key in crate::model::GLOBAL_AUDIO {
                if let Some(o) = d.coll.data.get_obj(key) {
                    v.push(SInfo { s: obs_scene::Source::from_data(o), kind: SKind::Input });
                }
            }
            for s in d.coll.sources() {
                let kind = if s.is_scene() { SKind::Scene } else { SKind::Input };
                v.push(SInfo { s, kind });
            }
            for g in d.coll.groups() {
                v.push(SInfo { s: g, kind: SKind::Group });
            }
        }
        let filters: Vec<SInfo> = v
            .iter()
            .flat_map(|p| p.s.filters.iter().map(|f| SInfo { s: f.clone(), kind: SKind::Filter(p.s.uuid.clone()) }))
            .collect();
        v.extend(filters);
        for (name, uuid, kind, _, _, settings) in self.ws_transitions() {
            let mut d = Data::new();
            d.set_string("name", &name);
            d.set_string("uuid", &uuid);
            d.set_string("id", &kind);
            d.set_string("versioned_id", &kind);
            d.set_obj("settings", settings);
            v.push(SInfo { s: obs_scene::Source::from_data(&d), kind: SKind::Transition });
        }
        v
    }

    fn script_source(&mut self, uuid: &str) -> Option<SInfo> {
        self.script_sources().into_iter().find(|s| s.s.uuid == uuid)
    }

    /// Scène (ou groupe) par UUID, avec ses éléments.
    fn script_scene(&self, uuid: &str) -> Option<(obs_scene::Source, obs_scene::Scene)> {
        let l = self.loaded.as_ref().ok()?;
        l.scenes.iter().find(|(s, _)| s.uuid == uuid).cloned()
    }

    fn scene_uuid_by_name(&self, name: &str) -> Option<String> {
        let l = self.loaded.as_ref().ok()?;
        l.scenes.iter().find(|(s, _)| s.name == name).map(|(s, _)| s.uuid.clone())
    }

    /// Sources actives et montrées (`obs_source_active`,
    /// `obs_source_showing`) : la scène au programme et ses éléments
    /// visibles, les audio globales ; la scène de l'aperçu en mode studio.
    pub(crate) fn active_sets(&self) -> (Vec<String>, Vec<String>) {
        let Ok(l) = &self.loaded else { return (Vec::new(), Vec::new()) };
        // « Source Clone » : sa cible est montrée avec lui
        // (`source_clone_show`), active seulement avec « Clone actif »
        // (`source_clone_activate`).
        let clones = self.video.as_ref().map(|v| v.clone_targets()).unwrap_or_default();
        let tree = |root: &str, showing: bool| -> Vec<String> {
            let mut out: Vec<String> = Vec::new();
            let mut stack = vec![root.to_owned()];
            while let Some(n) = stack.pop() {
                let Some((src, scene)) = l.scenes.iter().find(|(s, _)| s.name == n) else { continue };
                if out.contains(&src.uuid) {
                    continue;
                }
                out.push(src.uuid.clone());
                for item in scene.items.iter().filter(|i| i.visible) {
                    let Some(s) = l.source(&item.source_uuid) else { continue };
                    if s.is_scene() || s.is_group() {
                        stack.push(s.name.clone());
                    } else if !out.contains(&s.uuid) {
                        out.push(s.uuid.clone());
                        let mut cur = s.uuid.clone();
                        while let Some((t, active)) = clones.get(&cur)
                            && (showing || *active)
                        {
                            match l.source(t) {
                                Some(ts) if ts.is_scene() || ts.is_group() => {
                                    stack.push(ts.name.clone());
                                    break;
                                }
                                Some(ts) if !out.contains(&ts.uuid) => {
                                    out.push(ts.uuid.clone());
                                    cur = ts.uuid.clone();
                                }
                                _ => break,
                            }
                        }
                    }
                }
            }
            out
        };
        let globals: Vec<String> = l.globals.iter().map(|(_, s)| s.uuid.clone()).collect();
        // Canaux des keyers : leurs scènes sont actives et montrées.
        let keyed = self.keyer_scene_names();
        let mut active = globals.clone();
        for root in std::iter::once(&self.program).chain(&keyed) {
            for u in tree(root, false) {
                if !active.contains(&u) {
                    active.push(u);
                }
            }
        }
        let mut showing = globals;
        let mut roots = vec![self.program.as_str()];
        roots.extend(keyed.iter().map(String::as_str));
        if self.studio {
            roots.push(self.scene.as_str());
        }
        for root in roots {
            for u in tree(root, true) {
                if !showing.contains(&u) {
                    showing.push(u);
                }
            }
        }
        (active, showing)
    }

    fn watch_state(&mut self) -> Watch {
        let (active, showing) = self.active_sets();
        let sources: Vec<WSrc> = self
            .script_sources()
            .into_iter()
            .filter(|s| s.kind != SKind::Transition)
            .map(|i| WSrc {
                private: matches!(i.kind, SKind::Filter(_)),
                uuid: i.s.uuid,
                name: i.s.name,
                settings: i.s.settings,
                muted: i.s.muted,
                volume: i.s.volume,
                balance: i.s.balance,
                sync: i.s.sync,
                mixers: i.s.mixers,
                enabled: i.s.enabled,
                filters: i.s.filters.iter().map(|f| f.uuid.clone()).collect(),
            })
            .collect();
        let (items, scenes) = match &self.loaded {
            Ok(l) => (
                l.scenes
                    .iter()
                    .map(|(s, sc)| {
                        (
                            s.uuid.clone(),
                            sc.items
                                .iter()
                                .map(|i| WItem {
                                    id: i.id,
                                    visible: i.visible,
                                    locked: i.locked,
                                    xform: format!(
                                        "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
                                        i.pos, i.rot, i.scale, i.align, i.bounds_type, i.bounds_align, i.bounds, i.crop
                                    ),
                                })
                                .collect(),
                        )
                    })
                    .collect(),
                l.order.clone(),
            ),
            Err(_) => (Vec::new(), Vec::new()),
        };
        let (transition, duration) = self.ws_current_transition();
        let transitions = self.ws_transitions().into_iter().map(|t| t.0).collect();
        Watch {
            sources,
            items,
            active,
            showing,
            program: self.program.clone(),
            preview: if self.studio { self.scene.clone() } else { String::new() },
            studio: self.studio,
            scenes,
            transition,
            transitions,
            duration,
            collections: self.collections.iter().map(|(n, _)| n.clone()).collect(),
            profile: self.profile.as_ref().map(|p| p.name.clone()).unwrap_or_default(),
            profiles: self.profiles.iter().map(|e| e.name.clone()).collect(),
            tbar: self.tbar,
        }
    }

    /// Différences d'une image à l'autre : signaux des sources et des
    /// scènes, événements de l'interface.
    fn scripts_watch(&mut self) {
        let wants = !self.callbacks(|k| matches!(k, Kind::Signal(..) | Kind::SignalGlobal(_) | Kind::Event)).is_empty();
        if !wants {
            self.scripts.watch = None;
            return;
        }
        let now = self.watch_state();
        let Some(prev) = self.scripts.watch.replace(now.clone()) else { return };
        if prev == now {
            return;
        }
        let src = |u: &str| vec![("source".to_owned(), CdVal::Source(LSource(u.to_owned())))];
        // Signal d'une source : global (sauf filtres) puis le sien.
        let emit = |this: &mut App, s: &WSrc, core: Option<&str>, own: &str, cd: Vec<(String, CdVal)>| {
            if let Some(c) = core
                && !s.private
            {
                this.scripts_signal(LSignal::Core, c, cd.clone());
            }
            this.scripts_signal(LSignal::Source(s.uuid.clone()), own, cd);
        };
        for s in &now.sources {
            let Some(p) = prev.sources.iter().find(|p| p.uuid == s.uuid) else {
                if !s.private {
                    self.scripts_signal(LSignal::Core, "source_create", src(&s.uuid));
                }
                continue;
            };
            if p.name != s.name {
                let mut cd = src(&s.uuid);
                cd.push(("new_name".into(), CdVal::Str(Some(s.name.clone()))));
                cd.push(("prev_name".into(), CdVal::Str(Some(p.name.clone()))));
                emit(self, s, Some("source_rename"), "rename", cd);
            }
            if p.settings != s.settings {
                emit(self, s, Some("source_update"), "update", src(&s.uuid));
            }
            if p.muted != s.muted {
                let mut cd = src(&s.uuid);
                cd.push(("muted".into(), CdVal::Bool(s.muted)));
                emit(self, s, None, "mute", cd);
            }
            if p.volume != s.volume {
                let mut cd = src(&s.uuid);
                cd.push(("volume".into(), CdVal::Float(f64::from(s.volume))));
                emit(self, s, Some("source_volume"), "volume", cd);
            }
            if p.balance != s.balance {
                let mut cd = src(&s.uuid);
                cd.push(("balance".into(), CdVal::Float(f64::from(s.balance))));
                emit(self, s, None, "audio_balance", cd);
            }
            if p.sync != s.sync {
                let mut cd = src(&s.uuid);
                cd.push(("offset".into(), CdVal::Int(s.sync)));
                emit(self, s, None, "audio_sync", cd);
            }
            if p.mixers != s.mixers {
                let mut cd = src(&s.uuid);
                cd.push(("mixers".into(), CdVal::Int(i64::from(s.mixers))));
                emit(self, s, None, "audio_mixers", cd);
            }
            if p.enabled != s.enabled {
                let mut cd = src(&s.uuid);
                cd.push(("enabled".into(), CdVal::Bool(s.enabled)));
                emit(self, s, None, "enable", cd);
            }
            for f in s.filters.iter().filter(|f| !p.filters.contains(f)) {
                let mut cd = src(&s.uuid);
                cd.push(("filter".into(), CdVal::Source(LSource(f.clone()))));
                emit(self, s, Some("source_filter_add"), "filter_add", cd);
            }
            for f in p.filters.iter().filter(|f| !s.filters.contains(f)) {
                let mut cd = src(&s.uuid);
                cd.push(("filter".into(), CdVal::Source(LSource(f.clone()))));
                emit(self, s, Some("source_filter_remove"), "filter_remove", cd);
            }
            let kept: Vec<&String> = p.filters.iter().filter(|f| s.filters.contains(f)).collect();
            let kept_now: Vec<&String> = s.filters.iter().filter(|f| p.filters.contains(f)).collect();
            if kept != kept_now {
                emit(self, s, None, "reorder_filters", src(&s.uuid));
            }
        }
        for p in &prev.sources {
            if !now.sources.iter().any(|s| s.uuid == p.uuid) {
                emit(self, p, Some("source_remove"), "remove", src(&p.uuid));
                emit(self, p, Some("source_destroy"), "destroy", src(&p.uuid));
            }
        }
        // Montrées, puis actives (`obs_source_activate`) ; désactivées puis
        // cachées.
        let find = |w: &Watch, u: &str| w.sources.iter().find(|s| s.uuid == u).cloned();
        for u in now.showing.iter().filter(|u| !prev.showing.contains(u)) {
            if let Some(s) = find(&now, u) {
                emit(self, &s, Some("source_show"), "show", src(u));
            }
        }
        for u in now.active.iter().filter(|u| !prev.active.contains(u)) {
            if let Some(s) = find(&now, u) {
                emit(self, &s, Some("source_activate"), "activate", src(u));
            }
        }
        for u in prev.active.iter().filter(|u| !now.active.contains(u)) {
            if let Some(s) = find(&now, u).or_else(|| find(&prev, u)) {
                emit(self, &s, Some("source_deactivate"), "deactivate", src(u));
            }
        }
        for u in prev.showing.iter().filter(|u| !now.showing.contains(u)) {
            if let Some(s) = find(&now, u).or_else(|| find(&prev, u)) {
                emit(self, &s, Some("source_hide"), "hide", src(u));
            }
        }
        // Éléments des scènes (`obs_scene_signals`).
        for (scene, items) in &now.items {
            let h = LSignal::Source(scene.clone());
            let base = |id: i64| {
                vec![
                    ("scene".to_owned(), CdVal::Scene(LScene(scene.clone()))),
                    ("item".to_owned(), CdVal::Item(LItem(scene.clone(), id))),
                ]
            };
            let Some((_, old)) = prev.items.iter().find(|(s, _)| s == scene) else { continue };
            for i in items {
                match old.iter().find(|o| o.id == i.id) {
                    None => self.scripts_signal(h.clone(), "item_add", base(i.id)),
                    Some(o) => {
                        if o.visible != i.visible {
                            let mut cd = base(i.id);
                            cd.push(("visible".into(), CdVal::Bool(i.visible)));
                            self.scripts_signal(h.clone(), "item_visible", cd);
                        }
                        if o.locked != i.locked {
                            let mut cd = base(i.id);
                            cd.push(("locked".into(), CdVal::Bool(i.locked)));
                            self.scripts_signal(h.clone(), "item_locked", cd);
                        }
                        if o.xform != i.xform {
                            self.scripts_signal(h.clone(), "item_transform", base(i.id));
                        }
                    }
                }
            }
            for o in old.iter().filter(|o| !items.iter().any(|i| i.id == o.id)) {
                self.scripts_signal(h.clone(), "item_remove", base(o.id));
            }
            let ids = |v: &[WItem]| -> Vec<i64> { v.iter().map(|i| i.id).collect() };
            let kept: Vec<i64> = ids(old).into_iter().filter(|x| items.iter().any(|i| i.id == *x)).collect();
            let kept_now: Vec<i64> = ids(items).into_iter().filter(|x| old.iter().any(|o| o.id == *x)).collect();
            if kept != kept_now {
                self.scripts_signal(h.clone(), "reorder", vec![("scene".into(), CdVal::Scene(LScene(scene.clone())))]);
            }
        }
        // Événements de l'interface.
        let mut ev = |n: &str| self.scripts.queue.push(Emit::Event(event(n)));
        if prev.studio != now.studio {
            ev(if now.studio { "STUDIO_MODE_ENABLED" } else { "STUDIO_MODE_DISABLED" });
        }
        if prev.scenes != now.scenes {
            ev("SCENE_LIST_CHANGED");
        }
        if prev.program != now.program {
            ev("SCENE_CHANGED");
        }
        if now.studio && prev.preview != now.preview {
            ev("PREVIEW_SCENE_CHANGED");
        }
        if prev.transitions != now.transitions {
            ev("TRANSITION_LIST_CHANGED");
        }
        if prev.transition != now.transition {
            ev("TRANSITION_CHANGED");
        }
        if prev.duration != now.duration {
            ev("TRANSITION_DURATION_CHANGED");
        }
        if prev.collections != now.collections {
            ev("SCENE_COLLECTION_LIST_CHANGED");
        }
        if prev.profile != now.profile {
            ev("PROFILE_CHANGING");
            ev("PROFILE_CHANGED");
        }
        if prev.profiles != now.profiles {
            ev("PROFILE_LIST_CHANGED");
        }
        if prev.tbar != now.tbar {
            ev("TBAR_VALUE_CHANGED");
        }
    }

    // ------------------------------------------------------------ hôte

    /// Les fonctions d'`obslua` qui touchent la collection et les sorties.
    fn script_op(&mut self, lua: &Lua, op: &str, args: MultiValue) -> mlua::Result<MultiValue> {
        let v: Vec<Value> = args.into_iter().collect();
        let a = A { f: op, v: &v };
        const ST: &str = "obs_source_t *";
        const SC: &str = "obs_scene_t *";
        const IT: &str = "obs_sceneitem_t *";
        const OT: &str = "obs_output_t *";
        macro_rules! ret {
            ($e:expr) => {
                return ($e).into_lua_multi(lua)
            };
        }
        let none = || Ok(MultiValue::new());
        // Source donnée en premier argument.
        let source = |this: &mut App, a: &A| -> mlua::Result<Option<SInfo>> {
            Ok(match a.ud::<LSource>(0, ST)? {
                Some(s) => this.script_source(&s.0),
                None => None,
            })
        };
        match op {
            "obs_get_source_by_name" => {
                let n = a.str(0)?;
                let s = self
                    .script_sources()
                    .into_iter()
                    .find(|s| s.s.name == n && !matches!(s.kind, SKind::Filter(_) | SKind::Transition));
                ret!(s.map(|s| LSource(s.s.uuid)))
            }
            "obs_get_source_by_uuid" => {
                let u = a.str(0)?;
                ret!(self.script_source(&u).map(|s| LSource(s.s.uuid)))
            }
            "obs_get_scene_by_name" => {
                let n = a.str(0)?;
                let s = self.script_sources().into_iter().find(|s| s.s.name == n && s.kind == SKind::Scene);
                ret!(s.map(|s| LScene(s.s.uuid)))
            }
            "obs_enum_sources" => {
                let t = lua.create_table()?;
                for s in self.script_sources().into_iter().filter(|s| matches!(s.kind, SKind::Input | SKind::Group)) {
                    t.raw_push(LSource(s.s.uuid))?;
                }
                ret!(t)
            }
            "obs_source_get_name" => ret!(source(self, &a)?.map(|s| s.s.name)),
            "obs_source_get_uuid" => ret!(source(self, &a)?.map(|s| s.s.uuid)),
            "obs_source_get_id" => ret!(source(self, &a)?.map(|s| s.s.versioned_id)),
            "obs_source_get_unversioned_id" => ret!(source(self, &a)?.map(|s| s.s.id)),
            "obs_source_get_type" => ret!(source(self, &a)?.map_or(0, |s| match s.kind {
                SKind::Input => 0,
                SKind::Filter(_) => 1,
                SKind::Transition => 2,
                SKind::Scene | SKind::Group => 3,
            })),
            "obs_source_get_output_flags" => {
                ret!(source(self, &a)?.map_or(0, |s| crate::ws_requests::output_flags(&s.s.versioned_id)))
            }
            "obs_source_get_settings" => {
                let Some(s) = source(self, &a)? else { return none() };
                let base = self.profile.as_ref().map_or((1920, 1080), |p| p.base);
                ret!(LData::new(crate::props::effective(&s.s.versioned_id, &s.s.settings, base)))
            }
            "obs_source_update" => {
                let (Some(s), Some(d)) = (source(self, &a)?, a.ud::<LData>(1, "obs_data_t *")?) else { return none() };
                let new = d.get();
                match &s.kind {
                    SKind::Filter(parent) => {
                        if let Some(doc) = self.doc.as_mut() {
                            doc.edit_filter_quiet(parent, &s.s.uuid, |x| x.apply(&new));
                        }
                    }
                    SKind::Transition => {
                        if let Some(doc) = self.doc.as_mut() {
                            doc.edit_transition_settings(&s.s.name, |x| x.apply(&new));
                        }
                    }
                    _ => {
                        if let Some(doc) = self.doc.as_mut() {
                            doc.edit_source_quiet(&s.s.uuid, |x| x.settings.apply(&new));
                        }
                    }
                }
                self.refresh();
                none()
            }
            "obs_source_active" | "obs_source_showing" => {
                let Some(s) = a.ud::<LSource>(0, ST)? else { ret!(false) };
                let (active, showing) = self.active_sets();
                ret!(if op == "obs_source_active" { active.contains(&s.0) } else { showing.contains(&s.0) })
            }
            "obs_source_get_width" | "obs_source_get_height" => {
                let Some(s) = a.ud::<LSource>(0, ST)? else { ret!(0) };
                let (w, h) = self.sizes.get(&s.0).copied().unwrap_or((0, 0));
                ret!(if op == "obs_source_get_width" { w } else { h })
            }
            "obs_source_get_base_width" | "obs_source_get_base_height" => {
                let Some(s) = a.ud::<LSource>(0, ST)? else { ret!(0) };
                let (w, h) = self.video.as_ref().and_then(|v| v.base_size(&s.0)).unwrap_or((0, 0));
                ret!(if op == "obs_source_get_base_width" { w } else { h })
            }
            "obs_filter_get_parent" => ret!(source(self, &a)?.and_then(|s| match s.kind {
                SKind::Filter(p) => Some(LSource(p)),
                _ => None,
            })),
            // `filter_target` : le filtre d'avant dans la chaîne, sinon la
            // source.
            "obs_filter_get_target" => {
                let Some(s) = source(self, &a)? else { return none() };
                let SKind::Filter(p) = &s.kind else { return none() };
                let target =
                    self.script_source(p).map(|ps| match ps.s.filters.iter().position(|f| f.uuid == s.s.uuid) {
                        Some(i) if i > 0 => LSource(ps.s.filters[i - 1].uuid.clone()),
                        _ => LSource(ps.s.uuid.clone()),
                    });
                ret!(target)
            }
            "obs_source_enabled" => ret!(source(self, &a)?.is_some_and(|s| s.s.enabled)),
            "obs_source_muted" => ret!(source(self, &a)?.is_some_and(|s| s.s.muted)),
            "obs_source_get_volume" => ret!(source(self, &a)?.map_or(0.0, |s| f64::from(s.s.volume))),
            "obs_source_get_balance_value" => ret!(source(self, &a)?.map_or(0.0, |s| f64::from(s.s.balance))),
            "obs_source_get_sync_offset" => ret!(source(self, &a)?.map_or(0, |s| s.s.sync)),
            "obs_source_get_audio_mixers" => ret!(source(self, &a)?.map_or(0, |s| s.s.mixers)),
            "obs_source_set_enabled"
            | "obs_source_set_muted"
            | "obs_source_set_volume"
            | "obs_source_set_balance_value"
            | "obs_source_set_sync_offset"
            | "obs_source_set_audio_mixers" => {
                let Some(s) = source(self, &a)? else { return none() };
                let v = a.at(1).clone();
                let num = a.n(1).unwrap_or(0.0);
                let flag = matches!(v, Value::Boolean(true));
                if op == "obs_source_set_enabled" || op == "obs_source_set_muted" {
                    a.b(1)?;
                } else {
                    a.n(1)?;
                }
                let edit = |x: &mut obs_scene::Source| match op {
                    "obs_source_set_enabled" => x.enabled = flag,
                    "obs_source_set_muted" => x.muted = flag,
                    "obs_source_set_volume" => x.volume = num as f32,
                    "obs_source_set_balance_value" => x.balance = num as f32,
                    "obs_source_set_sync_offset" => x.sync = num as i64,
                    _ => x.mixers = num as u32,
                };
                if let Some(doc) = self.doc.as_mut() {
                    match &s.kind {
                        SKind::Filter(parent) => {
                            doc.edit_source_quiet(parent, |p| {
                                if let Some(f) = p.filters.iter_mut().find(|f| f.uuid == s.s.uuid) {
                                    edit(f);
                                }
                            });
                        }
                        _ => {
                            doc.edit_source_quiet(&s.s.uuid, edit);
                        }
                    }
                }
                self.refresh();
                none()
            }
            "obs_source_get_monitoring_type" => {
                let Some(s) = a.ud::<LSource>(0, ST)? else { ret!(0) };
                let r = self.ws_data("GetInputAudioMonitorType", json!({"inputUuid": s.0}));
                ret!(r.and_then(|d| d.get("monitorType").and_then(Json::as_str).map(monitoring_int)).unwrap_or(0))
            }
            "obs_source_set_monitoring_type" => {
                let (Some(s), t) = (a.ud::<LSource>(0, ST)?, a.i(1)?) else { return none() };
                let name = match t {
                    1 => "OBS_MONITORING_TYPE_MONITOR_ONLY",
                    2 => "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT",
                    _ => "OBS_MONITORING_TYPE_NONE",
                };
                self.ws_call("SetInputAudioMonitorType", json!({"inputUuid": s.0, "monitorType": name}));
                none()
            }
            "obs_source_get_filter_by_name" => {
                let n = a.str(1)?;
                ret!(
                    source(self, &a)?.and_then(|s| s
                        .s
                        .filters
                        .iter()
                        .find(|f| f.name == n)
                        .map(|f| LSource(f.uuid.clone())))
                )
            }
            "obs_source_enum_filters" => {
                let t = lua.create_table()?;
                if let Some(s) = source(self, &a)? {
                    for f in &s.s.filters {
                        t.raw_push(LSource(f.uuid.clone()))?;
                    }
                }
                ret!(t)
            }
            "obs_source_filter_count" => ret!(source(self, &a)?.map_or(0, |s| s.s.filters.len())),
            "obs_source_set_name" => {
                let (Some(s), Some(n)) = (source(self, &a)?, a.s(1)?) else { return none() };
                if let Some(doc) = self.doc.as_mut()
                    && doc.rename(&s.s.uuid, &n).is_ok()
                {
                    self.refresh();
                }
                none()
            }
            "obs_source_remove" => {
                if let Some(s) = source(self, &a)?
                    && let Some(doc) = self.doc.as_mut()
                    && doc.remove_source(&s.s.uuid)
                {
                    self.refresh();
                }
                none()
            }
            "obs_source_is_scene" => ret!(source(self, &a)?.is_some_and(|s| s.kind == SKind::Scene)),
            "obs_source_is_group" => ret!(source(self, &a)?.is_some_and(|s| s.kind == SKind::Group)),
            "obs_source_media_play_pause"
            | "obs_source_media_restart"
            | "obs_source_media_stop"
            | "obs_source_media_next"
            | "obs_source_media_previous" => {
                let Some(s) = a.ud::<LSource>(0, ST)? else { return none() };
                let action = match op {
                    "obs_source_media_play_pause" => {
                        if a.b(1)? {
                            "PAUSE"
                        } else {
                            "PLAY"
                        }
                    }
                    "obs_source_media_restart" => "RESTART",
                    "obs_source_media_stop" => "STOP",
                    "obs_source_media_next" => "NEXT",
                    _ => "PREVIOUS",
                };
                self.ws_call(
                    "TriggerMediaInputAction",
                    json!({"inputUuid": s.0, "mediaAction": format!("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_{action}")}),
                );
                none()
            }
            "obs_source_media_get_duration" | "obs_source_media_get_time" | "obs_source_media_get_state" => {
                let Some(s) = a.ud::<LSource>(0, ST)? else { ret!(0) };
                let d = self.ws_data("GetMediaInputStatus", json!({"inputUuid": s.0}));
                let d = d.unwrap_or(Json::Null);
                ret!(match op {
                    "obs_source_media_get_duration" => d.get("mediaDuration").and_then(Json::as_i64).unwrap_or(0),
                    "obs_source_media_get_time" => d.get("mediaCursor").and_then(Json::as_i64).unwrap_or(0),
                    _ => d.get("mediaState").and_then(Json::as_str).map_or(0, media_state_int),
                })
            }
            "obs_source_media_set_time" => {
                let (Some(s), ms) = (a.ud::<LSource>(0, ST)?, a.i(1)?) else { return none() };
                self.ws_call("SetMediaInputCursor", json!({"inputUuid": s.0, "mediaCursor": ms}));
                none()
            }
            "obs_scene_from_source" => {
                ret!(source(self, &a)?.filter(|s| s.kind == SKind::Scene).map(|s| LScene(s.s.uuid)))
            }
            "obs_group_from_source" => {
                ret!(source(self, &a)?.filter(|s| s.kind == SKind::Group).map(|s| LScene(s.s.uuid)))
            }
            "obs_scene_find_source" | "obs_scene_find_source_recursive" => {
                let (Some(sc), n) = (a.ud::<LScene>(0, SC)?, a.str(1)?) else { return none() };
                let recursive = op.ends_with("recursive");
                let Ok(l) = &self.loaded else { return none() };
                let mut stack = vec![sc.0.clone()];
                while let Some(u) = stack.pop() {
                    let Some((_, scene)) = l.scenes.iter().find(|(s, _)| s.uuid == u) else { continue };
                    for i in &scene.items {
                        let Some(s) = l.source(&i.source_uuid) else { continue };
                        if s.name == n {
                            ret!(LItem(u.clone(), i.id));
                        }
                        if recursive && s.is_group() {
                            stack.push(s.uuid.clone());
                        }
                    }
                }
                none()
            }
            "obs_scene_find_sceneitem_by_id" => {
                let (Some(sc), id) = (a.ud::<LScene>(0, SC)?, a.i(1)?) else { return none() };
                let found = self.script_scene(&sc.0).is_some_and(|(_, s)| s.items.iter().any(|i| i.id == id));
                ret!(found.then_some(LItem(sc.0, id)))
            }
            "obs_scene_enum_items" | "obs_sceneitem_group_enum_items" => {
                let uuid = if op == "obs_scene_enum_items" {
                    a.ud::<LScene>(0, SC)?.map(|s| s.0)
                } else {
                    let it = a.ud::<LItem>(0, IT)?;
                    it.and_then(|it| {
                        self.script_scene(&it.0)
                            .and_then(|(_, s)| s.items.iter().find(|i| i.id == it.1).map(|i| i.source_uuid.clone()))
                    })
                };
                let Some(uuid) = uuid else { return none() };
                let Some((_, scene)) = self.script_scene(&uuid) else { return none() };
                let t = lua.create_table()?;
                for i in &scene.items {
                    t.raw_push(LItem(uuid.clone(), i.id))?;
                }
                ret!(t)
            }
            "obs_scene_add" => {
                let (Some(sc), Some(src)) = (a.ud::<LScene>(0, SC)?, a.ud::<LSource>(1, ST)?) else { return none() };
                let Some((scene, _)) = self.script_scene(&sc.0) else { return none() };
                let id = self.doc.as_mut().and_then(|d| d.add_existing(&scene.name, &src.0, true));
                self.refresh();
                ret!(id.map(|id| LItem(sc.0, id)))
            }
            "obs_sceneitem_get_source" => {
                let Some(it) = a.ud::<LItem>(0, IT)? else { return none() };
                ret!(
                    self.script_scene(&it.0).and_then(|(_, s)| s
                        .items
                        .iter()
                        .find(|i| i.id == it.1)
                        .map(|i| LSource(i.source_uuid.clone())))
                )
            }
            "obs_sceneitem_visible" | "obs_sceneitem_locked" | "obs_sceneitem_is_group" => {
                let Some(it) = a.ud::<LItem>(0, IT)? else { ret!(false) };
                let item = self.script_scene(&it.0).and_then(|(_, s)| s.items.into_iter().find(|i| i.id == it.1));
                ret!(item.is_some_and(|i| match op {
                    "obs_sceneitem_visible" => i.visible,
                    "obs_sceneitem_locked" => i.locked,
                    _ => i.is_group,
                }))
            }
            "obs_sceneitem_set_visible" | "obs_sceneitem_set_locked" => {
                let (Some(it), v) = (a.ud::<LItem>(0, IT)?, a.b(1)?) else { return none() };
                let (kind, key) = if op == "obs_sceneitem_set_visible" {
                    ("SetSceneItemEnabled", "sceneItemEnabled")
                } else {
                    ("SetSceneItemLocked", "sceneItemLocked")
                };
                self.ws_call(kind, json!({"sceneUuid": it.0, "sceneItemId": it.1, key: v}));
                none()
            }
            "obs_sceneitem_remove" => {
                if let Some(it) = a.ud::<LItem>(0, IT)? {
                    self.ws_call("RemoveSceneItem", json!({"sceneUuid": it.0, "sceneItemId": it.1}));
                }
                none()
            }
            "obs_sceneitem_get_pos"
            | "obs_sceneitem_get_scale"
            | "obs_sceneitem_get_rot"
            | "obs_sceneitem_get_alignment" => {
                let Some(it) = a.ud::<LItem>(0, IT)? else { ret!(0) };
                let t = self
                    .ws_data("GetSceneItemTransform", json!({"sceneUuid": it.0, "sceneItemId": it.1}))
                    .and_then(|d| d.get("sceneItemTransform").cloned())
                    .unwrap_or(Json::Null);
                let f = |k: &str| t.get(k).and_then(Json::as_f64).unwrap_or(0.0);
                match op {
                    "obs_sceneitem_get_rot" => ret!(f("rotation")),
                    "obs_sceneitem_get_alignment" => ret!(f("alignment") as i64),
                    _ => {
                        let (x, y) = if op == "obs_sceneitem_get_pos" {
                            (f("positionX"), f("positionY"))
                        } else {
                            (f("scaleX"), f("scaleY"))
                        };
                        if let Some(u) = a.any_ud(1)
                            && let Ok(mut v) = u.borrow_mut::<LVec2>()
                        {
                            v.x = x as f32;
                            v.y = y as f32;
                        }
                        none()
                    }
                }
            }
            "obs_sceneitem_set_pos"
            | "obs_sceneitem_set_scale"
            | "obs_sceneitem_set_rot"
            | "obs_sceneitem_set_alignment" => {
                let Some(it) = a.ud::<LItem>(0, IT)? else { return none() };
                let t = match op {
                    "obs_sceneitem_set_rot" => json!({"rotation": a.n(1)?}),
                    "obs_sceneitem_set_alignment" => json!({"alignment": a.i(1)?}),
                    _ => {
                        let Some(v) = a.ud::<LVec2>(1, "vec2 *")? else { return none() };
                        if op == "obs_sceneitem_set_pos" {
                            json!({"positionX": v.x, "positionY": v.y})
                        } else {
                            json!({"scaleX": v.x, "scaleY": v.y})
                        }
                    }
                };
                self.ws_call(
                    "SetSceneItemTransform",
                    json!({"sceneUuid": it.0, "sceneItemId": it.1, "sceneItemTransform": t}),
                );
                none()
            }
            "obs_sceneitem_set_order" | "obs_sceneitem_set_order_position" => {
                let (Some(it), n) = (a.ud::<LItem>(0, IT)?, a.i(1)?) else { return none() };
                let Some((_, scene)) = self.script_scene(&it.0) else { return none() };
                let count = scene.items.len() as i64;
                let Some(cur) = scene.items.iter().position(|i| i.id == it.1).map(|p| p as i64) else { return none() };
                let to = if op == "obs_sceneitem_set_order_position" {
                    n
                } else {
                    match n {
                        0 => cur + 1,
                        1 => cur - 1,
                        2 => count - 1,
                        _ => 0,
                    }
                };
                let to = to.clamp(0, (count - 1).max(0));
                if to != cur {
                    self.ws_call(
                        "SetSceneItemIndex",
                        json!({"sceneUuid": it.0, "sceneItemId": it.1, "sceneItemIndex": to}),
                    );
                }
                none()
            }
            // ---- interface
            "obs_frontend_get_scene_names" => {
                let t = lua.create_table()?;
                if let Ok(l) = &self.loaded {
                    for n in &l.order {
                        t.raw_push(n.clone())?;
                    }
                }
                ret!(t)
            }
            "obs_frontend_get_scenes" => {
                let t = lua.create_table()?;
                let order = self.loaded.as_ref().map(|l| l.order.clone()).unwrap_or_default();
                for n in order {
                    if let Some(u) = self.scene_uuid_by_name(&n) {
                        t.raw_push(LSource(u))?;
                    }
                }
                ret!(t)
            }
            "obs_frontend_get_current_scene" => {
                let p = self.program.clone();
                ret!(self.scene_uuid_by_name(&p).map(LSource))
            }
            "obs_frontend_get_current_preview_scene" => {
                if !self.studio {
                    return none();
                }
                let p = self.scene.clone();
                ret!(self.scene_uuid_by_name(&p).map(LSource))
            }
            "obs_frontend_set_current_scene" | "obs_frontend_set_current_preview_scene" => {
                if let Some(s) = a.ud::<LSource>(0, ST)? {
                    let kind = if op == "obs_frontend_set_current_scene" {
                        "SetCurrentProgramScene"
                    } else {
                        "SetCurrentPreviewScene"
                    };
                    self.ws_call(kind, json!({"sceneUuid": s.0}));
                }
                none()
            }
            "obs_frontend_preview_program_mode_active" => ret!(self.studio),
            "obs_frontend_set_preview_program_mode" => {
                let on = a.b(0)?;
                self.ws_call("SetStudioModeEnabled", json!({"studioModeEnabled": on}));
                none()
            }
            "obs_frontend_preview_program_trigger_transition" => {
                self.ws_call("TriggerStudioModeTransition", json!({}));
                none()
            }
            "obs_frontend_get_transitions" => {
                let t = lua.create_table()?;
                for tr in self.ws_transitions() {
                    t.raw_push(LSource(tr.1))?;
                }
                ret!(t)
            }
            "obs_frontend_get_current_transition" => {
                let (name, _) = self.ws_current_transition();
                ret!(self.ws_transitions().into_iter().find(|t| t.0 == name).map(|t| LSource(t.1)))
            }
            "obs_frontend_set_current_transition" => {
                if let Some(s) = a.ud::<LSource>(0, ST)?
                    && let Some(t) = self.ws_transitions().into_iter().find(|t| t.1 == s.0)
                {
                    self.ws_call("SetCurrentSceneTransition", json!({"transitionName": t.0}));
                }
                none()
            }
            "obs_frontend_get_transition_duration" => ret!(self.ws_current_transition().1),
            "obs_frontend_set_transition_duration" => {
                let ms = a.i(0)?;
                self.ws_call("SetCurrentSceneTransitionDuration", json!({"transitionDuration": ms}));
                none()
            }
            "obs_frontend_get_scene_collections" | "obs_frontend_get_profiles" => {
                let t = lua.create_table()?;
                let names: Vec<String> = if op == "obs_frontend_get_profiles" {
                    self.profiles.iter().map(|e| e.name.clone()).collect()
                } else {
                    self.collections.iter().map(|(n, _)| n.clone()).collect()
                };
                for n in names {
                    t.raw_push(n)?;
                }
                ret!(t)
            }
            "obs_frontend_get_current_scene_collection" => {
                ret!(
                    self.ws_data("GetSceneCollectionList", json!({}))
                        .and_then(|d| d.get("currentSceneCollectionName").and_then(Json::as_str).map(str::to_owned))
                )
            }
            "obs_frontend_get_current_profile" => {
                ret!(
                    self.ws_data("GetProfileList", json!({}))
                        .and_then(|d| d.get("currentProfileName").and_then(Json::as_str).map(str::to_owned))
                )
            }
            "obs_frontend_set_current_scene_collection" => {
                let n = a.str(0)?;
                self.scripts.deferred.push(("SetCurrentSceneCollection".into(), json!({"sceneCollectionName": n})));
                none()
            }
            "obs_frontend_set_current_profile" => {
                let n = a.str(0)?;
                self.scripts.deferred.push(("SetCurrentProfile".into(), json!({"profileName": n})));
                none()
            }
            "obs_frontend_streaming_start" => {
                self.ws_call("StartStream", json!({}));
                none()
            }
            "obs_frontend_streaming_stop" => {
                self.ws_call("StopStream", json!({}));
                none()
            }
            "obs_frontend_streaming_active" => ret!(self.streaming_active()),
            "obs_frontend_recording_start" => {
                self.ws_call("StartRecord", json!({}));
                none()
            }
            "obs_frontend_recording_stop" => {
                self.ws_call("StopRecord", json!({}));
                none()
            }
            "obs_frontend_recording_active" => ret!(self.recording_active()),
            "obs_frontend_recording_paused" => {
                ret!(self.rec_ui.rec.as_ref().is_some_and(crate::outputs::Recording::is_paused))
            }
            "obs_frontend_recording_pause" => {
                let pause = a.b(0)?;
                self.ws_call(if pause { "PauseRecord" } else { "ResumeRecord" }, json!({}));
                none()
            }
            "obs_frontend_replay_buffer_start" => {
                self.ws_call("StartReplayBuffer", json!({}));
                none()
            }
            "obs_frontend_replay_buffer_stop" => {
                self.ws_call("StopReplayBuffer", json!({}));
                none()
            }
            "obs_frontend_replay_buffer_save" => {
                self.ws_call("SaveReplayBuffer", json!({}));
                none()
            }
            "obs_frontend_replay_buffer_active" => ret!(self.replay_active()),
            "obs_frontend_start_virtualcam" => {
                self.ws_call("StartVirtualCam", json!({}));
                none()
            }
            "obs_frontend_stop_virtualcam" => {
                self.ws_call("StopVirtualCam", json!({}));
                none()
            }
            "obs_frontend_virtualcam_active" => ret!(self.vcam_active()),
            "obs_frontend_get_streaming_output" => {
                ret!((self.scripts.stream_seen || self.streaming_active()).then_some(LOutput::Stream))
            }
            "obs_frontend_get_recording_output" => ret!(LOutput::Record),
            "obs_frontend_get_replay_buffer_output" => {
                ret!((self.replay_available() || self.replay_active()).then_some(LOutput::Replay))
            }
            "obs_frontend_get_virtualcam_output" => ret!(LOutput::VirtualCam),
            "obs_frontend_save" => {
                self.save_scripts();
                if let Some(d) = self.doc.as_mut() {
                    d.save_now();
                }
                none()
            }
            "obs_output_get_name" | "obs_output_get_id" => {
                let Some(o) = a.ud::<LOutput>(0, OT)? else { ret!(None::<String>) };
                let (name, id) = self.script_output_names(o);
                ret!(Some(if op == "obs_output_get_name" { name } else { id.to_owned() }))
            }
            "obs_output_active" | "obs_output_paused" => {
                let Some(o) = a.ud::<LOutput>(0, OT)? else { ret!(false) };
                ret!(match (op, o) {
                    ("obs_output_paused", LOutput::Record) => {
                        self.rec_ui.rec.as_ref().is_some_and(crate::outputs::Recording::is_paused)
                    }
                    ("obs_output_paused", _) => false,
                    (_, LOutput::Stream) => self.streaming_active(),
                    (_, LOutput::Record) => self.recording_active(),
                    (_, LOutput::Replay) => self.replay_active(),
                    (_, LOutput::VirtualCam) => self.vcam_active(),
                })
            }
            "obs_output_get_total_bytes" | "obs_output_get_total_frames" | "obs_output_get_frames_dropped" => {
                let Some(o) = a.ud::<LOutput>(0, OT)? else { ret!(0) };
                let kind = match o {
                    LOutput::Stream => "GetStreamStatus",
                    LOutput::Record => "GetRecordStatus",
                    _ => ret!(0),
                };
                let d = self.ws_data(kind, json!({})).unwrap_or(Json::Null);
                let k = match op {
                    "obs_output_get_total_bytes" => "outputBytes",
                    "obs_output_get_total_frames" => "outputTotalFrames",
                    _ => "outputSkippedFrames",
                };
                ret!(d.get(k).and_then(Json::as_i64).unwrap_or(0))
            }
            "proc_handler_call" => {
                let Some(h) = a.ud::<LProc>(0, "proc_handler_t *")? else { ret!(false) };
                let name = a.str(1)?;
                let cd = a.ud::<LCd>(2, "calldata_t *")?;
                ret!(match (h, name.as_str()) {
                    (LProc::Output(LOutput::Replay), "save") => {
                        if self.replay_active() {
                            self.save_replay();
                        }
                        true
                    }
                    (LProc::Output(LOutput::Replay), "get_last_replay") => {
                        if let Some(cd) = cd {
                            cd.set("path", CdVal::Str(self.replay_ui.last.clone()));
                        }
                        true
                    }
                    // `proc_get_transition` de Transition Table.
                    (LProc::Core, "get_transition_table_transition") => {
                        if let Some(cd) = cd {
                            let s = |k: &str| match cd.get(k) {
                                Some(CdVal::Str(Some(v))) => Some(v),
                                _ => None,
                            };
                            let canvas = s("canvas").unwrap_or_else(|| crate::transition_table::MAIN.to_owned());
                            let (from, to) = (s("from_scene").unwrap_or_default(), s("to_scene").unwrap_or_default());
                            let (t, ms) = self.transition_table_get(&canvas, &from, &to);
                            cd.set("transition", CdVal::Str(Some(t)));
                            cd.set("duration", CdVal::Int(i64::from(ms)));
                        }
                        true
                    }
                    // `javascript_event` d'une source navigateur.
                    (LProc::Source(uuid), "javascript_event") => {
                        let is_browser = self
                            .loaded
                            .as_ref()
                            .ok()
                            .and_then(|l| l.source(&uuid))
                            .is_some_and(|s| s.id == "browser_source");
                        let s = |k: &str| match cd.as_ref().and_then(|c| c.get(k)) {
                            Some(CdVal::Str(Some(v))) => Some(v),
                            _ => None,
                        };
                        if is_browser
                            && let Some(ev) = s("eventName")
                            && let Some(v) = &self.video
                        {
                            v.browser_dispatch(&uuid, &ev, &s("jsonString").unwrap_or_else(|| "null".into()));
                        }
                        is_browser
                    }
                    // `vlcs_get_metadata` : « tag_id » → « tag_data ».
                    (LProc::Source(uuid), "get_metadata") => {
                        let is_vlc = self
                            .loaded
                            .as_ref()
                            .ok()
                            .and_then(|l| l.source(&uuid))
                            .is_some_and(|s| s.id == "vlc_source");
                        if is_vlc
                            && let Some(cd) = cd
                            && let Some(CdVal::Str(Some(tag))) = cd.get("tag_id")
                            && let Some(v) = &self.video
                            && let Some(val) = v.vlc_metadata(&uuid, &tag)
                        {
                            cd.set("tag_data", CdVal::Str(Some(val)));
                        }
                        is_vlc
                    }
                    // `game_capture_get_hooked`
                    (LProc::Source(uuid), "get_hooked") => {
                        let is_game = self
                            .loaded
                            .as_ref()
                            .ok()
                            .and_then(|l| l.source(&uuid))
                            .is_some_and(|s| s.id == "game_capture");
                        if is_game {
                            let h = self.video.as_ref().and_then(|v| v.game_hooked(&uuid));
                            if let Some(cd) = cd {
                                cd.set("hooked", CdVal::Bool(h.is_some()));
                                let h = h.unwrap_or_default();
                                cd.set("title", CdVal::Str(Some(h.title)));
                                cd.set("class", CdVal::Str(Some(h.class)));
                                cd.set("executable", CdVal::Str(Some(h.executable)));
                            }
                        }
                        is_game
                    }
                    (LProc::Output(LOutput::Record), "split_file") => {
                        let enabled = self.rec_ui.rec.as_ref().is_some_and(|r| r.plan.split.is_some());
                        if enabled {
                            self.split_recording();
                        }
                        if let Some(cd) = cd {
                            cd.set("split_file_enabled", CdVal::Bool(enabled));
                        }
                        true
                    }
                    _ => false,
                })
            }
            _ => Err(mlua::Error::RuntimeError(format!("{op}: fonction inconnue"))),
        }
    }
}
