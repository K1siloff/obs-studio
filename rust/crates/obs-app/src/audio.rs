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
    /// Le périphérique n'a pas pu être ouvert.
    Failed(String),
}

/// Partagé avec le fil de capture.
pub struct Meter {
    pub volmeter: Volmeter,
    /// Niveaux les plus forts reçus depuis le dernier affichage.
    pub pending: Option<Levels>,
    pub last_update: Option<Instant>,
    /// Sourdine : le vumètre reçoit le son comme « coupé » (crête et
    /// moyenne à -∞ dB, crête d'entrée toujours mesurée), comme dans OBS.
    pub muted: bool,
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
const UNPORTED_AUDIO_FILTERS: [&str; 2] = ["vst_filter", "async_delay_filter"];

/// Suppression du bruit (versions 1 et 2) : portée avec RNNoise à 48 kHz.
fn is_noise_suppress(id: &str) -> bool {
    id == "noise_suppress_filter" || id == "noise_suppress_filter_v2"
}

/// Pourquoi un filtre audio connu n'est pas appliqué, ou `None` s'il n'est
/// pas audio.
fn skip_reason(f: &Source, rate: Option<u32>) -> Option<String> {
    if is_noise_suppress(&f.id) {
        let mut s = f.settings.clone();
        filters::defaults(&f.id, &mut s);
        return Some(if s.get_string("method") != "rnnoise" {
            format!("{} (méthode Speex)", f.name)
        } else if rate.is_some_and(|r| r != 48000) {
            format!("{} (périphérique hors 48 kHz)", f.name)
        } else {
            f.name.clone()
        });
    }
    UNPORTED_AUDIO_FILTERS.contains(&f.id.as_str()).then(|| f.name.clone())
}

/// Une tranche du mixeur.
pub struct Strip {
    pub name: String,
    pub uuid: String,
    pub global: bool,
    pub muted: bool,
    pub fader: Fader,
    pub meter: Arc<Mutex<Meter>>,
    pub display: Display,
    pub channels: usize,
    pub capture: Capture,
    /// Filtres audio actifs appliqués avant le vumètre (portés au bit près).
    pub applied_filters: Vec<String>,
    /// Filtres audio actifs que le moteur ne sait pas encore appliquer.
    pub skipped_filters: Vec<String>,
    _stream: Option<cpal::Stream>,
}

impl Strip {
    /// Crée la tranche d'une source, avec son volume et sa sourdine
    /// enregistrés, et ouvre son périphérique si c'en est un.
    pub fn new(source: &Source, global: bool, output_channels: usize, true_peak: bool) -> Self {
        // Le mixeur d'OBS utilise la courbe logarithmique.
        let mut fader = Fader::new(FaderType::Log);
        fader.source_volume_changed(source.volume);
        let mut volmeter = Volmeter::new(FaderType::Log);
        volmeter.set_volume(source.volume);
        volmeter.set_peak_meter_type(if true_peak { PeakMeterType::True } else { PeakMeterType::Sample });
        let meter = Arc::new(Mutex::new(Meter { volmeter, pending: None, last_update: None, muted: source.muted }));

        // Sans périphérique ouvert, les filtres portés sont listés comme ils
        // le seraient ; `open` refait la liste avec ce qui est vraiment créé.
        let mut applied_filters = Vec::new();
        let mut skipped_filters = Vec::new();
        for f in source.filters.iter().filter(|f| f.enabled) {
            let rnnoise = is_noise_suppress(&f.id) && skip_reason(f, None).as_deref() == Some(f.name.as_str());
            if FILTER_IDS.contains(&f.id.as_str()) || rnnoise {
                applied_filters.push(f.name.clone());
            } else if let Some(r) = skip_reason(f, None) {
                skipped_filters.push(r);
            }
        }
        let mut lists = (&mut applied_filters, &mut skipped_filters);
        let (stream, capture, channels) = match source.id.as_str() {
            "wasapi_input_capture" => open(source, false, &meter, output_channels, &mut lists),
            "wasapi_output_capture" => open(source, true, &meter, output_channels, &mut lists),
            "wasapi_process_output_capture" => (None, Capture::NotPorted("audio d'une application"), output_channels),
            "ffmpeg_source" | "vlc_source" => (None, Capture::NotPorted("lecture de médias"), output_channels),
            "browser_source" => (None, Capture::NotPorted("navigateur"), output_channels),
            _ => (None, Capture::NotPorted("capture vidéo"), output_channels),
        };
        Self {
            name: source.name.clone(),
            uuid: source.uuid.clone(),
            global,
            muted: source.muted,
            fader,
            meter,
            display: Display::default(),
            channels,
            capture,
            applied_filters,
            skipped_filters,
            _stream: stream,
        }
    }

