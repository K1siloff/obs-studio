//! Module `obslua` des scripts Lua (`obs-scripting-lua.c`, le module SWIG
//! `obslua` et `obs-scripting-lua-frontend.c`).
//!
//! Les objets de libobs passés aux scripts sont des poignées : une source
//! est désignée par son UUID, un élément de scène par sa scène et son
//! identifiant, une sortie par son rôle. Les fonctions qui lisent ou
//! changent la collection et les sorties passent par l'application
//! ([`HOST_OPS`], voir `scripting.rs`) ; les autres (`obs_data_*`,
//! propriétés, `calldata_*`, minuteurs, rappels, raccourcis, journal) sont
//! ici.
//!
//! `obs_data_t` : un objet lu par `obs_data_get_obj`, `obs_data_get_array`
//! ou `obs_data_array_item` reste lié à son parent (une modification s'y
//! voit, comme en C) ; un objet passé à `obs_data_set_obj`,
//! `obs_data_set_array` ou `obs_data_array_push_back` y est copié à ce
//! moment-là.

use obs_data::{Data, DataArray};
use obs_platform::lua::mlua::{
    self, AnyUserData, Function, IntoLuaMulti, Lua, MetaMethod, MultiValue, Result, Table, UserData, UserDataFields,
    UserDataMethods, Value,
};
use obs_properties::{
    ButtonType, ComboFormat, ComboType, EditableListType, GroupType, ListValue, PathType, Properties, Property,
    PropertyContainer, PropertyKind, TextInfoType, TextType,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const LOG_ERROR: i32 = 100;
pub const LOG_WARNING: i32 = 200;
pub const LOG_INFO: i32 = 300;
pub const LOG_DEBUG: i32 = 400;

/// `OBS_INVALID_HOTKEY_ID` (`~(obs_hotkey_id)0`).
pub const INVALID_HOTKEY: obs_hotkey::HotkeyId = usize::MAX;

/// Ordre d'inscription de tous les rappels de tous les scripts.
static SEQ: AtomicU64 = AtomicU64::new(1);
/// `obs_get_video_frame_time` : horodatage de l'image en cours (ns).
static FRAME_TS: AtomicU64 = AtomicU64::new(0);

pub fn set_frame_time(ns: u64) {
    FRAME_TS.store(ns, Ordering::Relaxed);
}

pub fn frame_time() -> u64 {
    FRAME_TS.load(Ordering::Relaxed)
}

/// `os_gettime_ns`
pub fn gettime_ns() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    // Départ non nul, comme une horloge système.
    1_000_000_000 + START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
}

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Rang d'enregistrement d'un rappel tenu hors de cette table
/// (`script_tick` d'un script).
pub(crate) fn next_seq_pub() -> u64 {
    next_seq()
}

// ------------------------------------------------------------ journal

/// Journal des scripts (`ScriptLogWindow`) : toutes les lignes, chacune
/// précédée d'un saut de ligne comme dans OBS.
#[derive(Debug, Default)]
pub struct ScriptLog {
    pub text: String,
    /// Un avertissement ou une erreur est arrivé : la fenêtre s'ouvre.
    pub popup: bool,
}

impl ScriptLog {
    /// `script_log_va` : `[Lua: fichier] message` dans le journal
    /// d'OBS (2 048 octets au plus), `[fichier] message` dans la fenêtre.
    pub fn add(&mut self, lang: &str, file: &str, level: i32, msg: &str) {
        let prefix = format!("[{lang}: {file}] ");
        let room = 2047usize.saturating_sub(prefix.len());
        let msg = if msg.len() > room {
            String::from_utf8_lossy(&msg.as_bytes()[..room]).into_owned()
        } else {
            msg.to_owned()
        };
        match level {
            l if l <= LOG_ERROR => log::error!("{prefix}{msg}"),
            l if l <= LOG_WARNING => log::warn!("{prefix}{msg}"),
            l if l <= LOG_INFO => log::info!("{prefix}{msg}"),
            _ => log::debug!("{prefix}{msg}"),
        }
        self.text.push('\n');
        self.text.push_str(&format!("[{file}] {msg}"));
        if level <= LOG_WARNING {
            self.popup = true;
        }
    }

    /// `script_log_va` sans script : `[Unknown Script] message`.
    pub fn add_unknown(&mut self, level: i32, msg: &str) {
        let line = format!("[Unknown Script] {msg}");
        match level {
            l if l <= LOG_ERROR => log::error!("{line}"),
            l if l <= LOG_WARNING => log::warn!("{line}"),
            l if l <= LOG_INFO => log::info!("{line}"),
            _ => log::debug!("{line}"),
        }
        self.text.push('\n');
        self.text.push_str(&line);
        if level <= LOG_WARNING {
            self.popup = true;
        }
    }

    pub fn clear(&mut self) {
        self.text.clear();
    }
}

// ------------------------------------------------------------ poignées

/// `obs_source_t *` (entrée, scène, groupe, filtre ou transition).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LSource(pub String);
/// `obs_scene_t *` (scène ou groupe, par l'UUID de sa source).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LScene(pub String);
/// `obs_sceneitem_t *` : UUID de la scène, identifiant de l'élément.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LItem(pub String, pub i64);
/// `obs_output_t *` des sorties de l'interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LOutput {
    Stream,
    Record,
    Replay,
    VirtualCam,
}
/// `signal_handler_t *`
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LSignal {
    Core,
    Source(String),
    Output(LOutput),
}
/// `proc_handler_t *`
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LProc {
    Core,
    Source(String),
    Output(LOutput),
}

macro_rules! handle {
    ($($t:ty),*) => {$(
        impl UserData for $t {
            fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
                m.add_meta_method(MetaMethod::Eq, |_, a, b: AnyUserData| {
                    Ok(b.borrow::<Self>().map(|b| *a == *b).unwrap_or(false))
                });
            }
        }
    )*};
}
handle!(LSource, LScene, LItem, LOutput, LSignal, LProc);

/// `struct vec2`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LVec2 {
    pub x: f32,
    pub y: f32,
}

impl UserData for LVec2 {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("x", |_, v| Ok(v.x));
        f.add_field_method_get("y", |_, v| Ok(v.y));
        f.add_field_method_set("x", |_, v, x: f32| {
            v.x = x;
            Ok(())
        });
        f.add_field_method_set("y", |_, v, y: f32| {
            v.y = y;
            Ok(())
        });
    }
}

// ------------------------------------------------------------ obs_data

#[derive(Debug)]
pub enum Node {
    Obj(Data),
    Arr(DataArray),
}

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Obj(String),
    Arr(String),
    Idx(usize),
}

/// `obs_data_t *` : un objet racine ou un objet rangé dans une racine.
#[derive(Clone, Debug)]
pub struct LData {
    root: Rc<RefCell<Node>>,
    path: Vec<Step>,
}

/// `obs_data_array_t *`
#[derive(Clone, Debug)]
pub struct LArray {
    root: Rc<RefCell<Node>>,
    path: Vec<Step>,
}

impl PartialEq for LData {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.root, &o.root) && self.path == o.path
    }
}

impl PartialEq for LArray {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.root, &o.root) && self.path == o.path
    }
}

handle!(LData, LArray);

enum Cur<'a> {
    O(&'a mut Data),
    A(&'a mut DataArray),
}

fn resolve<'a>(node: &'a mut Node, path: &[Step]) -> Option<Cur<'a>> {
    let mut cur = match node {
        Node::Obj(d) => Cur::O(d),
        Node::Arr(a) => Cur::A(a),
    };
    for s in path {
        cur = match (cur, s) {
            (Cur::O(d), Step::Obj(k)) => Cur::O(d.get_obj_mut(k)?),
            (Cur::O(d), Step::Arr(k)) => Cur::A(d.get_array_mut(k)?),
            (Cur::A(a), Step::Idx(i)) => Cur::O(a.get_mut(*i)?),
            _ => return None,
        };
    }
    Some(cur)
}

impl LData {
    pub fn new(d: Data) -> Self {
        Self { root: Rc::new(RefCell::new(Node::Obj(d))), path: Vec::new() }
    }

    /// Même objet que celui de l'application (réglages d'un script).
    pub fn shared(root: Rc<RefCell<Node>>) -> Self {
        Self { root, path: Vec::new() }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut Data) -> R) -> Option<R> {
        let mut n = self.root.borrow_mut();
        match resolve(&mut n, &self.path)? {
            Cur::O(d) => Some(f(d)),
            Cur::A(_) => None,
        }
    }

    pub fn get(&self) -> Data {
        self.with(|d| d.clone()).unwrap_or_default()
    }

    fn child(&self, s: Step) -> Self {
        let mut path = self.path.clone();
        path.push(s);
        Self { root: self.root.clone(), path }
    }
}

impl LArray {
    pub fn new(a: DataArray) -> Self {
        Self { root: Rc::new(RefCell::new(Node::Arr(a))), path: Vec::new() }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut DataArray) -> R) -> Option<R> {
        let mut n = self.root.borrow_mut();
        match resolve(&mut n, &self.path)? {
            Cur::A(a) => Some(f(a)),
            Cur::O(_) => None,
        }
    }

    pub fn get(&self) -> DataArray {
        self.with(|a| a.clone()).unwrap_or_default()
    }
}

// ------------------------------------------------------------ propriétés

/// `obs_properties_t *` : la liste du haut ou un groupe qui y est attaché.
#[derive(Clone, Debug)]
pub struct LProps {
    pub root: Rc<RefCell<Properties>>,
    pub group: Option<String>,
}

/// `obs_property_t *`
#[derive(Clone, Debug)]
pub struct LProp {
    pub root: Rc<RefCell<Properties>>,
    pub name: String,
}

impl PartialEq for LProps {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.root, &o.root) && self.group == o.group
    }
}

impl PartialEq for LProp {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.root, &o.root) && self.name == o.name
    }
}

handle!(LProps, LProp);

impl LProps {
    pub fn new() -> Self {
        Self { root: Rc::new(RefCell::new(Properties::new())), group: None }
    }

    fn add(&self, p: Property) -> Option<LProp> {
        let name = p.name().to_owned();
        let mut root = self.root.borrow_mut();
        let added = match &self.group {
            None => root.add(p).is_some(),
            Some(g) => root.group_mut(g).and_then(|mut c| c.add(p).map(|_| ())).is_some(),
        };
        added.then(|| LProp { root: self.root.clone(), name })
    }
}

impl LProp {
    fn with<R>(&self, f: impl FnOnce(&mut Property) -> R) -> Option<R> {
        self.root.borrow_mut().get_mut(&self.name).map(f)
    }
}

// ------------------------------------------------------------ calldata

#[derive(Clone, Debug, PartialEq)]
pub enum CdVal {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Option<String>),
    Source(LSource),
    Scene(LScene),
    Item(LItem),
    Output(LOutput),
}

/// `calldata_t *`
#[derive(Clone, Debug, Default)]
pub struct LCd(pub Rc<RefCell<Vec<(String, CdVal)>>>);

impl PartialEq for LCd {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.0, &o.0)
    }
}

handle!(LCd);

impl LCd {
    pub fn from(v: Vec<(String, CdVal)>) -> Self {
        Self(Rc::new(RefCell::new(v)))
    }

    pub fn get(&self, k: &str) -> Option<CdVal> {
        self.0.borrow().iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
    }

    pub fn set(&self, k: &str, v: CdVal) {
        let mut d = self.0.borrow_mut();
        match d.iter_mut().find(|(n, _)| n == k) {
            Some(e) => e.1 = v,
            None => d.push((k.to_owned(), v)),
        }
    }
}

// ------------------------------------------------------------ rappels

