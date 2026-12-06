//! Hôte VST 2.x d'`obs-vst` (`VSTPlugin.cpp`, `VSTPlugin-win.cpp`,
//! `EditorWidget-win.cpp`) : charge un plug-in, lui fait traiter l'audio
//! par blocs de 512 échantillons, lit et rend son état (« chunk ») et
//! ouvre son interface dans une fenêtre.
//!
//! Le traitement se fait sur le fil audio ; l'interface, sur le fil qui
//! pompe les messages de Windows (celui de l'application).

use std::ffi::c_void;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};

/// `BLOCK_SIZE`
pub const BLOCK_SIZE: usize = 512;
/// `MAX_AV_PLANES`
const MAX_AV_PLANES: usize = 8;

const K_EFFECT_MAGIC: i32 = i32::from_be_bytes(*b"VstP");

const EFF_OPEN: i32 = 0;
const EFF_CLOSE: i32 = 1;
const EFF_SET_SAMPLE_RATE: i32 = 10;
const EFF_SET_BLOCK_SIZE: i32 = 11;
const EFF_MAINS_CHANGED: i32 = 12;
const EFF_EDIT_GET_RECT: i32 = 13;
const EFF_EDIT_OPEN: i32 = 14;
const EFF_EDIT_CLOSE: i32 = 15;
const EFF_IDENTIFY: i32 = 22;
const EFF_GET_CHUNK: i32 = 23;
const EFF_SET_CHUNK: i32 = 24;
const EFF_GET_EFFECT_NAME: i32 = 45;
const EFF_GET_VENDOR_STRING: i32 = 47;

const EFF_FLAGS_HAS_EDITOR: i32 = 1;
const EFF_FLAGS_CAN_REPLACING: i32 = 1 << 4;
const EFF_FLAGS_PROGRAM_CHUNKS: i32 = 1 << 5;
const EFF_FLAGS_IS_SYNTH: i32 = 1 << 8;

const AUDIO_MASTER_VERSION: i32 = 1;
const AUDIO_MASTER_GET_TIME: i32 = 7;
const AUDIO_MASTER_SIZE_WINDOW: i32 = 15;
const AUDIO_MASTER_GET_SAMPLE_RATE: i32 = 16;
const AUDIO_MASTER_WILL_REPLACE_OR_ACCUMULATE: i32 = 22;
const AUDIO_MASTER_GET_CURRENT_PROCESS_LEVEL: i32 = 23;
const AUDIO_MASTER_GET_VENDOR_STRING: i32 = 32;

const K_VST_TRANSPORT_PLAYING: i32 = 1 << 1;
const K_VST_NANOS_VALID: i32 = 1 << 8;
const K_VST_TEMPO_VALID: i32 = 1 << 10;

type Dispatcher = unsafe extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;
type ProcessFn = unsafe extern "C" fn(*mut AEffect, *mut *mut f32, *mut *mut f32, i32);
type SetParameter = unsafe extern "C" fn(*mut AEffect, i32, f32);
type GetParameter = unsafe extern "C" fn(*mut AEffect, i32) -> f32;
type HostCallback = unsafe extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;
#[cfg(windows)]
type MainFn = unsafe extern "C" fn(HostCallback) -> *mut AEffect;

/// `AEffect` (disposition de `aeffectx.h`).
#[repr(C)]
struct AEffect {
    magic: i32,
    dispatcher: Option<Dispatcher>,
    process: Option<ProcessFn>,
    set_parameter: Option<SetParameter>,
    get_parameter: Option<GetParameter>,
    num_programs: i32,
    num_params: i32,
    num_inputs: i32,
    num_outputs: i32,
    flags: i32,
    ptr1: *mut c_void,
    ptr2: *mut c_void,
    initial_delay: i32,
    empty3a: i32,
    empty3b: i32,
    unknown_float: f32,
    ptr3: *mut c_void,
    user: *mut c_void,
    unique_id: i32,
    version: i32,
    process_replacing: Option<ProcessFn>,
}

/// `VstTimeInfo`
#[repr(C)]
#[derive(Default)]
struct VstTimeInfo {
    sample_pos: f64,
    sample_rate: f64,
    nano_seconds: f64,
    ppq_pos: f64,
    tempo: f64,
    bar_start_pos: f64,
    cycle_start_pos: f64,
    cycle_end_pos: f64,
    time_sig_numerator: i32,
    time_sig_denominator: i32,
    smpte_offset: i32,
    smpte_frame_rate: i32,
    samples_to_next_clock: i32,
    flags: i32,
}

