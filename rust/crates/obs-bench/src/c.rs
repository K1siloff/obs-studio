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
