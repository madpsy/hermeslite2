//! The FM discriminator (SSTV Next's demod.c): the audio mixed down to complex baseband around a centre frequency,
//! low-pass filtered (a Blackman-windowed sinc) and the phase difference between neighbouring samples taken as the
//! frequency. Streaming: one sample in, the frequency out `delay()` samples late.
//!
//! The arithmetic keeps the original's single and double precision where it had them (a product of two floats is a
//! float before it's added to a double), so the two give the same bits.

use std::f64::consts::PI;

/// The wide discriminator's centre: the middle of 1200..2300 Hz.
pub const FM_CENTER: f64 = 1750.0;
const FM_CUTOFF: f64 = 1100.0;
/// The narrow modes' (1900 Hz sync .. 2300 Hz white): ±300 Hz around 2100 Hz with an 8 ms filter.
pub const NFM_CENTER: f64 = 2100.0;
const NFM_CUTOFF: f64 = 300.0;
const NFM_LEN: f64 = 0.008;

pub struct FmDemod {
    fs: f64,
    fc: f64,
    h: Vec<f32>,
    /// Doubled delay lines (no modulo in the filter's loop).
    bre: Vec<f32>,
    bim: Vec<f32>,
    pos: usize,
    ph: f64,
    dph: f64,
    pre: f64,
    pim: f64,
}

impl FmDemod {
    /// The wide one (every mode but the narrow ones).
    pub fn new(fs: f64) -> FmDemod {
        let mut n = (fs * 0.005) as usize;
        if n < 15 {
            n = 15;
        }
        FmDemod::with(fs, FM_CENTER, FM_CUTOFF, n | 1)
    }

    /// The narrow modes' (MMSSTV narrow: 1600..2500 Hz).
    pub fn narrow(fs: f64) -> FmDemod {
        let mut n = (fs * NFM_LEN) as usize;
        if n < 15 {
            n = 15;
        }
        FmDemod::with(fs, NFM_CENTER, NFM_CUTOFF, n | 1)
    }

    /// `taps` = 2 × delay + 1.
    pub fn with(fs: f64, center: f64, cutoff: f64, taps: usize) -> FmDemod {
        let n = taps | 1;
        let mut h = vec![0f32; n];
        let (fc, mut sum, m) = (cutoff / fs, 0.0, (n - 1) as f64);
        for (i, hi) in h.iter_mut().enumerate() {
            let k = i as f64 - m / 2.0;
            let s = if k == 0.0 { 2.0 * fc } else { (2.0 * PI * fc * k).sin() / (PI * k) };
            let w = 0.42 - 0.5 * (2.0 * PI * i as f64 / m).cos() + 0.08 * (4.0 * PI * i as f64 / m).cos();
            *hi = (s * w) as f32;
            sum += s * w;
        }
        for hi in h.iter_mut() {
            *hi = (*hi as f64 / sum) as f32;
        }
        FmDemod {
            fs,
            fc: center,
            h,
            bre: vec![0.0; 2 * n],
            bim: vec![0.0; 2 * n],
            pos: 0,
            ph: 0.0,
            dph: 2.0 * PI * center / fs,
            pre: 1.0,
            pim: 0.0,
        }
    }

    pub fn center(&self) -> f64 {
        self.fc
    }

    pub fn delay(&self) -> usize {
        (self.h.len() - 1) / 2
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let (c, s) = (self.ph.cos(), self.ph.sin());
        self.ph += self.dph;
        if self.ph > 2.0 * PI {
            self.ph -= 2.0 * PI;
        }
        let n = self.h.len();
        self.pos = if self.pos == 0 { n } else { self.pos } - 1;
        let (re, im) = ((x as f64 * c) as f32, (-(x as f64) * s) as f32);
        self.bre[self.pos] = re;
        self.bre[self.pos + n] = re;
        self.bim[self.pos] = im;
        self.bim[self.pos + n] = im;
        let (br, bi) = (&self.bre[self.pos..self.pos + n], &self.bim[self.pos..self.pos + n]);
        let (mut yr, mut yi) = (0.0f64, 0.0f64);
        for i in 0..n {
            yr += (self.h[i] * br[i]) as f64;
            yi += (self.h[i] * bi[i]) as f64;
        }
        // (y[n] · conj(y[n-1]))
        let dr = yr * self.pre + yi * self.pim;
        let di = yi * self.pre - yr * self.pim;
        self.pre = yr;
        self.pim = yi;
        (self.fc + di.atan2(dr) * self.fs / (2.0 * PI)) as f32
    }

    /// The filtered complex baseband of the sample just processed.
    pub fn baseband(&self) -> (f32, f32) {
        (self.pre as f32, self.pim as f32)
    }
}

/// A whole buffer to its frequencies, the delay taken out; and its baseband (re, im a sample).
pub fn demod_buffer(mut d: FmDemod, x: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let n = x.len();
    let dl = d.delay();
    let mut f = vec![0f32; n];
    let mut y = vec![0f32; 2 * n];
    for i in 0..n + dl {
        let v = d.process(if i < n { x[i] } else { 0.0 });
        if i >= dl && i - dl < n {
            let j = i - dl;
            f[j] = v;
            let (re, im) = d.baseband();
            y[2 * j] = re;
            y[2 * j + 1] = im;
        }
    }
    (f, y)
}
