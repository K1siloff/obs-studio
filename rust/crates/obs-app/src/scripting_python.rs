//! Scripts Python (`obs-scripting-python.c`) : `obspython` posé sur
//! `obslua`.
//!
//! Chaque script Python a un état Lua caché où `obslua` est installé ; le
//! cycle de vie est celui des scripts Lua (`script_defaults`, description,
//! `script_tick`, `script_load`, mise à jour, propriétés, sauvegarde,
//! `script_unload`), les fonctions `script_*` du module Python devenant des
//! fonctions de cet état. Une fonction d'`obspython` appelle la fonction
//! d'`obslua` de même nom dans l'état du script en cours ; les objets d'OBS
//! passent en poignées, les fonctions Python passées en rappel deviennent
//! des fonctions Lua gardées (une par fonction Python, comme le pointeur
//! que compare `timer_remove`). `print` et les erreurs partent au journal
//! du script, ligne par ligne (`script_log_no_endl`).
//!
//! Un appel venu d'un autre fil Python (`threading`) attend, sans tenir le
//! verrou de Python, que le fil d'OBS le serve à l'image suivante ; il n'a
//! pas de script en cours (`cur_python_script` nul : « [Unknown Script] »
//! dans le journal), comme dans OBS.

use crate::scripting_lua::{self as sl, ScriptLog, St};
use obs_platform::lua::mlua::{self, Function, Lua, MultiValue, Table, Value};
use serde_json::{Map, Value as Json, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

/// Prélude qui crée `obspython` et `_obsrs.entry`.
const PRELUDE: &str = include_str!("scripting_python.py");

/// `startup_script` d'OBS : sorties de Python vers le journal du script.
const STARTUP: &str = "\nimport sys\nimport os\nimport obspython\nclass stdout_logger(object):\n\tdef write(self, message):\n\t\tobspython.script_log_no_endl(obspython.LOG_INFO, message)\n\tdef flush(self):\n\t\tpass\nclass stderr_logger(object):\n\tdef write(self, message):\n\t\tobspython.script_log_no_endl(obspython.LOG_ERROR, message)\n\tdef flush(self):\n\t\tpass\nos.environ['PYTHONUNBUFFERED'] = '1'\nsys.stdout = stdout_logger()\nsys.stderr = stderr_logger()\n";

/// Clé de `user.ini` du dossier de Python (`[Python] Path64bit`).
pub(crate) const CONFIG_KEY: &str = "Path64bit";

/// `obs_scripting_load_python`
pub(crate) fn load(path: &str) -> bool {
    SCRIPT_THREAD.with(|t| t.set(true));
    obs_platform::python::load(path, bridge, PRELUDE, STARTUP)
}

/// `obs_scripting_python_version` : « 3.12 ».
pub(crate) fn version() -> Option<String> {
    obs_platform::python::version().map(|(a, b)| format!("{a}.{b}"))
}

pub(crate) fn loaded() -> bool {
    obs_platform::python::loaded()
}

/// Nom du module d'un fichier (`data->name` : jusqu'au premier `.py`).
pub(crate) fn module_name(file: &str) -> String {
    match file.find(".py") {
        Some(i) => file[..i].to_owned(),
        None => file.to_owned(),
    }
}

#[derive(Default)]
struct Ctx {
    /// États Lua des scripts en cours d'appel (le dernier est le courant,
    /// `cur_python_script`).
    stack: Vec<Lua>,
    /// Poignées données à Python : script, valeur Lua.
    handles: HashMap<u64, (u64, Value)>,
    /// Fonction Lua de chaque fonction Python, par script.
    wrappers: HashMap<(u64, u64), Function>,
    /// `cur_py_log_chunk`
    chunk: String,
    /// Journal des scripts, pour les lignes écrites hors d'un script.
    log: Option<Rc<RefCell<ScriptLog>>>,
}

thread_local! {
    static CTX: RefCell<Ctx> = RefCell::default();
    /// Fil qui fait tourner les scripts (celui d'OBS).
    static SCRIPT_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Numéro des poignées, unique pour tout le processus.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Poignées lâchées par Python sur un autre fil.
static RELEASED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Requête d'un autre fil Python, servie par le fil d'OBS.
pub(crate) struct Pending {
    req: Json,
    tx: mpsc::Sender<Result<Json, String>>,
}

static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());

/// Requêtes en attente des autres fils.
pub(crate) fn take_pending() -> Vec<Pending> {
    std::mem::take(&mut *PENDING.lock().unwrap_or_else(|e| e.into_inner()))
}

impl Pending {
    /// Répond avec l'état Lua d'un script Python chargé (`None` : aucun,
    /// l'appel lève).
    pub(crate) fn answer(self, l: Option<&Lua>) {
        let res = match (l, self.req.get("op").and_then(Json::as_str)) {
            // Pas de script en cours pour ce fil : journal sans nom.
            (_, Some("log")) => process(&self.req, Vec::new()),
            (Some(l), _) => with_script(l, || process(&self.req, Vec::new())),
            (None, _) => Err("obspython: no Python script is loaded".to_owned()),
        };
        let _ = self.tx.send(res);
    }
}

fn uid_of(l: &Lua) -> u64 {
    l.app_data_ref::<St>().map_or(0, |s| s.uid)
}

fn current() -> Option<Lua> {
    CTX.with(|c| c.borrow().stack.last().cloned())
}

/// Appel vers Python avec `l` comme script en cours.
fn with_script<R>(l: &Lua, f: impl FnOnce() -> R) -> R {
    CTX.with(|c| c.borrow_mut().stack.push(l.clone()));
    let r = f();
    CTX.with(|c| c.borrow_mut().stack.pop());
    r
}

/// Requête au prélude (`_obsrs.entry`), pour le script de `l`.
pub(crate) fn request(l: &Lua, req: &Json) -> Option<Json> {
    let s = with_script(l, || obs_platform::python::entry(&req.to_string()))?;
    serde_json::from_str(&s).ok()
}

/// `load_python_script` côté Python : module importé (ou rechargé),
/// `obspython`, `__script_dir__` et `script_path()` posés ; les fonctions
/// `script_*` trouvées deviennent des globales de l'état Lua caché.
pub(crate) fn load_module(l: &Lua, file: &str, dir: &str) -> bool {
    let uid = uid_of(l);
    SCRIPT_THREAD.with(|t| t.set(true));
    if let Some(log) = l.app_data_ref::<St>().map(|s| s.log.clone()) {
        CTX.with(|c| c.borrow_mut().log = Some(log));
    }
    let req = json!({"op": "load", "uid": uid, "name": module_name(file), "dir": dir});
    let Some(r) = request(l, &req) else { return false };
    if r.get("ok") != Some(&Json::Bool(true)) {
        return false;
    }
    let g = l.globals();
    if let Some(f) = r.get("f").and_then(Json::as_object) {
        for (k, fid) in f {
            let v = match fid.as_u64() {
                Some(fid) => wrapper(l, uid, fid).map(Value::Function).unwrap_or(Value::Nil),
                // Attribut qui n'est pas une fonction : appelé, il lève.
                None => Value::Boolean(true),
            };
            let _ = g.raw_set(k.as_str(), v);
        }
    }
    true
}

/// Script déchargé : ses poignées et ses rappels sont oubliés.
pub(crate) fn unloaded(uid: u64) {
    let (vals, fids) = CTX.with(|c| {
        let mut c = c.borrow_mut();
        let keys: Vec<u64> = c.handles.iter().filter(|(_, v)| v.0 == uid).map(|(k, _)| *k).collect();
        let vals: Vec<(u64, Value)> = keys.iter().filter_map(|k| c.handles.remove(k)).collect();
        let wkeys: Vec<(u64, u64)> = c.wrappers.keys().filter(|k| k.0 == uid).copied().collect();
        let mut fids = Vec::new();
        let mut fns = Vec::new();
        for k in wkeys {
            if let Some(f) = c.wrappers.remove(&k) {
                fids.push(k.1);
                fns.push(f);
            }
        }
        ((vals, fns), fids)
    });
    drop(vals);
    if !fids.is_empty() {
        let _ = obs_platform::python::entry(&json!({"op": "drop", "fids": fids}).to_string());
    }
}

/// `obs_python_script_destroy` : le module n'est plus celui du script (un
/// nouvel ajout le reprend dans `sys.modules`, comme `PyImport_Import`).
pub(crate) fn destroyed(uid: u64) {
    let _ = obs_platform::python::entry(&json!({"op": "forget", "uid": uid}).to_string());
}

// ------------------------------------------------------------ valeurs

fn type_name(v: &Value) -> &'static str {
    use sl::gfx::*;
    use sl::*;
    let Value::UserData(u) = v else {
        return match v {
            Value::Function(_) => "function",
            _ => "void *",
        };
    };
    macro_rules! of {
        ($($t:ty => $n:literal),*) => {
            $(if u.is::<$t>() { return $n; })*
        };
    }
    of!(LSource => "obs_source_t *", LScene => "obs_scene_t *", LItem => "obs_sceneitem_t *",
        LOutput => "obs_output_t *", LSignal => "signal_handler_t *", LProc => "proc_handler_t *",
        LVec2 => "vec2 *", LData => "obs_data_t *", LArray => "obs_data_array_t *",
        LProps => "obs_properties_t *", LProp => "obs_property_t *", LCd => "calldata_t *",
        LTex => "gs_texture_t *", LEffect => "gs_effect_t *", LParam => "gs_eparam_t *",
        LTech => "gs_technique_t *", LTexRender => "gs_texrender_t *", LVec3 => "vec3 *",
        LVec4 => "vec4 *", LImage => "gs_image_file_t *", LMat4 => "matrix4 *");
    "void *"
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()).collect()
}

