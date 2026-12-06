//! Moteur des sources « Navigateur » (`obs-browser`) : la `libcef.dll`
//! installée avec OBS (CEF 127, Chromium 127.0.6533.120), chargée telle
//! quelle et pilotée par son API C, avec `obs-browser-page.exe` d'OBS pour
//! les processus enfants (rendu, GPU ; c'est lui qui ajoute
//! `window.obsstudio` aux pages).
//!
//! Comme `obs-browser` sous Windows : un fil gestionnaire appelle
//! `CefInitialize` puis `CefRunMessageLoop` (`BrowserManagerThread`) ;
//! chaque action sur un navigateur est une tâche postée sur son fil UI
//! (`QueueCEFTask`). Rendu hors écran sans texture partagée : `OnPaint`
//! donne une image BGRA prémultipliée, recopiée dans une [`Frame`].
//!
//! Règles de l'API C : un objet passé en argument transfère une
//! référence (le receveur la rend), un objet rendu par une fonction en
//! donne une ; la taille en tête de chaque structure dit à CEF quels
//! membres existent.

use std::ffi::{c_char, c_int, c_void};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::screen::{Frame, Pixels, lock};

type P = *mut c_void;
type Unused = Option<unsafe extern "system" fn()>;

/// `cef_api_hash(0)` des en-têtes de CEF 127.0.0+g2b7d20b (Windows) : les
/// structures ci-dessous en suivent la disposition.
const API_HASH_PLATFORM: &str = "2e66390b5f0fa21ab4667b503e76164037cd674e";

// ---------------------------------------------------------------------
// Chaînes (`cef_string_utf16_t`)

#[repr(C)]
struct CefString {
    str_: *mut u16,
    length: usize,
    dtor: Option<unsafe extern "C" fn(*mut u16)>,
}

impl Default for CefString {
    fn default() -> Self {
        Self { str_: std::ptr::null_mut(), length: 0, dtor: None }
    }
}

/// Texte UTF-16 gardé en vie le temps d'un appel.
struct WStr(Vec<u16>);

impl WStr {
    fn new(s: &str) -> Self {
        Self(s.encode_utf16().collect())
    }
    /// Vue sans destructeur : CEF copie la chaîne.
    fn cs(&self) -> CefString {
        CefString { str_: self.0.as_ptr().cast_mut(), length: self.0.len(), dtor: None }
    }
}

unsafe fn read_cs(s: *const CefString) -> String {
    if s.is_null() {
        return String::new();
    }
    let s = unsafe { &*s };
    if s.str_.is_null() || s.length == 0 {
        return String::new();
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(s.str_, s.length) })
}

/// Lit puis libère une `cef_string_userfree_t`.
unsafe fn take_cs(s: *mut CefString) -> String {
    if s.is_null() {
        return String::new();
    }
    let out = unsafe { read_cs(s) };
    if let Some(api) = api() {
        unsafe { (api.userfree_free)(s) };
    }
    out
}

// ---------------------------------------------------------------------
// Structures de `cef_types*.h`

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

#[repr(C)]
struct MainArgs {
    instance: P,
}

#[repr(C)]
#[derive(Default)]
struct Settings {
    size: usize,
    no_sandbox: c_int,
    browser_subprocess_path: CefString,
    framework_dir_path: CefString,
    main_bundle_path: CefString,
    chrome_runtime: c_int,
    multi_threaded_message_loop: c_int,
    external_message_pump: c_int,
    windowless_rendering_enabled: c_int,
    command_line_args_disabled: c_int,
    cache_path: CefString,
    root_cache_path: CefString,
    persist_session_cookies: c_int,
    persist_user_preferences: c_int,
    user_agent: CefString,
    user_agent_product: CefString,
    locale: CefString,
    log_file: CefString,
    log_severity: c_int,
    log_items: c_int,
    javascript_flags: CefString,
    resources_dir_path: CefString,
    locales_dir_path: CefString,
    pack_loading_disabled: c_int,
    remote_debugging_port: c_int,
    uncaught_exception_stack_size: c_int,
    background_color: u32,
    accept_language_list: CefString,
    cookieable_schemes_list: CefString,
    cookieable_schemes_exclude_defaults: c_int,
    chrome_policy_id: CefString,
    chrome_app_icon_id: c_int,
}

#[repr(C)]
struct WindowInfo {
    ex_style: u32,
    window_name: CefString,
    style: u32,
    bounds: Rect,
    parent_window: P,
    menu: P,
    windowless_rendering_enabled: c_int,
    shared_texture_enabled: c_int,
    external_begin_frame_enabled: c_int,
    window: P,
    runtime_style: c_int,
}

#[repr(C)]
#[derive(Default)]
struct BrowserSettings {
    size: usize,
    windowless_frame_rate: c_int,
    standard_font_family: CefString,
    fixed_font_family: CefString,
    serif_font_family: CefString,
    sans_serif_font_family: CefString,
    cursive_font_family: CefString,
    fantasy_font_family: CefString,
    default_font_size: c_int,
    default_fixed_font_size: c_int,
    minimum_font_size: c_int,
    minimum_logical_font_size: c_int,
    default_encoding: CefString,
    /// `remote_fonts` … `webgl` (`cef_state_t`).
    states: [c_int; 12],
    background_color: u32,
    chrome_status_bubble: c_int,
    chrome_zoom_bubble: c_int,
}

#[repr(C)]
struct MouseEvent {
    x: c_int,
    y: c_int,
    modifiers: u32,
}

#[repr(C)]
#[derive(Default)]
struct KeyEvent {
    kind: c_int,
    modifiers: u32,
    windows_key_code: c_int,
    native_key_code: c_int,
    is_system_key: c_int,
    character: u16,
    unmodified_character: u16,
    focus_on_editable_field: c_int,
}

#[repr(C)]
struct AudioParameters {
    channel_layout: c_int,
    sample_rate: c_int,
    frames_per_buffer: c_int,
}

#[repr(C)]
#[derive(Default)]
struct UrlParts {
    spec: CefString,
    scheme: CefString,
    username: CefString,
    password: CefString,
    host: CefString,
    port: CefString,
    origin: CefString,
    path: CefString,
    query: CefString,
    fragment: CefString,
}

const TID_UI: c_int = 0;
const PID_RENDERER: c_int = 1;
const PET_VIEW: c_int = 0;
const LOGSEVERITY_ERROR: c_int = 5;
const LOGSEVERITY_FATAL: c_int = 6;
const KEYEVENT_RAWKEYDOWN: c_int = 0;
const KEYEVENT_KEYUP: c_int = 2;
const KEYEVENT_CHAR: c_int = 3;
const VTYPE_INT: c_int = 3;
const VTYPE_STRING: c_int = 5;
const UU_SPACES: c_int = 1 << 1;
const UU_URL_SPECIAL_CHARS_EXCEPT_PATH_SEPARATORS: c_int = 1 << 3;
const CEF_SCHEME_OPTION_STANDARD: c_int = 1;
const CEF_SCHEME_OPTION_CORS_ENABLED: c_int = 1 << 4;

// ---------------------------------------------------------------------
// Fonctions exportées par libcef.dll

struct Api {
    api_hash: unsafe extern "C" fn(c_int) -> *const c_char,
    version_info: unsafe extern "C" fn(c_int) -> c_int,
    initialize: unsafe extern "C" fn(*const MainArgs, *const Settings, P, P) -> c_int,
    run_message_loop: unsafe extern "C" fn(),
    quit_message_loop: unsafe extern "C" fn(),
    shutdown: unsafe extern "C" fn(),
    get_exit_code: unsafe extern "C" fn() -> c_int,
    post_task: unsafe extern "C" fn(c_int, P) -> c_int,
    create_browser_sync:
        unsafe extern "C" fn(*const WindowInfo, P, *const CefString, *const BrowserSettings, P, P) -> P,
    process_message_create: unsafe extern "C" fn(*const CefString) -> P,
    register_scheme_handler_factory: unsafe extern "C" fn(*const CefString, *const CefString, P) -> c_int,
    clear_scheme_handler_factories: unsafe extern "C" fn() -> c_int,
    userfree_free: unsafe extern "C" fn(*mut CefString),
    string_clear: unsafe extern "C" fn(*mut CefString),
    parse_url: unsafe extern "C" fn(*const CefString, *mut UrlParts) -> c_int,
    uridecode: unsafe extern "C" fn(*const CefString, c_int, c_int) -> *mut CefString,
    uriencode: unsafe extern "C" fn(*const CefString, c_int) -> *mut CefString,
    get_mime_type: unsafe extern "C" fn(*const CefString) -> *mut CefString,
    value_create: unsafe extern "C" fn() -> P,
    global_context: unsafe extern "C" fn() -> P,
}

unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get().and_then(Option::as_ref)
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: P, flags: u32) -> P;
    fn GetProcAddress(module: P, name: *const c_char) -> P;
    fn GetCurrentProcessId() -> u32;
}

const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;

// Le type de chaque symbole vient du champ de `Api`.
#[allow(clippy::missing_transmute_annotations)]
fn load(dll: &Path) -> Result<Api, String> {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = dll.as_os_str().encode_wide().chain(Some(0)).collect();
    let lib = unsafe { LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if lib.is_null() {
        return Err(format!("impossible de charger {}: {}", dll.display(), std::io::Error::last_os_error()));
    }
    macro_rules! sym {
        ($name:literal) => {{
            let p = unsafe { GetProcAddress(lib, concat!($name, "\0").as_ptr().cast()) };
            if p.is_null() {
                return Err(format!("{} absent de libcef.dll", $name));
            }
            unsafe { std::mem::transmute::<P, _>(p) }
        }};
    }
    let api = Api {
        api_hash: sym!("cef_api_hash"),
        version_info: sym!("cef_version_info"),
        initialize: sym!("cef_initialize"),
        run_message_loop: sym!("cef_run_message_loop"),
        quit_message_loop: sym!("cef_quit_message_loop"),
        shutdown: sym!("cef_shutdown"),
        get_exit_code: sym!("cef_get_exit_code"),
        post_task: sym!("cef_post_task"),
        create_browser_sync: sym!("cef_browser_host_create_browser_sync"),
        process_message_create: sym!("cef_process_message_create"),
        register_scheme_handler_factory: sym!("cef_register_scheme_handler_factory"),
        clear_scheme_handler_factories: sym!("cef_clear_scheme_handler_factories"),
        userfree_free: sym!("cef_string_userfree_utf16_free"),
        string_clear: sym!("cef_string_utf16_clear"),
        parse_url: sym!("cef_parse_url"),
        uridecode: sym!("cef_uridecode"),
        uriencode: sym!("cef_uriencode"),
        get_mime_type: sym!("cef_get_mime_type"),
        value_create: sym!("cef_value_create"),
        global_context: sym!("cef_request_context_get_global_context"),
    };
    let hash = unsafe { (api.api_hash)(0) };
    let hash = if hash.is_null() {
        String::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(hash) }.to_string_lossy().into_owned()
    };
    if hash != API_HASH_PLATFORM {
        return Err(format!("API de libcef.dll inattendue ({hash})"));
    }
    Ok(api)
}

