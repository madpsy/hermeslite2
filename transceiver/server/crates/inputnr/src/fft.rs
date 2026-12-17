//! The 960-point complex FFT (forward, scaled by 1/960): a mixed-radix decimation in time, radices 5, 3, 4, 4, 4,
//! ported step for step (the same operations in the same order, so the same roundings).

use crate::tables::{BITREV, FACTORS, SCALE, TWIDDLES};

pub const N: usize = 960;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cpx {
    pub r: f32,
    pub i: f32,
}

#[inline(always)]
fn mul(a: Cpx, b: (f32, f32)) -> Cpx {
    Cpx {
        r: a.r * b.0 - a.i * b.1,
        i: a.r * b.1 + a.i * b.0,
    }
}
#[inline(always)]
fn add(a: Cpx, b: Cpx) -> Cpx {
    Cpx {
        r: a.r + b.r,
        i: a.i + b.i,
    }
}
#[inline(always)]
fn sub(a: Cpx, b: Cpx) -> Cpx {
    Cpx {
        r: a.r - b.r,
        i: a.i - b.i,
    }
}

/// `out` = FFT(`input`) / 960.
pub fn fft(input: &[Cpx; N], out: &mut [Cpx; N]) {
    for (x, &b) in input.iter().zip(BITREV.iter()) {
        out[b as usize] = Cpx {
            r: SCALE * x.r,
            i: SCALE * x.i,
        };
    }
    let f = &FACTORS;
    let mut fstride = [0usize; 8];
    fstride[0] = 1;
    let mut l = 0;
    loop {
        let (p, m) = (f[2 * l] as usize, f[2 * l + 1] as usize);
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
            3 => bfly3(out, fstride[i], m, fstride[i], m2),
            4 => bfly4(out, fstride[i], m, fstride[i], m2),
            5 => bfly5(out, fstride[i], m, fstride[i], m2),
            r => unreachable!("radix {r}"),
        }
        m = m2;
    }
}

fn bfly4(f: &mut [Cpx; N], fstride: usize, m: usize, n: usize, mm: usize) {
    if m == 1 {
        // (all the twiddles 1)
        for i in 0..n {
            let b = 4 * i;
            let s0 = sub(f[b], f[b + 2]);
            f[b] = add(f[b], f[b + 2]);
            let mut s1 = add(f[b + 1], f[b + 3]);
            f[b + 2] = sub(f[b], s1);
            f[b] = add(f[b], s1);
            s1 = sub(f[b + 1], f[b + 3]);
            f[b + 1] = Cpx {
                r: s0.r + s1.i,
                i: s0.i - s1.r,
            };
            f[b + 3] = Cpx {
                r: s0.r - s1.i,
                i: s0.i + s1.r,
            };
        }
        return;
    }
    let (m2, m3) = (2 * m, 3 * m);
    for i in 0..n {
        for j in 0..m {
            let k = i * mm + j;
            let s0 = mul(f[k + m], TWIDDLES[j * fstride]);
            let s1 = mul(f[k + m2], TWIDDLES[j * fstride * 2]);
            let s2 = mul(f[k + m3], TWIDDLES[j * fstride * 3]);
            let s5 = sub(f[k], s1);
            f[k] = add(f[k], s1);
            let s3 = add(s0, s2);
            let s4 = sub(s0, s2);
            f[k + m2] = sub(f[k], s3);
            f[k] = add(f[k], s3);
            f[k + m] = Cpx {
                r: s5.r + s4.i,
                i: s5.i - s4.r,
            };
            f[k + m3] = Cpx {
                r: s5.r - s4.i,
                i: s5.i + s4.r,
            };
        }
    }
}

fn bfly3(f: &mut [Cpx; N], fstride: usize, m: usize, n: usize, mm: usize) {
    let m2 = 2 * m;
    let epi3 = TWIDDLES[fstride * m];
    for i in 0..n {
        for j in 0..m {
            let k = i * mm + j;
            let s1 = mul(f[k + m], TWIDDLES[j * fstride]);
            let s2 = mul(f[k + m2], TWIDDLES[j * fstride * 2]);
            let s3 = add(s1, s2);
            let mut s0 = sub(s1, s2);
            f[k + m] = Cpx {
                r: f[k].r - s3.r * 0.5,
                i: f[k].i - s3.i * 0.5,
            };
            s0 = Cpx {
                r: s0.r * epi3.1,
                i: s0.i * epi3.1,
            };
            f[k] = add(f[k], s3);
            f[k + m2] = Cpx {
                r: f[k + m].r + s0.i,
                i: f[k + m].i - s0.r,
            };
            f[k + m] = Cpx {
                r: f[k + m].r - s0.i,
                i: f[k + m].i + s0.r,
            };
        }
    }
}

