//! Parité de la suppression du bruit (`noise-suppress-filter.c` avec ses
//! deux méthodes) : le filtre d'OBS, RNNoise fourni avec OBS et speexdsp
//! 1.2.1 d'obs-deps sont compilés tels quels, et chaque paquet rendu
//! (présence, taille, horodatage, échantillons) est comparé au bit près.
//! Speex l'est aussi à 44,1 kHz (tranches de 441 échantillons, FFT de 882
//! points : passes en base 2, 3 et 7).
//!
//! Chaque scénario tire un nombre de canaux et une suite de paquets de
//! tailles variables, avec des horodatages qui suivent les échantillons et
//! parfois sautent (au-delà d'une seconde, le filtre vide ses tampons). Le
//! signal mêle parole simulée (harmoniques qui glissent), bruit, sinus et
//! silences, pour passer par le réseau, la détection de hauteur et le
//! chemin « silence ».
//!
//! `PARITY_NOISE` : nombre de scénarios (40 par défaut).

#![allow(clippy::needless_range_loop)]

use obs_audio::filters::{self, AudioInfo, AudioPacket};
use obs_bench::c::CFilter;
use obs_data::Data;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, per_mille: u64) -> bool {
        self.below(1000) < per_mille
    }
    fn unit(&mut self) -> f32 {
        self.below(1 << 24) as f32 / (1 << 24) as f32
    }
}

fn count() -> usize {
    std::env::var("PARITY_NOISE").ok().and_then(|v| v.parse().ok()).unwrap_or(40)
}

/// Générateur de signal continu d'un canal.
struct Voice {
    phase: f32,
    f0: f32,
    glide: f32,
    amp: f32,
    noise: f32,
    kind: u64,
    left: usize,
}

impl Voice {
    fn new() -> Self {
        Self { phase: 0.0, f0: 0.01, glide: 0.0, amp: 0.0, noise: 0.0, kind: 0, left: 0 }
    }
    fn sample(&mut self, rng: &mut Rng, nan: bool) -> f32 {
        if self.left == 0 {
            // Nouveau segment de 20 à 400 ms.
            self.left = 960 + rng.below(19200) as usize;
            self.kind = rng.below(5);
            self.f0 = (80.0 + rng.unit() * 300.0) / 48000.0;
            self.glide = (rng.unit() - 0.5) * 1e-7;
            self.amp = 10f32.powf((rng.unit() * 60.0 - 60.0) / 20.0);
            self.noise = 10f32.powf((rng.unit() * 60.0 - 70.0) / 20.0);
        }
        self.left -= 1;
        self.f0 = (self.f0 + self.glide).clamp(0.001, 0.02);
        self.phase = (self.phase + self.f0).fract();
        let tau = std::f32::consts::TAU;
        let n = (rng.unit() * 2.0 - 1.0) * self.noise;
        let v = match self.kind {
            // Parole simulée : fondamentale et harmoniques.
            0 | 1 => {
                let mut s = 0.0;
                for h in 1..8 {
                    s += (tau * self.phase * h as f32).sin() / h as f32;
                }
                s * self.amp + n
            }
            2 => n,
            3 => 0.0,
            _ => (tau * self.phase * 5.0).sin() * self.amp,
        };
        if nan && rng.chance(1) && rng.chance(20) { f32::NAN } else { v }
    }
}

/// Méthode d'un scénario : Speex une fois sur deux, RNNoise sinon (par
/// défaut de la v2, ou nommé).
fn method_json(rng: &mut Rng, speex: bool) -> String {
    if speex {
        r#"{"method": "speex"}"#.to_owned()
    } else if rng.chance(500) {
        r#"{"method": "rnnoise"}"#.to_owned()
    } else {
        "{}".to_owned()
    }
}

fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

#[test]
fn suppression_du_bruit_au_bit_pres() {
    let n = count();
    let mut rng = Rng(0x05EE_D0FA_0D10);
    let (mut packets, mut samples, mut held) = (0usize, 0usize, 0usize);
    for scenario in 0..n {
        let channels = 1 + rng.below(if scenario % 4 == 0 { 8 } else { 2 }) as usize;
        let nan = scenario % 10 == 9;
        let speex = scenario % 2 == 1;
        // Speex à 44,1 kHz un scénario sur trois.
        let rate = if speex && scenario % 3 == 0 { 44100 } else { 48000 };
        let json = method_json(&mut rng, speex);
        let info = AudioInfo { sample_rate: rate, channels };
        let mut c = CFilter::new("noise_suppress_filter_v2", &json, rate, channels).expect("filtre C");
        let mut d = Data::from_json(&json).expect("JSON");
        let mut r = filters::create("noise_suppress_filter_v2", &mut d, info).expect("filtre Rust");
        let mut voices: Vec<Voice> = (0..channels).map(|_| Voice::new()).collect();
        let mut ts: u64 = 1_000_000 + rng.below(1 << 40);
        for b in 0..60 {
            if rng.chance(40) {
                let level = -(rng.below(60) as i64);
                let json = if speex {
                    format!(r#"{{"method": "speex", "suppress_level": {level}}}"#)
                } else {
                    format!(r#"{{"suppress_level": {level}}}"#)
                };
                c.update(&json);
                let mut d = Data::from_json(&json).expect("JSON");
                filters::defaults("noise_suppress_filter_v2", &mut d);
                r.update(&mut d);
            }
            let frames = match rng.below(8) {
                0 => rng.below(4) as usize,
                1 => rng.below(2048) as usize,
                2 => 480,
                _ => 1024,
            };
            let mut cp: Vec<Vec<f32>> =
                voices.iter_mut().map(|v| (0..frames).map(|_| v.sample(&mut rng, nan)).collect()).collect();
            let mut packet = AudioPacket { planes: cp.clone(), frames, timestamp: ts };
            let c_out = c.filter_packet(&mut cp, frames as u32, ts);
            let r_out = r.filter_packet(&mut packet);
            let ctx = format!(
                "scénario {scenario} paquet {b} ({}, {rate} Hz, {channels} canaux, {frames} échantillons)",
                if speex { "Speex" } else { "RNNoise" }
            );
            match c_out {
                None => {
                    assert!(!r_out, "{ctx} : le C retient l'audio, pas le Rust");
                    held += 1;
                }
                Some((planes, c_ts)) => {
                    assert!(r_out, "{ctx} : le Rust retient l'audio, pas le C");
                    assert_eq!(packet.timestamp, c_ts, "{ctx} : horodatage");
                    let c_frames = planes.first().map_or(0, |p| p.len());
                    assert_eq!(packet.frames, c_frames, "{ctx} : taille");
                    for ch in 0..channels {
                        for i in 0..c_frames {
                            assert!(
                                same(planes[ch][i], packet.planes[ch][i]),
                                "{ctx} canal {ch} échantillon {i} : C {:e}, Rust {:e}",
                                planes[ch][i],
                                packet.planes[ch][i]
                            );
                        }
                    }
                    samples += c_frames * channels;
                }
            }
            packets += 1;
            // Les horodatages suivent les échantillons, avec de rares sauts.
            ts += frames as u64 * 1_000_000_000 / u64::from(rate);
            if rng.chance(15) {
                ts += 1_000_000_000 + rng.below(3_000_000_000);
            } else if rng.chance(10) {
                ts = ts.saturating_sub(1_500_000_000).max(1);
            }
        }
    }
    eprintln!(
        "suppression du bruit : {n} scénarios, {packets} paquets ({held} retenus), {samples} échantillons \
         identiques au bit près"
    );
}
