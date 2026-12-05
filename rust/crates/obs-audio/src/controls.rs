//! Faders et vumètres (`obs-audio-controls.c`).
//!
//! Un [`Fader`] traduit la position d'un curseur (de 0 à 1, la
//! « déflexion ») en décibels selon trois courbes, et règle le volume d'une
//! source. Un [`Volmeter`] mesure, pour chaque bloc reçu par une source, la
//! moyenne quadratique et la crête de chaque canal (crête échantillon, ou
//! crête vraie suréchantillonnée cinq fois), corrigées par le volume.
//!
//! Le C calcule la crête avec des instructions SSE (quatre voies). Le
//! calcul est refait ici voie par voie, avec les mêmes opérations dans le
//! même ordre : les résultats sont identiques au bit près.

use crate::engine::AudioSource;
use crate::format::{MAX_AUDIO_CHANNELS, db_to_mul, mul_to_db};

/// `enum obs_fader_type`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FaderType {
    /// Volume = déflexion au cube (`OBS_FADER_CUBIC`), celui de l'interface.
    #[default]
    Cubic,
    /// Échelle des vumètres CEI 60268-18 (`OBS_FADER_IEC`).
    Iec,
    /// Logarithmique de -96 à 0 dB (`OBS_FADER_LOG`).
    Log,
}

const LOG_OFFSET_DB: f32 = 6.0;
const LOG_RANGE_DB: f32 = 96.0;
// Mêmes littéraux que le C (arrondis en `float` par le compilateur).
#[allow(clippy::excessive_precision)]
const LOG_OFFSET_VAL: f32 = -0.778_151_250_383_643_63;
#[allow(clippy::excessive_precision)]
const LOG_RANGE_VAL: f32 = -2.008_600_171_761_917_56;

impl FaderType {
    /// Déflexion vers décibels (`*_def_to_db`).
    pub fn def_to_db(self, def: f32) -> f32 {
        match self {
            FaderType::Cubic => {
                if def == 1.0 {
                    0.0
                } else if def <= 0.0 {
                    f32::NEG_INFINITY
                } else {
                    mul_to_db(def * def * def)
                }
            }
            FaderType::Iec => {
                if def == 1.0 {
                    0.0
                } else if def <= 0.0 {
                    f32::NEG_INFINITY
                } else if def >= 0.75 {
                    (def - 1.0) / 0.25 * 9.0
                } else if def >= 0.5 {
                    (def - 0.75) / 0.25 * 11.0 - 9.0
                } else if def >= 0.3 {
                    (def - 0.5) / 0.2 * 10.0 - 20.0
                } else if def >= 0.15 {
                    (def - 0.3) / 0.15 * 10.0 - 30.0
                } else if def >= 0.075 {
                    (def - 0.15) / 0.075 * 10.0 - 40.0
                } else if def >= 0.025 {
                    (def - 0.075) / 0.05 * 10.0 - 50.0
                } else if def >= 0.001 {
                    (def - 0.025) / 0.025 * 90.0 - 60.0
                } else {
                    f32::NEG_INFINITY
                }
            }
            FaderType::Log => {
                if def >= 1.0 {
                    0.0
                } else if def <= 0.0 {
                    f32::NEG_INFINITY
                } else {
                    -(LOG_RANGE_DB + LOG_OFFSET_DB) * ((LOG_RANGE_DB + LOG_OFFSET_DB) / LOG_OFFSET_DB).powf(-def)
                        + LOG_OFFSET_DB
                }
            }
        }
    }

