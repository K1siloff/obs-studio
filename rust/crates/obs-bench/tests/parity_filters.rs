//! Parité des filtres audio avec obs-filters (gain, inversion de polarité,
//! noise gate, compresseur, limiteur, expandeur, compresseur ascendant,
//! égaliseur trois bandes) :
//! les fichiers C d'OBS sont compilés tels quels, avec le vrai obs-data.c
//! pour les réglages et leurs valeurs par défaut.
//!
//! Chaque scénario tire un filtre, des réglages (des clés manquent pour
//! passer par les valeurs par défaut), une fréquence et un nombre de
//! canaux, puis une suite de blocs audio (tailles variables, réglages
//! changés en cours de route) ; les échantillons sont comparés au bit près
//! après chaque bloc. Le compresseur écoute aussi « Micro » par sa chaîne
//! latérale : recherches par nom et paquets capturés (coupés ou non) entre
//! les blocs.
//!
//! `PARITY_FILTERS` : nombre de scénarios par filtre (300 par défaut).

use obs_audio::filters::{self, AudioFilter, AudioInfo, FILTER_IDS};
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
    fn range(&mut self, a: f64, b: f64) -> f64 {
        // Valeurs au dixième, comme les curseurs d'OBS, ou quelconques.
        let v = a + (b - a) * self.unit() as f64;
        if self.chance(500) { (v * 10.0).round() / 10.0 } else { v }
    }
    fn int(&mut self, a: i64, b: i64) -> i64 {
        a + self.below((b - a + 1) as u64) as i64
    }
}

fn count() -> usize {
    std::env::var("PARITY_FILTERS").ok().and_then(|v| v.parse().ok()).unwrap_or(300)
}

/// Réglages enregistrés d'un filtre (certaines clés absentes).
fn settings(rng: &mut Rng, id: &str) -> String {
    let mut kv: Vec<(&str, String)> = Vec::new();
    let mut put = |key: &'static str, value: String| kv.push((key, value));
    match id {
        "gain_filter" => put("db", format!("{}", rng.range(-30.0, 30.0))),
        "noise_gate_filter" => {
            put("open_threshold", format!("{}", rng.range(-96.0, 0.0)));
            put("close_threshold", format!("{}", rng.range(-96.0, 0.0)));
            for k in ["attack_time", "hold_time", "release_time"] {
                let v = if rng.chance(50) { 0 } else { rng.int(1, 2000) };
                put(k, v.to_string());
            }
        }
        "compressor_filter" => {
            put("ratio", format!("{}", rng.range(1.0, 32.0)));
            put("threshold", format!("{}", rng.range(-60.0, 0.0)));
            put("attack_time", rng.int(1, 500).to_string());
            put("release_time", rng.int(1, 1000).to_string());
            put("output_gain", format!("{}", rng.range(-32.0, 32.0)));
            let sc = match rng.below(5) {
                0 | 1 => "Micro",
                2 => "Absent",
                3 => "",
                _ => "none",
            };
            put("sidechain_source", format!("\"{sc}\""));
        }
        "limiter_filter" => {
            put("threshold", format!("{}", rng.range(-60.0, 0.0)));
            put("release_time", rng.int(1, 1000).to_string());
        }
        "expander_filter" | "upward_compressor_filter" => {
            let up = id == "upward_compressor_filter";
            if !up {
                let p = if rng.chance(400) { "gate" } else { "expander" };
                put("presets", format!("\"{p}\""));
            }
            let ratio = if up { rng.range(0.0, 1.0) } else { rng.range(1.0, 20.0) };
            put("ratio", format!("{ratio}"));
            put("threshold", format!("{}", rng.range(-60.0, 0.0)));
            put("attack_time", rng.int(1, 100).to_string());
            put("release_time", rng.int(1, 1000).to_string());
            put("output_gain", format!("{}", rng.range(-32.0, 32.0)));
            let d = match rng.below(3) {
                0 => "RMS",
                1 => "peak",
                _ => "none",
            };
            put("detector", format!("\"{d}\""));
            if up {
                put("knee_width", rng.int(0, 20).to_string());
            }
        }
        "basic_eq_filter" => {
            for k in ["low", "mid", "high"] {
                put(k, format!("{}", rng.range(-20.0, 20.0)));
            }
        }
        _ => {}
    }
    let fields: Vec<String> =
        kv.into_iter().filter(|_| !rng.chance(200)).map(|(k, v)| format!("\"{k}\": {v}")).collect();
    format!("{{{}}}", fields.join(", "))
}