/// `VstRect`
#[repr(C)]
struct VstRect {
    top: i16,
    left: i16,
    bottom: i16,
    right: i16,
}

/// Ce que le rappel de l'hôte lit : `effect->user` pointe ici.
struct Host {
    time: std::cell::UnsafeCell<VstTimeInfo>,
    /// `mTimeInfo.sampleRate`, en bits de `f64`.
    sample_rate: AtomicU64,
    /// Cadre de l'interface ouverte (0 sans interface).
    frame: AtomicIsize,
    /// Le cadre a reçu `WM_CLOSE` : l'application ferme l'interface.
    close_requested: AtomicBool,
}

/// `os_gettime_ns` : horloge monotone (compteur de performance).
fn gettime_ns() -> u64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
        let (mut c, mut f) = (0i64, 0i64);
        // SAFETY : deux entiers locaux.
        unsafe {
            QueryPerformanceCounter(&mut c);
            QueryPerformanceFrequency(&mut f);
        }
        if f > 0 {
            return (c as f64 * (1_000_000_000.0 / f as f64)) as u64;
        }
    }
    0
}

/// `hostCallback_static`
unsafe extern "C" fn host_callback(
    effect: *mut AEffect,
    opcode: i32,
    index: i32,
    value: isize,
    ptr: *mut c_void,
    _opt: f32,
) -> isize {
    // SAFETY : `user` vaut nul ou l'adresse de notre `Host`, qui vit tant
    // que le plug-in est chargé.
    let host = unsafe {
        if effect.is_null() || (*effect).user.is_null() { None } else { Some(&*((*effect).user as *const Host)) }
    };
    match opcode {
        AUDIO_MASTER_VERSION => 2400,
        AUDIO_MASTER_GET_CURRENT_PROCESS_LEVEL => 1,
        AUDIO_MASTER_WILL_REPLACE_OR_ACCUMULATE => 1,
        AUDIO_MASTER_GET_SAMPLE_RATE => {
            host.map_or(0, |h| f64::from_bits(h.sample_rate.load(Ordering::Relaxed)) as isize)
        }
        AUDIO_MASTER_GET_VENDOR_STRING => {
            if !ptr.is_null() {
                // SAFETY : le plug-in donne un tampon d'au moins 64 octets
                // (`kVstMaxVendorStrLen`) ; `strncpy(ptr, "OBS Studio", 11)`.
                unsafe { std::ptr::copy_nonoverlapping(c"OBS Studio".as_ptr(), ptr.cast(), 11) };
            }
            1
        }
        AUDIO_MASTER_GET_TIME => match host {
            Some(h) => {
                let t = h.time.get();
                // SAFETY : la structure vit dans `Host` ; le plug-in la lit.
                unsafe { (*t).nano_seconds = (gettime_ns() / 1_000_000) as f64 };
                t as isize
            }
            None => 0,
        },
        // index : largeur, value : hauteur.
        AUDIO_MASTER_SIZE_WINDOW => {
            if let Some(h) = host {
                let frame = h.frame.load(Ordering::Relaxed);
                if frame != 0 {
                    size_frame(frame, index, value as i32);
                }
            }
            1
        }
        _ => 0,
    }
}

/// Tampons du traitement (`inputs`, `outputs`, `channelrefs`).
struct Buffers {
    inputs: Vec<Vec<f32>>,
    outputs: Vec<Vec<f32>>,
    refs: Vec<*mut f32>,
    outs: Vec<*mut f32>,
}

/// Un plug-in VST 2 chargé et prêt (`effectReady`).
pub struct Effect {
    #[cfg(windows)]
    lib: windows_sys::Win32::Foundation::HMODULE,
    effect: *mut AEffect,
    host: Box<Host>,
    path: String,
    /// `effectName`
    pub name: String,
    /// `vendorString`
    pub vendor: String,
    buffers: Mutex<Buffers>,
    editor: Mutex<Option<isize>>,
}

// SAFETY : le plug-in est appelé du fil audio (traitement, sous le verrou
// des tampons) et du fil de l'interface (interface, état), comme dans OBS.
unsafe impl Send for Effect {}
// SAFETY : voir ci-dessus.
unsafe impl Sync for Effect {}

