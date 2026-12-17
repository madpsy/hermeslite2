//! Pitch: the signal decimated by two through a short LPC whitening filter, an open-loop search over periods (at
//! a quarter, then half the rate), and the octave check that keeps a multiple of the period from being taken. Ported
//! step for step (the float build: the same operations in the same order).

/// Sequential inner product (each sum in order, as the original's kernels keep it).
#[inline(always)]
fn inner(x: &[f32], y: &[f32], n: usize) -> f32 {
    let mut s = 0.0f32;
    for j in 0..n {
        s += x[j] * y[j];
    }
    s
}

/// `xcorr[i]` = Σⱼ x[j]·y[i+j], j < len, for i < max_pitch: four lags at a time, as the original's kernel does
/// (each sum still in order, so the same roundings; four independent sums, which vectorise).
fn xcorr(x: &[f32], y: &[f32], xcorr: &mut [f32], len: usize, max_pitch: usize) {
    let mut i = 0;
    while i + 3 < max_pitch {
        let mut s = [0.0f32; 4];
        let (x, y) = (&x[..len], &y[i..i + len + 3]);
        for j in 0..len {
            let xj = x[j];
            for k in 0..4 {
                s[k] += xj * y[j + k];
            }
        }
        xcorr[i..i + 4].copy_from_slice(&s);
        i += 4;
    }
    for i in i..max_pitch {
        xcorr[i] = inner(x, &y[i..], len);
    }
}

/// LPC by Levinson-Durbin, stopping at 30 dB of prediction gain.
pub fn lpc(out: &mut [f32], ac: &[f32], p: usize) {
    let mut error = ac[0];
    out[..p].fill(0.0);
    if ac[0] != 0.0 {
        for i in 0..p {
            let mut rr = 0.0f32;
            for j in 0..i {
                rr += out[j] * ac[i - j];
            }
            rr += ac[i + 1];
            let r = -rr / error;
            out[i] = r;
            for j in 0..(i + 1) >> 1 {
                let (t1, t2) = (out[j], out[i - 1 - j]);
                out[j] = t1 + r * t2;
                out[i - 1 - j] = t2 + r * t1;
            }
            error = error - r * r * error;
            if error < 0.001 * ac[0] {
                break;
            }
        }
    }
}

/// Autocorrelation, lags 0..=lag, of x[..n] (no window).
pub fn autocorr(x: &[f32], ac: &mut [f32], lag: usize, n: usize) {
    let fast_n = n - lag;
    xcorr(x, x, ac, fast_n, lag + 1);
    for k in 0..=lag {
        let mut d = 0.0f32;
        for i in k + fast_n..n {
            d += x[i] * x[i - k];
        }
        ac[k] += d;
    }
}

/// x (`len` samples) decimated by two into `x_lp` (len/2), whitened by a 4th-order LPC with a zero added.
pub fn downsample(x: &[f32], x_lp: &mut [f32], len: usize) {
    for i in 1..len >> 1 {
        x_lp[i] = 0.5 * (0.5 * (x[2 * i - 1] + x[2 * i + 1]) + x[2 * i]);
    }
    x_lp[0] = 0.5 * (0.5 * x[1] + x[0]);
    let mut ac = [0.0f32; 5];
    autocorr(x_lp, &mut ac, 4, len >> 1);
    // (a noise floor 40 dB down, and lag windowing)
    ac[0] *= 1.0001;
    for i in 1..=4 {
        let t = 0.008 * i as f32;
        ac[i] -= ac[i] * t * t;
    }
    let mut a = [0.0f32; 4];
    lpc(&mut a, &ac, 4);
    let mut tmp = 1.0f32;
    for v in a.iter_mut() {
        tmp *= 0.9;
        *v *= tmp;
    }
    let c1 = 0.8f32;
    let num = [
        a[0] + 0.8,
        a[1] + c1 * a[0],
        a[2] + c1 * a[1],
        a[3] + c1 * a[2],
        c1 * a[3],
    ];
    // (the FIR in place: each sample read before it's written)
    let mut mem = [0.0f32; 5];
    for i in 0..len >> 1 {
        let xi = x_lp[i];
        let mut sum = xi;
        sum += num[0] * mem[0];
        sum += num[1] * mem[1];
        sum += num[2] * mem[2];
        sum += num[3] * mem[3];
        sum += num[4] * mem[4];
        mem = [xi, mem[0], mem[1], mem[2], mem[3]];
        x_lp[i] = sum;
    }
}