    /// Décibels vers déflexion (`*_db_to_def`).
    pub fn db_to_def(self, db: f32) -> f32 {
        match self {
            FaderType::Cubic => {
                if db == 0.0 {
                    1.0
                } else if db == f32::NEG_INFINITY {
                    0.0
                } else {
                    db_to_mul(db).cbrt()
                }
            }
            FaderType::Iec => {
                if db == 0.0 {
                    1.0
                } else if db == f32::NEG_INFINITY {
                    0.0
                } else if db >= -9.0 {
                    (db + 9.0) / 9.0 * 0.25 + 0.75
                } else if db >= -20.0 {
                    (db + 20.0) / 11.0 * 0.25 + 0.5
                } else if db >= -30.0 {
                    (db + 30.0) / 10.0 * 0.2 + 0.3
                } else if db >= -40.0 {
                    (db + 40.0) / 10.0 * 0.15 + 0.15
                } else if db >= -50.0 {
                    (db + 50.0) / 10.0 * 0.075 + 0.075
                } else if db >= -60.0 {
                    (db + 60.0) / 10.0 * 0.05 + 0.025
                } else if db >= -114.0 {
                    (db + 150.0) / 90.0 * 0.025
                } else {
                    0.0
                }
            }
            FaderType::Log => {
                if db >= 0.0 {
                    1.0
                } else if db <= -96.0 {
                    0.0
                } else {
                    (-(-db + LOG_OFFSET_DB).log10() - LOG_RANGE_VAL) / (LOG_OFFSET_VAL - LOG_RANGE_VAL)
                }
            }
        }
    }

    fn min_db(self) -> f32 {
        match self {
            FaderType::Cubic | FaderType::Iec => f32::NEG_INFINITY,
            FaderType::Log => -96.0,
        }
    }
}

/// `obs_fader` : un curseur de volume, éventuellement relié à une source.
pub struct Fader {
    kind: FaderType,
    cur_db: f32,
    source: Option<AudioSource>,
}

impl Fader {
    /// `obs_fader_create` : 0 dB (la structure du C est mise à zéro).
    pub fn new(kind: FaderType) -> Self {
        Self { kind, cur_db: 0.0, source: None }
    }

    pub fn kind(&self) -> FaderType {
        self.kind
    }

    /// `obs_fader_attach_source` : reprend le volume actuel de la source.
    pub fn attach(&mut self, source: &AudioSource) {
        self.cur_db = mul_to_db(source.lock().user_volume());
        self.source = Some(source.clone());
    }

    /// `obs_fader_detach_source`
    pub fn detach(&mut self) {
        self.source = None;
    }

    /// Le volume de la source a changé ailleurs (signal « volume »).
    pub fn source_volume_changed(&mut self, mul: f32) {
        self.cur_db = mul_to_db(mul);
    }

    /// `obs_fader_set_db` : faux si la valeur a dû être bornée.
    pub fn set_db(&mut self, db: f32) -> bool {
        let mut clamped = false;
        self.cur_db = db;
        if self.cur_db > 0.0 {
            self.cur_db = 0.0;
            clamped = true;
        }
        if self.cur_db < self.kind.min_db() {
            self.cur_db = f32::NEG_INFINITY;
            clamped = true;
        }
        if let Some(src) = &self.source {
            src.set_volume(db_to_mul(self.cur_db));
        }
        !clamped
    }

    pub fn db(&self) -> f32 {
        self.cur_db
    }

    /// `obs_fader_set_deflection`
    pub fn set_deflection(&mut self, def: f32) -> bool {
        self.set_db(self.kind.def_to_db(def))
    }

    /// `obs_fader_get_deflection`
    pub fn deflection(&self) -> f32 {
        self.kind.db_to_def(self.cur_db)
    }

    /// `obs_fader_set_mul`
    pub fn set_mul(&mut self, mul: f32) -> bool {
        self.set_db(mul_to_db(mul))
    }

    /// `obs_fader_get_mul`
    pub fn mul(&self) -> f32 {
        db_to_mul(self.cur_db)
    }
}

/// `enum obs_peak_meter_type`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PeakMeterType {
    /// Plus grand échantillon en valeur absolue (`SAMPLE_PEAK_METER`).
    #[default]
    Sample,
    /// Crête entre les échantillons, suréchantillonnée cinq fois
    /// (`TRUE_PEAK_METER`).
    True,
}