impl Effect {
    fn aeffect(&self) -> &AEffect {
        // SAFETY : non nul tant que l'effet existe.
        unsafe { &*self.effect }
    }

    fn dispatch(&self, opcode: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
        match self.aeffect().dispatcher {
            // SAFETY : fonction du plug-in, avec son propre `AEffect`.
            Some(d) => unsafe { d(self.effect, opcode, index, value, ptr, opt) },
            None => 0,
        }
    }

    /// `loadEffectFromPath` : charge le plug-in, l'ouvre et le règle à
    /// `sample_rate` (blocs de 512, `effMainsChanged` 1).
    #[cfg(windows)]
    pub fn load(path: &str, sample_rate: f64) -> Result<Effect, String> {
        use windows_sys::Win32::Foundation::FreeLibrary;
        use windows_sys::Win32::Foundation::{ERROR_BAD_EXE_FORMAT, GetLastError};
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

        let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        // SAFETY : chemin terminé par un zéro.
        let lib = unsafe { LoadLibraryW(wide.as_ptr()) };
        if lib.is_null() {
            // SAFETY : sans argument.
            let code = unsafe { GetLastError() };
            return Err(if code == ERROR_BAD_EXE_FORMAT {
                "bibliothèque d'une autre architecture (plug-in 32 bits ?)".to_owned()
            } else {
                format!("chargement impossible (erreur {code})")
            });
        }
        // SAFETY : noms terminés par un zéro, module ouvert.
        let main = unsafe {
            [&b"VSTPluginMain\0"[..], b"VstPluginMain()\0", b"main\0"]
                .iter()
                .find_map(|n| GetProcAddress(lib, n.as_ptr()))
        };
        let Some(main) = main else {
            // SAFETY : module ouvert ci-dessus.
            unsafe { FreeLibrary(lib) };
            return Err("point d'entrée VST introuvable (pas un plug-in VST 2 ?)".into());
        };
        // SAFETY : point d'entrée VST 2 (`vstPluginMain`).
        let main: MainFn = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, MainFn>(main) };
        // SAFETY : le plug-in rend son `AEffect` ou nul.
        let effect = unsafe { main(host_callback) };
        if effect.is_null() {
            // SAFETY : module ouvert ci-dessus.
            unsafe { FreeLibrary(lib) };
            return Err("le plug-in refuse de se créer".into());
        }
        let host = Box::new(Host {
            time: std::cell::UnsafeCell::new(VstTimeInfo::default()),
            sample_rate: AtomicU64::new(sample_rate.to_bits()),
            frame: AtomicIsize::new(0),
            close_requested: AtomicBool::new(false),
        });
        // SAFETY : `AEffect` rendu par le plug-in.
        unsafe { (*effect).user = (&*host as *const Host).cast_mut().cast() };
        let mut e = Effect {
            lib,
            effect,
            host,
            path: path.to_owned(),
            name: String::new(),
            vendor: String::new(),
            buffers: Mutex::new(Buffers {
                inputs: Vec::new(),
                outputs: Vec::new(),
                refs: Vec::new(),
                outs: Vec::new(),
            }),
            editor: Mutex::new(None),
        };
        e.open(sample_rate)?;
        Ok(e)
    }

    #[cfg(not(windows))]
    pub fn load(_path: &str, _sample_rate: f64) -> Result<Effect, String> {
        Err("les plug-ins VST 2 ne sont pris en charge que sous Windows".into())
    }

    /// Suite de `loadEffectFromPath`, une fois l'`AEffect` créé.
    fn open(&mut self, sample_rate: f64) -> Result<(), String> {
        let a = self.aeffect();
        if a.magic != K_EFFECT_MAGIC {
            // Rien n'est appelé sur un `AEffect` douteux.
            self.effect_magic_bad();
            return Err("nombre magique incorrect (pas un plug-in VST 2)".into());
        }
        let maxchans = a.num_inputs.max(a.num_outputs);
        if !(0..=256).contains(&maxchans) {
            return Err("nombre de canaux invalide".into());
        }
        let n = maxchans as usize;
        {
            let b = self.buffers.get_mut().unwrap_or_else(|e| e.into_inner());
            b.inputs = vec![vec![0.0; BLOCK_SIZE]; n];
            b.outputs = vec![vec![0.0; BLOCK_SIZE]; n];
            b.refs = vec![std::ptr::null_mut(); n];
            b.outs = vec![std::ptr::null_mut(); n];
        }
        let mut name = [0u8; 64];
        let mut vendor = [0u8; 64];
        self.dispatch(EFF_GET_EFFECT_NAME, 0, 0, name.as_mut_ptr().cast(), 0.0);
        self.dispatch(EFF_GET_VENDOR_STRING, 0, 0, vendor.as_mut_ptr().cast(), 0.0);
        let cstr = |b: &[u8]| {
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            String::from_utf8_lossy(&b[..end]).into_owned()
        };
        self.name = cstr(&name);
        self.vendor = cstr(&vendor);
        let flags = self.aeffect().flags;
        if flags & EFF_FLAGS_IS_SYNTH != 0 || flags & EFF_FLAGS_CAN_REPLACING == 0 {
            return Err("le plug-in ne traite pas l'audio en place (instrument, ou sans `processReplacing`)".into());
        }
        self.dispatch(EFF_IDENTIFY, 0, 0, std::ptr::null_mut(), 0.0);
        self.dispatch(EFF_OPEN, 0, 0, std::ptr::null_mut(), 0.0);
        // SAFETY : personne d'autre n'a encore l'effet.
        unsafe {
            *self.host.time.get() = VstTimeInfo {
                sample_rate,
                nano_seconds: (gettime_ns() / 1_000_000) as f64,
                tempo: 120.0,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
                flags: K_VST_TEMPO_VALID | K_VST_NANOS_VALID | K_VST_TRANSPORT_PLAYING,
                ..VstTimeInfo::default()
            };
        }
        self.host.sample_rate.store(sample_rate.to_bits(), Ordering::Relaxed);
        self.dispatch(EFF_SET_SAMPLE_RATE, 0, 0, std::ptr::null_mut(), sample_rate as f32);
        self.dispatch(EFF_SET_BLOCK_SIZE, 0, BLOCK_SIZE as isize, std::ptr::null_mut(), 0.0);
        self.dispatch(EFF_MAINS_CHANGED, 0, 1, std::ptr::null_mut(), 0.0);
        Ok(())
    }

    /// Un `AEffect` au mauvais nombre magique n'est plus touché, même à la
    /// fermeture.
    fn effect_magic_bad(&mut self) {
        self.effect = std::ptr::null_mut();
    }

    /// Chemin chargé (`getEffectPath`).
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn has_editor(&self) -> bool {
        self.aeffect().flags & EFF_FLAGS_HAS_EDITOR != 0
    }

    pub fn sample_rate(&self) -> f64 {
        f64::from_bits(self.host.sample_rate.load(Ordering::Relaxed))
    }

    /// Fréquence de la tranche audio, quand elle n'est pas celle du
    /// chargement : `effMainsChanged` 0, `effSetSampleRate`, puis 1.
    pub fn set_sample_rate(&self, rate: f64) {
        if self.sample_rate() == rate {
            return;
        }
        let _b = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
        self.dispatch(EFF_MAINS_CHANGED, 0, 0, std::ptr::null_mut(), 0.0);
        self.host.sample_rate.store(rate.to_bits(), Ordering::Relaxed);
        // SAFETY : champ simple lu par le plug-in.
        unsafe { (*self.host.time.get()).sample_rate = rate };
        self.dispatch(EFF_SET_SAMPLE_RATE, 0, 0, std::ptr::null_mut(), rate as f32);
        self.dispatch(EFF_MAINS_CHANGED, 0, 1, std::ptr::null_mut(), 0.0);
    }

    /// `VSTPlugin::process` : en place, par blocs de 512 ; les sorties
    /// sont remises à zéro avant chaque bloc et seules celles que le
    /// plug-in produit sont recopiées.
    pub fn process(&self, planes: &mut [&mut [f32]], frames: usize) {
        let Some(process) = self.aeffect().process_replacing else { return };
        let mut guard = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
        let b = &mut *guard;
        let n = b.inputs.len();
        if n == 0 || frames == 0 {
            return;
        }
        let num_outputs = self.aeffect().num_outputs.max(0) as usize;
        let passes = frames.div_ceil(BLOCK_SIZE);
        let extra = frames % BLOCK_SIZE;
        for pass in 0..passes {
            let count = if pass == passes - 1 && extra != 0 { extra } else { BLOCK_SIZE };
            for o in &mut b.outputs {
                o.fill(0.0);
            }
            for d in 0..n {
                b.refs[d] = match planes.get_mut(d) {
                    Some(p) if d < MAX_AV_PLANES && p.len() >= pass * BLOCK_SIZE + count => {
                        // SAFETY : dans le plan (longueur vérifiée).
                        unsafe { p.as_mut_ptr().add(pass * BLOCK_SIZE) }
                    }
                    _ => b.inputs[d].as_mut_ptr(),
                };
                b.outs[d] = b.outputs[d].as_mut_ptr();
            }
            // SAFETY : `n` tampons d'entrée et de sortie d'au moins `count`
            // échantillons.
            unsafe { process(self.effect, b.refs.as_mut_ptr(), b.outs.as_mut_ptr(), count as i32) };
            for c in 0..num_outputs.min(MAX_AV_PLANES).min(n) {
                if c < planes.len() && b.refs[c] != b.inputs[c].as_mut_ptr() {
                    // SAFETY : `refs[c]` pointe dans le plan `c`, `count`
                    // échantillons disponibles ; tampons distincts.
                    unsafe { std::ptr::copy_nonoverlapping(b.outputs[c].as_ptr(), b.refs[c], count) };
                }
            }
        }
    }

    /// `getChunk` : l'état du plug-in (`effGetChunk` d'un programme), ou
    /// ses paramètres en flottants.
    pub fn chunk(&self) -> Vec<u8> {
        let a = self.aeffect();
        if a.flags & EFF_FLAGS_PROGRAM_CHUNKS != 0 {
            let mut buf: *mut c_void = std::ptr::null_mut();
            let size = self.dispatch(EFF_GET_CHUNK, 1, 0, (&mut buf as *mut *mut c_void).cast(), 0.0);
            if buf.is_null() || size <= 0 {
                return Vec::new();
            }
            // SAFETY : tampon du plug-in de `size` octets.
            unsafe { std::slice::from_raw_parts(buf.cast::<u8>(), size as usize).to_vec() }
        } else {
            let Some(get) = a.get_parameter else { return Vec::new() };
            (0..a.num_params)
                // SAFETY : rang dans `numParams`.
                .flat_map(|i| unsafe { get(self.effect, i) }.to_le_bytes())
                .collect()
        }
    }

    /// `setChunk`
    pub fn set_chunk(&self, data: &[u8]) {
        let a = self.aeffect();
        if a.flags & EFF_FLAGS_PROGRAM_CHUNKS != 0 {
            let mut copy = data.to_vec();
            self.dispatch(EFF_SET_CHUNK, 1, copy.len() as isize, copy.as_mut_ptr().cast(), 0.0);
        } else {
            let params: Vec<f32> = data.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
            if params.len() != a.num_params.max(0) as usize {
                return;
            }
            let Some(set) = a.set_parameter else { return };
            for (i, v) in params.into_iter().enumerate() {
                // SAFETY : rang dans `numParams`.
                unsafe { set(self.effect, i as i32, v) };
            }
        }
    }

    /// `numParams`
    pub fn num_params(&self) -> i32 {
        self.aeffect().num_params
    }

    /// `getParameter` (valeur entre 0 et 1).
    pub fn parameter(&self, i: i32) -> Option<f32> {
        let get = self.aeffect().get_parameter?;
        // SAFETY : rang vérifié.
        (0..self.num_params()).contains(&i).then(|| unsafe { get(self.effect, i) })
    }

    /// `setParameter`
    pub fn set_parameter(&self, i: i32, v: f32) {
        if let Some(set) = self.aeffect().set_parameter
            && (0..self.num_params()).contains(&i)
        {
            // SAFETY : rang vérifié.
            unsafe { set(self.effect, i, v) };
        }
    }

    pub fn is_editor_open(&self) -> bool {
        self.editor.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// `openEditor` : l'interface du plug-in dans une fenêtre à sa taille.
    /// À appeler du fil de l'interface.
    pub fn open_editor(&self, title: &str) -> Result<(), String> {
        if !self.has_editor() {
            return Err("ce plug-in n'a pas d'interface graphique".into());
        }
        let mut ed = self.editor.lock().unwrap_or_else(|e| e.into_inner());
        if ed.is_some() {
            return Ok(());
        }
        let frame = create_frame(title, &self.host)?;
        self.host.close_requested.store(false, Ordering::Relaxed);
        self.host.frame.store(frame, Ordering::Relaxed);
        self.dispatch(EFF_EDIT_OPEN, 0, 0, frame as *mut c_void, 0.0);
        let mut rect: *mut VstRect = std::ptr::null_mut();
        self.dispatch(EFF_EDIT_GET_RECT, 0, 0, (&mut rect as *mut *mut VstRect).cast(), 0.0);
        let (w, h) = if rect.is_null() {
            (300, 300)
        } else {
            // SAFETY : rectangle rendu par le plug-in.
            let r = unsafe { &*rect };
            (i32::from(r.right) - i32::from(r.left), i32::from(r.bottom) - i32::from(r.top))
        };
        size_frame(frame, w, h);
        show_frame(frame);
        *ed = Some(frame);
        Ok(())
    }

    /// La fenêtre a été fermée par sa croix : l'interface se ferme
    /// (`onEditorClosed`). Vrai si c'est arrivé depuis l'appel précédent.
    pub fn poll_editor(&self) -> bool {
        if self.host.close_requested.swap(false, Ordering::Relaxed) {
            self.close_editor();
            return true;
        }
        false
    }

    /// `closeEditor` puis `onEditorClosed` : `effEditClose`, puis la
    /// fenêtre est détruite. À appeler du fil de l'interface.
    pub fn close_editor(&self) {
        let Some(frame) = self.editor.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        self.host.frame.store(0, Ordering::Relaxed);
        self.dispatch(EFF_EDIT_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
        destroy_frame(frame);
    }

    /// Fenêtre de l'interface ouverte (poignée), pour les essais.
    pub fn editor_window(&self) -> Option<isize> {
        *self.editor.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for Effect {
    /// `unloadEffect` puis `unloadLibrary`.
    fn drop(&mut self) {
        self.close_editor_on_drop();
        if !self.effect.is_null() {
            self.dispatch(EFF_MAINS_CHANGED, 0, 0, std::ptr::null_mut(), 0.0);
            self.dispatch(EFF_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
        }
        #[cfg(windows)]
        // SAFETY : module ouvert par `load`, plus utilisé.
        unsafe {
            windows_sys::Win32::Foundation::FreeLibrary(self.lib);
        }
    }
}

impl Effect {
    fn close_editor_on_drop(&mut self) {
        if self.effect.is_null() {
            return;
        }
        self.close_editor();
    }
}

/// `MD5` du fichier en hexadécimal minuscule (`getFileMD5`) ; vide si le
/// fichier ne s'ouvre pas.
pub fn file_md5(path: &str) -> String {
    match std::fs::read(path) {
        Ok(b) => md5(&b).iter().map(|x| format!("{x:02x}")).collect(),
        Err(_) => String::new(),
    }
}

/// MD5 (RFC 1321).
pub fn md5(data: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14,
        20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6,
        10, 15, 21,
    ];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32).collect();
    let mut st = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_le_bytes());
    for block in msg.as_chunks::<64>().0 {
        let m: Vec<u32> = block.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        let [mut a, mut b, mut c, mut d] = st;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f2.rotate_left(S[i]));
        }
        st[0] = st[0].wrapping_add(a);
        st[1] = st[1].wrapping_add(b);
        st[2] = st[2].wrapping_add(c);
        st[3] = st[3].wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, w) in st.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

