//! `noise-suppress-filter.c` : l'audio est découpé en tranches de 10 ms,
//! débruité canal par canal (préprocesseur de speexdsp sur des entiers
//! 16 bits, ou RNNoise), puis rendu avec 10 ms de retard (horodatage
//! avancé d'autant). Tant que la sortie n'a pas assez d'échantillons pour
//! le paquet le plus ancien, le filtre ne rend rien. Les états des deux
//! méthodes sont créés ensemble, une fois : changer de méthode garde
//! l'adaptation de chacune, comme dans OBS.
//!
//! Hors de 48 kHz, chaque tranche passe à 48 kHz pour RNNoise puis revient
//! (`rnn_resampler` / `rnn_resampler_back` du C) : le rééchantillonneur
//! est fourni par le programme ([`set_resampler_factory`]), celui d'OBS
//! étant celui de FFmpeg.

use super::{AudioFilter, AudioInfo, AudioPacket};
use crate::rnnoise::{DenoiseState, FRAME_SIZE};
use crate::speex::Preprocess;
use obs_data::Data;
use std::collections::VecDeque;
use std::sync::OnceLock;

/// Un rééchantillonneur à état (`audio_resampler_t`) : `frames`
/// échantillons de chaque plan en entrée, ce qu'il a produit en sortie.
pub trait Resample: Send {
    fn convert(&mut self, planes: &[&[f32]], frames: usize) -> Vec<Vec<f32>>;
}

/// Fabrique de rééchantillonneurs : `(fréquence source, fréquence cible,
/// canaux)`.
pub type ResamplerFactory = fn(u32, u32, usize) -> Option<Box<dyn Resample>>;

static FACTORY: OnceLock<ResamplerFactory> = OnceLock::new();

/// Donne au filtre le rééchantillonneur à utiliser hors de 48 kHz (une
/// seule fois, au démarrage).
pub fn set_resampler_factory(f: ResamplerFactory) {
    let _ = FACTORY.set(f);
}

const RNNOISE_SAMPLE_RATE: u32 = 48000;
const BUFFER_SIZE_MSEC: u64 = 10;
const MAX_PREPROC_CHANNELS: usize = 8;

/// Filtre de suppression du bruit (versions 1 et 2).
pub struct NoiseSuppress {
    info: AudioInfo,
    suppress_level: i32,
    last_timestamp: u64,
    latency: u64,
    frames: usize,
    channels: usize,
    use_rnnoise: bool,
    info_buffer: VecDeque<(u32, u64)>,
    input: Vec<VecDeque<f32>>,
    output: Vec<VecDeque<f32>>,
    states: Vec<DenoiseState>,
    /// `spx_states`
    spx: Vec<Preprocess>,
    /// Horodatage des paquets passés par `filter_audio` (traitement en place).
    inplace_ts: u64,
    /// Aller vers 48 kHz et retour, hors de 48 kHz.
    rnn_resampler: Option<(Box<dyn Resample>, Box<dyn Resample>)>,
}

impl NoiseSuppress {
    /// `None` pour RNNoise hors de 48 kHz sans rééchantillonneur
    /// ([`set_resampler_factory`]).
    pub fn create(settings: &mut Data, info: AudioInfo) -> Option<Self> {
        if info.channels == 0 || info.channels > MAX_PREPROC_CHANNELS {
            return None;
        }
        // `audio_resampler_create`, créé quelle que soit la méthode.
        let rnn_resampler = if info.sample_rate == RNNOISE_SAMPLE_RATE {
            None
        } else {
            let ch = info.channels;
            FACTORY.get().and_then(|make| {
                Some((
                    make(info.sample_rate, RNNOISE_SAMPLE_RATE, ch)?,
                    make(RNNOISE_SAMPLE_RATE, info.sample_rate, ch)?,
                ))
            })
        };
        if settings.get_string("method") == "rnnoise"
            && info.sample_rate != RNNOISE_SAMPLE_RATE
            && rnn_resampler.is_none()
        {
            return None;
        }
        let mut f = Self {
            info,
            suppress_level: 0,
            last_timestamp: 0,
            latency: 0,
            frames: 0,
            channels: 0,
            use_rnnoise: true,
            info_buffer: VecDeque::new(),
            input: Vec::new(),
            output: Vec::new(),
            states: Vec::new(),
            spx: Vec::new(),
            inplace_ts: 0,
            rnn_resampler,
        };
        f.update(settings);
        Some(f)
    }

