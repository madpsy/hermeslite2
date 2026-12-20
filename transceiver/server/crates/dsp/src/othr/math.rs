//! The canceller's own arithmetic: sin, cos and atan to double precision, and its radix-2 FFT. Its own rather than
//! the library's so the results are the reference's bit for bit (`othr.cpp` brings its own, having no libc).

pub(super) const PI: f64 = std::f64::consts::PI;

/// sin and cos to ~1e-13: reduced to [-pi/4, pi/4], then Taylor. (pi/2 in two parts, as the reference writes them.)
#[allow(clippy::excessive_precision)]
pub(super) fn sincos(x: f64) -> (f64, f64) {
    let k = (x * (2.0 / PI) + 0.5).floor();
    let r = (x - k * 1.57079632673412561417e+00) - k * 6.07710050650619224932e-11;
    let r2 = r * r;
    let sn = r
        * (1.0
            + r2 * (-1.0 / 6.0
                + r2 * (1.0 / 120.0
                    + r2 * (-1.0 / 5040.0
                        + r2 * (1.0 / 362880.0 + r2 * (-1.0 / 39916800.0 + r2 * (1.0 / 6227020800.0)))))));
    let cs = 1.0
        + r2 * (-0.5
            + r2 * (1.0 / 24.0
                + r2 * (-1.0 / 720.0
                    + r2 * (1.0 / 40320.0
                        + r2 * (-1.0 / 3628800.0 + r2 * (1.0 / 479001600.0 + r2 * (-1.0 / 87178291200.0)))))));
    match (k as i64) & 3 {
        0 => (sn, cs),
        1 => (cs, -sn),
        2 => (-sn, -cs),
        _ => (-cs, sn),
    }
}

fn atan(mut x: f64) -> f64 {
    // |x| <= 1 on entry. Two half-angle steps bring it under 0.25.
    for _ in 0..2 {
        x = x / (1.0 + (1.0 + x * x).sqrt());
    }
    let x2 = x * x;
    let a = x
        * (1.0
            + x2 * (-1.0 / 3.0
                + x2 * (1.0 / 5.0
                    + x2 * (-1.0 / 7.0
                        + x2 * (1.0 / 9.0 + x2 * (-1.0 / 11.0 + x2 * (1.0 / 13.0 + x2 * (-1.0 / 15.0))))))));
    4.0 * a
}

pub(super) fn atan2(y: f64, x: f64) -> f64 {
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    if x.abs() >= y.abs() {
        let a = atan(y / x);
        return if x > 0.0 {
            a
        } else if y >= 0.0 {
            a + PI
        } else {
            a - PI
        };
    }
    let a = atan(x / y);
    if y > 0.0 { PI / 2.0 - a } else { -PI / 2.0 - a }
}

pub(super) fn pow2_at_least(v: f64) -> i32 {
    let mut n = 1i32;
    while (n as f64) < v {
        n *= 2;
    }
    n
}

/// Radix-2, split real/imaginary, twiddles stored contiguously per stage (the stage with half-size h starts at
/// h − 1).
pub(super) struct Fft {
    n: usize,
    rev: Vec<u32>,
    twr: Vec<f32>,
    twi: Vec<f32>,
}

impl Fft {
    pub(super) fn new(size: i32) -> Fft {
        let n = size as usize;
        let mut bits = 0;
        while (1usize << bits) < n {
            bits += 1;
        }
        let rev = (0..n as u32)
            .map(|i| {
                let (mut x, mut y) = (i, 0u32);
                for _ in 0..bits {
                    y = (y << 1) | (x & 1);
                    x >>= 1;
                }
                y
            })
            .collect();
        let (mut twr, mut twi) = (vec![0f32; n], vec![0f32; n]);
        let mut h = 1;
        while h < n {
            for j in 0..h {
                let (s, c) = sincos(-PI * j as f64 / h as f64);
                twr[h - 1 + j] = c as f32;
                twi[h - 1 + j] = s as f32;
            }
            h *= 2;
        }
        Fft { n, rev, twr, twi }
    }

