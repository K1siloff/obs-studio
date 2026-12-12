//! Mixeur : une tranche par source audio, avec le fader et le vumètre du
//! moteur (`obs_audio::Fader`, `obs_audio::Volmeter`, portés au bit près).
//!
//! Les entrées et sorties audio de Windows sont mesurées pour de vrai
//! (WASAPI par cpal, la sortie en boucle comme le fait OBS) quand leur
//! format est du flottant ; rien n'est enregistré ni envoyé ailleurs.
//! Les autres sources (médias, navigateur, captures) n'ont pas encore de
//! moteur : leur tranche le dit.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use obs_audio::filters::{self, AudioFilter, AudioInfo, AudioPacket, FILTER_IDS};
use obs_audio::{Fader, FaderType, Levels, MAX_AUDIO_CHANNELS, PeakMeterType, Volmeter};
use obs_data::Data;
use obs_hotkey::{ContextId, HotkeyId, Hotkeys, PairFn, RegistererType};
use obs_scene::Source;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// État de la mesure d'une tranche.
#[derive(Clone, Debug)]
pub enum Capture {
    /// Périphérique ouvert : fréquence et canaux reçus.
    Live { rate: u32, channels: u16 },
    /// Pas de moteur pour ce type de source.
    NotPorted(&'static str),
    /// Source sans périphérique (lecture de médias) : rien reçu encore.
    Waiting(&'static str),
    /// Le périphérique n'a pas pu être ouvert.
    Failed(String),
}

/// Partagé avec le fil de capture.
pub struct Meter {
    pub volmeter: Volmeter,
    /// Niveaux les plus forts reçus depuis le dernier affichage.
    pub pending: Option<Levels>,
    /// Niveaux du dernier bloc (rappel du vumètre), gardés.
    pub latest: Option<Levels>,
    pub last_update: Option<Instant>,
    /// Sourdine : le vumètre reçoit le son comme « coupé » (crête et
    /// moyenne à -∞ dB, crête d'entrée toujours mesurée), comme dans OBS.
    pub muted: bool,
    /// Balance (0 gauche, 1 droite) et mono forcé, lus par la capture.
    pub balance: f32,
    pub mono: bool,
    /// Appuyer pour couper / parler (raccourcis et réglages de la source).
    pub push: Push,
    /// Écoute (monitoring), que le raccourci « surveillance » change.
    pub monitoring: bool,
    /// Sourdine ou écoute changée par un raccourci : l'interface l'écrit
    /// dans la collection.
    pub hotkey_changed: bool,
    /// Vumètre d'obs-websocket et état « coupé » du dernier paquet
    /// (`muted` de `source_signal_audio_data`).
    pub ws: obs_audio::WsMeter,
    pub ws_muted: bool,
}

/// État « appuyer pour couper / parler » d'une source (champs de
/// `obs_source` lus par `source_muted`). Délais en millisecondes, heures
/// d'arrêt en nanosecondes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Push {
    pub ptm_enabled: bool,
    pub ptm_pressed: bool,
    pub ptm_delay: u64,
    ptm_stop: u64,
    pub ptt_enabled: bool,
    pub ptt_pressed: bool,
    pub ptt_delay: u64,
    ptt_stop: u64,
}

impl Push {
    /// `source_muted` : la touche relâchée garde son effet pendant le délai.
    pub fn muted(&mut self, now: u64, user_muted: bool) -> bool {
        if self.ptm_enabled && self.ptm_pressed {
            self.ptm_stop = now + self.ptm_delay * 1_000_000;
        }
        if self.ptt_enabled && self.ptt_pressed {
            self.ptt_stop = now + self.ptt_delay * 1_000_000;
        }
        let ptm_active = self.ptm_pressed || now < self.ptm_stop;
        let ptt_active = self.ptt_pressed || now < self.ptt_stop;
        user_muted || (self.ptm_enabled && ptm_active) || (self.ptt_enabled && !ptt_active)
    }
}

/// Horloge monotone en nanosecondes (`os_gettime_ns`).
pub fn now_ns() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// Raccourcis audio d'une source (`obs_source_init_audio_hotkeys`) : leurs
/// touches viennent de « hotkeys » dans la collection ; ils sont retirés
/// quand la tranche disparaît.
pub struct StripHotkeys {
    hotkeys: Arc<Hotkeys>,
    pub ctx: ContextId,
    /// Raccourcis de la source, dans l'ordre d'enregistrement.
    pub ids: Vec<HotkeyId>,
}

impl StripHotkeys {
    /// Ce que `obs_save_source` écrit dans « hotkeys ».
    pub fn data(&self) -> Data {
        self.hotkeys.save_context_data(self.ctx)
    }
}

/// Contrôle audio d'une source de la collection : son état partagé
/// (sourdine, appuyer pour parler…) et ses raccourcis. Comme dans libobs,
/// chaque source audio a ses raccourcis, qu'elle soit dans la scène
/// affichée ou non ; une tranche du mixeur réutilise ce même état.
pub struct AudioCtl {
    pub uuid: String,
    pub name: String,
    pub meter: Arc<Mutex<Meter>>,
    pub hotkeys: Option<StripHotkeys>,
}

/// Vumètres des sources, par uuid (`obs_volmeter_attach_source` d'un
/// autre module).
fn meters() -> &'static Mutex<std::collections::HashMap<String, std::sync::Weak<Mutex<Meter>>>> {
    static M: std::sync::OnceLock<Mutex<std::collections::HashMap<String, std::sync::Weak<Mutex<Meter>>>>> =
        std::sync::OnceLock::new();
    M.get_or_init(Default::default)
}

/// Niveaux du dernier bloc reçu par la source `uuid`.
pub fn latest_levels(uuid: &str) -> Option<Levels> {
    let m = meters().lock().unwrap_or_else(|e| e.into_inner()).get(uuid)?.upgrade()?;
    m.lock().unwrap_or_else(|e| e.into_inner()).latest
}

impl AudioCtl {
    pub fn new(source: &Source, true_peak: bool, hk: Option<&Arc<Hotkeys>>) -> Self {
        let meter = Meter::for_source(source, true_peak);
        let mut all = meters().lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, w| w.strong_count() > 0);
        all.insert(source.uuid.clone(), Arc::downgrade(&meter));
        drop(all);
        let hotkeys = hk.map(|hk| register_hotkeys(hk, source, &meter));
        Self { uuid: source.uuid.clone(), name: source.name.clone(), meter, hotkeys }
    }

    /// Reprend les réglages « appuyer pour couper / parler » de la source
    /// (page Audio des paramètres) sans toucher aux touches enfoncées.
    pub fn apply_push(&mut self, source: &Source) {
        self.name = source.name.clone();
        let mut m = lock(&self.meter);
        let p = push_of(source);
        m.push.ptm_enabled = p.ptm_enabled;
        m.push.ptm_delay = p.ptm_delay;
        m.push.ptt_enabled = p.ptt_enabled;
        m.push.ptt_delay = p.ptt_delay;
    }

    /// Sourdine et écoute changées par un raccourci depuis le dernier appel.
    pub fn take_hotkey_change(&self) -> Option<(bool, bool)> {
        let mut m = lock(&self.meter);
        if !m.hotkey_changed {
            return None;
        }
        m.hotkey_changed = false;
        Some((m.muted, m.monitoring))
    }
}

impl Meter {
    /// Vumètre et état audio d'une source, tels qu'enregistrés.
    pub fn for_source(source: &Source, true_peak: bool) -> Arc<Mutex<Meter>> {
        // Le mixeur d'OBS utilise la courbe logarithmique.
        let mut volmeter = Volmeter::new(FaderType::Log);
        volmeter.set_volume(source.volume);
        volmeter.set_peak_meter_type(if true_peak { PeakMeterType::True } else { PeakMeterType::Sample });
        Arc::new(Mutex::new(Meter {
            volmeter,
            pending: None,
            latest: None,
            last_update: None,
            muted: source.muted,
            balance: source.balance,
            mono: source.flags & (1 << 1) != 0,
            push: push_of(source),
            monitoring: source.monitoring_enabled,
            hotkey_changed: false,
            ws: obs_audio::WsMeter::default(),
            ws_muted: false,
        }))
    }
}

