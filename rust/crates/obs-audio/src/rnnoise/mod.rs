//! RNNoise (Jean-Marc Valin, Xiph.Org, Mozilla ; licence BSD à trois
//! clauses, voir `COPYING`), porté du code fourni avec OBS
//! (`plugins/obs-filters/rnnoise`, version du 28 juillet 2020, celle que
//! les dépendances d'OBS compilent sous Windows et macOS).
//!
//! Trames de 480 échantillons à 48 kHz : analyse spectrale sur 22 bandes,
//! détection de hauteur, réseau récurrent qui donne un gain par bande,
//! filtre en peigne sur la hauteur, puis synthèse par recouvrement. Le
//! port garde l'ordre des opérations du C et ses passages par `double` :
//! les tests de parité comparent les échantillons au bit près.

// Les boucles gardent les index du C, pour suivre l'ordre des opérations.
#![allow(clippy::needless_range_loop)]

mod fft;
mod model;
mod pitch;
mod rnn;

use fft::{Cpx, Fft};
use std::sync::OnceLock;

const FRAME_SIZE_SHIFT: usize = 2;
/// Échantillons par trame (10 ms à 48 kHz).
pub const FRAME_SIZE: usize = 120 << FRAME_SIZE_SHIFT;
const WINDOW_SIZE: usize = 2 * FRAME_SIZE;
const FREQ_SIZE: usize = FRAME_SIZE + 1;

const PITCH_MIN_PERIOD: i32 = 60;
const PITCH_MAX_PERIOD: i32 = 768;
const PITCH_FRAME_SIZE: i32 = 960;
const PITCH_BUF_SIZE: usize = (PITCH_MAX_PERIOD + PITCH_FRAME_SIZE) as usize;

const NB_BANDS: usize = 22;
const CEPS_MEM: usize = 8;
const NB_DELTA_CEPS: usize = 6;
const NB_FEATURES: usize = NB_BANDS + 3 * NB_DELTA_CEPS + 2;

const EBAND5MS: [usize; NB_BANDS] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 20, 24, 28, 34, 40, 48, 60, 78, 100];

/// Tables partagées (`CommonState`).
struct Common {
    fft: Fft,
    half_window: [f32; FRAME_SIZE],
    dct_table: [f32; NB_BANDS * NB_BANDS],
}

fn common() -> &'static Common {
    static COMMON: OnceLock<Common> = OnceLock::new();
    COMMON.get_or_init(|| {
        use std::f64::consts::PI;
        let mut half_window = [0f32; FRAME_SIZE];
        for (i, w) in half_window.iter_mut().enumerate() {
            let s = (0.5 * PI * (i as f64 + 0.5) / FRAME_SIZE as f64).sin();
            *w = (0.5 * PI * s * s).sin() as f32;
        }
        let mut dct_table = [0f32; NB_BANDS * NB_BANDS];
        for i in 0..NB_BANDS {
            for j in 0..NB_BANDS {
                dct_table[i * NB_BANDS + j] = ((i as f64 + 0.5) * j as f64 * PI / NB_BANDS as f64).cos() as f32;
                if j == 0 {
                    dct_table[i * NB_BANDS + j] *= 0.5f64.sqrt() as f32;
                }
            }
        }
        Common { fft: Fft::new(WINDOW_SIZE), half_window, dct_table }
    })
}

fn band_size(i: usize) -> usize {
    (EBAND5MS[i + 1] - EBAND5MS[i]) << FRAME_SIZE_SHIFT
}

fn compute_band_energy(band_e: &mut [f32; NB_BANDS], x: &[Cpx]) {
    let mut sum = [0f32; NB_BANDS];
    for i in 0..NB_BANDS - 1 {
        let bs = band_size(i);
        for j in 0..bs {
            let frac = j as f32 / bs as f32;
            let v = x[(EBAND5MS[i] << FRAME_SIZE_SHIFT) + j];
            let mut tmp = v.r * v.r;
            tmp += v.i * v.i;
            sum[i] += (1.0 - frac) * tmp;
            sum[i + 1] += frac * tmp;
        }
    }
    sum[0] *= 2.0;
    sum[NB_BANDS - 1] *= 2.0;
    *band_e = sum;
}

