//! FFT complexe de RNNoise (`kiss_fft.c`, version modifiée pour Opus) :
//! mêmes facteurs (radix 4, puis 2, 3, 5), même table d'inversion de bits,
//! mêmes papillons dans le même ordre d'opérations.

// Les constantes gardent l'écriture du C ; les index suivent ses pointeurs.
#![allow(clippy::excessive_precision, clippy::approx_constant, clippy::explicit_counter_loop)]

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Cpx {
    pub r: f32,
    pub i: f32,
}

#[inline(always)]
fn c_mul(a: Cpx, b: Cpx) -> Cpx {
    Cpx { r: a.r * b.r - a.i * b.i, i: a.r * b.i + a.i * b.r }
}
#[inline(always)]
fn c_add(a: Cpx, b: Cpx) -> Cpx {
    Cpx { r: a.r + b.r, i: a.i + b.i }
}
#[inline(always)]
fn c_sub(a: Cpx, b: Cpx) -> Cpx {
    Cpx { r: a.r - b.r, i: a.i - b.i }
}

const MAXFACTORS: usize = 8;

pub struct Fft {
    nfft: usize,
    scale: f32,
    factors: [i16; 2 * MAXFACTORS],
    bitrev: Vec<usize>,
    twiddles: Vec<Cpx>,
}

fn kf_factor(mut n: i32, facbuf: &mut [i16; 2 * MAXFACTORS]) -> bool {
    let mut p = 4i32;
    let mut stages = 0usize;
    let nbak = n;
    // Puissances de 4, de 2, puis les autres facteurs premiers.
    loop {
        while n % p != 0 {
            p = match p {
                4 => 2,
                2 => 3,
                _ => p + 2,
            };
            if p > 32000 || p * p > n {
                p = n;
            }
        }
        n /= p;
        if p > 5 {
            return false;
        }
        facbuf[2 * stages] = p as i16;
        if p == 2 && stages > 1 {
            facbuf[2 * stages] = 4;
            facbuf[2] = 2;
        }
        stages += 1;
        if n <= 1 {
            break;
        }
    }
    n = nbak;
    // Ordre inversé : le radix 4 à la fin, pour le cas dégénéré rapide.
    for i in 0..stages / 2 {
        facbuf.swap(2 * i, 2 * (stages - i - 1));
    }
    for i in 0..stages {
        n /= facbuf[2 * i] as i32;
        facbuf[2 * i + 1] = n as i16;
    }
    true
}

fn bitrev_table(mut fout: usize, f: &mut [usize], mut at: usize, fstride: usize, factors: &[i16]) {
    let p = factors[0] as usize;
    let m = factors[1] as usize;
    if m == 1 {
        for j in 0..p {
            f[at] = fout + j;
            at += fstride;
        }
    } else {
        for _ in 0..p {
            bitrev_table(fout, f, at, fstride * p, &factors[2..]);
            at += fstride;
            fout += m;
        }
    }
}

impl Fft {
    /// `opus_fft_alloc_twiddles(nfft, NULL, NULL, NULL, 0)`.
    pub fn new(nfft: usize) -> Self {
        let pi = 3.141_592_653_589_793_238_462_643_383_27_f64;
        let twiddles = (0..nfft)
            .map(|i| {
                let phase = (-2.0 * pi / nfft as f64) * i as f64;
                Cpx { r: phase.cos() as f32, i: phase.sin() as f32 }
            })
            .collect();
        let mut factors = [0i16; 2 * MAXFACTORS];
        assert!(kf_factor(nfft as i32, &mut factors), "taille de FFT non prise en charge");
        let mut bitrev = vec![0usize; nfft];
        bitrev_table(0, &mut bitrev, 0, 1, &factors);
        Self { nfft, scale: 1.0 / nfft as f32, factors, bitrev, twiddles }
    }