// ---------------------------------------------------------------------
// Objets comptés de CEF (`cef_base_ref_counted_t`)

#[repr(C)]
#[derive(Default)]
struct Base {
    size: usize,
    add_ref: Option<unsafe extern "system" fn(P)>,
    release: Option<unsafe extern "system" fn(P) -> c_int>,
    has_one_ref: Option<unsafe extern "system" fn(P) -> c_int>,
    has_at_least_one_ref: Option<unsafe extern "system" fn(P) -> c_int>,
}

/// Un objet de ce programme donné à CEF : la structure C en tête, puis le
/// compteur et les données.
#[repr(C)]
struct Obj<C, D> {
    c: C,
    refs: AtomicUsize,
    d: D,
}

unsafe extern "system" fn obj_add_ref<C, D>(p: P) {
    unsafe { &*(p as *const Obj<C, D>) }.refs.fetch_add(1, Ordering::Relaxed);
}

unsafe extern "system" fn obj_release<C, D>(p: P) -> c_int {
    let o = p as *mut Obj<C, D>;
    if unsafe { &*o }.refs.fetch_sub(1, Ordering::AcqRel) == 1 {
        drop(unsafe { Box::from_raw(o) });
        1
    } else {
        0
    }
}

unsafe extern "system" fn obj_has_one_ref<C, D>(p: P) -> c_int {
    (unsafe { &*(p as *const Obj<C, D>) }.refs.load(Ordering::Acquire) == 1) as c_int
}

unsafe extern "system" fn obj_has_at_least_one_ref<C, D>(p: P) -> c_int {
    (unsafe { &*(p as *const Obj<C, D>) }.refs.load(Ordering::Acquire) >= 1) as c_int
}

/// Crée l'objet avec une référence (celle de l'appelant). `C` commence par
/// [`Base`].
fn new_obj<C, D>(c: C, d: D) -> Ref {
    let o = Box::into_raw(Box::new(Obj { c, refs: AtomicUsize::new(1), d }));
    let base = Base {
        size: std::mem::size_of::<C>(),
        add_ref: Some(obj_add_ref::<C, D>),
        release: Some(obj_release::<C, D>),
        has_one_ref: Some(obj_has_one_ref::<C, D>),
        has_at_least_one_ref: Some(obj_has_at_least_one_ref::<C, D>),
    };
    unsafe { std::ptr::write(o.cast::<Base>(), base) };
    Ref(o.cast())
}

unsafe fn data<'a, C, D>(p: P) -> &'a D {
    unsafe { &(*(p as *const Obj<C, D>)).d }
}

/// Une référence tenue sur un objet compté (rendue à la destruction).
struct Ref(P);

unsafe impl Send for Ref {}
unsafe impl Sync for Ref {}

impl Ref {
    /// Adopte la référence reçue (argument ou valeur rendue).
    fn adopt(p: P) -> Option<Self> {
        (!p.is_null()).then_some(Self(p))
    }
    fn ptr(&self) -> P {
        self.0
    }
    /// Une nouvelle référence, à transférer à CEF.
    fn give(&self) -> P {
        unsafe { add_ref(self.0) };
        self.0
    }
    /// Transfère cette référence-ci.
    fn into_raw(self) -> P {
        let p = self.0;
        std::mem::forget(self);
        p
    }
}

impl Clone for Ref {
    fn clone(&self) -> Self {
        Self(self.give())
    }
}

impl Drop for Ref {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

unsafe fn add_ref(p: P) {
    let f: unsafe extern "system" fn(P) = unsafe { std::mem::transmute(*(p as *const usize).add(1)) };
    unsafe { f(p) };
}

unsafe fn release(p: P) {
    if p.is_null() {
        return;
    }
    let f: unsafe extern "system" fn(P) -> c_int = unsafe { std::mem::transmute(*(p as *const usize).add(2)) };
    unsafe { f(p) };
}

/// Appelle le membre `idx` (0 = `base`) d'un objet de CEF.
macro_rules! vcall {
    ($obj:expr, $idx:expr, fn($($t:ty),*) $(-> $r:ty)? $(, $a:expr)*) => {{
        let o: P = $obj;
        #[allow(unused_unsafe)]
        let f = unsafe { *(o as *const usize).add(4 + $idx) };
        #[allow(unused_unsafe)]
        let f: unsafe extern "system" fn(P $(, $t)*) $(-> $r)? = unsafe { std::mem::transmute(f) };
        #[allow(unused_unsafe)]
        let r = unsafe { f(o $(, $a)*) };
        r
    }};
}

// Membres utilisés (index de `cef_*_capi.h`, 0 = `base`).
mod idx {
    pub const BROWSER_GET_HOST: usize = 2;
    pub const BROWSER_RELOAD_IGNORE_CACHE: usize = 9;
    pub const BROWSER_GET_MAIN_FRAME: usize = 15;
    pub const HOST_CLOSE_BROWSER: usize = 2;
    pub const HOST_SET_FOCUS: usize = 4;
    pub const HOST_WAS_RESIZED: usize = 32;
    pub const HOST_WAS_HIDDEN: usize = 33;
    pub const HOST_INVALIDATE: usize = 35;
    pub const HOST_SEND_KEY_EVENT: usize = 37;
    pub const HOST_SEND_MOUSE_CLICK: usize = 38;
    pub const HOST_SEND_MOUSE_MOVE: usize = 39;
    pub const HOST_SEND_MOUSE_WHEEL: usize = 40;
    pub const HOST_SET_WINDOWLESS_FRAME_RATE: usize = 45;
    pub const HOST_SET_AUDIO_MUTED: usize = 61;
    pub const FRAME_EXECUTE_JAVA_SCRIPT: usize = 14;
    pub const FRAME_IS_MAIN: usize = 15;
    pub const FRAME_GET_URL: usize = 20;
    pub const FRAME_SEND_PROCESS_MESSAGE: usize = 25;
    pub const MESSAGE_GET_NAME: usize = 4;
    pub const MESSAGE_GET_ARGUMENT_LIST: usize = 5;
    pub const LIST_GET_SIZE: usize = 8;
    pub const LIST_GET_TYPE: usize = 11;
    pub const LIST_GET_INT: usize = 14;
    pub const LIST_GET_STRING: usize = 16;
    pub const LIST_SET_BOOL: usize = 22;
    pub const LIST_SET_INT: usize = 23;
    pub const LIST_SET_STRING: usize = 25;
    pub const COMMAND_LINE_HAS_SWITCH: usize = 12;
    pub const COMMAND_LINE_GET_SWITCH_VALUE: usize = 13;
    pub const COMMAND_LINE_APPEND_SWITCH: usize = 15;
    pub const COMMAND_LINE_APPEND_SWITCH_WITH_VALUE: usize = 16;
    pub const MENU_MODEL_CLEAR: usize = 2;
    pub const REQUEST_GET_URL: usize = 2;
    pub const RESPONSE_SET_STATUS: usize = 5;
    pub const RESPONSE_SET_STATUS_TEXT: usize = 7;
    pub const RESPONSE_SET_MIME_TYPE: usize = 9;
    pub const VALUE_SET_BOOL: usize = 16;
    /// `cef_request_context_t` hérite de `cef_preference_manager_t`.
    pub const PREFERENCE_SET: usize = 5;
}

// ---------------------------------------------------------------------
// Objets d'un navigateur

struct Browser(Ref);

impl Browser {
    fn host(&self) -> Option<Ref> {
        Ref::adopt(vcall!(self.0.ptr(), idx::BROWSER_GET_HOST, fn() -> P))
    }
    fn main_frame(&self) -> Option<Ref> {
        Ref::adopt(vcall!(self.0.ptr(), idx::BROWSER_GET_MAIN_FRAME, fn() -> P))
    }
    /// `SendBrowserProcessMessage` : au cadre principal.
    fn send(&self, msg: Ref) {
        if let Some(f) = self.main_frame() {
            vcall!(f.ptr(), idx::FRAME_SEND_PROCESS_MESSAGE, fn(c_int, P), PID_RENDERER, msg.into_raw());
        }
    }
    fn was_hidden(&self, hidden: bool) {
        if let Some(h) = self.host() {
            vcall!(h.ptr(), idx::HOST_WAS_HIDDEN, fn(c_int), hidden as c_int);
        }
    }
}

/// `CefProcessMessage::Create(name)` et ses arguments.
fn message(name: &str, fill: impl FnOnce(P)) -> Option<Ref> {
    let api = api()?;
    let n = WStr::new(name);
    let msg = Ref::adopt(unsafe { (api.process_message_create)(&n.cs()) })?;
    if let Some(args) = Ref::adopt(vcall!(msg.ptr(), idx::MESSAGE_GET_ARGUMENT_LIST, fn() -> P)) {
        fill(args.ptr());
    }
    Some(msg)
}

fn list_set_bool(l: P, i: usize, v: bool) {
    vcall!(l, idx::LIST_SET_BOOL, fn(usize, c_int) -> c_int, i, v as c_int);
}

fn list_set_int(l: P, i: usize, v: i32) {
    vcall!(l, idx::LIST_SET_INT, fn(usize, c_int) -> c_int, i, v);
}

fn list_set_string(l: P, i: usize, v: &str) {
    let w = WStr::new(v);
    vcall!(l, idx::LIST_SET_STRING, fn(usize, *const CefString) -> c_int, i, &w.cs());
}

/// `SendBrowserVisibility`
fn send_visibility(b: &Browser, visible: bool) {
    if let Some(h) = b.host() {
        if visible {
            vcall!(h.ptr(), idx::HOST_WAS_RESIZED, fn());
            vcall!(h.ptr(), idx::HOST_WAS_HIDDEN, fn(c_int), 0);
            vcall!(h.ptr(), idx::HOST_INVALIDATE, fn(c_int), PET_VIEW);
        } else {
            vcall!(h.ptr(), idx::HOST_WAS_HIDDEN, fn(c_int), 1);
        }
    }
    if let Some(m) = message("Visibility", |a| list_set_bool(a, 0, visible)) {
        b.send(m);
    }
}

// ---------------------------------------------------------------------
// Fil gestionnaire

static STARTED: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);
/// `CefShutdown` fait : CEF ne se relance pas dans le même processus.
static SHUT: AtomicBool = AtomicBool::new(false);
static THREAD: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
/// Navigateurs créés et pas encore fermés (`OnBeforeClose`).
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// Canaux et fréquence de la sortie audio (`GetAudioParameters`).
static AUDIO_OUT: Mutex<(u32, u32)> = Mutex::new((2, 48000));

