//! Préprocesseur de speexdsp (Jean-Marc Valin, Xiph.Org ; licence BSD à
//! trois clauses, voir `COPYING`), porté de la version 1.2.1 que les
//! dépendances d'OBS compilent (`preprocess.c`, `filterbank.c`,
//! `fftwrap.c`, `smallft.c`) : virgule flottante, FFT `smallft`.
//!
//! Seul ce que le filtre de suppression du bruit d'OBS utilise est repris :
//! `speex_preprocess_state_init`, le réglage `SET_NOISE_SUPPRESS` et
//! `speex_preprocess_run` avec le débruitage seul (ni contrôle de gain, ni
//! détection de voix, ni écho, ni réverbération : OBS ne les active pas ;
//! l'estimation d'écho reste à zéro comme sans `echo_state`).
//!
//! Le C mêle `float` et `double` (constantes sans suffixe, `sqrt`, `exp`,
//! `floor` de `math.h`) : chaque expression garde ici les mêmes passages
//! par `f64`, pour des échantillons identiques au bit près.

// Les boucles gardent les index du C, pour suivre l'ordre des opérations.
#![allow(clippy::needless_range_loop)]

mod smallft;

use smallft::Drft;

/// `NB_BANDS`
const NB_BANDS: usize = 24;
/// `NOISE_SUPPRESS_DEFAULT`, `ECHO_SUPPRESS_DEFAULT`,
/// `ECHO_SUPPRESS_ACTIVE_DEFAULT`
const NOISE_SUPPRESS_DEFAULT: i32 = -15;
const ECHO_SUPPRESS_DEFAULT: i32 = -40;
const ECHO_SUPPRESS_ACTIVE_DEFAULT: i32 = -15;

/// `toBARK`
fn to_bark(n: f32) -> f32 {
    (13.1f32 as f64 * f64::from(0.00074f32 * n).atan()
        + 2.24f32 as f64 * f64::from(n * n * 1.85e-8f32).atan()
        + f64::from(1e-4f32 * n)) as f32
}

/// `FilterBank` (bandes de Bark, filtres triangulaires).
struct FilterBank {
    bank_left: Vec<usize>,
    bank_right: Vec<usize>,
    filter_left: Vec<f32>,
    filter_right: Vec<f32>,
    nb_banks: usize,
}

impl FilterBank {
    /// `filterbank_new` (les entrées au-delà de la dernière bande restent à
    /// zéro, comme la mémoire de `speex_alloc`).
    fn new(banks: usize, sampling: f32, len: usize) -> Self {
        let df = sampling / (2.0f32 * len as f32);
        let max_mel = to_bark(sampling / 2.0);
        let mel_interval = max_mel / (banks as i32 - 1) as f32;
        let mut b = Self {
            bank_left: vec![0; len],
            bank_right: vec![0; len],
            filter_left: vec![0.0; len],
            filter_right: vec![0.0; len],
            nb_banks: banks,
        };
        for i in 0..len {
            let curr_freq = i as f32 * df;
            let mel = to_bark(curr_freq);
            if mel > max_mel {
                break;
            }
            let mut id1 = f64::from(mel / mel_interval).floor() as i32;
            let val;
            if id1 > banks as i32 - 2 {
                id1 = banks as i32 - 2;
                val = 1.0f32;
            } else {
                val = (mel - id1 as f32 * mel_interval) / mel_interval;
            }
            let id2 = id1 + 1;
            b.bank_left[i] = id1 as usize;
            b.filter_left[i] = 1.0 - val;
            b.bank_right[i] = id2 as usize;
            b.filter_right[i] = val;
        }
        b
    }

    /// `filterbank_compute_bank32`
    fn compute_bank32(&self, ps: &[f32], mel: &mut [f32]) {
        mel[..self.nb_banks].fill(0.0);
        for i in 0..self.bank_left.len() {
            let id = self.bank_left[i];
            mel[id] += self.filter_left[i] * ps[i];
            let id = self.bank_right[i];
            mel[id] += self.filter_right[i] * ps[i];
        }
    }

