//! Mixeur : une tranche par source audio, avec le fader et le vumètre du
//! moteur (`obs_audio::Fader`, `obs_audio::Volmeter`, portés au bit près).
//!
//! Les entrées et sorties audio de Windows sont mesurées pour de vrai
//! (WASAPI par cpal, la sortie en boucle comme le fait OBS) quand leur
//! format est du flottant ; rien n'est enregistré ni envoyé ailleurs.
//! Les autres sources (médias, navigateur, captures) n'ont pas encore de
//! moteur : leur tranche le dit.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use obs_audio::{Fader, FaderType, Levels, MAX_AUDIO_CHANNELS, Volmeter};
use obs_scene::Source;
use std::sync::{Arc, Mutex};
use std::time::Instant;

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
}

/// Niveaux affichés, avec l'inertie du vumètre d'OBS
/// (`VolumeMeter::calculateBallisticsForChannel`).
#[derive(Clone, Copy, Debug)]
pub struct Display {
    pub peak: [f32; MAX_AUDIO_CHANNELS],
    pub peak_hold: [f32; MAX_AUDIO_CHANNELS],
    pub hold_since: [Option<Instant>; MAX_AUDIO_CHANNELS],
    pub magnitude: [f32; MAX_AUDIO_CHANNELS],
    current: Levels,
}

pub const MINIMUM_LEVEL: f32 = -60.0;
pub const WARNING_LEVEL: f32 = -20.0;
pub const ERROR_LEVEL: f32 = -9.0;
const PEAK_DECAY_RATE: f32 = 11.76; // 20 dB en 1,7 s
const MAGNITUDE_INTEGRATION: f32 = 0.3;
const PEAK_HOLD_SECONDS: f32 = 20.0;

fn silent_levels() -> Levels {
    let n = [f32::NEG_INFINITY; MAX_AUDIO_CHANNELS];
    Levels { magnitude: n, peak: n, input_peak: n }
}

impl Default for Display {
    fn default() -> Self {
        let n = [f32::NEG_INFINITY; MAX_AUDIO_CHANNELS];
        Self { peak: n, peak_hold: n, hold_since: [None; MAX_AUDIO_CHANNELS], magnitude: n, current: silent_levels() }
    }
}

impl Display {
    /// Un pas d'affichage, `dt` secondes après le précédent.
    pub fn step(&mut self, now: Instant, dt: f32, fresh: Option<Levels>, idle: bool) {
        if let Some(l) = fresh {
            self.current = l;
        }
        if idle {
            // Plus rien depuis une demi-seconde (`detectIdle`).
            *self = Display::default();
            return;
        }
        for ch in 0..MAX_AUDIO_CHANNELS {
            let cur = self.current.peak[ch];
            if cur >= self.peak[ch] || self.peak[ch].is_nan() {
                self.peak[ch] = cur;
            } else {
                self.peak[ch] = (self.peak[ch] - PEAK_DECAY_RATE * dt).clamp(cur.min(0.0), 0.0);
            }
            let held_too_long =
                self.hold_since[ch].is_some_and(|t| now.duration_since(t).as_secs_f32() > PEAK_HOLD_SECONDS);
            if cur >= self.peak_hold[ch] || !self.peak_hold[ch].is_finite() || held_too_long {
                self.peak_hold[ch] = cur;
                self.hold_since[ch] = Some(now);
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
    _stream: Option<cpal::Stream>,
}

impl Strip {
    /// Crée la tranche d'une source, avec son volume et sa sourdine
    /// enregistrés, et ouvre son périphérique si c'en est un.
    pub fn new(source: &Source, global: bool, output_channels: usize) -> Self {
        // Le mixeur d'OBS utilise la courbe logarithmique.
        let mut fader = Fader::new(FaderType::Log);
        fader.source_volume_changed(source.volume);
        let mut volmeter = Volmeter::new(FaderType::Log);
        volmeter.set_volume(source.volume);
        let meter = Arc::new(Mutex::new(Meter { volmeter, pending: None, last_update: None }));

        let (stream, capture, channels) = match source.id.as_str() {
            "wasapi_input_capture" => open(source, false, &meter, output_channels),
            "wasapi_output_capture" => open(source, true, &meter, output_channels),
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
            _stream: stream,
        }
    }

    /// Règle le volume depuis le curseur (déflexion de 0 à 1).
    pub fn set_deflection(&mut self, def: f32) {
        self.fader.set_deflection(def);
        let mul = self.fader.mul();
        self.meter.lock().unwrap_or_else(|e| e.into_inner()).volmeter.set_volume(mul);
    }

    /// Avance l'affichage du vumètre.
    pub fn tick(&mut self, now: Instant, dt: f32) {
        let (fresh, idle) = {
            let mut m = self.meter.lock().unwrap_or_else(|e| e.into_inner());
            let idle = m.last_update.is_none_or(|t| now.duration_since(t).as_secs_f32() > 0.5);
            (m.pending.take(), idle)
        };
        self.display.step(now, dt, fresh, idle);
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

    let meter = meter.clone();
    let mut planes: Vec<Vec<f32>> = vec![Vec::new(); n];
    let stream = device.build_input_stream(
        config.into(),
        move |data: &[f32], _: &cpal::InputCallbackInfo| {
            let frames = data.len() / channels as usize;
            for (ch, plane) in planes.iter_mut().enumerate() {
                plane.clear();
                plane.extend(data.chunks_exact(channels as usize).map(|f| f[ch]));
            }
            let refs: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
            let mut m = meter.lock().unwrap_or_else(|e| e.into_inner());
            let levels = m.volmeter.process(&refs, frames as u32, false);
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