fn compute_band_corr(band_e: &mut [f32; NB_BANDS], x: &[Cpx], p: &[Cpx]) {
    let mut sum = [0f32; NB_BANDS];
    for i in 0..NB_BANDS - 1 {
        let bs = band_size(i);
        for j in 0..bs {
            let frac = j as f32 / bs as f32;
            let k = (EBAND5MS[i] << FRAME_SIZE_SHIFT) + j;
            let mut tmp = x[k].r * p[k].r;
            tmp += x[k].i * p[k].i;
            sum[i] += (1.0 - frac) * tmp;
            sum[i + 1] += frac * tmp;
        }
    }
    sum[0] *= 2.0;
    sum[NB_BANDS - 1] *= 2.0;
    *band_e = sum;
}

/// N'écrit que les fréquences couvertes par les bandes (jusqu'à 400) : le
/// reste garde sa valeur, comme dans le C.
fn interp_band_gain(g: &mut [f32; FREQ_SIZE], band_e: &[f32; NB_BANDS]) {
    for i in 0..NB_BANDS - 1 {
        let bs = band_size(i);
        for j in 0..bs {
            let frac = j as f32 / bs as f32;
            g[(EBAND5MS[i] << FRAME_SIZE_SHIFT) + j] = (1.0 - frac) * band_e[i] + frac * band_e[i + 1];
        }
    }
}

fn dct(out: &mut [f32], input: &[f32; NB_BANDS]) {
    let c = common();
    for (i, o) in out[..NB_BANDS].iter_mut().enumerate() {
        let mut sum = 0f32;
        for j in 0..NB_BANDS {
            sum += input[j] * c.dct_table[j * NB_BANDS + i];
        }
        *o = (sum as f64 * (2.0f64 / 22.0).sqrt()) as f32;
    }
}

fn forward_transform(out: &mut [Cpx], input: &[f32; WINDOW_SIZE]) {
    let mut x = [Cpx::default(); WINDOW_SIZE];
    let mut y = [Cpx::default(); WINDOW_SIZE];
    for (a, &b) in x.iter_mut().zip(input) {
        *a = Cpx { r: b, i: 0.0 };
    }
    common().fft.forward(&x, &mut y);
    out[..FREQ_SIZE].copy_from_slice(&y[..FREQ_SIZE]);
}

fn inverse_transform(out: &mut [f32; WINDOW_SIZE], input: &[Cpx]) {
    let mut x = [Cpx::default(); WINDOW_SIZE];
    let mut y = [Cpx::default(); WINDOW_SIZE];
    x[..FREQ_SIZE].copy_from_slice(&input[..FREQ_SIZE]);
    for i in FREQ_SIZE..WINDOW_SIZE {
        x[i] = Cpx { r: x[WINDOW_SIZE - i].r, i: -x[WINDOW_SIZE - i].i };
    }
    common().fft.forward(&x, &mut y);
    // Ordre inversé pour la transformée inverse.
    out[0] = WINDOW_SIZE as f32 * y[0].r;
    for i in 1..WINDOW_SIZE {
        out[i] = WINDOW_SIZE as f32 * y[WINDOW_SIZE - i].r;
    }
}

fn apply_window(x: &mut [f32; WINDOW_SIZE]) {
    let w = &common().half_window;
    for i in 0..FRAME_SIZE {
        x[i] *= w[i];
        x[WINDOW_SIZE - 1 - i] *= w[i];
    }
}