/// Emplacement des fichiers d'OBS et réglages du moteur.
#[derive(Clone, Debug)]
pub struct InitConfig {
    /// `obs-plugins/64bit` d'OBS (libcef.dll, obs-browser-page.exe, .pak).
    pub dir: PathBuf,
    /// Dossier de cache et de cookies (`obs_module_config_path("")`).
    pub cache: PathBuf,
    /// `obs_get_locale()`
    pub locale: String,
    /// Version d'OBS annoncée dans l'agent utilisateur (`OBS/x.y.z`).
    pub obs_version: String,
}

/// `libcef.dll` et `obs-browser-page.exe` d'OBS sont là.
pub fn files_present(dir: &Path) -> bool {
    dir.join("libcef.dll").is_file() && dir.join("obs-browser-page.exe").is_file()
}

/// `obs_browser_initialize` : charge le moteur et lance le fil gestionnaire
/// (une seule fois). Faux si le moteur n'a pas pu être chargé.
pub fn initialize(cfg: &InitConfig) -> bool {
    let mut th = lock(&THREAD);
    if th.is_some() {
        return !FAILED.load(Ordering::Acquire);
    }
    if SHUT.load(Ordering::Acquire) {
        return false;
    }
    let api = API.get_or_init(|| match load(&cfg.dir.join("libcef.dll")) {
        Ok(a) => Some(a),
        Err(e) => {
            log::error!("[obs-browser]: {e}");
            None
        }
    });
    let Some(api) = api.as_ref() else {
        FAILED.store(true, Ordering::Release);
        return false;
    };
    let v = |i| unsafe { (api.version_info)(i) };
    log::info!("[obs-browser]: CEF Version {}.{}.{}.{} (runtime)", v(4), v(5), v(6), v(7));
    let cfg = cfg.clone();
    match std::thread::Builder::new().name("obs-browser".into()).spawn(move || manager_thread(&cfg)) {
        Ok(h) => {
            *th = Some(h);
            true
        }
        Err(e) => {
            log::error!("[obs-browser]: {e}");
            FAILED.store(true, Ordering::Release);
            false
        }
    }
}

/// `os_event_try(cef_started_event)`
pub fn started() -> bool {
    STARTED.load(Ordering::Acquire)
}

/// Le moteur n'a pas pu démarrer.
pub fn failed() -> bool {
    FAILED.load(Ordering::Acquire)
}

/// Canaux et fréquence de la sortie audio, donnés aux pages qui
/// redirigent leur son.
pub fn set_audio_output(channels: u32, rate: u32) {
    *lock(&AUDIO_OUT) = (channels, rate);
}

