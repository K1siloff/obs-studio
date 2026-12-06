//! Serveur WebSocket compatible avec obs-websocket 5.7.6 (RPC 1), le
//! module qu'OBS embarque : Stream Deck, Streamer.bot, Touch Portal… s'y
//! connectent sans rien changer.
//!
//! Ce fichier porte le transport et le protocole (`WebSocketServer.cpp`,
//! `WebSocketServer_Protocol.cpp`, `RequestBatchHandler.cpp`,
//! `Request.cpp`, `Config.cpp`, `Crypto.cpp`) ; les requêtes elles-mêmes
//! touchent à la collection et tournent dans la boucle de l'interface
//! (`ws_requests.rs`), comme les tâches qu'obs-websocket confie au fil
//! de l'interface d'OBS.

use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// `OBS_WEBSOCKET_VERSION`
pub const VERSION: &str = "5.7.6";
/// `OBS_WEBSOCKET_RPC_VERSION`
pub const RPC_VERSION: u8 = 1;

/// `WebSocketCloseCode`
pub mod close {
    pub const GOING_AWAY: u16 = 1001;
    pub const MESSAGE_DECODE_ERROR: u16 = 4002;
    pub const MISSING_DATA_FIELD: u16 = 4003;
    pub const INVALID_DATA_FIELD_TYPE: u16 = 4004;
    pub const INVALID_DATA_FIELD_VALUE: u16 = 4005;
    pub const UNKNOWN_OP_CODE: u16 = 4006;
    pub const NOT_IDENTIFIED: u16 = 4007;
    pub const ALREADY_IDENTIFIED: u16 = 4008;
    pub const AUTHENTICATION_FAILED: u16 = 4009;
    pub const UNSUPPORTED_RPC_VERSION: u16 = 4010;
    pub const SESSION_INVALIDATED: u16 = 4011;
    pub const UNSUPPORTED_FEATURE: u16 = 4012;
}

/// `RequestStatus`
/// Table complète du protocole, y compris les codes que ces requêtes
/// ne renvoient pas.
#[allow(dead_code)]
pub mod status {
    pub const SUCCESS: u16 = 100;
    pub const MISSING_REQUEST_TYPE: u16 = 203;
    pub const UNKNOWN_REQUEST_TYPE: u16 = 204;
    pub const GENERIC_ERROR: u16 = 205;
    pub const UNSUPPORTED_REQUEST_BATCH_EXECUTION_TYPE: u16 = 206;
    pub const NOT_READY: u16 = 207;
    pub const MISSING_REQUEST_FIELD: u16 = 300;
    pub const MISSING_REQUEST_DATA: u16 = 301;
    pub const INVALID_REQUEST_FIELD: u16 = 400;
    pub const INVALID_REQUEST_FIELD_TYPE: u16 = 401;
    pub const REQUEST_FIELD_OUT_OF_RANGE: u16 = 402;
    pub const REQUEST_FIELD_EMPTY: u16 = 403;
    pub const TOO_MANY_REQUEST_FIELDS: u16 = 404;
    pub const OUTPUT_RUNNING: u16 = 500;
    pub const OUTPUT_NOT_RUNNING: u16 = 501;
    pub const OUTPUT_PAUSED: u16 = 502;
    pub const OUTPUT_NOT_PAUSED: u16 = 503;
    pub const STUDIO_MODE_ACTIVE: u16 = 505;
    pub const STUDIO_MODE_NOT_ACTIVE: u16 = 506;
    pub const RESOURCE_NOT_FOUND: u16 = 600;
    pub const RESOURCE_ALREADY_EXISTS: u16 = 601;
    pub const INVALID_RESOURCE_TYPE: u16 = 602;
    pub const NOT_ENOUGH_RESOURCES: u16 = 603;
    pub const INVALID_RESOURCE_STATE: u16 = 604;
    pub const INVALID_INPUT_KIND: u16 = 605;
    pub const RESOURCE_NOT_CONFIGURABLE: u16 = 606;
    pub const INVALID_FILTER_KIND: u16 = 607;
    pub const RESOURCE_CREATION_FAILED: u16 = 700;
    pub const RESOURCE_ACTION_FAILED: u16 = 701;
    pub const REQUEST_PROCESSING_FAILED: u16 = 702;
    pub const CANNOT_ACT: u16 = 703;
}

/// `EventSubscription`
#[allow(dead_code)]
pub mod sub {
    pub const GENERAL: u64 = 1 << 0;
    pub const CONFIG: u64 = 1 << 1;
    pub const SCENES: u64 = 1 << 2;
    pub const INPUTS: u64 = 1 << 3;
    pub const TRANSITIONS: u64 = 1 << 4;
    pub const FILTERS: u64 = 1 << 5;
    pub const OUTPUTS: u64 = 1 << 6;
    pub const SCENE_ITEMS: u64 = 1 << 7;
    pub const MEDIA_INPUTS: u64 = 1 << 8;
    pub const VENDORS: u64 = 1 << 9;
    pub const UI: u64 = 1 << 10;
    pub const ALL: u64 = GENERAL
        | CONFIG
        | SCENES
        | INPUTS
        | TRANSITIONS
        | FILTERS
        | OUTPUTS
        | SCENE_ITEMS
        | MEDIA_INPUTS
        | VENDORS
        | UI;
    pub const INPUT_VOLUME_METERS: u64 = 1 << 16;
}

/// `RequestBatchExecutionType`
pub mod exec {
    pub const NONE: i8 = -1;
    pub const SERIAL_REALTIME: i8 = 0;
    pub const SERIAL_FRAME: i8 = 1;
    pub const PARALLEL: i8 = 2;
}

/// Journal préfixé comme le `blog` du module.
macro_rules! wslog {
    ($($t:tt)*) => { log::info!("[obs-websocket] {}", format!($($t)*)) };
}
pub(crate) use wslog;

// ------------------------------------------------------------ réglages

/// `Config` : `plugin_config/obs-websocket/config.json`, le même fichier
/// que celui d'OBS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub first_load: bool,
    pub server_enabled: bool,
    pub server_port: u16,
    pub alerts_enabled: bool,
    pub auth_required: bool,
    pub server_password: String,
    pub port_overridden: bool,
    pub password_overridden: bool,
    pub ipv4_only: bool,
    pub debug: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            first_load: true,
            server_enabled: false,
            server_port: 4455,
            alerts_enabled: false,
            auth_required: true,
            server_password: String::new(),
            port_overridden: false,
            password_overridden: false,
            ipv4_only: false,
            debug: false,
        }
    }
}

/// `GetModuleConfigPath(CONFIG_FILE_NAME)`
pub fn config_path(dir: &Path) -> PathBuf {
    dir.join("plugin_config").join("obs-websocket").join("config.json")
}

/// `GetModuleConfigPath(GLOBAL_PERSISTENT_DATA_FILE_NAME)`
pub fn global_data_path(dir: &Path) -> PathBuf {
    dir.join("plugin_config").join("obs-websocket").join("persistent_data.json")
}