fn num(n: f64) -> Json {
    if n.is_nan() {
        json!({"x": "nan"})
    } else if n.is_infinite() {
        json!({"x": if n > 0.0 { "inf" } else { "-inf" }})
    } else if n == u64::MAX as f64 {
        // `OBS_INVALID_HOTKEY_ID` : entier non signé de 64 bits en C.
        json!(u64::MAX)
    } else {
        json!(n)
    }
}

/// Valeur Lua vers Python (`uid` : script qui garde les poignées).
fn enc(v: &Value, uid: u64, depth: u32) -> Json {
    match v {
        Value::Nil => Json::Null,
        Value::Boolean(b) => Json::Bool(*b),
        Value::Integer(i) => json!(i),
        Value::Number(n) => num(*n),
        Value::String(s) => match s.to_str() {
            Ok(t) => Json::String(t.to_string()),
            Err(_) => json!({"b": hex(&s.as_bytes())}),
        },
        Value::Table(t) if depth < 64 => table(t, uid, depth + 1),
        other => handle(other.clone(), uid),
    }
}

fn table(t: &Table, uid: u64, depth: u32) -> Json {
    let n = t.raw_len();
    let pairs: Vec<(Value, Value)> = t.pairs::<Value, Value>().filter_map(|p| p.ok()).collect();
    if pairs.len() == n {
        return Json::Array((1..=n).map(|i| enc(&t.raw_get::<Value>(i).unwrap_or(Value::Nil), uid, depth)).collect());
    }
    json!({"d": pairs.iter().map(|(k, v)| json!([enc(k, uid, depth), enc(v, uid, depth)])).collect::<Vec<_>>()})
}