/// `fill_out_plugins` : `(nom, chemin)` des plug-ins des dossiers VST
/// habituels, triés comme OBS (« nom=chemin », unités UTF-16).
pub fn scan() -> Vec<(String, String)> {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let dirs = [
        format!("{}/Steinberg/VstPlugins/", env("ProgramFiles")),
        format!("{}/Steinberg/Shared Components/", env("CommonProgramFiles")),
        format!("{}/VST2", env("CommonProgramFiles")),
        format!("{}/Steinberg/VST2", env("CommonProgramFiles")),
        format!("{}/VSTPlugins/", env("CommonProgramFiles")),
        format!("{}/VSTPlugins/", env("ProgramFiles")),
    ];
    let mut list: Vec<String> = Vec::new();
    for d in dirs {
        // `QDir` : séparateurs `/`, sans barre finale.
        let mut dir = d.replace('\\', "/");
        while dir.len() > 1 && dir.ends_with('/') {
            dir.pop();
        }
        let mut seen = std::collections::HashSet::new();
        walk(Path::new(&dir), &dir, &mut list, &mut seen);
    }
    list.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    list.into_iter()
        .map(|s| {
            let i = s.find('=').unwrap_or(s.len());
            (s[..i].to_owned(), s.get(i + 1..).unwrap_or_default().to_owned())
        })
        .collect()
}

