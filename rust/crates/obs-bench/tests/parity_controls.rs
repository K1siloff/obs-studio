//! Parité des faders et des vumètres avec libobs (`obs-audio-controls.c`,
//! fonctions recopiées telles quelles) : conversions des trois courbes,
//! suites d'opérations sur un fader, puis suites de blocs audio mesurés par
//! un vumètre (crête échantillon et crête vraie), comparées au bit près.
//!
//! `PARITY_CONTROLS` : nombre de valeurs par conversion (200 000 par
//! défaut) ; les scénarios de vumètre en prennent un centième.

use obs_audio::{Fader, FaderType, PeakMeterType, Volmeter};
use obs_bench::c::{CFader, CVolmeter, fader_conv};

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
    /// Valeur dans [a, b], ou une valeur piégeuse.
    fn value(&mut self, a: f32, b: f32) -> f32 {
        if self.chance(30) {
            const SPECIAL: [f32; 14] = [
                0.0,
                -0.0,
                1.0,
                -1.0,
                0.75,
                0.5,
                0.001,
                -96.0,
                -114.0,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::NAN,
                f32::MIN_POSITIVE,
                1e-40,
            ];
            return SPECIAL[self.below(SPECIAL.len() as u64) as usize];
        }
        if self.chance(20) {
            return f32::from_bits(self.next() as u32);
        }
        a + (b - a) * self.unit()
    }
}

fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

fn count() -> usize {
    std::env::var("PARITY_CONTROLS").ok().and_then(|v| v.parse().ok()).unwrap_or(200_000)
}

const KINDS: [FaderType; 3] = [FaderType::Cubic, FaderType::Iec, FaderType::Log];

#[test]
fn conversions_des_trois_courbes() {
    let n = count();
    let mut rng = Rng(0x5EED_FADE);
    for (k, kind) in KINDS.iter().enumerate() {
        for i in 0..n {
            let def = rng.value(-0.2, 1.2);
            let c = fader_conv(2 * k as i32, def);
            let r = kind.def_to_db(def);
            assert!(same(c, r), "{kind:?} def_to_db({def:e}) [{i}] : C {c:e}, Rust {r:e}");

            let db = rng.value(-160.0, 10.0);
            let c = fader_conv(2 * k as i32 + 1, db);
            let r = kind.db_to_def(db);
            assert!(same(c, r), "{kind:?} db_to_def({db:e}) [{i}] : C {c:e}, Rust {r:e}");
        }
    }
    eprintln!("faders : {} conversions identiques au bit près", n * 6);
}

#[test]
fn suites_d_operations_sur_un_fader() {
    let n = count() / 100;
    let mut rng = Rng(0xFADE_0001);
    let mut ops = 0;
    for _ in 0..n {
        let k = rng.below(3) as usize;
        let mut c = CFader::new(k as i32);
        let mut r = Fader::new(KINDS[k]);
        for _ in 0..40 {
            let op = rng.below(3) as i32;
            let v = match op {
                0 => rng.value(-150.0, 6.0),
                1 => rng.value(-0.1, 1.1),
                _ => rng.value(0.0, 2.0),
            };
            let rc = c.op(op, v);
            let rr = match op {
                0 => r.set_db(v),
                1 => r.set_deflection(v),
                _ => r.set_mul(v),
            };
            assert_eq!(rc, rr, "{:?} op {op}({v:e})", KINDS[k]);
            let g = c.get();
            let gr = [r.db(), r.deflection(), r.mul()];
            for j in 0..3 {
                assert!(
                    same(g[j], gr[j]),
                    "{:?} op {op}({v:e}) lecture {j} : C {:e}, Rust {:e}",
                    KINDS[k],
                    g[j],
                    gr[j]
                );
            }
            ops += 1;
        }
    }
    eprintln!("faders : {ops} opérations identiques");
}

/// Un bloc audio : sinus, bruit, silence, valeurs énormes, NaN…
fn block(rng: &mut Rng, frames: usize) -> Vec<f32> {
    let kind = rng.below(6);
    let freq = 0.001 + rng.unit() * 0.5;
    let amp = if rng.chance(100) { 10.0 * rng.unit() } else { rng.unit() };
    (0..frames)
        .map(|i| {
            let v = match kind {
                0 => (i as f32 * freq).sin() * amp,
                1 => (rng.unit() * 2.0 - 1.0) * amp,
                2 => 0.0,
                3 => {
                    if i % 2 == 0 {
                        amp
                    } else {
                        -amp
                    }
                }
                4 => rng.value(-1.0, 1.0),
                _ => (i as f32 * freq).sin() * amp + (rng.unit() - 0.5) * 0.01,
            };
            if rng.chance(1) && rng.chance(100) { f32::NAN } else { v }
        })
        .collect()
}

#[test]
fn vumetres_sur_des_suites_de_blocs() {
    let n = (count() / 100).max(20);
    let mut rng = Rng(0x0BAD_CAFE);
    let mut blocks = 0;
    for _ in 0..n {
        let k = rng.below(3) as usize;
        let peak_type = rng.below(2) as i32;
        let mut c = CVolmeter::new(k as i32, peak_type);
        let mut r = Volmeter::new(KINDS[k]);
        r.set_peak_meter_type(if peak_type == 1 { PeakMeterType::True } else { PeakMeterType::Sample });
        let channels = 1 + rng.below(8) as usize;
        for _ in 0..30 {
            if rng.chance(200) {
                let mul = rng.value(0.0, 2.0);
                c.set_volume(mul);
                r.set_volume(mul);
            }
            let frames = match rng.below(5) {
                0 => rng.below(8) as usize,
                1 => rng.below(2048) as usize,
                _ => 1024,
            };
            let data: Vec<Vec<f32>> = (0..channels).map(|_| block(&mut rng, frames)).collect();
            let planes: Vec<&[f32]> = data.iter().map(Vec::as_slice).collect();
            let silenced = rng.chance(100);
            let lc = c.process(&planes, frames as u32, silenced);
            let lr = r.process(&planes, frames as u32, silenced);
            let lr = [lr.magnitude, lr.peak, lr.input_peak];
            for (what, (a, b)) in ["moyenne", "crête", "crête d'entrée"].iter().zip(lc.iter().zip(&lr)) {
                for ch in 0..8 {
                    assert!(
                        same(a[ch], b[ch]),
                        "{:?} crête {peak_type}, {channels} canaux, {frames} échantillons : {what} canal {ch} C {:e}, Rust {:e}",
                        KINDS[k],
                        a[ch],
                        b[ch]
                    );
                }
            }
            blocks += 1;
        }
    }
    eprintln!("vumètres : {blocks} blocs mesurés à l'identique");
}