/// Niveaux d'un bloc, en décibels, par canal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    /// Moyenne quadratique, corrigée par le volume.
    pub magnitude: [f32; MAX_AUDIO_CHANNELS],
    /// Crête, corrigée par le volume.
    pub peak: [f32; MAX_AUDIO_CHANNELS],
    /// Crête à l'entrée, sans le volume (pour régler le gain d'entrée).
    pub input_peak: [f32; MAX_AUDIO_CHANNELS],
}

/// `obs_volmeter` : mesure les blocs qu'une source reçoit.
#[derive(Clone, Debug)]
pub struct Volmeter {
    kind: FaderType,
    cur_db: f32,
    peak_meter_type: PeakMeterType,
    prev_samples: [[f32; 4]; MAX_AUDIO_CHANNELS],
    magnitude: [f32; MAX_AUDIO_CHANNELS],
    peak: [f32; MAX_AUDIO_CHANNELS],
}

/// Coefficients du sinus cardinal pour les points -0,3, -0,1, +0,1 et +0,3
/// entre quatre échantillons placés en -1,5, -0,5, +0,5 et +1,5 (voie 0 en
/// premier ; `_mm_set_ps` les prend dans l'ordre inverse).
const M3: [f32; 4] = [-0.103_943, 0.233_872, 0.935_489, -0.155_915];
const M1: [f32; 4] = [-0.189_207, 0.504_551, 0.756_827, -0.216_236];
const P1: [f32; 4] = [-0.216_236, 0.756_827, 0.504_551, -0.189_207];
const P3: [f32; 4] = [-0.155_915, 0.935_489, 0.233_872, -0.103_943];

/// `_mm_max_ps` : le second opérande si la comparaison échoue (NaN).
#[inline(always)]
fn max_ps(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|i| if a[i] > b[i] { a[i] } else { b[i] })
}

#[inline(always)]
fn abs_ps(v: [f32; 4]) -> [f32; 4] {
    v.map(f32::abs)
}

/// `VECTOR_MATRIX_CROSS_PS` : voie `c` = somme des `v[i] * m_c[i]`,
/// additionnées dans l'ordre 0, 1, 2, 3.
#[inline(always)]
fn interpolate(v: [f32; 4]) -> [f32; 4] {
    let dot = |m: &[f32; 4]| ((v[0] * m[0] + v[1] * m[1]) + v[2] * m[2]) + v[3] * m[3];
    [dot(&M3), dot(&M1), dot(&P1), dot(&P3)]
}

/// `hmax_ps` : `fmaxf` de la voie 0 à la voie 3.
#[inline(always)]
fn hmax(v: [f32; 4]) -> f32 {
    v[0].max(v[1]).max(v[2]).max(v[3])
}

/// `get_true_peak` : seuls les groupes complets de quatre échantillons sont
/// lus, comme dans le C.
fn true_peak(previous: [f32; 4], samples: &[f32]) -> f32 {
    let mut work = previous;
    let mut peak = abs_ps(previous);
    for &new_work in samples.as_chunks::<4>().0 {
        peak = max_ps(peak, abs_ps(new_work));
        for &s in &new_work {
            work = [work[1], work[2], work[3], s];
            peak = max_ps(peak, abs_ps(interpolate(work)));
        }
    }
    hmax(peak)
}

/// `get_sample_peak`
fn sample_peak(previous: [f32; 4], samples: &[f32]) -> f32 {
    let mut peak = abs_ps(previous);
    for &chunk in samples.as_chunks::<4>().0 {
        peak = max_ps(peak, abs_ps(chunk));
    }
    hmax(peak)
}

/// Vumètre d'obs-websocket (`Utils::Obs::VolumeMeter::Meter`) : niveaux du
/// dernier paquet, sans le volume, relevés par la capture audio de la
/// source et lus toutes les 50 ms pour l'événement `InputVolumeMeters`.
#[derive(Clone, Debug, Default)]
pub struct WsMeter {
    channels: usize,
    previous: [[f32; 4]; MAX_AUDIO_CHANNELS],
    magnitude: [f32; MAX_AUDIO_CHANNELS],
    peak: [f32; MAX_AUDIO_CHANNELS],
    /// Heure du dernier paquet, en nanosecondes (0 : aucun).
    last_update: u64,
}