/// `QDirIterator` récursif (liens suivis) avec le filtre `*.dll`.
fn walk(dir: &Path, shown: &str, out: &mut Vec<String>, seen: &mut std::collections::HashSet<std::path::PathBuf>) {
    let Ok(canon) = std::fs::canonicalize(dir) else { return };
    if !seen.insert(canon) {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = format!("{shown}/{name}");
        let is_dir = std::fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(false);
        if is_dir {
            walk(&e.path(), &path, out, seen);
        } else if name.to_lowercase().ends_with(".dll") {
            out.push(format!("{}={path}", remove_ci(&name, ".dll")));
        }
    }
}

/// `QString::remove(s, Qt::CaseInsensitive)` : toutes les occurrences.
fn remove_ci(name: &str, pat: &str) -> String {
    let lower = name.to_lowercase();
    if lower.len() != name.len() {
        return name.replace(pat, "");
    }
    let mut out = String::new();
    let mut i = 0;
    while i < name.len() {
        if lower[i..].starts_with(pat) {
            i += pat.len();
        } else {
            let c = name[i..].chars().next().unwrap_or_default();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

// ------------------------------------------------------------- fenêtre

/// Croix de la fenêtre de l'interface (`WM_CLOSE`), comme un clic.
pub fn send_close(frame: isize) {
    #[cfg(windows)]
    // SAFETY : message envoyé à une fenêtre de ce fil.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CLOSE};
        SendMessageW(frame as _, WM_CLOSE, 0, 0);
    }
    #[cfg(not(windows))]
    let _ = frame;
}

/// La fenêtre existe et se voit.
pub fn frame_visible(frame: isize) -> bool {
    #[cfg(windows)]
    // SAFETY : simple lecture d'état.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, IsWindowVisible};
        IsWindow(frame as _) != 0 && IsWindowVisible(frame as _) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = frame;
        false
    }
}

#[cfg(windows)]
const FRAME_CLASS: &str = "Minimal VST host - Guest VST Window Frame";

#[cfg(windows)]
unsafe extern "system" fn frame_proc(
    h: windows_sys::Win32::Foundation::HWND,
    m: u32,
    w: windows_sys::Win32::Foundation::WPARAM,
    l: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GWLP_USERDATA, GetWindowLongPtrW, SW_HIDE, ShowWindow, WM_CLOSE,
    };
    if m == WM_CLOSE {
        // SAFETY : `GWLP_USERDATA` vaut l'adresse du `Host` de l'effet,
        // vivant tant que la fenêtre existe.
        unsafe {
            let host = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Host;
            if !host.is_null() {
                ShowWindow(h, SW_HIDE);
                (*host).close_requested.store(true, Ordering::Relaxed);
                return 0;
            }
        }
    }
    // SAFETY : traitement par défaut.
    unsafe { DefWindowProcW(h, m, w, l) }
}