/// Ce à quoi un rappel est attaché.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// `timer_add` : intervalle et dernier passage (ns).
    Timer { interval: u64, last_ts: u64 },
    /// `obs_add_tick_callback`
    Tick,
    /// `obs_frontend_add_event_callback`
    Event,
    /// `obs_frontend_add_save_callback`
    Save,
    /// `signal_handler_connect`
    Signal(LSignal, String),
    /// `signal_handler_connect_global`
    SignalGlobal(LSignal),
    /// `obs_hotkey_register_frontend`
    Hotkey(obs_hotkey::HotkeyId),
    /// `obs_properties_add_button`
    Button(String),
    /// `obs_property_set_modified_callback`
    Modified(String),
}

#[derive(Clone, Debug)]
pub struct Cb {
    /// Ordre d'inscription, commun à tous les scripts.
    pub id: u64,
    pub func: Function,
    pub kind: Kind,
}

/// Pressions de raccourcis en attente : script, rappel, appuyé.
pub type HkQueue = Arc<Mutex<Vec<(u64, u64, bool)>>>;

/// État d'un script dans son état Lua (`struct obs_lua_script`).
pub struct St {
    pub uid: u64,
    pub file: String,
    /// « Lua » ou « Python » (`script->type` dans le journal).
    pub lang: &'static str,
    /// Dossier du script (`script_path()`), avec `/`.
    /// Du plus ancien au plus récent ; la recherche part du plus récent
    /// (`first_callback` est la tête de liste en C).
    pub cbs: Vec<Cb>,
    /// `current_lua_cb`
    pub current: Option<u64>,
    pub log: Rc<RefCell<ScriptLog>>,
    pub hotkeys: Arc<obs_hotkey::Hotkeys>,
    pub hk_queue: HkQueue,
    /// Noms des propriétés dont le rappel « modifié » a été demandé.
    pub recorder: Arc<Mutex<Vec<String>>>,
    /// Types de sources inscrits par ce script (`obs_register_source`).
    pub sources: Vec<gfx::SrcDef>,
    /// Dessins en cours et textures du script.
    pub gfx: gfx::Gfx,
}

fn st(lua: &Lua) -> mlua::AppDataRefMut<'_, St> {
    lua.app_data_mut::<St>().expect("état du script")
}

pub fn add_cb(lua: &Lua, func: Function, kind: Kind) -> u64 {
    let id = next_seq();
    st(lua).cbs.push(Cb { id, func, kind });
    id
}

/// `find_next_lua_obs_callback` : du plus récent au plus ancien.
fn find_cb(lua: &Lua, func: &Function, mut ok: impl FnMut(&Kind) -> bool) -> Option<u64> {
    st(lua).cbs.iter().rev().find(|c| c.func == *func && ok(&c.kind)).map(|c| c.id)
}

/// `remove_lua_obs_callback` (avec `on_remove` des raccourcis).
pub fn remove_cb(lua: &Lua, id: u64) {
    let mut s = st(lua);
    let Some(i) = s.cbs.iter().position(|c| c.id == id) else { return };
    let cb = s.cbs.remove(i);
    if let Kind::Hotkey(h) = cb.kind
        && h != INVALID_HOTKEY
    {
        s.hotkeys.unregister(h);
    }
}

/// Message d'une erreur Lua comme `lua_tostring(script, -1)`.
pub fn error_text(e: &mlua::Error) -> String {
    let t = match e {
        mlua::Error::RuntimeError(m) => m.clone(),
        mlua::Error::SyntaxError { message, .. } => message.clone(),
        mlua::Error::CallbackError { cause, .. } => return error_text(cause),
        mlua::Error::WithContext { cause, .. } => return error_text(cause),
        other => other.to_string(),
    };
    match t.find("\nstack traceback:") {
        Some(i) => t[..i].to_owned(),
        None => t,
    }
}

/// `call_func_` : un appel protégé, l'erreur part au journal.
pub fn call<R: mlua::FromLuaMulti>(
    lua: &Lua,
    f: &Function,
    args: impl IntoLuaMulti,
    what: &str,
    display: &str,
) -> Option<R> {
    match f.call::<R>(args) {
        Ok(r) => Some(r),
        Err(e) => {
            let (log, file, lang) = {
                let s = st(lua);
                (s.log.clone(), s.file.clone(), s.lang)
            };
            log.borrow_mut().add(
                lang,
                &file,
                LOG_WARNING,
                &format!("Failed to call {what} for {display}: {}", error_text(&e)),
            );
            None
        }
    }
}

/// Appelle un rappel en le désignant comme `current_lua_cb`.
pub fn call_cb<R: mlua::FromLuaMulti>(lua: &Lua, id: u64, args: impl IntoLuaMulti, what: &str) -> Option<R> {
    let f = st(lua).cbs.iter().find(|c| c.id == id).map(|c| c.func.clone())?;
    let prev = st(lua).current.replace(id);
    let r = call(lua, &f, args, what, what);
    st(lua).current = prev;
    r
}

pub fn log_from(lua: &Lua, level: i32, msg: &str) {
    let (log, file, lang) = {
        let s = st(lua);
        (s.log.clone(), s.file.clone(), s.lang)
    };
    log.borrow_mut().add(lang, &file, level, msg);
}

// ------------------------------------------------------------ arguments

/// Arguments d'une fonction, vérifiés comme le fait SWIG.
pub struct A<'a> {
    pub f: &'a str,
    pub v: &'a [Value],
}

pub fn lua_type(v: &Value) -> &'static str {
    match v {
        Value::Nil => "nil",
        Value::Boolean(_) => "boolean",
        Value::Integer(_) | Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Table(_) => "table",
        Value::Function(_) => "function",
        Value::UserData(_) | Value::LightUserData(_) => "userdata",
        Value::Thread(_) => "thread",
        _ => "?",
    }
}

impl A<'_> {
    pub fn at(&self, i: usize) -> &Value {
        self.v.get(i).unwrap_or(&Value::Nil)
    }

    fn err(&self, i: usize, want: &str) -> mlua::Error {
        mlua::Error::RuntimeError(format!(
            "Error in {} (arg {}), expected '{}' got '{}'",
            self.f,
            i + 1,
            want,
            lua_type(self.at(i))
        ))
    }

    /// Pointeur : `nil` donne `NULL`.
    pub fn ud<T: UserData + Clone + 'static>(&self, i: usize, want: &str) -> Result<Option<T>> {
        match self.at(i) {
            Value::Nil => Ok(None),
            Value::UserData(u) => u.borrow::<T>().map(|r| Some(r.clone())).map_err(|_| self.err(i, want)),
            _ => Err(self.err(i, want)),
        }
    }

    pub fn any_ud(&self, i: usize) -> Option<AnyUserData> {
        match self.at(i) {
            Value::UserData(u) => Some(u.clone()),
            _ => None,
        }
    }

    /// `const char *` : `nil` donne `NULL`, un nombre est converti.
    pub fn s(&self, i: usize) -> Result<Option<String>> {
        match self.at(i) {
            Value::Nil => Ok(None),
            Value::String(s) => Ok(Some(s.to_string_lossy())),
            Value::Integer(n) => Ok(Some(n.to_string())),
            Value::Number(n) => Ok(Some(lua_number_string(*n))),
            _ => Err(self.err(i, "char const *")),
        }
    }

    /// Texte obligatoire (`NULL` vu comme vide).
    pub fn str(&self, i: usize) -> Result<String> {
        Ok(self.s(i)?.unwrap_or_default())
    }

    pub fn n(&self, i: usize) -> Result<f64> {
        match self.at(i) {
            Value::Integer(n) => Ok(*n as f64),
            Value::Number(n) => Ok(*n),
            Value::String(s) => {
                s.to_str().ok().and_then(|s| s.trim().parse::<f64>().ok()).ok_or_else(|| self.err(i, "number"))
            }
            _ => Err(self.err(i, "number")),
        }
    }

    pub fn i(&self, i: usize) -> Result<i64> {
        self.n(i).map(|n| n as i64)
    }

    pub fn b(&self, i: usize) -> Result<bool> {
        match self.at(i) {
            Value::Boolean(b) => Ok(*b),
            _ => Err(self.err(i, "bool")),
        }
    }

    pub fn func(&self, i: usize) -> Option<Function> {
        match self.at(i) {
            Value::Function(f) => Some(f.clone()),
            _ => None,
        }
    }
}

/// `lua_tostring` d'un nombre (`%.14g`).
fn lua_number_string(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        let s = format!("{n:.14e}");
        // Repli simple : la forme courte de Rust suffit hors cas extrêmes.
        let short = format!("{n}");
        if short.len() <= 17 { short } else { s }
    }
}

type Op = dyn Fn(&Lua, &A) -> Result<MultiValue>;

fn reg(lua: &Lua, t: &Table, name: &'static str, n: Option<(usize, usize)>, f: Box<Op>) -> Result<()> {
    let func = lua.create_function(move |lua, mv: MultiValue| {
        let v: Vec<Value> = mv.into_iter().collect();
        if let Some((lo, hi)) = n
            && (v.len() < lo || v.len() > hi)
        {
            return Err(mlua::Error::RuntimeError(format!(
                "Error in {name} expected {lo}..{hi} args, got {}",
                v.len()
            )));
        }
        f(lua, &A { f: name, v: &v })
    })?;
    t.raw_set(name, func)
}

macro_rules! def {
    ($lua:expr, $t:expr, $name:literal, $n:expr, |$l:ident, $a:ident| $body:expr) => {
        reg(
            $lua,
            $t,
            $name,
            Some(($n, $n)),
            Box::new(move |$l: &Lua, $a: &A| -> Result<MultiValue> {
                let l = $l;
                let _ = $a;
                ($body).and_then(|r| r.into_lua_multi(l))
            }),
        )?
    };
}

fn ok<T>(v: T) -> Result<T> {
    Ok(v)
}

fn none() -> Result<MultiValue> {
    Ok(MultiValue::new())
}

/// `nil` rendu par SWIG pour un pointeur nul.
fn nil() -> Result<MultiValue> {
    Ok(MultiValue::from_vec(vec![Value::Nil]))
}

// ------------------------------------------------------------ constantes

pub const FRONTEND_EVENTS: [&str; 44] = [
    "STREAMING_STARTING",
    "STREAMING_STARTED",
    "STREAMING_STOPPING",
    "STREAMING_STOPPED",
    "RECORDING_STARTING",
    "RECORDING_STARTED",
    "RECORDING_STOPPING",
    "RECORDING_STOPPED",
    "SCENE_CHANGED",
    "SCENE_LIST_CHANGED",
    "TRANSITION_CHANGED",
    "TRANSITION_STOPPED",
    "TRANSITION_LIST_CHANGED",
    "SCENE_COLLECTION_CHANGED",
    "SCENE_COLLECTION_LIST_CHANGED",
    "PROFILE_CHANGED",
    "PROFILE_LIST_CHANGED",
    "EXIT",
    "REPLAY_BUFFER_STARTING",
    "REPLAY_BUFFER_STARTED",
    "REPLAY_BUFFER_STOPPING",
    "REPLAY_BUFFER_STOPPED",
    "STUDIO_MODE_ENABLED",
    "STUDIO_MODE_DISABLED",
    "PREVIEW_SCENE_CHANGED",
    "SCENE_COLLECTION_CLEANUP",
    "FINISHED_LOADING",
    "RECORDING_PAUSED",
    "RECORDING_UNPAUSED",
    "TRANSITION_DURATION_CHANGED",
    "REPLAY_BUFFER_SAVED",
    "VIRTUALCAM_STARTED",
    "VIRTUALCAM_STOPPED",
    "TBAR_VALUE_CHANGED",
    "SCENE_COLLECTION_CHANGING",
    "PROFILE_CHANGING",
    "SCRIPTING_SHUTDOWN",
    "PROFILE_RENAMED",
    "SCENE_COLLECTION_RENAMED",
    "THEME_CHANGED",
    "SCREENSHOT_TAKEN",
    "CANVAS_ADDED",
    "CANVAS_REMOVED",
    "REPLAY_BUFFER_SAVING",
];

