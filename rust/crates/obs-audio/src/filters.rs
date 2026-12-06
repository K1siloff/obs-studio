//! Filtres audio de base d'OBS (`plugins/obs-filters`) : gain, inversion
//! de polarité, noise gate, compresseur, limiteur, expandeur, compresseur
//! ascendant, égaliseur trois bandes et suppression du bruit (Speex,
//! RNNoise).
//!
//! Chaque filtre reprend les réglages (`update`, avec les valeurs par
//! défaut de `get_defaults`) et le traitement (`filter_audio`) du C, dans
//! le même ordre d'opérations et en `f32` là où le C calcule en `float` :
//! les tests de parité comparent les échantillons au bit près.
//!
//! Le format du moteur (fréquence, nombre de canaux) est celui que les
//! filtres lisent dans `audio_output_get_*` : il est passé à la création.
//! La chaîne latérale (« sidechain ») du compresseur écoute l'audio filtré
//! d'une autre source : les sources le déposent par [`capture_audio`]
//! (`source_signal_audio_data`), le compresseur s'y branche par son nom
//! (`compressor_tick`, [`set_source_names`]). La suppression du bruit
//! reprend ses deux méthodes, Speex et RNNoise (hors de 48 kHz, RNNoise
//! passe par le rééchantillonneur fourni par le programme).

mod noise_suppress;
pub use noise_suppress::{NoiseSuppress, Resample, ResamplerFactory, set_resampler_factory};

use crate::MAX_AUDIO_CHANNELS;
use crate::format::{db_to_mul, mul_to_db};
use obs_data::Data;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Son d'une source écoutée par la chaîne latérale d'un compresseur
/// (`sidechain_data`, rempli par `sidechain_capture`).
#[derive(Default)]
pub struct Sidechain(Mutex<SideData>);

#[derive(Default)]
struct SideData {
    data: [VecDeque<f32>; MAX_AUDIO_CHANNELS],
    max_frames: usize,
    /// `num_channels` du compresseur.
    channels: usize,
}

impl Sidechain {
    /// `sidechain_capture` : un paquet filtré de la source écoutée, du
    /// silence si elle est coupée ; un canal absent reprend le premier.
    pub fn capture(&self, planes: &[&[f32]], frames: usize, muted: bool) {
        let mut d = lock(&self.0);
        if d.max_frames < frames {
            d.max_frames = frames;
        }
        let expected = d.max_frames;
        if expected == 0 {
            return;
        }
        let ch = d.channels.min(MAX_AUDIO_CHANNELS);
        if d.data[0].len() > expected * 2 {
            for q in d.data.iter_mut().take(ch) {
                let n = expected.min(q.len());
                q.drain(..n);
            }
        }
        for (i, q) in d.data.iter_mut().take(ch).enumerate() {
            match planes.get(i).or(planes.first()) {
                Some(p) if !muted => q.extend(&p[..frames.min(p.len())]),
                _ => q.extend(std::iter::repeat_n(0.0, frames)),
            }
        }
    }
}

/// Rappels de capture audio des sources
/// (`obs_source_add_audio_capture_callback`), par identifiant de source.
static CAPTURES: LazyLock<Mutex<HashMap<String, Vec<Weak<Sidechain>>>>> = LazyLock::new(Default::default);
/// Autres rappels de capture (sous-titres…), par identifiant de source :
/// retirés quand leur propriétaire les lâche.
static LISTENERS: LazyLock<Mutex<HashMap<String, Vec<Weak<Listener>>>>> = LazyLock::new(Default::default);
/// Sources par nom (`obs_get_source_by_name`), données par l'application.
static NAMES: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

/// Noms et identifiants des sources que la chaîne latérale peut écouter.
pub fn set_source_names(names: impl IntoIterator<Item = (String, String)>) {
    let new: HashMap<String, String> = names.into_iter().collect();
    let mut cur = lock(&NAMES);
    if *cur != new {
        *cur = new;
    }
}

/// Rappel de capture audio d'une source : plans, échantillons, sourdine.
pub type Listener = dyn Fn(&[&[f32]], usize, bool) + Send + Sync;

/// `obs_source_add_audio_capture_callback` : `f` reçoit l'audio de la
/// source `id` tant qu'il existe ailleurs que dans ce registre.
pub fn listen(id: &str, f: &Arc<Listener>) {
    lock(&LISTENERS).entry(id.to_owned()).or_default().push(Arc::downgrade(f));
}

/// Identifiant d'une source d'après son nom (`obs_get_source_by_name`).
pub fn source_id(name: &str) -> Option<String> {
    lock(&NAMES).get(name).cloned()
}

/// `source_signal_audio_data` : l'audio filtré de la source `id` (avant
/// son volume) vers les compresseurs qui l'écoutent.
pub fn capture_audio(id: &str, planes: &[&[f32]], frames: usize, muted: bool) {
    let listeners: Vec<Arc<Listener>> = {
        let mut ls = lock(&LISTENERS);
        match ls.get_mut(id) {
            Some(v) => {
                v.retain(|w| w.strong_count() > 0);
                v.iter().filter_map(Weak::upgrade).collect()
            }
            None => Vec::new(),
        }
    };
    for f in listeners {
        f(planes, frames, muted);
    }
    let list: Vec<Arc<Sidechain>> = {
        let mut caps = lock(&CAPTURES);
        let Some(v) = caps.get_mut(id) else { return };
        v.retain(|w| w.strong_count() > 0);
        v.iter().filter_map(Weak::upgrade).collect()
    };
    for sc in list {
        sc.capture(planes, frames, muted);
    }
}