fn max16(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}
fn min16(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// État d'un canal (`DenoiseState`).
#[derive(Clone)]
pub struct DenoiseState {
    analysis_mem: [f32; FRAME_SIZE],
    cepstral_mem: [[f32; NB_BANDS]; CEPS_MEM],
    memid: usize,
    synthesis_mem: [f32; FRAME_SIZE],
    pitch_buf: [f32; PITCH_BUF_SIZE],
    last_gain: f32,
    last_period: i32,
    mem_hp_x: [f32; 2],
    lastg: [f32; NB_BANDS],
    rnn: rnn::RnnState,
}

impl Default for DenoiseState {
    fn default() -> Self {
        Self::new()
    }
}

impl DenoiseState {
    /// `rnnoise_create(NULL)` : modèle d'origine, état à zéro.
    pub fn new() -> Self {
        Self {
            analysis_mem: [0.0; FRAME_SIZE],
            cepstral_mem: [[0.0; NB_BANDS]; CEPS_MEM],
            memid: 0,
            synthesis_mem: [0.0; FRAME_SIZE],
            pitch_buf: [0.0; PITCH_BUF_SIZE],
            last_gain: 0.0,
            last_period: 0,
            mem_hp_x: [0.0; 2],
            lastg: [0.0; NB_BANDS],
            rnn: rnn::RnnState::new(),
        }
    }

    fn frame_analysis(&mut self, x_out: &mut [Cpx], ex: &mut [f32; NB_BANDS], input: &[f32; FRAME_SIZE]) {
        let mut x = [0f32; WINDOW_SIZE];
        x[..FRAME_SIZE].copy_from_slice(&self.analysis_mem);
        x[FRAME_SIZE..].copy_from_slice(input);
        self.analysis_mem.copy_from_slice(input);
        apply_window(&mut x);
        forward_transform(x_out, &x);
        compute_band_energy(ex, x_out);
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_frame_features(
        &mut self,
        x: &mut [Cpx],
        p: &mut [Cpx],
        ex: &mut [f32; NB_BANDS],
        ep: &mut [f32; NB_BANDS],
        exp: &mut [f32; NB_BANDS],
        features: &mut [f32; NB_FEATURES],
        input: &[f32; FRAME_SIZE],
    ) -> bool {
        let mut e = 0f32;
        let mut spec_variability = 0f32;
        let mut ly = [0f32; NB_BANDS];
        let mut pw = [0f32; WINDOW_SIZE];
        let mut pitch_buf = [0f32; PITCH_BUF_SIZE >> 1];
        let mut tmp = [0f32; NB_BANDS];

        self.frame_analysis(x, ex, input);
        self.pitch_buf.copy_within(FRAME_SIZE.., 0);
        self.pitch_buf[PITCH_BUF_SIZE - FRAME_SIZE..].copy_from_slice(input);
        pitch::pitch_downsample(&self.pitch_buf, &mut pitch_buf, PITCH_BUF_SIZE);
        let mut pitch_index = pitch::pitch_search(
            &pitch_buf[(PITCH_MAX_PERIOD >> 1) as usize..],
            &pitch_buf,
            PITCH_FRAME_SIZE as usize,
            (PITCH_MAX_PERIOD - 3 * PITCH_MIN_PERIOD) as usize,
        );
        pitch_index = PITCH_MAX_PERIOD - pitch_index;

        let gain = pitch::remove_doubling(
            &pitch_buf,
            PITCH_MAX_PERIOD,
            PITCH_MIN_PERIOD,
            PITCH_FRAME_SIZE,
            &mut pitch_index,
            self.last_period,
            self.last_gain,
        );
        self.last_period = pitch_index;
        self.last_gain = gain;
        let start = PITCH_BUF_SIZE - WINDOW_SIZE - pitch_index as usize;
        pw.copy_from_slice(&self.pitch_buf[start..start + WINDOW_SIZE]);
        apply_window(&mut pw);
        forward_transform(p, &pw);
        compute_band_energy(ep, p);
        compute_band_corr(exp, x, p);
        for i in 0..NB_BANDS {
            exp[i] = (exp[i] as f64 / (0.001 + (ex[i] * ep[i]) as f64).sqrt()) as f32;
        }
        dct(&mut tmp, exp);
        let base = NB_BANDS + 2 * NB_DELTA_CEPS;
        features[base..base + NB_DELTA_CEPS].copy_from_slice(&tmp[..NB_DELTA_CEPS]);
        features[base] -= 1.3f32;
        features[base + 1] -= 0.9f32;
        features[NB_BANDS + 3 * NB_DELTA_CEPS] = (0.01 * (pitch_index - 300) as f64) as f32;
        let mut log_max = -2f32;
        let mut follow = -2f32;
        for i in 0..NB_BANDS {
            ly[i] = (1e-2 + ex[i] as f64).log10() as f32;
            // MAX16 entre un double et un float : comparaison en double.
            let inner = {
                let a = follow as f64 - 1.5;
                let b = ly[i] as f64;
                if a > b { a } else { b }
            };
            let outer = {
                let a = (log_max - 7.0) as f64;
                if a > inner { a } else { inner }
            };
            ly[i] = outer as f32;
            log_max = max16(log_max, ly[i]);
            follow = {
                let a = follow as f64 - 1.5;
                let b = ly[i] as f64;
                (if a > b { a } else { b }) as f32
            };
            e += ex[i];
        }
        if (e as f64) < 0.04 {
            // Pas de son : l'état n'est pas touché.
            features.fill(0.0);
            return true;
        }
        dct(features, &ly);
        features[0] -= 12.0;
        features[1] -= 4.0;
        let memid = self.memid;
        let i1 = if memid < 1 { CEPS_MEM + memid - 1 } else { memid - 1 };
        let i2 = if memid < 2 { CEPS_MEM + memid - 2 } else { memid - 2 };
        self.cepstral_mem[memid].copy_from_slice(&features[..NB_BANDS]);
        self.memid += 1;
        let (c0, c1, c2) = (self.cepstral_mem[memid], self.cepstral_mem[i1], self.cepstral_mem[i2]);
        for i in 0..NB_DELTA_CEPS {
            features[i] = c0[i] + c1[i] + c2[i];
            features[NB_BANDS + i] = c0[i] - c2[i];
            features[NB_BANDS + NB_DELTA_CEPS + i] = c0[i] - 2.0 * c1[i] + c2[i];
        }
        // Variabilité spectrale.
        if self.memid == CEPS_MEM {
            self.memid = 0;
        }
        for i in 0..CEPS_MEM {
            let mut mindist = 1e15f32;
            for j in 0..CEPS_MEM {
                let mut dist = 0f32;
                for k in 0..NB_BANDS {
                    let t = self.cepstral_mem[i][k] - self.cepstral_mem[j][k];
                    dist += t * t;
                }
                if j != i {
                    mindist = min16(mindist, dist);
                }
            }
            spec_variability += mindist;
        }
        features[NB_BANDS + 3 * NB_DELTA_CEPS + 1] = ((spec_variability / CEPS_MEM as f32) as f64 - 2.1) as f32;
        false
    }

    fn frame_synthesis(&mut self, out: &mut [f32], y: &[Cpx]) {
        let mut x = [0f32; WINDOW_SIZE];
        inverse_transform(&mut x, y);
        apply_window(&mut x);
        for i in 0..FRAME_SIZE {
            out[i] = x[i] + self.synthesis_mem[i];
        }
        self.synthesis_mem.copy_from_slice(&x[FRAME_SIZE..]);
    }

    /// `rnnoise_process_frame` : débruite une trame de 480 échantillons
    /// (à l'échelle d'un entier 16 bits) en place. Renvoie la probabilité
    /// de voix.
    pub fn process_frame(&mut self, frame: &mut [f32; FRAME_SIZE]) -> f32 {
        let mut x_spec = [Cpx::default(); FREQ_SIZE];
        let mut p = [Cpx::default(); WINDOW_SIZE];
        let mut x = [0f32; FRAME_SIZE];
        let mut ex = [0f32; NB_BANDS];
        let mut ep = [0f32; NB_BANDS];
        let mut exp = [0f32; NB_BANDS];
        let mut features = [0f32; NB_FEATURES];
        let mut g = [0f32; NB_BANDS];
        let mut gf = [0f32; FREQ_SIZE];
        gf[0] = 1.0;
        let mut vad_prob = 0f32;
        const A_HP: [f32; 2] = [-1.99599, 0.99600];
        const B_HP: [f32; 2] = [-2.0, 1.0];
        biquad(&mut x, &mut self.mem_hp_x, frame, &B_HP, &A_HP);
        let silence = self.compute_frame_features(&mut x_spec, &mut p, &mut ex, &mut ep, &mut exp, &mut features, &x);

        if !silence {
            rnn::compute_rnn(&mut self.rnn, &mut g, &mut vad_prob, &features);
            pitch_filter(&mut x_spec, &p, &ex, &ep, &exp, &g);
            for i in 0..NB_BANDS {
                let alpha = 0.6f32;
                g[i] = max16(g[i], alpha * self.lastg[i]);
                self.lastg[i] = g[i];
            }
            interp_band_gain(&mut gf, &g);
            for (v, &k) in x_spec.iter_mut().zip(&gf) {
                v.r *= k;
                v.i *= k;
            }
        }

        self.frame_synthesis(frame, &x_spec);
        vad_prob
    }
}

fn biquad(y: &mut [f32], mem: &mut [f32; 2], x: &[f32], b: &[f32; 2], a: &[f32; 2]) {
    for i in 0..x.len() {
        let xi = x[i];
        let yi = x[i] + mem[0];
        mem[0] = (mem[1] as f64 + (b[0] as f64 * xi as f64 - a[0] as f64 * yi as f64)) as f32;
        mem[1] = (b[1] as f64 * xi as f64 - a[1] as f64 * yi as f64) as f32;
        y[i] = yi;
    }
}

fn sq(x: f32) -> f32 {
    x * x
}

fn pitch_filter(
    x: &mut [Cpx],
    p: &[Cpx],
    ex: &[f32; NB_BANDS],
    ep: &[f32; NB_BANDS],
    exp: &[f32; NB_BANDS],
    g: &[f32; NB_BANDS],
) {
    let mut r = [0f32; NB_BANDS];
    let mut rf = [0f32; FREQ_SIZE];
    for i in 0..NB_BANDS {
        if exp[i] > g[i] {
            r[i] = 1.0;
        } else {
            let num = sq(exp[i]) * (1.0 - sq(g[i]));
            let den = 0.001 + (sq(g[i]) * (1.0 - sq(exp[i]))) as f64;
            r[i] = (num as f64 / den) as f32;
        }
        r[i] = (min16(1.0, max16(0.0, r[i])) as f64).sqrt() as f32;
        r[i] *= (ex[i] as f64 / (1e-8 + ep[i] as f64)).sqrt() as f32;
    }
    interp_band_gain(&mut rf, &r);
    for i in 0..FREQ_SIZE {
        x[i].r += rf[i] * p[i].r;
        x[i].i += rf[i] * p[i].i;
    }
    let mut new_e = [0f32; NB_BANDS];
    compute_band_energy(&mut new_e, x);
    let mut norm = [0f32; NB_BANDS];
    let mut normf = [0f32; FREQ_SIZE];
    for i in 0..NB_BANDS {
        norm[i] = (ex[i] as f64 / (1e-8 + new_e[i] as f64)).sqrt() as f32;
    }
    interp_band_gain(&mut normf, &norm);
    for i in 0..FREQ_SIZE {
        x[i].r *= normf[i];
        x[i].i *= normf[i];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn energy(x: &[f32]) -> f64 {
        x.iter().map(|&v| (v as f64) * (v as f64)).sum()
    }

    /// Le réseau tourne vraiment : un souffle de fond (bruit blanc vers
    /// -63 dBFS) est fortement atténué, un signal harmonique (voix simulée)
    /// passe. Un bruit blanc fort, proche d'une consonne sifflante, passe
    /// presque intact : c'est le comportement du modèle d'origine, le C
    /// donne les mêmes échantillons.
    #[test]
    fn bruit_attenue_voix_gardee() {
        let mut seed = 0x1234_5678_u32;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        let mut st = DenoiseState::new();
        let (mut e_in, mut e_out) = (0.0, 0.0);
        for k in 0..300 {
            let mut f = [0f32; FRAME_SIZE];
            for v in &mut f {
                *v = noise() * 30.0;
            }
            let before = energy(&f);
            st.process_frame(&mut f);
            if k >= 100 {
                e_in += before;
                e_out += energy(&f);
            }
        }
        let noise_db = 10.0 * (e_out / e_in).log10();

        let mut st = DenoiseState::new();
        let (mut e_in, mut e_out, mut vad) = (0.0, 0.0, 0.0f32);
        let mut phase = 0f32;
        for k in 0..300 {
            let mut f = [0f32; FRAME_SIZE];
            for v in &mut f {
                phase = (phase + 150.0 / 48000.0).fract();
                let mut s = 0.0;
                for h in 1..10 {
                    s += (std::f32::consts::TAU * phase * h as f32).sin() / h as f32;
                }
                *v = s * 8000.0;
            }
            let before = energy(&f);
            let p = st.process_frame(&mut f);
            if k >= 100 {
                e_in += before;
                e_out += energy(&f);
                vad = vad.max(p);
            }
        }
        let voice_db = 10.0 * (e_out / e_in).log10();
        assert!(noise_db < -20.0, "bruit atténué de {noise_db:.1} dB seulement");
        assert!(voice_db > -3.0, "voix atténuée de {voice_db:.1} dB");
        assert!(vad > 0.0, "probabilité de voix nulle");
    }
}