/// Numéro d'un événement `OBS_FRONTEND_EVENT_*`.
pub fn event(name: &str) -> i64 {
    FRONTEND_EVENTS.iter().position(|e| *e == name).expect("événement connu") as i64
}

const CONSTANTS: &[(&str, f64)] = &[
    ("LOG_ERROR", LOG_ERROR as f64),
    ("LOG_WARNING", LOG_WARNING as f64),
    ("LOG_INFO", LOG_INFO as f64),
    ("LOG_DEBUG", LOG_DEBUG as f64),
    ("OBS_INVALID_HOTKEY_ID", u64::MAX as f64),
    ("OBS_INVALID_HOTKEY_PAIR_ID", u64::MAX as f64),
    ("OBS_COMBO_TYPE_INVALID", 0.0),
    ("OBS_COMBO_TYPE_EDITABLE", 1.0),
    ("OBS_COMBO_TYPE_LIST", 2.0),
    ("OBS_COMBO_TYPE_RADIO", 3.0),
    ("OBS_COMBO_FORMAT_INVALID", 0.0),
    ("OBS_COMBO_FORMAT_INT", 1.0),
    ("OBS_COMBO_FORMAT_FLOAT", 2.0),
    ("OBS_COMBO_FORMAT_STRING", 3.0),
    ("OBS_COMBO_FORMAT_BOOL", 4.0),
    ("OBS_TEXT_DEFAULT", 0.0),
    ("OBS_TEXT_PASSWORD", 1.0),
    ("OBS_TEXT_MULTILINE", 2.0),
    ("OBS_TEXT_INFO", 3.0),
    ("OBS_TEXT_INFO_NORMAL", 0.0),
    ("OBS_TEXT_INFO_WARNING", 1.0),
    ("OBS_TEXT_INFO_ERROR", 2.0),
    ("OBS_PATH_FILE", 0.0),
    ("OBS_PATH_FILE_SAVE", 1.0),
    ("OBS_PATH_DIRECTORY", 2.0),
    ("OBS_NUMBER_SCROLLER", 0.0),
    ("OBS_NUMBER_SLIDER", 1.0),
    ("OBS_EDITABLE_LIST_TYPE_STRINGS", 0.0),
    ("OBS_EDITABLE_LIST_TYPE_FILES", 1.0),
    ("OBS_EDITABLE_LIST_TYPE_FILES_AND_URLS", 2.0),
    ("OBS_GROUP_NORMAL", 1.0),
    ("OBS_GROUP_CHECKABLE", 2.0),
    ("OBS_BUTTON_DEFAULT", 0.0),
    ("OBS_BUTTON_URL", 1.0),
    ("OBS_PROPERTY_INVALID", 0.0),
    ("OBS_PROPERTY_BOOL", 1.0),
    ("OBS_PROPERTY_INT", 2.0),
    ("OBS_PROPERTY_FLOAT", 3.0),
    ("OBS_PROPERTY_TEXT", 4.0),
    ("OBS_PROPERTY_PATH", 5.0),
    ("OBS_PROPERTY_LIST", 6.0),
    ("OBS_PROPERTY_COLOR", 7.0),
    ("OBS_PROPERTY_BUTTON", 8.0),
    ("OBS_PROPERTY_FONT", 9.0),
    ("OBS_PROPERTY_EDITABLE_LIST", 10.0),
    ("OBS_PROPERTY_FRAME_RATE", 11.0),
    ("OBS_PROPERTY_GROUP", 12.0),
    ("OBS_PROPERTY_COLOR_ALPHA", 13.0),
    ("OBS_PROPERTIES_DEFER_UPDATE", 1.0),
    ("OBS_DATA_NULL", 0.0),
    ("OBS_DATA_STRING", 1.0),
    ("OBS_DATA_NUMBER", 2.0),
    ("OBS_DATA_BOOLEAN", 3.0),
    ("OBS_DATA_OBJECT", 4.0),
    ("OBS_DATA_ARRAY", 5.0),
    ("OBS_DATA_NUM_INVALID", 0.0),
    ("OBS_DATA_NUM_INT", 1.0),
    ("OBS_DATA_NUM_DOUBLE", 2.0),
    ("OBS_SOURCE_TYPE_INPUT", 0.0),
    ("OBS_SOURCE_TYPE_FILTER", 1.0),
    ("OBS_SOURCE_TYPE_TRANSITION", 2.0),
    ("OBS_SOURCE_TYPE_SCENE", 3.0),
    ("OBS_SOURCE_VIDEO", 1.0),
    ("OBS_SOURCE_AUDIO", 2.0),
    ("OBS_SOURCE_ASYNC", 4.0),
    ("OBS_SOURCE_ASYNC_VIDEO", 5.0),
    ("OBS_SOURCE_CUSTOM_DRAW", 8.0),
    ("OBS_SOURCE_INTERACTION", 32.0),
    ("OBS_SOURCE_COMPOSITE", 64.0),
    ("OBS_SOURCE_DO_NOT_DUPLICATE", 128.0),
    ("OBS_SOURCE_DEPRECATED", 256.0),
    ("OBS_SOURCE_DO_NOT_SELF_MONITOR", 512.0),
    ("OBS_SOURCE_CAP_DISABLED", 1024.0),
    ("OBS_SOURCE_CAP_OBSOLETE", 1024.0),
    ("OBS_SOURCE_MONITOR_BY_DEFAULT", 2048.0),
    ("OBS_SOURCE_SUBMIX", 4096.0),
    ("OBS_SOURCE_CONTROLLABLE_MEDIA", 8192.0),
    ("OBS_SOURCE_CEA_708", 16384.0),
    ("OBS_SOURCE_SRGB", 32768.0),
    ("OBS_SOURCE_CAP_DONT_SHOW_PROPERTIES", 65536.0),
    ("OBS_SOURCE_REQUIRES_CANVAS", 131072.0),
    ("OBS_MONITORING_TYPE_NONE", 0.0),
    ("OBS_MONITORING_TYPE_MONITOR_ONLY", 1.0),
    ("OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT", 2.0),
    ("OBS_MEDIA_STATE_NONE", 0.0),
    ("OBS_MEDIA_STATE_PLAYING", 1.0),
    ("OBS_MEDIA_STATE_OPENING", 2.0),
    ("OBS_MEDIA_STATE_BUFFERING", 3.0),
    ("OBS_MEDIA_STATE_PAUSED", 4.0),
    ("OBS_MEDIA_STATE_STOPPED", 5.0),
    ("OBS_MEDIA_STATE_ENDED", 6.0),
    ("OBS_MEDIA_STATE_ERROR", 7.0),
    ("OBS_ALIGN_CENTER", 0.0),
    ("OBS_ALIGN_LEFT", 1.0),
    ("OBS_ALIGN_RIGHT", 2.0),
    ("OBS_ALIGN_TOP", 4.0),
    ("OBS_ALIGN_BOTTOM", 8.0),
    ("OBS_ORDER_MOVE_UP", 0.0),
    ("OBS_ORDER_MOVE_DOWN", 1.0),
    ("OBS_ORDER_MOVE_TOP", 2.0),
    ("OBS_ORDER_MOVE_BOTTOM", 3.0),
    ("OBS_OUTPUT_SUCCESS", 0.0),
    ("OBS_OUTPUT_BAD_PATH", -1.0),
    ("OBS_OUTPUT_CONNECT_FAILED", -2.0),
    ("OBS_OUTPUT_INVALID_STREAM", -3.0),
    ("OBS_OUTPUT_ERROR", -4.0),
    ("OBS_OUTPUT_DISCONNECTED", -5.0),
    ("OBS_OUTPUT_UNSUPPORTED", -6.0),
    ("OBS_OUTPUT_NO_SPACE", -7.0),
    ("OBS_OUTPUT_ENCODE_ERROR", -8.0),
    ("OBS_BLEND_NORMAL", 0.0),
    ("OBS_BLEND_ADDITIVE", 1.0),
    ("OBS_BLEND_SUBTRACT", 2.0),
    ("OBS_BLEND_SCREEN", 3.0),
    ("OBS_BLEND_MULTIPLY", 4.0),
    ("OBS_BLEND_LIGHTEN", 5.0),
    ("OBS_BLEND_DARKEN", 6.0),
];