/// `obs_source_remove_audio_capture_callback`.
fn remove_capture(sc: &Arc<Sidechain>) {
    for v in lock(&CAPTURES).values_mut() {
        v.retain(|w| w.strong_count() > 0 && !std::ptr::eq(w.as_ptr(), Arc::as_ptr(sc)));
    }
}

/// Format de la sortie audio, tel que les filtres le lisent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioInfo {
    pub sample_rate: u32,
    pub channels: usize,
}

/// Un paquet audio tel que les filtres le reçoivent (`obs_audio_data`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioPacket {
    pub planes: Vec<Vec<f32>>,
    pub frames: usize,
    pub timestamp: u64,
}

/// Un filtre audio : réglages puis traitement.
pub trait AudioFilter: Send {
    /// Relit les réglages (`update` du C ; l'expandeur peut les réécrire
    /// quand le préréglage change).
    fn update(&mut self, settings: &mut Data);
    /// Traite `frames` échantillons de chaque plan présent, en place
    /// (`filter_audio` des filtres qui rendent le paquet reçu).
    fn filter_audio(&mut self, planes: &mut [&mut [f32]], frames: usize);
    /// `video_tick` du filtre (la chaîne latérale du compresseur y cherche
    /// sa source).
    fn video_tick(&mut self) {}
    /// `filter_audio` du C pour un paquet entier : un filtre peut retenir
    /// l'audio (`false`, le C renvoie NULL et la source ne sort rien pour
    /// ce paquet) ou rendre un paquet d'une autre taille et d'un autre
    /// horodatage (suppression du bruit, qui travaille par tranches).
    fn filter_packet(&mut self, packet: &mut AudioPacket) -> bool {
        let frames = packet.frames;
        let mut refs: Vec<&mut [f32]> = packet.planes.iter_mut().map(|p| p.as_mut_slice()).collect();
        self.filter_audio(&mut refs, frames);
        true
    }
}

/// Identifiants des filtres portés.
pub const FILTER_IDS: [&str; 8] = [
    "gain_filter",
    "invert_polarity_filter",
    "noise_gate_filter",
    "compressor_filter",
    "limiter_filter",
    "expander_filter",
    "upward_compressor_filter",
    "basic_eq_filter",
];

/// Applique les valeurs par défaut du filtre (`get_defaults`).
pub fn defaults(id: &str, s: &mut Data) {
    match id {
        "gain_filter" => s.set_default_double("db", 0.0),
        "noise_gate_filter" => {
            s.set_default_double("open_threshold", -26.0);
            s.set_default_double("close_threshold", -32.0);
            s.set_default_int("attack_time", 25);
            s.set_default_int("hold_time", 200);
            s.set_default_int("release_time", 150);
        }
        "compressor_filter" => {
            s.set_default_double("ratio", 10.0);
            s.set_default_double("threshold", -18.0);
            s.set_default_int("attack_time", 6);
            s.set_default_int("release_time", 60);
            s.set_default_double("output_gain", 0.0);
            s.set_default_string("sidechain_source", "none");
        }
        "limiter_filter" => {
            s.set_default_double("threshold", -6.0);
            s.set_default_int("release_time", 60);
        }
        "expander_filter" => expander_defaults(s),
        "noise_suppress_filter" => {
            // Version 1, obsolète : Speex par défaut quand OBS a les deux.
            s.set_default_int("suppress_level", -30);
            s.set_default_string("method", "speex");
        }
        "noise_suppress_filter_v2" => {
            s.set_default_int("suppress_level", -30);
            s.set_default_string("method", "rnnoise");
        }
        "basic_eq_filter" => {
            s.set_default_double("low", 0.0);
            s.set_default_double("mid", 0.0);
            s.set_default_double("high", 0.0);
        }
        "upward_compressor_filter" => {
            s.set_default_double("ratio", 0.5);
            s.set_default_double("threshold", -20.0);
            s.set_default_int("attack_time", 10);
            s.set_default_int("release_time", 50);
            s.set_default_double("output_gain", 0.0);
            s.set_default_string("detector", "RMS");
            s.set_default_int("knee_width", 10);
        }
        _ => {}
    }
}