impl WsMeter {
    /// `ResetAudioLevels`
    fn reset(&mut self) {
        self.last_update = 0;
        self.magnitude = [0.0; MAX_AUDIO_CHANNELS];
        self.peak = [0.0; MAX_AUDIO_CHANNELS];
    }

    /// `InputAudioCaptureCallback` : `ProcessAudioChannels`, `ProcessPeak`
    /// (crête échantillon : le max part des quatre échantillons précédents
    /// bruts, comme `GetSamplePeak`), puis `ProcessMagnitude`.
    pub fn process(&mut self, planes: &[&[f32]], frames: usize, now_ns: u64) {
        let channels = planes.len().min(MAX_AUDIO_CHANNELS);
        if channels != self.channels {
            self.channels = channels;
            self.reset();
        }
        for (ch, samples) in planes.iter().take(channels).enumerate() {
            let samples = &samples[..frames.min(samples.len())];
            let mut peak = self.previous[ch];
            for chunk in samples.as_chunks::<4>().0 {
                for i in 0..4 {
                    peak[i] = peak[i].max(chunk[i].abs());
                }
            }
            let p = &mut self.previous[ch];
            let n = samples.len();
            *p = match n {
                0 => *p,
                1 => [p[1], p[2], p[3], samples[0]],
                2 => [p[2], p[3], samples[0], samples[1]],
                3 => [p[3], samples[0], samples[1], samples[2]],
                _ => [samples[n - 4], samples[n - 3], samples[n - 2], samples[n - 1]],
            };
            self.peak[ch] = peak[0].max(peak[1]).max(peak[2]).max(peak[3]);
        }
        for p in &mut self.peak[channels..] {
            *p = 0.0;
        }
        for (ch, samples) in planes.iter().take(channels).enumerate() {
            let samples = &samples[..frames.min(samples.len())];
            let mut sum = 0.0f32;
            for &s in samples {
                sum += s * s;
            }
            self.magnitude[ch] = (sum / samples.len() as f32).sqrt();
        }
        self.last_update = now_ns;
    }

    /// `GetMeterData` : par canal, moyenne et crête multipliées par le
    /// volume (0 en sourdine), puis la crête seule. Plus de 0,3 s sans
    /// paquet : niveaux remis à zéro.
    pub fn levels(&mut self, volume: f32, muted: bool, now_ns: u64) -> Vec<[f32; 3]> {
        let volume = if muted { 0.0 } else { volume };
        if self.last_update != 0 && now_ns.saturating_sub(self.last_update) as f64 * 0.000000001 > 0.3 {
            self.reset();
        }
        (0..self.channels).map(|ch| [self.magnitude[ch] * volume, self.peak[ch] * volume, self.peak[ch]]).collect()
    }
}

impl Volmeter {
    /// `obs_volmeter_create` : volume à 0 dB, crête échantillon.
    pub fn new(kind: FaderType) -> Self {
        Self {
            kind,
            cur_db: 0.0,
            peak_meter_type: PeakMeterType::Sample,
            prev_samples: [[0.0; 4]; MAX_AUDIO_CHANNELS],
            magnitude: [0.0; MAX_AUDIO_CHANNELS],
            peak: [0.0; MAX_AUDIO_CHANNELS],
        }
    }

    pub fn kind(&self) -> FaderType {
        self.kind
    }

    pub fn set_peak_meter_type(&mut self, t: PeakMeterType) {
        self.peak_meter_type = t;
    }

    /// Le volume de la source (signal « volume », ou à l'attache).
    pub fn set_volume(&mut self, mul: f32) {
        self.cur_db = mul_to_db(mul);
    }

    /// Volume courant, en multiplicateur.
    pub fn volume(&self) -> f32 {
        db_to_mul(self.cur_db)
    }