/// Un bloc audio : sinus, bruit, silence, salves fortes, NaN rares.
fn block(rng: &mut Rng, frames: usize) -> Vec<f32> {
    let kind = rng.below(5);
    let freq = 0.001 + rng.unit() * 0.3;
    // Amplitude de -80 à +6 dB, pour traverser les seuils.
    let amp = 10f32.powf((rng.unit() * 86.0 - 80.0) / 20.0);
    (0..frames)
        .map(|i| {
            let v = match kind {
                0 => (i as f32 * freq).sin() * amp,
                1 => (rng.unit() * 2.0 - 1.0) * amp,
                2 => 0.0,
                3 => {
                    if (i / 64) % 2 == 0 {
                        (i as f32 * freq).sin() * amp
                    } else {
                        0.0
                    }
                }
                _ => (rng.unit() * 2.0 - 1.0) * if rng.chance(20) { 4.0 } else { amp },
            };
            if rng.chance(1) && rng.chance(50) { f32::NAN } else { v }
        })
        .collect()
}

fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

fn rust_settings(id: &str, json: &str) -> Data {
    let mut d = Data::from_json(json).expect("JSON des réglages");
    filters::defaults(id, &mut d);
    d
}

#[test]
fn filtres_audio_au_bit_pres() {
    let n = count();
    let mut rng = Rng(0xF117_E25E);
    let mut total_blocks = 0usize;
    let mut total_samples = 0usize;
    let mut sidechain_blocks = 0usize;
    // Chaîne latérale : « Micro » est la seule source trouvée par son nom.
    filters::set_source_names([("Micro".to_owned(), "parite-micro".to_owned())]);
    for id in FILTER_IDS {
        for scenario in 0..n {
            let rate = [48000u32, 44100, 32000, 22050, 96000][rng.below(5) as usize];
            let channels = 1 + rng.below(8) as usize;
            let json = settings(&mut rng, id);
            let info = AudioInfo { sample_rate: rate, channels };
            let mut c = CFilter::new(id, &json, rate, channels).expect("filtre C");
            let mut d = Data::from_json(&json).expect("JSON");
            let mut r: Box<dyn AudioFilter> = filters::create(id, &mut d, info).expect("filtre Rust");
            let mut json_now = json.clone();
            for b in 0..24 {
                if rng.chance(80) {
                    json_now = settings(&mut rng, id);
                    c.update(&json_now);
                    r.update(&mut rust_settings(id, &json_now));
                }
                if id == "compressor_filter" {
                    // `video_tick` puis des paquets de « Micro », coupé ou
                    // non, en nombre et en taille variables.
                    if rng.chance(500) {
                        c.compressor_tick();
                        r.video_tick();
                    }
                    for _ in 0..rng.below(4) {
                        let n = match rng.below(4) {
                            0 => rng.below(2048) as usize,
                            1 => 480,
                            _ => 1024,
                        };
                        let muted = rng.chance(150);
                        let sc: Vec<Vec<f32>> = (0..channels).map(|_| block(&mut rng, n)).collect();
                        let refs: Vec<&[f32]> = sc.iter().map(|p| p.as_slice()).collect();
                        obs_bench::c::c_sidechain_capture(&refs, n as u32, muted);
                        filters::capture_audio("parite-micro", &refs, n, muted);
                        sidechain_blocks += 1;
                    }
                }
                let frames = match rng.below(6) {
                    0 => rng.below(4) as usize,
                    1 => rng.below(2048) as usize,
                    2 => 480,
                    _ => 1024,
                };
                let mut cp: Vec<Vec<f32>> = (0..channels).map(|_| block(&mut rng, frames)).collect();
                let mut rp = cp.clone();
                c.filter(&mut cp, frames as u32);
                let mut refs: Vec<&mut [f32]> = rp.iter_mut().map(|p| p.as_mut_slice()).collect();
                r.filter_audio(&mut refs, frames);
                for ch in 0..channels {
                    for i in 0..frames {
                        assert!(
                            same(cp[ch][i], rp[ch][i]),
                            "{id} scénario {scenario} bloc {b} ({rate} Hz, {channels} canaux, {frames} \
                             échantillons, réglages {json_now}) canal {ch} échantillon {i} : C {:e}, Rust {:e}",
                            cp[ch][i],
                            rp[ch][i]
                        );
                    }
                }
                total_blocks += 1;
                total_samples += frames * channels;
            }
        }
    }
    eprintln!(
        "filtres audio : {} scénarios, {total_blocks} blocs, {total_samples} échantillons identiques au bit près \
         ({sidechain_blocks} paquets de chaîne latérale)",
        n * FILTER_IDS.len()
    );
}