    /// Niveau de suppression de Speex, en dB (inutilisé par RNNoise).
    pub fn suppress_level(&self) -> i32 {
        self.suppress_level
    }

    fn reset_data(&mut self) {
        for c in 0..self.channels {
            self.input[c].clear();
            self.output[c].clear();
        }
        self.info_buffer.clear();
    }

    /// Une tranche de 10 ms : RNNoise attend des échantillons à l'échelle
    /// d'un entier 16 bits.
    fn process(&mut self) {
        if !self.use_rnnoise {
            self.process_speexdsp();
            return;
        }
        if self.rnn_resampler.is_some() {
            self.process_resampled();
            return;
        }
        let mut seg = [0f32; FRAME_SIZE];
        for c in 0..self.channels {
            for s in seg.iter_mut().take(self.frames) {
                *s = self.input[c].pop_front().unwrap_or(0.0);
            }
            for s in &mut seg {
                *s *= 32768.0;
            }
            self.states[c].process_frame(&mut seg);
            for s in &seg {
                self.output[c].push_back(*s / 32768.0);
            }
        }
    }
}

impl NoiseSuppress {
    /// `process_speexdsp` : niveau appliqué à chaque tranche, échantillons
    /// bornés à ±1 puis tronqués en entiers 16 bits, débruités, ramenés en
    /// flottants.
    fn process_speexdsp(&mut self) {
        const C_32_TO_16: f32 = i16::MAX as f32;
        const C_16_TO_32: f32 = i16::MAX as f32 + 1.0;
        let frames = self.frames;
        let mut seg = vec![0i16; frames];
        for c in 0..self.channels {
            self.spx[c].set_noise_suppress(self.suppress_level);
            for s in seg.iter_mut() {
                let v = self.input[c].pop_front().unwrap_or(0.0);
                // Bornes de `process_speexdsp` (un NaN reste NaN).
                let v = v.clamp(-1.0, 1.0);
                *s = (v * C_32_TO_16) as i16;
            }
            self.spx[c].run(&mut seg);
            for s in &seg {
                self.output[c].push_back(f32::from(*s) / C_16_TO_32);
            }
        }
    }

    /// `process_rnnoise` avec rééchantillonneur : la tranche de 10 ms passe
    /// à 48 kHz (les 480 derniers échantillons produits, précédés de zéros
    /// s'il en manque), puis revient à la fréquence de la source (les
    /// `frames` derniers).
    fn process_resampled(&mut self) {
        let (frames, ch) = (self.frames, self.channels);
        let copy: Vec<Vec<f32>> =
            (0..ch).map(|c| (0..frames).map(|_| self.input[c].pop_front().unwrap_or(0.0)).collect()).collect();
        let Some((fwd, back)) = self.rnn_resampler.as_mut() else { return };
        let refs: Vec<&[f32]> = copy.iter().map(Vec::as_slice).collect();
        let out = fwd.convert(&refs, frames);
        let mut segs = vec![[0f32; FRAME_SIZE]; ch];
        for (c, seg) in segs.iter_mut().enumerate() {
            let o = out.get(c).map_or(&[][..], Vec::as_slice);
            let k0 = o.len() as isize - FRAME_SIZE as isize;
            for (j, s) in seg.iter_mut().enumerate() {
                let k = k0 + j as isize;
                *s = if k >= 0 { o[k as usize] * 32768.0 } else { 0.0 };
            }
            self.states[c].process_frame(seg);
        }
        let refs: Vec<&[f32]> = segs.iter().map(|s| &s[..]).collect();
        let back = back.convert(&refs, FRAME_SIZE);
        for c in 0..ch {
            let o = back.get(c).map_or(&[][..], Vec::as_slice);
            let k0 = o.len() as isize - frames as isize;
            for j in 0..frames {
                let k = k0 + j as isize;
                self.output[c].push_back(if k >= 0 { o[k as usize] / 32768.0 } else { 0.0 });
            }
        }
    }
}