    pub(super) fn forward(&self, re: &mut [f32], im: &mut [f32]) {
        let n = self.n;
        let (re, im) = (&mut re[..n], &mut im[..n]);
        for (i, &j) in self.rev.iter().enumerate() {
            let j = j as usize;
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut h = 1;
        while h < n {
            let tr = &self.twr[h - 1..2 * h - 1];
            let ti = &self.twi[h - 1..2 * h - 1];
            let mut i = 0;
            while i < n {
                let (ar, br) = re[i..i + 2 * h].split_at_mut(h);
                let (ai, bi) = im[i..i + 2 * h].split_at_mut(h);
                for j in 0..h {
                    let xr = br[j] * tr[j] - bi[j] * ti[j];
                    let xi = br[j] * ti[j] + bi[j] * tr[j];
                    br[j] = ar[j] - xr;
                    bi[j] = ai[j] - xi;
                    ar[j] += xr;
                    ai[j] += xi;
                }
                i += 2 * h;
            }
            h *= 2;
        }
    }

    /// Unscaled inverse: the forward transform with the parts swapped.
    pub(super) fn inverse(&self, re: &mut [f32], im: &mut [f32]) {
        self.forward(im, re);
    }
}

/// A complex ring written twice, a ring's length apart, so any run of up to `size` samples reads as one contiguous
/// slice.
pub(super) struct CRing {
    re: Vec<f32>,
    im: Vec<f32>,
    size: u32,
    mask: u32,
}

impl CRing {
    pub(super) fn new(n: i32) -> CRing {
        let size = n as u32;
        CRing { re: vec![0.0; 2 * n as usize], im: vec![0.0; 2 * n as usize], size, mask: size - 1 }
    }

    #[inline]
    pub(super) fn put(&mut self, i: i64, r: f32, m: f32) {
        let k = (i as u32 & self.mask) as usize;
        let s = self.size as usize;
        self.re[k] = r;
        self.re[k + s] = r;
        self.im[k] = m;
        self.im[k + s] = m;
    }

    #[inline]
    pub(super) fn r(&self, i: i64) -> &[f32] {
        &self.re[(i as u32 & self.mask) as usize..]
    }

    #[inline]
    pub(super) fn m(&self, i: i64) -> &[f32] {
        &self.im[(i as u32 & self.mask) as usize..]
    }

    #[inline]
    pub(super) fn at(&self, i: i64) -> (f32, f32) {
        let k = (i as u32 & self.mask) as usize;
        (self.re[k], self.im[k])
    }
}

/// k-th smallest of v[0..n), destroying v.
pub(super) fn select_kth(v: &mut [f32], n: i32, k: i32) -> f32 {
    let (mut lo, mut hi) = (0i32, n - 1);
    while lo < hi {
        let pivot = v[((lo + hi) / 2) as usize];
        let (mut i, mut j) = (lo, hi);
        while i <= j {
            while v[i as usize] < pivot {
                i += 1;
            }
            while v[j as usize] > pivot {
                j -= 1;
            }
            if i <= j {
                v.swap(i as usize, j as usize);
                i += 1;
                j -= 1;
            }
        }
        if k <= j {
            hi = j;
        } else if k >= i {
            lo = i;
        } else {
            break;
        }
    }
    v[k as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sincos_and_atan2_are_accurate() {
        for i in -2000..2000 {
            let x = i as f64 * 0.0137;
            let (s, c) = sincos(x);
            assert!((s - x.sin()).abs() < 1e-12 && (c - x.cos()).abs() < 1e-12, "{x}");
            let (y, x2) = (x.sin() * 3.0, (x * 0.7).cos() - 0.2);
            assert!((atan2(y, x2) - y.atan2(x2)).abs() < 1e-12, "{y} {x2}");
        }
        assert_eq!(atan2(0.0, 0.0), 0.0);
    }

    #[test]
    fn fft_matches_a_dft_and_inverts() {
        let n = 64;
        let f = Fft::new(n);
        let re0: Vec<f32> = (0..n).map(|i| ((i * 7 % 13) as f32 - 6.0) / 7.0).collect();
        let im0: Vec<f32> = (0..n).map(|i| ((i * 5 % 11) as f32 - 5.0) / 9.0).collect();
        let (mut re, mut im) = (re0.clone(), im0.clone());
        f.forward(&mut re, &mut im);
        for k in 0..n as usize {
            let (mut sr, mut si) = (0f64, 0f64);
            for t in 0..n as usize {
                let a = -2.0 * std::f64::consts::PI * (k * t) as f64 / n as f64;
                sr += re0[t] as f64 * a.cos() - im0[t] as f64 * a.sin();
                si += re0[t] as f64 * a.sin() + im0[t] as f64 * a.cos();
            }
            assert!((re[k] as f64 - sr).abs() < 1e-4 && (im[k] as f64 - si).abs() < 1e-4);
        }
        f.inverse(&mut re, &mut im);
        for t in 0..n as usize {
            assert!((re[t] / n as f32 - re0[t]).abs() < 1e-5 && (im[t] / n as f32 - im0[t]).abs() < 1e-5);
        }
    }

    #[test]
    fn select_kth_finds_order_statistics() {
        let v0: Vec<f32> = (0..101).map(|i| ((i * 37) % 101) as f32).collect();
        for k in [0, 1, 20, 50, 99, 100] {
            let mut v = v0.clone();
            assert_eq!(select_kth(&mut v, 101, k), k as f32);
        }
    }
}