/// `GetJsonFileContent`
pub fn read_json(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// `SetJsonFileContent` : dossiers créés, contenu indenté de deux espaces.
pub fn write_json(path: &Path, v: &Value) -> bool {
    if let Some(p) = path.parent()
        && let Err(e) = std::fs::create_dir_all(p)
    {
        log::error!("[obs-websocket] [Utils::Json::SetJsonFileContent] Failed to create path directories: {e}");
        return false;
    }
    let text = serde_json::to_string_pretty(v).unwrap_or_default();
    if std::fs::write(path, text).is_err() {
        log::error!(
            "[obs-websocket] [Utils::Json::SetJsonFileContent] Failed to open file `{}` for writing",
            path.display()
        );
        return false;
    }
    true
}

/// Valeur d'une option de démarrage (`--websocket_port 4456` ou
/// `--websocket_port=4456`).
fn arg_value(args: &[String], name: &str) -> Option<String> {
    let long = format!("--{name}");
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if *a == long {
            return it.next().cloned();
        }
        if let Some(v) = a.strip_prefix(&format!("{long}=")) {
            return Some(v.to_owned());
        }
    }
    None
}

impl Config {
    /// `Config::Load` : lu depuis le fichier, mot de passe créé au premier
    /// chargement, puis options de démarrage (non enregistrées).
    pub fn load(dir: &Path, args: &[String]) -> Self {
        let mut c = Self::default();
        let config = match read_json(&config_path(dir)) {
            Some(Value::Object(m)) => m,
            _ => {
                wslog!("[Config::Load] Existing configuration not found, using defaults.");
                Map::new()
            }
        };
        let get_bool = |k: &str| config.get(k).and_then(Value::as_bool);
        if let Some(v) = get_bool("first_load") {
            c.first_load = v;
        }
        if let Some(v) = get_bool("server_enabled") {
            c.server_enabled = v;
        }
        if let Some(v) = get_bool("alerts_enabled") {
            c.alerts_enabled = v;
        }
        // `is_number_unsigned`, puis conversion en `uint16_t`.
        if let Some(v) = config.get("server_port").and_then(Value::as_u64) {
            c.server_port = v as u16;
        }
        if let Some(v) = get_bool("auth_required") {
            c.auth_required = v;
        }
        if let Some(v) = config.get("server_password").and_then(Value::as_str) {
            c.server_password = v.to_owned();
        }
        if c.first_load {
            c.first_load = false;
            if c.server_password.is_empty() {
                wslog!("[Config::Load] (FirstLoad) Generating new server password.");
                c.server_password = generate_password(16);
            } else {
                wslog!("[Config::Load] (FirstLoad) Not generating new password since one is already configured.");
            }
            c.save(dir);
        }
        if !config.is_empty() {
            c.save(dir);
        }
        if let Some(p) = arg_value(args, "websocket_port") {
            match p.parse::<u16>() {
                Ok(port) => {
                    wslog!("[Config::Load] --websocket_port passed. Overriding WebSocket port with: {port}");
                    c.port_overridden = true;
                    c.server_port = port;
                }
                Err(_) => log::warn!(
                    "[obs-websocket] [Config::Load] Not overriding WebSocket port since integer conversion failed."
                ),
            }
        }
        if args.iter().any(|a| a == "--websocket_ipv4_only") {
            wslog!("[Config::Load] --websocket_ipv4_only passed. Binding only to IPv4 interfaces.");
            c.ipv4_only = true;
        }
        if let Some(p) = arg_value(args, "websocket_password").filter(|p| !p.is_empty()) {
            wslog!("[Config::Load] --websocket_password passed. Overriding WebSocket password.");
            c.password_overridden = true;
            c.auth_required = true;
            c.server_password = p;
        }
        if args.iter().any(|a| a == "--websocket_debug") {
            wslog!("[Config::Load] --websocket_debug passed. Enabling debug logging.");
            c.debug = true;
        }
        c
    }

    /// `Config::Save` : les clés connues sont réécrites, les autres gardées ;
    /// un port ou un mot de passe imposé au démarrage n'est pas enregistré.
    pub fn save(&self, dir: &Path) {
        let path = config_path(dir);
        let mut config = match read_json(&path) {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        };
        config.insert("first_load".into(), self.first_load.into());
        config.insert("server_enabled".into(), self.server_enabled.into());
        if !self.port_overridden {
            config.insert("server_port".into(), self.server_port.into());
        }
        config.insert("alerts_enabled".into(), self.alerts_enabled.into());
        if !self.password_overridden {
            config.insert("auth_required".into(), self.auth_required.into());
            config.insert("server_password".into(), self.server_password.clone().into());
        }
        if !write_json(&path, &Value::Object(config)) {
            log::error!("[obs-websocket] [Config::Save] Failed to write config file!");
        }
    }
}

// ------------------------------------------------------------ chiffrement

fn random_bytes(n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n);
    let mut buf = [0u8; 64];
    while out.len() < n {
        if getrandom::fill(&mut buf).is_err() {
            // Repli très improbable : horloge et compteur.
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            for (i, b) in buf.iter_mut().enumerate() {
                *b = (t.as_nanos() >> (i % 16)) as u8 ^ i as u8;
            }
        }
        out.extend_from_slice(&buf);
    }
    out.truncate(n);
    out
}

/// `GenerateSalt` : 32 octets tirés dans [0, 255) puis en base64.
pub fn generate_salt() -> String {
    use base64::Engine;
    let mut chars = Vec::with_capacity(32);
    while chars.len() < 32 {
        chars.extend(random_bytes(64).into_iter().filter(|&b| b < 255).take(32 - chars.len()));
    }
    base64::engine::general_purpose::STANDARD.encode(chars)
}

fn sha256_b64(text: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(text.as_bytes()))
}

/// `GenerateSecret` : base64(sha256(mot de passe + sel)).
pub fn generate_secret(password: &str, salt: &str) -> String {
    sha256_b64(&format!("{password}{salt}"))
}

/// `CheckAuthenticationString`
pub fn check_authentication(secret: &str, challenge: &str, auth: &str) -> bool {
    sha256_b64(&format!("{secret}{challenge}")) == auth
}

/// `GeneratePassword` : lettres et chiffres tirés au hasard.
pub fn generate_password(length: usize) -> String {
    const ALLOWED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut out = String::with_capacity(length);
    while out.len() < length {
        // Tirage sans biais : on rejette ce qui dépasse le dernier multiple.
        for b in random_bytes(64) {
            if out.len() < length && (b as usize) < 248 {
                out.push(ALLOWED[b as usize % ALLOWED.len()] as char);
            }
        }
    }
    out
}

