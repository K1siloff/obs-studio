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
