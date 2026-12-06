//! Liaisons vers le code C d'OBS, avec de fines enveloppes sûres.

use std::ffi::{CStr, CString, c_char};

#[repr(C)]
pub struct ObsData {
    _p: [u8; 0],
}

#[repr(C)]
pub struct ConfigT {
    _p: [u8; 0],
}

unsafe extern "C" {
    fn bench_c_init();
    fn bench_c_config_parse(text: *const c_char) -> *mut ConfigT;

    fn obs_data_create() -> *mut ObsData;
    fn obs_data_create_from_json(json: *const c_char) -> *mut ObsData;
    fn obs_data_release(data: *mut ObsData);
    fn obs_data_get_json(data: *mut ObsData) -> *const c_char;
    fn obs_data_get_json_pretty(data: *mut ObsData) -> *const c_char;
    fn obs_data_apply(target: *mut ObsData, apply: *mut ObsData);
    fn obs_data_set_int(data: *mut ObsData, name: *const c_char, val: i64);
    fn obs_data_set_double(data: *mut ObsData, name: *const c_char, val: f64);
    fn obs_data_set_string(data: *mut ObsData, name: *const c_char, val: *const c_char);
    fn obs_data_set_default_int(data: *mut ObsData, name: *const c_char, val: i64);
    fn obs_data_get_int(data: *mut ObsData, name: *const c_char) -> i64;
    fn obs_data_get_double(data: *mut ObsData, name: *const c_char) -> f64;
    fn obs_data_get_string(data: *mut ObsData, name: *const c_char) -> *const c_char;

    fn config_close(config: *mut ConfigT);
    fn config_get_string(config: *mut ConfigT, section: *const c_char, name: *const c_char) -> *const c_char;
    fn config_get_int(config: *mut ConfigT, section: *const c_char, name: *const c_char) -> i64;
    fn config_get_bool(config: *mut ConfigT, section: *const c_char, name: *const c_char) -> bool;
}

/// Coupe les journaux de libobs (à appeler une fois).
pub fn init() {
    unsafe { bench_c_init() }
}

/// `obs_data_t` possédé.
pub struct Data(*mut ObsData);

impl Data {
    pub fn new() -> Self {
        Self(unsafe { obs_data_create() })
    }

    pub fn from_json(json: &CStr) -> Option<Self> {
        let p = unsafe { obs_data_create_from_json(json.as_ptr()) };
        (!p.is_null()).then_some(Self(p))
    }

    /// Le texte reste valide jusqu'au prochain appel sur ce même objet.
    pub fn json(&mut self, pretty: bool) -> &str {
        let p = unsafe { if pretty { obs_data_get_json_pretty(self.0) } else { obs_data_get_json(self.0) } };
        unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("")
    }

    pub fn apply(&mut self, other: &Data) {
        unsafe { obs_data_apply(self.0, other.0) }
    }

    pub fn set_int(&mut self, name: &CStr, v: i64) {
        unsafe { obs_data_set_int(self.0, name.as_ptr(), v) }
    }
    pub fn set_double(&mut self, name: &CStr, v: f64) {
        unsafe { obs_data_set_double(self.0, name.as_ptr(), v) }
    }
    pub fn set_string(&mut self, name: &CStr, v: &CStr) {
        unsafe { obs_data_set_string(self.0, name.as_ptr(), v.as_ptr()) }
    }
    pub fn set_default_int(&mut self, name: &CStr, v: i64) {
        unsafe { obs_data_set_default_int(self.0, name.as_ptr(), v) }
    }
    pub fn get_int(&self, name: &CStr) -> i64 {
        unsafe { obs_data_get_int(self.0, name.as_ptr()) }
    }
    pub fn get_double(&self, name: &CStr) -> f64 {
        unsafe { obs_data_get_double(self.0, name.as_ptr()) }
    }
    /// Longueur de la chaîne (évite de copier).
    pub fn get_string_len(&self, name: &CStr) -> usize {
        unsafe { CStr::from_ptr(obs_data_get_string(self.0, name.as_ptr())) }.to_bytes().len()
    }
}

impl Default for Data {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Data {
    fn drop(&mut self) {
        unsafe { obs_data_release(self.0) }
    }
}

/// `config_t` possédé.
pub struct Config(*mut ConfigT);

impl Config {
    pub fn parse(text: &CStr) -> Option<Self> {
        let p = unsafe { bench_c_config_parse(text.as_ptr()) };
        (!p.is_null()).then_some(Self(p))
    }

    pub fn get_string(&self, section: &CStr, name: &CStr) -> Option<&str> {
        let p = unsafe { config_get_string(self.0, section.as_ptr(), name.as_ptr()) };
        (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_str().unwrap_or(""))
    }
    pub fn get_int(&self, section: &CStr, name: &CStr) -> i64 {
        unsafe { config_get_int(self.0, section.as_ptr(), name.as_ptr()) }
    }
    pub fn get_bool(&self, section: &CStr, name: &CStr) -> bool {
        unsafe { config_get_bool(self.0, section.as_ptr(), name.as_ptr()) }
    }
}

impl Drop for Config {
    fn drop(&mut self) {
        unsafe { config_close(self.0) }
    }
}

/// Chaîne C à partir d'un texte Rust (sans octet nul).
pub fn cstring(s: &str) -> CString {
    CString::new(s).expect("octet nul dans le texte")
}

// ------------------------------------------------------------ callback/

#[repr(C)]
pub struct SignalHandlerT {
    _p: [u8; 0],
}

#[repr(C)]
pub struct ProcHandlerT {
    _p: [u8; 0],
}

/// `struct calldata` (même disposition qu'en C).
#[repr(C)]
struct RawCalldata {
    stack: *mut u8,
    size: usize,
    capacity: usize,
    fixed: bool,
}

unsafe extern "C" {
    fn bench_c_decl_parse(decl: *const c_char) -> bool;
    fn bench_c_decl_canon(decl: *const c_char, out: *mut c_char, cap: usize) -> usize;
    fn bench_c_calldata_volume(source: *mut std::ffi::c_void, volume: f64) -> f64;
    fn bench_c_calldata_rename(source: *mut std::ffi::c_void, new: *const c_char, prev: *const c_char) -> usize;
    fn bench_c_signals_create(
        decls: *const *const c_char,
        count: usize,
        signal: *const c_char,
        subscribers: usize,
    ) -> *mut SignalHandlerT;
    fn bench_c_signal_add(h: *mut SignalHandlerT, decl: *const c_char) -> bool;
    fn bench_c_signal_volume(h: *mut SignalHandlerT, source: *mut std::ffi::c_void, volume: f64);
    fn bench_c_sink() -> f64;
    fn bench_c_procs_create(decls: *const *const c_char, count: usize) -> *mut ProcHandlerT;
    fn bench_c_proc_call(h: *mut ProcHandlerT, name: *const c_char, a: i64, b: i64) -> i64;
    fn signal_handler_destroy(h: *mut SignalHandlerT);
    fn proc_handler_destroy(h: *mut ProcHandlerT);

    fn calldata_set_data(data: *mut RawCalldata, name: *const c_char, input: *const std::ffi::c_void, size: usize);
    fn calldata_get_data(
        data: *const RawCalldata,
        name: *const c_char,
        out: *mut std::ffi::c_void,
        size: usize,
    ) -> bool;
    fn calldata_get_string(data: *const RawCalldata, name: *const c_char, out: *mut *const c_char) -> bool;
    fn bfree(ptr: *mut std::ffi::c_void);
}

/// `parse_decl_string` : vrai si la déclaration est acceptée.
pub fn decl_parse(decl: &CStr) -> bool {
    unsafe { bench_c_decl_parse(decl.as_ptr()) }
}

/// Forme canonique de la déclaration analysée par le C, `None` si refusée.
pub fn decl_canon(decl: &CStr) -> Option<String> {
    let mut buf = vec![0u8; 4096];
    let n = unsafe { bench_c_decl_canon(decl.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n]).into_owned())
}