impl Drop for StripHotkeys {
    fn drop(&mut self) {
        self.hotkeys.release_context(self.ctx);
    }
}

fn lock(m: &Mutex<Meter>) -> std::sync::MutexGuard<'_, Meter> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Enregistre, dans l'ordre de libobs, couper / restaurer, surveillance,
/// appuyer pour couper et appuyer pour parler.
pub fn register_hotkeys(hk: &Arc<Hotkeys>, source: &Source, meter: &Arc<Mutex<Meter>>) -> StripHotkeys {
    let ctx = hk.create_context(source.hotkeys.clone());
    let pair = |set: fn(&mut Meter, bool) -> bool, on: bool| -> PairFn {
        let m = meter.clone();
        Arc::new(move |_, _, pressed| pressed && set(&mut lock(&m), on))
    };
    let mute: fn(&mut Meter, bool) -> bool = |m, on| {
        if m.muted == on {
            return false;
        }
        m.muted = on;
        m.hotkey_changed = true;
        true
    };
    let monitor: fn(&mut Meter, bool) -> bool = |m, on| {
        if m.monitoring == on {
            return false;
        }
        m.monitoring = on;
        m.hotkey_changed = true;
        true
    };
    let mut ids = Vec::new();
    let p = hk.register_pair(
        Some(ctx),
        RegistererType::Source,
        None,
        ["libobs.mute", "libobs.unmute"],
        ["Couper l'Audio", "Restaurer l'Audio"],
        [pair(mute, true), pair(mute, false)],
    );
    ids.extend(hk.pair(p).map(|p| p.id).unwrap_or_default());
    let p = hk.register_pair(
        Some(ctx),
        RegistererType::Source,
        None,
        ["libobs.monitor-on", "libobs.monitor-off"],
        ["Activer la surveillance", "Désactiver la surveillance"],
        [pair(monitor, true), pair(monitor, false)],
    );
    ids.extend(hk.pair(p).map(|p| p.id).unwrap_or_default());
    let m = meter.clone();
    ids.push(hk.register(
        Some(ctx),
        RegistererType::Source,
        None,
        "libobs.push-to-mute",
        "Push-to-mute",
        Arc::new(move |_, _, pressed| lock(&m).push.ptm_pressed = pressed),
    ));
    let m = meter.clone();
    ids.push(hk.register(
        Some(ctx),
        RegistererType::Source,
        None,
        "libobs.push-to-talk",
        "Appuyer-pour-parler",
        Arc::new(move |_, _, pressed| lock(&m).push.ptt_pressed = pressed),
    ));
    ids.retain(|&i| i != obs_hotkey::INVALID_HOTKEY_ID);
    StripHotkeys { hotkeys: hk.clone(), ctx, ids }
}

/// Balance (loi du sinus) puis mono forcé, appliqués au son de la source
/// avant ses filtres, comme `process_audio` de libobs. `stereo` : la
/// source est en stéréo ; `output_channels` : canaux de la sortie audio.
pub fn balance_and_mono(
    planes: &mut [Vec<f32>],
    frames: usize,
    balance: f32,
    mono: bool,
    stereo: bool,
    output_channels: usize,
) {
    let mono_output = output_channels == 1;
    if !mono_output && stereo && planes.len() >= 2 && (balance > 0.51 || balance < 0.49) {
        // En C, `M_PI / 2.0f` est un double : le produit se fait en double
        // et `sinf` reçoit le résultat arrondi en float.
        let left = (((1.0f32 - balance) as f64 * (std::f64::consts::PI / 2.0)) as f32).sin();
        let right = ((balance as f64 * (std::f64::consts::PI / 2.0)) as f32).sin();
        let (l, r) = planes.split_at_mut(1);
        for (x, y) in l[0][..frames].iter_mut().zip(&mut r[0][..frames]) {
            *x *= left;
            *y *= right;
        }
    }
    if !mono_output && mono {
        // `downmix_to_mono_planar` : la moyenne porte sur les canaux de la
        // sortie (ici bornés à ceux que la source fournit).
        let channels = output_channels.min(planes.len());
        if channels < 2 {
            return;
        }
        let channels_i = 1.0f32 / output_channels as f32;
        let (first, rest) = planes.split_at_mut(1);
        for ch in rest.iter().take(channels - 1) {
            for (x, y) in first[0][..frames].iter_mut().zip(&ch[..frames]) {
                *x += y;
            }
        }
        for x in &mut first[0][..frames] {
            *x *= channels_i;
        }
        for ch in rest.iter_mut().take(channels - 1) {
            ch[..frames].copy_from_slice(&first[0][..frames]);
        }
    }
}

pub const MINIMUM_LEVEL: f32 = -60.0;
pub const WARNING_LEVEL: f32 = -20.0;
pub const ERROR_LEVEL: f32 = -9.0;
pub const MINIMUM_INPUT_LEVEL: f32 = -50.0;
/// Décroissance « rapide », réglage par défaut d'OBS (`MeterDecayRate`).
pub const DECAY_FAST: f32 = 23.53;
const MAGNITUDE_INTEGRATION: f32 = 0.3;
const PEAK_HOLD_SECONDS: f32 = 20.0;
const INPUT_PEAK_HOLD_SECONDS: f32 = 1.0;
const CLIP_FLASH: Duration = Duration::from_millis(1000);

/// Niveaux affichés, avec l'inertie du vumètre d'OBS
/// (`VolumeMeter::calculateBallisticsForChannel`).
#[derive(Clone, Copy, Debug)]
pub struct Display {
    pub peak: [f32; MAX_AUDIO_CHANNELS],
    pub peak_hold: [f32; MAX_AUDIO_CHANNELS],
    hold_since: [Option<Instant>; MAX_AUDIO_CHANNELS],
    pub magnitude: [f32; MAX_AUDIO_CHANNELS],
    /// Crête d'entrée maintenue une seconde (témoin d'entrée d'OBS).
    pub input_hold: [f32; MAX_AUDIO_CHANNELS],
    input_since: [Option<Instant>; MAX_AUDIO_CHANNELS],
    /// Écrêtage : les barres restent rouges une seconde.
    pub clip_until: Option<Instant>,
    /// Aucun relevé depuis une demi-seconde.
    pub idle: bool,
    current: Levels,
}

fn silent_levels() -> Levels {
    let n = [f32::NEG_INFINITY; MAX_AUDIO_CHANNELS];
    Levels { magnitude: n, peak: n, input_peak: n }
}

impl Default for Display {
    fn default() -> Self {
        let n = [f32::NEG_INFINITY; MAX_AUDIO_CHANNELS];
        Self {
            peak: n,
            peak_hold: n,
            hold_since: [None; MAX_AUDIO_CHANNELS],
            magnitude: n,
            input_hold: n,
            input_since: [None; MAX_AUDIO_CHANNELS],
            clip_until: None,
            idle: true,
            current: silent_levels(),
        }
    }
}

