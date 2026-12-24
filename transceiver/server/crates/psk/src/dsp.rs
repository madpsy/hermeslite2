//! The receiver's signal processing pieces: complex samples, the mixer and decimator, the symbol filter.

use std::f64::consts::PI;

/// Samples a symbol after decimation.
pub const SPS: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C {
    pub re: f32,
    pub im: f32,
}

impl C {
    pub fn new(re: f32, im: f32) -> C {
        C { re, im }
    }
    pub fn conj(self) -> C {
        C { re: self.re, im: -self.im }
    }
    pub fn norm(self) -> f32 {
        self.re * self.re + self.im * self.im
    }
    pub fn arg(self) -> f32 {
        self.im.atan2(self.re)
    }
    pub fn turn(angle: f64) -> C {
        let (s, c) = angle.sin_cos();
        C { re: c as f32, im: s as f32 }
    }
    /// Turned by `k` quarter turns.
    pub fn quarters(self, k: u8) -> C {
        match k & 3 {
            0 => self,
            1 => C::new(-self.im, self.re),
            2 => C::new(-self.re, -self.im),
            _ => C::new(self.im, -self.re),
        }
    }
}

impl std::ops::Mul for C {
    type Output = C;
    fn mul(self, o: C) -> C {
        C { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
}
impl std::ops::Add for C {
    type Output = C;
    fn add(self, o: C) -> C {
        C { re: self.re + o.re, im: self.im + o.im }
    }
}
impl std::ops::Mul<f32> for C {
    type Output = C;
    fn mul(self, k: f32) -> C {
        C { re: self.re * k, im: self.im * k }
    }
}

/// A low-pass FIR (Kaiser, 70 dB down from `stop`, flat to `pass`; cycles a sample), its gain at 0 Hz 1.
fn low_pass(pass: f64, stop: f64) -> Vec<f32> {
    let beta = 6.76;
    let n = (62.0 / (2.285 * 2.0 * PI * (stop - pass))).ceil() as usize | 1;
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..30 {
            term *= (x / (2.0 * k as f64)).powi(2);
            sum += term;
        }
        sum
    };
    let fc = (pass + stop) / 2.0;
    let mid = (n - 1) as f64 / 2.0;
    let h: Vec<f64> = (0..n)
        .map(|i| {
            let t = i as f64 - mid;
            let sinc = if t == 0.0 { 2.0 * fc } else { (2.0 * PI * fc * t).sin() / (PI * t) };
            let w = 1.0 - (t / (mid + 1.0)).powi(2);
            sinc * bessel(beta * w.sqrt()) / bessel(beta)
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter().map(|v| (v / sum) as f32).collect()
}

/// Real audio mixed down from a frequency and decimated to [`SPS`] samples a symbol.
#[derive(Clone)]
pub struct Front {
    taps: Vec<f32>,
    /// The mixed samples, each kept twice, so a run of them is always in one piece.
    line: Vec<C>,
    at: usize,
    every: usize,
    due: usize,
    phase: f64,
    step: f64,
    rate: f64,
}

impl Front {
    /// `rate` must be a whole number of times 16 × `baud`.
    pub fn new(rate: u32, baud: f64, hz: f64) -> Front {
        let every = (rate as f64 / (SPS as f64 * baud)).round() as usize;
        let r = rate as f64;
        let taps = low_pass(1.8 * baud / r, (SPS as f64 - 1.8) * baud / r);
        let line = vec![C::default(); taps.len() * 2];
        Front { taps, line, at: 0, every, due: every, phase: 0.0, step: hz / r, rate: r }
    }

    pub fn set_hz(&mut self, hz: f64) {
        self.step = hz / self.rate;
    }

    pub fn hz(&self) -> f64 {
        self.step * self.rate
    }

    /// One audio sample in; a decimated one out when it's due.
    pub fn push(&mut self, x: f32) -> Option<C> {
        let n = self.taps.len();
        self.at = if self.at == 0 { n - 1 } else { self.at - 1 };
        let m = C::turn(-2.0 * PI * self.phase) * x;
        self.phase += self.step;
        self.phase -= self.phase.floor();
        self.line[self.at] = m;
        self.line[self.at + n] = m;
        self.due -= 1;
        if self.due > 0 {
            return None;
        }
        self.due = self.every;
        Some(dot(&self.taps, &self.line[self.at..self.at + n]))
    }
}

/// A real filter over complex samples (both ways round alike: they're symmetrical).
pub fn dot(taps: &[f32], x: &[C]) -> C {
    let (mut re, mut im) = (0f32, 0f32);
    for (h, v) in taps.iter().zip(x) {
        re += h * v.re;
        im += h * v.im;
    }
    C { re, im }
}

/// The length either side of the symbol filter's middle, samples.
const HALF: usize = 3 * SPS;

/// The symbol filter: read at a symbol's middle, it gives that symbol with the least error from its neighbours, the
/// noise, and other stations beside it (the linear least-squares receiver for the pulse the transmitter shapes, for
/// a signal some way over the noise with others 45 Hz and more away, scaled to the speed).
pub fn symbol_filter() -> Vec<f32> {
    let n = 2 * HALF + 1;
    let sps = SPS as f64;
    let pulse = |t: f64| if t.abs() < sps { 0.5 + 0.5 * (PI * t / sps).cos() } else { 0.0 };
    // The pulse train's correlation at each lag (its phases random), for the stations beside it.
    let own: Vec<f64> =
        (0..n).map(|d| (-32..=32).map(|t| pulse(t as f64) * pulse((t + d as i32) as f64)).sum::<f64>() / sps).collect();
    let (noise, beside) = (NOISE, BESIDE);
    let other: Vec<f64> = (0..n)
        .map(|d| {
            // (centred from 1.45 to 8 times the speed away, either side)
            let mean: f64 =
                (0..=60).map(|k| (2.0 * PI * (1.45 + 6.55 * k as f64 / 60.0) * d as f64 / sps).cos()).sum::<f64>()
                    / 61.0;
            beside * own[d] * mean
        })
        .collect();
    let mut m = vec![vec![0f64; n + 1]; n];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().take(n).enumerate() {
            let (a, b) = (i as f64 - HALF as f64, j as f64 - HALF as f64);
            *v = (-5..=5).map(|k| pulse(a - k as f64 * sps) * pulse(b - k as f64 * sps)).sum::<f64>()
                + other[i.abs_diff(j)]
                + if i == j { noise } else { 0.0 };
        }
        row[n] = pulse(i as f64 - HALF as f64);
    }
    // (positive definite: elimination without pivoting is safe)
    for i in 0..n {
        let (head, rest) = m.split_at_mut(i + 1);
        let p = &head[i];
        for r in rest {
            let f = r[i] / p[i];
            for (v, u) in r[i..].iter_mut().zip(&p[i..]) {
                *v -= f * u;
            }
        }
    }
    let mut h = vec![0f64; n];
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n).map(|j| m[i][j] * h[j]).sum();
        h[i] = (m[i][n] - s) / m[i][i];
    }
    let gain: f64 = h.iter().enumerate().map(|(i, v)| v * pulse(i as f64 - HALF as f64)).sum();
    h.iter().map(|v| (v / gain) as f32).collect()
}