impl AudioFilter for NoiseSuppress {
    fn update(&mut self, s: &mut Data) {
        let sample_rate = self.info.sample_rate;
        let channels = self.info.channels;
        let frames = sample_rate as usize / (1000 / BUFFER_SIZE_MSEC as usize);
        self.suppress_level = s.get_int("suppress_level") as i32;
        self.latency = 1_000_000_000 / (1000 / BUFFER_SIZE_MSEC);
        self.use_rnnoise = s.get_string("method") == "rnnoise";
        self.frames = frames;
        self.channels = channels;
        // Les états ne sont alloués qu'une fois.
        if !self.states.is_empty() {
            return;
        }
        self.states = (0..channels).map(|_| DenoiseState::new()).collect();
        self.spx = (0..channels).map(|_| Preprocess::new(frames, sample_rate)).collect();
        self.input = (0..channels).map(|_| VecDeque::with_capacity(frames * 4)).collect();
        self.output = (0..channels).map(|_| VecDeque::with_capacity(frames * 4)).collect();
    }

    /// Variante en place, pour un flux continu de paquets : l'horodatage
    /// suit les échantillons, et un paquet retenu devient du silence (ce
    /// qu'on entend dans OBS quand le filtre ne rend rien).
    fn filter_audio(&mut self, planes: &mut [&mut [f32]], frames: usize) {
        let mut packet = AudioPacket {
            planes: planes.iter().map(|p| p[..frames].to_vec()).collect(),
            frames,
            timestamp: self.inplace_ts.max(1),
        };
        self.inplace_ts = self.inplace_ts.max(1) + frames as u64 * 1_000_000_000 / self.info.sample_rate.max(1) as u64;
        let out = self.filter_packet(&mut packet);
        for (c, plane) in planes.iter_mut().enumerate() {
            let dst = &mut plane[..frames];
            match packet.planes.get(c) {
                Some(src) if out && packet.frames == frames => dst.copy_from_slice(&src[..frames]),
                _ if c < self.channels => dst.fill(0.0),
                _ => {}
            }
        }
    }

    fn filter_packet(&mut self, audio: &mut AudioPacket) -> bool {
        if self.states.is_empty() {
            return true;
        }
        // RNNoise hors de 48 kHz sans rééchantillonneur fourni : rien à
        // faire (le programme en fournit toujours un).
        if self.use_rnnoise && self.info.sample_rate != RNNOISE_SAMPLE_RATE && self.rnn_resampler.is_none() {
            return true;
        }
        // Horodatage très différent : nouveau flux, on vide les tampons.
        if self.last_timestamp != 0 {
            let diff = (self.last_timestamp as i64).wrapping_sub(audio.timestamp as i64).wrapping_abs();
            if diff > 1_000_000_000 {
                self.reset_data();
            }
        }
        self.last_timestamp = audio.timestamp;

        self.info_buffer.push_back((audio.frames as u32, audio.timestamp));
        for c in 0..self.channels {
            match audio.planes.get(c) {
                Some(p) => self.input[c].extend(&p[..audio.frames]),
                None => self.input[c].extend(std::iter::repeat_n(0.0, audio.frames)),
            }
        }
        while self.input[0].len() >= self.frames {
            self.process();
        }

        let (frames, timestamp) = self.info_buffer.front().copied().unwrap_or((0, 0));
        let frames = frames as usize;
        if self.output[0].len() < frames {
            return false;
        }
        self.info_buffer.pop_front();
        audio.planes = self.output[..self.channels].iter_mut().map(|o| o.drain(..frames).collect()).collect();
        audio.frames = frames;
        audio.timestamp = timestamp.wrapping_sub(self.latency);
        true
    }
}