/// Signal « volume » de libobs : pile fixe, écriture, lecture.
pub fn calldata_volume(source: usize, volume: f64) -> f64 {
    unsafe { bench_c_calldata_volume(source as *mut _, volume) }
}

/// Signal « rename » : pointeur et deux chaînes sur le tas.
pub fn calldata_rename(source: usize, new: &CStr, prev: &CStr) -> usize {
    unsafe { bench_c_calldata_rename(source as *mut _, new.as_ptr(), prev.as_ptr()) }
}

pub fn sink() -> f64 {
    unsafe { bench_c_sink() }
}

/// `signal_handler_t` possédé.
pub struct Signals(*mut SignalHandlerT);

impl Signals {
    /// Déclare `decls` et abonne `subscribers` rappels à `signal`.
    pub fn new(decls: &[CString], signal: &CStr, subscribers: usize) -> Self {
        let ptrs: Vec<*const c_char> = decls.iter().map(|d| d.as_ptr()).collect();
        Self(unsafe { bench_c_signals_create(ptrs.as_ptr(), ptrs.len(), signal.as_ptr(), subscribers) })
    }

    pub fn add(&mut self, decl: &CStr) -> bool {
        unsafe { bench_c_signal_add(self.0, decl.as_ptr()) }
    }

    /// Émet « volume » avec une source et un volume.
    pub fn emit_volume(&self, source: usize, volume: f64) {
        unsafe { bench_c_signal_volume(self.0, source as *mut _, volume) }
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        unsafe { signal_handler_destroy(self.0) }
    }
}

/// `proc_handler_t` possédé ; chaque procédure renvoie `a + b`.
pub struct Procs(*mut ProcHandlerT);

impl Procs {
    pub fn new(decls: &[CString]) -> Self {
        let ptrs: Vec<*const c_char> = decls.iter().map(|d| d.as_ptr()).collect();
        Self(unsafe { bench_c_procs_create(ptrs.as_ptr(), ptrs.len()) })
    }

    pub fn call(&self, name: &CStr, a: i64, b: i64) -> i64 {
        unsafe { bench_c_proc_call(self.0, name.as_ptr(), a, b) }
    }
}

impl Drop for Procs {
    fn drop(&mut self) {
        unsafe { proc_handler_destroy(self.0) }
    }
}

/// `calldata_t` sur le tas (`calldata_init`), pour les tests de parité.
pub struct Calldata(RawCalldata);

impl Default for Calldata {
    fn default() -> Self {
        Self(RawCalldata { stack: std::ptr::null_mut(), size: 0, capacity: 0, fixed: false })
    }
}

impl Calldata {
    fn set_raw<T>(&mut self, name: &CStr, v: &T) {
        unsafe { calldata_set_data(&mut self.0, name.as_ptr(), (v as *const T).cast(), size_of::<T>()) }
    }

    fn get_raw<T: Copy>(&self, name: &CStr, zero: T) -> Option<T> {
        let mut out = zero;
        unsafe { calldata_get_data(&self.0, name.as_ptr(), (&mut out as *mut T).cast(), size_of::<T>()) }.then_some(out)
    }

    pub fn set_int(&mut self, name: &CStr, v: i64) {
        self.set_raw(name, &v);
    }
    pub fn set_float(&mut self, name: &CStr, v: f64) {
        self.set_raw(name, &v);
    }
    pub fn set_bool(&mut self, name: &CStr, v: bool) {
        self.set_raw(name, &v);
    }
    /// `calldata_set_string` (chaîne nulle si `None`).
    pub fn set_string(&mut self, name: &CStr, v: Option<&CStr>) {
        match v {
            Some(s) => unsafe {
                calldata_set_data(&mut self.0, name.as_ptr(), s.as_ptr().cast(), s.to_bytes_with_nul().len())
            },
            None => unsafe { calldata_set_data(&mut self.0, name.as_ptr(), std::ptr::null(), 0) },
        }
    }
    pub fn get_int(&self, name: &CStr) -> Option<i64> {
        self.get_raw(name, 0i64)
    }
    pub fn get_float(&self, name: &CStr) -> Option<f64> {
        self.get_raw(name, 0f64)
    }
    pub fn get_bool(&self, name: &CStr) -> Option<bool> {
        self.get_raw(name, false)
    }
    pub fn get_string(&self, name: &CStr) -> Option<Option<String>> {
        let mut p: *const c_char = std::ptr::null();
        unsafe { calldata_get_string(&self.0, name.as_ptr(), &mut p) }
            .then(|| (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()))
    }
}

impl Drop for Calldata {
    fn drop(&mut self) {
        if !self.0.fixed {
            unsafe { bfree(self.0.stack.cast()) }
        }
    }
}

// ------------------------------------------------------- obs-properties

/// Appels bruts à `obs-properties.c`, pour les tests de parité.
#[allow(clippy::missing_safety_doc)]
pub mod props {
    use std::ffi::{c_char, c_int};

    #[repr(C)]
    pub struct Props {
        _p: [u8; 0],
    }
    #[repr(C)]
    pub struct Prop {
        _p: [u8; 0],
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Fps {
        pub numerator: u32,
        pub denominator: u32,
    }

    pub type ClickedFn = Option<unsafe extern "C" fn(*mut Props, *mut Prop, *mut std::ffi::c_void) -> bool>;