/// `obs_module_unload` : quitte la boucle (une fois les navigateurs
/// fermés) et attend la fin du fil.
pub fn shutdown() {
    let Some(h) = lock(&THREAD).take() else { return };
    SHUT.store(true, Ordering::Release);
    if !started() {
        let _ = h.join();
        return;
    }
    let t = std::time::Instant::now();
    while LIVE.load(Ordering::Acquire) > 0 && t.elapsed() < std::time::Duration::from_secs(3) {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if !post(|| {
        if let Some(api) = api() {
            unsafe { (api.quit_message_loop)() };
        }
    }) {
        log::debug!("[obs-browser]: Failed to post CefQuit task to loop");
        return;
    }
    let t = std::time::Instant::now();
    while !h.is_finished() && t.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if h.is_finished() {
        let _ = h.join();
    }
}

/// `BrowserManagerThread` : `BrowserInit`, `CefRunMessageLoop`,
/// `BrowserShutdown`.
fn manager_thread(cfg: &InitConfig) {
    let Some(api) = api() else { return };
    let _ = std::fs::create_dir_all(&cfg.cache);
    let v = |i| unsafe { (api.version_info)(i) };
    let product = format!("Chrome/{}.{}.{}.{} OBS/{}", v(4), v(5), v(6), v(7), cfg.obs_version);
    let accept = if cfg.locale != "en-US" { format!("{},en-US,en", cfg.locale) } else { "en-US,en".to_owned() };
    let log_file = WStr::new(&cfg.cache.join("debug.log").to_string_lossy());
    let product = WStr::new(&product);
    let locale = WStr::new(&cfg.locale);
    let accept = WStr::new(&accept);
    let cache = WStr::new(&cfg.cache.to_string_lossy());
    let sub = WStr::new(&cfg.dir.join("obs-browser-page.exe").to_string_lossy());
    let settings = Settings {
        size: std::mem::size_of::<Settings>(),
        log_severity: LOGSEVERITY_FATAL,
        log_file: log_file.cs(),
        windowless_rendering_enabled: 1,
        no_sandbox: 1,
        user_agent_product: product.cs(),
        locale: locale.cs(),
        accept_language_list: accept.cs(),
        persist_user_preferences: 1,
        cache_path: cache.cs(),
        browser_subprocess_path: sub.cs(),
        ..Default::default()
    };
    let app = new_app();
    let args = MainArgs { instance: std::ptr::null_mut() };
    if unsafe { (api.initialize)(&args, &settings, app.into_raw(), std::ptr::null_mut()) } == 0 {
        log::error!("[obs-browser]: CEF failed to initialize. Exit code: {}", unsafe { (api.get_exit_code)() });
        FAILED.store(true, Ordering::Release);
        return;
    }
    // Gestionnaire du schéma des fichiers locaux.
    let (http, absolute) = (WStr::new("http"), WStr::new("absolute"));
    let factory = new_obj(SchemeFactory { create: Some(scheme_create), ..Default::default() }, ());
    unsafe { (api.register_scheme_handler_factory)(&http.cs(), &absolute.cs(), factory.into_raw()) };
    STARTED.store(true, Ordering::Release);
    unsafe { (api.run_message_loop)() };
    STARTED.store(false, Ordering::Release);
    unsafe {
        (api.clear_scheme_handler_factories)();
        (api.shutdown)();
    }
}

#[repr(C)]
#[derive(Default)]
struct Task {
    base: Base,
    execute: Option<unsafe extern "system" fn(P)>,
}

type TaskFn = Mutex<Option<Box<dyn FnOnce() + Send>>>;

unsafe extern "system" fn task_execute(this: P) {
    if let Some(f) = lock(unsafe { data::<Task, TaskFn>(this) }).take() {
        f();
    }
}

/// `QueueCEFTask` : sur le fil UI de CEF.
fn post(f: impl FnOnce() + Send + 'static) -> bool {
    let Some(api) = api() else { return false };
    if !started() {
        return false;
    }
    let f: Box<dyn FnOnce() + Send> = Box::new(f);
    let task = new_obj::<Task, TaskFn>(Task { execute: Some(task_execute), ..Default::default() }, Mutex::new(Some(f)));
    unsafe { (api.post_task)(TID_UI, task.into_raw()) != 0 }
}

// ---------------------------------------------------------------------
// `BrowserApp` (processus principal)

#[repr(C)]
#[derive(Default)]
struct App {
    base: Base,
    on_before_command_line_processing: Option<unsafe extern "system" fn(P, *const CefString, P)>,
    on_register_custom_schemes: Option<unsafe extern "system" fn(P, P)>,
    get_resource_bundle_handler: Unused,
    get_browser_process_handler: Option<unsafe extern "system" fn(P) -> P>,
    get_render_process_handler: Unused,
}

#[repr(C)]
#[derive(Default)]
struct BrowserProcessHandler {
    base: Base,
    on_register_custom_preferences: Unused,
    on_context_initialized: Option<unsafe extern "system" fn(P)>,
    on_before_child_process_launch: Option<unsafe extern "system" fn(P, P)>,
    on_already_running_app_relaunch: Unused,
    on_schedule_message_pump_work: Unused,
    get_default_client: Unused,
    get_default_request_context_handler: Unused,
}

fn new_app() -> Ref {
    let bph = new_obj(
        BrowserProcessHandler {
            on_context_initialized: Some(app_context_initialized),
            on_before_child_process_launch: Some(app_before_child_process_launch),
            ..Default::default()
        },
        (),
    );
    new_obj(
        App {
            on_before_command_line_processing: Some(app_before_command_line_processing),
            on_register_custom_schemes: Some(app_register_custom_schemes),
            get_browser_process_handler: Some(app_get_browser_process_handler),
            ..Default::default()
        },
        bph,
    )
}

unsafe extern "system" fn app_get_browser_process_handler(this: P) -> P {
    unsafe { data::<App, Ref>(this) }.give()
}

fn cl_has(cl: P, name: &str) -> bool {
    let n = WStr::new(name);
    vcall!(cl, idx::COMMAND_LINE_HAS_SWITCH, fn(*const CefString) -> c_int, &n.cs()) != 0
}

fn cl_get(cl: P, name: &str) -> String {
    let n = WStr::new(name);
    unsafe { take_cs(vcall!(cl, idx::COMMAND_LINE_GET_SWITCH_VALUE, fn(*const CefString) -> *mut CefString, &n.cs())) }
}

fn cl_append(cl: P, name: &str) {
    let n = WStr::new(name);
    vcall!(cl, idx::COMMAND_LINE_APPEND_SWITCH, fn(*const CefString), &n.cs());
}

fn cl_append_value(cl: P, name: &str, value: &str) {
    let (n, v) = (WStr::new(name), WStr::new(value));
    vcall!(cl, idx::COMMAND_LINE_APPEND_SWITCH_WITH_VALUE, fn(*const CefString, *const CefString), &n.cs(), &v.cs());
}

/// Fonctions coupées par `BrowserApp::OnBeforeCommandLineProcessing`.
pub const DISABLED_FEATURES: &str = "CalculateNativeWinOcclusion,GlobalShortcutsPortal,HardwareMediaKeyHandling,LiveCaption,LocalNetworkAccessChecksWebSockets,MediaRouter,StorageNotificationService,WebBluetooth,EnableWindowsGamingInputDataFetcher";

/// `BrowserApp::OnBeforeCommandLineProcessing` (sans texture partagée).
unsafe extern "system" fn app_before_command_line_processing(_this: P, _process_type: *const CefString, cl: P) {
    let Some(cl) = Ref::adopt(cl) else { return };
    let cl = cl.ptr();
    if !cl_has(cl, "enable-gpu") && cl_get(cl, "type").is_empty() {
        cl_append(cl, "disable-gpu-compositing");
    }
    let mut disable = DISABLED_FEATURES.to_owned();
    cl_append(cl, "do-not-de-elevate");
    if cl_has(cl, "disable-features") {
        disable.push(',');
        disable.push_str(&cl_get(cl, "disable-features"));
    }
    if cl_has(cl, "disable-blink-features") {
        let v = cl_get(cl, "disable-blink-features") + ",DocumentPictureInPictureAPI";
        cl_append_value(cl, "disable-blink-features", &v);
    } else {
        cl_append_value(cl, "disable-blink-features", "DocumentPictureInPictureAPI");
    }
    cl_append_value(cl, "autoplay-policy", "no-user-gesture-required");
    cl_append_value(cl, "allow-browser-signin", "false");
    cl_append(cl, "disable-extensions");
    cl_append_value(cl, "disable-features", &disable);
    cl_append(cl, "hide-crash-restore-bubble");
}

/// `BrowserApp::OnRegisterCustomSchemes`
unsafe extern "system" fn app_register_custom_schemes(_this: P, registrar: P) {
    if registrar.is_null() {
        return;
    }
    // `cef_scheme_registrar_t` : base « scoped » (taille, `del`), puis
    // `add_custom_scheme`.
    let f: unsafe extern "system" fn(P, *const CefString, c_int) -> c_int =
        unsafe { std::mem::transmute(*(registrar as *const usize).add(2)) };
    let http = WStr::new("http");
    unsafe { f(registrar, &http.cs(), CEF_SCHEME_OPTION_STANDARD | CEF_SCHEME_OPTION_CORS_ENABLED) };
}

/// Préférences coupées et activées par `BrowserApp::OnContextInitialized`.
const PREFS_OFF: [&str; 18] = [
    "autofill.credit_card_enabled",
    "autofill.enabled",
    "autofill.iban_enabled",
    "autofill.payment_card_benefits",
    "autofill.payment_cvc_storage",
    "autofill.profile_enabled",
    "autologin.enabled",
    "browser_labs_enabled",
    "credentials_enable_autosignin",
    "credentials_enable_service",
    "payments.can_make_payment_enabled",
    "printing.enabled",
    "search.suggest_enabled",
    "shopping_list_enabled",
    "side_panel.google_search_side_panel_enabled",
    "side_search.enabled",
    "translate",
    "url_keyed_anonymized_data_collection.enabled",
];
const PREFS_ON: [&str; 2] = ["extensions.block_external_extensions", "extensions.disabled"];

unsafe extern "system" fn app_context_initialized(_this: P) {
    let Some(api) = api() else { return };
    let Some(ctx) = Ref::adopt(unsafe { (api.global_context)() }) else { return };
    let Some(value) = Ref::adopt(unsafe { (api.value_create)() }) else { return };
    for (list, on) in [(&PREFS_OFF[..], false), (&PREFS_ON[..], true)] {
        vcall!(value.ptr(), idx::VALUE_SET_BOOL, fn(c_int) -> c_int, on as c_int);
        for name in list {
            let n = WStr::new(name);
            let mut err = CefString::default();
            vcall!(
                ctx.ptr(),
                idx::PREFERENCE_SET,
                fn(*const CefString, P, *mut CefString) -> c_int,
                &n.cs(),
                value.give(),
                &mut err
            );
            unsafe { (api.string_clear)(&mut err) };
        }
    }
}

/// `BrowserApp::OnBeforeChildProcessLaunch` : `obs-browser-page` se ferme
/// avec ce processus.
unsafe extern "system" fn app_before_child_process_launch(_this: P, cl: P) {
    let Some(cl) = Ref::adopt(cl) else { return };
    cl_append_value(cl.ptr(), "parent_pid", &unsafe { GetCurrentProcessId() }.to_string());
}

// ---------------------------------------------------------------------
// Fichiers locaux (`BrowserSchemeHandlerFactory`, « http://absolute/ »)

#[repr(C)]
#[derive(Default)]
struct SchemeFactory {
    base: Base,
    create: Option<unsafe extern "system" fn(P, P, P, *const CefString, P) -> P>,
}

#[repr(C)]
#[derive(Default)]
struct ResourceHandler {
    base: Base,
    open: Option<unsafe extern "system" fn(P, P, *mut c_int, P) -> c_int>,
    process_request: Unused,
    get_response_headers: Option<unsafe extern "system" fn(P, P, *mut i64, *mut CefString)>,
    skip: Option<unsafe extern "system" fn(P, i64, *mut i64, P) -> c_int>,
    read: Option<unsafe extern "system" fn(P, *mut c_void, c_int, *mut c_int, P) -> c_int>,
    read_response: Unused,
    cancel: Option<unsafe extern "system" fn(P)>,
}

struct FileResource {
    file: Mutex<std::fs::File>,
    mime: String,
}

fn parse_url(url: &str) -> Option<(String, String)> {
    let api = api()?;
    let u = WStr::new(url);
    let mut parts = UrlParts::default();
    if unsafe { (api.parse_url)(&u.cs(), &mut parts) } == 0 {
        return None;
    }
    let out = unsafe { (read_cs(&parts.origin), read_cs(&parts.path)) };
    for s in [
        &mut parts.spec,
        &mut parts.scheme,
        &mut parts.username,
        &mut parts.password,
        &mut parts.host,
        &mut parts.port,
        &mut parts.origin,
        &mut parts.path,
        &mut parts.query,
        &mut parts.fragment,
    ] {
        unsafe { (api.string_clear)(s) };
    }
    Some(out)
}

fn uri_decode(s: &str, rule: c_int) -> String {
    let Some(api) = api() else { return s.to_owned() };
    let w = WStr::new(s);
    unsafe { take_cs((api.uridecode)(&w.cs(), 1, rule)) }
}

/// `CefURIEncode(text, use_plus)`
fn uri_encode(s: &str, use_plus: bool) -> String {
    let Some(api) = api() else { return s.to_owned() };
    let w = WStr::new(s);
    unsafe { take_cs((api.uriencode)(&w.cs(), use_plus as c_int)) }
}

/// `BrowserSchemeHandlerFactory::Create`
unsafe extern "system" fn scheme_create(_this: P, browser: P, frame: P, _scheme: *const CefString, request: P) -> P {
    let (browser, _frame, request) = (Ref::adopt(browser), Ref::adopt(frame), Ref::adopt(request));
    let (Some(browser), Some(request)) = (browser, request) else { return std::ptr::null_mut() };
    let b = Browser(browser);
    if let Some(f) = b.main_frame() {
        let frame_url = unsafe { take_cs(vcall!(f.ptr(), idx::FRAME_GET_URL, fn() -> *mut CefString)) };
        if !frame_url.is_empty() && parse_url(&frame_url).map(|p| p.0).as_deref() != Some("http://absolute/") {
            return std::ptr::null_mut();
        }
    }
    let url = unsafe { take_cs(vcall!(request.ptr(), idx::REQUEST_GET_URL, fn() -> *mut CefString)) };
    let Some((_, path)) = parse_url(&url) else { return std::ptr::null_mut() };
    let Some((file_path, ext)) = local_path(&path) else { return std::ptr::null_mut() };
    let Ok(file) = std::fs::File::open(&file_path) else { return std::ptr::null_mut() };
    let mime = {
        let Some(api) = api() else { return std::ptr::null_mut() };
        let e = WStr::new(&ext);
        let m = unsafe { take_cs((api.get_mime_type)(&e.cs())) };
        if m.is_empty() { "application/octet-stream".to_owned() } else { m }
    };
    new_obj(
        ResourceHandler {
            open: Some(res_open),
            get_response_headers: Some(res_headers),
            skip: Some(res_skip),
            read: Some(res_read),
            cancel: Some(res_cancel),
            ..Default::default()
        },
        FileResource { file: Mutex::new(file), mime },
    )
    .into_raw()
}

/// Chemin du fichier et extension (minuscules, `woff2` lu comme `woff`)
/// d'une adresse « http://absolute/… » ; rien pour une adresse IP.
fn local_path(url_path: &str) -> Option<(String, String)> {
    let path = uri_decode(url_path, UU_SPACES);
    let path = uri_decode(&path, UU_URL_SPECIAL_CHARS_EXCEPT_PATH_SEPARATORS);
    local_path_decoded(&path)
}

fn local_path_decoded(path: &str) -> Option<(String, String)> {
    let mut ext = path[path.rfind('.').map_or(0, |i| i + 1)..].to_ascii_lowercase();
    if ext == "woff2" {
        ext = "woff".into();
    }
    let file_path = path.get(1..)?.to_owned();
    let check = &path[path.find(|c| c != '/')?..];
    let check = check.split('/').next().unwrap_or_default();
    // `checkForIpv4String` / `checkForIpv6String` (`inet_pton`).
    if check.parse::<std::net::Ipv4Addr>().is_ok() || check.parse::<std::net::Ipv6Addr>().is_ok() {
        return None;
    }
    Some((file_path, ext))
}

unsafe extern "system" fn res_open(_this: P, request: P, handle: *mut c_int, callback: P) -> c_int {
    drop((Ref::adopt(request), Ref::adopt(callback)));
    if !handle.is_null() {
        unsafe { *handle = 1 };
    }
    1
}

/// `CefStreamResourceHandler::GetResponseHeaders`
unsafe extern "system" fn res_headers(this: P, response: P, len: *mut i64, _redirect: *mut CefString) {
    let d = unsafe { data::<ResourceHandler, FileResource>(this) };
    if let Some(r) = Ref::adopt(response) {
        vcall!(r.ptr(), idx::RESPONSE_SET_STATUS, fn(c_int), 200);
        let ok = WStr::new("OK");
        vcall!(r.ptr(), idx::RESPONSE_SET_STATUS_TEXT, fn(*const CefString), &ok.cs());
        let mime = WStr::new(&d.mime);
        vcall!(r.ptr(), idx::RESPONSE_SET_MIME_TYPE, fn(*const CefString), &mime.cs());
    }
    if !len.is_null() {
        unsafe { *len = -1 };
    }
}

unsafe extern "system" fn res_skip(this: P, n: i64, skipped: *mut i64, callback: P) -> c_int {
    drop(Ref::adopt(callback));
    let d = unsafe { data::<ResourceHandler, FileResource>(this) };
    let ok = lock(&d.file).seek(SeekFrom::Current(n)).is_ok();
    if !skipped.is_null() {
        unsafe { *skipped = if ok { n } else { -2 } };
    }
    ok as c_int
}

/// `CefStreamResourceHandler::Read` : lit jusqu'à remplir ou finir.
unsafe extern "system" fn res_read(this: P, out: *mut c_void, n: c_int, read: *mut c_int, callback: P) -> c_int {
    drop(Ref::adopt(callback));
    let d = unsafe { data::<ResourceHandler, FileResource>(this) };
    let buf = unsafe { std::slice::from_raw_parts_mut(out.cast::<u8>(), n.max(0) as usize) };
    let mut f = lock(&d.file);
    let mut total = 0;
    while total < buf.len() {
        match f.read(&mut buf[total..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => total += k,
        }
    }
    if !read.is_null() {
        unsafe { *read = total as c_int };
    }
    (total > 0) as c_int
}

unsafe extern "system" fn res_cancel(_this: P) {}

// ---------------------------------------------------------------------
// `BrowserClient`

#[repr(C)]
#[derive(Default)]
struct Client {
    base: Base,
    get_audio_handler: Option<unsafe extern "system" fn(P) -> P>,
    get_command_handler: Unused,
    get_context_menu_handler: Option<unsafe extern "system" fn(P) -> P>,
    get_dialog_handler: Unused,
    get_display_handler: Option<unsafe extern "system" fn(P) -> P>,
    get_download_handler: Unused,
    get_drag_handler: Unused,
    get_find_handler: Unused,
    get_focus_handler: Unused,
    get_frame_handler: Unused,
    get_permission_handler: Unused,
    get_jsdialog_handler: Unused,
    get_keyboard_handler: Unused,
    get_life_span_handler: Option<unsafe extern "system" fn(P) -> P>,
    get_load_handler: Option<unsafe extern "system" fn(P) -> P>,
    get_print_handler: Unused,
    get_render_handler: Option<unsafe extern "system" fn(P) -> P>,
    get_request_handler: Option<unsafe extern "system" fn(P) -> P>,
    on_process_message_received: Option<unsafe extern "system" fn(P, P, P, c_int, P) -> c_int>,
}

#[repr(C)]
#[derive(Default)]
struct RenderHandler {
    base: Base,
    get_accessibility_handler: Unused,
    get_root_screen_rect: Unused,
    get_view_rect: Option<unsafe extern "system" fn(P, P, *mut Rect)>,
    get_screen_point: Unused,
    get_screen_info: Unused,
    on_popup_show: Unused,
    on_popup_size: Unused,
    on_paint: Option<unsafe extern "system" fn(P, P, c_int, usize, *const Rect, *const c_void, c_int, c_int)>,
    on_accelerated_paint: Unused,
    get_touch_handle_size: Unused,
    on_touch_handle_state_changed: Unused,
    start_dragging: Unused,
    update_drag_cursor: Unused,
    on_scroll_offset_changed: Unused,
    on_ime_composition_range_changed: Unused,
    on_text_selection_changed: Unused,
    on_virtual_keyboard_requested: Unused,
}

type PopupFn = unsafe extern "system" fn(
    P,
    P,
    P,
    *const CefString,
    *const CefString,
    c_int,
    c_int,
    *const c_void,
    P,
    *mut P,
    P,
    *mut P,
    *mut c_int,
) -> c_int;

#[repr(C)]
#[derive(Default)]
struct LifeSpanHandler {
    base: Base,
    on_before_popup: Option<PopupFn>,
    on_before_dev_tools_popup: Unused,
    on_after_created: Unused,
    do_close: Unused,
    on_before_close: Option<unsafe extern "system" fn(P, P)>,
}

#[repr(C)]
#[derive(Default)]
struct LoadHandler {
    base: Base,
    on_loading_state_change: Unused,
    on_load_start: Option<unsafe extern "system" fn(P, P, P, c_int)>,
    on_load_end: Option<unsafe extern "system" fn(P, P, P, c_int)>,
    on_load_error: Unused,
}

#[repr(C)]
#[derive(Default)]
struct DisplayHandler {
    base: Base,
    on_address_change: Unused,
    on_title_change: Unused,
    on_favicon_urlchange: Unused,
    on_fullscreen_mode_change: Unused,
    on_tooltip: Unused,
    on_status_message: Unused,
    on_console_message:
        Option<unsafe extern "system" fn(P, P, c_int, *const CefString, *const CefString, c_int) -> c_int>,
    on_auto_resize: Unused,
    on_loading_progress_change: Unused,
    on_cursor_change: Unused,
    on_media_access_change: Unused,
}

#[repr(C)]
#[derive(Default)]
struct AudioHandler {
    base: Base,
    get_audio_parameters: Option<unsafe extern "system" fn(P, P, *mut AudioParameters) -> c_int>,
    on_audio_stream_started: Option<unsafe extern "system" fn(P, P, *const AudioParameters, c_int)>,
    on_audio_stream_packet: Option<unsafe extern "system" fn(P, P, *const *const f32, c_int, i64)>,
    on_audio_stream_stopped: Option<unsafe extern "system" fn(P, P)>,
    on_audio_stream_error: Option<unsafe extern "system" fn(P, P, *const CefString)>,
}

#[repr(C)]
#[derive(Default)]
struct RequestHandler {
    base: Base,
    on_before_browse: Unused,
    on_open_urlfrom_tab: Unused,
    get_resource_request_handler: Unused,
    get_auth_credentials: Unused,
    on_certificate_error: Unused,
    on_select_client_certificate: Unused,
    on_render_view_ready: Unused,
    on_render_process_unresponsive: Unused,
    on_render_process_responsive: Unused,
    on_render_process_terminated: Option<unsafe extern "system" fn(P, P, c_int, c_int, *const CefString)>,
    on_document_available_in_main_frame: Unused,
}

#[repr(C)]
#[derive(Default)]
struct ContextMenuHandler {
    base: Base,
    on_before_context_menu: Option<unsafe extern "system" fn(P, P, P, P, P)>,
    run_context_menu: Unused,
    on_context_menu_command: Unused,
    on_context_menu_dismissed: Unused,
    run_quick_menu: Unused,
    on_quick_menu_command: Unused,
    on_quick_menu_dismissed: Unused,
}

/// Fonction qui reçoit le son redirigé : canaux planaires et fréquence.
pub type AudioSink = Box<dyn Fn(Vec<Vec<f32>>, u32) + Send + Sync>;

/// Partagé entre la source et les rappels de CEF.
struct Shared {
    name: Mutex<String>,
    width: AtomicI32,
    height: AtomicI32,
    css: Mutex<String>,
    frame: Mutex<Option<(u64, Arc<Frame>)>>,
    serial: AtomicU64,
    requests: Mutex<Vec<Request>>,
    audio: Mutex<Option<AudioSink>>,
    /// Format annoncé par `OnAudioStreamStarted` (disposition, fréquence).
    audio_format: Mutex<(c_int, u32)>,
}

/// `BrowserClient` : un par navigateur ; `bs` remis à nul à la fermeture.
struct ClientState {
    valid: AtomicBool,
    src: Arc<Shared>,
    reroute_audio: bool,
    control_level: i32,
}

impl ClientState {
    fn valid(&self) -> bool {
        self.valid.load(Ordering::Acquire)
    }
}

struct ClientData {
    st: Arc<ClientState>,
    render: Ref,
    life: Ref,
    load: Ref,
    display: Ref,
    audio: Ref,
    menu: Ref,
    request: Ref,
}

type St = Arc<ClientState>;

fn new_client(st: St) -> Ref {
    let render = new_obj(
        RenderHandler { get_view_rect: Some(cl_view_rect), on_paint: Some(cl_paint), ..Default::default() },
        st.clone(),
    );
    let life = new_obj(
        LifeSpanHandler {
            on_before_popup: Some(cl_before_popup),
            on_before_close: Some(cl_before_close),
            ..Default::default()
        },
        st.clone(),
    );
    let load = new_obj(
        LoadHandler { on_load_start: Some(cl_load_start), on_load_end: Some(cl_load_end), ..Default::default() },
        st.clone(),
    );
    let display =
        new_obj(DisplayHandler { on_console_message: Some(cl_console_message), ..Default::default() }, st.clone());
    let audio = new_obj(
        AudioHandler {
            get_audio_parameters: Some(cl_audio_parameters),
            on_audio_stream_started: Some(cl_audio_started),
            on_audio_stream_packet: Some(cl_audio_packet),
            on_audio_stream_stopped: Some(cl_audio_stopped),
            on_audio_stream_error: Some(cl_audio_error),
            ..Default::default()
        },
        st.clone(),
    );
    let menu = new_obj(ContextMenuHandler { on_before_context_menu: Some(cl_context_menu), ..Default::default() }, ());
    let request = new_obj(
        RequestHandler { on_render_process_terminated: Some(cl_render_process_terminated), ..Default::default() },
        st.clone(),
    );
    new_obj(
        Client {
            get_audio_handler: Some(cl_get_audio),
            get_context_menu_handler: Some(cl_get_menu),
            get_display_handler: Some(cl_get_display),
            get_life_span_handler: Some(cl_get_life),
            get_load_handler: Some(cl_get_load),
            get_render_handler: Some(cl_get_render),
            get_request_handler: Some(cl_get_request),
            on_process_message_received: Some(cl_process_message),
            ..Default::default()
        },
        ClientData { st, render, life, load, display, audio, menu, request },
    )
}

unsafe fn client<'a>(this: P) -> &'a ClientData {
    unsafe { data::<Client, ClientData>(this) }
}

/// `GetAudioHandler` : seulement si le son est redirigé vers OBS.
unsafe extern "system" fn cl_get_audio(this: P) -> P {
    let c = unsafe { client(this) };
    if c.st.reroute_audio { c.audio.give() } else { std::ptr::null_mut() }
}
unsafe extern "system" fn cl_get_menu(this: P) -> P {
    unsafe { client(this) }.menu.give()
}
unsafe extern "system" fn cl_get_display(this: P) -> P {
    unsafe { client(this) }.display.give()
}
unsafe extern "system" fn cl_get_life(this: P) -> P {
    unsafe { client(this) }.life.give()
}
unsafe extern "system" fn cl_get_load(this: P) -> P {
    unsafe { client(this) }.load.give()
}
unsafe extern "system" fn cl_get_render(this: P) -> P {
    unsafe { client(this) }.render.give()
}
unsafe extern "system" fn cl_get_request(this: P) -> P {
    unsafe { client(this) }.request.give()
}

/// Argument d'une fonction de `window.obsstudio`.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Int(i32),
    Str(String),
    Other,
}

/// Appel d'une fonction de `window.obsstudio` (`OnProcessMessageReceived`)
/// : l'interface y répond par [`Request::reply`].
pub struct Request {
    pub name: String,
    /// Arguments après l'identifiant du rappel.
    pub args: Vec<Arg>,
    /// Niveau d'accès de la source (`webpage_control_level`).
    pub control_level: i32,
    id: i32,
    browser: Ref,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request").field("name", &self.name).field("args", &self.args).finish()
    }
}