    /// `filterbank_compute_psd16`
    fn compute_psd16(&self, mel: &[f32], ps: &mut [f32]) {
        for i in 0..self.bank_left.len() {
            let id1 = self.bank_left[i];
            let id2 = self.bank_right[i];
            let mut tmp = mel[id1] * self.filter_left[i];
            tmp += mel[id2] * self.filter_right[i];
            ps[i] = tmp;
        }
    }
}

/// `conj_window`
fn conj_window(w: &mut [f32], len: usize) {
    for i in 0..len {
        let mut x = (4.0f32 * i as f32) / len as f32;
        let mut inv = false;
        if x < 1.0 {
        } else if x < 2.0 {
            x = 2.0 - x;
            inv = true;
        } else if x < 3.0 {
            x -= 2.0;
            inv = true;
        } else {
            x = 2.0 - x + 2.0;
        }
        x *= 1.271903f32;
        // `spx_cos_norm` : cos((.5f*M_PI)*x), en double.
        let c = (std::f64::consts::FRAC_PI_2 * f64::from(x)).cos();
        let y = 0.5f32 as f64 - 0.5f32 as f64 * c;
        let mut tmp = (y * y) as f32;
        if inv {
            tmp = 1.0 - tmp;
        }
        w[i] = f64::from(tmp).sqrt() as f32;
    }
}

/// `hypergeom_gain`
fn hypergeom_gain(xx: f32) -> f32 {
    const TABLE: [f32; 21] = [
        0.82157, 1.02017, 1.20461, 1.37534, 1.53363, 1.68092, 1.81865, 1.94811, 2.07038, 2.18638, 2.29688, 2.40255,
        2.50391, 2.60144, 2.69551, 2.78647, 2.87458, 2.96015, 3.04333, 3.12431, 3.20326,
    ];
    let x = xx;
    let integer = f64::from(2.0 * x).floor() as f32;
    let ind = integer as i32;
    if ind < 0 {
        return 1.0;
    }
    if ind > 19 {
        return (1.0 + 0.1296 / f64::from(x)) as f32;
    }
    let frac = 2.0 * x - integer;
    let ind = ind as usize;
    let num = (1.0 - frac) * TABLE[ind] + frac * TABLE[ind + 1];
    (f64::from(num) / f64::from(x + 0.0001f32).sqrt()) as f32
}

/// `qcurve`
fn qcurve(x: f32) -> f32 {
    1.0 / (1.0 + 0.15 / x)
}

/// `compute_gain_floor`
fn compute_gain_floor(
    noise_suppress: i32,
    effective_echo_suppress: i32,
    noise: &[f32],
    echo: &[f32],
    gain_floor: &mut [f32],
) {
    let noise_floor = f64::from(0.2302585f32 * noise_suppress as f32).exp() as f32;
    let echo_floor = f64::from(0.2302585f32 * effective_echo_suppress as f32).exp() as f32;
    for i in 0..gain_floor.len() {
        let num = f64::from(noise_floor * noise[i] + echo_floor * echo[i]).sqrt();
        let den = f64::from(1.0 + noise[i] + echo[i]).sqrt();
        gain_floor[i] = (num / den) as f32;
    }
}

/// `WORD2INT` en virgule flottante.
fn word2int(x: f32) -> i16 {
    if x < -32767.5 {
        -32768
    } else if x > 32766.5 {
        32767
    } else {
        (0.5 + f64::from(x)).floor() as i16
    }
}