/// `GetLocalAddress` : adresse à montrer pour se connecter (réseau local
/// courant de préférence).
pub fn local_address() -> String {
    let mut list: Vec<(String, u8)> = obs_platform::system::network_addresses()
        .into_iter()
        .map(|(_, ip)| ip)
        .filter(|ip| match ip.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(a)) => !a.is_loopback() && !a.is_link_local() && !a.is_unspecified(),
            Ok(std::net::IpAddr::V6(a)) => {
                !a.is_loopback() && !a.is_unspecified() && (a.segments()[0] & 0xffc0) != 0xfe80
            }
            Err(_) => false,
        })
        .map(|a| {
            let p = if a.starts_with("192.168.1.") || a.starts_with("192.168.0.") {
                0
            } else if a.starts_with("172.16.") {
                1
            } else if a.starts_with("10.") {
                2
            } else {
                255
            };
            (a, p)
        })
        .collect();
    if list.is_empty() {
        return "0.0.0.0".into();
    }
    list.sort_by_key(|(_, p)| *p);
    list.swap_remove(0).0
}

// ------------------------------------------------------------ requêtes

/// Une requête (`Request`) : `data` est toujours un objet.
#[derive(Clone, Debug)]
pub struct Request {
    pub kind: String,
    pub data: Value,
    pub has_data: bool,
    pub exec: i8,
}

/// Résultat d'une requête (`RequestResult`).
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub code: u16,
    pub comment: String,
    pub data: Option<Value>,
    pub sleep_frames: u64,
}

pub type R<T> = Result<T, Reply>;

impl Reply {
    pub fn ok() -> Self {
        Self { code: status::SUCCESS, comment: String::new(), data: None, sleep_frames: 0 }
    }
    pub fn data(v: Value) -> Self {
        Self { data: Some(v), ..Self::ok() }
    }
    pub fn err(code: u16, comment: impl Into<String>) -> Self {
        Self { code, comment: comment.into(), data: None, sleep_frames: 0 }
    }
    pub fn code(code: u16) -> Self {
        Self::err(code, "")
    }
    pub fn success(&self) -> bool {
        self.code == status::SUCCESS
    }
}

/// `std::to_string(double)` : six décimales.
fn num(v: f64) -> String {
    if v.is_infinite() {
        return if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    format!("{v:.6}")
}

impl Request {
    pub fn new(kind: &str, data: Value, exec: i8) -> Self {
        let has_data = data.is_object();
        let data = if has_data { data } else { Value::Object(Map::new()) };
        Self { kind: kind.to_owned(), data, has_data, exec }
    }

    pub fn get(&self, k: &str) -> &Value {
        self.data.get(k).unwrap_or(&Value::Null)
    }

    /// `Contains` : présent et non nul.
    pub fn contains(&self, k: &str) -> bool {
        !self.get(k).is_null()
    }

    pub fn basic(&self, k: &str) -> R<()> {
        if !self.has_data {
            return Err(Reply::err(
                status::MISSING_REQUEST_DATA,
                "Your request data is missing or invalid (non-object)",
            ));
        }
        if !self.contains(k) {
            return Err(Reply::err(status::MISSING_REQUEST_FIELD, format!("Your request is missing the `{k}` field.")));
        }
        Ok(())
    }

    pub fn opt_number(&self, k: &str, min: f64, max: f64) -> R<f64> {
        let Some(v) = self.get(k).as_f64().filter(|_| self.get(k).is_number()) else {
            return Err(Reply::err(
                status::INVALID_REQUEST_FIELD_TYPE,
                format!("The field value of `{k}` must be a number."),
            ));
        };
        if v < min {
            return Err(Reply::err(
                status::REQUEST_FIELD_OUT_OF_RANGE,
                format!("The field value of `{k}` is below the minimum of `{}`", num(min)),
            ));
        }
        if v > max {
            return Err(Reply::err(
                status::REQUEST_FIELD_OUT_OF_RANGE,
                format!("The field value of `{k}` is above the maximum of `{}`", num(max)),
            ));
        }
        Ok(v)
    }

    pub fn number(&self, k: &str, min: f64, max: f64) -> R<f64> {
        self.basic(k)?;
        self.opt_number(k, min, max)
    }

    pub fn opt_string(&self, k: &str, allow_empty: bool) -> R<String> {
        let Some(s) = self.get(k).as_str() else {
            return Err(Reply::err(
                status::INVALID_REQUEST_FIELD_TYPE,
                format!("The field value of `{k}` must be a string."),
            ));
        };
        if s.is_empty() && !allow_empty {
            return Err(Reply::err(
                status::REQUEST_FIELD_EMPTY,
                format!("The field value of `{k}` must not be empty."),
            ));
        }
        Ok(s.to_owned())
    }

    pub fn string(&self, k: &str) -> R<String> {
        self.basic(k)?;
        self.opt_string(k, false)
    }

    pub fn opt_bool(&self, k: &str) -> R<bool> {
        self.get(k).as_bool().ok_or_else(|| {
            Reply::err(status::INVALID_REQUEST_FIELD_TYPE, format!("The field value of `{k}` must be boolean."))
        })
    }

    pub fn boolean(&self, k: &str) -> R<bool> {
        self.basic(k)?;
        self.opt_bool(k)
    }

    pub fn opt_object(&self, k: &str, allow_empty: bool) -> R<Map<String, Value>> {
        let Some(o) = self.get(k).as_object() else {
            return Err(Reply::err(
                status::INVALID_REQUEST_FIELD_TYPE,
                format!("The field value of `{k}` must be an object."),
            ));
        };
        if o.is_empty() && !allow_empty {
            return Err(Reply::err(
                status::REQUEST_FIELD_EMPTY,
                format!("The field value of `{k}` must not be empty."),
            ));
        }
        Ok(o.clone())
    }

    pub fn object(&self, k: &str, allow_empty: bool) -> R<Map<String, Value>> {
        self.basic(k)?;
        self.opt_object(k, allow_empty)
    }
}

/// `RequestHandler::Sleep` : attente en millisecondes dans un lot
/// « temps réel », en images dans un lot « par image ».
pub fn sleep_request(req: &Request) -> Reply {
    match req.exec {
        exec::SERIAL_REALTIME => match req.number("sleepMillis", 0.0, 50000.0) {
            Ok(ms) => {
                std::thread::sleep(Duration::from_millis(ms as u64));
                Reply::ok()
            }
            Err(e) => e,
        },
        exec::SERIAL_FRAME => match req.number("sleepFrames", 0.0, 10000.0) {
            Ok(n) => Reply { sleep_frames: n as u64, ..Reply::ok() },
            Err(e) => e,
        },
        _ => Reply::code(status::UNSUPPORTED_REQUEST_BATCH_EXECUTION_TYPE),
    }
}

/// Requête d'un lot (`RequestBatchRequest`).
#[derive(Clone, Debug)]
pub struct BatchItem {
    pub request: Request,
    pub input_vars: Value,
    pub output_vars: Value,
}

/// `PreProcessVariables`
fn pre_process(variables: &Value, item: &mut BatchItem) {
    let (Some(vars), Some(inputs)) = (variables.as_object(), item.input_vars.as_object()) else { return };
    if vars.is_empty() || inputs.is_empty() {
        return;
    }
    let Some(data) = item.request.data.as_object_mut() else { return };
    for (key, value) in inputs {
        let Some(name) = value.as_str() else { continue };
        let Some(v) = vars.get(name) else { continue };
        data.insert(key.clone(), v.clone());
    }
    item.request.has_data = !data.is_empty();
}

/// `PostProcessVariables`
fn post_process(variables: &mut Value, item: &BatchItem, reply: &Reply) {
    let Some(outputs) = item.output_vars.as_object().filter(|o| !o.is_empty()) else { return };
    let Some(data) = reply.data.as_ref().and_then(Value::as_object).filter(|d| !d.is_empty()) else { return };
    if !variables.is_object() {
        *variables = Value::Object(Map::new());
    }
    let Some(vars) = variables.as_object_mut() else { return };
    for (key, value) in outputs {
        let Some(name) = value.as_str() else { continue };
        if let Some(v) = data.get(name) {
            vars.insert(key.clone(), v.clone());
        }
    }
}

/// Exécute des requêtes à la suite, variables comprises, jusqu'à un échec
/// (`haltOnFailure`) ou une attente en images. Rend les résultats obtenus.
pub fn run_items(
    items: &mut [BatchItem],
    variables: &mut Value,
    halt: bool,
    mut handle: impl FnMut(&Request) -> Reply,
) -> Vec<Reply> {
    let mut out = Vec::new();
    for item in items.iter_mut() {
        pre_process(variables, item);
        let reply = handle(&item.request);
        post_process(variables, item, &reply);
        let stop = (halt && !reply.success()) || reply.sleep_frames > 0;
        out.push(reply);
        if stop {
            break;
        }
    }
    out
}

/// `RequestHandler::ProcessRequest` : contrôles communs avant le
/// traitement propre à la requête.
pub fn precheck(req: &Request) -> Option<Reply> {
    if req.kind.is_empty() {
        return Some(Reply::err(status::MISSING_REQUEST_TYPE, "Your request's `requestType` may not be empty."));
    }
    None
}

/// Réponse inconnue (`_handlerMap.at` échoue).
pub fn unknown_request() -> Reply {
    Reply::err(status::UNKNOWN_REQUEST_TYPE, "Your request type is not valid.")
}

// ------------------------------------------------------------ serveur

/// Une session (`WebSocketSession`).
pub struct Session {
    pub id: u64,
    pub remote: String,
    pub connected_at: u64,
    pub incoming: AtomicU64,
    pub outgoing: AtomicU64,
    pub identified: AtomicBool,
    pub subscriptions: AtomicU64,
    pub rpc: AtomicU8,
    msgpack: bool,
    auth_required: bool,
    challenge: String,
    events: Mutex<Vec<Value>>,
    kick: AtomicBool,
}

impl Session {
    /// Session de l'application elle-même : les scripts appellent les
    /// mêmes requêtes que les clients, sans réseau.
    pub fn local() -> Self {
        Self {
            id: 0,
            remote: String::new(),
            connected_at: 0,
            incoming: AtomicU64::new(0),
            outgoing: AtomicU64::new(0),
            identified: AtomicBool::new(true),
            subscriptions: AtomicU64::new(0),
            rpc: AtomicU8::new(RPC_VERSION),
            msgpack: false,
            auth_required: false,
            challenge: String::new(),
            events: Mutex::new(Vec::new()),
            kick: AtomicBool::new(false),
        }
    }
}

/// Ce que la fenêtre des réglages montre d'une session.
#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub id: u64,
    pub remote: String,
    pub connected_at: u64,
    pub incoming: u64,
    pub outgoing: u64,
    pub identified: bool,
}

