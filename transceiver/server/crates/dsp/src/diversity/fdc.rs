//! The combiner: per-bin weights run as an overlap-save filter.

use super::{BAD_AB, YA};
use num_complex::{Complex32 as C32, Complex64 as C64};
use rustfft::{Fft, FftPlanner};
use std::f32::consts::TAU;
use std::sync::Arc;

/// What one input goes through: a gain (and the filter's delay), or per-bin weights (FFT order, n of them).
#[derive(Clone, Debug, PartialEq)]
pub enum Path {
    Gain(f32),
    Bins(Vec<C64>),
}

/// A target that is one input alone, exactly (no filter is run for it once glided there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alone {
    A,
    B,
    No,
}

/// What you hear, bin by bin: Y = H_A(f)·A + H_B(f)·B′. Per-bin weights are turned into their impulse response, kept
/// to N/2 + 1 taps (a Hann taper over −N/4 .. N/4) and delayed N/4 to be causal, then run by overlap-save (frames of
/// N, N/2 new samples each: linear convolution, nothing wrapping round from one frame into the next, so no pre- or
/// post-echo); a gain is the same N/4 delay. N is a power of two near fs / 47 Hz (4096 at most): bins narrow enough
/// to follow how two antennas and receivers differ across a passband; with flat weights this is exactly g_A·A + w·B′.
/// Out come A, B′ and Y, N/4 + N/2 samples later, delayed alike.
///
/// The filters glide a quarter of the way to their targets each frame, and within a frame the output crossfades
/// from the frame's old filter to its new one, so a change never steps. A sample whose filter reaches over one that
/// isn't usable (B missing, A transmitting) is A itself.
pub struct Fdc {
    pub n: usize,
    /// The filter's half-length and the delay (N/4).
    pub l: usize,
    h: usize,
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
    scratch: Vec<C32>,
    /// The last N inputs (oldest first) and their flags; `fill` of them are there.
    ha: Vec<C32>,
    hb: Vec<C32>,
    hm: Vec<u32>,
    fill: usize,
    fa: Vec<C32>,
    fa_target: Vec<C32>,
    fb: Vec<C32>,
    fb_target: Vec<C32>,
    alone: Alone,
    settled: bool,
    taper: Vec<f32>,
    xa: Vec<C32>,
    xb: Vec<C32>,
    y0: Vec<C32>,
    y1: Vec<C32>,
}

impl Fdc {
    pub fn size_for(fs: f64) -> usize {
        (1usize << ((fs / 47.0).log2().round().max(8.0) as u32)).min(4096)
    }

    pub fn new(n: usize) -> Fdc {
        let mut pl = FftPlanner::<f32>::new();
        let l = n / 4;
        let h = n / 2;
        let taper: Vec<f32> =
            (0..=2 * l).map(|i| 0.5 - 0.5 * (TAU * (i as f32 + 0.5) / (2 * l + 1) as f32).cos()).collect();
        let fwd = pl.plan_fft_forward(n);
        let inv = pl.plan_fft_inverse(n);
        let zero = C32::new(0.0, 0.0);
        let scratch = vec![zero; fwd.get_inplace_scratch_len().max(inv.get_inplace_scratch_len())];
        let mut f = Fdc {
            n,
            l,
            h,
            fwd,
            inv,
            scratch,
            ha: vec![zero; n],
            hb: vec![zero; n],
            hm: vec![super::PAD; n],
            // (the start: half a frame of padding)
            fill: h,
            fa: vec![zero; n],
            fa_target: vec![zero; n],
            fb: vec![zero; n],
            fb_target: vec![zero; n],
            alone: Alone::A,
            settled: true,
            taper,
            xa: vec![zero; n],
            xb: vec![zero; n],
            y0: vec![zero; n],
            y1: vec![zero; n],
        };
        f.fa = f.gain(1.0);
        f.fa_target = f.fa.clone();
        f
    }

    /// The filter's delay (l samples) as a spectrum, times g.
    fn gain(&self, g: f32) -> Vec<C32> {
        let n = self.n;
        (0..n).map(|k| C32::from_polar(g, -TAU * (k * self.l % n) as f32 / n as f32)).collect()
    }

    /// The filter's taps (time domain, causal: index i is i samples back) for per-bin weights `w` (FFT order).
    pub fn taps(&self, w: &[C64]) -> Vec<C32> {
        let n = self.n;
        let mut h: Vec<C32> = w.iter().map(|x| C32::new(x.re as f32, x.im as f32)).collect();
        let mut scratch = vec![C32::new(0.0, 0.0); self.inv.get_inplace_scratch_len()];
        self.inv.process_with_scratch(&mut h, &mut scratch);
        let mut d = vec![C32::new(0.0, 0.0); n];
        for lag in -(self.l as i64)..=(self.l as i64) {
            let src = h[lag.rem_euclid(n as i64) as usize] / n as f32;
            d[(lag + self.l as i64) as usize] = src * self.taper[(lag + self.l as i64) as usize];
        }
        d
    }

    /// The weights as the filter really applies them (its taps kept to N/2 + 1: a little smoother than asked), so the
    /// meters show what you hear.
    pub fn effective(&self, w: &[C64]) -> Vec<C64> {
        let n = self.n;
        let mut d = self.taps(w);
        let mut scratch = vec![C32::new(0.0, 0.0); self.fwd.get_inplace_scratch_len()];
        self.fwd.process_with_scratch(&mut d, &mut scratch);
        d.iter()
            .enumerate()
            .map(|(k, x)| {
                let undo = C32::from_polar(1.0, TAU * (k * self.l % n) as f32 / n as f32);
                let v = x * undo;
                C64::new(v.re as f64, v.im as f64)
            })
            .collect()
    }