/// Fonctions qui passent par l'application (`scripting.rs`), avec leur
/// nombre d'arguments.
pub const HOST_OPS: &[(&str, usize)] = &[
    ("obs_get_source_by_name", 1),
    ("obs_get_source_by_uuid", 1),
    ("obs_get_scene_by_name", 1),
    ("obs_enum_sources", 0),
    ("obs_source_get_name", 1),
    ("obs_source_get_uuid", 1),
    ("obs_source_get_id", 1),
    ("obs_source_get_unversioned_id", 1),
    ("obs_source_get_type", 1),
    ("obs_source_get_output_flags", 1),
    ("obs_source_get_settings", 1),
    ("obs_source_update", 2),
    ("obs_source_active", 1),
    ("obs_source_showing", 1),
    ("obs_source_get_width", 1),
    ("obs_source_get_height", 1),
    ("obs_source_get_base_width", 1),
    ("obs_source_get_base_height", 1),
    ("obs_filter_get_parent", 1),
    ("obs_filter_get_target", 1),
    ("obs_source_enabled", 1),
    ("obs_source_set_enabled", 2),
    ("obs_source_muted", 1),
    ("obs_source_set_muted", 2),
    ("obs_source_get_volume", 1),
    ("obs_source_set_volume", 2),
    ("obs_source_get_balance_value", 1),
    ("obs_source_set_balance_value", 2),
    ("obs_source_get_sync_offset", 1),
    ("obs_source_set_sync_offset", 2),
    ("obs_source_get_audio_mixers", 1),
    ("obs_source_set_audio_mixers", 2),
    ("obs_source_get_monitoring_type", 1),
    ("obs_source_set_monitoring_type", 2),
    ("obs_source_get_filter_by_name", 2),
    ("obs_source_enum_filters", 1),
    ("obs_source_filter_count", 1),
    ("obs_source_set_name", 2),
    ("obs_source_remove", 1),
    ("obs_source_is_scene", 1),
    ("obs_source_is_group", 1),
    ("obs_source_media_play_pause", 2),
    ("obs_source_media_restart", 1),
    ("obs_source_media_stop", 1),
    ("obs_source_media_next", 1),
    ("obs_source_media_previous", 1),
    ("obs_source_media_get_duration", 1),
    ("obs_source_media_get_time", 1),
    ("obs_source_media_set_time", 2),
    ("obs_source_media_get_state", 1),
    ("obs_scene_from_source", 1),
    ("obs_group_from_source", 1),
    ("obs_scene_find_source", 2),
    ("obs_scene_find_source_recursive", 2),
    ("obs_scene_find_sceneitem_by_id", 2),
    ("obs_scene_enum_items", 1),
    ("obs_sceneitem_group_enum_items", 1),
    ("obs_scene_add", 2),
    ("obs_sceneitem_get_source", 1),
    ("obs_sceneitem_visible", 1),
    ("obs_sceneitem_set_visible", 2),
    ("obs_sceneitem_locked", 1),
    ("obs_sceneitem_set_locked", 2),
    ("obs_sceneitem_remove", 1),
    ("obs_sceneitem_is_group", 1),
    ("obs_sceneitem_get_pos", 2),
    ("obs_sceneitem_set_pos", 2),
    ("obs_sceneitem_get_rot", 1),
    ("obs_sceneitem_set_rot", 2),
    ("obs_sceneitem_get_scale", 2),
    ("obs_sceneitem_set_scale", 2),
    ("obs_sceneitem_get_alignment", 1),
    ("obs_sceneitem_set_alignment", 2),
    ("obs_sceneitem_set_order", 2),
    ("obs_sceneitem_set_order_position", 2),
    ("obs_frontend_get_scene_names", 0),
    ("obs_frontend_get_scenes", 0),
    ("obs_frontend_get_current_scene", 0),
    ("obs_frontend_set_current_scene", 1),
    ("obs_frontend_get_current_preview_scene", 0),
    ("obs_frontend_set_current_preview_scene", 1),
    ("obs_frontend_preview_program_mode_active", 0),
    ("obs_frontend_set_preview_program_mode", 1),
    ("obs_frontend_preview_program_trigger_transition", 0),
    ("obs_frontend_get_transitions", 0),
    ("obs_frontend_get_current_transition", 0),
    ("obs_frontend_set_current_transition", 1),
    ("obs_frontend_get_transition_duration", 0),
    ("obs_frontend_set_transition_duration", 1),
    ("obs_frontend_get_scene_collections", 0),
    ("obs_frontend_get_current_scene_collection", 0),
    ("obs_frontend_set_current_scene_collection", 1),
    ("obs_frontend_get_profiles", 0),
    ("obs_frontend_get_current_profile", 0),
    ("obs_frontend_set_current_profile", 1),
    ("obs_frontend_streaming_start", 0),
    ("obs_frontend_streaming_stop", 0),
    ("obs_frontend_streaming_active", 0),
    ("obs_frontend_recording_start", 0),
    ("obs_frontend_recording_stop", 0),
    ("obs_frontend_recording_active", 0),
    ("obs_frontend_recording_pause", 1),
    ("obs_frontend_recording_paused", 0),
    ("obs_frontend_replay_buffer_start", 0),
    ("obs_frontend_replay_buffer_stop", 0),
    ("obs_frontend_replay_buffer_save", 0),
    ("obs_frontend_replay_buffer_active", 0),
    ("obs_frontend_start_virtualcam", 0),
    ("obs_frontend_stop_virtualcam", 0),
    ("obs_frontend_virtualcam_active", 0),
    ("obs_frontend_get_streaming_output", 0),
    ("obs_frontend_get_recording_output", 0),
    ("obs_frontend_get_replay_buffer_output", 0),
    ("obs_frontend_get_virtualcam_output", 0),
    ("obs_output_get_name", 1),
    ("obs_output_get_id", 1),
    ("obs_frontend_save", 0),
    ("obs_output_active", 1),
    ("obs_output_paused", 1),
    ("obs_output_get_total_bytes", 1),
    ("obs_output_get_total_frames", 1),
    ("obs_output_get_frames_dropped", 1),
    ("proc_handler_call", 3),
];

/// Crée la table `obslua` et la range dans `package.loaded`, puis remplace
/// `print` et `error` (`add_hook_functions`).
pub fn install(lua: &Lua) -> Result<()> {
    let t = lua.create_table()?;
    for (k, v) in CONSTANTS {
        t.raw_set(*k, *v)?;
    }
    for (i, e) in FRONTEND_EVENTS.iter().enumerate() {
        t.raw_set(format!("OBS_FRONTEND_EVENT_{e}"), i as f64)?;
    }
    for &(name, n) in HOST_OPS {
        let f = lua.create_function(move |lua, mv: MultiValue| {
            if mv.len() != n {
                return Err(mlua::Error::RuntimeError(format!(
                    "Error in {name} expected {n}..{n} args, got {}",
                    mv.len()
                )));
            }
            let host: Value = lua.named_registry_value("obs.host")?;
            let Value::Function(host) = host else {
                return Err(mlua::Error::RuntimeError(format!("{name}: OBS n'est pas disponible ici")));
            };
            host.call::<MultiValue>((name, mv))
        })?;
        t.raw_set(name, f)?;
    }
    data_fns(lua, &t)?;
    props_fns(lua, &t)?;
    misc_fns(lua, &t)?;
    gfx::gfx_fns(lua, &t)?;
    let loaded: Table = lua.globals().get::<Table>("package")?.get("loaded")?;
    loaded.set("obslua", t.clone())?;
    lua.globals().set("obslua", t)?;
    Ok(())
}

/// `print` et `error` du script (`hook_print`, `hook_error`) : le premier
/// argument part au journal, `error` ne lève rien.
pub fn install_hooks(lua: &Lua) -> Result<()> {
    let g = lua.globals();
    g.raw_set(
        "print",
        lua.create_function(|lua, mv: MultiValue| {
            if let Some(msg) = first_string(&mv) {
                log_from(lua, LOG_INFO, &msg);
            }
            Ok(())
        })?,
    )?;
    g.raw_set(
        "error",
        lua.create_function(|lua, mv: MultiValue| {
            if let Some(msg) = first_string(&mv) {
                log_from(lua, LOG_ERROR, &msg);
            }
            Ok(())
        })?,
    )?;
    Ok(())
}

fn first_string(mv: &MultiValue) -> Option<String> {
    match mv.iter().next()? {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(n) => Some(n.to_string()),
        Value::Number(n) => Some(lua_number_string(*n)),
        _ => None,
    }
}

// ------------------------------------------------------------ obs_data_*

const DT: &str = "obs_data_t *";
const AT: &str = "obs_data_array_t *";