/// Travail confié à la boucle de l'interface : une requête seule ou une
/// partie d'un lot.
pub struct Job {
    pub session: Arc<Session>,
    pub items: Vec<BatchItem>,
    pub variables: Value,
    pub halt: bool,
    reply: mpsc::Sender<(Vec<Reply>, Value)>,
}

impl Job {
    pub fn answer(self, replies: Vec<Reply>, variables: Value) {
        let _ = self.reply.send((replies, variables));
    }
}

struct Shared {
    stop: AtomicBool,
    sessions: Mutex<Vec<Arc<Session>>>,
    jobs: Mutex<VecDeque<Job>>,
    ctx: Option<eframe::egui::Context>,
    ready: AtomicBool,
    frame: AtomicU64,
    salt: String,
    secret: String,
    auth_required: bool,
    debug: AtomicBool,
    /// `AlertsEnabled`, lu au moment de chaque alerte.
    alerts_enabled: AtomicBool,
    /// Alertes en attente pour la zone de notification.
    alerts: Mutex<Vec<Alert>>,
    next_id: AtomicU64,
}

/// Bulle de la zone de notification (`SendTrayNotification`).
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub warning: bool,
    pub title: String,
    pub body: String,
}

/// Textes de `fr-FR.ini` d'obs-websocket.
fn push_alert(shared: &Shared, warning: bool, title: &str, body: &str, remote: &str) {
    if !shared.alerts_enabled.load(Ordering::Relaxed) {
        return;
    }
    let alert = Alert { warning, title: title.into(), body: body.replace("%1", remote) };
    shared.alerts.lock().unwrap_or_else(|e| e.into_inner()).push(alert);
    if let Some(ctx) = &shared.ctx {
        ctx.request_repaint();
    }
}

pub struct Server {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Écoute double pile IPv6 + IPv4 comme `listen(port)` d'ASIO, ou IPv4
/// seul.
fn bind(port: u16, ipv4_only: bool) -> std::io::Result<TcpListener> {
    use socket2::{Domain, Protocol, SockAddr, Socket, Type};
    let v4 = || -> std::io::Result<TcpListener> {
        let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        s.bind(&SockAddr::from(std::net::SocketAddr::from(([0, 0, 0, 0], port))))?;
        s.listen(128)?;
        Ok(s.into())
    };
    if ipv4_only {
        wslog!("[WebSocketServer::Start] Locked to IPv4 bindings");
        return v4();
    }
    wslog!("[WebSocketServer::Start] Not locked to IPv4 bindings");
    let s = match Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP)) {
        Ok(s) => s,
        Err(_) => {
            wslog!("[WebSocketServer::Start] IPv6 address family not supported, binding only to IPv4");
            return v4();
        }
    };
    s.set_only_v6(false)?;
    s.bind(&SockAddr::from(std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port))))?;
    s.listen(128)?;
    Ok(s.into())
}