    /// `opus_fft_c` : entrée remise dans l'ordre des bits inversés et mise à
    /// l'échelle de 1/nfft, puis les étages de papillons.
    pub fn forward(&self, fin: &[Cpx], fout: &mut [Cpx]) {
        let scale = self.scale;
        for (x, &b) in fin[..self.nfft].iter().zip(&self.bitrev) {
            fout[b] = Cpx { r: scale * x.r, i: scale * x.i };
        }
        self.fft_impl(fout);
    }

    fn fft_impl(&self, fout: &mut [Cpx]) {
        let f = &self.factors;
        let mut fstride = [0usize; MAXFACTORS + 1];
        fstride[0] = 1;
        let mut l = 0;
        loop {
            let p = f[2 * l] as usize;
            let m = f[2 * l + 1];
            fstride[l + 1] = fstride[l] * p;
            l += 1;
            if m == 1 {
                break;
            }
        }
        let mut m = f[2 * l - 1] as usize;
        for i in (0..l).rev() {
            let m2 = if i != 0 { f[2 * i - 1] as usize } else { 1 };
            match f[2 * i] {
                2 => bfly2(fout, m, fstride[i]),
                4 => self.bfly4(fout, fstride[i], m, fstride[i], m2),
                3 => self.bfly3(fout, fstride[i], m, fstride[i], m2),
                5 => self.bfly5(fout, fstride[i], m, fstride[i], m2),
                _ => {}
            }
            m = m2;
        }
    }

    fn bfly4(&self, f: &mut [Cpx], fstride: usize, m: usize, n: usize, mm: usize) {
        if m == 1 {
            // Cas dégénéré : toutes les rotations valent 1.
            let mut at = 0;
            for _ in 0..n {
                let s0 = c_sub(f[at], f[at + 2]);
                f[at] = c_add(f[at], f[at + 2]);
                let mut s1 = c_add(f[at + 1], f[at + 3]);
                f[at + 2] = c_sub(f[at], s1);
                f[at] = c_add(f[at], s1);
                s1 = c_sub(f[at + 1], f[at + 3]);
                f[at + 1] = Cpx { r: s0.r + s1.i, i: s0.i - s1.r };
                f[at + 3] = Cpx { r: s0.r - s1.i, i: s0.i + s1.r };
                at += 4;
            }
        } else {
            let tw = &self.twiddles;
            let (m2, m3) = (2 * m, 3 * m);
            for i in 0..n {
                let mut at = i * mm;
                let (mut tw1, mut tw2, mut tw3) = (0, 0, 0);
                for _ in 0..m {
                    let s0 = c_mul(f[at + m], tw[tw1]);
                    let s1 = c_mul(f[at + m2], tw[tw2]);
                    let s2 = c_mul(f[at + m3], tw[tw3]);
                    let s5 = c_sub(f[at], s1);
                    f[at] = c_add(f[at], s1);
                    let s3 = c_add(s0, s2);
                    let s4 = c_sub(s0, s2);
                    f[at + m2] = c_sub(f[at], s3);
                    tw1 += fstride;
                    tw2 += fstride * 2;
                    tw3 += fstride * 3;
                    f[at] = c_add(f[at], s3);
                    f[at + m] = Cpx { r: s5.r + s4.i, i: s5.i - s4.r };
                    f[at + m3] = Cpx { r: s5.r - s4.i, i: s5.i + s4.r };
                    at += 1;
                }
            }
        }
    }