    unsafe extern "C" {
        pub fn bench_c_props_dump(p: *mut Props) -> *mut c_char;
        pub fn bench_c_props_log_modified(p: *mut Prop);
        pub fn bench_c_props_apply_log(p: *mut Props) -> *mut c_char;

        pub fn obs_properties_create() -> *mut Props;
        pub fn obs_properties_destroy(p: *mut Props);
        pub fn obs_properties_get(p: *mut Props, name: *const c_char) -> *mut Prop;
        pub fn obs_properties_remove_by_name(p: *mut Props, name: *const c_char);
        pub fn obs_property_group_content(p: *mut Prop) -> *mut Props;
        pub fn obs_property_get_type(p: *mut Prop) -> c_int;
        pub fn obs_property_description(p: *mut Prop) -> *const c_char;

        pub fn obs_properties_add_bool(p: *mut Props, n: *const c_char, d: *const c_char) -> *mut Prop;
        pub fn obs_properties_add_int(
            p: *mut Props,
            n: *const c_char,
            d: *const c_char,
            a: c_int,
            b: c_int,
            s: c_int,
        ) -> *mut Prop;
        pub fn obs_properties_add_int_slider(
            p: *mut Props,
            n: *const c_char,
            d: *const c_char,
            a: c_int,
            b: c_int,
            s: c_int,
        ) -> *mut Prop;
        pub fn obs_properties_add_float(
            p: *mut Props,
            n: *const c_char,
            d: *const c_char,
            a: f64,
            b: f64,
            s: f64,
        ) -> *mut Prop;
        pub fn obs_properties_add_float_slider(
            p: *mut Props,
            n: *const c_char,
            d: *const c_char,
            a: f64,
            b: f64,
            s: f64,
        ) -> *mut Prop;
        pub fn obs_properties_add_text(p: *mut Props, n: *const c_char, d: *const c_char, t: c_int) -> *mut Prop;
        pub fn obs_properties_add_path(
            p: *mut Props,
            n: *const c_char,
            d: *const c_char,
            t: c_int,
            filter: *const c_char,
            default_path: *const c_char,
        ) -> *mut Prop;
        pub fn obs_properties_add_list(
            p: *mut Props,
            n: *const c_char,
            d: *const c_char,
            t: c_int,
            f: c_int,
        ) -> *mut Prop;
        pub fn obs_properties_add_color(p: *mut Props, n: *const c_char, d: *const c_char) -> *mut Prop;
        pub fn obs_properties_add_color_alpha(p: *mut Props, n: *const c_char, d: *const c_char) -> *mut Prop;
        pub fn obs_properties_add_button2(
            p: *mut Props,
            n: *const c_char,
            text: *const c_char,
            cb: ClickedFn,
            priv_: *mut std::ffi::c_void,
        ) -> *mut Prop;
        pub fn obs_properties_add_font(p: *mut Props, n: *const c_char, d: *const c_char) -> *mut Prop;
        pub fn obs_properties_add_editable_list(
            p: *mut Props,
            n: *const c_char,
            d: *const c_char,
            t: c_int,
            filter: *const c_char,
            default_path: *const c_char,
        ) -> *mut Prop;
        pub fn obs_properties_add_frame_rate(p: *mut Props, n: *const c_char, d: *const c_char) -> *mut Prop;
        pub fn obs_properties_add_group(
            p: *mut Props,
            n: *const c_char,
            d: *const c_char,
            t: c_int,
            g: *mut Props,
        ) -> *mut Prop;

        pub fn obs_property_set_visible(p: *mut Prop, v: bool);
        pub fn obs_property_set_enabled(p: *mut Prop, v: bool);
        pub fn obs_property_set_description(p: *mut Prop, d: *const c_char);
        pub fn obs_property_set_long_description(p: *mut Prop, d: *const c_char);
        pub fn obs_property_int_set_limits(p: *mut Prop, a: c_int, b: c_int, s: c_int);
        pub fn obs_property_float_set_limits(p: *mut Prop, a: f64, b: f64, s: f64);
        pub fn obs_property_int_set_suffix(p: *mut Prop, s: *const c_char);
        pub fn obs_property_float_set_suffix(p: *mut Prop, s: *const c_char);
        pub fn obs_property_text_set_monospace(p: *mut Prop, v: bool);
        pub fn obs_property_text_set_info_type(p: *mut Prop, t: c_int);
        pub fn obs_property_text_set_info_word_wrap(p: *mut Prop, v: bool);
        pub fn obs_property_button_set_type(p: *mut Prop, t: c_int);
        pub fn obs_property_button_set_url(p: *mut Prop, url: *const c_char);
        pub fn obs_property_list_clear(p: *mut Prop);
        pub fn obs_property_list_add_string(p: *mut Prop, n: *const c_char, v: *const c_char) -> usize;
        pub fn obs_property_list_add_int(p: *mut Prop, n: *const c_char, v: i64) -> usize;
        pub fn obs_property_list_add_float(p: *mut Prop, n: *const c_char, v: f64) -> usize;
        pub fn obs_property_list_add_bool(p: *mut Prop, n: *const c_char, v: bool) -> usize;
        pub fn obs_property_list_insert_string(p: *mut Prop, i: usize, n: *const c_char, v: *const c_char);
        pub fn obs_property_list_insert_int(p: *mut Prop, i: usize, n: *const c_char, v: i64);
        pub fn obs_property_list_insert_float(p: *mut Prop, i: usize, n: *const c_char, v: f64);
        pub fn obs_property_list_insert_bool(p: *mut Prop, i: usize, n: *const c_char, v: bool);
        pub fn obs_property_list_item_remove(p: *mut Prop, i: usize);
        pub fn obs_property_list_item_disable(p: *mut Prop, i: usize, v: bool);
        pub fn obs_property_list_item_count(p: *mut Prop) -> usize;
        pub fn obs_property_list_format(p: *mut Prop) -> c_int;
        pub fn obs_property_frame_rate_clear(p: *mut Prop);
        pub fn obs_property_frame_rate_options_clear(p: *mut Prop);
        pub fn obs_property_frame_rate_fps_ranges_clear(p: *mut Prop);
        pub fn obs_property_frame_rate_option_add(p: *mut Prop, n: *const c_char, d: *const c_char) -> usize;
        pub fn obs_property_frame_rate_fps_range_add(p: *mut Prop, a: Fps, b: Fps) -> usize;
        pub fn obs_property_frame_rate_option_insert(p: *mut Prop, i: usize, n: *const c_char, d: *const c_char);
        pub fn obs_property_frame_rate_fps_range_insert(p: *mut Prop, i: usize, a: Fps, b: Fps);
        pub fn obs_property_frame_rate_options_count(p: *mut Prop) -> usize;
        pub fn obs_property_frame_rate_fps_ranges_count(p: *mut Prop) -> usize;
    }