/// How much power a symbol filter lets by from the symbols beside its own.
pub fn blur(taps: &[f32]) -> f32 {
    let sps = SPS as f64;
    let through = |k: i32| -> f64 {
        let at = |i: usize| i as f64 - HALF as f64 - k as f64 * sps;
        let pulse = |t: f64| if t.abs() < sps { 0.5 + 0.5 * (PI * t / sps).cos() } else { 0.0 };
        taps.iter().enumerate().map(|(i, &h)| h as f64 * pulse(at(i))).sum()
    };
    (-4..=4).filter(|&k| k != 0).map(|k| through(k).powi(2)).sum::<f64>() as f32
}

/// What [`symbol_filter`] is made for: the noise in a sample against a symbol of 1, and the power beside it.
const NOISE: f64 = 1.5;
const BESIDE: f64 = 3.0;

/// The last samples, in one piece whenever asked.
#[derive(Clone)]
pub struct Ring<T: Copy + Default> {
    v: Vec<T>,
    at: usize,
    n: usize,
}

impl<T: Copy + Default> Ring<T> {
    pub fn new(n: usize) -> Ring<T> {
        Ring { v: vec![T::default(); 2 * n], at: 0, n }
    }
    pub fn push(&mut self, x: T) {
        self.v[self.at] = x;
        self.v[self.at + self.n] = x;
        self.at = (self.at + 1) % self.n;
    }
    /// All of them, the oldest first.
    pub fn all(&self) -> &[T] {
        &self.v[self.at..self.at + self.n]
    }
}

/// An in-place FFT (its length a power of two).
pub fn fft(x: &mut [C]) {
    let n = x.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            x.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let w: Vec<C> = (0..len / 2).map(|k| C::turn(-2.0 * PI * k as f64 / len as f64)).collect();
        for c in x.chunks_mut(len) {
            let (a, b) = c.split_at_mut(len / 2);
            for ((u, v), &t) in a.iter_mut().zip(b).zip(&w) {
                let y = *v * t;
                *v = *u + y * -1.0;
                *u = *u + y;
            }
        }
        len <<= 1;
    }
}