impl Server {
    /// `WebSocketServer::Start`
    pub fn start(cfg: &Config, ctx: Option<eframe::egui::Context>) -> Result<Self, String> {
        let salt = generate_salt();
        let secret = generate_secret(&cfg.server_password, &salt);
        let listener = match bind(cfg.server_port, cfg.ipv4_only) {
            Ok(l) => l,
            Err(e) => {
                wslog!("[WebSocketServer::Start] Listen failed: {e}");
                return Err(e.to_string());
            }
        };
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            sessions: Mutex::new(Vec::new()),
            jobs: Mutex::new(VecDeque::new()),
            ctx,
            ready: AtomicBool::new(false),
            frame: AtomicU64::new(0),
            salt,
            secret,
            auth_required: cfg.auth_required,
            debug: AtomicBool::new(cfg.debug),
            alerts_enabled: AtomicBool::new(cfg.alerts_enabled),
            alerts: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
        });
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("obs-websocket".into())
            .spawn(move || accept_loop(listener, sh))
            .map_err(|e| e.to_string())?;
        wslog!(
            "[WebSocketServer::Start] Server started successfully on port {}. Possible connect address: {}",
            cfg.server_port,
            local_address()
        );
        Ok(Self { shared, thread: Some(thread) })
    }

    /// `WebSocketServer::Stop` : chaque client reçoit « Server stopping. ».
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // Les requêtes en attente sont abandonnées.
        self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner()).clear();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
            wslog!("[WebSocketServer::Stop] Server stopped successfully");
        }
    }

    /// Requêtes à traiter dans cette image.
    pub fn take_jobs(&self) -> Vec<Job> {
        self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect()
    }

    /// Une image de l'interface est passée (attente des lots « par image »).
    pub fn tick_frame(&self) {
        self.shared.frame.fetch_add(1, Ordering::SeqCst);
    }

    /// `_obsReady`
    pub fn set_ready(&self, ready: bool) {
        self.shared.ready.store(ready, Ordering::SeqCst);
    }

    /// `BroadcastEvent` : aux sessions identifiées abonnées à `intent`.
    pub fn broadcast(&self, intent: u64, event_type: &str, data: Option<Value>) {
        if !self.shared.ready.load(Ordering::SeqCst) {
            return;
        }
        let mut d = json!({"eventType": event_type, "eventIntent": intent});
        if let Some(v) = data.filter(Value::is_object) {
            d["eventData"] = v;
        }
        let msg = json!({"op": 5, "d": d});
        for s in self.shared.sessions.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            if s.identified.load(Ordering::SeqCst) && s.subscriptions.load(Ordering::SeqCst) & intent != 0 {
                s.events.lock().unwrap_or_else(|e| e.into_inner()).push(msg.clone());
            }
        }
    }

    /// Au moins une session abonnée à `intent` (événements coûteux).
    pub fn set_alerts(&self, on: bool) {
        self.shared.alerts_enabled.store(on, Ordering::Relaxed);
    }

    /// Alertes à montrer dans la zone de notification.
    pub fn take_alerts(&self) -> Vec<Alert> {
        std::mem::take(&mut *self.shared.alerts.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Journaux de débogage (réglage de la session, non enregistré).
    pub fn set_debug(&self, on: bool) {
        self.shared.debug.store(on, Ordering::Relaxed);
    }

    pub fn wants(&self, intent: u64) -> bool {
        self.shared
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|s| s.identified.load(Ordering::SeqCst) && s.subscriptions.load(Ordering::SeqCst) & intent != 0)
    }

    pub fn sessions(&self) -> Vec<SessionInfo> {
        self.shared
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|s| SessionInfo {
                id: s.id,
                remote: s.remote.clone(),
                connected_at: s.connected_at,
                incoming: s.incoming.load(Ordering::SeqCst),
                outgoing: s.outgoing.load(Ordering::SeqCst),
                identified: s.identified.load(Ordering::SeqCst),
            })
            .collect()
    }

    /// `InvalidateSession`
    pub fn kick(&self, id: u64) {
        wslog!("[WebSocketServer::InvalidateSession] Invalidating a session.");
        for s in self.shared.sessions.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            if s.id == id {
                s.kick.store(true, Ordering::SeqCst);
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    let mut conns: Vec<JoinHandle<()>> = Vec::new();
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, addr)) => {
                let sh = shared.clone();
                let remote = addr.to_string();
                if let Ok(t) = std::thread::Builder::new().name("obs-websocket-session".into()).spawn(move || {
                    connection(stream, remote, sh);
                }) {
                    conns.push(t);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
        conns.retain(|t| !t.is_finished());
    }
    for t in conns {
        let _ = t.join();
    }
}

type Ws = tungstenite::WebSocket<TcpStream>;

/// Sous-protocole choisi (`onValidate`) : le premier connu de la liste.
fn pick_subprotocol(req: &tungstenite::handshake::server::Request) -> Option<&'static str> {
    req.headers()
        .get_all("Sec-WebSocket-Protocol")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .find_map(|p| match p {
            "obswebsocket.json" => Some("obswebsocket.json"),
            "obswebsocket.msgpack" => Some("obswebsocket.msgpack"),
            _ => None,
        })
}

fn encode(msgpack: bool, v: &Value) -> tungstenite::Message {
    if msgpack {
        tungstenite::Message::binary(rmp_serde::to_vec_named(v).unwrap_or_default())
    } else {
        tungstenite::Message::text(v.to_string())
    }
}

fn send(ws: &mut Ws, session: &Session, v: &Value) {
    if let Err(e) = ws.send(encode(session.msgpack, v)) {
        log::warn!("[obs-websocket] [WebSocketServer::onMessage] Sending message to client failed: {e}");
    }
    session.outgoing.fetch_add(1, Ordering::SeqCst);
}