/// `SpeexPreprocessState` (débruitage seul).
pub struct Preprocess {
    frame_size: usize,
    ps_size: usize,
    bank: FilterBank,
    noise_suppress: i32,
    echo_suppress: i32,
    echo_suppress_active: i32,
    frame: Vec<f32>,
    ft: Vec<f32>,
    ps: Vec<f32>,
    gain2: Vec<f32>,
    gain_floor: Vec<f32>,
    window: Vec<f32>,
    noise: Vec<f32>,
    reverb_estimate: Vec<f32>,
    old_ps: Vec<f32>,
    gain: Vec<f32>,
    prior: Vec<f32>,
    post: Vec<f32>,
    s: Vec<f32>,
    smin: Vec<f32>,
    stmp: Vec<f32>,
    update_prob: Vec<bool>,
    zeta: Vec<f32>,
    echo_noise: Vec<f32>,
    inbuf: Vec<f32>,
    outbuf: Vec<f32>,
    nb_adapt: i32,
    min_count: i32,
    fft: Drft,
}

impl Preprocess {
    /// `speex_preprocess_state_init` : `frame_size` échantillons par appel.
    pub fn new(frame_size: usize, sampling_rate: u32) -> Self {
        // `ps_size` vaut `frame_size` : la fenêtre recouvre deux trames.
        let n = frame_size;
        let n3 = 2 * n - frame_size;
        let m = NB_BANDS;
        let mut window = vec![0.0; 2 * n];
        conj_window(&mut window, 2 * n3);
        let mut st = Self {
            frame_size,
            ps_size: n,
            bank: FilterBank::new(m, sampling_rate as i32 as f32, n),
            noise_suppress: NOISE_SUPPRESS_DEFAULT,
            echo_suppress: ECHO_SUPPRESS_DEFAULT,
            echo_suppress_active: ECHO_SUPPRESS_ACTIVE_DEFAULT,
            frame: vec![0.0; 2 * n],
            ft: vec![0.0; 2 * n],
            ps: vec![0.0; n + m],
            gain2: vec![0.0; n + m],
            gain_floor: vec![0.0; n + m],
            window,
            noise: vec![1.0; n + m],
            reverb_estimate: vec![0.0; n + m],
            old_ps: vec![1.0; n + m],
            gain: vec![1.0; n + m],
            prior: vec![1.0; n + m],
            post: vec![1.0; n + m],
            s: vec![0.0; n],
            smin: vec![0.0; n],
            stmp: vec![0.0; n],
            update_prob: vec![true; n],
            zeta: vec![0.0; n + m],
            echo_noise: vec![0.0; n + m],
            inbuf: vec![0.0; n3],
            outbuf: vec![0.0; n3],
            nb_adapt: 0,
            min_count: 0,
            fft: Drft::new(2 * n),
        };
        for i in 2 * n3..2 * st.ps_size {
            st.window[i] = 1.0;
        }
        st
    }

    /// `SPEEX_PREPROCESS_SET_NOISE_SUPPRESS` (en dB, rendu négatif).
    pub fn set_noise_suppress(&mut self, db: i32) {
        self.noise_suppress = db.wrapping_abs().wrapping_neg();
    }

    /// `preprocess_analysis`
    fn analysis(&mut self, x: &[i16]) {
        let n = self.ps_size;
        let n3 = 2 * n - self.frame_size;
        let n4 = self.frame_size - n3;

        for i in 0..n3 {
            self.frame[i] = self.inbuf[i];
        }
        for i in 0..self.frame_size {
            self.frame[n3 + i] = f32::from(x[i]);
        }
        for i in 0..n3 {
            self.inbuf[i] = f32::from(x[n4 + i]);
        }
        for i in 0..2 * n {
            self.frame[i] *= self.window[i];
        }

        // `spx_fft` : mise à l'échelle 1/N puis transformée.
        let scale = (1.0 / self.fft.n() as f64) as f32;
        for i in 0..self.fft.n() {
            self.ft[i] = scale * self.frame[i];
        }
        self.fft.forward(&mut self.ft);

        let ps = &mut self.ps;
        let ft = &self.ft;
        ps[0] = ft[0] * ft[0];
        for i in 1..n {
            ps[i] = ft[2 * i - 1] * ft[2 * i - 1] + ft[2 * i] * ft[2 * i];
        }
        let (lin, bark) = ps.split_at_mut(n);
        self.bank.compute_bank32(lin, bark);
    }