#[cfg(windows)]
fn frame_style() -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU};
    // Taille fixe, comme `Qt::MSWindowsFixedSizeDialogHint`.
    WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX
}

#[cfg(windows)]
fn create_frame(title: &str, host: &Host) -> Result<isize, String> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CW_USEDEFAULT, CreateWindowExW, GWLP_USERDATA, RegisterClassExW, SetWindowLongPtrW, WNDCLASSEXW,
    };
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let class = wide(FRAME_CLASS);
    let title = wide(title);
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    // SAFETY : classe et fenêtre de ce processus.
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        REGISTERED.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(frame_proc),
                hInstance: inst,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&wc);
        });
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            frame_style(),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            300,
            300,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("fenêtre de l'interface impossible à créer".into());
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, host as *const Host as isize);
        Ok(hwnd as isize)
    }
}

#[cfg(not(windows))]
fn create_frame(_title: &str, _host: &Host) -> Result<isize, String> {
    Err("interface des plug-ins VST : Windows seulement".into())
}

/// Zone cliente de `w` × `h` pixels (`handleResizeRequest`).
fn size_frame(frame: isize, w: i32, h: i32) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            AdjustWindowRectEx, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
        };
        let mut r = RECT { left: 0, top: 0, right: w.max(1), bottom: h.max(1) };
        // SAFETY : rectangle local, fenêtre de ce processus.
        unsafe {
            AdjustWindowRectEx(&mut r, frame_style(), 0, 0);
            SetWindowPos(
                frame as _,
                std::ptr::null_mut(),
                0,
                0,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = (frame, w, h);
}

fn show_frame(frame: isize) {
    #[cfg(windows)]
    // SAFETY : fenêtre de ce processus.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOW, SetForegroundWindow, ShowWindow};
        ShowWindow(frame as _, SW_SHOW);
        SetForegroundWindow(frame as _);
    }
    #[cfg(not(windows))]
    let _ = frame;
}