fn connection(stream: TcpStream, remote: String, shared: Arc<Shared>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut chosen: Option<&'static str> = None;
    let callback = |req: &tungstenite::handshake::server::Request,
                    mut resp: tungstenite::handshake::server::Response| {
        chosen = pick_subprotocol(req);
        if let Some(p) = chosen
            && let Ok(v) = p.parse()
        {
            resp.headers_mut().insert("Sec-WebSocket-Protocol", v);
        }
        Ok(resp)
    };
    let Ok(mut ws) = tungstenite::accept_hdr(stream, callback) else { return };
    let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(15)));
    let session = Arc::new(Session {
        id: shared.next_id.fetch_add(1, Ordering::SeqCst),
        remote,
        connected_at: now_secs(),
        incoming: AtomicU64::new(0),
        outgoing: AtomicU64::new(0),
        identified: AtomicBool::new(false),
        subscriptions: AtomicU64::new(sub::ALL),
        rpc: AtomicU8::new(RPC_VERSION),
        msgpack: chosen == Some("obswebsocket.msgpack"),
        auth_required: shared.auth_required,
        challenge: if shared.auth_required { generate_salt() } else { String::new() },
        events: Mutex::new(Vec::new()),
        kick: AtomicBool::new(false),
    });
    shared.sessions.lock().unwrap_or_else(|e| e.into_inner()).push(session.clone());
    // `onOpen` : message Hello.
    let mut hello = json!({
        "obsStudioVersion": crate::doc::libobs_version(),
        "obsWebSocketVersion": VERSION,
        "rpcVersion": RPC_VERSION,
    });
    if session.auth_required {
        hello["authentication"] = json!({"challenge": session.challenge, "salt": shared.salt});
    }
    wslog!("[WebSocketServer::onOpen] New WebSocket client has connected from {}", session.remote);
    let hello = json!({"op": 0, "d": hello});
    if shared.debug.load(Ordering::Relaxed) {
        wslog!("[debug] [WebSocketServer::onOpen] Sending Op 0 (Hello) message:\n{}", pretty(&hello));
    }
    send(&mut ws, &session, &hello);

    let (code, reason, by_server) = session_loop(&mut ws, &session, &shared);
    if by_server {
        let _ = ws.close(Some(tungstenite::protocol::CloseFrame { code: code.into(), reason: reason.clone().into() }));
        // La réponse du client termine la fermeture.
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(1) {
            match ws.read() {
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                {
                    let _ = ws.flush();
                }
                Err(_) => break,
                Ok(_) => {}
            }
        }
    }
    shared.sessions.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| s.id != session.id);
    wslog!(
        "[WebSocketServer::onClose] WebSocket client `{}` has disconnected with code `{}` and reason: {}",
        session.remote,
        code,
        reason
    );
    // Identifié, et pas fermé par l'arrêt du serveur.
    if session.identified.load(Ordering::SeqCst) && code != close::GOING_AWAY {
        push_alert(&shared, false, "Client WebSocket déconnecté", "Client %1 déconnecté.", &session.remote);
    }
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// Lit et traite les messages jusqu'à la fin de la session ; rend le code
/// et la raison de fermeture locales de websocketpp, et vrai si c'est le
/// serveur qui ferme.
fn session_loop(ws: &mut Ws, session: &Arc<Session>, shared: &Arc<Shared>) -> (u16, String, bool) {
    loop {
        if shared.stop.load(Ordering::SeqCst) {
            return (close::GOING_AWAY, "Server stopping.".into(), true);
        }
        if session.kick.load(Ordering::SeqCst) {
            return (close::SESSION_INVALIDATED, "Your session has been invalidated.".into(), true);
        }
        let events: Vec<Value> = std::mem::take(&mut *session.events.lock().unwrap_or_else(|e| e.into_inner()));
        for e in &events {
            send(ws, session, e);
        }
        let msg = match ws.read() {
            Ok(m) => m,
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
            {
                continue;
            }
            // Connexion perdue sans trame de fermeture : `abnormal_close`.
            Err(_) => return (1006, String::new(), false),
        };
        let (binary, payload) = match msg {
            tungstenite::Message::Text(t) => (false, t.as_bytes().to_vec()),
            tungstenite::Message::Binary(b) => (true, b.to_vec()),
            // `send_close_ack` : le code du client est renvoyé ; sans code,
            // `normal`.
            tungstenite::Message::Close(f) => {
                let _ = ws.flush();
                return match f {
                    Some(f) => (f.code.into(), f.reason.to_string(), false),
                    None => (1000, String::new(), false),
                };
            }
            _ => continue,
        };
        session.incoming.fetch_add(1, Ordering::SeqCst);
        let incoming = if session.msgpack {
            if !binary {
                return (
                    close::MESSAGE_DECODE_ERROR,
                    "Your session encoding is set to MsgPack, but a text message was received.".into(),
                    true,
                );
            }
            match rmp_serde::from_slice::<Value>(&payload) {
                Ok(v) => v,
                Err(e) => return (close::MESSAGE_DECODE_ERROR, format!("Unable to decode MsgPack: {e}"), true),
            }
        } else {
            if binary {
                return (
                    close::MESSAGE_DECODE_ERROR,
                    "Your session encoding is set to Json, but a binary message was received.".into(),
                    true,
                );
            }
            match serde_json::from_slice::<Value>(&payload) {
                Ok(v) => v,
                Err(e) => return (close::MESSAGE_DECODE_ERROR, format!("Unable to decode Json: {e}"), true),
            }
        };
        if shared.debug.load(Ordering::Relaxed) {
            wslog!("[debug] [WebSocketServer::onMessage] Incoming message (decoded):\n{}", pretty(&incoming));
        }
        match on_message(session, shared, incoming) {
            Outcome::Close(code, reason) => return (code, reason, true),
            Outcome::Reply(v) => {
                // Événements émis pendant la requête : avant la réponse.
                let events: Vec<Value> = std::mem::take(&mut *session.events.lock().unwrap_or_else(|e| e.into_inner()));
                for e in &events {
                    send(ws, session, e);
                }
                send(ws, session, &v);
                if shared.debug.load(Ordering::Relaxed) {
                    wslog!("[debug] [WebSocketServer::onMessage] Outgoing message:\n{}", pretty(&v));
                }
            }
        }
    }
}

enum Outcome {
    Close(u16, String),
    Reply(Value),
}

fn fail(code: u16, reason: &str) -> Outcome {
    Outcome::Close(code, reason.to_owned())
}