    /// Texte C alloué par libobs, rendu en `String` puis libéré.
    ///
    /// # Safety
    /// `p` est nul ou une chaîne terminée par un octet nul, allouée par
    /// `bmalloc` et qui n'est plus utilisée ailleurs.
    pub unsafe fn take(p: *mut c_char) -> String {
        if p.is_null() {
            return String::new();
        }
        let s = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned();
        unsafe { super::bfree(p.cast()) };
        s
    }
}

unsafe extern "C" {
    fn bench_c_props_build() -> *mut props::Props;
    fn bench_c_props_lookup_all(p: *mut props::Props) -> i64;
    fn bench_c_props_modified_count() -> i64;
    fn obs_properties_apply_settings(p: *mut props::Props, settings: *mut ObsData);
}

/// Propriétés de `c/props_fixture.c` (source média + capture vidéo).
pub struct PropsFixture(*mut props::Props);

impl PropsFixture {
    pub fn build() -> Self {
        Self(unsafe { bench_c_props_build() })
    }
    pub fn lookup_all(&self) -> i64 {
        unsafe { bench_c_props_lookup_all(self.0) }
    }
    pub fn apply_settings(&mut self, settings: &mut Data) {
        unsafe { obs_properties_apply_settings(self.0, settings.0) }
    }
    pub fn modified_count() -> i64 {
        unsafe { bench_c_props_modified_count() }
    }
    pub fn dump(&self) -> String {
        unsafe { props::take(props::bench_c_props_dump(self.0)) }
    }
}

impl Drop for PropsFixture {
    fn drop(&mut self) {
        unsafe { props::obs_properties_destroy(self.0) }
    }
}

// ------------------------------------------------------------------ raccourcis

mod hk_ffi {
    use std::ffi::{c_char, c_void};
    unsafe extern "C" {
        pub fn hk_c_init();
        pub fn hk_c_free();
        pub fn hk_c_tracing(on: bool);
        pub fn hk_c_free_str(s: *mut c_char);
        pub fn hk_c_take_trace() -> *mut c_char;
        pub fn hk_c_key_count() -> u32;
        pub fn hk_c_key_name(key: u32) -> *const c_char;
        pub fn hk_c_key_from_name(name: *const c_char) -> u32;
        pub fn hk_c_register(name: *const c_char, desc: *const c_char) -> usize;
        pub fn hk_c_register_pair(n0: *const c_char, d0: *const c_char, n1: *const c_char, d1: *const c_char) -> usize;
        pub fn hk_c_unregister(id: usize);
        pub fn hk_c_pair_unregister(id: usize);
        pub fn hk_c_set_name(id: usize, name: *const c_char);
        pub fn hk_c_set_description(id: usize, desc: *const c_char);
        pub fn hk_c_pair_set_names(id: usize, n0: *const c_char, n1: *const c_char);
        pub fn hk_c_load(id: usize, json: *const c_char);
        pub fn hk_c_pair_load(id: usize, json0: *const c_char, json1: *const c_char);
        pub fn hk_c_save(id: usize) -> *mut c_char;
        pub fn hk_c_pair_save(id: usize) -> *mut c_char;
        pub fn hk_c_load_bindings(id: usize, mods: *const u32, keys: *const u32, num: usize);
        pub fn hk_c_ctx_create(json: *const c_char) -> *mut c_void;
        pub fn hk_c_ctx_register(ctx: *mut c_void, name: *const c_char, desc: *const c_char) -> usize;
        pub fn hk_c_ctx_register_pair(
            ctx: *mut c_void,
            n0: *const c_char,
            d0: *const c_char,
            n1: *const c_char,
            d1: *const c_char,
        ) -> usize;
        pub fn hk_c_ctx_save(ctx: *mut c_void) -> *mut c_char;
        pub fn hk_c_ctx_load(ctx: *mut c_void, json: *const c_char);
        pub fn hk_c_ctx_release(ctx: *mut c_void);
        pub fn hk_c_inject(mods: u32, key: u32, pressed: bool);
        pub fn hk_c_set_key(key: u32, down: bool);
        pub fn hk_c_query();
        pub fn hk_c_background_press(enable: bool);
        pub fn hk_c_strict(strict: bool);
        pub fn hk_c_reroute(enable: bool);
        pub fn hk_c_router(set: bool);
        pub fn hk_c_trigger_routed(id: usize, pressed: bool);
        pub fn hk_c_dump() -> *mut c_char;
        pub fn hk_c_bench_populate(n: usize);
        pub fn hk_c_bench_register_unregister(n: usize) -> usize;
    }
}

/// Le gestionnaire de raccourcis de libobs (`obs->hotkeys`, global en C :
/// une seule instance à la fois, garantie par un verrou).
pub struct CHotkeys {
    _guard: std::sync::MutexGuard<'static, ()>,
}

/// Contexte d'objet (une `obs_source` réduite à ses raccourcis).
pub struct CHotkeyCtx(*mut std::ffi::c_void);

static HK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn hk_take(p: *mut c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    unsafe { hk_ffi::hk_c_free_str(p) };
    Some(s)
}

fn opt_cstr(s: Option<&str>) -> Option<CString> {
    s.map(|s| CString::new(s).unwrap())
}

fn ptr_or_null(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())
}