fn handle(v: Value, uid: u64) -> Json {
    let t = type_name(&v);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    CTX.with(|c| c.borrow_mut().handles.insert(id, (uid, v)));
    json!({"h": id, "t": t})
}

/// Valeur d'une poignée dans l'état de `l` : un objet d'OBS gardé par un
/// autre script y est recréé (même source, mêmes données).
fn lookup(l: &Lua, id: u64, uid: u64) -> Option<Value> {
    let (owner, v) = CTX.with(|c| c.borrow().handles.get(&id).cloned())?;
    if owner == uid {
        return Some(v);
    }
    transplant(l, &v)
}

fn transplant(l: &Lua, v: &Value) -> Option<Value> {
    use sl::gfx::*;
    use sl::*;
    let Value::UserData(u) = v else { return None };
    macro_rules! copy {
        ($($t:ty),*) => {
            $(if let Ok(x) = u.borrow::<$t>() {
                let x: $t = (*x).clone();
                return l.create_userdata(x).ok().map(Value::UserData);
            })*
        };
    }
    copy!(
        LSource, LScene, LItem, LOutput, LSignal, LProc, LVec2, LData, LArray, LProps, LProp, LCd, LTex, LEffect,
        LParam, LTech, LTexRender, LVec3, LVec4
    );
    if let Ok(m) = u.borrow::<LMat4>() {
        let n = LMat4::new(l).ok()?;
        n.set(&m.get());
        return l.create_userdata(n).ok().map(Value::UserData);
    }
    None
}