    /// `update_noise_prob`
    fn update_noise_prob(&mut self) {
        let n = self.ps_size;
        let (s, ps) = (&mut self.s, &self.ps);
        for i in 1..n - 1 {
            s[i] = 0.8f32 * s[i] + 0.05f32 * ps[i - 1] + 0.1f32 * ps[i] + 0.05f32 * ps[i + 1];
        }
        s[0] = 0.8f32 * s[0] + 0.2f32 * ps[0];
        s[n - 1] = 0.8f32 * s[n - 1] + 0.2f32 * ps[n - 1];

        if self.nb_adapt == 1 {
            for i in 0..n {
                self.smin[i] = 0.0;
                self.stmp[i] = 0.0;
            }
        }

        let min_range = if self.nb_adapt < 100 {
            15
        } else if self.nb_adapt < 1000 {
            50
        } else if self.nb_adapt < 10000 {
            150
        } else {
            300
        };
        let min = |a: f32, b: f32| if a < b { a } else { b };
        if self.min_count > min_range {
            self.min_count = 0;
            for i in 0..n {
                self.smin[i] = min(self.stmp[i], self.s[i]);
                self.stmp[i] = self.s[i];
            }
        } else {
            for i in 0..n {
                self.smin[i] = min(self.smin[i], self.s[i]);
                self.stmp[i] = min(self.stmp[i], self.s[i]);
            }
        }
        for i in 0..n {
            self.update_prob[i] = 0.4f32 * self.s[i] > self.smin[i];
        }
    }