fn data_fns(lua: &Lua, t: &Table) -> Result<()> {
    def!(lua, t, "obs_data_create", 0, |l, a| ok(LData::new(Data::new())));
    def!(lua, t, "obs_data_create_from_json", 1, |l, a| {
        let s = a.str(0)?;
        ok(match Data::from_json(&s) {
            Ok(d) => Some(LData::new(d)),
            Err(e) => {
                log::error!("obs-data.c: [obs_data_create_from_json] Failed reading json string: {e}");
                None
            }
        })
    });
    def!(lua, t, "obs_data_create_from_json_file", 1, |l, a| {
        ok(Data::from_json_file(a.str(0)?).ok().map(LData::new))
    });
    def!(lua, t, "obs_data_create_from_json_file_safe", 2, |l, a| {
        let ext = a.s(1)?;
        ok(Data::from_json_file_safe(a.str(0)?, ext.as_deref()).ok().map(LData::new))
    });
    def!(lua, t, "obs_data_get_json", 1, |l, a| ok(a.ud::<LData>(0, DT)?.map(|d| d.get().to_json())));
    def!(lua, t, "obs_data_get_json_pretty", 1, |l, a| ok(a.ud::<LData>(0, DT)?.map(|d| d.get().to_json_pretty())));
    def!(lua, t, "obs_data_get_json_with_defaults", 1, |l, a| {
        ok(a.ud::<LData>(0, DT)?.map(|d| d.get().to_json_with_defaults()))
    });
    def!(lua, t, "obs_data_save_json", 2, |l, a| {
        let d = a.ud::<LData>(0, DT)?;
        let p = a.str(1)?;
        ok(d.is_some_and(|d| d.get().save_json(&p).is_ok()))
    });
    def!(lua, t, "obs_data_save_json_safe", 4, |l, a| {
        let d = a.ud::<LData>(0, DT)?;
        let (p, tmp, bak) = (a.str(1)?, a.str(2)?, a.s(3)?);
        ok(d.is_some_and(|d| d.get().save_json_safe(&p, &tmp, bak.as_deref()).is_ok()))
    });
    for name in ["obs_data_addref", "obs_data_release", "obs_data_array_addref", "obs_data_array_release"] {
        reg(lua, t, name, Some((1, 1)), Box::new(|_, _| none()))?;
    }
    def!(lua, t, "obs_data_apply", 2, |l, a| {
        let (d, o) = (a.ud::<LData>(0, DT)?, a.ud::<LData>(1, DT)?);
        if let (Some(d), Some(o)) = (d, o) {
            let src = o.get();
            d.with(|d| d.apply(&src));
        }
        none()
    });
    def!(lua, t, "obs_data_erase", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        if let Some(d) = d {
            d.with(|d| d.erase(&k));
        }
        none()
    });
    def!(lua, t, "obs_data_clear", 1, |l, a| {
        if let Some(d) = a.ud::<LData>(0, DT)? {
            d.with(Data::clear);
        }
        none()
    });
    def!(lua, t, "obs_data_get_defaults", 1, |l, a| ok(a
        .ud::<LData>(0, DT)?
        .map(|d| LData::new(d.get().get_defaults()))));

    // Valeurs simples : utilisateur, par défaut, sélection automatique.
    macro_rules! simple {
        ($set:literal, $set_def:literal, $set_auto:literal, $get:literal, $get_def:literal, $get_auto:literal,
         $arg:ident, $s:ident, $sd:ident, $sa:ident, $g:ident, $gd:ident, $ga:ident, $empty:expr) => {
            def!(lua, t, $set, 3, |l, a| { let (d, k, v) = (a.ud::<LData>(0, DT)?, a.str(1)?, a.$arg(2)?); if let Some(d) = d { d.with(|d| d.$s(&k, simple!(@v v))); } none() });
            def!(lua, t, $set_def, 3, |l, a| { let (d, k, v) = (a.ud::<LData>(0, DT)?, a.str(1)?, a.$arg(2)?); if let Some(d) = d { d.with(|d| d.$sd(&k, simple!(@v v))); } none() });
            def!(lua, t, $set_auto, 3, |l, a| { let (d, k, v) = (a.ud::<LData>(0, DT)?, a.str(1)?, a.$arg(2)?); if let Some(d) = d { d.with(|d| d.$sa(&k, simple!(@v v))); } none() });
            def!(lua, t, $get, 2, |l, a| { let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?); ok(d.and_then(|d| d.with(|d| simple!(@r d.$g(&k)))).unwrap_or($empty)) });
            def!(lua, t, $get_def, 2, |l, a| { let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?); ok(d.and_then(|d| d.with(|d| simple!(@r d.$gd(&k)))).unwrap_or($empty)) });
            def!(lua, t, $get_auto, 2, |l, a| { let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?); ok(d.and_then(|d| d.with(|d| simple!(@r d.$ga(&k)))).unwrap_or($empty)) });
        };
        (@v $v:ident) => { SetArg::arg(&$v) };
        (@r $e:expr) => { simple_ret($e) };
    }
    simple!(
        "obs_data_set_string",
        "obs_data_set_default_string",
        "obs_data_set_autoselect_string",
        "obs_data_get_string",
        "obs_data_get_default_string",
        "obs_data_get_autoselect_string",
        str,
        set_string,
        set_default_string,
        set_autoselect_string,
        get_string,
        get_default_string,
        get_autoselect_string,
        String::new()
    );
    simple!(
        "obs_data_set_int",
        "obs_data_set_default_int",
        "obs_data_set_autoselect_int",
        "obs_data_get_int",
        "obs_data_get_default_int",
        "obs_data_get_autoselect_int",
        i,
        set_int,
        set_default_int,
        set_autoselect_int,
        get_int,
        get_default_int,
        get_autoselect_int,
        0
    );
    simple!(
        "obs_data_set_double",
        "obs_data_set_default_double",
        "obs_data_set_autoselect_double",
        "obs_data_get_double",
        "obs_data_get_default_double",
        "obs_data_get_autoselect_double",
        n,
        set_double,
        set_default_double,
        set_autoselect_double,
        get_double,
        get_default_double,
        get_autoselect_double,
        0.0
    );
    simple!(
        "obs_data_set_bool",
        "obs_data_set_default_bool",
        "obs_data_set_autoselect_bool",
        "obs_data_get_bool",
        "obs_data_get_default_bool",
        "obs_data_get_autoselect_bool",
        b,
        set_bool,
        set_default_bool,
        set_autoselect_bool,
        get_bool,
        get_default_bool,
        get_autoselect_bool,
        false
    );

    // Objets et tableaux.
    def!(lua, t, "obs_data_set_obj", 3, |l, a| {
        let (d, k, o) = (a.ud::<LData>(0, DT)?, a.str(1)?, a.ud::<LData>(2, DT)?);
        if let Some(d) = d {
            let v = o.map(|o| o.get()).unwrap_or_default();
            d.with(|d| d.set_obj(&k, v));
        }
        none()
    });
    def!(lua, t, "obs_data_set_default_obj", 3, |l, a| {
        let (d, k, o) = (a.ud::<LData>(0, DT)?, a.str(1)?, a.ud::<LData>(2, DT)?);
        if let Some(d) = d {
            let v = o.map(|o| o.get()).unwrap_or_default();
            d.with(|d| d.set_default_obj(&k, v));
        }
        none()
    });
    def!(lua, t, "obs_data_set_array", 3, |l, a| {
        let (d, k, o) = (a.ud::<LData>(0, DT)?, a.str(1)?, a.ud::<LArray>(2, AT)?);
        if let Some(d) = d {
            let v = o.map(|o| o.get()).unwrap_or_default();
            d.with(|d| d.set_array(&k, v));
        }
        none()
    });
    def!(lua, t, "obs_data_get_obj", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        ok(d.and_then(|d| d.with(|x| x.get_obj(&k).is_some()).unwrap_or(false).then(|| d.child(Step::Obj(k)))))
    });
    def!(lua, t, "obs_data_get_default_obj", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        ok(d.and_then(|d| d.with(|x| x.get_default_obj(&k).cloned()).flatten().map(LData::new)))
    });
    def!(lua, t, "obs_data_get_array", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        ok(d.and_then(|d| {
            d.with(|x| x.get_array(&k).is_some()).unwrap_or(false).then(|| {
                let mut path = d.path.clone();
                path.push(Step::Arr(k));
                LArray { root: d.root.clone(), path }
            })
        }))
    });
    def!(lua, t, "obs_data_get_default_array", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        ok(d.and_then(|d| d.with(|x| x.get_default_array(&k).cloned()).flatten().map(LArray::new)))
    });
    def!(lua, t, "obs_data_has_user_value", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        ok(d.and_then(|d| d.with(|x| x.has_user_value(&k))).unwrap_or(false))
    });
    def!(lua, t, "obs_data_has_default_value", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        ok(d.and_then(|d| d.with(|x| x.has_default_value(&k))).unwrap_or(false))
    });
    def!(lua, t, "obs_data_has_autoselect_value", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        ok(d.and_then(|d| d.with(|x| x.has_autoselect_value(&k))).unwrap_or(false))
    });
    def!(lua, t, "obs_data_unset_user_value", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        if let Some(d) = d {
            d.with(|x| x.unset_user_value(&k));
        }
        none()
    });
    def!(lua, t, "obs_data_unset_default_value", 2, |l, a| {
        let (d, k) = (a.ud::<LData>(0, DT)?, a.str(1)?);
        if let Some(d) = d {
            d.with(|x| x.unset_default_value(&k));
        }
        none()
    });

    // obs_data_array_*
    def!(lua, t, "obs_data_array_create", 0, |l, a| ok(LArray::new(DataArray::new())));
    def!(lua, t, "obs_data_array_count", 1, |l, a| ok(a
        .ud::<LArray>(0, AT)?
        .and_then(|x| x.with(|x| x.len()))
        .unwrap_or(0)));
    def!(lua, t, "obs_data_array_item", 2, |l, a| {
        let (x, i) = (a.ud::<LArray>(0, AT)?, a.i(1)?);
        ok(x.and_then(|x| {
            let n = x.with(|x| x.len()).unwrap_or(0);
            (i >= 0 && (i as usize) < n).then(|| {
                let mut path = x.path.clone();
                path.push(Step::Idx(i as usize));
                LData { root: x.root.clone(), path }
            })
        }))
    });
    def!(lua, t, "obs_data_array_push_back", 2, |l, a| {
        let (x, o) = (a.ud::<LArray>(0, AT)?, a.ud::<LData>(1, DT)?);
        ok(match (x, o) {
            (Some(x), Some(o)) => {
                let v = o.get();
                x.with(|x| x.push(v)).unwrap_or(0)
            }
            _ => 0,
        })
    });
    def!(lua, t, "obs_data_array_insert", 3, |l, a| {
        let (x, i, o) = (a.ud::<LArray>(0, AT)?, a.i(1)?, a.ud::<LData>(2, DT)?);
        if let (Some(x), Some(o)) = (x, o) {
            let v = o.get();
            x.with(|x| {
                if i >= 0 && (i as usize) <= x.len() {
                    x.insert(i as usize, v);
                }
            });
        }
        none()
    });
    def!(lua, t, "obs_data_array_erase", 2, |l, a| {
        let (x, i) = (a.ud::<LArray>(0, AT)?, a.i(1)?);
        if let Some(x) = x {
            x.with(|x| {
                if i >= 0 && (i as usize) < x.len() {
                    x.remove(i as usize);
                }
            });
        }
        none()
    });
    def!(lua, t, "obs_data_array_push_back_array", 2, |l, a| {
        let (x, o) = (a.ud::<LArray>(0, AT)?, a.ud::<LArray>(1, AT)?);
        if let (Some(x), Some(o)) = (x, o) {
            let v = o.get();
            x.with(|x| x.extend_from(&v));
        }
        none()
    });
    Ok(())
}

/// Valeur passée à `obs_data_set_*` : texte emprunté, nombres copiés.
trait SetArg {
    type Out<'a>
    where
        Self: 'a;
    fn arg(&self) -> Self::Out<'_>;
}

impl SetArg for String {
    type Out<'a> = &'a str;
    fn arg(&self) -> &str {
        self
    }
}

macro_rules! set_arg_copy {
    ($($t:ty),*) => {$(
        impl SetArg for $t {
            type Out<'a> = $t;
            fn arg(&self) -> $t {
                *self
            }
        }
    )*};
}
set_arg_copy!(i64, f64, bool);

fn simple_ret<T: ToOwnedRet>(v: T) -> T::Out {
    v.to_ret()
}

trait ToOwnedRet {
    type Out;
    fn to_ret(self) -> Self::Out;
}

impl ToOwnedRet for &str {
    type Out = String;
    fn to_ret(self) -> String {
        self.to_owned()
    }
}

impl ToOwnedRet for i64 {
    type Out = i64;
    fn to_ret(self) -> i64 {
        self
    }
}

impl ToOwnedRet for f64 {
    type Out = f64;
    fn to_ret(self) -> f64 {
        self
    }
}

impl ToOwnedRet for bool {
    type Out = bool;
    fn to_ret(self) -> bool {
        self
    }
}

// ------------------------------------------------------------ propriétés

const PT: &str = "obs_properties_t *";
const PPT: &str = "obs_property_t *";