impl Display {
    /// Un pas d'affichage, `dt` secondes après le précédent ; `decay` :
    /// décroissance de la crête en dB par seconde.
    pub fn step(&mut self, now: Instant, dt: f32, fresh: Option<Levels>, idle: bool, decay: f32) {
        if let Some(l) = fresh {
            self.current = l;
        }
        if self.clip_until.is_some_and(|t| now >= t) {
            self.clip_until = None;
        }
        if idle {
            // Plus rien depuis une demi-seconde (`detectIdle`).
            let clip = self.clip_until;
            *self = Display::default();
            self.clip_until = clip;
            return;
        }
        self.idle = false;
        for ch in 0..MAX_AUDIO_CHANNELS {
            let cur = self.current.peak[ch];
            if cur >= self.peak[ch] || self.peak[ch].is_nan() {
                self.peak[ch] = cur;
            } else {
                self.peak[ch] = (self.peak[ch] - decay * dt).clamp(cur.min(0.0), 0.0);
            }
            // Une crête à 0 dB ou plus allume l'écrêtage pour une seconde.
            if self.peak[ch] >= 0.0 && self.clip_until.is_none() {
                self.clip_until = Some(now + CLIP_FLASH);
            }
            let held_too_long =
                self.hold_since[ch].is_some_and(|t| now.duration_since(t).as_secs_f32() > PEAK_HOLD_SECONDS);
            if cur >= self.peak_hold[ch] || !self.peak_hold[ch].is_finite() || held_too_long {
                self.peak_hold[ch] = cur;
                self.hold_since[ch] = Some(now);
            }
            let input = self.current.input_peak[ch];
            let input_too_long =
                self.input_since[ch].is_some_and(|t| now.duration_since(t).as_secs_f32() > INPUT_PEAK_HOLD_SECONDS);
            if input >= self.input_hold[ch] || !self.input_hold[ch].is_finite() || input_too_long {
                self.input_hold[ch] = input;
                self.input_since[ch] = Some(now);
            }
            let mag = self.current.magnitude[ch];
            if !self.magnitude[ch].is_finite() {
                self.magnitude[ch] = mag;
            } else {
                let attack = (mag - self.magnitude[ch]) * (dt / MAGNITUDE_INTEGRATION) * 0.99;
                self.magnitude[ch] = (self.magnitude[ch] + attack).clamp(MINIMUM_LEVEL, 0.0);
            }
        }
    }

    pub fn clipping(&self) -> bool {
        self.clip_until.is_some()
    }
}

/// Filtres audio d'OBS qui ne sont pas encore portés.
const UNPORTED_AUDIO_FILTERS: [&str; 1] = ["async_delay_filter"];

/// Filtre de relecture audio : le son passe tel quel, gardé par
/// `replay_source::tap_audio`.
fn is_passthrough(id: &str) -> bool {
    id == crate::replay_source::FILTER_AUDIO_ID
}

/// Suppression du bruit (versions 1 et 2) : portée avec RNNoise à 48 kHz.
fn is_noise_suppress(id: &str) -> bool {
    id == "noise_suppress_filter" || id == "noise_suppress_filter_v2"
}

/// Filtres audio connus d'OBS, portés ou non ; les autres filtres d'une
/// source agissent sur l'image.
pub fn is_audio_filter(id: &str) -> bool {
    FILTER_IDS.contains(&id)
        || is_noise_suppress(id)
        || id == crate::vst_filter::ID
        || UNPORTED_AUDIO_FILTERS.contains(&id)
        || is_passthrough(id)
}

/// Un filtre audio de la source.
pub struct FilterSlot {
    /// Identifiant du filtre (le plug-in VST est rangé à ce nom).
    pub uuid: String,
    pub name: String,
    pub id: String,
    pub enabled: bool,
    /// Réglages, avec les valeurs par défaut du filtre.
    pub settings: Data,
    filter: Option<Box<dyn AudioFilter>>,
}

impl FilterSlot {
    fn new(uuid: String, name: String, id: String, enabled: bool, mut settings: Data) -> Self {
        filters::defaults(&id, &mut settings);
        Self { uuid, name, id, enabled, settings, filter: None }
    }
}

/// Les filtres audio d'une tranche, dans l'ordre d'OBS. Lus dans la
/// collection (la fenêtre Filtres les y écrit) et appliqués par le fil de
/// capture avant le vumètre.
#[derive(Default)]
pub struct Chain {
    /// Format du périphérique ouvert (`None` : pas de moteur).
    info: Option<AudioInfo>,
    pub slots: Vec<FilterSlot>,
}

impl Chain {
    pub fn from_source(source: &Source) -> Self {
        let slots: Vec<FilterSlot> = source
            .filters
            .iter()
            .filter(|f| is_audio_filter(&f.id))
            .map(|f| {
                FilterSlot::new(
                    f.uuid.clone(),
                    f.name.clone(),
                    crate::doc::filter_type(f).to_owned(),
                    f.enabled,
                    f.settings.clone(),
                )
            })
            .collect();
        Self { info: None, slots }
    }

    /// Suit les filtres audio de la source tels que la collection les a :
    /// mêmes filtres dans le même ordre, chacun relit ses réglages
    /// (`update` d'OBS, son état est gardé) ; sinon la chaîne est refaite.
    pub fn sync(&mut self, source: &Source) {
        let want: Vec<&Source> = source.filters.iter().filter(|f| is_audio_filter(&f.id)).collect();
        let same = want.len() == self.slots.len()
            && want.iter().zip(&self.slots).all(|(f, s)| crate::doc::filter_type(f) == s.id && f.uuid == s.uuid);
        if !same {
            let info = self.info;
            *self = Self::from_source(source);
            if let Some(info) = info {
                self.set_info(info);
            }
            return;
        }
        for (i, f) in want.into_iter().enumerate() {
            let slot = &mut self.slots[i];
            slot.name.clone_from(&f.name);
            slot.enabled = f.enabled;
            let mut settings = f.settings.clone();
            filters::defaults(&slot.id, &mut settings);
            if settings != slot.settings {
                slot.settings = settings;
                self.settings_changed(i);
            }
        }
    }

    pub fn info(&self) -> Option<AudioInfo> {
        self.info
    }

    /// Le périphérique est ouvert : chaque filtre est créé à son format.
    pub fn set_info(&mut self, info: AudioInfo) {
        self.info = Some(info);
        for i in 0..self.slots.len() {
            self.build(i);
        }
    }

    fn build(&mut self, i: usize) {
        filters::set_resampler_factory(make_resampler);
        let info = self.info;
        let slot = &mut self.slots[i];
        slot.filter = info.and_then(|info| {
            if slot.id == crate::vst_filter::ID {
                return Some(Box::new(crate::vst_filter::VstFilter::new(&slot.uuid, info)) as Box<dyn AudioFilter>);
            }
            filters::create(&slot.id, &mut slot.settings, info)
        });
    }

    /// Les réglages d'un filtre ont changé : il les relit (`update` d'OBS),
    /// ou il est recréé quand il n'existait pas ou que sa méthode change.
    pub fn settings_changed(&mut self, i: usize) {
        let slot = &mut self.slots[i];
        let wants_rnnoise = slot.settings.get_string("method") == "rnnoise";
        let method_changed = is_noise_suppress(&slot.id) && slot.filter.is_some() != wants_rnnoise;
        match &mut slot.filter {
            Some(f) if !method_changed => f.update(&mut slot.settings),
            _ => self.build(i),
        }
    }

    /// `video_tick` de chaque filtre, actif ou non (la chaîne latérale du
    /// compresseur y cherche sa source).
    pub fn video_tick(&mut self) {
        for f in self.slots.iter_mut().filter_map(|s| s.filter.as_mut()) {
            f.video_tick();
        }
    }

    /// Passe un paquet par les filtres actifs ; `false` quand l'un d'eux
    /// le retient.
    pub fn process(&mut self, packet: &mut AudioPacket) -> bool {
        self.slots.iter_mut().filter(|s| s.enabled).filter_map(|s| s.filter.as_mut()).all(|f| f.filter_packet(packet))
    }

    /// Pourquoi un filtre actif ne passe pas par le moteur (`None` s'il y
    /// passe, ou y passera dès qu'un périphérique est mesuré).
    pub fn problem(&self, i: usize) -> Option<String> {
        let slot = &self.slots[i];
        if slot.id == crate::vst_filter::ID {
            return crate::vst_filter::problem(&slot.uuid);
        }
        if slot.filter.is_some() {
            return None;
        }
        if UNPORTED_AUDIO_FILTERS.contains(&slot.id.as_str()) {
            return Some("pas encore porté".into());
        }
        if is_noise_suppress(&slot.id)
            && slot.settings.get_string("method") == "rnnoise"
            && let Some(info) = self.info.filter(|i| i.sample_rate != 48000)
            && crate::encoder_props::obs_bin_dir().is_none()
        {
            return Some(format!(
                "périphérique à {} Hz : RNNoise demande 48 kHz, et le rééchantillonneur d'OBS est introuvable",
                info.sample_rate
            ));
        }
        None
    }

