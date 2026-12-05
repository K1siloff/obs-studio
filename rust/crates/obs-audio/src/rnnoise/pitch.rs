//! Recherche de la hauteur (`pitch.c`, `celt_lpc.c`, `pitch.h`), version
//! flottante d'Opus : sous-échantillonnage avec blanchiment LPC, recherche
//! grossière puis fine par corrélation, suppression des octaves.

/// `xcorr_kernel` : quatre corrélations à la fois, déroulées par quatre.
fn xcorr_kernel(x: &[f32], y: &[f32], sum: &mut [f32; 4], len: usize) {
    let (mut xi, mut yi) = (0usize, 0usize);
    let mut next_y = || {
        let v = y[yi];
        yi += 1;
        v
    };
    let mut y_0 = next_y();
    let mut y_1 = next_y();
    let mut y_2 = next_y();
    let mut y_3 = 0.0f32;
    let mut j = 0usize;
    while j + 3 < len {
        let mut tmp = x[xi];
        xi += 1;
        y_3 = next_y();
        sum[0] += tmp * y_0;
        sum[1] += tmp * y_1;
        sum[2] += tmp * y_2;
        sum[3] += tmp * y_3;
        tmp = x[xi];
        xi += 1;
        y_0 = next_y();
        sum[0] += tmp * y_1;
        sum[1] += tmp * y_2;
        sum[2] += tmp * y_3;
        sum[3] += tmp * y_0;
        tmp = x[xi];
        xi += 1;
        y_1 = next_y();
        sum[0] += tmp * y_2;
        sum[1] += tmp * y_3;
        sum[2] += tmp * y_0;
        sum[3] += tmp * y_1;
        tmp = x[xi];
        xi += 1;
        y_2 = next_y();
        sum[0] += tmp * y_3;
        sum[1] += tmp * y_0;
        sum[2] += tmp * y_1;
        sum[3] += tmp * y_2;
        j += 4;
    }
    let c = j < len;
    j += 1;
    if c {
        let tmp = x[xi];
        xi += 1;
        y_3 = next_y();
        sum[0] += tmp * y_0;
        sum[1] += tmp * y_1;
        sum[2] += tmp * y_2;
        sum[3] += tmp * y_3;
    }
    let c = j < len;
    j += 1;
    if c {
        let tmp = x[xi];
        xi += 1;
        y_0 = next_y();
        sum[0] += tmp * y_1;
        sum[1] += tmp * y_2;
        sum[2] += tmp * y_3;
        sum[3] += tmp * y_0;
    }
    if j < len {
        let tmp = x[xi];
        y_1 = next_y();
        sum[0] += tmp * y_2;
        sum[1] += tmp * y_3;
        sum[2] += tmp * y_0;
        sum[3] += tmp * y_1;
    }
}

fn inner_prod(x: &[f32], y: &[f32], n: usize) -> f32 {
    let mut xy = 0.0f32;
    for i in 0..n {
        xy += x[i] * y[i];
    }
    xy
}

fn dual_inner_prod(x: &[f32], y01: &[f32], y02: &[f32], n: usize) -> (f32, f32) {
    let (mut xy01, mut xy02) = (0.0f32, 0.0f32);
    for i in 0..n {
        xy01 += x[i] * y01[i];
        xy02 += x[i] * y02[i];
    }
    (xy01, xy02)
}

fn pitch_xcorr(x: &[f32], y: &[f32], xcorr: &mut [f32], len: usize, max_pitch: usize) {
    let mut i = 0;
    while i + 3 < max_pitch {
        let mut sum = [0f32; 4];
        xcorr_kernel(x, &y[i..], &mut sum, len);
        xcorr[i..i + 4].copy_from_slice(&sum);
        i += 4;
    }
    while i < max_pitch {
        xcorr[i] = inner_prod(x, &y[i..], len);
        i += 1;
    }
}