/// The two best normalised correlations' lags.
fn find_best_pitch(xcorr: &[f32], y: &[f32], len: usize, max_pitch: usize, best: &mut [usize; 2]) {
    let mut syy = 1.0f32;
    let mut best_num = [-1.0f32; 2];
    let mut best_den = [0.0f32; 2];
    *best = [0, 1];
    for j in 0..len {
        syy += y[j] * y[j];
    }
    for i in 0..max_pitch {
        if xcorr[i] > 0.0 {
            // (the range of xcorr: no underflow nor overflow when squared)
            let x16 = xcorr[i] * 1e-12;
            let num = x16 * x16;
            if num * best_den[1] > best_num[1] * syy {
                if num * best_den[0] > best_num[0] * syy {
                    best_num[1] = best_num[0];
                    best_den[1] = best_den[0];
                    best[1] = best[0];
                    best_num[0] = num;
                    best_den[0] = syy;
                    best[0] = i;
                } else {
                    best_num[1] = num;
                    best_den[1] = syy;
                    best[1] = i;
                }
            }
        }
        syy += y[i + len] * y[i + len] - y[i] * y[i];
        syy = if 1.0 > syy { 1.0 } else { syy };
    }
}

pub const MAX_PERIOD: usize = 768;
pub const MIN_PERIOD: usize = 60;
pub const FRAME: usize = 960;
pub const BUF: usize = MAX_PERIOD + FRAME;

/// The open-loop search: `x_lp` (len/2 samples, decimated) against `y` (from `max_pitch` earlier); the lag in
/// samples of the decimated signal's rate × 2.
pub fn search(x_lp: &[f32], y: &[f32], len: usize, max_pitch: usize) -> usize {
    let lag = len + max_pitch;
    let mut x_lp4 = [0.0f32; FRAME >> 2];
    let mut y_lp4 = [0.0f32; (FRAME + MAX_PERIOD) >> 2];
    let mut xc = [0.0f32; MAX_PERIOD >> 1];
    for j in 0..len >> 2 {
        x_lp4[j] = x_lp[2 * j];
    }
    for j in 0..lag >> 2 {
        y_lp4[j] = y[2 * j];
    }
    // Coarse, decimated 4x
    xcorr(&x_lp4, &y_lp4, &mut xc, len >> 2, max_pitch >> 2);
    let mut best = [0usize; 2];
    find_best_pitch(&xc, &y_lp4, len >> 2, max_pitch >> 2, &mut best);
    // Finer, 2x
    for i in 0..max_pitch >> 1 {
        xc[i] = 0.0;
        let (a, b) = (
            (i as i64 - 2 * best[0] as i64).abs(),
            (i as i64 - 2 * best[1] as i64).abs(),
        );
        if a > 2 && b > 2 {
            continue;
        }
        let sum = inner(x_lp, &y[i..], len >> 1);
        xc[i] = if -1.0 > sum { -1.0 } else { sum };
    }
    find_best_pitch(&xc, y, len >> 1, max_pitch >> 1, &mut best);
    // Refined by pseudo-interpolation
    let offset: i64 = if best[0] > 0 && best[0] < (max_pitch >> 1) - 1 {
        let (a, b, c) = (xc[best[0] - 1], xc[best[0]], xc[best[0] + 1]);
        if (c - a) > 0.7 * (b - a) {
            1
        } else if (a - c) > 0.7 * (b - c) {
            -1
        } else {
            0
        }
    } else {
        0
    };
    (2 * best[0] as i64 - offset) as usize
}

#[inline(always)]
fn pitch_gain(xy: f32, xx: f32, yy: f32) -> f32 {
    (xy as f64 / ((1.0 + xx * yy) as f64).sqrt()) as f32
}

const SECOND_CHECK: [usize; 16] = [0, 0, 3, 2, 3, 2, 5, 2, 3, 2, 3, 2, 5, 2, 3, 2];