    /// Noms des filtres actifs appliqués avant le vumètre.
    pub fn applied(&self) -> Vec<String> {
        (0..self.slots.len())
            .filter(|&i| self.slots[i].enabled && self.problem(i).is_none())
            .map(|i| self.slots[i].name.clone())
            .collect()
    }

    /// Filtres actifs ignorés, avec la raison.
    pub fn skipped(&self) -> Vec<String> {
        (0..self.slots.len())
            .filter(|&i| self.slots[i].enabled)
            .filter_map(|i| self.problem(i).map(|r| format!("{} ({r})", self.slots[i].name)))
            .collect()
    }
}

/// Rééchantillonneur de FFmpeg d'OBS pour les filtres (RNNoise hors de
/// 48 kHz).
struct Swr(obs_platform::resample::Resampler);

impl filters::Resample for Swr {
    fn convert(&mut self, planes: &[&[f32]], frames: usize) -> Vec<Vec<f32>> {
        self.0.convert(planes, frames)
    }
}

fn make_resampler(from: u32, to: u32, channels: usize) -> Option<Box<dyn filters::Resample>> {
    let bin = crate::encoder_props::obs_bin_dir()?;
    obs_platform::resample::Resampler::new(&bin, from, channels, to, channels)
        .map(|r| Box::new(Swr(r)) as Box<dyn filters::Resample>)
}

/// Propriétés audio avancées enregistrées par OBS pour la source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioProps {
    pub balance: f32,
    /// `OBS_SOURCE_FLAG_FORCE_MONO`.
    pub mono: bool,
    /// Décalage de synchronisation, en nanosecondes.
    pub sync: i64,
    pub monitoring: bool,
    /// Pistes 1 à 6 (bits 0 à 5).
    pub mixers: u32,
}

impl AudioProps {
    pub fn of(source: &Source) -> Self {
        Self {
            balance: source.balance,
            mono: source.flags & (1 << 1) != 0,
            sync: source.sync,
            monitoring: source.monitoring_enabled,
            mixers: source.mixers,
        }
    }
}

/// Réglages « appuyer pour couper / parler » enregistrés pour la source.
fn push_of(source: &Source) -> Push {
    Push {
        ptm_enabled: source.push_to_mute,
        ptm_delay: source.push_to_mute_delay,
        ptt_enabled: source.push_to_talk,
        ptt_delay: source.push_to_talk_delay,
        ..Push::default()
    }
}

/// Une tranche du mixeur.
pub struct Strip {
    pub name: String,
    pub uuid: String,
    /// Type de la source (`wasapi_output_capture`…).
    pub kind: String,
    pub global: bool,
    pub muted: bool,
    pub fader: Fader,
    pub meter: Arc<Mutex<Meter>>,
    pub display: Display,
    pub channels: usize,
    pub capture: Capture,
    /// Filtres audio, appliqués avant le vumètre (portés au bit près).
    pub chain: Arc<Mutex<Chain>>,
    pub props: AudioProps,
    /// Volume (multiplicateur) et sourdine tels qu'enregistrés dans la
    /// collection : un écart part dans le fichier.
    pub saved: (f32, bool),
    /// Périphérique ouvert (`device_id`) : s'il change, la capture rouvre.
    pub device: String,
    /// Curseur touché à la main depuis l'image précédente (arrête un fondu).
    pub touched: bool,
    /// Volume retenu par le mixeur de la scène au programme.
    pub linked: bool,
    /// Son reçu d'un lecteur de médias (`obs_source_output_audio`).
    feed: Option<Arc<Feed>>,
    /// « Source Clone » : la source dont le son est repris.
    clone_target: Option<String>,
    /// Capture du son d'une application (source dédiée, ou son d'une
    /// capture de fenêtre ou de jeu) et la cible qu'elle suit.
    process: Option<(obs_platform::appaudio::ProcessAudio, ProcessTarget)>,
    _stream: Option<cpal::Stream>,
}

/// Fréquence du mixage (`samples_per_sec` du profil), demandée à la
/// capture audio d'une application.
static OUTPUT_RATE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(48000);

/// Règle la fréquence du mixage (au chargement du profil).
pub fn set_output_rate(rate: u32) {
    OUTPUT_RATE.store(rate, std::sync::atomic::Ordering::Relaxed);
}

/// `audio_output_get_sample_rate(obs_get_audio())`
pub fn output_rate() -> u32 {
    OUTPUT_RATE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Fenêtre suivie par une capture audio d'application : valeur `window`
/// enregistrée et priorité.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessTarget {
    pub window: String,
    pub priority: i64,
}

/// Cible du son d'application d'une source : la source dédiée
/// (`wasapi_process_output_capture`), ou la source enfant que
/// `setup_audio_source` crée pour une capture de fenêtre ou de jeu dont
/// « Capturer l'audio » est coché (fenêtre passée seulement en mode
/// « fenêtre » pour le jeu).
pub fn process_target(source: &Source) -> Option<ProcessTarget> {
    let s = &source.settings;
    // Jeu accroché puis décroché : `reconfigure_audio_source`, fenêtre du
    // jeu en priorité « classe ».
    if source.id == "game_capture"
        && s.get_bool("capture_audio")
        && let Some(w) = game_audio().get(&source.uuid)
    {
        return Some(ProcessTarget { window: w.clone(), priority: 0 });
    }
    let window = s.get_string("window").to_owned();
    let priority = s.get_int("priority");
    match source.id.as_str() {
        "wasapi_process_output_capture" => Some(ProcessTarget { window, priority }),
        "window_capture" if s.get_bool("capture_audio") => Some(ProcessTarget { window, priority }),
        "game_capture" if s.get_bool("capture_audio") => Some(if s.get_string("capture_mode") == "window" {
            ProcessTarget { window, priority }
        } else {
            ProcessTarget { window: String::new(), priority: 0 }
        }),
        _ => None,
    }
}