    /// `speex_preprocess_run` : débruite une trame en place.
    pub fn run(&mut self, x: &mut [i16]) {
        let n = self.ps_size;
        let n3 = 2 * n - self.frame_size;
        let m = NB_BANDS;

        self.nb_adapt += 1;
        if self.nb_adapt > 20000 {
            self.nb_adapt = 20000;
        }
        self.min_count += 1;

        // `MAX16(QCONST16(.03,15), …)` : comparaison en double.
        let b = 1.0f32 / self.nb_adapt as f32;
        let beta = if 0.03 > f64::from(b) { 0.03f64 as f32 } else { b };
        let beta_1 = 1.0 - beta;
        // Sans état d'écho.
        self.echo_noise[..n + m].fill(0.0);
        self.analysis(x);
        self.update_noise_prob();

        for i in 0..n {
            if !self.update_prob[i] || self.ps[i] < self.noise[i] {
                let v = beta_1 * self.noise[i] + beta * self.ps[i];
                self.noise[i] = if 0.0 > v { 0.0 } else { v };
            }
        }
        {
            let (lin, bark) = self.noise.split_at_mut(n);
            self.bank.compute_bank32(lin, bark);
        }

        if self.nb_adapt == 1 {
            self.old_ps[..n + m].copy_from_slice(&self.ps[..n + m]);
        }

        for i in 0..n + m {
            let tot_noise = 1.0 + self.noise[i] + self.echo_noise[i] + self.reverb_estimate[i];
            let post = self.ps[i] / tot_noise - 1.0;
            self.post[i] = if post < 100.0 { post } else { 100.0 };
            let r = self.old_ps[i] / (self.old_ps[i] + tot_noise);
            let gamma = 0.1f32 + 0.89f32 * (r * r);
            let p = self.post[i];
            let prior = gamma * (if 0.0 > p { 0.0 } else { p }) + (1.0 - gamma) * (self.old_ps[i] / tot_noise);
            self.prior[i] = if prior < 100.0 { prior } else { 100.0 };
        }

        self.zeta[0] = 0.7f32 * self.zeta[0] + 0.3f32 * self.prior[0];
        for i in 1..n - 1 {
            self.zeta[i] = 0.7f32 * self.zeta[i]
                + 0.15f32 * self.prior[i]
                + 0.075f32 * self.prior[i - 1]
                + 0.075f32 * self.prior[i + 1];
        }
        for i in n - 1..n + m {
            self.zeta[i] = 0.7f32 * self.zeta[i] + 0.3f32 * self.prior[i];
        }

        let mut zframe = 0.0f32;
        for i in n..n + m {
            zframe += self.zeta[i];
        }
        let pframe = 0.1f32 + 0.899f32 * qcurve(zframe / NB_BANDS as f32);

        let effective_echo_suppress =
            (1.0 - pframe) * self.echo_suppress as f32 + pframe * self.echo_suppress_active as f32;

        // `compute_gain_floor` reçoit l'atténuation d'écho en `int`.
        compute_gain_floor(
            self.noise_suppress,
            effective_echo_suppress as i32,
            &self.noise[n..],
            &self.echo_noise[n..],
            &mut self.gain_floor[n..n + m],
        );

        for i in n..n + m {
            let prior_ratio = self.prior[i] / (self.prior[i] + 1.0);
            let theta = prior_ratio * (1.0 + self.post[i]);
            let mm = hypergeom_gain(theta);
            let g = prior_ratio * mm;
            self.gain[i] = if 1.0 < g { 1.0 } else { g };
            self.old_ps[i] = 0.2f32 * self.old_ps[i] + 0.8f32 * (self.gain[i] * self.gain[i]) * self.ps[i];

            let p1 = 0.199f32 + 0.8f32 * qcurve(self.zeta[i]);
            let q = 1.0 - pframe * p1;
            let k = (q / (1.0 - q)) * (1.0 + self.prior[i]);
            self.gain2[i] = (1.0 / (1.0 + f64::from(k) * f64::from(-theta).exp())) as f32;
        }
        {
            let (lin, bark) = self.gain2.split_at_mut(n);
            self.bank.compute_psd16(bark, lin);
            let (lin, bark) = self.gain.split_at_mut(n);
            self.bank.compute_psd16(bark, lin);
            let (lin, bark) = self.gain_floor.split_at_mut(n);
            self.bank.compute_psd16(bark, lin);
        }

        for i in 0..n {
            let prior_ratio = self.prior[i] / (self.prior[i] + 1.0);
            let theta = prior_ratio * (1.0 + self.post[i]);
            let mm = hypergeom_gain(theta);
            let v = prior_ratio * mm;
            let mut g = if 1.0 < v { 1.0 } else { v };
            let p = self.gain2[i];

            if 0.333f32 * g > self.gain[i] {
                g = 3.0 * self.gain[i];
            }
            self.gain[i] = g;

            self.old_ps[i] = 0.2f32 * self.old_ps[i] + 0.8f32 * (self.gain[i] * self.gain[i]) * self.ps[i];

            if self.gain[i] < self.gain_floor[i] {
                self.gain[i] = self.gain_floor[i];
            }

            let tmp = (f64::from(p) * f64::from(self.gain[i]).sqrt()
                + f64::from(1.0 - p) * f64::from(self.gain_floor[i]).sqrt()) as f32;
            self.gain2[i] = tmp * tmp;
        }

        for i in 1..n {
            self.ft[2 * i - 1] *= self.gain2[i];
            self.ft[2 * i] *= self.gain2[i];
        }
        self.ft[0] *= self.gain2[0];
        self.ft[2 * n - 1] *= self.gain2[n - 1];

        // `spx_ifft` : copie puis transformée inverse (sans mise à l'échelle).
        self.frame[..self.fft.n()].copy_from_slice(&self.ft[..self.fft.n()]);
        self.fft.backward(&mut self.frame);

        for i in 0..2 * n {
            self.frame[i] *= self.window[i];
        }

        for i in 0..n3 {
            x[i] = word2int(self.outbuf[i] + self.frame[i]);
        }
        for i in 0..n3 {
            self.outbuf[i] = self.frame[self.frame_size + i];
        }
    }
}