fn destroy_frame(frame: isize) {
    #[cfg(windows)]
    // SAFETY : fenêtre créée par `create_frame` sur ce fil.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyWindow, GWLP_USERDATA, SetWindowLongPtrW};
        SetWindowLongPtrW(frame as _, GWLP_USERDATA, 0);
        DestroyWindow(frame as _);
    }
    #[cfg(not(windows))]
    let _ = frame;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_de_reference() {
        let hex = |d: &[u8]| md5(d).iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn noms_comme_qt() {
        assert_eq!(remove_ci("FabFilter Pro-C 3.DLL", ".dll"), "FabFilter Pro-C 3");
        assert_eq!(remove_ci("a.dll.b.Dll", ".dll"), "a.b");
    }

    /// Plug-ins FabFilter de la machine de développement, s'ils sont là.
    fn fabfilter(name: &str) -> Option<String> {
        let p = format!("{}/Steinberg/VstPlugins/FabFilter/{name}.dll", std::env::var("ProgramFiles").ok()?);
        Path::new(&p).is_file().then_some(p)
    }

    #[test]
    #[cfg(windows)]
    fn plugin_reel_traite_et_rend_son_etat() {
        let Some(path) = fabfilter("FabFilter Pro-G") else { return };
        assert!(scan().iter().any(|(n, p)| n == "FabFilter Pro-G" && p.ends_with("/FabFilter/FabFilter Pro-G.dll")));
        let e = Effect::load(&path, 48000.0).expect("chargement");
        assert!(e.name.contains("Pro-G"), "{}", e.name);
        assert!(e.has_editor());
        // Un signal passe et ressort (1300 échantillons : trois blocs).
        let frames = 1300;
        let mut planes: Vec<Vec<f32>> =
            (0..2).map(|_| (0..frames).map(|i| (i as f32 * 0.05).sin() * 0.5).collect()).collect();
        for _ in 0..20 {
            let mut refs: Vec<&mut [f32]> = planes.iter_mut().map(|p| p.as_mut_slice()).collect();
            e.process(&mut refs, frames);
        }
        assert!(planes.iter().all(|p| p.iter().all(|v| v.is_finite())));
        // Porte de bruit : un signal à -66 dB, sous son seuil, est atténué.
        let rms = |p: &[f32]| (p.iter().map(|v| v * v).sum::<f32>() / p.len() as f32).sqrt();
        let quiet: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.05).sin() * 0.0005).collect();
        let mut last = Vec::new();
        for _ in 0..80 {
            let mut planes = [quiet.clone(), quiet.clone()];
            let mut refs: Vec<&mut [f32]> = planes.iter_mut().map(|p| p.as_mut_slice()).collect();
            e.process(&mut refs, frames);
            last = planes[0].clone();
        }
        eprintln!("rms entrée {} sortie {}", rms(&quiet), rms(&last));
        assert!(rms(&last) < rms(&quiet) * 0.5, "{} {}", rms(&quiet), rms(&last));
        // L'état se relit et se rend à l'identique.
        let chunk = e.chunk();
        assert!(!chunk.is_empty());
        e.set_chunk(&chunk);
        assert_eq!(e.chunk(), chunk);
        e.set_sample_rate(44100.0);
        assert_eq!(e.sample_rate(), 44100.0);
        assert!(!file_md5(&path).is_empty());
    }

    #[test]
    #[cfg(windows)]
    fn plugin_absent() {
        let err = Effect::load("C:/nulle-part/absent.dll", 48000.0).err().unwrap();
        assert!(err.contains("chargement impossible"), "{err}");
    }
}