    /// `volmeter_source_data_received` : `silenced` vaut vrai quand la source
    /// est coupée par un raccourci (appuyer-pour-parler ou pour couper) sans
    /// être en sourdine ; le vumètre tombe alors à zéro.
    pub fn process(&mut self, planes: &[&[f32]], frames: u32, silenced: bool) -> Levels {
        let nr = planes.len().min(MAX_AUDIO_CHANNELS);
        let n = frames as usize;

        // volmeter_process_peak
        for (ch, samples) in planes.iter().take(nr).enumerate() {
            let samples = &samples[..n];
            let prev = self.prev_samples[ch];
            self.peak[ch] = match self.peak_meter_type {
                PeakMeterType::True => true_peak(prev, samples),
                PeakMeterType::Sample => sample_peak(prev, samples),
            };
            // volmeter_process_peak_last_samples
            let p = &mut self.prev_samples[ch];
            *p = match n {
                0 => *p,
                1 => [p[1], p[2], p[3], samples[0]],
                2 => [p[2], p[3], samples[0], samples[1]],
                3 => [p[3], samples[0], samples[1], samples[2]],
                _ => [samples[n - 4], samples[n - 3], samples[n - 2], samples[n - 1]],
            };
        }
        for p in &mut self.peak[nr..] {
            *p = 0.0;
        }

        // volmeter_process_magnitude
        for (ch, samples) in planes.iter().take(nr).enumerate() {
            let mut sum = 0.0f32;
            for &s in &samples[..n] {
                sum += s * s;
            }
            self.magnitude[ch] = (sum / n as f32).sqrt();
        }

        let mul = if silenced { 0.0 } else { db_to_mul(self.cur_db) };
        let mut levels = Levels {
            magnitude: [0.0; MAX_AUDIO_CHANNELS],
            peak: [0.0; MAX_AUDIO_CHANNELS],
            input_peak: [0.0; MAX_AUDIO_CHANNELS],
        };
        for ch in 0..MAX_AUDIO_CHANNELS {
            levels.magnitude[ch] = mul_to_db(self.magnitude[ch] * mul);
            levels.peak[ch] = mul_to_db(self.peak[ch] * mul);
            levels.input_peak[ch] = mul_to_db(self.peak[ch]);
        }
        levels
    }
}

#[cfg(test)]
mod ws_meter_tests {
    use super::WsMeter;

    #[test]
    fn vumetre_d_obs_websocket() {
        let mut m = WsMeter::default();
        let a = [0.5f32, -0.25, 0.0, 0.25, 0.1, 0.1, 0.1, 0.1];
        let b = [0.0f32, 0.0, 0.0, 0.0, -0.9, -0.9, -0.9, -0.9];
        m.process(&[&a, &b], 8, 1_000);
        let mag = (a.iter().fold(0.0f32, |acc, s| acc + s * s) / 8.0).sqrt();
        let l = m.levels(0.5, false, 1_000);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0], [mag * 0.5, 0.25, 0.5]);
        assert_eq!(l[1][2], 0.9);
        // Sourdine : volume nul, la crête seule reste.
        assert_eq!(m.levels(0.5, true, 1_000)[0], [0.0, 0.0, 0.5]);
        // Les quatre échantillons précédents comptent bruts : 0,1 reste la
        // crête, -0,9 est ignoré.
        let c = [-0.05f32; 4];
        m.process(&[&c, &c], 4, 2_000);
        let l = m.levels(1.0, false, 2_000);
        assert_eq!(l[0][2], 0.1);
        assert_eq!(l[1][2], 0.05);
        // Plus de 0,3 s sans paquet : remise à zéro.
        assert_eq!(m.levels(1.0, false, 2_000 + 400_000_000), vec![[0.0; 3]; 2]);
        // Changement du nombre de canaux : remise à zéro aussi.
        m.process(&[&a], 8, 3_000);
        assert_eq!(m.levels(1.0, false, 3_000).len(), 1);
    }
}