/// `onMessage` puis `ProcessMessage`.
fn on_message(session: &Arc<Session>, shared: &Arc<Shared>, msg: Value) -> Outcome {
    let Some(obj) = msg.as_object() else {
        return fail(close::MESSAGE_DECODE_ERROR, "You sent a non-object payload.");
    };
    if !session.identified.load(Ordering::SeqCst) && obj.contains_key("request-type") {
        log::warn!(
            "[obs-websocket] [WebSocketServer::onMessage] Client {} appears to be running a pre-5.0.0 protocol.",
            session.remote
        );
        return fail(
            close::UNSUPPORTED_RPC_VERSION,
            "You appear to be attempting to connect with the pre-5.0.0 plugin protocol. Check to make sure your client is updated.",
        );
    }
    let Some(op) = obj.get("op") else {
        return fail(close::UNKNOWN_OP_CODE, "Your request is missing an `op`.");
    };
    let Some(op) = op.as_f64() else {
        return fail(close::UNKNOWN_OP_CODE, "Your `op` is not a number.");
    };
    // `WebSocketOpCode` tient sur un octet.
    let op = op as i64 as u8;
    let d = obj.get("d").cloned().unwrap_or(Value::Null);
    let Some(data) = d.as_object() else {
        return if d.is_null() {
            fail(close::MISSING_DATA_FIELD, "Your payload is missing data (`d`).")
        } else {
            fail(close::INVALID_DATA_FIELD_TYPE, "Your payload's data (`d`) is not an object.")
        };
    };
    let identified = session.identified.load(Ordering::SeqCst);
    if !identified && op != 1 {
        return fail(close::NOT_IDENTIFIED, "You attempted to send a non-Identify message while not identified.");
    }
    match op {
        1 => {
            if identified {
                return fail(close::ALREADY_IDENTIFIED, "You are already Identified with the obs-websocket server.");
            }
            if session.auth_required {
                let Some(auth) = data.get("authentication") else {
                    return fail(
                        close::AUTHENTICATION_FAILED,
                        "Your payload's data is missing an `authentication` string, however authentication is required.",
                    );
                };
                let Some(auth) = auth.as_str() else {
                    return fail(close::AUTHENTICATION_FAILED, "Your `authentication` field is not a string.");
                };
                if !check_authentication(&shared.secret, &session.challenge, auth) {
                    push_alert(
                        shared,
                        true,
                        "Échec de l'authentification WebSocket",
                        "Échec d'authentification du client %1.",
                        &session.remote,
                    );
                    return fail(close::AUTHENTICATION_FAILED, "Authentication failed.");
                }
            }
            let Some(rpc) = data.get("rpcVersion") else {
                return fail(close::MISSING_DATA_FIELD, "Your payload's data is missing an `rpcVersion`.");
            };
            let Some(rpc) = rpc.as_u64() else {
                return fail(close::INVALID_DATA_FIELD_TYPE, "Your `rpcVersion` is not an unsigned number.");
            };
            if rpc as u8 != RPC_VERSION {
                return fail(
                    close::UNSUPPORTED_RPC_VERSION,
                    "Your requested RPC version is not supported by this server.",
                );
            }
            session.rpc.store(rpc as u8, Ordering::SeqCst);
            if let Some(o) = set_session_parameters(session, data) {
                return o;
            }
            session.identified.store(true, Ordering::SeqCst);
            push_alert(shared, false, "Nouvelle connexion WebSocket", "Client %1 identifié.", &session.remote);
            Outcome::Reply(json!({"op": 2, "d": {"negotiatedRpcVersion": session.rpc.load(Ordering::SeqCst)}}))
        }
        3 => {
            if let Some(o) = set_session_parameters(session, data) {
                return o;
            }
            Outcome::Reply(json!({"op": 2, "d": {"negotiatedRpcVersion": session.rpc.load(Ordering::SeqCst)}}))
        }
        6 => {
            let Some(id) = data.get("requestId") else {
                return fail(close::MISSING_DATA_FIELD, "Your payload data is missing a `requestId`.");
            };
            let Some(kind) = data.get("requestType") else {
                return fail(close::MISSING_DATA_FIELD, "Your payload's data is missing an `requestType`.");
            };
            let Some(kind) = kind.as_str() else {
                return fail(close::INVALID_DATA_FIELD_TYPE, "Your `requestType` is not a string.");
            };
            let reply = if shared.ready.load(Ordering::SeqCst) {
                let req = Request::new(kind, data.get("requestData").cloned().unwrap_or(Value::Null), exec::NONE);
                let item = BatchItem { request: req, input_vars: Value::Null, output_vars: Value::Null };
                let mut vars = Value::Null;
                dispatch(shared, session, vec![item], &mut vars, false).pop().unwrap_or_else(not_ready)
            } else {
                not_ready()
            };
            let mut d = json!({"requestType": kind, "requestId": id.clone()});
            d["requestStatus"] = request_status(&reply);
            if let Some(v) = reply.data.filter(Value::is_object) {
                d["responseData"] = v;
            }
            Outcome::Reply(json!({"op": 7, "d": d}))
        }
        8 => batch(session, shared, data),
        _ => Outcome::Close(close::UNKNOWN_OP_CODE, format!("Unknown OpCode: {op}")),
    }
}

fn not_ready() -> Reply {
    Reply::err(status::NOT_READY, "OBS is not ready to perform the request.")
}

fn request_status(r: &Reply) -> Value {
    let mut s = json!({"result": r.success(), "code": r.code});
    if !r.comment.is_empty() {
        s["comment"] = r.comment.clone().into();
    }
    s
}

/// `SetSessionParameters`
fn set_session_parameters(session: &Session, data: &Map<String, Value>) -> Option<Outcome> {
    if let Some(v) = data.get("eventSubscriptions") {
        let Some(v) = v.as_u64() else {
            return Some(fail(close::INVALID_DATA_FIELD_TYPE, "Your `eventSubscriptions` is not an unsigned number."));
        };
        session.subscriptions.store(v, Ordering::SeqCst);
    }
    None
}

/// Confie des requêtes à l'interface et attend leurs résultats.
fn dispatch(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    items: Vec<BatchItem>,
    variables: &mut Value,
    halt: bool,
) -> Vec<Reply> {
    let (tx, rx) = mpsc::channel();
    let job = Job { session: session.clone(), items, variables: std::mem::take(variables), halt, reply: tx };
    shared.jobs.lock().unwrap_or_else(|e| e.into_inner()).push_back(job);
    if let Some(ctx) = &shared.ctx {
        ctx.request_repaint();
    }
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((replies, vars)) => {
                *variables = vars;
                return replies;
            }
            Err(mpsc::RecvTimeoutError::Timeout) if !shared.stop.load(Ordering::SeqCst) => {
                if let Some(ctx) = &shared.ctx {
                    ctx.request_repaint();
                }
            }
            Err(_) => return Vec::new(),
        }
    }
}