/// Crée un filtre comme `obs_source_create` : valeurs par défaut, puis
/// `create` (qui appelle `update`). `None` si le filtre n'est pas porté,
/// ou pas avec ces réglages (suppression du bruit par Speex, ou hors de
/// 48 kHz).
pub fn create(id: &str, settings: &mut Data, info: AudioInfo) -> Option<Box<dyn AudioFilter>> {
    defaults(id, settings);
    if id.starts_with("noise_suppress_filter") {
        return NoiseSuppress::create(settings, info).map(|f| Box::new(f) as Box<dyn AudioFilter>);
    }
    let mut f: Box<dyn AudioFilter> = match id {
        "gain_filter" => Box::new(Gain { info, channels: 0, multiple: 0.0 }),
        "invert_polarity_filter" => Box::new(InvertPolarity),
        "noise_gate_filter" => Box::new(NoiseGate::new(info)),
        "compressor_filter" => Box::new(Compressor::new(info, false)),
        "limiter_filter" => Box::new(Compressor::new(info, true)),
        "expander_filter" => Box::new(Expander::new(info, settings, false)),
        "upward_compressor_filter" => Box::new(Expander::new(info, settings, true)),
        "basic_eq_filter" => Box::new(Eq::new(info)),
        _ => return None,
    };
    f.update(settings);
    Some(f)
}

/// `db_to_mul(fminf(0, gain))`, sans appeler `powf` quand le résultat est
/// connu : pour un gain positif, nul ou NaN, `fminf` donne 0 et
/// `powf(10, 0)` vaut exactement 1 (C99, annexe F).
fn db_to_mul_neg(gain: f32) -> f32 {
    if gain < 0.0 { db_to_mul(gain) } else { 1.0 }
}

/// `(int)obs_data_get_int(...)`.
fn get_i32(s: &Data, key: &str) -> i32 {
    s.get_int(key) as i32
}

// -------------------------------------------------------------------- gain

/// `gain-filter.c`
pub struct Gain {
    info: AudioInfo,
    channels: usize,
    multiple: f32,
}

impl AudioFilter for Gain {
    fn update(&mut self, s: &mut Data) {
        let val = s.get_double("db");
        self.channels = self.info.channels;
        self.multiple = db_to_mul(val as f32);
    }

    fn filter_audio(&mut self, planes: &mut [&mut [f32]], frames: usize) {
        let multiple = self.multiple;
        for plane in planes.iter_mut().take(self.channels) {
            for x in &mut plane[..frames] {
                *x *= multiple;
            }
        }
    }
}

// ------------------------------------------------------ inversion de polarité

/// `invert-audio-polarity.c` : tous les plans présents, pas seulement les
/// canaux de la sortie.
pub struct InvertPolarity;

impl AudioFilter for InvertPolarity {
    fn update(&mut self, _: &mut Data) {}

    fn filter_audio(&mut self, planes: &mut [&mut [f32]], frames: usize) {
        for plane in planes.iter_mut() {
            for x in &mut plane[..frames] {
                *x *= -1.0;
            }
        }
    }
}

// --------------------------------------------------------------- noise gate

/// `noise-gate-filter.c`
pub struct NoiseGate {
    info: AudioInfo,
    sample_rate_i: f32,
    channels: usize,
    open_threshold: f32,
    close_threshold: f32,
    decay_rate: f32,
    attack_rate: f32,
    release_rate: f32,
    hold_time: f32,
    is_open: bool,
    attenuation: f32,
    level: f32,
    held_time: f32,
}

fn ms_to_secf(ms: i32) -> f32 {
    ms as f32 / 1000.0
}

impl NoiseGate {
    fn new(info: AudioInfo) -> Self {
        Self {
            info,
            sample_rate_i: 0.0,
            channels: 0,
            open_threshold: 0.0,
            close_threshold: 0.0,
            decay_rate: 0.0,
            attack_rate: 0.0,
            release_rate: 0.0,
            hold_time: 0.0,
            is_open: false,
            attenuation: 0.0,
            level: 0.0,
            held_time: 0.0,
        }
    }
}

impl AudioFilter for NoiseGate {
    fn update(&mut self, s: &mut Data) {
        let open_threshold_db = s.get_double("open_threshold") as f32;
        let close_threshold_db = s.get_double("close_threshold") as f32;
        let attack_time_ms = get_i32(s, "attack_time");
        let hold_time_ms = get_i32(s, "hold_time");
        let release_time_ms = get_i32(s, "release_time");
        let sample_rate = self.info.sample_rate as f32;

        self.sample_rate_i = 1.0 / sample_rate;
        self.channels = self.info.channels;
        self.open_threshold = db_to_mul(open_threshold_db);
        self.close_threshold = db_to_mul(close_threshold_db);
        self.attack_rate = 1.0 / (ms_to_secf(attack_time_ms) * sample_rate);
        self.release_rate = 1.0 / (ms_to_secf(release_time_ms) * sample_rate);

        let threshold_diff = self.open_threshold - self.close_threshold;
        let min_decay_period = (1.0f32 / 75.0) * sample_rate;

        self.decay_rate = threshold_diff / min_decay_period;
        self.hold_time = ms_to_secf(hold_time_ms);
        self.is_open = false;
        self.attenuation = 0.0;
        self.level = 0.0;
        self.held_time = 0.0;
    }