    fn bfly3(&self, f: &mut [Cpx], fstride: usize, m: usize, n: usize, mm: usize) {
        let tw = &self.twiddles;
        let m2 = 2 * m;
        let epi3 = tw[fstride * m];
        for i in 0..n {
            let mut at = i * mm;
            let (mut tw1, mut tw2) = (0, 0);
            for _ in 0..m {
                let s1 = c_mul(f[at + m], tw[tw1]);
                let s2 = c_mul(f[at + m2], tw[tw2]);
                let s3 = c_add(s1, s2);
                let mut s0 = c_sub(s1, s2);
                tw1 += fstride;
                tw2 += fstride * 2;
                f[at + m] = Cpx { r: f[at].r - s3.r * 0.5, i: f[at].i - s3.i * 0.5 };
                s0.r *= epi3.i;
                s0.i *= epi3.i;
                f[at] = c_add(f[at], s3);
                f[at + m2] = Cpx { r: f[at + m].r + s0.i, i: f[at + m].i - s0.r };
                f[at + m].r -= s0.i;
                f[at + m].i += s0.r;
                at += 1;
            }
        }
    }

    fn bfly5(&self, f: &mut [Cpx], fstride: usize, m: usize, n: usize, mm: usize) {
        let tw = &self.twiddles;
        let ya = tw[fstride * m];
        let yb = tw[fstride * 2 * m];
        for i in 0..n {
            let base = i * mm;
            for u in 0..m {
                let (i0, i1, i2, i3, i4) =
                    (base + u, base + m + u, base + 2 * m + u, base + 3 * m + u, base + 4 * m + u);
                let s0 = f[i0];
                let s1 = c_mul(f[i1], tw[u * fstride]);
                let s2 = c_mul(f[i2], tw[2 * u * fstride]);
                let s3 = c_mul(f[i3], tw[3 * u * fstride]);
                let s4 = c_mul(f[i4], tw[4 * u * fstride]);
                let s7 = c_add(s1, s4);
                let s10 = c_sub(s1, s4);
                let s8 = c_add(s2, s3);
                let s9 = c_sub(s2, s3);
                f[i0].r += s7.r + s8.r;
                f[i0].i += s7.i + s8.i;
                let s5 = Cpx { r: s0.r + (s7.r * ya.r + s8.r * yb.r), i: s0.i + (s7.i * ya.r + s8.i * yb.r) };
                let s6 = Cpx { r: s10.i * ya.i + s9.i * yb.i, i: -(s10.r * ya.i + s9.r * yb.i) };
                f[i1] = c_sub(s5, s6);
                f[i4] = c_add(s5, s6);
                let s11 = Cpx { r: s0.r + (s7.r * yb.r + s8.r * ya.r), i: s0.i + (s7.i * yb.r + s8.i * ya.r) };
                let s12 = Cpx { r: s9.i * ya.i - s10.i * yb.i, i: s10.r * yb.i - s9.r * ya.i };
                f[i2] = c_add(s11, s12);
                f[i3] = c_sub(s11, s12);
            }
        }
    }
}

fn bfly2(f: &mut [Cpx], m: usize, n: usize) {
    if m == 1 {
        let mut at = 0;
        for _ in 0..n {
            let t = f[at + 1];
            f[at + 1] = c_sub(f[at], t);
            f[at] = c_add(f[at], t);
            at += 2;
        }
    } else {
        // m vaut 4 ici : le radix 2 suit toujours un radix 4.
        let tw = 0.707_106_781_2_f32;
        let mut at = 0;
        for _ in 0..n {
            let mut t = f[at + 4];
            f[at + 4] = c_sub(f[at], t);
            f[at] = c_add(f[at], t);
            t = Cpx { r: (f[at + 5].r + f[at + 5].i) * tw, i: (f[at + 5].i - f[at + 5].r) * tw };
            f[at + 5] = c_sub(f[at + 1], t);
            f[at + 1] = c_add(f[at + 1], t);
            t = Cpx { r: f[at + 6].i, i: -f[at + 6].r };
            f[at + 6] = c_sub(f[at + 2], t);
            f[at + 2] = c_add(f[at + 2], t);
            t = Cpx { r: (f[at + 7].i - f[at + 7].r) * tw, i: -(f[at + 7].i + f[at + 7].r) * tw };
            f[at + 7] = c_sub(f[at + 3], t);
            f[at + 3] = c_add(f[at + 3], t);
            at += 8;
        }
    }
}