    fn spectrum(&self, p: &Path) -> Vec<C32> {
        match p {
            Path::Gain(g) => self.gain(*g),
            Path::Bins(w) => {
                let mut d = self.taps(w);
                let mut scratch = vec![C32::new(0.0, 0.0); self.fwd.get_inplace_scratch_len()];
                self.fwd.process_with_scratch(&mut d, &mut scratch);
                d
            }
        }
    }

    /// The filters to glide to.
    pub fn set(&mut self, pa: &Path, pb: &Path) {
        self.fa_target = self.spectrum(pa);
        self.fb_target = self.spectrum(pb);
        self.alone = match (pa, pb) {
            (Path::Gain(a), Path::Gain(b)) if *a == 1.0 && *b == 0.0 => Alone::A,
            (Path::Gain(a), Path::Gain(b)) if *a == 0.0 && *b == 1.0 => Alone::B,
            _ => Alone::No,
        };
        self.settled = self.fa == self.fa_target && self.fb == self.fb_target;
    }

    /// The filters at once (no glide).
    #[cfg(test)]
    pub fn set_now(&mut self, pa: &Path, pb: &Path) {
        self.set(pa, pb);
        self.fa = self.fa_target.clone();
        self.fb = self.fb_target.clone();
        self.settled = true;
    }

    /// Samples of A and B′ with their flags; each finished half-frame's A, B′, Y and flags go to the `out` vectors.
    pub fn push(&mut self, a: &[C32], b: &[C32], m: &[u32], out: &mut Emitted) {
        let mut i = 0;
        while i < a.len() {
            let k = (self.n - self.fill).min(a.len() - i);
            self.ha[self.fill..self.fill + k].copy_from_slice(&a[i..i + k]);
            self.hb[self.fill..self.fill + k].copy_from_slice(&b[i..i + k]);
            self.hm[self.fill..self.fill + k].copy_from_slice(&m[i..i + k]);
            self.fill += k;
            i += k;
            if self.fill == self.n {
                self.block(out);
                let h = self.h;
                self.ha.copy_within(h.., 0);
                self.hb.copy_within(h.., 0);
                self.hm.copy_within(h.., 0);
                self.fill = self.n - h;
            }
        }
    }

    fn block(&mut self, out: &mut Emitted) {
        let (n, h, l) = (self.n, self.h, self.l);
        // the outputs whose filter reaches over an unusable sample (output j: inputs j − 2l ..= j)
        let any_bad = self.hm.iter().any(|&f| f & BAD_AB != 0);
        let bad_at = |me: &Fdc, j: usize| -> bool { me.hm[j - 2 * l..=j].iter().any(|&f| f & BAD_AB != 0) };
        let fast = self.settled && self.alone != Alone::No;
        if !fast {
            self.xa.copy_from_slice(&self.ha);
            self.xb.copy_from_slice(&self.hb);
            self.fwd.process_with_scratch(&mut self.xa, &mut self.scratch);
            self.fwd.process_with_scratch(&mut self.xb, &mut self.scratch);
            for k in 0..n {
                self.y0[k] = self.xa[k] * self.fa[k] + self.xb[k] * self.fb[k];
            }
            self.inv.process_with_scratch(&mut self.y0, &mut self.scratch);
            if !self.settled {
                let mut worst = 0f32;
                let mut size = 1f32;
                for k in 0..n {
                    let (da, db) = ((self.fa_target[k] - self.fa[k]) * 0.25, (self.fb_target[k] - self.fb[k]) * 0.25);
                    self.fa[k] += da;
                    self.fb[k] += db;
                    worst = worst.max(da.norm_sqr().max(db.norm_sqr()));
                    size = size.max(self.fa_target[k].norm_sqr().max(self.fb_target[k].norm_sqr()));
                    self.y1[k] = self.xa[k] * self.fa[k] + self.xb[k] * self.fb[k];
                }
                self.inv.process_with_scratch(&mut self.y1, &mut self.scratch);
                // (near enough: there)
                if worst < 1e-14 * size {
                    self.fa.copy_from_slice(&self.fa_target);
                    self.fb.copy_from_slice(&self.fb_target);
                    self.settled = true;
                }
                let r = 1.0 / h as f32;
                for j in h..n {
                    let t = (j - h + 1) as f32 * r;
                    self.y0[j] = self.y0[j] + (self.y1[j] - self.y0[j]) * t;
                }
            }
        }
        let scale = 1.0 / n as f32;
        for j in h..n {
            let (a, b, mut f) = (self.ha[j - l], self.hb[j - l], self.hm[j - l]);
            let y = if any_bad && bad_at(self, j) {
                f |= YA;
                a
            } else if fast {
                if self.alone == Alone::A { a } else { b }
            } else {
                self.y0[j] * scale
            };
            out.a.push(a);
            out.b.push(b);
            out.y.push(y);
            out.m.push(f);
        }
    }
}

/// What the combiner put out, sample by sample.
#[derive(Default)]
pub struct Emitted {
    pub a: Vec<C32>,
    pub b: Vec<C32>,
    pub y: Vec<C32>,
    pub m: Vec<u32>,
}

impl Emitted {
    pub fn clear(&mut self) {
        self.a.clear();
        self.b.clear();
        self.y.clear();
        self.m.clear();
    }
}