impl CHotkeys {
    pub fn new() -> Self {
        let guard = HK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { hk_ffi::hk_c_init() };
        Self { _guard: guard }
    }
    pub fn tracing(&self, on: bool) {
        unsafe { hk_ffi::hk_c_tracing(on) }
    }
    pub fn take_trace(&self) -> String {
        hk_take(unsafe { hk_ffi::hk_c_take_trace() }).unwrap_or_default()
    }
    pub fn key_count(&self) -> u32 {
        unsafe { hk_ffi::hk_c_key_count() }
    }
    pub fn key_name(&self, key: u32) -> String {
        unsafe { CStr::from_ptr(hk_ffi::hk_c_key_name(key)) }.to_string_lossy().into_owned()
    }
    pub fn key_from_name(&self, name: &str) -> u32 {
        let c = CString::new(name).unwrap();
        unsafe { hk_ffi::hk_c_key_from_name(c.as_ptr()) }
    }
    pub fn register(&self, name: &str, desc: &str) -> usize {
        let (n, d) = (CString::new(name).unwrap(), CString::new(desc).unwrap());
        unsafe { hk_ffi::hk_c_register(n.as_ptr(), d.as_ptr()) }
    }
    pub fn register_pair(&self, names: [&str; 2], descs: [&str; 2]) -> usize {
        let c: Vec<CString> =
            [names[0], descs[0], names[1], descs[1]].iter().map(|s| CString::new(*s).unwrap()).collect();
        unsafe { hk_ffi::hk_c_register_pair(c[0].as_ptr(), c[1].as_ptr(), c[2].as_ptr(), c[3].as_ptr()) }
    }
    pub fn unregister(&self, id: usize) {
        unsafe { hk_ffi::hk_c_unregister(id) }
    }
    pub fn pair_unregister(&self, id: usize) {
        unsafe { hk_ffi::hk_c_pair_unregister(id) }
    }
    pub fn set_name(&self, id: usize, name: &str) {
        let n = CString::new(name).unwrap();
        unsafe { hk_ffi::hk_c_set_name(id, n.as_ptr()) }
    }
    pub fn set_description(&self, id: usize, desc: &str) {
        let d = CString::new(desc).unwrap();
        unsafe { hk_ffi::hk_c_set_description(id, d.as_ptr()) }
    }
    pub fn pair_set_names(&self, id: usize, names: [&str; 2]) {
        let (a, b) = (CString::new(names[0]).unwrap(), CString::new(names[1]).unwrap());
        unsafe { hk_ffi::hk_c_pair_set_names(id, a.as_ptr(), b.as_ptr()) }
    }
    /// `json` : `{"a":[...]}` ; `None` pour un tableau nul.
    pub fn load(&self, id: usize, json: Option<&str>) {
        let j = opt_cstr(json);
        unsafe { hk_ffi::hk_c_load(id, ptr_or_null(&j)) }
    }
    pub fn pair_load(&self, id: usize, json0: Option<&str>, json1: Option<&str>) {
        let (a, b) = (opt_cstr(json0), opt_cstr(json1));
        unsafe { hk_ffi::hk_c_pair_load(id, ptr_or_null(&a), ptr_or_null(&b)) }
    }
    pub fn save(&self, id: usize) -> Option<String> {
        hk_take(unsafe { hk_ffi::hk_c_save(id) })
    }
    pub fn pair_save(&self, id: usize) -> String {
        hk_take(unsafe { hk_ffi::hk_c_pair_save(id) }).unwrap_or_default()
    }
    pub fn load_bindings(&self, id: usize, combos: &[(u32, u32)]) {
        let mods: Vec<u32> = combos.iter().map(|c| c.0).collect();
        let keys: Vec<u32> = combos.iter().map(|c| c.1).collect();
        unsafe { hk_ffi::hk_c_load_bindings(id, mods.as_ptr(), keys.as_ptr(), combos.len()) }
    }
    pub fn ctx_create(&self, json: &str) -> CHotkeyCtx {
        let j = CString::new(json).unwrap();
        CHotkeyCtx(unsafe { hk_ffi::hk_c_ctx_create(j.as_ptr()) })
    }
    pub fn ctx_register(&self, ctx: &CHotkeyCtx, name: &str, desc: &str) -> usize {
        let (n, d) = (CString::new(name).unwrap(), CString::new(desc).unwrap());
        unsafe { hk_ffi::hk_c_ctx_register(ctx.0, n.as_ptr(), d.as_ptr()) }
    }
    pub fn ctx_register_pair(&self, ctx: &CHotkeyCtx, names: [&str; 2], descs: [&str; 2]) -> usize {
        let c: Vec<CString> =
            [names[0], descs[0], names[1], descs[1]].iter().map(|s| CString::new(*s).unwrap()).collect();
        unsafe { hk_ffi::hk_c_ctx_register_pair(ctx.0, c[0].as_ptr(), c[1].as_ptr(), c[2].as_ptr(), c[3].as_ptr()) }
    }
    pub fn ctx_save(&self, ctx: &CHotkeyCtx) -> String {
        hk_take(unsafe { hk_ffi::hk_c_ctx_save(ctx.0) }).unwrap_or_default()
    }
    pub fn ctx_load(&self, ctx: &CHotkeyCtx, json: &str) {
        let j = CString::new(json).unwrap();
        unsafe { hk_ffi::hk_c_ctx_load(ctx.0, j.as_ptr()) }
    }
    pub fn ctx_release(&self, ctx: CHotkeyCtx) {
        unsafe { hk_ffi::hk_c_ctx_release(ctx.0) }
    }
    pub fn inject(&self, mods: u32, key: u32, pressed: bool) {
        unsafe { hk_ffi::hk_c_inject(mods, key, pressed) }
    }
    pub fn set_key(&self, key: u32, down: bool) {
        unsafe { hk_ffi::hk_c_set_key(key, down) }
    }
    pub fn query(&self) {
        unsafe { hk_ffi::hk_c_query() }
    }
    pub fn background_press(&self, enable: bool) {
        unsafe { hk_ffi::hk_c_background_press(enable) }
    }
    pub fn strict(&self, strict: bool) {
        unsafe { hk_ffi::hk_c_strict(strict) }
    }
    pub fn reroute(&self, enable: bool) {
        unsafe { hk_ffi::hk_c_reroute(enable) }
    }
    pub fn router(&self, set: bool) {
        unsafe { hk_ffi::hk_c_router(set) }
    }
    pub fn trigger_routed(&self, id: usize, pressed: bool) {
        unsafe { hk_ffi::hk_c_trigger_routed(id, pressed) }
    }
    pub fn dump(&self) -> String {
        hk_take(unsafe { hk_ffi::hk_c_dump() }).unwrap_or_default()
    }
    pub fn bench_populate(&self, n: usize) {
        unsafe { hk_ffi::hk_c_bench_populate(n) }
    }
    pub fn bench_register_unregister(&self, n: usize) -> usize {
        unsafe { hk_ffi::hk_c_bench_register_unregister(n) }
    }
}