fn game_audio() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, String>> {
    static M: std::sync::OnceLock<Mutex<std::collections::HashMap<String, String>>> = std::sync::OnceLock::new();
    M.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

static GAME_AUDIO_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Fenêtre du son d'une capture de jeu (`None` : celle des réglages).
pub fn game_audio_window(uuid: &str, window: Option<String>) {
    let mut m = game_audio();
    let changed = match window {
        Some(w) => m.insert(uuid.to_owned(), w.clone()).as_ref() != Some(&w),
        None => m.remove(uuid).is_some(),
    };
    if changed {
        GAME_AUDIO_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// Change quand une capture de jeu accroche ou décroche une fenêtre.
pub fn game_audio_generation() -> u64 {
    GAME_AUDIO_GEN.load(std::sync::atomic::Ordering::Acquire)
}

/// Ouvre la capture audio d'une application vers la tranche : chaque
/// paquet passe par la voie de la source (filtres, vumètre, pistes).
fn open_process(
    source: &Source,
    target: &ProcessTarget,
    meter: &Arc<Mutex<Meter>>,
    chain: &Arc<Mutex<Chain>>,
    output_channels: usize,
) -> (obs_platform::appaudio::ProcessAudio, Arc<Feed>) {
    let f = Arc::new(Feed {
        sink: Mutex::new(Sink::new(&source.uuid, meter, chain, output_channels, None)),
        format: Mutex::new(None),
    });
    let feed = f.clone();
    let channels = output_channels.clamp(1, MAX_AUDIO_CHANNELS) as u16;
    let rate = OUTPUT_RATE.load(std::sync::atomic::Ordering::Relaxed);
    let cb = Box::new(move |data: &[f32], frames: usize, ch: u16, rate: u32| {
        let n = usize::from(ch);
        let planes: Vec<Vec<f32>> = (0..n).map(|c| data.chunks_exact(n).take(frames).map(|s| s[c]).collect()).collect();
        feed.push(planes, rate);
    });
    let info = obs_platform::capture::WindowInfo::decode(&target.window).unwrap_or_default();
    (obs_platform::appaudio::ProcessAudio::new(info, target.priority, rate, channels, cb), f)
}

impl Strip {
    /// Crée la tranche d'une source, avec son volume et sa sourdine
    /// enregistrés, et ouvre son périphérique si c'en est un.
    pub fn new(source: &Source, global: bool, output_channels: usize, meter: Arc<Mutex<Meter>>) -> Self {
        // Le mixeur d'OBS utilise la courbe logarithmique.
        let mut fader = Fader::new(FaderType::Log);
        fader.source_volume_changed(source.volume);

        let chain = Arc::new(Mutex::new(Chain::from_source(source)));
        let mut feed = None;
        let mut process = None;
        let target = process_target(source);
        let (stream, capture, channels) = match source.id.as_str() {
            "wasapi_input_capture" => open(source, false, &meter, &chain, output_channels),
            "wasapi_output_capture" => open(source, true, &meter, &chain, output_channels),
            _ if let Some(t) = target => {
                let (p, f) = open_process(source, &t, &meter, &chain, output_channels);
                process = Some((p, t));
                feed = Some(f);
                (None, Capture::Waiting("audio d'une application"), output_channels)
            }
            // `source_clone_audio_callback` : le son de la cible arrive par
            // `follow_clone`.
            crate::source_clone::ID => {
                feed = Some(Arc::new(Feed {
                    sink: Mutex::new(Sink::new(&source.uuid, &meter, &chain, output_channels, None)),
                    format: Mutex::new(None),
                }));
                (None, Capture::Waiting("source clonée"), output_channels)
            }
            "ffmpeg_source" | "vlc_source" | "dshow_input" | "browser_source" | crate::replay_source::ID => {
                let f = Arc::new(Feed {
                    sink: Mutex::new(Sink::new(&source.uuid, &meter, &chain, output_channels, None)),
                    format: Mutex::new(None),
                });
                feeds().insert(source.uuid.clone(), Arc::downgrade(&f));
                feed = Some(f);
                let what = match source.id.as_str() {
                    "dshow_input" => "périphérique de capture",
                    "browser_source" => "navigateur",
                    crate::replay_source::ID => "relecture",
                    _ => "lecture de médias",
                };
                (None, Capture::Waiting(what), output_channels)
            }
            _ => (None, Capture::NotPorted("capture vidéo"), output_channels),
        };
        Self {
            name: source.name.clone(),
            uuid: source.uuid.clone(),
            kind: source.id.clone(),
            global,
            muted: source.muted,
            fader,
            meter,
            display: Display::default(),
            channels,
            capture,
            chain,
            props: AudioProps::of(source),
            saved: (source.volume, source.muted),
            device: source.settings.get_string("device_id").to_owned(),
            touched: false,
            linked: false,
            feed,
            clone_target: None,
            process,
            _stream: stream,
        }
    }

    /// « Source Clone » : la tranche reprend le son de `target`
    /// (`obs_source_add_audio_capture_callback`), ou plus rien.
    pub fn follow_clone(&mut self, target: Option<&str>) {
        if self.clone_target.as_deref() == target {
            return;
        }
        let mut taps = clone_taps();
        if let Some(old) = self.clone_target.take()
            && let Some(v) = taps.get_mut(&old)
        {
            v.retain(|(u, _)| *u != self.uuid);
        }
        if let (Some(t), Some(f)) = (target, &self.feed) {
            taps.entry(t.to_owned()).or_default().push((self.uuid.clone(), Arc::downgrade(f)));
            self.clone_target = Some(t.to_owned());
        }
    }

    /// Source reprise par cette tranche « Source Clone ».
    #[cfg(test)]
    pub fn clone_target(&self) -> Option<&str> {
        self.clone_target.as_deref()
    }

    /// Rouvre la capture si le périphérique choisi a changé (fenêtre
    /// Propriétés) ; volume, sourdine et filtres restent.
    pub fn follow_device(&mut self, source: &Source, output_channels: usize) {
        // Son d'une application : `Update` (fenêtre ou priorité changée).
        // Pour une capture de fenêtre ou de jeu, `settings_changed` : la
        // priorité seule ne compte que si une fenêtre est choisie.
        if let Some((p, cur)) = &mut self.process {
            if let Some(t) = process_target(source) {
                let child = source.id != "wasapi_process_output_capture";
                let changed =
                    t.window != cur.window || (t.priority != cur.priority && (!child || !t.window.is_empty()));
                if changed {
                    let info = obs_platform::capture::WindowInfo::decode(&t.window).unwrap_or_default();
                    p.update(info, t.priority);
                    *cur = t;
                }
            }
            return;
        }
        let wanted = source.settings.get_string("device_id");
        if wanted == self.device {
            return;
        }
        let loopback = match source.id.as_str() {
            "wasapi_input_capture" => false,
            "wasapi_output_capture" => true,
            _ => return,
        };
        // L'ancien flux se ferme avant d'ouvrir le nouveau.
        self._stream = None;
        let (stream, capture, channels) = open(source, loopback, &self.meter, &self.chain, output_channels);
        self._stream = stream;
        self.capture = capture;
        self.channels = channels;
        self.device = wanted.to_owned();
    }

    /// Source active (au programme, ou canal global) : la capture audio
    /// d'une application ne réessaie que dans cet état.
    pub fn set_active(&self, active: bool) {
        if let Some((p, _)) = &self.process {
            p.set_active(active);
        }
    }

    /// La tranche capture le son d'une application.
    pub fn has_process(&self) -> bool {
        self.process.is_some()
    }

    /// Reprend le volume et la sourdine de la collection (après « Annuler »).
    pub fn apply_saved(&mut self, volume: f32, muted: bool) {
        if (volume, muted) == self.saved {
            return;
        }
        self.fader.source_volume_changed(volume);
        self.meter.lock().unwrap_or_else(|e| e.into_inner()).volmeter.set_volume(volume);
        self.set_muted(muted);
        self.saved = (volume, muted);
    }

    /// Reprend les propriétés avancées (fenêtre, ou « Annuler ») : la
    /// capture applique aussitôt balance et mono.
    pub fn apply_props(&mut self, p: AudioProps) {
        self.props = p;
        let mut m = self.meter.lock().unwrap_or_else(|e| e.into_inner());
        m.balance = p.balance;
        m.mono = p.mono;
    }

    /// Règle le volume depuis le curseur (déflexion de 0 à 1).
    pub fn set_deflection(&mut self, def: f32) {
        self.touched = true;
        self.fader.set_deflection(def);
        let mul = self.fader.mul();
        self.meter.lock().unwrap_or_else(|e| e.into_inner()).volmeter.set_volume(mul);
    }

    /// Règle le volume en dB (fenêtre des propriétés avancées).
    pub fn set_db(&mut self, db: f32) {
        self.touched = true;
        self.fader.set_db(db);
        let mul = self.fader.mul();
        self.meter.lock().unwrap_or_else(|e| e.into_inner()).volmeter.set_volume(mul);
    }

    /// Volume posé par un fondu du mixeur lié à la scène.
    pub fn fade_to(&mut self, mul: f32) {
        self.fader.set_mul(mul);
        let mul = self.fader.mul();
        self.meter.lock().unwrap_or_else(|e| e.into_inner()).volmeter.set_volume(mul);
    }

    /// Coupe ou rétablit le son (le vumètre suit, comme dans OBS).
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.meter.lock().unwrap_or_else(|e| e.into_inner()).muted = muted;
    }

    /// Crête d'entrée maintenue, canal le plus fort.
    pub fn loudest_input(&self) -> f32 {
        self.display.input_hold[..self.channels.clamp(1, MAX_AUDIO_CHANNELS)]
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max)
    }

    /// Avance l'affichage du vumètre.
    pub fn tick(&mut self, now: Instant, dt: f32, decay: f32) {
        if let Some(f) = &self.feed
            && let Some((rate, ch)) = *f.format.lock().unwrap_or_else(|e| e.into_inner())
        {
            self.capture = Capture::Live { rate, channels: ch };
            self.channels = usize::from(ch).min(MAX_AUDIO_CHANNELS).min(self.channels_out()).max(1);
        }
        let (fresh, idle) = {
            let mut m = self.meter.lock().unwrap_or_else(|e| e.into_inner());
            let idle = m.last_update.is_none_or(|t| now.duration_since(t).as_secs_f32() > 0.5);
            (m.pending.take(), idle)
        };
        self.display.step(now, dt, fresh, idle, decay);
    }

    /// Noms des filtres appliqués, et des filtres ignorés avec la raison.
    pub fn filter_lists(&self) -> (Vec<String>, Vec<String>) {
        let c = self.chain.lock().unwrap_or_else(|e| e.into_inner());
        (c.applied(), c.skipped())
    }

    pub fn is_live(&self) -> bool {
        matches!(self.capture, Capture::Live { .. })
    }

    fn channels_out(&self) -> usize {
        self.feed
            .as_ref()
            .map_or(MAX_AUDIO_CHANNELS, |f| f.sink.lock().unwrap_or_else(|e| e.into_inner()).output_channels)
    }
}

/// Chemin du son d'une source vers le mixage, comme `process_audio` puis
/// `source_output_audio_data` : balance et mono, filtres audio, vumètre,
/// pistes des sorties et écoute.
pub(crate) struct Sink {
    meter: Arc<Mutex<Meter>>,
    chain: Arc<Mutex<Chain>>,
    uuid: String,
    output_channels: usize,
    /// Horodatage des paquets, au fil des échantillons (la suppression du
    /// bruit s'en sert pour repérer les coupures).
    timestamp: u64,
    /// Format donné aux filtres : ils suivent celui de la source.
    info: Option<(u32, usize)>,
}

impl Sink {
    fn new(
        uuid: &str,
        meter: &Arc<Mutex<Meter>>,
        chain: &Arc<Mutex<Chain>>,
        output_channels: usize,
        info: Option<(u32, usize)>,
    ) -> Self {
        Self { meter: meter.clone(), chain: chain.clone(), uuid: uuid.to_owned(), output_channels, timestamp: 1, info }
    }

    /// Un paquet de `frames` échantillons par canal (`planes`, un par
    /// canal, rendus vidés de leur contenu traité).
    pub(crate) fn push(&mut self, planes: &mut Vec<Vec<f32>>, frames: usize, rate: u32) {
        let n = planes.len().min(MAX_AUDIO_CHANNELS);
        planes.truncate(n);
        if n == 0 || frames == 0 {
            return;
        }
        if self.info != Some((rate, n)) {
            self.chain.lock().unwrap_or_else(|e| e.into_inner()).set_info(AudioInfo { sample_rate: rate, channels: n });
            self.info = Some((rate, n));
        }
        let (balance, mono) = {
            let m = self.meter.lock().unwrap_or_else(|e| e.into_inner());
            (m.balance, m.mono)
        };
        balance_and_mono(planes, frames, balance, mono, n == 2, self.output_channels);
        let mut packet = AudioPacket { planes: std::mem::take(planes), frames, timestamp: self.timestamp };
        self.timestamp += frames as u64 * 1_000_000_000 / rate.max(1) as u64;
        // Un filtre qui retient l'audio (comme le C qui renvoie NULL) :
        // la source ne sort rien pour ce paquet.
        let out = self.chain.lock().unwrap_or_else(|e| e.into_inner()).process(&mut packet);
        *planes = packet.planes;
        if !out {
            return;
        }
        let refs: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
        let mut m = self.meter.lock().unwrap_or_else(|e| e.into_inner());
        // `source_muted` : sourdine, ou appuyer pour couper / parler.
        let user_muted = m.muted;
        let silenced = m.push.muted(now_ns(), user_muted);
        let levels = m.volmeter.process(&refs, packet.frames as u32, silenced);
        m.ws_muted = silenced;
        m.latest = Some(levels);
        m.ws.process(&refs, packet.frames, now_ns());
        m.pending = Some(match m.pending {
            Some(prev) => merge(prev, levels),
            None => levels,
        });
        m.last_update = Some(Instant::now());
        drop(m);
        // `source_signal_audio_data` : l'audio filtré, avant le volume, vers
        // les compresseurs qui écoutent cette source.
        filters::capture_audio(&self.uuid, &refs, packet.frames, silenced);
        // `replay_filter_audio` : les filtres de relecture gardent le son
        // filtré (avant le volume, sourdine comprise).
        crate::replay_source::tap_audio(&self.uuid, &refs, packet.frames, rate);
        // `source_clone_audio_callback` : les « Source Clone » qui
        // reprennent ce son (sourdine comprise, comme le module).
        clone_tap(&self.uuid, &refs, packet.frames, rate);
        // Vers les pistes des sorties (enregistrement, diffusion).
        crate::mixbus::global().push(&self.uuid, planes, packet.frames, rate, silenced);
        // Écoute : la sourdine n'y change rien (`on_audio_playback`).
        crate::mixbus::monitor().push(&self.uuid, planes, packet.frames, rate, false);
    }
}

/// Tranches « Source Clone » à nourrir, par source reprise : (clone, voie).
type Taps = std::collections::HashMap<String, Vec<(String, std::sync::Weak<Feed>)>>;

fn clone_taps() -> std::sync::MutexGuard<'static, Taps> {
    static TAPS: std::sync::LazyLock<Mutex<Taps>> = std::sync::LazyLock::new(Default::default);
    let mut m = TAPS.lock().unwrap_or_else(|e| e.into_inner());
    m.retain(|_, v| {
        v.retain(|(_, w)| w.strong_count() > 0);
        !v.is_empty()
    });
    m
}