/// Valeur Python vers Lua.
fn dec(l: &Lua, j: &Json, uid: u64) -> mlua::Result<Value> {
    Ok(match j {
        Json::Null => Value::Nil,
        Json::Bool(b) => Value::Boolean(*b),
        Json::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => Value::Integer(i),
            (None, Some(u)) => Value::Number(u as f64),
            _ => Value::Number(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(s) => Value::String(l.create_string(s)?),
        Json::Array(a) => {
            let t = l.create_table()?;
            for (i, x) in a.iter().enumerate() {
                t.raw_set(i + 1, dec(l, x, uid)?)?;
            }
            Value::Table(t)
        }
        Json::Object(o) => {
            if let Some(h) = o.get("h").and_then(Json::as_u64) {
                lookup(l, h, uid).unwrap_or(Value::Nil)
            } else if let Some(f) = o.get("f").and_then(Json::as_u64) {
                Value::Function(wrapper(l, uid, f)?)
            } else if let Some(d) = o.get("d").and_then(Json::as_array) {
                let t = l.create_table()?;
                for kv in d {
                    if let Some([k, v]) = kv.as_array().map(Vec::as_slice) {
                        let k = dec(l, k, uid)?;
                        if !k.is_nil() {
                            t.raw_set(k, dec(l, v, uid)?)?;
                        }
                    }
                }
                Value::Table(t)
            } else if let Some(x) = o.get("x").and_then(Json::as_str) {
                Value::Number(match x {
                    "inf" => f64::INFINITY,
                    "-inf" => f64::NEG_INFINITY,
                    _ => f64::NAN,
                })
            } else if let Some(b) = o.get("b").and_then(Json::as_str) {
                Value::String(l.create_string(unhex(b))?)
            } else {
                Value::Nil
            }
        }
    })
}

/// Fonction Lua d'une fonction Python (la même à chaque passage, pour que
/// `timer_remove` ou `signal_handler_disconnect` la retrouvent).
fn wrapper(l: &Lua, uid: u64, fid: u64) -> mlua::Result<Function> {
    if let Some(f) = CTX.with(|c| c.borrow().wrappers.get(&(uid, fid)).cloned()) {
        return Ok(f);
    }
    let f = l.create_function(move |l, args: MultiValue| {
        let a: Vec<Json> = args.iter().map(|v| enc(v, uid, 0)).collect();
        match request(l, &json!({"op": "call", "f": fid, "args": a})).and_then(|r| r.get("v").cloned()) {
            Some(v) => dec(l, &v, uid),
            None => Ok(Value::Nil),
        }
    })?;
    CTX.with(|c| c.borrow_mut().wrappers.insert((uid, fid), f.clone()));
    Ok(f)
}

/// Résultat d'une fonction rendu en nombre à virgule là où le C rend un
/// `double` ou un `float` (Lua ne distingue pas `2` de `2.0`).
fn floaty(name: &str) -> bool {
    ["double", "_float", "volume", "balance", "_get_rot", "vec2_len", "vec3_len", "vec4_len", "_dist"]
        .iter()
        .any(|k| name.contains(k))
}

fn as_float(v: Value) -> Value {
    match v {
        Value::Integer(i) => Value::Number(i as f64),
        v => v,
    }
}

fn results(mv: MultiValue, uid: u64, float: bool) -> Json {
    let v: Vec<Value> = mv.into_iter().map(|v| if float { as_float(v) } else { v }).collect();
    match v.len() {
        0 => Json::Null,
        1 => enc(&v[0], uid, 0),
        _ => json!({"t": v.iter().map(|x| enc(x, uid, 0)).collect::<Vec<_>>()}),
    }
}

fn helper(l: &Lua, name: &str, code: &str) -> mlua::Result<Function> {
    if let Ok(f) = l.named_registry_value::<Function>(name) {
        return Ok(f);
    }
    let f = l.load(code).set_name(name).into_function()?;
    l.set_named_registry_value(name, f.clone())?;
    Ok(f)
}

fn args(l: &Lua, r: &Json, key: &str, uid: u64) -> mlua::Result<MultiValue> {
    let mut mv = MultiValue::new();
    for a in r.get(key).and_then(Json::as_array).map(Vec::as_slice).unwrap_or_default() {
        mv.push_back(dec(l, a, uid)?);
    }
    Ok(mv)
}

// ------------------------------------------------------------ pont

/// `_obsrs.call` : une requête de Python, sa réponse.
fn bridge(req: &str) -> String {
    let out = match serde_json::from_str::<Json>(req) {
        Ok(r) => handle_request(&r),
        Err(e) => Err(e.to_string()),
    };
    match out {
        Ok(v) => json!({"v": v}).to_string(),
        Err(e) => json!({"err": e}).to_string(),
    }
}

fn handle_request(r: &Json) -> Result<Json, String> {
    let mut rel: Vec<u64> =
        r.get("rel").and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_u64).collect()).unwrap_or_default();
    let op = r.get("op").and_then(Json::as_str).unwrap_or("");
    if !SCRIPT_THREAD.with(|t| t.get()) {
        // Autre fil : les poignées lâchées et la requête passent au fil
        // d'OBS ; le verrou de Python est rendu pendant l'attente.
        RELEASED.lock().unwrap_or_else(|e| e.into_inner()).append(&mut rel);
        if op == "names" {
            return names();
        }
        let (tx, rx) = mpsc::channel();
        let mut req = r.clone();
        if let Some(o) = req.as_object_mut() {
            o.remove("rel");
        }
        PENDING.lock().unwrap_or_else(|e| e.into_inner()).push(Pending { req, tx });
        return obs_platform::python::allow_threads(|| rx.recv())
            .unwrap_or_else(|_| Err("obspython: OBS is shutting down".to_owned()));
    }
    process(r, rel)
}