    fn filter_audio(&mut self, planes: &mut [&mut [f32]], frames: usize) {
        let channels = self.channels.min(planes.len());
        if channels == 0 {
            return;
        }
        for i in 0..frames {
            let mut cur_level = planes[0][i].abs();
            for plane in planes.iter().take(channels) {
                cur_level = cur_level.max(plane[i].abs());
            }

            if cur_level > self.open_threshold && !self.is_open {
                self.is_open = true;
            }
            if self.level < self.close_threshold && self.is_open {
                self.held_time = 0.0;
                self.is_open = false;
            }

            self.level = self.level.max(cur_level) - self.decay_rate;

            if self.is_open {
                self.attenuation = 1.0f32.min(self.attenuation + self.attack_rate);
            } else {
                self.held_time += self.sample_rate_i;
                if self.held_time > self.hold_time {
                    self.attenuation = 0.0f32.max(self.attenuation - self.release_rate);
                }
            }

            for plane in planes.iter_mut().take(channels) {
                plane[i] *= self.attenuation;
            }
        }
    }
}

// --------------------------------------------------- compresseur, limiteur

/// `compressor-filter.c` et `limiter-filter.c` (le limiteur est le même
/// calcul avec une pente de 1, une attaque fixe et sans gain de sortie).
pub struct Compressor {
    info: AudioInfo,
    limiter: bool,
    envelope_buf: Vec<f32>,
    /// Gain de chaque échantillon du bloc (calcul interne).
    gain_buf: Vec<f32>,
    /// En dessous de cette enveloppe, le gain vaut 1 à coup sûr (0 quand
    /// le raccourci ne s'applique pas).
    quiet_below: f32,
    ratio: f32,
    threshold: f32,
    attack_gain: f32,
    release_gain: f32,
    output_gain: f32,
    num_channels: usize,
    envelope: f32,
    slope: f32,
    /// Chaîne latérale : nom de la source voulue (`sidechain_name`), son
    /// tampon, branchée (`weak_sidechain`), dernier essai
    /// (`sidechain_check_time`, `None` : tout de suite).
    sidechain_name: Option<String>,
    sidechain: Arc<Sidechain>,
    attached: bool,
    sidechain_check: Option<Instant>,
    sidechain_buf: Vec<Vec<f32>>,
}

impl Drop for Compressor {
    /// `compressor_destroy` : le rappel de capture est retiré.
    fn drop(&mut self) {
        if self.attached {
            remove_capture(&self.sidechain);
        }
    }
}

/// `gain_coefficient` du compresseur et du limiteur (exponentielle en
/// double précision).
fn gain_coefficient_f64(sample_rate: u32, time: f32) -> f32 {
    ((-1.0f32 / (sample_rate as f32 * time)) as f64).exp() as f32
}

impl Compressor {
    fn new(info: AudioInfo, limiter: bool) -> Self {
        Self {
            info,
            limiter,
            envelope_buf: Vec::new(),
            gain_buf: Vec::new(),
            quiet_below: 0.0,
            ratio: 0.0,
            threshold: 0.0,
            attack_gain: 0.0,
            release_gain: 0.0,
            output_gain: 0.0,
            num_channels: 0,
            envelope: 0.0,
            slope: 0.0,
            sidechain_name: None,
            sidechain: Arc::new(Sidechain::default()),
            attached: false,
            sidechain_check: None,
            sidechain_buf: Vec::new(),
        }
    }

    /// `resize_env_buffer` : l'enveloppe et les tampons de la chaîne
    /// latérale.
    fn resize_env_buffer(&mut self, len: usize) {
        self.envelope_buf.resize(len, 0.0);
        if self.sidechain_buf.len() < self.num_channels {
            self.sidechain_buf.resize(self.num_channels, Vec::new());
        }
        for b in self.sidechain_buf.iter_mut().take(self.num_channels) {
            b.resize(len, 0.0);
        }
    }

    /// `get_sidechain_data` : `envelope_buf_len` échantillons retirés par
    /// canal, ou du silence s'il n'y en a pas assez.
    fn get_sidechain_data(&mut self, num_samples: usize) {
        let data_size = self.envelope_buf.len();
        if data_size == 0 {
            return;
        }
        let ch = self.num_channels.min(MAX_AUDIO_CHANNELS);
        {
            let mut d = lock(&self.sidechain.0);
            if d.max_frames < num_samples {
                d.max_frames = num_samples;
            }
            if d.data[0].len() >= data_size {
                // Un canal sans tampon perd quand même ses échantillons
                // (`deque_pop_front` vers NULL).
                for (i, q) in d.data.iter_mut().take(ch).enumerate() {
                    let n = data_size.min(q.len());
                    let drained = q.drain(..n);
                    if let Some(b) = self.sidechain_buf.get_mut(i) {
                        for (dst, v) in b.iter_mut().zip(drained) {
                            *dst = v;
                        }
                    }
                }
                return;
            }
        }
        for b in self.sidechain_buf.iter_mut().take(ch) {
            b[..data_size].fill(0.0);
        }
    }

    /// `analyze_sidechain` : l'enveloppe suit la source écoutée.
    fn analyze_sidechain(&mut self, num_samples: usize) {
        if self.envelope_buf.len() < num_samples {
            self.resize_env_buffer(num_samples);
        }
        self.get_sidechain_data(num_samples);
        let attack_gain = self.attack_gain;
        let release_gain = self.release_gain;
        let buf = &mut self.envelope_buf[..num_samples];
        buf.fill(0.0);
        for plane in self.sidechain_buf.iter().take(self.num_channels) {
            let mut env = self.envelope;
            for (e, x) in buf.iter_mut().zip(plane.iter()) {
                let env_in = x.abs();
                if env < env_in {
                    env = env_in + attack_gain * (env - env_in);
                } else {
                    env = env_in + release_gain * (env - env_in);
                }
                *e = e.max(env);
            }
        }
        self.envelope = buf[num_samples - 1];
    }