impl Request {
    /// Message « executeCallback » (identifiant, JSON) au rendu.
    pub fn reply(self, json: &str) {
        let (id, json, browser) = (self.id, json.to_owned(), self.browser);
        post(move || {
            if let Some(m) = message("executeCallback", |a| {
                list_set_int(a, 0, id);
                list_set_string(a, 1, &json);
            }) {
                Browser(browser).send(m);
            }
        });
    }
}

unsafe extern "system" fn cl_process_message(this: P, browser: P, frame: P, _source: c_int, msg: P) -> c_int {
    let (browser, _frame, msg) = (Ref::adopt(browser), Ref::adopt(frame), Ref::adopt(msg));
    let c = unsafe { client(this) };
    let (Some(browser), Some(msg)) = (browser, msg) else { return 0 };
    if !c.st.valid() {
        return 0;
    }
    let name = unsafe { take_cs(vcall!(msg.ptr(), idx::MESSAGE_GET_NAME, fn() -> *mut CefString)) };
    let mut id = 0;
    let mut args = Vec::new();
    if let Some(l) = Ref::adopt(vcall!(msg.ptr(), idx::MESSAGE_GET_ARGUMENT_LIST, fn() -> P)) {
        let n = vcall!(l.ptr(), idx::LIST_GET_SIZE, fn() -> usize);
        id = vcall!(l.ptr(), idx::LIST_GET_INT, fn(usize) -> c_int, 0);
        for i in 1..n {
            args.push(match vcall!(l.ptr(), idx::LIST_GET_TYPE, fn(usize) -> c_int, i) {
                VTYPE_INT => Arg::Int(vcall!(l.ptr(), idx::LIST_GET_INT, fn(usize) -> c_int, i)),
                VTYPE_STRING => {
                    Arg::Str(unsafe { take_cs(vcall!(l.ptr(), idx::LIST_GET_STRING, fn(usize) -> *mut CefString, i)) })
                }
                _ => Arg::Other,
            });
        }
    }
    lock(&c.st.src.requests).push(Request { name, args, control_level: c.st.control_level, id, browser });
    1
}

