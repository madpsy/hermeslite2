//! The fractional-delay interpolator that puts B's samples at A's instants.

use num_complex::Complex32 as C32;
use std::f64::consts::PI;

pub const TAPS: usize = 32;
pub const HALF: usize = TAPS / 2;

/// A Kaiser-windowed sinc (β 8), 32 taps: flat to about 0.42 fs, its stop band ~80 dB down. Both radios sample at one
/// rate, so the fraction of a sample between their instants stays put: the taps are worked out for one fraction and
/// kept until it changes.
#[derive(Clone)]
pub struct Interp {
    frac: f64,
    h: [f32; TAPS],
}

impl Default for Interp {
    fn default() -> Interp {
        Interp::new()
    }
}

impl Interp {
    pub fn new() -> Interp {
        let mut i = Interp { frac: f64::NAN, h: [0.0; TAPS] };
        i.set(0.0);
        i
    }

    /// The taps for the value at `i + frac` (0 ≤ frac < 1): tap j multiplies sample `i − (HALF − 1) + j`. At a whole
    /// sample they are exactly that sample.
    pub fn taps(frac: f64) -> [f64; TAPS] {
        let mut h = [0f64; TAPS];
        if frac == 0.0 {
            h[HALF - 1] = 1.0;
            return h;
        }
        fn bessel_i0(x: f64) -> f64 {
            let (mut s, mut t) = (1.0, 1.0);
            for k in 1..60 {
                t *= (x / 2.0 / k as f64).powi(2);
                s += t;
                if t < s * 1e-17 {
                    break;
                }
            }
            s
        }
        let beta = 8.0;
        let i0b = bessel_i0(beta);
        for (j, hj) in h.iter_mut().enumerate() {
            let x = (j as f64 - (HALF as f64 - 1.0)) - frac;
            let sinc = if x.abs() < 1e-12 { 1.0 } else { (PI * x).sin() / (PI * x) };
            let r = x / HALF as f64;
            let win = if r.abs() >= 1.0 { 0.0 } else { bessel_i0(beta * (1.0 - r * r).sqrt()) / i0b };
            *hj = sinc * win;
        }
        // (unit gain at 0 Hz)
        let sum: f64 = h.iter().sum();
        h.iter_mut().for_each(|x| *x /= sum);
        h
    }

    /// Use the fraction `frac` (worked out afresh only when it changed).
    pub fn set(&mut self, frac: f64) {
        if frac == self.frac {
            return;
        }
        self.frac = frac;
        let h = Interp::taps(frac);
        for (d, s) in self.h.iter_mut().zip(h) {
            *d = s as f32;
        }
    }

    /// The value at `HALF − 1 + frac` samples into `x` (32 samples).
    #[inline]
    pub fn apply(&self, x: &[C32]) -> C32 {
        let x = &x[..TAPS];
        let (mut re, mut im) = (0f32, 0f32);
        for (s, &c) in x.iter().zip(&self.h) {
            re += s.re * c;
            im += s.im * c;
        }
        C32::new(re, im)
    }
}