    fn analyze_envelope(&mut self, planes: &[&mut [f32]], num_samples: usize) {
        if self.envelope_buf.len() < num_samples {
            self.resize_env_buffer(num_samples);
        }
        let attack_gain = self.attack_gain;
        let release_gain = self.release_gain;
        let buf = &mut self.envelope_buf[..num_samples];
        buf.fill(0.0);
        for plane in planes.iter().take(self.num_channels) {
            let mut env = self.envelope;
            for (e, x) in buf.iter_mut().zip(plane.iter()) {
                let env_in = x.abs();
                if env < env_in {
                    env = env_in + attack_gain * (env - env_in);
                } else {
                    env = env_in + release_gain * (env - env_in);
                }
                *e = e.max(env);
            }
        }
        self.envelope = buf[num_samples - 1];
    }

    fn process_compression(&mut self, planes: &mut [&mut [f32]], num_samples: usize) {
        // Le gain d'un échantillon est le même pour tous les canaux : il est
        // calculé une fois (`gain * output_gain`, comme le C), puis appliqué
        // canal par canal dans une boucle que le compilateur vectorise.
        if self.gain_buf.len() < num_samples {
            self.gain_buf.resize(num_samples, 0.0);
        }
        let gains = &mut self.gain_buf[..num_samples];
        let quiet = self.quiet_below;
        for (g, &env) in gains.iter_mut().zip(&self.envelope_buf[..num_samples]) {
            // Nettement sous le seuil : le C trouverait un gain positif, donc
            // exactement 1 ; inutile de calculer le logarithme.
            if env < quiet {
                *g = self.output_gain;
                continue;
            }
            let env_db = mul_to_db(env);
            let gain = self.slope * (self.threshold - env_db);
            *g = db_to_mul_neg(gain) * self.output_gain;
        }
        for plane in planes.iter_mut().take(self.num_channels) {
            for (x, g) in plane[..num_samples].iter_mut().zip(gains.iter()) {
                *x *= *g;
            }
        }
    }
}

impl AudioFilter for Compressor {
    fn update(&mut self, s: &mut Data) {
        let sample_rate = self.info.sample_rate;
        let release_time_ms = s.get_int("release_time") as f32;
        self.threshold = s.get_double("threshold") as f32;
        self.release_gain = gain_coefficient_f64(sample_rate, release_time_ms / 1000.0);
        if self.limiter {
            let attack_time_ms = 0.001f32;
            self.attack_gain = gain_coefficient_f64(sample_rate, attack_time_ms / 1000.0);
            self.output_gain = db_to_mul(0.0);
            self.slope = 1.0;
        } else {
            let attack_time_ms = s.get_int("attack_time") as f32;
            let output_gain_db = s.get_double("output_gain") as f32;
            self.ratio = s.get_double("ratio") as f32;
            self.attack_gain = gain_coefficient_f64(sample_rate, attack_time_ms / 1000.0);
            self.output_gain = db_to_mul(output_gain_db);
            self.slope = 1.0 - (1.0 / self.ratio);
        }
        self.num_channels = self.info.channels;
        if !self.limiter {
            // `compressor_update` : source de la chaîne latérale.
            let name = s.get_string("sidechain_source");
            let valid = !name.is_empty() && name != "none";
            if !valid {
                if self.attached {
                    remove_capture(&self.sidechain);
                    self.attached = false;
                }
                self.sidechain_name = None;
            } else if self.sidechain_name.as_deref() != Some(name) {
                if self.attached {
                    remove_capture(&self.sidechain);
                    self.attached = false;
                }
                self.sidechain_name = Some(name.to_owned());
                self.sidechain_check = None;
            }
            lock(&self.sidechain.0).channels = self.num_channels;
        }
        // Raccourci de `process_compression` : avec une pente positive ou
        // nulle, une enveloppe à plus de 0,001 dB sous le seuil donne un gain
        // positif ou nul, donc 1 ; la marge dépasse de loin l'erreur de
        // `log10f` (moins d'un millionième de dB).
        self.quiet_below = if self.slope >= 0.0 && self.threshold.is_finite() {
            10f64.powf((f64::from(self.threshold) - 0.001) / 20.0) as f32
        } else {
            0.0
        };
        // Tampon de 10 ms à la première mise à jour (`resize_env_buffer`).
        if self.envelope_buf.is_empty() {
            self.resize_env_buffer(sample_rate as usize * 10 / 1000);
        }
    }

    fn filter_audio(&mut self, planes: &mut [&mut [f32]], frames: usize) {
        if frames == 0 {
            return;
        }
        if self.attached {
            self.analyze_sidechain(frames);
        } else {
            self.analyze_envelope(planes, frames);
        }
        self.process_compression(planes, frames);
    }