/// `GetViewRect` : au moins 1 × 1.
unsafe extern "system" fn cl_view_rect(this: P, browser: P, rect: *mut Rect) {
    drop(Ref::adopt(browser));
    let st = unsafe { data::<RenderHandler, St>(this) };
    let r = if st.valid() {
        Rect {
            x: 0,
            y: 0,
            width: st.src.width.load(Ordering::Relaxed).max(1),
            height: st.src.height.load(Ordering::Relaxed).max(1),
        }
    } else {
        Rect { x: 0, y: 0, width: 16, height: 16 }
    };
    if !rect.is_null() {
        unsafe { *rect = r };
    }
}

/// `OnPaint` : l'image BGRA (alpha prémultiplié) remise en RGBA.
unsafe extern "system" fn cl_paint(
    this: P,
    browser: P,
    kind: c_int,
    _n: usize,
    _rects: *const Rect,
    buffer: *const c_void,
    width: c_int,
    height: c_int,
) {
    drop(Ref::adopt(browser));
    let st = unsafe { data::<RenderHandler, St>(this) };
    if kind != PET_VIEW || !st.valid() || buffer.is_null() || width <= 0 || height <= 0 {
        return;
    }
    let len = width as usize * height as usize * 4;
    let src = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), len) };
    let mut px = vec![0u8; len];
    for (d, s) in px.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
        *d = [s[2], s[1], s[0], s[3]];
    }
    let serial = st.src.serial.fetch_add(1, Ordering::Relaxed) + 1;
    let f = Frame { width: width as u32, height: height as u32, pixels: Pixels::Rgba8(px) };
    *lock(&st.src.frame) = Some((serial, Arc::new(f)));
}

/// Fenêtres surgissantes bloquées.
unsafe extern "system" fn cl_before_popup(
    _this: P,
    browser: P,
    frame: P,
    _url: *const CefString,
    _name: *const CefString,
    _disposition: c_int,
    _gesture: c_int,
    _features: *const c_void,
    _window_info: P,
    _client: *mut P,
    _settings: P,
    _extra: *mut P,
    _no_js: *mut c_int,
) -> c_int {
    drop((Ref::adopt(browser), Ref::adopt(frame)));
    1
}

unsafe extern "system" fn cl_before_close(_this: P, browser: P) {
    drop(Ref::adopt(browser));
    LIVE.fetch_sub(1, Ordering::AcqRel);
}

/// `OnLoadStart` : son coupé dans la page quand il est redirigé.
unsafe extern "system" fn cl_load_start(this: P, browser: P, frame: P, _transition: c_int) {
    let (browser, frame) = (Ref::adopt(browser), Ref::adopt(frame));
    let st = unsafe { data::<LoadHandler, St>(this) };
    let (Some(browser), Some(frame)) = (browser, frame) else { return };
    if !st.valid() {
        return;
    }
    if st.reroute_audio
        && vcall!(frame.ptr(), idx::FRAME_IS_MAIN, fn() -> c_int) != 0
        && let Some(h) = Browser(browser).host()
    {
        vcall!(h.ptr(), idx::HOST_SET_AUDIO_MUTED, fn(c_int), 1);
    }
}

/// Script d'`OnLoadEnd` qui ajoute la CSS personnalisée.
pub fn css_script(encoded_css: &str) -> String {
    let mut script = String::new();
    script += "const obsCSS = document.createElement('style');";
    script += "obsCSS.appendChild(document.createTextNode(decodeURIComponent(\"";
    script += encoded_css;
    script += "\")));";
    script += "document.querySelector('head').appendChild(obsCSS);";
    script
}

unsafe extern "system" fn cl_load_end(this: P, browser: P, frame: P, _status: c_int) {
    let (_browser, frame) = (Ref::adopt(browser), Ref::adopt(frame));
    let st = unsafe { data::<LoadHandler, St>(this) };
    let Some(frame) = frame else { return };
    if !st.valid() {
        return;
    }
    let css = lock(&st.src.css).clone();
    if vcall!(frame.ptr(), idx::FRAME_IS_MAIN, fn() -> c_int) != 0 && !css.is_empty() {
        let script = WStr::new(&css_script(&uri_encode(&css, false)));
        let empty = WStr::new("");
        vcall!(
            frame.ptr(),
            idx::FRAME_EXECUTE_JAVA_SCRIPT,
            fn(*const CefString, *const CefString, c_int),
            &script.cs(),
            &empty.cs(),
            0
        );
    }
}

/// `OnConsoleMessage` : erreurs de la page dans le journal.
unsafe extern "system" fn cl_console_message(
    this: P,
    browser: P,
    level: c_int,
    message: *const CefString,
    source: *const CefString,
    line: c_int,
) -> c_int {
    drop(Ref::adopt(browser));
    let st = unsafe { data::<DisplayHandler, St>(this) };
    let (lvl, code) = match level {
        LOGSEVERITY_ERROR => (log::Level::Warn, "Error"),
        LOGSEVERITY_FATAL => (log::Level::Error, "Fatal"),
        _ => return 0,
    };
    let name = lock(&st.src.name).clone();
    let (m, s) = unsafe { (read_cs(message), read_cs(source)) };
    log::log!(lvl, "[obs-browser: '{name}'] {code}: {m} ({s}:{line})");
    0
}

unsafe extern "system" fn cl_render_process_terminated(
    this: P,
    browser: P,
    _status: c_int,
    _code: c_int,
    error: *const CefString,
) {
    drop(Ref::adopt(browser));
    let st = unsafe { data::<RequestHandler, St>(this) };
    if !st.valid() {
        return;
    }
    let name = lock(&st.src.name).clone();
    log::error!("[obs-browser: '{name}'] Webpage has crashed unexpectedly! Reason: '{}'", unsafe { read_cs(error) });
}

/// Menu contextuel vidé.
unsafe extern "system" fn cl_context_menu(_this: P, browser: P, frame: P, params: P, model: P) {
    drop((Ref::adopt(browser), Ref::adopt(frame), Ref::adopt(params)));
    if let Some(m) = Ref::adopt(model) {
        vcall!(m.ptr(), idx::MENU_MODEL_CLEAR, fn() -> c_int);
    }
}

/// `Convert2CEFSpeakerLayout`
fn cef_layout(channels: u32) -> c_int {
    match channels {
        1 => 2,  // MONO
        2 => 3,  // STEREO
        3 => 4,  // 2_1
        4 => 6,  // 4_0
        5 => 19, // 4_1
        6 => 10, // 5_1
        8 => 14, // 7_1
        _ => 1,  // UNSUPPORTED
    }
}

/// Canaux de `GetSpeakerLayout` (`get_audio_channels`).
fn layout_channels(layout: c_int) -> usize {
    match layout {
        2 => 1,            // MONO
        3 => 2,            // STEREO
        17 | 4 | 5 => 3,   // 2POINT1, 2_1, SURROUND
        6..=8 => 4,        // 4_0, 2_2, QUAD
        19 | 9 | 11 => 5,  // 4_1, 5_0, 5_0_BACK
        10 | 12 => 6,      // 5_1, 5_1_BACK
        14 | 27 | 15 => 8, // 7_1, 7_1_WIDE_BACK, 7_1_WIDE
        _ => 0,
    }
}