/// Le son filtré de `uuid` vers les clones qui le reprennent. Deux clones
/// qui se reprennent l'un l'autre s'arrêtent au premier tour (leur voie
/// est déjà en cours de traitement sur ce fil).
fn clone_tap(uuid: &str, planes: &[&[f32]], frames: usize, rate: u32) {
    thread_local! {
        static ACTIVE: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let feeds: Vec<(String, Arc<Feed>)> = match clone_taps().get(uuid) {
        Some(v) => v.iter().filter_map(|(u, w)| Some((u.clone(), w.upgrade()?))).collect(),
        None => return,
    };
    ACTIVE.with_borrow_mut(|a| a.push(uuid.to_owned()));
    for (clone, f) in feeds {
        if ACTIVE.with_borrow(|a| a.contains(&clone)) {
            continue;
        }
        f.push(planes.iter().map(|p| p[..frames.min(p.len())].to_vec()).collect(), rate);
    }
    ACTIVE.with_borrow_mut(|a| a.pop());
}

/// Son d'une source sans périphérique, poussé par son lecteur.
pub(crate) struct Feed {
    sink: Mutex<Sink>,
    /// Fréquence et canaux du dernier paquet reçu.
    format: Mutex<Option<(u32, u16)>>,
}

impl Feed {
    pub(crate) fn push(&self, mut planes: Vec<Vec<f32>>, rate: u32) {
        let frames = planes.first().map_or(0, Vec::len);
        *self.format.lock().unwrap_or_else(|e| e.into_inner()) = Some((rate, planes.len() as u16));
        self.sink.lock().unwrap_or_else(|e| e.into_inner()).push(&mut planes, frames, rate);
    }
}

fn feeds() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, std::sync::Weak<Feed>>> {
    static FEEDS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, std::sync::Weak<Feed>>>> =
        std::sync::LazyLock::new(Default::default);
    let mut m = FEEDS.lock().unwrap_or_else(|e| e.into_inner());
    m.retain(|_, w| w.strong_count() > 0);
    m
}

/// Voie du son d'une source privée sans tranche (vidéo d'un stinger) :
/// volume 1, aucun filtre, vers les pistes des sorties et l'écoute.
pub(crate) fn private_feed(uuid: &str, output_channels: usize) -> Arc<Feed> {
    let mut d = Data::new();
    d.set_string("id", "ffmpeg_source");
    d.set_string("versioned_id", "ffmpeg_source");
    d.set_string("uuid", uuid);
    d.set_string("name", uuid);
    let src = Source::from_data(&d);
    let meter = Meter::for_source(&src, false);
    let chain = Arc::new(Mutex::new(Chain::from_source(&src)));
    let f = Arc::new(Feed {
        sink: Mutex::new(Sink::new(uuid, &meter, &chain, output_channels, None)),
        format: Mutex::new(None),
    });
    feeds().insert(uuid.to_owned(), Arc::downgrade(&f));
    f
}

/// Format du dernier paquet reçu par la voie `uuid` (tests).
#[cfg(test)]
pub(crate) fn feed_format(uuid: &str) -> Option<(u32, u16)> {
    *feed(uuid)?.format.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tranche du mixeur qui reçoit le son de la source `uuid`, s'il y en a.
pub(crate) fn feed(uuid: &str) -> Option<Arc<Feed>> {
    feeds().get(uuid).and_then(std::sync::Weak::upgrade)
}

/// Garde, canal par canal, le plus fort de deux relevés.
fn merge(a: Levels, b: Levels) -> Levels {
    let m = |x: [f32; 8], y: [f32; 8]| std::array::from_fn(|i| if y[i] > x[i] || x[i].is_nan() { y[i] } else { x[i] });
    Levels {
        magnitude: m(a.magnitude, b.magnitude),
        peak: m(a.peak, b.peak),
        input_peak: m(a.input_peak, b.input_peak),
    }
}

/// Ouvre l'entrée (ou la sortie en boucle) désignée par `device_id`.
fn open(
    source: &Source,
    loopback: bool,
    meter: &Arc<Mutex<Meter>>,
    chain: &Arc<Mutex<Chain>>,
    output_channels: usize,
) -> (Option<cpal::Stream>, Capture, usize) {
    let fail = |msg: String| (None, Capture::Failed(msg), output_channels);
    let host = cpal::default_host();
    let wanted = source.settings.get_string("device_id");
    let device = if wanted.is_empty() || wanted == "default" {
        if loopback { host.default_output_device() } else { host.default_input_device() }
    } else {
        let list = if loopback { host.output_devices() } else { host.input_devices() };
        list.ok().and_then(|mut it| it.find(|d| d.id().is_ok_and(|id| id.id() == wanted)))
    };
    let Some(device) = device else {
        return fail("périphérique absent".into());
    };
    let config = if loopback { device.default_output_config() } else { device.default_input_config() };
    let config = match config {
        Ok(c) => c,
        Err(e) => return fail(format!("format inconnu : {e}")),
    };
    if config.sample_format() != cpal::SampleFormat::F32 {
        return fail(format!("échantillons {} : seul le flottant est lu pour l'instant", config.sample_format()));
    }
    let rate = config.sample_rate();
    let channels = config.channels();
    let n = (channels as usize).min(MAX_AUDIO_CHANNELS);
    let shown = n.min(output_channels).max(1);

    // Les filtres audio de la source, au format du périphérique.
    chain.lock().unwrap_or_else(|e| e.into_inner()).set_info(AudioInfo { sample_rate: rate, channels: n });
    let mut sink = Sink::new(&source.uuid, meter, chain, output_channels, Some((rate, n)));
    let mut planes: Vec<Vec<f32>> = vec![Vec::new(); n];
    let stream = device.build_input_stream(
        config.into(),
        move |data: &[f32], _: &cpal::InputCallbackInfo| {
            let frames = data.len() / channels as usize;
            planes.resize(n, Vec::new());
            for (ch, plane) in planes.iter_mut().enumerate() {
                plane.clear();
                plane.extend(data.chunks_exact(channels as usize).map(|f| f[ch]));
            }
            sink.push(&mut planes, frames, rate);
            planes.resize(n, Vec::new());
        },
        |_| {},
        None,
    );
    match stream {
        Ok(s) => match s.play() {
            Ok(()) => (Some(s), Capture::Live { rate, channels }, shown),
            Err(e) => fail(format!("lecture impossible : {e}")),
        },
        Err(e) => fail(format!("ouverture impossible : {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `source_muted` : appuyer pour parler coupe tant que la touche n'est
    /// pas enfoncée, et le délai prolonge l'effet après le relâchement.
    #[test]
    fn appuyer_pour_parler_et_delai() {
        let mut p = Push { ptt_enabled: true, ptt_delay: 200, ..Push::default() };
        assert!(p.muted(1_000_000_000, false));
        p.ptt_pressed = true;
        assert!(!p.muted(1_000_000_000, false));
        p.ptt_pressed = false;
        // 199 ms après : encore ouvert ; 200 ms après : coupé.
        assert!(!p.muted(1_199_000_000, false));
        assert!(p.muted(1_200_000_000, false));
        // Appuyer pour couper : coupe pendant l'appui et le délai.
        let mut q = Push { ptm_enabled: true, ptm_delay: 100, ..Push::default() };
        assert!(!q.muted(10, false));
        q.ptm_pressed = true;
        assert!(q.muted(10, false));
        q.ptm_pressed = false;
        assert!(q.muted(10 + 99_000_000, false));
        assert!(!q.muted(10 + 100_000_000, false));
        // Désactivé : la touche ne change rien ; la sourdine reste.
        let mut r = Push { ptt_pressed: true, ..Push::default() };
        assert!(!r.muted(5, false));
        assert!(r.muted(5, true));
    }

    /// Touches lues dans « hotkeys » de la source, puis déclenchées.
    #[test]
    fn raccourcis_audio_de_la_source() {
        use obs_hotkey::{Key, KeyCombination};
        let json = r#"{"name": "Micro", "uuid": "u", "id": "wasapi_input_capture", "settings": {},
            "push-to-talk": true,
            "hotkeys": {"libobs.push-to-talk": [{"key": "OBS_KEY_V"}], "libobs.mute": [{"key": "OBS_KEY_M"}],
                        "libobs.unmute": [{"key": "OBS_KEY_U"}]}}"#;
        let src = Source::from_data(&Data::from_json(json).unwrap());
        let hk = Arc::new(Hotkeys::new(None));
        let meter = Arc::new(Mutex::new(Meter {
            volmeter: Volmeter::new(FaderType::Log),
            pending: None,
            latest: None,
            last_update: None,
            muted: false,
            balance: 0.5,
            mono: false,
            push: push_of(&src),
            monitoring: false,
            hotkey_changed: false,
            ws: obs_audio::WsMeter::default(),
            ws_muted: false,
        }));
        let reg = register_hotkeys(&hk, &src, &meter);
        // Comme le fil des raccourcis : `query` lit les touches enfoncées.
        // Modificateurs stricts (défaut de libobs) : un premier passage arme
        // les combinaisons.
        hk.query(|_| false);
        let (v, m, u) = (Key::from_name("OBS_KEY_V"), Key::from_name("OBS_KEY_M"), Key::from_name("OBS_KEY_U"));
        hk.query(|k| k == v);
        assert!(meter.lock().unwrap().push.ptt_pressed);
        assert!(!meter.lock().unwrap().push.muted(1, false));
        hk.query(|_| false);
        assert!(!meter.lock().unwrap().push.ptt_pressed);
        hk.query(|k| k == m);
        assert!(meter.lock().unwrap().muted && meter.lock().unwrap().hotkey_changed);
        hk.query(|_| false);
        hk.query(|k| k == u);
        assert!(!meter.lock().unwrap().muted);
        hk.query(|_| false);
        // Tranche retirée : ses raccourcis aussi.
        drop(reg);
        hk.query(|k| k == v);
        assert!(!meter.lock().unwrap().push.ptt_pressed);
        let _ = KeyCombination::new(0, v);
    }

    /// Balance et mono comparés aux formules de `process_audio` (libobs).
    #[test]
    fn balance_et_mono_comme_libobs() {
        let mut p = vec![vec![1.0f32, -0.5], vec![0.25, 0.75]];
        balance_and_mono(&mut p, 2, 0.25, false, true, 2);
        let l = ((0.75f64 * (std::f64::consts::PI / 2.0)) as f32).sin();
        let r = ((0.25f64 * (std::f64::consts::PI / 2.0)) as f32).sin();
        assert_eq!(p[0], vec![1.0 * l, -0.5 * l]);
        assert_eq!(p[1], vec![0.25 * r, 0.75 * r]);
        // Près du centre (0,49 à 0,51) rien ne bouge ; sortie mono non plus.
        let mut q = vec![vec![1.0f32], vec![0.5]];
        balance_and_mono(&mut q, 1, 0.505, false, true, 2);
        balance_and_mono(&mut q, 1, 0.0, true, true, 1);
        assert_eq!(q, vec![vec![1.0], vec![0.5]]);
        // Mono forcé : moyenne recopiée sur tous les canaux.
        balance_and_mono(&mut q, 1, 0.5, true, true, 2);
        assert_eq!(q, vec![vec![(1.0f32 + 0.5) * 0.5], vec![0.75]]);
        // Source mono : pas de balance.
        let mut m = vec![vec![1.0f32]];
        balance_and_mono(&mut m, 1, 0.0, false, false, 2);
        assert_eq!(m, vec![vec![1.0]]);
    }

    fn levels(peak: f32, input: f32) -> Levels {
        Levels { magnitude: [peak - 3.0; 8], peak: [peak; 8], input_peak: [input; 8] }
    }

    fn filtre(name: &str, versioned: &str, settings: Data) -> Source {
        let mut f = Source::from_data(&Data::new());
        f.name = name.into();
        f.id = versioned.trim_end_matches("_v2").into();
        f.versioned_id = versioned.into();
        f.enabled = true;
        f.settings = settings;
        f
    }

    /// Les filtres écrits dans la collection s'appliquent au paquet suivant.
    #[test]
    fn chaine_suit_la_collection() {
        let mut src = Source::from_data(&Data::new());
        src.filters.push(filtre("Gain", "gain_filter", Data::new()));
        let mut c = Chain::from_source(&src);
        assert!(c.problem(0).is_none(), "sans périphérique, le gain attend sans erreur");
        c.set_info(AudioInfo { sample_rate: 48000, channels: 1 });
        let run = |c: &mut Chain| {
            let mut p = AudioPacket { planes: vec![vec![0.1; 480]], frames: 480, timestamp: 1 };
            assert!(c.process(&mut p));
            p.planes[0][0]
        };
        assert_eq!(run(&mut c), 0.1);
        src.filters[0].settings.set_double("db", 20.0);
        c.sync(&src);
        assert!((run(&mut c) - 1.0).abs() < 1e-6, "+20 dB multiplie par 10");
        src.filters[0].enabled = false;
        c.sync(&src);
        assert_eq!(run(&mut c), 0.1, "désactivé, le son passe tel quel");

        // Suppression du bruit v2 sans réglage : RNNoise par défaut, comme
        // OBS (la v1 serait en Speex). Un filtre vidéo est laissé de côté.
        src.filters.push(filtre("Netteté", "sharpness_filter_v2", Data::new()));
        src.filters.push(filtre("Suppression du bruit", "noise_suppress_filter_v2", Data::new()));
        c.sync(&src);
        assert_eq!(c.slots.len(), 2);
        assert!(c.problem(1).is_none());
        src.filters[2].settings.set_string("method", "speex");
        c.sync(&src);
        assert!(c.problem(1).is_none(), "Speex passe par le moteur");
        src.filters[2].settings.set_string("method", "rnnoise");
        c.sync(&src);
        assert!(c.problem(1).is_none());
        assert_eq!(c.applied(), vec!["Suppression du bruit".to_owned()]);
        // Renommé dans la collection : la tranche suit.
        src.filters[2].name = "Micro propre".into();
        c.sync(&src);
        assert_eq!(c.applied(), vec!["Micro propre".to_owned()]);
    }

    /// RNNoise sur un micro à 44,1 kHz : la tranche passe par 48 kHz et
    /// revient (FFmpeg d'OBS) ; un souffle est fortement atténué.
    #[test]
    fn rnnoise_hors_48_khz() {
        if crate::encoder_props::obs_bin_dir().is_none() {
            return;
        }
        // Rapport d'énergie sortie / entrée pour un bruit blanc, à une
        // fréquence donnée.
        let ratio = |rate: u32| {
            let mut src = Source::from_data(&Data::new());
            src.filters.push(filtre("Suppression du bruit", "noise_suppress_filter_v2", Data::new()));
            let mut c = Chain::from_source(&src);
            c.set_info(AudioInfo { sample_rate: rate, channels: 1 });
            assert!(c.problem(0).is_none());
            assert_eq!(c.applied().len(), 1);
            let n = rate as usize / 100;
            let mut x: u32 = 1;
            let (mut e_in, mut e_out, mut n_out) = (0f64, 0f64, 0usize);
            for k in 0..300u64 {
                let plane: Vec<f32> = (0..n)
                    .map(|_| {
                        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                        ((x >> 16) as f32 / 32768.0 - 1.0) * 0.2
                    })
                    .collect();
                if k >= 100 {
                    e_in += plane.iter().map(|s| f64::from(s * s)).sum::<f64>();
                }
                let mut p = AudioPacket { planes: vec![plane], frames: n, timestamp: 1 + k * 10_000_000 };
                if c.process(&mut p) {
                    assert_eq!(p.frames, n);
                    if k >= 100 {
                        e_out += p.planes[0].iter().map(|s| f64::from(s * s)).sum::<f64>();
                        n_out += 1;
                    }
                }
            }
            assert!(n_out >= 195, "{n_out}");
            e_out / e_in
        };
        let (r48, r44) = (ratio(48000), ratio(44100));
        eprintln!("rapports 48 kHz {r48:.4} / 44,1 kHz {r44:.4}");
        assert!(r44 < 0.5 && r44 < r48 * 3.0 + 0.02, "{r48} {r44}");
    }

    #[test]
    fn ecretage_puis_retour() {
        let t0 = Instant::now();
        let mut d = Display::default();
        d.step(t0, 0.016, Some(levels(0.5, 0.5)), false, DECAY_FAST);
        assert!(d.clipping(), "une crête au-dessus de 0 dB allume l'écrêtage");
        d.step(t0 + Duration::from_millis(500), 0.016, Some(levels(-30.0, -30.0)), false, DECAY_FAST);
        assert!(d.clipping(), "l'écrêtage dure une seconde");
        d.step(t0 + Duration::from_millis(1100), 0.016, Some(levels(-30.0, -30.0)), false, DECAY_FAST);
        assert!(!d.clipping());
    }

    #[test]
    fn decroissance_et_maintien() {
        let t0 = Instant::now();
        let mut d = Display::default();
        d.step(t0, 0.016, Some(levels(-10.0, -10.0)), false, DECAY_FAST);
        // Le son tombe : la crête descend de 23,53 dB/s, le maintien reste.
        d.step(t0 + Duration::from_millis(100), 0.1, Some(levels(-50.0, -50.0)), false, DECAY_FAST);
        assert!((d.peak[0] - (-10.0 - 2.353)).abs() < 1e-3, "{}", d.peak[0]);
        assert_eq!(d.peak_hold[0], -10.0);
        // La crête d'entrée maintenue retombe après une seconde.
        assert_eq!(d.input_hold[0], -10.0);
        d.step(t0 + Duration::from_millis(1200), 0.016, None, false, DECAY_FAST);
        assert_eq!(d.input_hold[0], -50.0);
        // Plus rien depuis une demi-seconde : tout est remis à zéro.
        d.step(t0 + Duration::from_millis(1800), 0.016, None, true, DECAY_FAST);
        assert!(d.idle && d.peak[0] == f32::NEG_INFINITY);
    }
}