    /// `compressor_tick` : la source de la chaîne latérale cherchée par son
    /// nom toutes les 3 s tant qu'elle n'est pas branchée.
    fn video_tick(&mut self) {
        let Some(name) = self.sidechain_name.as_ref().filter(|_| !self.attached) else { return };
        let now = Instant::now();
        if self.sidechain_check.is_some_and(|t| now.duration_since(t) <= Duration::from_secs(3)) {
            return;
        }
        self.sidechain_check = Some(now);
        let Some(id) = lock(&NAMES).get(name).cloned() else { return };
        lock(&CAPTURES).entry(id).or_default().push(Arc::downgrade(&self.sidechain));
        self.attached = true;
    }
}

// ------------------------------------------ expandeur, compresseur ascendant

const RMS_DETECT: i32 = 0;
const PEAK_DETECT: i32 = 2;

/// `powf(x, 2)` du C, appelé pour de vrai : le compilateur remplacerait
/// `x.powf(2.0)` par `x * x`, alors que le `powf` de la bibliothèque C de
/// Windows s'en écarte parfois d'une unité au dernier chiffre (vu sur le
/// compresseur ascendant) ; l'exposant opaque garde l'appel.
fn pow2(x: f32) -> f32 {
    x.powf(std::hint::black_box(2.0))
}

/// `expander_defaults` : les valeurs dépendent du préréglage choisi.
fn expander_defaults(s: &mut Data) {
    let is_expander_preset = s.get_string("presets") != "gate";
    s.set_default_string("presets", if is_expander_preset { "expander" } else { "gate" });
    s.set_default_double("ratio", if is_expander_preset { 2.0 } else { 10.0 });
    s.set_default_double("threshold", -40.0);
    s.set_default_int("attack_time", 10);
    s.set_default_int("release_time", if is_expander_preset { 50 } else { 125 });
    s.set_default_double("output_gain", 0.0);
    s.set_default_string("detector", "RMS");
}

/// `expander-filter.c` (l'expandeur et le compresseur ascendant).
pub struct Expander {
    info: AudioInfo,
    envelope_buf: [Vec<f32>; MAX_AUDIO_CHANNELS],
    ratio: f32,
    threshold: f32,
    attack_gain: f32,
    release_gain: f32,
    output_gain: f32,
    num_channels: usize,
    sample_rate: usize,
    envelope: [f32; MAX_AUDIO_CHANNELS],
    slope: f32,
    detector: i32,
    runave: [f32; MAX_AUDIO_CHANNELS],
    is_gate: bool,
    runaverage: [Vec<f32>; MAX_AUDIO_CHANNELS],
    gain_db: [Vec<f32>; MAX_AUDIO_CHANNELS],
    gain_db_buf: [f32; MAX_AUDIO_CHANNELS],
    env_in: Vec<f32>,
    is_upwcomp: bool,
    knee: f32,
}

/// `gain_coefficient` de l'expandeur (exponentielle en simple précision).
fn gain_coefficient_f32(sample_rate: u32, time: f32) -> f32 {
    (-1.0f32 / (sample_rate as f32 * time)).exp()
}

impl Expander {
    fn new(info: AudioInfo, settings: &Data, is_upwcomp: bool) -> Self {
        Self {
            info,
            envelope_buf: Default::default(),
            ratio: 0.0,
            threshold: 0.0,
            attack_gain: 0.0,
            release_gain: 0.0,
            output_gain: 0.0,
            num_channels: 0,
            sample_rate: 0,
            envelope: [0.0; MAX_AUDIO_CHANNELS],
            slope: 0.0,
            detector: RMS_DETECT,
            runave: [0.0; MAX_AUDIO_CHANNELS],
            is_gate: settings.get_string("presets") == "gate",
            runaverage: Default::default(),
            gain_db: Default::default(),
            gain_db_buf: [0.0; MAX_AUDIO_CHANNELS],
            env_in: Vec::new(),
            is_upwcomp,
            knee: 0.0,
        }
    }

    fn analyze_envelope(&mut self, planes: &[&mut [f32]], num_samples: usize) {
        for v in self.envelope_buf.iter_mut().chain(self.runaverage.iter_mut()) {
            if v.len() < num_samples {
                v.resize(num_samples, 0.0);
            }
            v[..num_samples].fill(0.0);
        }
        if self.env_in.len() < num_samples {
            self.env_in.resize(num_samples, 0.0);
        }
        self.env_in[..num_samples].fill(0.0);
        // Fenêtre RMS de 10 ms.
        let rmscoef = (-100.0f32 / self.sample_rate as f32).exp2();

        for (chan, plane) in planes.iter().enumerate().take(self.num_channels) {
            let samples = &plane[..num_samples];
            let runave = &mut self.runaverage[chan][..num_samples];
            let env_in = &mut self.env_in[..num_samples];
            if self.detector == RMS_DETECT {
                runave[0] = rmscoef * self.runave[chan] + (1.0 - rmscoef) * pow2(samples[0]);
                env_in[0] = runave[0].max(0.0).sqrt();
                for i in 1..num_samples {
                    runave[i] = rmscoef * runave[i - 1] + (1.0 - rmscoef) * pow2(samples[i]);
                    env_in[i] = runave[i].sqrt();
                }
            } else if self.detector == PEAK_DETECT {
                for i in 0..num_samples {
                    runave[i] = pow2(samples[i]);
                    env_in[i] = samples[i].abs();
                }
            }
            self.runave[chan] = runave[num_samples - 1];
            let envelope_buf = &mut self.envelope_buf[chan][..num_samples];
            for (e, x) in envelope_buf.iter_mut().zip(env_in.iter()) {
                *e = e.max(*x);
            }
            self.envelope[chan] = envelope_buf[num_samples - 1];
        }
    }