/// Attend `n` images de l'interface.
fn wait_frames(shared: &Arc<Shared>, n: u64) {
    let target = shared.frame.load(Ordering::SeqCst) + n;
    while shared.frame.load(Ordering::SeqCst) < target && !shared.stop.load(Ordering::SeqCst) {
        if let Some(ctx) = &shared.ctx {
            ctx.request_repaint();
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// Opcode 8 : `RequestBatch`.
fn batch(session: &Arc<Session>, shared: &Arc<Shared>, data: &Map<String, Value>) -> Outcome {
    let Some(id) = data.get("requestId") else {
        return fail(close::MISSING_DATA_FIELD, "Your payload data is missing a `requestId`.");
    };
    let mut kind = exec::SERIAL_REALTIME;
    if let Some(v) = data.get("executionType").filter(|v| !v.is_null()) {
        let Some(v) = v.as_u64() else {
            return fail(close::INVALID_DATA_FIELD_TYPE, "Your `executionType` is not a number.");
        };
        let v = v as u8 as i8;
        if !(exec::SERIAL_REALTIME..=exec::PARALLEL).contains(&v) {
            return fail(close::INVALID_DATA_FIELD_VALUE, "Your `executionType` has an invalid value.");
        }
        kind = v;
    }
    let mut variables = data.get("variables").cloned().unwrap_or(Value::Null);
    if !variables.is_null() && kind == exec::PARALLEL {
        return fail(close::UNSUPPORTED_FEATURE, "Variables are not supported in Parallel mode.");
    }
    let mut halt = false;
    if let Some(v) = data.get("haltOnFailure").filter(|v| !v.is_null()) {
        let Some(v) = v.as_bool() else {
            return fail(close::INVALID_DATA_FIELD_TYPE, "Your `haltOnFailure` is not a boolean.");
        };
        halt = v;
    }
    let Some(requests) = data.get("requests") else {
        return fail(close::MISSING_DATA_FIELD, "Your payload data is missing a `requests`.");
    };
    let Some(requests) = requests.as_array() else {
        return fail(close::INVALID_DATA_FIELD_TYPE, "Your `requests` is not an array.");
    };
    let mut requests: Vec<Value> = requests.clone();
    let mut results = Vec::new();
    if shared.ready.load(Ordering::SeqCst) {
        let items: Vec<BatchItem> = requests
            .iter_mut()
            .map(|r| {
                if !r.is_object() {
                    *r = json!({});
                }
                if !r["requestType"].is_string() {
                    r["requestType"] = "".into();
                }
                BatchItem {
                    request: Request::new(r["requestType"].as_str().unwrap_or(""), r["requestData"].clone(), kind),
                    input_vars: r["inputVariables"].clone(),
                    output_vars: r["outputVariables"].clone(),
                }
            })
            .collect();
        let mut pos = 0;
        while pos < items.len() {
            if kind == exec::SERIAL_REALTIME && items[pos].request.kind == "Sleep" {
                // L'attente se fait ici, pas dans l'interface.
                let mut one = vec![items[pos].clone()];
                let r = run_items(&mut one, &mut variables, halt, sleep_request);
                pos += 1;
                let failed = r.iter().any(|r| !r.success());
                results.extend(r);
                if halt && failed {
                    break;
                }
                continue;
            }
            let end = if kind == exec::SERIAL_REALTIME {
                items[pos..].iter().position(|i| i.request.kind == "Sleep").map_or(items.len(), |n| pos + n)
            } else {
                items.len()
            };
            let r = dispatch(shared, session, items[pos..end].to_vec(), &mut variables, halt);
            if r.is_empty() {
                break;
            }
            pos += r.len();
            let failed = halt && r.last().is_some_and(|r| !r.success());
            let sleep = r.last().map_or(0, |r| r.sleep_frames);
            results.extend(r);
            if failed {
                break;
            }
            // `Sleep` d'un lot « par image » : la suite attend ces images.
            if sleep > 0 {
                wait_frames(shared, sleep);
            }
        }
    } else if halt {
        results.push(not_ready());
    } else {
        results.extend(requests.iter().map(|_| not_ready()));
    }
    let results: Vec<Value> = results
        .iter()
        .zip(requests.iter())
        .map(|(r, req)| {
            let mut v = json!({"requestType": req["requestType"].clone()});
            if let Some(id) = req.get("requestId").filter(|v| !v.is_null()) {
                v["requestId"] = id.clone();
            }
            v["requestStatus"] = request_status(r);
            if let Some(d) = r.data.clone().filter(Value::is_object) {
                v["responseData"] = d;
            }
            v
        })
        .collect();
    Outcome::Reply(json!({"op": 9, "d": {"requestId": id.clone(), "results": results}}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentification_d_obs_websocket() {
        // Mot de passe, sel et défi de l'exemple du protocole ; valeurs
        // attendues calculées à part (hashlib et base64 de Python).
        let secret = generate_secret("supersecretpassword", "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=");
        assert_eq!(secret, "H1IfVz1pSREUQzbFTVnX/Tyb+gMhMik5x7yUBCY0PTs=");
        let challenge = "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=";
        assert!(check_authentication(&secret, challenge, "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4="));
        assert!(!check_authentication(&secret, challenge, "faux"));
        assert_eq!(generate_salt().len(), 44);
        let p = generate_password(16);
        assert_eq!(p.len(), 16);
        assert!(p.chars().all(|c| c.is_ascii_alphanumeric()));
    }

    #[test]
    fn controles_des_champs() {
        let r = Request::new("X", json!({"a": 3, "s": "", "b": true}), exec::NONE);
        assert_eq!(
            r.number("a", 0.0, 2.0).unwrap_err().comment,
            "The field value of `a` is above the maximum of `2.000000`"
        );
        assert_eq!(r.number("z", 0.0, 2.0).unwrap_err().comment, "Your request is missing the `z` field.");
        assert_eq!(r.string("s").unwrap_err().code, status::REQUEST_FIELD_EMPTY);
        assert_eq!(r.string("a").unwrap_err().comment, "The field value of `a` must be a string.");
        assert!(r.boolean("b").unwrap());
        let none = Request::new("X", Value::Null, exec::NONE);
        assert_eq!(none.string("a").unwrap_err().code, status::MISSING_REQUEST_DATA);
        assert_eq!(sleep_request(&none).code, status::UNSUPPORTED_REQUEST_BATCH_EXECUTION_TYPE);
    }

    #[test]
    fn variables_d_un_lot() {
        let mut vars = json!({"scene": "B"});
        let mut items = vec![
            BatchItem {
                request: Request::new("Get", Value::Null, exec::SERIAL_REALTIME),
                input_vars: json!({"sceneName": "scene"}),
                output_vars: json!({"out": "value"}),
            },
            BatchItem {
                request: Request::new("Fail", Value::Null, exec::SERIAL_REALTIME),
                input_vars: Value::Null,
                output_vars: Value::Null,
            },
            BatchItem {
                request: Request::new("Never", Value::Null, exec::SERIAL_REALTIME),
                input_vars: Value::Null,
                output_vars: Value::Null,
            },
        ];
        let r = run_items(&mut items, &mut vars, true, |req| match req.kind.as_str() {
            "Get" => Reply::data(json!({"value": req.data["sceneName"].clone()})),
            _ => Reply::code(status::GENERIC_ERROR),
        });
        assert_eq!(r.len(), 2);
        assert_eq!(vars["out"], "B");
        assert!(items[0].request.has_data);
    }

    #[test]
    fn reglages_comme_obs() {
        let dir = std::env::temp_dir().join(format!("obs-rs-ws-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Premier chargement : mot de passe créé et fichier écrit.
        let c = Config::load(&dir, &[]);
        assert!(!c.first_load && !c.server_enabled && c.auth_required);
        assert_eq!((c.server_port, c.server_password.len()), (4455, 16));
        let v = read_json(&config_path(&dir)).unwrap();
        assert_eq!(v["first_load"], false);
        assert_eq!(v["server_password"], c.server_password.as_str());
        // Options de démarrage : appliquées, pas enregistrées.
        let args: Vec<String> =
            ["x", "--websocket_port", "4466", "--websocket_password=abc"].iter().map(|s| s.to_string()).collect();
        let o = Config::load(&dir, &args);
        assert_eq!((o.server_port, o.server_password.as_str()), (4466, "abc"));
        o.save(&dir);
        let v = read_json(&config_path(&dir)).unwrap();
        assert_eq!(v["server_port"], 4455);
        assert_eq!(v["server_password"], c.server_password.as_str());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
