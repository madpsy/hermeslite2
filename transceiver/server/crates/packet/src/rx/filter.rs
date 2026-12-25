//! The filters: their taps as the original works them out, and the convolution.

use super::math::{PI_ISH, cos, sin};

/// Outputs worked out side by side.
const LANES: usize = 16;

/// `out[i]` = the sum over `k` of `taps[k] · x[i + k]`: the original's FIR_filter (the newest sample it sees is the one
/// before `i`'s own). Several outputs go side by side, each adding its products up in the original's order, so every one
/// comes out to the same bit, a vector at a time.
pub fn fir(taps: &[f32], x: &[f32], out: &mut [f32]) {
    let n = taps.len();
    let whole = out.len() - out.len() % LANES;
    let (many, rest) = out.split_at_mut(whole);
    for (j, o) in many.as_chunks_mut::<LANES>().0.iter_mut().enumerate() {
        let x = &x[j * LANES..][..n + LANES - 1];
        let mut acc = [0f32; LANES];
        for (w, &t) in x.array_windows::<LANES>().zip(taps) {
            for (a, w) in acc.iter_mut().zip(w) {
                *a += w * t;
            }
        }
        *o = acc;
    }
    for (o, x) in rest.iter_mut().zip(x[whole..].windows(n)) {
        *o = x.iter().zip(taps).fold(0.0, |a, (x, t)| a + x * t);
    }
}

/// init_BPF: passes `lo` to `hi` Hz.
pub fn band_pass(lo: f32, hi: f32, taps: usize, rate: f32) -> Vec<f32> {
    let last = taps - 1;
    let mid = (last / 2) as f32;
    let pi2 = 2.0 * PI_ISH;
    let (x1, x2) = (pi2 * lo / rate, pi2 * hi / rate);
    let (mut l, mut h) = (vec![0f32; taps], vec![0f32; taps]);
    let (mut acc1, mut acc2) = (0f32, 0f32);
    for i in 0..taps {
        let ham = (0.5 - 0.5 * cos((pi2 * i as f32) / last as f32) as f64) as f32;
        let t = i as f32 - mid;
        (l[i], h[i]) = if t == 0.0 { (x1, x2) } else { (sin(x1 * t) / t, sin(x2 * t) / t) };
        l[i] *= ham;
        h[i] *= ham;
        acc1 += l[i];
        acc2 += h[i];
    }
    for i in 0..taps {
        l[i] /= acc1;
        h[i] = -(h[i] / acc2);
    }
    h[taps / 2] += 1.0;
    let mut out: Vec<f32> = l.iter().zip(&h).map(|(l, h)| -(l + h)).collect();
    out[taps / 2] += 1.0;
    out
}

/// init_LPF: passes up to `width` Hz.
pub fn low_pass(width: f32, taps: usize, rate: f32) -> Vec<f32> {
    let last = taps - 1;
    let mid = (last / 2) as f32;
    let pi2 = 2.0 * PI_ISH;
    let x1 = pi2 * width / rate;
    let mut acc = 0f32;
    let mut out: Vec<f32> = (0..taps)
        .map(|i| {
            let ham = 0.53836f32 - 0.46164f32 * cos(pi2 * i as f32 / last as f32);
            let t = i as f32 - mid;
            let v = if t == 0.0 { x1 } else { sin(x1 * t) / t } * ham;
            acc += v;
            v
        })
        .collect();
    out.iter_mut().for_each(|v| *v /= acc);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Side by side, bit for bit what one at a time gives, whatever the lengths.
    #[test]
    fn many_as_one() {
        let mut seed = 1u32;
        let mut r = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed as i32 >> 8) as f32 * 0.37
        };
        for taps in [1, 16, 128, 256] {
            let t: Vec<f32> = (0..taps).map(|_| r()).collect();
            for n in [0, 1, 15, 16, 17, 512, 1000] {
                let x: Vec<f32> = (0..n + taps).map(|_| r()).collect();
                let mut out = vec![0f32; n];
                fir(&t, &x, &mut out);
                for (i, o) in out.iter().enumerate() {
                    let mut acc = 0f32;
                    for k in 0..taps {
                        acc += t[k] * x[i + k];
                    }
                    assert_eq!(o.to_bits(), acc.to_bits());
                }
            }
        }
    }
}