    fn process_expansion(&mut self, planes: &mut [&mut [f32]], num_samples: usize) {
        let attack_gain = self.attack_gain;
        let release_gain = self.release_gain;
        let inv_attack_gain = 1.0 - attack_gain;
        let inv_release_gain = 1.0 - release_gain;
        let threshold = self.threshold;
        let slope = self.slope;
        let output_gain = self.output_gain;
        let is_upwcomp = self.is_upwcomp;
        let knee = self.knee;

        for v in self.gain_db.iter_mut().take(self.num_channels) {
            if v.len() < num_samples {
                v.resize(num_samples, 0.0);
            }
            v[..num_samples].fill(0.0);
        }
        for chan in 0..self.num_channels.min(planes.len()) {
            let samples = &mut planes[chan];
            let env_buf = &self.envelope_buf[chan];
            let gain_db = &mut self.gain_db[chan];
            let channel_gain = self.gain_db_buf[chan];
            for idx in 0..num_samples {
                // Gain de l'expansion.
                let env_db = mul_to_db(env_buf[idx]);
                let mut diff = threshold - env_db;
                if is_upwcomp && env_db <= (threshold - 60.0) / 2.0 {
                    diff = if env_db + 60.0 > 0.0 { env_db + 60.0 } else { 0.0 };
                }
                let mut gain = 0.0f32;
                let prev_gain;
                // Toujours >= 0 pour le compresseur ascendant, <= 0 pour
                // l'expandeur.
                if is_upwcomp {
                    prev_gain = if idx > 0 { gain_db[idx - 1].max(0.0) } else { channel_gain.max(0.0) };
                    if env_db >= threshold + knee / 2.0 {
                        gain = 0.0;
                    }
                    if threshold - knee / 2.0 >= env_db {
                        gain = slope * diff;
                    }
                    if env_db > threshold - knee / 2.0 && threshold + knee / 2.0 > env_db {
                        gain = slope * pow2(diff + knee / 2.0) / (2.0 * knee);
                    }
                } else {
                    prev_gain = if idx > 0 { gain_db[idx - 1] } else { channel_gain };
                    gain = if diff > 0.0 { (slope * diff).max(-60.0) } else { 0.0 };
                }

                // Attaque et relâchement.
                gain_db[idx] = if gain > prev_gain {
                    attack_gain * prev_gain + inv_attack_gain * gain
                } else {
                    release_gain * prev_gain + inv_release_gain * gain
                };

                // Sortie.
                let g = if !is_upwcomp { db_to_mul_neg(gain_db[idx]) } else { db_to_mul(gain_db[idx]) };
                samples[idx] *= g * output_gain;
            }
            self.gain_db_buf[chan] = gain_db[num_samples - 1];
        }
    }
}

impl AudioFilter for Expander {
    fn update(&mut self, s: &mut Data) {
        if !self.is_upwcomp {
            let presets = s.get_string("presets").to_owned();
            if presets == "expander" && self.is_gate {
                s.clear();
                s.set_string("presets", "expander");
                expander_defaults(s);
                self.is_gate = false;
            }
            if presets == "gate" && !self.is_gate {
                s.clear();
                s.set_string("presets", "gate");
                expander_defaults(s);
                self.is_gate = true;
            }
        }

        let sample_rate = self.info.sample_rate;
        let attack_time_ms = s.get_int("attack_time") as f32;
        let release_time_ms = s.get_int("release_time") as f32;
        let output_gain_db = s.get_double("output_gain") as f32;
        let knee = if self.is_upwcomp { s.get_int("knee_width") as f32 } else { 0.0 };

        self.ratio = s.get_double("ratio") as f32;
        self.threshold = s.get_double("threshold") as f32;
        self.attack_gain = gain_coefficient_f32(sample_rate, attack_time_ms / 1000.0);
        self.release_gain = gain_coefficient_f32(sample_rate, release_time_ms / 1000.0);
        self.output_gain = db_to_mul(output_gain_db);
        self.num_channels = self.info.channels;
        self.sample_rate = sample_rate as usize;
        self.slope = 1.0 - self.ratio;
        self.knee = knee;

        match s.get_string("detector") {
            "RMS" => self.detector = RMS_DETECT,
            "peak" => self.detector = PEAK_DETECT,
            _ => {}
        }
    }

    fn filter_audio(&mut self, planes: &mut [&mut [f32]], frames: usize) {
        if frames == 0 {
            return;
        }
        self.analyze_envelope(planes, frames);
        self.process_expansion(planes, frames);
    }
}

// ------------------------------------------------- égaliseur trois bandes