fn max_f(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

fn find_best_pitch(xcorr: &[f32], y: &[f32], len: usize, max_pitch: usize, best_pitch: &mut [usize; 2]) {
    let mut syy = 1.0f32;
    let mut best_num = [-1.0f32; 2];
    let mut best_den = [0.0f32; 2];
    *best_pitch = [0, 1];
    for &v in &y[..len] {
        syy += v * v;
    }
    for i in 0..max_pitch {
        if xcorr[i] > 0.0 {
            // Évite les dépassements en mettant au carré.
            let xcorr16 = xcorr[i] * 1e-12f32;
            let num = xcorr16 * xcorr16;
            if num * best_den[1] > best_num[1] * syy {
                if num * best_den[0] > best_num[0] * syy {
                    best_num[1] = best_num[0];
                    best_den[1] = best_den[0];
                    best_pitch[1] = best_pitch[0];
                    best_num[0] = num;
                    best_den[0] = syy;
                    best_pitch[0] = i;
                } else {
                    best_num[1] = num;
                    best_den[1] = syy;
                    best_pitch[1] = i;
                }
            }
        }
        syy += y[i + len] * y[i + len] - y[i] * y[i];
        syy = max_f(1.0, syy);
    }
}

fn celt_autocorr(x: &[f32], ac: &mut [f32], lag: usize, n: usize) {
    let fast_n = n - lag;
    pitch_xcorr(x, x, ac, fast_n, lag + 1);
    for k in 0..=lag {
        let mut d = 0.0f32;
        for i in k + fast_n..n {
            d += x[i] * x[i - k];
        }
        ac[k] += d;
    }
}

fn celt_lpc(lpc: &mut [f32], ac: &[f32], p: usize) {
    let mut error = ac[0];
    lpc[..p].fill(0.0);
    if ac[0] != 0.0 {
        for i in 0..p {
            // Coefficient de réflexion de cette itération.
            let mut rr = 0.0f32;
            for j in 0..i {
                rr += lpc[j] * ac[i - j];
            }
            rr += ac[i + 1];
            let r = -rr / error;
            lpc[i] = r;
            for j in 0..(i + 1) >> 1 {
                let tmp1 = lpc[j];
                let tmp2 = lpc[i - 1 - j];
                lpc[j] = tmp1 + r * tmp2;
                lpc[i - 1 - j] = tmp2 + r * tmp1;
            }
            error -= r * r * error;
            // Arrêt une fois 30 dB de gain atteints.
            if error < 0.001f32 * ac[0] {
                break;
            }
        }
    }
}

fn celt_fir5(x: &mut [f32], num: &[f32; 5], n: usize, mem: &mut [f32; 5]) {
    let [num0, num1, num2, num3, num4] = *num;
    let [mut mem0, mut mem1, mut mem2, mut mem3, mut mem4] = *mem;
    for v in &mut x[..n] {
        let mut sum = *v;
        sum += num0 * mem0;
        sum += num1 * mem1;
        sum += num2 * mem2;
        sum += num3 * mem3;
        sum += num4 * mem4;
        mem4 = mem3;
        mem3 = mem2;
        mem2 = mem1;
        mem1 = mem0;
        mem0 = *v;
        *v = sum;
    }
    *mem = [mem0, mem1, mem2, mem3, mem4];
}

/// `pitch_downsample` pour un seul canal.
pub fn pitch_downsample(x: &[f32], x_lp: &mut [f32], len: usize) {
    let half = len >> 1;
    for i in 1..half {
        x_lp[i] = 0.5f32 * (0.5f32 * (x[2 * i - 1] + x[2 * i + 1]) + x[2 * i]);
    }
    x_lp[0] = 0.5f32 * (0.5f32 * x[1] + x[0]);
    let mut ac = [0f32; 5];
    celt_autocorr(x_lp, &mut ac, 4, half);
    // Plancher de bruit à -40 dB.
    ac[0] *= 1.0001f32;
    // Fenêtrage des retards.
    for (i, a) in ac.iter_mut().enumerate().skip(1) {
        *a -= *a * (0.008f32 * i as f32) * (0.008f32 * i as f32);
    }
    let mut lpc = [0f32; 4];
    celt_lpc(&mut lpc, &ac, 4);
    let mut tmp = 1.0f32;
    for l in &mut lpc {
        tmp *= 0.9f32;
        *l *= tmp;
    }
    // Ajout d'un zéro.
    let c1 = 0.8f32;
    let lpc2 = [lpc[0] + 0.8f32, lpc[1] + c1 * lpc[0], lpc[2] + c1 * lpc[1], lpc[3] + c1 * lpc[2], c1 * lpc[3]];
    let mut mem = [0f32; 5];
    celt_fir5(x_lp, &lpc2, half, &mut mem);
}

/// `pitch_search` : `x_lp` et `y` sont deux vues du même tampon.
pub fn pitch_search(x_lp: &[f32], y: &[f32], len: usize, max_pitch: usize) -> i32 {
    let lag = len + max_pitch;
    let mut best_pitch = [0usize; 2];
    // Second sous-échantillonnage par deux.
    let x_lp4: Vec<f32> = (0..len >> 2).map(|j| x_lp[2 * j]).collect();
    let y_lp4: Vec<f32> = (0..lag >> 2).map(|j| y[2 * j]).collect();
    let mut xcorr = vec![0f32; max_pitch >> 1];

    // Recherche grossière, décimation par 4.
    pitch_xcorr(&x_lp4, &y_lp4, &mut xcorr, len >> 2, max_pitch >> 2);
    find_best_pitch(&xcorr, &y_lp4, len >> 2, max_pitch >> 2, &mut best_pitch);

    // Recherche fine, décimation par 2.
    for i in 0..max_pitch >> 1 {
        xcorr[i] = 0.0;
        let (ii, b0, b1) = (i as i64, best_pitch[0] as i64, best_pitch[1] as i64);
        if (ii - 2 * b0).abs() > 2 && (ii - 2 * b1).abs() > 2 {
            continue;
        }
        let sum = inner_prod(x_lp, &y[i..], len >> 1);
        xcorr[i] = max_f(-1.0, sum);
    }
    find_best_pitch(&xcorr, y, len >> 1, max_pitch >> 1, &mut best_pitch);

    // Affinage par pseudo-interpolation.
    let offset = if best_pitch[0] > 0 && best_pitch[0] < (max_pitch >> 1) - 1 {
        let a = xcorr[best_pitch[0] - 1];
        let b = xcorr[best_pitch[0]];
        let c = xcorr[best_pitch[0] + 1];
        if (c - a) > 0.7f32 * (b - a) {
            1
        } else if (a - c) > 0.7f32 * (b - c) {
            -1
        } else {
            0
        }
    } else {
        0
    };
    2 * best_pitch[0] as i32 - offset
}

fn compute_pitch_gain(xy: f32, xx: f32, yy: f32) -> f32 {
    (xy as f64 / (1.0 + (xx * yy) as f64).sqrt()) as f32
}

const SECOND_CHECK: [i32; 16] = [0, 0, 3, 2, 3, 2, 5, 2, 3, 2, 3, 2, 5, 2, 3, 2];

/// `remove_doubling` : `buf` est le tampon entier, le signal commence à
/// `maxperiod / 2`. Renvoie le gain de hauteur ; `t0` est mis à jour.
pub fn remove_doubling(
    buf: &[f32],
    maxperiod: i32,
    minperiod: i32,
    n: i32,
    t0_: &mut i32,
    prev_period: i32,
    prev_gain: f32,
) -> f32 {
    let minperiod0 = minperiod;
    let maxperiod = maxperiod / 2;
    let minperiod = minperiod / 2;
    *t0_ /= 2;
    let prev_period = prev_period / 2;
    let n = n / 2;
    let base = maxperiod as usize;
    let nn = n as usize;
    // x[k] = buf[base + k], k pouvant être négatif.
    let at = |k: i32| (base as i64 + k as i64) as usize;
    if *t0_ >= maxperiod {
        *t0_ = maxperiod - 1;
    }
    let t0 = *t0_;
    let mut t = t0;
    let x = &buf[base..];
    let (xx, mut xy) = dual_inner_prod(x, x, &buf[at(-t0)..], nn);
    let mut yy_lookup = vec![0f32; maxperiod as usize + 1];
    yy_lookup[0] = xx;
    let mut yy = xx;
    for i in 1..=maxperiod {
        let a = buf[at(-i)];
        let b = buf[at(n - i)];
        yy = yy + a * a - b * b;
        yy_lookup[i as usize] = max_f(0.0, yy);
    }
    yy = yy_lookup[t0 as usize];
    let mut best_xy = xy;
    let mut best_yy = yy;
    let g0 = compute_pitch_gain(xy, xx, yy);
    let mut g = g0;
    // Une hauteur à T/k ?
    for k in 2..=15i32 {
        let t1 = (2 * t0 + k) / (2 * k);
        if t1 < minperiod {
            break;
        }
        // Une autre corrélation forte à T1b ?
        let t1b = if k == 2 {
            if t1 + t0 > maxperiod { t0 } else { t0 + t1 }
        } else {
            (2 * SECOND_CHECK[k as usize] * t0 + k) / (2 * k)
        };
        let (a, b) = dual_inner_prod(x, &buf[at(-t1)..], &buf[at(-t1b)..], nn);
        xy = 0.5f32 * (a + b);
        yy = 0.5f32 * (yy_lookup[t1 as usize] + yy_lookup[t1b as usize]);
        let g1 = compute_pitch_gain(xy, xx, yy);
        let cont = if (t1 - prev_period).abs() <= 1 {
            prev_gain
        } else if (t1 - prev_period).abs() <= 2 && 5 * k * k < t0 {
            0.5f32 * prev_gain
        } else {
            0.0
        };
        let mut thresh = max_f(0.3f32, 0.7f32 * g0 - cont);
        // Méfiance envers les hauteurs très aiguës (périodes très courtes).
        if t1 < 3 * minperiod {
            thresh = max_f(0.4f32, 0.85f32 * g0 - cont);
        } else if t1 < 2 * minperiod {
            thresh = max_f(0.5f32, 0.9f32 * g0 - cont);
        }
        if g1 > thresh {
            best_xy = xy;
            best_yy = yy;
            t = t1;
            g = g1;
        }
    }
    best_xy = max_f(0.0, best_xy);
    let mut pg = if best_yy <= best_xy { 1.0 } else { best_xy / (best_yy + 1.0) };
    let mut xcorr = [0f32; 3];
    for (k, c) in xcorr.iter_mut().enumerate() {
        *c = inner_prod(x, &buf[at(-(t + k as i32 - 1))..], nn);
    }
    let offset = if (xcorr[2] - xcorr[0]) > 0.7f32 * (xcorr[1] - xcorr[0]) {
        1
    } else if (xcorr[0] - xcorr[2]) > 0.7f32 * (xcorr[1] - xcorr[2]) {
        -1
    } else {
        0
    };
    if pg > g {
        pg = g;
    }
    *t0_ = 2 * t + offset;
    if *t0_ < minperiod0 {
        *t0_ = minperiod0;
    }
    pg
}