/// Requête servie sur le fil d'OBS (`rel` : poignées lâchées par Python).
fn process(r: &Json, mut rel: Vec<u64>) -> Result<Json, String> {
    let op = r.get("op").and_then(Json::as_str).unwrap_or("");
    rel.append(&mut RELEASED.lock().unwrap_or_else(|e| e.into_inner()));
    if !rel.is_empty() {
        let gone: Vec<(u64, Value)> =
            CTX.with(|c| rel.iter().filter_map(|i| c.borrow_mut().handles.remove(i)).collect());
        drop(gone);
    }
    match op {
        "names" => names(),
        "log" => {
            let level = r.get("l").and_then(Json::as_i64).unwrap_or(sl::LOG_INFO as i64) as i32;
            let msg = r.get("m").and_then(Json::as_str).unwrap_or("");
            script_log(level, msg, r.get("e") == Some(&Json::Bool(true)));
            Ok(Json::Null)
        }
        _ => {
            let l = current().ok_or_else(|| "obspython: no script is running on this thread".to_owned())?;
            lua_op(&l, op, r).map_err(|e| sl::error_text(&e))
        }
    }
}

/// Fonctions et constantes d'`obslua`.
fn names() -> Result<Json, String> {
    let lua = obs_platform::lua::new_state();
    sl::install(&lua).map_err(|e| sl::error_text(&e))?;
    let t: Table = lua.globals().get("obslua").map_err(|e| sl::error_text(&e))?;
    let mut fns = Vec::new();
    let mut consts = Map::new();
    for (k, v) in t.pairs::<String, Value>().filter_map(|p| p.ok()) {
        match v {
            Value::Function(_) => fns.push(k),
            v => {
                consts.insert(k, enc(&v, 0, 0));
            }
        }
    }
    fns.sort();
    Ok(json!({"fns": fns, "consts": consts}))
}