impl Default for CHotkeys {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for CHotkeys {
    fn drop(&mut self) {
        unsafe { hk_ffi::hk_c_free() }
    }
}

#[cfg(windows)]
unsafe extern "C" {
    fn hk_c_virtual_key(key: i32) -> i32;
}

/// `get_virtual_key` d'`obs-windows.c` : code virtuel Windows d'une touche
/// (0 si elle n'en a pas).
#[cfg(windows)]
pub fn virtual_key(key: u32) -> i32 {
    unsafe { hk_c_virtual_key(key as i32) }
}

// ------------------------------------------------------------------ modules

unsafe extern "C" {
    fn tl_c_dump(path: *const c_char) -> *mut c_char;
    fn mod_c_find(bin: *const c_char, data: *const c_char, kind: i32) -> *mut c_char;
    fn mod_c_data_dir(name: *const c_char, data: *const c_char) -> *mut c_char;
    fn mod_c_count(bin: *const c_char, data: *const c_char, kind: i32) -> usize;
    fn tl_c_load(path: *const c_char) -> i32;
}

/// `find_modules_in_path` : nombre de modules (pour les bancs d'essai).
pub fn count_modules(bin: &CStr, data: &CStr, kind: i32) -> usize {
    unsafe { mod_c_count(bin.as_ptr(), data.as_ptr(), kind) }
}

/// `text_lookup_create` puis `text_lookup_destroy`.
pub fn text_lookup_load(path: &CStr) -> bool {
    unsafe { tl_c_load(path.as_ptr()) != 0 }
}

/// `get_plugin_info` sans conversion du chemin (pour les bancs d'essai).
#[cfg(windows)]
pub fn plugin_info_c(path: &CStr) -> bool {
    let mut out = false;
    unsafe { get_plugin_info(path.as_ptr(), &mut out) };
    out
}

/// `text_lookup_create` puis toutes ses entrées, triées :
/// `(clé, valeur)` ; `None` si le C refuse le fichier.
pub fn text_lookup_entries(path: &str) -> Option<Vec<(String, String)>> {
    let p = CString::new(path).unwrap();
    let s = hk_take(unsafe { tl_c_dump(p.as_ptr()) })?;
    let mut out = Vec::new();
    let mut rest = s.strip_prefix("ok\n").expect("marqueur");
    // "len:clé len:valeur\n" (les longueurs sont en octets).
    let take = |rest: &mut &str| -> String {
        let (n, tail) = rest.split_once(':').unwrap();
        let n: usize = n.parse().unwrap();
        let v = tail[..n].to_owned();
        *rest = &tail[n..];
        v
    };
    while !rest.is_empty() {
        let k = take(&mut rest);
        rest = &rest[1..];
        let v = take(&mut rest);
        rest = &rest[1..];
        out.push((k, v));
    }
    out.sort();
    Some(out)
}

/// `find_modules_in_path` : une ligne `nom|binaire|données|type` par module.
pub fn find_modules(bin: &str, data: &str, kind: i32) -> String {
    let (b, d) = (CString::new(bin).unwrap(), CString::new(data).unwrap());
    let s = hk_take(unsafe { mod_c_find(b.as_ptr(), d.as_ptr(), kind) }).unwrap_or_default();
    s.strip_prefix("ok\n").expect("marqueur").to_owned()
}

#[cfg(windows)]
unsafe extern "C" {
    fn get_plugin_info(path: *const c_char, is_obs_plugin: *mut bool);
}

/// `get_plugin_info` (`util/platform-windows.c`) : le fichier exporte-t-il
/// `obs_module_load` ?
#[cfg(windows)]
pub fn plugin_info(path: &str) -> bool {
    let p = CString::new(path).unwrap();
    let mut out = false;
    unsafe { get_plugin_info(p.as_ptr(), &mut out) };
    out
}

/// `make_data_directory`
pub fn module_data_dir(name: &str, data: &str) -> String {
    let (n, d) = (CString::new(name).unwrap(), CString::new(data).unwrap());
    hk_take(unsafe { mod_c_data_dir(n.as_ptr(), d.as_ptr()) }).unwrap_or_default()
}

// ------------------------------------------------------------ audio

mod au_ffi {
    use std::ffi::c_char;
    unsafe extern "C" {
        pub fn au_c_init(sample_rate: u32, speakers: i32, max_buffering_ticks: u32, fixed_buffer: bool);
        pub fn au_c_free();
        pub fn au_c_set_time(t: u64);
        pub fn au_c_connect(mix: usize, clipping: bool) -> bool;
        pub fn au_c_source_create(name: *const c_char) -> i32;
        pub fn au_c_set_channel(channel: u32, src: i32);
        pub fn au_c_set_volume(src: i32, v: f32);
        pub fn au_c_set_muted(src: i32, m: bool);
        pub fn au_c_push_to_mute(src: i32, p: bool);
        pub fn au_c_push_to_talk(src: i32, p: bool);
        pub fn au_c_enable_push_to_mute(src: i32, e: bool);
        pub fn au_c_enable_push_to_talk(src: i32, e: bool);
        pub fn au_c_set_push_delays(src: i32, mute_ms: u64, talk_ms: u64);
        pub fn au_c_set_enabled(src: i32, e: bool);
        pub fn au_c_set_sync_offset(src: i32, o: i64);
        pub fn au_c_set_balance(src: i32, b: f32);
        pub fn au_c_set_force_mono(src: i32, m: bool);
        pub fn au_c_set_mixers(src: i32, m: u32);
        pub fn au_c_set_monitoring_type(src: i32, t: i32);
        pub fn au_c_set_active(src: i32, a: bool);
        pub fn au_c_output(src: i32, planes: *const *const f32, frames: u32, timestamp: u64);
        pub fn au_c_tick(audio_time: u64, prev_time: u64);
        pub fn au_c_capture(mix: usize, clipping: bool, timestamp: *mut u64, out: *mut f32) -> u32;
        pub fn au_c_source_state(src: i32, st: *mut super::AuState);
        pub fn au_c_core_state(total: *mut i32, wait: *mut u64, buffered: *mut u64);
        pub fn au_c_source_input(src: i32, ch: usize, out: *mut f32, max: usize) -> usize;
        pub fn au_c_balance_gains(balance: f32, left: *mut f32, right: *mut f32);
    }
}

/// État d'une source côté C (`struct au_state`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AuState {
    pub audio_ts: u64,
    pub next_audio_ts_min: u64,
    pub next_audio_sys_ts_min: u64,
    pub timing_adjust: u64,
    pub input_size: u64,
    pub last_input_size: u64,
    pub pending: u32,
    pub timing_set: u32,
    pub pending_stop: u32,
    pub actions: u32,
    pub volume: f32,
    pub muted: u32,
}

/// Gains (gauche, droite) de `process_audio_balancing`.
pub fn balance_gains(balance: f32) -> (f32, f32) {
    let (mut l, mut r) = (0.0, 0.0);
    unsafe { au_ffi::au_c_balance_gains(balance, &mut l, &mut r) };
    (l, r)
}

/// Le vrai moteur audio de libobs (obs-audio.c, audio-io.c et l'audio
/// d'obs-source.c), piloté pas à pas avec une horloge factice.
pub struct CAudio {
    _guard: std::sync::MutexGuard<'static, ()>,
    names: Vec<CString>,
    channels: usize,
}

impl CAudio {
    pub fn new(sample_rate: u32, speakers: i32, max_buffering_ticks: u32, fixed_buffer: bool, channels: usize) -> Self {
        let guard = HK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            hk_ffi::hk_c_init();
            au_ffi::au_c_init(sample_rate, speakers, max_buffering_ticks, fixed_buffer);
        }
        Self { _guard: guard, names: Vec::new(), channels }
    }
    pub fn set_time(&self, t: u64) {
        unsafe { au_ffi::au_c_set_time(t) }
    }
    pub fn connect(&self, mix: usize, clipping: bool) -> bool {
        unsafe { au_ffi::au_c_connect(mix, clipping) }
    }
    pub fn create_source(&mut self, name: &str) -> i32 {
        let n = CString::new(name).unwrap();
        let id = unsafe { au_ffi::au_c_source_create(n.as_ptr()) };
        self.names.push(n);
        id
    }
    pub fn set_channel(&self, channel: u32, src: Option<i32>) {
        unsafe { au_ffi::au_c_set_channel(channel, src.unwrap_or(-1)) }
    }
    pub fn set_volume(&self, s: i32, v: f32) {
        unsafe { au_ffi::au_c_set_volume(s, v) }
    }
    pub fn set_muted(&self, s: i32, m: bool) {
        unsafe { au_ffi::au_c_set_muted(s, m) }
    }
    pub fn push_to_mute(&self, s: i32, p: bool) {
        unsafe { au_ffi::au_c_push_to_mute(s, p) }
    }
    pub fn push_to_talk(&self, s: i32, p: bool) {
        unsafe { au_ffi::au_c_push_to_talk(s, p) }
    }
    pub fn enable_push_to_mute(&self, s: i32, e: bool) {
        unsafe { au_ffi::au_c_enable_push_to_mute(s, e) }
    }
    pub fn enable_push_to_talk(&self, s: i32, e: bool) {
        unsafe { au_ffi::au_c_enable_push_to_talk(s, e) }
    }
    pub fn set_push_delays(&self, s: i32, mute_ms: u64, talk_ms: u64) {
        unsafe { au_ffi::au_c_set_push_delays(s, mute_ms, talk_ms) }
    }
    pub fn set_enabled(&self, s: i32, e: bool) {
        unsafe { au_ffi::au_c_set_enabled(s, e) }
    }
    pub fn set_sync_offset(&self, s: i32, o: i64) {
        unsafe { au_ffi::au_c_set_sync_offset(s, o) }
    }
    pub fn set_balance(&self, s: i32, b: f32) {
        unsafe { au_ffi::au_c_set_balance(s, b) }
    }
    pub fn set_force_mono(&self, s: i32, m: bool) {
        unsafe { au_ffi::au_c_set_force_mono(s, m) }
    }
    pub fn set_mixers(&self, s: i32, m: u32) {
        unsafe { au_ffi::au_c_set_mixers(s, m) }
    }
    pub fn set_monitoring_type(&self, s: i32, t: i32) {
        unsafe { au_ffi::au_c_set_monitoring_type(s, t) }
    }
    pub fn set_active(&self, s: i32, a: bool) {
        unsafe { au_ffi::au_c_set_active(s, a) }
    }
    pub fn output(&self, s: i32, planes: &[&[f32]], frames: u32, timestamp: u64) {
        assert!(planes.len() >= self.channels && planes.iter().all(|p| p.len() >= frames as usize));
        let ptrs: Vec<*const f32> = planes.iter().map(|p| p.as_ptr()).collect();
        unsafe { au_ffi::au_c_output(s, ptrs.as_ptr(), frames, timestamp) }
    }
    pub fn tick(&self, audio_time: u64, prev_time: u64) {
        unsafe { au_ffi::au_c_tick(audio_time, prev_time) }
    }
    /// Ce que la sortie (piste, bornée ou non) a reçu au dernier tic :
    /// (appels, horodatage, `channels` plans de 1024 échantillons à la suite).
    pub fn capture(&self, mix: usize, clipping: bool) -> (u32, u64, Vec<f32>) {
        let mut out = vec![0.0f32; self.channels * 1024];
        let mut ts = 0;
        let calls = unsafe { au_ffi::au_c_capture(mix, clipping, &mut ts, out.as_mut_ptr()) };
        (calls, ts, out)
    }
    pub fn source_state(&self, s: i32) -> AuState {
        let mut st = AuState::default();
        unsafe { au_ffi::au_c_source_state(s, &mut st) };
        st
    }
    /// (tics de tampon, tics d'attente, horodatages en attente)
    pub fn core_state(&self) -> (i32, u64, u64) {
        let (mut a, mut b, mut c) = (0, 0, 0);
        unsafe { au_ffi::au_c_core_state(&mut a, &mut b, &mut c) };
        (a, b, c)
    }
    pub fn source_input(&self, s: i32, ch: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; 1000 * 1024];
        let n = unsafe { au_ffi::au_c_source_input(s, ch, out.as_mut_ptr(), out.len()) };
        out.truncate(n);
        out
    }
}