fn props_fns(lua: &Lua, t: &Table) -> Result<()> {
    def!(lua, t, "obs_properties_create", 0, |l, a| ok(LProps::new()));
    reg(lua, t, "obs_properties_destroy", Some((1, 1)), Box::new(|_, _| none()))?;
    def!(lua, t, "obs_properties_set_flags", 2, |l, a| {
        let (p, f) = (a.ud::<LProps>(0, PT)?, a.i(1)?);
        if let Some(p) = p {
            p.root.borrow_mut().set_flags(f as u32);
        }
        none()
    });
    def!(lua, t, "obs_properties_get_flags", 1, |l, a| ok(a
        .ud::<LProps>(0, PT)?
        .map_or(0, |p| p.root.borrow().flags())));
    def!(lua, t, "obs_properties_get", 2, |l, a| {
        let (p, n) = (a.ud::<LProps>(0, PT)?, a.str(1)?);
        ok(p.and_then(|p| p.root.borrow().get(&n).is_some().then(|| LProp { root: p.root.clone(), name: n })))
    });
    def!(lua, t, "obs_properties_remove_by_name", 2, |l, a| {
        let (p, n) = (a.ud::<LProps>(0, PT)?, a.str(1)?);
        if let Some(p) = p {
            p.root.borrow_mut().remove(&n);
        }
        none()
    });
    def!(lua, t, "obs_properties_add_bool", 3, |l, a| {
        let (p, n, d) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?);
        ok(p.and_then(|p| p.add(Property::new(&n, Some(&d), PropertyKind::Bool))))
    });
    for (name, slider) in [("obs_properties_add_int", false), ("obs_properties_add_int_slider", true)] {
        reg(
            lua,
            t,
            name,
            Some((6, 6)),
            Box::new(move |l, a| {
                let (p, n, d) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?);
                let (min, max, step) = (a.i(3)? as i32, a.i(4)? as i32, a.i(5)? as i32);
                let prop = p.and_then(|p| {
                    let mut tmp = Properties::new();
                    if slider {
                        tmp.add_int_slider(&n, &d, min, max, step)?;
                    } else {
                        tmp.add_int(&n, &d, min, max, step)?;
                    }
                    p.add(take_prop(tmp, &n)?)
                });
                prop.into_lua_multi(l)
            }),
        )?;
    }
    for (name, slider) in [("obs_properties_add_float", false), ("obs_properties_add_float_slider", true)] {
        reg(
            lua,
            t,
            name,
            Some((6, 6)),
            Box::new(move |l, a| {
                let (p, n, d) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?);
                let (min, max, step) = (a.n(3)?, a.n(4)?, a.n(5)?);
                let prop = p.and_then(|p| {
                    let mut tmp = Properties::new();
                    if slider {
                        tmp.add_float_slider(&n, &d, min, max, step)?;
                    } else {
                        tmp.add_float(&n, &d, min, max, step)?;
                    }
                    p.add(take_prop(tmp, &n)?)
                });
                prop.into_lua_multi(l)
            }),
        )?;
    }
    def!(lua, t, "obs_properties_add_text", 4, |l, a| {
        let (p, n, d, ty) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?, a.i(3)?);
        ok(p.and_then(|p| {
            let mut tmp = Properties::new();
            tmp.add_text(&n, &d, TextType::from_int(ty as i32).unwrap_or_default())?;
            p.add(take_prop(tmp, &n)?)
        }))
    });
    def!(lua, t, "obs_properties_add_path", 6, |l, a| {
        let (p, n, d, ty) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?, a.i(3)?);
        let (filter, def) = (a.s(4)?, a.s(5)?);
        ok(p.and_then(|p| {
            let mut tmp = Properties::new();
            tmp.add_path(&n, &d, PathType::from_int(ty as i32).unwrap_or_default(), filter.as_deref(), def.as_deref())?;
            p.add(take_prop(tmp, &n)?)
        }))
    });
    def!(lua, t, "obs_properties_add_list", 5, |l, a| {
        let (p, n, d) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?);
        let (ty, fmt) = (a.i(3)?, a.i(4)?);
        ok(p.and_then(|p| {
            let mut tmp = Properties::new();
            tmp.add_list(
                &n,
                &d,
                ComboType::from_int(ty as i32).unwrap_or_default(),
                ComboFormat::from_int(fmt as i32).unwrap_or_default(),
            )?;
            p.add(take_prop(tmp, &n)?)
        }))
    });
    def!(lua, t, "obs_properties_add_color", 3, |l, a| {
        let (p, n, d) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?);
        ok(p.and_then(|p| p.add(Property::new(&n, Some(&d), PropertyKind::Color))))
    });
    def!(lua, t, "obs_properties_add_color_alpha", 3, |l, a| {
        let (p, n, d) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?);
        ok(p.and_then(|p| p.add(Property::new(&n, Some(&d), PropertyKind::ColorAlpha))))
    });
    def!(lua, t, "obs_properties_add_font", 3, |l, a| {
        let (p, n, d) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?);
        ok(p.and_then(|p| p.add(Property::new(&n, Some(&d), PropertyKind::Font))))
    });
    def!(lua, t, "obs_properties_add_editable_list", 6, |l, a| {
        let (p, n, d, ty) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?, a.i(3)?);
        let (filter, def) = (a.s(4)?, a.s(5)?);
        ok(p.and_then(|p| {
            let mut tmp = Properties::new();
            tmp.add_editable_list(
                &n,
                &d,
                EditableListType::from_int(ty as i32).unwrap_or_default(),
                filter.as_deref(),
                def.as_deref(),
            )?;
            p.add(take_prop(tmp, &n)?)
        }))
    });
    def!(lua, t, "obs_properties_add_frame_rate", 3, |l, a| {
        let (p, n, d) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?);
        ok(p.and_then(|p| {
            let mut tmp = Properties::new();
            tmp.add_frame_rate(&n, &d)?;
            p.add(take_prop(tmp, &n)?)
        }))
    });
    // `obs_properties_add_group` : le contenu passe dans le parent, la
    // poignée du groupe désigne désormais ce contenu.
    def!(lua, t, "obs_properties_add_group", 5, |l, a| {
        let (p, n, d, ty) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?, a.i(3)?);
        let (Some(p), Some(gu)) = (p, a.any_ud(4)) else { return nil() };
        let Ok(g) = gu.borrow::<LProps>().map(|g| g.clone()) else { return Err(a.err(4, PT)) };
        if g.group.is_some() || Rc::ptr_eq(&g.root, &p.root) {
            return nil();
        }
        let content = std::mem::take(&mut *g.root.borrow_mut());
        let ty = GroupType::from_int(ty as i32).unwrap_or_default();
        let added = {
            let mut root = p.root.borrow_mut();
            match &p.group {
                None => root.add_group(&n, &d, ty, content).is_some(),
                Some(parent) => {
                    root.group_mut(parent).and_then(|mut c| c.add_group(&n, &d, ty, content).map(|_| ())).is_some()
                }
            }
        };
        if !added {
            return nil();
        }
        if let Ok(mut gm) = gu.borrow_mut::<LProps>() {
            gm.root = p.root.clone();
            gm.group = Some(n.clone());
        }
        ok(Some(LProp { root: p.root.clone(), name: n }))
    });
    // `obs_properties_add_button` : rappel Lua gardé par le script.
    def!(lua, t, "obs_properties_add_button", 4, |l, a| {
        let (p, n, text) = (a.ud::<LProps>(0, PT)?, a.str(1)?, a.str(2)?);
        let Some(f) = a.func(3) else { return nil() };
        let Some(p) = p else { return nil() };
        let mut tmp = Properties::new();
        tmp.add_button(&n, &text, |_, _| false);
        let Some(prop) = take_prop(tmp, &n).and_then(|x| p.add(x)) else { return nil() };
        add_cb(l, f, Kind::Button(n));
        ok(Some(prop))
    });
    def!(lua, t, "obs_property_set_modified_callback", 2, |l, a| {
        let p = a.ud::<LProp>(0, PPT)?;
        let (Some(p), Some(f)) = (p, a.func(1)) else { return none() };
        let rec = st(l).recorder.clone();
        let name = p.name.clone();
        p.with(|x| {
            x.set_modified_callback(move |_, n, _| {
                rec.lock().unwrap_or_else(|e| e.into_inner()).push(n.to_owned());
                false
            });
        });
        add_cb(l, f, Kind::Modified(name));
        none()
    });

    // obs_property_*
    def!(lua, t, "obs_property_name", 1, |l, a| ok(a.ud::<LProp>(0, PPT)?.map(|p| p.name)));
    def!(lua, t, "obs_property_description", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?.and_then(|p| p.with(|x| x.description().map(str::to_owned)).flatten()))
    });
    def!(lua, t, "obs_property_long_description", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?.and_then(|p| p.with(|x| x.long_description().map(str::to_owned)).flatten()))
    });
    def!(lua, t, "obs_property_get_type", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?.and_then(|p| p.with(|x| x.property_type().to_int())).unwrap_or(0))
    });
    def!(lua, t, "obs_property_enabled", 1, |l, a| ok(a
        .ud::<LProp>(0, PPT)?
        .and_then(|p| p.with(|x| x.enabled()))
        .unwrap_or(false)));
    def!(lua, t, "obs_property_visible", 1, |l, a| ok(a
        .ud::<LProp>(0, PPT)?
        .and_then(|p| p.with(|x| x.visible()))
        .unwrap_or(false)));
    def!(lua, t, "obs_property_set_visible", 2, |l, a| {
        let (p, v) = (a.ud::<LProp>(0, PPT)?, a.b(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.set_visible(v);
            });
        }
        none()
    });
    def!(lua, t, "obs_property_set_enabled", 2, |l, a| {
        let (p, v) = (a.ud::<LProp>(0, PPT)?, a.b(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.set_enabled(v);
            });
        }
        none()
    });
    def!(lua, t, "obs_property_set_description", 2, |l, a| {
        let (p, v) = (a.ud::<LProp>(0, PPT)?, a.s(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.set_description(v.as_deref());
            });
        }
        none()
    });
    def!(lua, t, "obs_property_set_long_description", 2, |l, a| {
        let (p, v) = (a.ud::<LProp>(0, PPT)?, a.s(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.set_long_description(v.as_deref());
            });
        }
        none()
    });
    def!(lua, t, "obs_property_int_set_limits", 4, |l, a| {
        let (p, min, max, step) = (a.ud::<LProp>(0, PPT)?, a.i(1)?, a.i(2)?, a.i(3)?);
        if let Some(p) = p {
            p.with(|x| {
                x.int_set_limits(min as i32, max as i32, step as i32);
            });
        }
        none()
    });
    def!(lua, t, "obs_property_float_set_limits", 4, |l, a| {
        let (p, min, max, step) = (a.ud::<LProp>(0, PPT)?, a.n(1)?, a.n(2)?, a.n(3)?);
        if let Some(p) = p {
            p.with(|x| {
                x.float_set_limits(min, max, step);
            });
        }
        none()
    });
    def!(lua, t, "obs_property_int_set_suffix", 2, |l, a| {
        let (p, s) = (a.ud::<LProp>(0, PPT)?, a.s(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.int_set_suffix(s.as_deref());
            });
        }
        none()
    });
    def!(lua, t, "obs_property_float_set_suffix", 2, |l, a| {
        let (p, s) = (a.ud::<LProp>(0, PPT)?, a.s(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.float_set_suffix(s.as_deref());
            });
        }
        none()
    });
    def!(lua, t, "obs_property_int_min", 1, |l, a| ok(a
        .ud::<LProp>(0, PPT)?
        .and_then(|p| p.with(|x| x.int().map(|d| d.min)))
        .flatten()
        .unwrap_or(0)));
    def!(lua, t, "obs_property_int_max", 1, |l, a| ok(a
        .ud::<LProp>(0, PPT)?
        .and_then(|p| p.with(|x| x.int().map(|d| d.max)))
        .flatten()
        .unwrap_or(0)));
    def!(lua, t, "obs_property_int_step", 1, |l, a| ok(a
        .ud::<LProp>(0, PPT)?
        .and_then(|p| p.with(|x| x.int().map(|d| d.step)))
        .flatten()
        .unwrap_or(0)));
    def!(lua, t, "obs_property_float_min", 1, |l, a| ok(a
        .ud::<LProp>(0, PPT)?
        .and_then(|p| p.with(|x| x.float().map(|d| d.min)))
        .flatten()
        .unwrap_or(0.0)));
    def!(lua, t, "obs_property_float_max", 1, |l, a| ok(a
        .ud::<LProp>(0, PPT)?
        .and_then(|p| p.with(|x| x.float().map(|d| d.max)))
        .flatten()
        .unwrap_or(0.0)));
    def!(lua, t, "obs_property_float_step", 1, |l, a| ok(a
        .ud::<LProp>(0, PPT)?
        .and_then(|p| p.with(|x| x.float().map(|d| d.step)))
        .flatten()
        .unwrap_or(0.0)));
    def!(lua, t, "obs_property_text_type", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?
            .and_then(|p| p.with(|x| x.text().map(|d| d.text_type.to_int())))
            .flatten()
            .unwrap_or(0))
    });
    def!(lua, t, "obs_property_text_set_monospace", 2, |l, a| {
        let (p, v) = (a.ud::<LProp>(0, PPT)?, a.b(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.text_set_monospace(v);
            });
        }
        none()
    });
    def!(lua, t, "obs_property_text_set_info_type", 2, |l, a| {
        let (p, v) = (a.ud::<LProp>(0, PPT)?, a.i(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.text_set_info_type(TextInfoType::from_int(v as i32).unwrap_or_default());
            });
        }
        none()
    });
    def!(lua, t, "obs_property_text_set_info_word_wrap", 2, |l, a| {
        let (p, v) = (a.ud::<LProp>(0, PPT)?, a.b(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.text_set_info_word_wrap(v);
            });
        }
        none()
    });
    def!(lua, t, "obs_property_button_set_type", 2, |l, a| {
        let (p, v) = (a.ud::<LProp>(0, PPT)?, a.i(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.button_set_type(ButtonType::from_int(v as i32).unwrap_or_default());
            });
        }
        none()
    });
    def!(lua, t, "obs_property_button_set_url", 2, |l, a| {
        let (p, v) = (a.ud::<LProp>(0, PPT)?, a.s(1)?);
        if let Some(p) = p {
            p.with(|x| {
                x.button_set_url(v.as_deref());
            });
        }
        none()
    });
    def!(lua, t, "obs_property_list_type", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?
            .and_then(|p| p.with(|x| x.list().map(|d| d.combo_type.to_int())))
            .flatten()
            .unwrap_or(0))
    });
    def!(lua, t, "obs_property_list_format", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?.and_then(|p| p.with(|x| x.list().map(|d| d.format.to_int()))).flatten().unwrap_or(0))
    });
    def!(lua, t, "obs_property_list_clear", 1, |l, a| {
        if let Some(p) = a.ud::<LProp>(0, PPT)? {
            p.with(|x| x.list_clear());
        }
        none()
    });
    def!(lua, t, "obs_property_list_add_string", 3, |l, a| {
        let (p, n, v) = (a.ud::<LProp>(0, PPT)?, a.str(1)?, a.s(2)?);
        ok(p.and_then(|p| p.with(|x| x.list_add(Some(&n), ListValue::String(v.map(Into::into)))))
            .flatten()
            .unwrap_or(0))
    });
    def!(lua, t, "obs_property_list_add_int", 3, |l, a| {
        let (p, n, v) = (a.ud::<LProp>(0, PPT)?, a.str(1)?, a.i(2)?);
        ok(p.and_then(|p| p.with(|x| x.list_add_int(&n, v))).flatten().unwrap_or(0))
    });
    def!(lua, t, "obs_property_list_add_float", 3, |l, a| {
        let (p, n, v) = (a.ud::<LProp>(0, PPT)?, a.str(1)?, a.n(2)?);
        ok(p.and_then(|p| p.with(|x| x.list_add_float(&n, v))).flatten().unwrap_or(0))
    });
    def!(lua, t, "obs_property_list_add_bool", 3, |l, a| {
        let (p, n, v) = (a.ud::<LProp>(0, PPT)?, a.str(1)?, a.b(2)?);
        ok(p.and_then(|p| p.with(|x| x.list_add_bool(&n, v))).flatten().unwrap_or(0))
    });
    def!(lua, t, "obs_property_list_insert_string", 4, |l, a| {
        let (p, i, n, v) = (a.ud::<LProp>(0, PPT)?, a.i(1)?, a.str(2)?, a.s(3)?);
        if let Some(p) = p {
            p.with(|x| x.list_insert(i.max(0) as usize, Some(&n), ListValue::String(v.map(Into::into))));
        }
        none()
    });
    def!(lua, t, "obs_property_list_insert_int", 4, |l, a| {
        let (p, i, n, v) = (a.ud::<LProp>(0, PPT)?, a.i(1)?, a.str(2)?, a.i(3)?);
        if let Some(p) = p {
            p.with(|x| x.list_insert(i.max(0) as usize, Some(&n), ListValue::Int(v)));
        }
        none()
    });
    def!(lua, t, "obs_property_list_item_remove", 2, |l, a| {
        let (p, i) = (a.ud::<LProp>(0, PPT)?, a.i(1)?);
        if let Some(p) = p {
            p.with(|x| x.list_item_remove(i.max(0) as usize));
        }
        none()
    });
    def!(lua, t, "obs_property_list_item_disable", 3, |l, a| {
        let (p, i, v) = (a.ud::<LProp>(0, PPT)?, a.i(1)?, a.b(2)?);
        if let Some(p) = p {
            p.with(|x| x.list_item_disable(i.max(0) as usize, v));
        }
        none()
    });
    def!(lua, t, "obs_property_list_item_disabled", 2, |l, a| {
        let (p, i) = (a.ud::<LProp>(0, PPT)?, a.i(1)?);
        ok(p.and_then(|p| p.with(|x| x.list().and_then(|d| d.items.get(i.max(0) as usize)).map(|it| it.disabled)))
            .flatten()
            .unwrap_or(false))
    });
    def!(lua, t, "obs_property_list_item_count", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?.and_then(|p| p.with(|x| x.list_item_count())).unwrap_or(0))
    });
    def!(lua, t, "obs_property_list_item_name", 2, |l, a| {
        let (p, i) = (a.ud::<LProp>(0, PPT)?, a.i(1)?);
        ok(p.and_then(|p| {
            p.with(|x| {
                x.list()
                    .and_then(|d| d.items.get(i.max(0) as usize))
                    .and_then(|it| it.name.as_ref().map(|s| s.to_string()))
            })
            .flatten()
        }))
    });
    def!(lua, t, "obs_property_list_item_string", 2, |l, a| {
        let (p, i) = (a.ud::<LProp>(0, PPT)?, a.i(1)?);
        ok(p.and_then(|p| {
            p.with(|x| {
                x.list().and_then(|d| d.items.get(i.max(0) as usize)).and_then(|it| match &it.value {
                    ListValue::String(s) => s.as_ref().map(|s| s.to_string()),
                    _ => None,
                })
            })
            .flatten()
        }))
    });
    def!(lua, t, "obs_property_list_item_int", 2, |l, a| {
        let (p, i) = (a.ud::<LProp>(0, PPT)?, a.i(1)?);
        ok(p.and_then(|p| {
            p.with(|x| {
                x.list().and_then(|d| d.items.get(i.max(0) as usize)).map(|it| match &it.value {
                    ListValue::Int(v) => *v,
                    _ => 0,
                })
            })
            .flatten()
        })
        .unwrap_or(0))
    });
    def!(lua, t, "obs_property_list_item_float", 2, |l, a| {
        let (p, i) = (a.ud::<LProp>(0, PPT)?, a.i(1)?);
        ok(p.and_then(|p| {
            p.with(|x| {
                x.list().and_then(|d| d.items.get(i.max(0) as usize)).map(|it| match &it.value {
                    ListValue::Float(v) => *v,
                    _ => 0.0,
                })
            })
            .flatten()
        })
        .unwrap_or(0.0))
    });
    def!(lua, t, "obs_property_list_item_bool", 2, |l, a| {
        let (p, i) = (a.ud::<LProp>(0, PPT)?, a.i(1)?);
        ok(p.and_then(|p| {
            p.with(|x| {
                x.list().and_then(|d| d.items.get(i.max(0) as usize)).map(|it| match &it.value {
                    ListValue::Bool(v) => *v,
                    _ => false,
                })
            })
            .flatten()
        })
        .unwrap_or(false))
    });
    def!(lua, t, "obs_property_path_type", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?
            .and_then(|p| p.with(|x| x.path().map(|d| d.path_type.to_int())))
            .flatten()
            .unwrap_or(0))
    });
    def!(lua, t, "obs_property_path_filter", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?
            .and_then(|p| p.with(|x| x.path().and_then(|d| d.filter.as_ref().map(|s| s.to_string()))).flatten()))
    });
    def!(lua, t, "obs_property_path_default_path", 1, |l, a| {
        ok(a.ud::<LProp>(0, PPT)?
            .and_then(|p| p.with(|x| x.path().and_then(|d| d.default_path.as_ref().map(|s| s.to_string()))).flatten()))
    });
    Ok(())
}

