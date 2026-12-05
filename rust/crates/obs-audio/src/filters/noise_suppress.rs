//! `noise-suppress-filter.c`, méthode RNNoise : l'audio est découpé en
//! tranches de 10 ms, débruité canal par canal, puis rendu avec 10 ms de
//! retard (horodatage avancé d'autant). Tant que la sortie n'a pas assez
//! d'échantillons pour le paquet le plus ancien, le filtre ne rend rien.

use super::{AudioFilter, AudioInfo, AudioPacket};
use crate::rnnoise::{DenoiseState, FRAME_SIZE};
use obs_data::Data;
use std::collections::VecDeque;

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
    /// Horodatage des paquets passés par `filter_audio` (traitement en place).
    inplace_ts: u64,
}

impl NoiseSuppress {
    /// `None` hors de ce qui est porté : Speex, ou une fréquence autre que
    /// 48 kHz (le C passe alors par le rééchantillonneur de FFmpeg).
    pub fn create(settings: &mut Data, info: AudioInfo) -> Option<Self> {
        if settings.get_string("method") != "rnnoise"
            || info.sample_rate != RNNOISE_SAMPLE_RATE
            || info.channels == 0
            || info.channels > MAX_PREPROC_CHANNELS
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
            inplace_ts: 0,
        };
        f.update(settings);
        Some(f)
    }

    /// Niveau de suppression de Speex (inutilisé par RNNoise).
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
        // Speex n'est pas porté : l'audio passe tel quel.
        if !self.use_rnnoise {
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