impl Drop for CAudio {
    fn drop(&mut self) {
        unsafe {
            au_ffi::au_c_free();
            hk_ffi::hk_c_free();
        }
    }
}

// ------------------------------------------------------------ faders, vumètres

mod ac_ffi {
    use std::ffi::c_void;
    unsafe extern "C" {
        pub fn ac_c_conv(which: i32, x: f32) -> f32;
        pub fn ac_c_fader_new(kind: i32) -> *mut c_void;
        pub fn ac_c_fader_free(f: *mut c_void);
        pub fn ac_c_fader_op(f: *mut c_void, op: i32, v: f32) -> bool;
        pub fn ac_c_fader_get(f: *mut c_void, out: *mut f32);
        pub fn ac_c_vol_new(kind: i32, peak_type: i32) -> *mut c_void;
        pub fn ac_c_vol_free(v: *mut c_void);
        pub fn ac_c_vol_set_volume(v: *mut c_void, mul: f32);
        pub fn ac_c_vol_process(
            v: *mut c_void,
            planes: *const *const f32,
            nplanes: i32,
            frames: u32,
            silenced: bool,
            magnitude: *mut f32,
            peak: *mut f32,
            input_peak: *mut f32,
        );
    }
}

/// Conversions du C : 0 cubic_def_to_db, 1 cubic_db_to_def, 2 iec_def_to_db,
/// 3 iec_db_to_def, 4 log_def_to_db, 5 log_db_to_def.
pub fn fader_conv(which: i32, x: f32) -> f32 {
    unsafe { ac_ffi::ac_c_conv(which, x) }
}

/// `obs_fader` du C (0 cubique, 1 CEI, 2 logarithmique).
pub struct CFader(*mut std::ffi::c_void);

impl CFader {
    pub fn new(kind: i32) -> Self {
        Self(unsafe { ac_ffi::ac_c_fader_new(kind) })
    }
    /// 0 `set_db`, 1 `set_deflection`, 2 `set_mul`.
    pub fn op(&mut self, op: i32, v: f32) -> bool {
        unsafe { ac_ffi::ac_c_fader_op(self.0, op, v) }
    }
    /// (dB, déflexion, multiplicateur)
    pub fn get(&self) -> [f32; 3] {
        let mut out = [0.0f32; 3];
        unsafe { ac_ffi::ac_c_fader_get(self.0, out.as_mut_ptr()) };
        out
    }
}

impl Drop for CFader {
    fn drop(&mut self) {
        unsafe { ac_ffi::ac_c_fader_free(self.0) }
    }
}

/// `obs_volmeter` du C.
pub struct CVolmeter(*mut std::ffi::c_void);

impl CVolmeter {
    /// `peak_type` : 0 crête échantillon, 1 crête vraie.
    pub fn new(kind: i32, peak_type: i32) -> Self {
        Self(unsafe { ac_ffi::ac_c_vol_new(kind, peak_type) })
    }
    pub fn set_volume(&mut self, mul: f32) {
        unsafe { ac_ffi::ac_c_vol_set_volume(self.0, mul) }
    }
    /// (moyenne quadratique, crête, crête d'entrée) en dB, 8 canaux.
    pub fn process(&mut self, planes: &[&[f32]], frames: u32, silenced: bool) -> [[f32; 8]; 3] {
        assert!(planes.len() <= 8 && planes.iter().all(|p| p.len() >= frames as usize));
        let ptrs: Vec<*const f32> = planes.iter().map(|p| p.as_ptr()).collect();
        let mut out = [[0.0f32; 8]; 3];
        let [m, p, i] = &mut out;
        unsafe {
            ac_ffi::ac_c_vol_process(
                self.0,
                ptrs.as_ptr(),
                planes.len() as i32,
                frames,
                silenced,
                m.as_mut_ptr(),
                p.as_mut_ptr(),
                i.as_mut_ptr(),
            )
        };
        out
    }
}

impl Drop for CVolmeter {
    fn drop(&mut self) {
        unsafe { ac_ffi::ac_c_vol_free(self.0) }
    }
}

// ------------------------------------------------------------ filtres audio