const EQ_LOW_FREQ: f32 = 800.0;
const EQ_HIGH_FREQ: f32 = 5000.0;
/// `1.0f / 4294967295.0f` (le diviseur arrondi en `float` vaut 2^32).
const EQ_EPSILON: f32 = 1.0 / 4294967295.0;

#[derive(Clone, Copy, Default)]
struct EqChannel {
    lf: [f32; 4],
    hf: [f32; 4],
    sample_delay: [f32; 3],
}

/// `eq-filter.c` : trois bandes séparées par deux filtres passe-bas du
/// quatrième ordre (800 Hz et 5 kHz), l'aigu retardé de trois échantillons.
pub struct Eq {
    channels: usize,
    eqs: [EqChannel; MAX_AUDIO_CHANNELS],
    lf: f32,
    hf: f32,
    low_gain: f32,
    mid_gain: f32,
    high_gain: f32,
}

impl Eq {
    fn new(info: AudioInfo) -> Self {
        let freq = info.sample_rate as f32;
        // `2.0f * sinf(M_PI * LOW_FREQ / freq)`, tout en float : M_PI est un
        // float dans libobs (graphics/math-defs.h).
        let coef = |f: f32| 2.0 * (std::f32::consts::PI * f / freq).sin();
        Self {
            channels: info.channels,
            eqs: [EqChannel::default(); MAX_AUDIO_CHANNELS],
            lf: coef(EQ_LOW_FREQ),
            hf: coef(EQ_HIGH_FREQ),
            low_gain: 0.0,
            mid_gain: 0.0,
            high_gain: 0.0,
        }
    }
}

impl AudioFilter for Eq {
    fn update(&mut self, s: &mut Data) {
        self.low_gain = db_to_mul(s.get_double("low") as f32);
        self.mid_gain = db_to_mul(s.get_double("mid") as f32);
        self.high_gain = db_to_mul(s.get_double("high") as f32);
    }

    fn filter_audio(&mut self, planes: &mut [&mut [f32]], frames: usize) {
        let (lf, hf) = (self.lf, self.hf);
        let (lg, mg, hg) = (self.low_gain, self.mid_gain, self.high_gain);
        for (plane, c) in planes.iter_mut().zip(self.eqs.iter_mut()).take(self.channels) {
            for x in &mut plane[..frames] {
                let sample = *x;
                c.lf[0] += lf * (sample - c.lf[0]) + EQ_EPSILON;
                c.lf[1] += lf * (c.lf[0] - c.lf[1]);
                c.lf[2] += lf * (c.lf[1] - c.lf[2]);
                c.lf[3] += lf * (c.lf[2] - c.lf[3]);
                let l = c.lf[3];

                c.hf[0] += hf * (sample - c.hf[0]) + EQ_EPSILON;
                c.hf[1] += hf * (c.hf[0] - c.hf[1]);
                c.hf[2] += hf * (c.hf[1] - c.hf[2]);
                c.hf[3] += hf * (c.hf[2] - c.hf[3]);

                let h = c.sample_delay[2] - c.hf[3];
                let m = c.sample_delay[2] - (h + l);

                c.sample_delay[2] = c.sample_delay[1];
                c.sample_delay[1] = c.sample_delay[0];
                c.sample_delay[0] = sample;

                *x = l * lg + m * mg + h * hg;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chaîne latérale : branchée par le nom de la source, l'enveloppe suit
    /// l'audio capturé (fort : le son filtré baisse), puis du silence quand
    /// la source se tait ; débranchée avec « none ».
    #[test]
    fn chaine_laterale_du_compresseur() {
        set_source_names([("Voix".to_owned(), "essai-chaine-laterale".to_owned())]);
        let info = AudioInfo { sample_rate: 48000, channels: 1 };
        let mut d = Data::new();
        d.set_string("sidechain_source", "Voix");
        d.set_double("threshold", -30.0);
        d.set_double("ratio", 20.0);
        let mut f = create("compressor_filter", &mut d, info).unwrap();
        let quiet = vec![0.01f32; 480];
        let run = |f: &mut Box<dyn AudioFilter>| {
            let mut p = quiet.clone();
            f.filter_audio(&mut [p.as_mut_slice()], 480);
            p[479]
        };
        // Pas encore branché : le son faible passe tel quel.
        assert_eq!(run(&mut f), 0.01);
        f.video_tick();
        let loud = vec![0.9f32; 480];
        for _ in 0..4 {
            capture_audio("essai-chaine-laterale", &[loud.as_slice()], 480, false);
        }
        let ducked = run(&mut f);
        assert!(ducked < 0.001, "son baissé par la source écoutée : {ducked}");
        // Source coupée : du silence, le son remonte.
        for _ in 0..200 {
            capture_audio("essai-chaine-laterale", &[loud.as_slice()], 480, true);
            run(&mut f);
        }
        assert_eq!(run(&mut f), 0.01);
        // Débranchée : plus de capture vers ce compresseur.
        d.set_string("sidechain_source", "none");
        f.update(&mut d);
        assert!(lock(&CAPTURES).get("essai-chaine-laterale").is_none_or(|v| v.iter().all(|w| w.strong_count() == 0)));
    }
}