/// The octave check on the decimated signal `x` (from its start: `maxperiod` of history, then `n`): `t0` (in and
/// out, full-rate samples) moved to a submultiple of itself where that correlates nearly as well; the pitch gain.
pub fn remove_doubling(
    x: &[f32],
    maxperiod: usize,
    minperiod: usize,
    n: usize,
    t0: &mut usize,
    prev_period: usize,
    prev_gain: f32,
) -> f32 {
    let minperiod0 = minperiod;
    let maxperiod = maxperiod / 2;
    let minperiod = minperiod / 2;
    *t0 /= 2;
    let prev_period = prev_period / 2;
    let n = n / 2;
    let x0 = maxperiod; // x[x0 + k] is the original's x[k]
    if *t0 >= maxperiod {
        *t0 = maxperiod - 1;
    }
    let t00 = *t0;
    let mut t = t00;
    let (mut xx, mut xy) = (0.0f32, 0.0f32);
    for i in 0..n {
        xx += x[x0 + i] * x[x0 + i];
        xy += x[x0 + i] * x[x0 + i - t00];
    }
    let mut yy_lookup = [0.0f32; MAX_PERIOD + 1];
    yy_lookup[0] = xx;
    let mut yy = xx;
    for i in 1..=maxperiod {
        yy = yy + x[x0 - i] * x[x0 - i] - x[x0 + n - i] * x[x0 + n - i];
        yy_lookup[i] = if 0.0 > yy { 0.0 } else { yy };
    }
    yy = yy_lookup[t00];
    let mut best_xy = xy;
    let mut best_yy = yy;
    let g0 = pitch_gain(xy, xx, yy);
    let mut g = g0;
    // Any pitch at T/k
    for k in 2..=15usize {
        let t1 = (2 * t00 + k) / (2 * k);
        if t1 < minperiod {
            break;
        }
        // Another strong correlation at t1b
        let t1b = if k == 2 {
            if t1 + t00 > maxperiod { t00 } else { t00 + t1 }
        } else {
            (2 * SECOND_CHECK[k] * t00 + k) / (2 * k)
        };
        let (mut a, mut b) = (0.0f32, 0.0f32);
        for i in 0..n {
            a += x[x0 + i] * x[x0 + i - t1];
            b += x[x0 + i] * x[x0 + i - t1b];
        }
        xy = 0.5 * (a + b);
        yy = 0.5 * (yy_lookup[t1] + yy_lookup[t1b]);
        let g1 = pitch_gain(xy, xx, yy);
        let d = (t1 as i64 - prev_period as i64).abs();
        let cont = if d <= 1 {
            prev_gain
        } else if d <= 2 && 5 * k * k < t00 {
            0.5 * prev_gain
        } else {
            0.0
        };
        let max = |a: f32, b: f32| if a > b { a } else { b };
        let mut thresh = max(0.3, 0.7 * g0 - cont);
        // (against a very short period: short-term correlation gives false positives)
        if t1 < 3 * minperiod {
            thresh = max(0.4, 0.85 * g0 - cont);
        } else if t1 < 2 * minperiod {
            thresh = max(0.5, 0.9 * g0 - cont);
        }
        if g1 > thresh {
            best_xy = xy;
            best_yy = yy;
            t = t1;
            g = g1;
        }
    }
    best_xy = if 0.0 > best_xy { 0.0 } else { best_xy };
    let mut pg = if best_yy <= best_xy {
        1.0
    } else {
        best_xy / (best_yy + 1.0)
    };
    let mut xc = [0.0f32; 3];
    for (k, c) in xc.iter_mut().enumerate() {
        let lag = t + k - 1;
        let mut s = 0.0f32;
        for i in 0..n {
            s += x[x0 + i] * x[x0 + i - lag];
        }
        *c = s;
    }
    let offset: i64 = if (xc[2] - xc[0]) > 0.7 * (xc[1] - xc[0]) {
        1
    } else if (xc[0] - xc[2]) > 0.7 * (xc[1] - xc[2]) {
        -1
    } else {
        0
    };
    if pg > g {
        pg = g;
    }
    *t0 = ((2 * t as i64 + offset) as usize).max(minperiod0);
    pg
}