mod flt_ffi {
    use std::ffi::{c_char, c_void};
    macro_rules! filter_fns {
        ($($new:ident $update:ident $filter:ident $free:ident;)*) => {
            unsafe extern "C" {
                $(
                    pub fn $new(json: *const c_char, rate: u32, channels: usize) -> *mut c_void;
                    pub fn $update(f: *mut c_void, json: *const c_char, rate: u32, channels: usize);
                    pub fn $filter(f: *mut c_void, planes: *mut *mut f32, nplanes: usize, frames: u32);
                    pub fn $free(f: *mut c_void);
                )*
            }
        };
    }
    filter_fns! {
        flt_c_gain_new flt_c_gain_update flt_c_gain_filter flt_c_gain_free;
        flt_c_invert_new flt_c_invert_update flt_c_invert_filter flt_c_invert_free;
        flt_c_gate_new flt_c_gate_update flt_c_gate_filter flt_c_gate_free;
        flt_c_compressor_new flt_c_compressor_update flt_c_compressor_filter flt_c_compressor_free;
        flt_c_limiter_new flt_c_limiter_update flt_c_limiter_filter flt_c_limiter_free;
        flt_c_expander_new flt_c_expander_update flt_c_expander_filter flt_c_expander_free;
        flt_c_upward_new flt_c_upward_update flt_c_upward_filter flt_c_upward_free;
        flt_c_eq_new flt_c_eq_update flt_c_eq_filter flt_c_eq_free;
        flt_c_ns_new flt_c_ns_update flt_c_ns_filter flt_c_ns_free;
    }
    unsafe extern "C" {
        pub fn flt_c_compressor_tick(f: *mut c_void);
        pub fn flt_c_sidechain_capture(planes: *const *const f32, nplanes: usize, frames: u32, muted: bool);
        #[allow(clippy::too_many_arguments)]
        pub fn flt_c_ns_packet(
            f: *mut c_void,
            planes: *mut *mut f32,
            nplanes: usize,
            frames: u32,
            ts: u64,
            out: *mut *mut f32,
            out_frames: *mut u32,
            out_ts: *mut u64,
        ) -> i32;
    }
}

type FltNew = unsafe extern "C" fn(*const std::ffi::c_char, u32, usize) -> *mut std::ffi::c_void;
type FltUpdate = unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, u32, usize);
type FltFilter = unsafe extern "C" fn(*mut std::ffi::c_void, *mut *mut f32, usize, u32);
type FltFree = unsafe extern "C" fn(*mut std::ffi::c_void);

/// Un filtre audio d'obs-filters, compilé depuis le C d'OBS.
pub struct CFilter {
    ptr: *mut std::ffi::c_void,
    update: FltUpdate,
    filter: FltFilter,
    free: FltFree,
    rate: u32,
    channels: usize,
}

impl CFilter {
    /// `id` : identifiant OBS du filtre ; `json` : ses réglages enregistrés.
    pub fn new(id: &str, json: &str, rate: u32, channels: usize) -> Option<Self> {
        use flt_ffi::*;
        let (new, update, filter, free): (FltNew, FltUpdate, FltFilter, FltFree) = match id {
            "gain_filter" => (flt_c_gain_new, flt_c_gain_update, flt_c_gain_filter, flt_c_gain_free),
            "invert_polarity_filter" => (flt_c_invert_new, flt_c_invert_update, flt_c_invert_filter, flt_c_invert_free),
            "noise_gate_filter" => (flt_c_gate_new, flt_c_gate_update, flt_c_gate_filter, flt_c_gate_free),
            "compressor_filter" => {
                (flt_c_compressor_new, flt_c_compressor_update, flt_c_compressor_filter, flt_c_compressor_free)
            }
            "limiter_filter" => (flt_c_limiter_new, flt_c_limiter_update, flt_c_limiter_filter, flt_c_limiter_free),
            "expander_filter" => {
                (flt_c_expander_new, flt_c_expander_update, flt_c_expander_filter, flt_c_expander_free)
            }
            "upward_compressor_filter" => {
                (flt_c_upward_new, flt_c_upward_update, flt_c_upward_filter, flt_c_upward_free)
            }
            "basic_eq_filter" => (flt_c_eq_new, flt_c_eq_update, flt_c_eq_filter, flt_c_eq_free),
            "noise_suppress_filter_v2" => (flt_c_ns_new, flt_c_ns_update, flt_c_ns_filter, flt_c_ns_free),
            _ => return None,
        };
        let json = std::ffi::CString::new(json).ok()?;
        let ptr = unsafe { new(json.as_ptr(), rate, channels) };
        Some(Self { ptr, update, filter, free, rate, channels })
    }

    pub fn update(&mut self, json: &str) {
        let json = std::ffi::CString::new(json).expect("JSON sans octet nul");
        unsafe { (self.update)(self.ptr, json.as_ptr(), self.rate, self.channels) }
    }

    /// Traite les plans en place (`frames` échantillons chacun).
    pub fn filter(&mut self, planes: &mut [Vec<f32>], frames: u32) {
        assert!(planes.len() <= 8 && planes.iter().all(|p| p.len() >= frames as usize));
        let mut ptrs: Vec<*mut f32> = planes.iter_mut().map(|p| p.as_mut_ptr()).collect();
        unsafe { (self.filter)(self.ptr, ptrs.as_mut_ptr(), ptrs.len(), frames) }
    }
}

impl CFilter {
    /// Suppression du bruit seulement : un paquet horodaté ; `None` quand
    /// le filtre retient l'audio, sinon (plans, échantillons, horodatage).
    pub fn filter_packet(&mut self, planes: &mut [Vec<f32>], frames: u32, ts: u64) -> Option<(Vec<Vec<f32>>, u64)> {
        assert!(planes.len() <= 8 && planes.iter().all(|p| p.len() >= frames as usize));
        let mut ptrs: Vec<*mut f32> = planes.iter_mut().map(|p| p.as_mut_ptr()).collect();
        let mut out = [std::ptr::null_mut::<f32>(); 8];
        let (mut out_frames, mut out_ts) = (0u32, 0u64);
        let r = unsafe {
            flt_ffi::flt_c_ns_packet(
                self.ptr,
                ptrs.as_mut_ptr(),
                ptrs.len(),
                frames,
                ts,
                out.as_mut_ptr(),
                &mut out_frames,
                &mut out_ts,
            )
        };
        if r == 0 {
            return None;
        }
        let planes = out
            .iter()
            .take(self.channels)
            .map(|&p| {
                if out_frames == 0 || p.is_null() {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(p, out_frames as usize) }.to_vec()
                }
            })
            .collect();
        Some((planes, out_ts))
    }
}

impl CFilter {
    /// Compresseur seulement : `compressor_tick` (recherche de la source
    /// de la chaîne latérale).
    pub fn compressor_tick(&mut self) {
        unsafe { flt_ffi::flt_c_compressor_tick(self.ptr) }
    }
}

/// Audio de la source « Micro » vers le compresseur C qui l'écoute.
pub fn c_sidechain_capture(planes: &[&[f32]], frames: u32, muted: bool) {
    assert!(planes.len() <= 8 && planes.iter().all(|p| p.len() >= frames as usize));
    let ptrs: Vec<*const f32> = planes.iter().map(|p| p.as_ptr()).collect();
    unsafe { flt_ffi::flt_c_sidechain_capture(ptrs.as_ptr(), ptrs.len(), frames, muted) }
}

impl Drop for CFilter {
    fn drop(&mut self) {
        unsafe { (self.free)(self.ptr) }
    }
}