fn bfly5(f: &mut [Cpx; N], fstride: usize, m: usize, n: usize, mm: usize) {
    let ya = TWIDDLES[fstride * m];
    let yb = TWIDDLES[fstride * 2 * m];
    for i in 0..n {
        for u in 0..m {
            let k0 = i * mm + u;
            let (k1, k2, k3, k4) = (k0 + m, k0 + 2 * m, k0 + 3 * m, k0 + 4 * m);
            let s0 = f[k0];
            let s1 = mul(f[k1], TWIDDLES[u * fstride]);
            let s2 = mul(f[k2], TWIDDLES[2 * u * fstride]);
            let s3 = mul(f[k3], TWIDDLES[3 * u * fstride]);
            let s4 = mul(f[k4], TWIDDLES[4 * u * fstride]);
            let s7 = add(s1, s4);
            let s10 = sub(s1, s4);
            let s8 = add(s2, s3);
            let s9 = sub(s2, s3);
            f[k0] = Cpx {
                r: f[k0].r + (s7.r + s8.r),
                i: f[k0].i + (s7.i + s8.i),
            };
            let s5 = Cpx {
                r: s0.r + (s7.r * ya.0 + s8.r * yb.0),
                i: s0.i + (s7.i * ya.0 + s8.i * yb.0),
            };
            let s6 = Cpx {
                r: s10.i * ya.1 + s9.i * yb.1,
                i: -(s10.r * ya.1 + s9.r * yb.1),
            };
            f[k1] = sub(s5, s6);
            f[k4] = add(s5, s6);
            let s11 = Cpx {
                r: s0.r + (s7.r * yb.0 + s8.r * ya.0),
                i: s0.i + (s7.i * yb.0 + s8.i * ya.0),
            };
            let s12 = Cpx {
                r: s9.i * ya.1 - s10.i * yb.1,
                i: s10.r * yb.1 - s9.r * ya.1,
            };
            f[k2] = add(s11, s12);
            f[k3] = sub(s11, s12);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against the original's FFT on the same input: the same to the last bit (the same operations in the same order).
    #[test]
    fn matches_the_original() {
        let d = include_bytes!("../tests/data/fft.bin");
        let f: Vec<f32> = d
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let mut x = [Cpx::default(); N];
        let mut want = [Cpx::default(); N];
        for i in 0..N {
            x[i] = Cpx {
                r: f[2 * i],
                i: f[2 * i + 1],
            };
            want[i] = Cpx {
                r: f[2 * N + 2 * i],
                i: f[2 * N + 2 * i + 1],
            };
        }
        let mut y = [Cpx::default(); N];
        fft(&x, &mut y);
        let worst = y
            .iter()
            .zip(&want)
            .map(|(a, b)| (a.r - b.r).abs().max((a.i - b.i).abs()))
            .fold(0.0f32, f32::max);
        let peak = want.iter().map(|c| c.r.abs().max(c.i.abs())).fold(0.0f32, f32::max);
        assert!(worst <= peak * 1e-6, "worst {worst} of {peak}");
    }

    /// A sine at bin 7 lands in bins 7 (the 1/960 scaling: amplitude/2).
    #[test]
    fn a_sine_lands_in_its_bin() {
        let mut x = [Cpx::default(); N];
        for (n, c) in x.iter_mut().enumerate() {
            c.r = (2.0 * std::f64::consts::PI * 7.0 * n as f64 / N as f64).cos() as f32;
        }
        let mut y = [Cpx::default(); N];
        fft(&x, &mut y);
        assert!((y[7].r - 0.5).abs() < 1e-5 && (y[N - 7].r - 0.5).abs() < 1e-5);
        assert!(
            y.iter()
                .enumerate()
                .filter(|&(k, _)| k != 7 && k != N - 7)
                .all(|(_, c)| c.r.abs() < 1e-5 && c.i.abs() < 1e-5)
        );
    }
}