    /// Règle le volume depuis le curseur (déflexion de 0 à 1).
    pub fn set_deflection(&mut self, def: f32) {
        self.fader.set_deflection(def);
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
        let (fresh, idle) = {
            let mut m = self.meter.lock().unwrap_or_else(|e| e.into_inner());
            let idle = m.last_update.is_none_or(|t| now.duration_since(t).as_secs_f32() > 0.5);
            (m.pending.take(), idle)
        };
        self.display.step(now, dt, fresh, idle, decay);
    }

    pub fn is_live(&self) -> bool {
        matches!(self.capture, Capture::Live { .. })
    }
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
    output_channels: usize,
    lists: &mut (&mut Vec<String>, &mut Vec<String>),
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

    // Les filtres audio actifs de la source, dans l'ordre d'OBS, au format
    // du périphérique (le moteur n'a pas encore de rééchantillonnage).
    let info = AudioInfo { sample_rate: rate, channels: n };
    let (applied, skipped) = lists;
    applied.clear();
    skipped.clear();
    let mut chain: Vec<Box<dyn AudioFilter>> = Vec::new();
    for f in source.filters.iter().filter(|f| f.enabled) {
        match filters::create(&f.id, &mut f.settings.clone(), info) {
            Some(c) => {
                chain.push(c);
                applied.push(f.name.clone());
            }
            None => skipped.extend(skip_reason(f, Some(rate))),
        }
    }

    let meter = meter.clone();
    let mut planes: Vec<Vec<f32>> = vec![Vec::new(); n];
    // Horodatage des paquets, au fil des échantillons (la suppression du
    // bruit s'en sert pour repérer les coupures).
    let mut timestamp: u64 = 1;
    let stream = device.build_input_stream(
        config.into(),
        move |data: &[f32], _: &cpal::InputCallbackInfo| {
            let frames = data.len() / channels as usize;
            planes.resize(n, Vec::new());
            for (ch, plane) in planes.iter_mut().enumerate() {
                plane.clear();
                plane.extend(data.chunks_exact(channels as usize).map(|f| f[ch]));
            }
            let mut packet = AudioPacket { planes: std::mem::take(&mut planes), frames, timestamp };
            timestamp += frames as u64 * 1_000_000_000 / rate.max(1) as u64;
            // Un filtre qui retient l'audio (comme le C qui renvoie NULL) :
            // la source ne sort rien pour ce paquet.
            let out = chain.iter_mut().all(|f| f.filter_packet(&mut packet));
            planes = packet.planes;
            if !out {
                return;
            }
            let refs: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
            let mut m = meter.lock().unwrap_or_else(|e| e.into_inner());
            let silenced = m.muted;
            let levels = m.volmeter.process(&refs, packet.frames as u32, silenced);
            m.pending = Some(match m.pending {
                Some(prev) => merge(prev, levels),
                None => levels,
            });
            m.last_update = Some(Instant::now());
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

    fn levels(peak: f32, input: f32) -> Levels {
        Levels { magnitude: [peak - 3.0; 8], peak: [peak; 8], input_peak: [input; 8] }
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