unsafe extern "system" fn cl_audio_parameters(_this: P, browser: P, params: *mut AudioParameters) -> c_int {
    drop(Ref::adopt(browser));
    let (channels, rate) = *lock(&AUDIO_OUT);
    if !params.is_null() {
        unsafe {
            *params = AudioParameters {
                channel_layout: cef_layout(channels),
                sample_rate: rate as c_int,
                frames_per_buffer: 1024,
            }
        };
    }
    1
}

unsafe extern "system" fn cl_audio_started(this: P, browser: P, params: *const AudioParameters, _channels: c_int) {
    drop(Ref::adopt(browser));
    let st = unsafe { data::<AudioHandler, St>(this) };
    if let Some(p) = unsafe { params.as_ref() } {
        *lock(&st.src.audio_format) = (p.channel_layout, p.sample_rate.max(0) as u32);
    }
}

/// `OnAudioStreamPacket` : canaux planaires vers la tranche de la source.
unsafe extern "system" fn cl_audio_packet(this: P, browser: P, planes: *const *const f32, frames: c_int, _pts: i64) {
    drop(Ref::adopt(browser));
    let st = unsafe { data::<AudioHandler, St>(this) };
    if !st.valid() || planes.is_null() || frames <= 0 {
        return;
    }
    let (layout, rate) = *lock(&st.src.audio_format);
    let n = layout_channels(layout);
    let out: Vec<Vec<f32>> = (0..n)
        .map(|i| {
            let p = unsafe { *planes.add(i) };
            if p.is_null() {
                vec![0.0; frames as usize]
            } else {
                unsafe { std::slice::from_raw_parts(p, frames as usize) }.to_vec()
            }
        })
        .collect();
    if out.is_empty() {
        return;
    }
    if let Some(sink) = lock(&st.src.audio).as_ref() {
        sink(out, rate);
    }
}

unsafe extern "system" fn cl_audio_stopped(_this: P, browser: P) {
    drop(Ref::adopt(browser));
}

unsafe extern "system" fn cl_audio_error(_this: P, browser: P, _message: *const CefString) {
    drop(Ref::adopt(browser));
}

// ---------------------------------------------------------------------
// `BrowserSource`

/// Réglages d'une source navigateur (`BrowserSource::Update`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Config {
    pub is_local: bool,
    /// `url` ou `local_file` selon `is_local`.
    pub url: String,
    pub width: i32,
    pub height: i32,
    pub fps_custom: bool,
    pub fps: i32,
    pub shutdown: bool,
    pub restart: bool,
    pub css: String,
    pub reroute_audio: bool,
    pub control_level: i32,
}

/// `n_url` d'un fichier local : encodé, `:` (lecteur), `\` et `/`
/// rétablis, routé par « http://absolute/ ».
pub fn local_file_url(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let mut u = uri_encode(path, false);
    if let (Some(slash), Some(colon)) = (u.find("%2F"), u.find("%3A"))
        && colon < slash
    {
        u.replace_range(colon..colon + 3, ":");
    }
    let u = u.replace("%5C", "/").replace("%2F", "/");
    format!("http://absolute/{u}")
}

struct Live {
    browser: Arc<Ref>,
    st: St,
}

/// Une source « Navigateur ».
pub struct BrowserSource {
    shared: Arc<Shared>,
    browser: Arc<Mutex<Option<Live>>>,
    cfg: Option<Config>,
    /// URL effective (fichier local routé par le schéma).
    url: String,
    create_browser: bool,
    is_showing: bool,
    active: bool,
    canvas_fps: f64,
}

impl BrowserSource {
    pub fn new(name: &str) -> Self {
        Self {
            shared: Arc::new(Shared {
                name: Mutex::new(name.to_owned()),
                width: AtomicI32::new(0),
                height: AtomicI32::new(0),
                css: Mutex::new(String::new()),
                frame: Mutex::new(None),
                serial: AtomicU64::new(0),
                requests: Mutex::new(Vec::new()),
                audio: Mutex::new(None),
                audio_format: Mutex::new((0, 0)),
            }),
            browser: Arc::new(Mutex::new(None)),
            cfg: None,
            url: String::new(),
            create_browser: false,
            is_showing: false,
            active: false,
            canvas_fps: 0.0,
        }
    }

    pub fn set_name(&self, name: &str) {
        let mut n = lock(&self.shared.name);
        if *n != name {
            *n = name.to_owned();
        }
    }

    pub fn name(&self) -> String {
        lock(&self.shared.name).clone()
    }

    /// Fonction qui reçoit le son de la page (redirigé vers OBS).
    pub fn set_audio_sink(&self, sink: Option<AudioSink>) {
        *lock(&self.shared.audio) = sink;
    }

    pub fn config(&self) -> Option<&Config> {
        self.cfg.as_ref()
    }

    /// URL chargée (après le routage des fichiers locaux).
    pub fn url(&self) -> &str {
        &self.url
    }

    /// `get_width` / `get_height`
    pub fn size(&self) -> (u32, u32) {
        (
            self.shared.width.load(Ordering::Relaxed).max(0) as u32,
            self.shared.height.load(Ordering::Relaxed).max(0) as u32,
        )
    }

    /// Dernière image peinte et son numéro.
    pub fn frame(&self) -> Option<(u64, Arc<Frame>)> {
        lock(&self.shared.frame).clone()
    }

    /// Un navigateur est ouvert.
    pub fn has_browser(&self) -> bool {
        lock(&self.browser).is_some()
    }

    /// Appels de `window.obsstudio` reçus depuis la dernière fois.
    pub fn take_requests(&self) -> Vec<Request> {
        std::mem::take(&mut *lock(&self.shared.requests))
    }

    /// `ExecuteOnBrowser(func, true)`
    fn exec(&self, f: impl FnOnce(&Browser) + Send + 'static) {
        let Some(b) = lock(&self.browser).as_ref().map(|l| l.browser.clone()) else { return };
        post(move || f(&Browser((*b).clone())));
    }

    /// `BrowserSource::Update(settings)` ; `showing` : `obs_source_showing`.
    pub fn update(&mut self, cfg: Config, showing: bool) {
        let url = if cfg.is_local && !cfg.url.is_empty() { local_file_url(&cfg.url) } else { cfg.url.clone() };
        if let Some(cur) = &self.cfg {
            let same = Config { width: cur.width, height: cur.height, ..cfg.clone() } == *cur && url == self.url;
            if same {
                if cfg.width == cur.width && cfg.height == cur.height {
                    return;
                }
                self.shared.width.store(cfg.width, Ordering::Relaxed);
                self.shared.height.store(cfg.height, Ordering::Relaxed);
                self.cfg = Some(cfg);
                self.exec(|b| {
                    if let Some(h) = b.host() {
                        vcall!(h.ptr(), idx::HOST_WAS_RESIZED, fn());
                        vcall!(h.ptr(), idx::HOST_INVALIDATE, fn(c_int), PET_VIEW);
                    }
                });
                return;
            }
        }
        self.shared.width.store(cfg.width, Ordering::Relaxed);
        self.shared.height.store(cfg.height, Ordering::Relaxed);
        *lock(&self.shared.css) = cfg.css.clone();
        self.url = url;
        self.cfg = Some(cfg);
        self.reload(showing);
    }

    /// Suite d'`Update` : navigateur fermé, recréé au prochain `Tick`.
    fn reload(&mut self, showing: bool) {
        self.destroy_browser();
        *lock(&self.shared.frame) = None;
        let shutdown = self.cfg.as_ref().is_some_and(|c| c.shutdown);
        if !shutdown || showing {
            self.create_browser = true;
        }
    }

    /// `DestroyBrowser` / `ActuallyCloseBrowser`
    fn destroy_browser(&mut self) {
        if let Some(live) = lock(&self.browser).take() {
            live.st.valid.store(false, Ordering::Release);
            let b = live.browser;
            post(move || {
                let b = Browser((*b).clone());
                b.was_hidden(true);
                if let Some(h) = b.host() {
                    vcall!(h.ptr(), idx::HOST_CLOSE_BROWSER, fn(c_int), 1);
                }
            });
        }
    }