/// `py_script_log_internal` : une ligne par saut de ligne, le reste
/// attend la suite.
fn script_log(level: i32, msg: &str, endl: bool) {
    if msg.is_empty() {
        return;
    }
    let lines: Vec<String> = CTX.with(|c| {
        let mut c = c.borrow_mut();
        c.chunk.push_str(msg);
        if endl {
            c.chunk.push('\n');
        }
        let mut lines = Vec::new();
        while let Some(i) = c.chunk.find('\n') {
            lines.push(c.chunk[..i].to_owned());
            c.chunk.drain(..=i);
        }
        lines
    });
    for line in lines {
        match current() {
            Some(l) => sl::log_from(&l, level, &line),
            None => match CTX.with(|c| c.borrow().log.clone()) {
                Some(log) => log.borrow_mut().add_unknown(level, &line),
                None => log::info!("[Unknown Script] {line}"),
            },
        }
    }
}

fn lua_op(l: &Lua, op: &str, r: &Json) -> mlua::Result<Json> {
    let uid = uid_of(l);
    let gone = || mlua::Error::RuntimeError("obspython: this object is no longer valid".into());
    let h = |k: &str| r.get(k).and_then(Json::as_u64).and_then(|h| lookup(l, h, uid)).ok_or_else(gone);
    match op {
        "fn" => {
            let name = r.get("n").and_then(Json::as_str).unwrap_or("");
            let t: Table = l.globals().get("obslua")?;
            let f: Function = t.raw_get(name)?;
            let out = f.call::<MultiValue>(args(l, r, "args", uid)?)?;
            Ok(results(out, uid, floaty(name)))
        }
        "get" => {
            let k = r.get("k").and_then(Json::as_str).unwrap_or("");
            let f = helper(l, "py.get", "local o, k = ...\nreturn o[k]")?;
            let v = f.call::<Value>((h("h")?, k))?;
            let v = if matches!(k, "x" | "y" | "z" | "w" | "rot") { as_float(v) } else { v };
            Ok(enc(&v, uid, 0))
        }
        "set" => {
            let k = r.get("k").and_then(Json::as_str).unwrap_or("");
            let v = dec(l, r.get("v").unwrap_or(&Json::Null), uid)?;
            let f = helper(l, "py.set", "local o, k, v = ...\no[k] = v")?;
            f.call::<()>((h("h")?, k, v))?;
            Ok(Json::Null)
        }
        "eq" => {
            let f = helper(l, "py.eq", "local a, b = ...\nreturn a == b")?;
            Ok(Json::Bool(f.call::<bool>((h("a")?, h("b")?))?))
        }
        "str" => Ok(Json::String(format!("0x{:016x}", h("h")?.to_pointer() as usize))),
        "callh" => match h("h")? {
            Value::Function(f) => Ok(results(f.call::<MultiValue>(args(l, r, "args", uid)?)?, uid, false)),
            _ => Err(mlua::Error::RuntimeError("object is not callable".into())),
        },
        _ => Err(mlua::Error::RuntimeError(format!("obspython: unknown request {op}"))),
    }
}