/// Propriété construite dans une liste temporaire (pour réutiliser les
/// réglages par défaut de chaque `add_*`).
fn take_prop(tmp: Properties, name: &str) -> Option<Property> {
    let p = tmp.get(name)?.clone();
    Some(p)
}

// ------------------------------------------------------------ divers

const CDT: &str = "calldata_t *";
const SHT: &str = "signal_handler_t *";

/// Signaux connus de chaque gestionnaire (`obs_signals`, `source_signals`,
/// `obs_scene_signals`, `output_signals`, `saved` du tampon de relecture).
pub const CORE_SIGNALS: &[&str] = &[
    "source_create",
    "source_create_canvas",
    "source_destroy",
    "source_remove",
    "source_update",
    "source_save",
    "source_load",
    "source_activate",
    "source_deactivate",
    "source_show",
    "source_hide",
    "source_audio_activate",
    "source_audio_deactivate",
    "source_filter_add",
    "source_filter_remove",
    "source_rename",
    "source_volume",
    "source_volume_level",
    "source_transition_start",
    "source_transition_video_stop",
    "source_transition_stop",
    "channel_change",
    "hotkey_layout_change",
    "hotkey_register",
    "hotkey_unregister",
    "hotkey_bindings_changed",
    "canvas_create",
    "canvas_remove",
    "canvas_destroy",
    "canvas_video_reset",
    "canvas_rename",
    "video_reset",
];

pub const SOURCE_SIGNALS: &[&str] = &[
    "destroy",
    "remove",
    "update",
    "save",
    "load",
    "activate",
    "deactivate",
    "show",
    "hide",
    "mute",
    "push_to_mute_changed",
    "push_to_mute_delay",
    "push_to_talk_changed",
    "push_to_talk_delay",
    "enable",
    "rename",
    "volume",
    "update_properties",
    "update_flags",
    "audio_sync",
    "audio_balance",
    "audio_mixers",
    "audio_monitoring",
    "monitor",
    "audio_activate",
    "audio_deactivate",
    "filter_add",
    "filter_remove",
    "reorder_filters",
    "transition_start",
    "transition_video_stop",
    "transition_stop",
    "media_play",
    "media_pause",
    "media_restart",
    "media_stopped",
    "media_next",
    "media_previous",
    "media_started",
    "media_ended",
];

pub const SCENE_SIGNALS: &[&str] = &[
    "item_add",
    "item_remove",
    "reorder",
    "refresh",
    "item_visible",
    "item_select",
    "item_deselect",
    "item_transform",
    "item_locked",
];

pub const OUTPUT_SIGNALS: &[&str] = &[
    "start",
    "stop",
    "pause",
    "unpause",
    "starting",
    "stopping",
    "activate",
    "deactivate",
    "reconnect",
    "reconnect_success",
];