    /// `CreateBrowser`
    fn create(&mut self, video_fps: f64) -> bool {
        let Some(cfg) = self.cfg.clone() else { return false };
        let st = Arc::new(ClientState {
            valid: AtomicBool::new(true),
            src: self.shared.clone(),
            reroute_audio: cfg.reroute_audio,
            control_level: cfg.control_level,
        });
        self.canvas_fps = video_fps;
        let fps = if cfg.fps_custom { cfg.fps } else { video_fps as c_int };
        let url = self.url.clone();
        let holder = self.browser.clone();
        let showing = self.is_showing;
        post(move || {
            let Some(api) = api() else { return };
            let client = new_client(st.clone());
            let wi = WindowInfo {
                ex_style: 0,
                window_name: CefString::default(),
                style: 0,
                bounds: Rect { x: 0, y: 0, width: cfg.width, height: cfg.height },
                parent_window: std::ptr::null_mut(),
                menu: std::ptr::null_mut(),
                windowless_rendering_enabled: 1,
                shared_texture_enabled: 0,
                external_begin_frame_enabled: 0,
                window: std::ptr::null_mut(),
                runtime_style: 0,
            };
            let bs = BrowserSettings {
                size: std::mem::size_of::<BrowserSettings>(),
                windowless_frame_rate: fps,
                default_font_size: 16,
                default_fixed_font_size: 16,
                ..Default::default()
            };
            let u = WStr::new(&url);
            let p = unsafe {
                (api.create_browser_sync)(
                    &wi,
                    client.into_raw(),
                    &u.cs(),
                    &bs,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            let Some(b) = Ref::adopt(p) else { return };
            LIVE.fetch_add(1, Ordering::AcqRel);
            let b = Browser(b);
            if cfg.reroute_audio
                && let Some(h) = b.host()
            {
                vcall!(h.ptr(), idx::HOST_SET_AUDIO_MUTED, fn(c_int), 1);
            }
            send_visibility(&b, showing);
            let mut slot = lock(&holder);
            if st.valid() && slot.is_none() {
                *slot = Some(Live { browser: Arc::new(b.0), st });
            } else {
                // Source fermée ou recréée entre-temps.
                b.was_hidden(true);
                if let Some(h) = b.host() {
                    vcall!(h.ptr(), idx::HOST_CLOSE_BROWSER, fn(c_int), 1);
                }
            }
        })
    }

    /// Chaque image (`video_tick`, `show` / `hide`, `activate` /
    /// `deactivate`) : `showing` (vue quelque part), `active` (au
    /// programme), FPS de la vidéo.
    pub fn tick(&mut self, showing: bool, active: bool, video_fps: f64) {
        if showing != self.is_showing {
            self.set_showing(showing);
        }
        if active != self.active {
            self.active = active;
            if active && self.cfg.as_ref().is_some_and(|c| c.restart) {
                self.refresh();
            }
            self.exec(move |b| {
                if let Some(m) = message("Active", |a| list_set_bool(a, 0, active)) {
                    b.send(m);
                }
            });
            self.dispatch_js_event("obsSourceActiveChanged", &format!("{{\"active\":{active}}}"));
        }
        if !started() {
            return;
        }
        if self.create_browser && self.create(video_fps) {
            self.create_browser = false;
        }
        let custom = self.cfg.as_ref().is_some_and(|c| c.fps_custom);
        if !custom && self.has_browser() && self.canvas_fps != video_fps {
            self.canvas_fps = video_fps;
            let fps = video_fps as c_int;
            self.exec(move |b| {
                if let Some(h) = b.host() {
                    vcall!(h.ptr(), idx::HOST_SET_WINDOWLESS_FRAME_RATE, fn(c_int), fps);
                }
            });
        }
    }

    /// `SetShowing`
    fn set_showing(&mut self, showing: bool) {
        self.is_showing = showing;
        if self.cfg.as_ref().is_some_and(|c| c.shutdown) {
            if showing {
                self.reload(true);
            } else {
                self.destroy_browser();
            }
            return;
        }
        self.exec(move |b| {
            if let Some(m) = message("Visibility", |a| list_set_bool(a, 0, showing)) {
                b.send(m);
            }
        });
        self.dispatch_js_event("obsSourceVisibleChanged", &format!("{{\"visible\":{showing}}}"));
        self.exec(move |b| send_visibility(b, showing));
        if !showing {
            *lock(&self.shared.frame) = None;
        }
    }

    /// `Refresh` (raccourci « Actualiser le cache de la page actuelle »).
    pub fn refresh(&self) {
        self.exec(|b| {
            vcall!(b.0.ptr(), idx::BROWSER_RELOAD_IGNORE_CACHE, fn());
        });
    }

    /// `DispatchJSEvent` : événement `name` envoyé à la page.
    pub fn dispatch_js_event(&self, name: &str, json: &str) {
        let (name, json) = (name.to_owned(), json.to_owned());
        self.exec(move |b| {
            if let Some(m) = message("DispatchJSEvent", |a| {
                list_set_string(a, 0, &name);
                list_set_string(a, 1, &json);
            }) {
                b.send(m);
            }
        });
    }

    /// `SendMouseClick` (`type` : 0 gauche, 1 milieu, 2 droit).
    pub fn mouse_click(&self, x: i32, y: i32, modifiers: u32, button: i32, up: bool, count: u32) {
        self.exec(move |b| {
            if let Some(h) = b.host() {
                let e = MouseEvent { x, y, modifiers };
                vcall!(
                    h.ptr(),
                    idx::HOST_SEND_MOUSE_CLICK,
                    fn(*const MouseEvent, c_int, c_int, c_int),
                    &e,
                    button,
                    up as c_int,
                    count as c_int
                );
            }
        });
    }

    /// `SendMouseMove`
    pub fn mouse_move(&self, x: i32, y: i32, modifiers: u32, leave: bool) {
        self.exec(move |b| {
            if let Some(h) = b.host() {
                let e = MouseEvent { x, y, modifiers };
                vcall!(h.ptr(), idx::HOST_SEND_MOUSE_MOVE, fn(*const MouseEvent, c_int), &e, leave as c_int);
            }
        });
    }

    /// `SendMouseWheel`
    pub fn mouse_wheel(&self, x: i32, y: i32, modifiers: u32, dx: i32, dy: i32) {
        self.exec(move |b| {
            if let Some(h) = b.host() {
                let e = MouseEvent { x, y, modifiers };
                vcall!(h.ptr(), idx::HOST_SEND_MOUSE_WHEEL, fn(*const MouseEvent, c_int, c_int), &e, dx, dy);
            }
        });
    }

    /// `SendFocus`
    pub fn focus(&self, focus: bool) {
        self.exec(move |b| {
            if let Some(h) = b.host() {
                vcall!(h.ptr(), idx::HOST_SET_FOCUS, fn(c_int), focus as c_int);
            }
        });
    }

    /// `SendKeyClick` : touche (code virtuel Windows), texte tapé.
    pub fn key_click(&self, vkey: u32, modifiers: u32, text: &str, up: bool) {
        let ch = text.encode_utf16().next();
        self.exec(move |b| {
            let Some(h) = b.host() else { return };
            let mut e = KeyEvent {
                kind: if up { KEYEVENT_KEYUP } else { KEYEVENT_RAWKEYDOWN },
                windows_key_code: vkey as c_int,
                modifiers,
                character: ch.unwrap_or(0),
                ..Default::default()
            };
            vcall!(h.ptr(), idx::HOST_SEND_KEY_EVENT, fn(*const KeyEvent), &e);
            if let Some(c) = ch
                && !up
            {
                e.kind = KEYEVENT_CHAR;
                e.windows_key_code = c as c_int;
                vcall!(h.ptr(), idx::HOST_SEND_KEY_EVENT, fn(*const KeyEvent), &e);
            }
        });
    }
}

impl Drop for BrowserSource {
    fn drop(&mut self) {
        self.destroy_browser();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailles_des_structures() {
        // Tailles de CEF 127 sous Windows 64 bits.
        assert_eq!(std::mem::size_of::<CefString>(), 24);
        assert_eq!(std::mem::size_of::<Base>(), 40);
        assert_eq!(std::mem::size_of::<WindowInfo>(), 104);
        assert_eq!(std::mem::size_of::<KeyEvent>(), 28);
        assert_eq!(std::mem::size_of::<Client>(), 40 + 19 * 8);
        assert_eq!(std::mem::size_of::<RenderHandler>(), 40 + 17 * 8);
    }

    #[test]
    fn chemins_locaux() {
        assert_eq!(local_path_decoded("/C:/Users/a/page.HTML"), Some(("C:/Users/a/page.HTML".into(), "html".into())));
        assert_eq!(local_path_decoded("/C:/f/font.woff2").unwrap().1, "woff");
        assert_eq!(local_path_decoded("/127.0.0.1/x.html"), None);
        assert_eq!(local_path_decoded("/::1/x.html"), None);
        assert_eq!(local_path_decoded("///"), None);
    }

    #[test]
    fn script_css() {
        assert_eq!(
            css_script("a%20b"),
            "const obsCSS = document.createElement('style');obsCSS.appendChild(document.createTextNode(decodeURIComponent(\"a%20b\")));document.querySelector('head').appendChild(obsCSS);"
        );
    }

    /// Une vraie page par le CEF d'OBS : fichier local (espace et accent
    /// dans le nom), CSS injectée, aller-retour `window.obsstudio` et son
    /// d'un oscillateur WebAudio redirigé.
    #[test]
    fn page_reelle_rendue_par_cef() {
        let dir = PathBuf::from(r"C:\Program Files\obs-studio\obs-plugins\64bit");
        if !files_present(&dir) {
            eprintln!("CEF d'OBS absent : essai sauté");
            return;
        }
        let tmp = std::env::temp_dir().join(format!("obs-rs-cef-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let page = tmp.join("page é 1.html");
        std::fs::write(
            &page,
            "<html><head></head><body><script>             window.obsstudio.getControlLevel(function (l) {               document.body.style.background = l == 3 ? 'rgb(0,0,255)' : 'rgb(255,0,0)';             });             const ctx = new AudioContext();             const osc = ctx.createOscillator();             osc.connect(ctx.destination);             osc.start();             </script></body></html>",
        )
        .unwrap();
        // Cache toujours le même : le moteur tient ses fichiers jusqu'à la
        // fin du processus.
        let cache = std::env::temp_dir().join("obs-rs-cef-essais");
        let cfg = InitConfig { dir, cache, locale: "fr-FR".into(), obs_version: "32.0.0".into() };
        assert!(initialize(&cfg));
        let t = std::time::Instant::now();
        while !started() && t.elapsed().as_secs() < 30 {
            assert!(!failed());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(started());
        set_audio_output(2, 48000);
        let frames = Arc::new(AtomicUsize::new(0));
        let mut src = BrowserSource::new("essai");
        let f2 = frames.clone();
        src.set_audio_sink(Some(Box::new(move |planes, rate| {
            assert_eq!((planes.len(), rate), (2, 48000));
            f2.fetch_add(planes[0].len(), Ordering::Relaxed);
        })));
        src.update(
            Config {
                is_local: true,
                url: page.to_string_lossy().replace('\\', "/"),
                width: 64,
                height: 48,
                fps_custom: true,
                fps: 30,
                css: "html { background: rgb(0, 255, 0); } body { margin: 0; height: 50%; }".into(),
                reroute_audio: true,
                control_level: 3,
                ..Default::default()
            },
            true,
        );
        assert!(src.url().starts_with("http://absolute/C:/"), "{}", src.url());
        let mut asked = 0;
        let mut seen = None;
        let t = std::time::Instant::now();
        while t.elapsed().as_secs() < 30 {
            src.tick(true, true, 30.0);
            for r in src.take_requests() {
                assert_eq!(r.name, "getControlLevel");
                asked += 1;
                let level = r.control_level;
                r.reply(&level.to_string());
            }
            if let Some((_, f)) = src.frame()
                && let Pixels::Rgba8(px) = &f.pixels
            {
                let at = |x: usize, y: usize| px[(y * f.width as usize + x) * 4..][..4].to_vec();
                let (top, bottom) = (at(32, 5), at(32, 40));
                seen = Some((f.width, f.height, top.clone(), bottom.clone()));
                if top == [0, 0, 255, 255] && bottom == [0, 255, 0, 255] && frames.load(Ordering::Relaxed) > 4800 {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(asked, 1);
        assert_eq!(seen, Some((64, 48, vec![0, 0, 255, 255], vec![0, 255, 0, 255])));
        assert!(frames.load(Ordering::Relaxed) > 4800, "son reçu : {}", frames.load(Ordering::Relaxed));
        drop(src);
        shutdown();
        assert_eq!(LIVE.load(Ordering::Acquire), 0);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn dispositions_audio() {
        for ch in [1, 2, 3, 4, 5, 6, 8] {
            assert_eq!(layout_channels(cef_layout(ch)), ch as usize);
        }
        assert_eq!(cef_layout(7), 1);
    }
}
