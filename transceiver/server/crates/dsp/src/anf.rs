//! The automatic notch: a leaky normalised LMS predictor on the demodulated audio. What it can predict across its
//! decorrelation delay (a steady carrier's beat note) it subtracts; what it can't (speech, noise) passes. It finds
//! and follows heterodynes by itself, several at once, which manual notches can't.
//!
//! Ported from WDSP's `anf.c`: Copyright (C) 2012, 2013 Warren Pratt, NR0V, GPL-2.0-or-later. The adaptive leakage
//! (`lidx`) and the constants are WDSP's receive defaults: 64 taps, 16 samples of delay, 2μ = 1e-4, γ = 0.1.

const DLINE: usize = 2048;
const MASK: usize = DLINE - 1;

pub struct Anf {
    n_taps: usize,
    delay: usize,
    two_mu: f64,
    gamma: f64,
    lidx: f64,
    lidx_min: f64,
    lidx_max: f64,
    ngamma: f64,
    den_mult: f64,
    lincr: f64,
    ldecr: f64,
    d: Vec<f64>,
    w: Vec<f64>,
    in_idx: usize,
}

impl Default for Anf {
    fn default() -> Self {
        Anf::new(64, 16, 1e-4, 0.1)
    }
}

impl Anf {
    pub fn new(n_taps: usize, delay: usize, two_mu: f64, gamma: f64) -> Anf {
        assert!(n_taps + delay < DLINE);
        Anf {
            n_taps,
            delay,
            two_mu,
            gamma,
            lidx: 1.0,
            lidx_min: 0.0,
            lidx_max: 200.0,
            ngamma: 6.25e-12,
            den_mult: 6.25e-10,
            lincr: 1.0,
            ldecr: 3.0,
            d: vec![0.0; DLINE],
            w: vec![0.0; DLINE],
            in_idx: 0,
        }
    }

    /// Start again (a retune or a mode change: the old notes are gone).
    pub fn flush(&mut self) {
        self.d.iter_mut().for_each(|v| *v = 0.0);
        self.w.iter_mut().for_each(|v| *v = 0.0);
        self.in_idx = 0;
    }

    /// In place, on mono audio.
    pub fn process(&mut self, x: &mut [f32]) {
        for v in x.iter_mut() {
            self.d[self.in_idx] = *v as f64;
            let mut y = 0.0;
            let mut sigma = 0.0;
            for j in 0..self.n_taps {
                let dv = self.d[(self.in_idx + j + self.delay) & MASK];
                y += self.w[j] * dv;
                sigma += dv * dv;
            }
            let inv_sigp = 1.0 / (sigma + 1e-10);
            let input = self.d[self.in_idx];
            let error = input - y;
            *v = error as f32;
            let nel = (error * (1.0 - self.two_mu * sigma * inv_sigp)).abs();
            let nev = (input - (1.0 - self.two_mu * self.ngamma) * y - self.two_mu * error * sigma * inv_sigp).abs();
            if nev < nel {
                self.lidx = (self.lidx + self.lincr).min(self.lidx_max);
            } else {
                self.lidx = (self.lidx - self.ldecr).max(self.lidx_min);
            }
            self.ngamma = self.gamma * self.lidx.powi(4) * self.den_mult;
            let c0 = 1.0 - self.two_mu * self.ngamma;
            let c1 = self.two_mu * error * inv_sigp;
            for j in 0..self.n_taps {
                let dv = self.d[(self.in_idx + j + self.delay) & MASK];
                self.w[j] = c0 * self.w[j] + c1 * dv;
            }
            self.in_idx = (self.in_idx + MASK) & MASK;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const FS: f64 = 48_000.0;

    fn noise(n: usize, sigma: f64, mut seed: u64) -> Vec<f64> {
        let mut u = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        (0..n).map(|_| sigma * (-2.0 * u().ln()).sqrt() * (TAU * u()).cos()).collect()
    }

    /// Power of `a` over the last half, dB.
    fn db(a: &[f32]) -> f64 {
        let h = &a[a.len() / 2..];
        10.0 * (h.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / h.len() as f64).log10()
    }

    #[test]
    fn heterodynes_go_and_noise_stays() {
        // Two beat notes 20 dB over the noise, at levels the demodulator gives before the AGC.
        let n = 5 * 48_000;
        let s = 1e-3;
        let nz = noise(n, s / 10.0, 21);
        let tones: Vec<f64> = (0..n)
            .map(|i| s * ((TAU * 1_000.0 * i as f64 / FS).sin() + 0.7 * (TAU * 2_350.0 * i as f64 / FS + 1.0).sin()))
            .collect();
        let mut x: Vec<f32> = tones.iter().zip(&nz).map(|(t, z)| (t + z) as f32).collect();
        let mut anf = Anf::default();
        anf.process(&mut x);
        // What's left of the tones: the output less the noise (which it doesn't predict, so passes nearly as is).
        let noise_only: Vec<f32> = nz.iter().map(|&v| v as f32).collect();
        let resid: Vec<f32> = x.iter().zip(&noise_only).map(|(a, b)| a - b).collect();
        let (t_in, t_out) = (db(&tones.iter().map(|&v| v as f32).collect::<Vec<_>>()), db(&resid));
        assert!(t_in - t_out > 25.0, "tones down only {:.1} dB", t_in - t_out);
        // The noise through it on its own: within 1.5 dB.
        let mut z = noise_only.clone();
        let mut anf = Anf::default();
        anf.process(&mut z);
        assert!((db(&z) - db(&noise_only)).abs() < 1.5, "noise changed {:.2} dB", db(&z) - db(&noise_only));
    }

    #[test]
    fn it_follows_a_tone_that_moves() {
        let n = 4 * 48_000;
        let s = 1e-3;
        let mut x: Vec<f32> = (0..n)
            .map(|i| {
                let f = if i < n / 2 { 800.0 } else { 1_700.0 };
                (s * (TAU * f * i as f64 / FS).sin()) as f32
            })
            .collect();
        let mut anf = Anf::default();
        anf.process(&mut x);
        // The last half second of each tone: well down.
        let tail = |a: &[f32]| 10.0 * (a.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / a.len() as f64).log10();
        let full = 10.0 * (s * s / 2.0).log10();
        assert!(full - tail(&x[n / 2 - 24_000..n / 2]) > 25.0);
        assert!(full - tail(&x[n - 24_000..]) > 25.0);
    }
}