fn misc_fns(lua: &Lua, t: &Table) -> Result<()> {
    // Journal.
    def!(lua, t, "script_log", 2, |l, a| {
        let level = a.i(0)? as i32;
        let Some(msg) = a.s(1)? else { return none() };
        // `lua_script_log` : une ligne par saut de ligne, la dernière si
        // elle n'est pas vide.
        let mut rest = msg.as_str();
        while let Some(i) = rest.find('\n') {
            log_from(l, level, &rest[..i]);
            rest = &rest[i + 1..];
        }
        if !rest.is_empty() {
            log_from(l, level, rest);
        }
        none()
    });

    // `blog` (`wrap_blog`) : le journal d'OBS, sans nom de script.
    def!(lua, t, "blog", 2, |l, a| {
        let level = a.i(0)? as i32;
        let msg = a.s(1)?.unwrap_or_default();
        match level {
            l if l <= LOG_ERROR => log::error!("{msg}"),
            l if l <= LOG_WARNING => log::warn!("{msg}"),
            l if l <= LOG_INFO => log::info!("{msg}"),
            _ => log::debug!("{msg}"),
        }
        none()
    });

    // Minuteurs et rappels.
    reg(
        lua,
        t,
        "timer_add",
        None,
        Box::new(|l, a| {
            let Some(f) = a.func(0) else { return none() };
            let ms = match a.at(1) {
                Value::Integer(n) => *n,
                Value::Number(n) => *n as i64,
                v => {
                    return Err(mlua::Error::RuntimeError(format!(
                        "bad argument #2 to 'timer_add' (number expected, got {})",
                        lua_type(v)
                    )));
                }
            };
            if ms == 0 {
                return none();
            }
            add_cb(l, f, Kind::Timer { interval: (ms as u64).wrapping_mul(1_000_000), last_ts: frame_time() });
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "timer_remove",
        None,
        Box::new(|l, a| {
            if let Some(f) = a.func(0)
                && let Some(id) = find_cb(l, &f, |_| true)
            {
                remove_cb(l, id);
            }
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "remove_current_callback",
        None,
        Box::new(|l, _| {
            let cur = st(l).current;
            if let Some(id) = cur {
                remove_cb(l, id);
            }
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "obs_add_tick_callback",
        None,
        Box::new(|l, a| {
            if let Some(f) = a.func(0) {
                add_cb(l, f, Kind::Tick);
            }
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "obs_remove_tick_callback",
        None,
        Box::new(|l, a| {
            if let Some(f) = a.func(0)
                && let Some(id) = find_cb(l, &f, |_| true)
            {
                remove_cb(l, id);
            }
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "obs_frontend_add_event_callback",
        None,
        Box::new(|l, a| {
            if let Some(f) = a.func(0) {
                add_cb(l, f, Kind::Event);
            }
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "obs_frontend_remove_event_callback",
        None,
        Box::new(|l, a| {
            if let Some(f) = a.func(0)
                && let Some(id) = find_cb(l, &f, |k| *k == Kind::Event)
            {
                remove_cb(l, id);
            }
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "obs_frontend_add_save_callback",
        None,
        Box::new(|l, a| {
            if let Some(f) = a.func(0) {
                add_cb(l, f, Kind::Save);
            }
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "obs_frontend_remove_save_callback",
        None,
        Box::new(|l, a| {
            if let Some(f) = a.func(0)
                && let Some(id) = find_cb(l, &f, |k| *k == Kind::Save)
            {
                remove_cb(l, id);
            }
            none()
        }),
    )?;

    // Signaux.
    def!(lua, t, "obs_get_signal_handler", 0, |l, a| ok(LSignal::Core));
    def!(lua, t, "obs_get_proc_handler", 0, |l, a| ok(LProc::Core));
    def!(lua, t, "obs_source_get_signal_handler", 1, |l, a| ok(a
        .ud::<LSource>(0, "obs_source_t *")?
        .map(|s| LSignal::Source(s.0))));
    def!(lua, t, "obs_source_get_proc_handler", 1, |l, a| ok(a
        .ud::<LSource>(0, "obs_source_t *")?
        .map(|s| LProc::Source(s.0))));
    def!(lua, t, "obs_output_get_signal_handler", 1, |l, a| ok(a
        .ud::<LOutput>(0, "obs_output_t *")?
        .map(LSignal::Output)));
    def!(lua, t, "obs_output_get_proc_handler", 1, |l, a| ok(a.ud::<LOutput>(0, "obs_output_t *")?.map(LProc::Output)));
    reg(
        lua,
        t,
        "signal_handler_connect",
        None,
        Box::new(|l, a| {
            let Some(h) = a.ud::<LSignal>(0, SHT).ok().flatten() else { return none() };
            let Some(sig) = a.s(1).ok().flatten() else { return none() };
            let Some(f) = a.func(2) else { return none() };
            if !signal_exists(&h, &sig) {
                log::warn!("signal_handler_connect: signal '{sig}' not found");
                return none();
            }
            add_cb(l, f, Kind::Signal(h, sig));
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "signal_handler_disconnect",
        None,
        Box::new(|l, a| {
            let Some(h) = a.ud::<LSignal>(0, SHT).ok().flatten() else { return none() };
            let Some(sig) = a.s(1).ok().flatten() else { return none() };
            let Some(f) = a.func(2) else { return none() };
            if let Some(id) = find_cb(l, &f, |k| *k == Kind::Signal(h.clone(), sig.clone())) {
                remove_cb(l, id);
            }
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "signal_handler_connect_global",
        None,
        Box::new(|l, a| {
            let Some(h) = a.ud::<LSignal>(0, SHT).ok().flatten() else { return none() };
            let Some(f) = a.func(1) else { return none() };
            add_cb(l, f, Kind::SignalGlobal(h));
            none()
        }),
    )?;
    reg(
        lua,
        t,
        "signal_handler_disconnect_global",
        None,
        Box::new(|l, a| {
            let Some(h) = a.ud::<LSignal>(0, SHT).ok().flatten() else { return none() };
            let Some(f) = a.func(1) else { return none() };
            if let Some(id) = find_cb(l, &f, |k| *k == Kind::SignalGlobal(h.clone())) {
                remove_cb(l, id);
            }
            none()
        }),
    )?;

    // calldata
    def!(lua, t, "calldata_create", 0, |l, a| ok(LCd::default()));
    reg(lua, t, "calldata_destroy", Some((1, 1)), Box::new(|_, _| none()))?;
    def!(lua, t, "calldata_int", 2, |l, a| {
        let (c, k) = (a.ud::<LCd>(0, CDT)?, a.str(1)?);
        ok(match c.and_then(|c| c.get(&k)) {
            Some(CdVal::Int(v)) => v,
            _ => 0,
        })
    });
    def!(lua, t, "calldata_float", 2, |l, a| {
        let (c, k) = (a.ud::<LCd>(0, CDT)?, a.str(1)?);
        ok(match c.and_then(|c| c.get(&k)) {
            Some(CdVal::Float(v)) => v,
            _ => 0.0,
        })
    });
    def!(lua, t, "calldata_bool", 2, |l, a| {
        let (c, k) = (a.ud::<LCd>(0, CDT)?, a.str(1)?);
        ok(matches!(c.and_then(|c| c.get(&k)), Some(CdVal::Bool(true))))
    });
    def!(lua, t, "calldata_string", 2, |l, a| {
        let (c, k) = (a.ud::<LCd>(0, CDT)?, a.str(1)?);
        ok(match c.and_then(|c| c.get(&k)) {
            Some(CdVal::Str(v)) => v,
            _ => None,
        })
    });
    def!(lua, t, "calldata_set_int", 3, |l, a| {
        let (c, k, v) = (a.ud::<LCd>(0, CDT)?, a.str(1)?, a.i(2)?);
        if let Some(c) = c {
            c.set(&k, CdVal::Int(v));
        }
        none()
    });
    def!(lua, t, "calldata_set_float", 3, |l, a| {
        let (c, k, v) = (a.ud::<LCd>(0, CDT)?, a.str(1)?, a.n(2)?);
        if let Some(c) = c {
            c.set(&k, CdVal::Float(v));
        }
        none()
    });
    def!(lua, t, "calldata_set_bool", 3, |l, a| {
        let (c, k, v) = (a.ud::<LCd>(0, CDT)?, a.str(1)?, a.b(2)?);
        if let Some(c) = c {
            c.set(&k, CdVal::Bool(v));
        }
        none()
    });
    def!(lua, t, "calldata_set_string", 3, |l, a| {
        let (c, k, v) = (a.ud::<LCd>(0, CDT)?, a.str(1)?, a.s(2)?);
        if let Some(c) = c {
            c.set(&k, CdVal::Str(v));
        }
        none()
    });
    // `calldata_source` et `calldata_sceneitem` (ajoutées par OBS).
    reg(
        lua,
        t,
        "calldata_source",
        None,
        Box::new(|l, a| {
            let Ok(Some(c)) = a.ud::<LCd>(0, CDT) else { return none() };
            let Ok(Some(k)) = a.s(1) else { return none() };
            match c.get(&k) {
                Some(CdVal::Source(s)) => s.into_lua_multi(l),
                Some(CdVal::Scene(s)) => LSource(s.0).into_lua_multi(l),
                _ => none(),
            }
        }),
    )?;
    reg(
        lua,
        t,
        "calldata_sceneitem",
        None,
        Box::new(|l, a| {
            let Ok(Some(c)) = a.ud::<LCd>(0, CDT) else { return none() };
            let Ok(Some(k)) = a.s(1) else { return none() };
            match c.get(&k) {
                Some(CdVal::Item(s)) => s.into_lua_multi(l),
                _ => none(),
            }
        }),
    )?;

    // Raccourcis.
    reg(
        lua,
        t,
        "obs_hotkey_register_frontend",
        None,
        Box::new(|l, a| {
            let Ok(Some(name)) = a.s(0) else { return none() };
            let Ok(Some(desc)) = a.s(1) else { return none() };
            let Some(f) = a.func(2) else { return none() };
            let id = add_cb(l, f, Kind::Hotkey(INVALID_HOTKEY));
            let (hk, queue, uid) = {
                let s = st(l);
                (s.hotkeys.clone(), s.hk_queue.clone(), s.uid)
            };
            let hid = hk.register_frontend(&name, &desc, move |_, _, pressed| {
                queue.lock().unwrap_or_else(|e| e.into_inner()).push((uid, id, pressed));
            });
            if let Some(c) = st(l).cbs.iter_mut().find(|c| c.id == id) {
                c.kind = Kind::Hotkey(hid);
            }
            (hid as f64).into_lua_multi(l)
        }),
    )?;
    reg(
        lua,
        t,
        "obs_hotkey_unregister",
        None,
        Box::new(|l, a| {
            if let Some(f) = a.func(0)
                && let Some(id) = find_cb(l, &f, |_| true)
            {
                remove_cb(l, id);
            }
            none()
        }),
    )?;
    def!(lua, t, "obs_hotkey_save", 1, |l, a| {
        let id = hotkey_id(a.n(0)?);
        let hk = st(l).hotkeys.clone();
        ok(hk.save(id).map(LArray::new))
    });
    def!(lua, t, "obs_hotkey_load", 2, |l, a| {
        let id = hotkey_id(a.n(0)?);
        if let Some(arr) = a.ud::<LArray>(1, AT)? {
            let hk = st(l).hotkeys.clone();
            hk.load(id, &arr.get());
        }
        none()
    });

    // vec2
    def!(lua, t, "vec2", 0, |l, a| ok(LVec2::default()));
    def!(lua, t, "vec2_set", 3, |l, a| {
        let (u, x, y) = (a.any_ud(0), a.n(1)?, a.n(2)?);
        if let Some(u) = u
            && let Ok(mut v) = u.borrow_mut::<LVec2>()
        {
            v.x = x as f32;
            v.y = y as f32;
        }
        none()
    });

    // Divers de libobs.
    def!(lua, t, "os_gettime_ns", 0, |l, a| ok(gettime_ns() as f64));
    def!(lua, t, "obs_get_video_frame_time", 0, |l, a| ok(frame_time() as f64));
    def!(lua, t, "obs_get_version_string", 0, |l, a| ok(crate::doc::libobs_version()));
    def!(lua, t, "obs_get_version", 0, |l, a| {
        let v = crate::doc::libobs_version();
        let mut it = v.split('.').map(|x| x.parse::<u32>().unwrap_or(0));
        let (ma, mi, pa) = (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0));
        ok(f64::from((ma << 24) | (mi << 16) | pa))
    });
    // Libérations : rien à faire, Lua tient ses poignées.
    for name in [
        "obs_source_release",
        "obs_scene_release",
        "obs_sceneitem_release",
        "obs_sceneitem_addref",
        "obs_output_release",
        "obs_weak_source_release",
    ] {
        reg(lua, t, name, Some((1, 1)), Box::new(|_, _| none()))?;
    }
    def!(lua, t, "obs_source_get_ref", 1, |l, a| ok(a.ud::<LSource>(0, "obs_source_t *")?));
    def!(lua, t, "obs_scene_get_ref", 1, |l, a| ok(a.ud::<LScene>(0, "obs_scene_t *")?));
    def!(lua, t, "obs_output_get_ref", 1, |l, a| ok(a.ud::<LOutput>(0, "obs_output_t *")?));
    def!(lua, t, "obs_scene_get_source", 1, |l, a| ok(a.ud::<LScene>(0, "obs_scene_t *")?.map(|s| LSource(s.0))));
    def!(lua, t, "obs_sceneitem_get_scene", 1, |l, a| ok(a.ud::<LItem>(0, "obs_sceneitem_t *")?.map(|i| LScene(i.0))));
    def!(lua, t, "obs_sceneitem_get_id", 1, |l, a| ok(a.ud::<LItem>(0, "obs_sceneitem_t *")?.map_or(0, |i| i.1)));
    reg(lua, t, "source_list_release", None, Box::new(|_, _| none()))?;
    reg(lua, t, "sceneitem_list_release", None, Box::new(|_, _| none()))?;
    Ok(())
}

fn hotkey_id(n: f64) -> obs_hotkey::HotkeyId {
    if n >= u64::MAX as f64 { INVALID_HOTKEY } else { n.max(0.0) as obs_hotkey::HotkeyId }
}

/// Le signal est déclaré sur ce gestionnaire.
pub fn signal_exists(h: &LSignal, sig: &str) -> bool {
    match h {
        LSignal::Core => CORE_SIGNALS.contains(&sig),
        LSignal::Source(_) => SOURCE_SIGNALS.contains(&sig) || SCENE_SIGNALS.contains(&sig),
        LSignal::Output(o) => {
            OUTPUT_SIGNALS.contains(&sig) || (*o == LOutput::Replay && (sig == "saved" || sig == "saving"))
        }
    }
}

#[path = "scripting_gfx.rs"]
pub mod gfx;
