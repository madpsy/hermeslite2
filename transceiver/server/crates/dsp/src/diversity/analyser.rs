//! Cross-spectra of A and B′ (and of what is heard): for the weights, the meters, the lock check and the delay.

use super::{BAD_AB, BAD_Y, STEP};
use num_complex::{Complex32 as C32, Complex64 as C64};
use rustfft::{Fft, FftPlanner};
use std::f64::consts::TAU;
use std::sync::Arc;

fn wrap(x: f64) -> f64 {
    x - TAU * (x / TAU).round()
}

/// Frames of `n` samples, half overlapping, 4-term Blackman-Harris. The averages S_AA, S_BB, S_AB (and S_YY, what is
/// heard) are exponential, their memory set by the averaging; a second, plain sum since its last reset (G) is what
/// the delay is measured from. A frame holding any sample that isn't usable (B missing, A transmitting, start-up) is
/// left out: the averages hold.
pub struct Analyser {
    pub n: usize,
    fft: Arc<dyn Fft<f32>>,
    scratch: Vec<C32>,
    win: Vec<f32>,
    a: Vec<C32>,
    b: Vec<C32>,
    y: Vec<C32>,
    fill: usize,
    /// The buffer's last unusable sample (A and B, and what is heard), if any.
    bad: Option<usize>,
    ybad: Option<usize>,
    /// The buffer's last sample marked as near an RF gain step, if any; `stepped`: the last frame held one.
    step: Option<usize>,
    pub stepped: bool,
    /// The last frame's spectra (windowed, unnormalised).
    pub fa: Vec<C32>,
    pub fb: Vec<C32>,
    pub saa: Vec<f64>,
    pub sbb: Vec<f64>,
    pub sab: Vec<C64>,
    /// What is heard, measured (averaged as S_AA is), when `want_y`; `y_frames`: frames of it since it started.
    pub syy: Vec<f64>,
    pub y_frames: u64,
    pub want_y: bool,
    gab: Vec<C64>,
    gaa: Vec<f64>,
    gbb: Vec<f64>,
    pub g_frames: u32,
    /// The bins' scale: a full-scale tone summed over its bins reads 1, white noise summed over all bins its power.
    pub norm: f64,
    pub frames: u64,
    /// Samples taken in, and the count at the end of the last frame (its time).
    pub samples: u64,
    pub frame_end: u64,
    /// The window's leakage: the worst power response (relative to its peak) m bins from a signal, over where in its
    /// bin the signal sits.
    leak_env: Vec<f64>,
}

impl Analyser {
    pub fn new(n: usize) -> Analyser {
        let mut pl = FftPlanner::<f32>::new();
        // 4-term Blackman-Harris (sidelobes −92 dB): a strong carrier stays within ~4 bins of itself, where a Hann
        // window's sidelobes would spread it, coherent at both radios, over dozens (and outvote the band's other
        // signals in the delay measurement)
        let win64: Vec<f64> = (0..n)
            .map(|k| {
                let x = TAU * k as f64 / n as f64;
                0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos()
            })
            .collect();
        let s: f64 = win64.iter().sum();
        // the window's response at 1/8-bin steps (zero-padded FFT), its worst within each bin's ±1/2
        const OVER: usize = 8;
        let mut wz: Vec<C64> = (0..n * OVER).map(|k| C64::new(if k < n { win64[k] } else { 0.0 }, 0.0)).collect();
        FftPlanner::<f64>::new().plan_fft_forward(n * OVER).process(&mut wz);
        let p0 = wz[0].norm_sqr();
        let resp = |u: usize| wz[u % (n * OVER)].norm_sqr() / p0;
        let leak_env: Vec<f64> = (0..n / 2)
            .map(|m| (0..=OVER).map(|j| resp((m * OVER + j).saturating_sub(OVER / 2))).fold(0.0, f64::max))
            .collect();
        let fft = pl.plan_fft_forward(n);
        let zero = C32::new(0.0, 0.0);
        Analyser {
            n,
            scratch: vec![zero; fft.get_inplace_scratch_len()],
            fft,
            win: win64.iter().map(|&w| w as f32).collect(),
            a: vec![zero; n],
            b: vec![zero; n],
            y: vec![zero; n],
            fill: 0,
            bad: None,
            ybad: None,
            step: None,
            stepped: false,
            fa: vec![zero; n],
            fb: vec![zero; n],
            saa: vec![0.0; n],
            sbb: vec![0.0; n],
            sab: vec![C64::new(0.0, 0.0); n],
            syy: vec![0.0; n],
            y_frames: 0,
            want_y: false,
            gab: vec![C64::new(0.0, 0.0); n],
            gaa: vec![0.0; n],
            gbb: vec![0.0; n],
            g_frames: 0,
            // (a full-scale tone in its bin: |X|² = (Σw)²; the window's noise bandwidth is 2.0 bins)
            norm: 1.0 / (s * s * 2.0),
            frames: 0,
            samples: 0,
            frame_end: 0,
            leak_env,
        }
    }

    /// The phase between A and B moved by `r` (a gain step): the cross-spectra so far turned with it.
    pub fn rotate_ab(&mut self, r: C64) {
        self.sab.iter_mut().for_each(|x| *x *= r);
        self.gab.iter_mut().for_each(|x| *x *= r);
    }

    /// Everything afresh (a new K, a retune): the frame being gathered too.
    pub fn clear(&mut self) {
        self.fill = 0;
        self.bad = None;
        self.ybad = None;
        self.step = None;
        self.saa.iter_mut().for_each(|x| *x = 0.0);
        self.sbb.iter_mut().for_each(|x| *x = 0.0);
        self.sab.iter_mut().for_each(|x| *x = C64::new(0.0, 0.0));
        self.syy.iter_mut().for_each(|x| *x = 0.0);
        self.y_frames = 0;
        self.frames = 0;
        self.clear_delay();
    }

    /// What is heard's average starts afresh (the weights were just set: what was heard before no longer counts).
    pub fn restart_y(&mut self) {
        self.y_frames = 0;
    }

    pub fn clear_delay(&mut self) {
        self.gab.iter_mut().for_each(|x| *x = C64::new(0.0, 0.0));
        self.gaa.iter_mut().for_each(|x| *x = 0.0);
        self.gbb.iter_mut().for_each(|x| *x = 0.0);
        self.g_frames = 0;
    }

    /// Samples of A, B′ and what is heard (with their flags), until a usable frame completes: how many were taken,
    /// and whether a frame did. `lambda`: the averages' memory per frame.
    pub fn feed(&mut self, a: &[C32], b: &[C32], y: &[C32], meta: &[u32], lambda: f64) -> (usize, bool) {
        let n = self.n;
        for i in 0..a.len() {
            let j = self.fill;
            self.a[j] = a[i];
            self.b[j] = b[i];
            self.y[j] = y[i];
            if meta[i] & BAD_AB != 0 {
                self.bad = Some(j);
            }
            if meta[i] & BAD_Y != 0 {
                self.ybad = Some(j);
            }
            if meta[i] & STEP != 0 {
                self.step = Some(j);
            }
            self.fill += 1;
            self.samples += 1;
            if self.fill == n {
                let done = self.frame(lambda);
                let h = n / 2;
                self.a.copy_within(h.., 0);
                self.b.copy_within(h.., 0);
                self.y.copy_within(h.., 0);
                self.fill = n - h;
                self.bad = self.bad.and_then(|p| p.checked_sub(h));
                self.ybad = self.ybad.and_then(|p| p.checked_sub(h));
                self.step = self.step.and_then(|p| p.checked_sub(h));
                if done {
                    return (i + 1, true);
                }
            }
        }
        (a.len(), false)
    }

    fn frame(&mut self, lambda: f64) -> bool {
        self.stepped = self.step.is_some();
        if self.bad.is_some() {
            self.y_frames = 0;
            return false;
        }
        let n = self.n;
        for k in 0..n {
            self.fa[k] = self.a[k] * self.win[k];
            self.fb[k] = self.b[k] * self.win[k];
        }
        self.fft.process_with_scratch(&mut self.fa, &mut self.scratch);
        self.fft.process_with_scratch(&mut self.fb, &mut self.scratch);
        let l = if self.frames == 0 { 0.0 } else { lambda };
        if self.want_y && self.ybad.is_none() {
            let mut fy: Vec<C32> = self.y.iter().zip(&self.win).map(|(x, w)| x * w).collect();
            self.fft.process_with_scratch(&mut fy, &mut self.scratch);
            // (a plain mean until it is as long as the others' memory: so after `restart_y` it reads right at once,
            // without the old level's tail)
            let ly = lambda.min(self.y_frames as f64 / (self.y_frames as f64 + 1.0));
            for k in 0..n {
                self.syy[k] = ly * self.syy[k] + (1.0 - ly) * fy[k].norm_sqr() as f64 * self.norm;
            }
            self.y_frames += 1;
        } else {
            self.y_frames = 0;
        }
        let nm = self.norm;
        for k in 0..n {
            let (x, y) = (self.fa[k], self.fb[k]);
            let (xr, xi, yr, yi) = (x.re as f64, x.im as f64, y.re as f64, y.im as f64);
            let pa = (xr * xr + xi * xi) * nm;
            let pb = (yr * yr + yi * yi) * nm;
            // x·conj(y)
            let pab = C64::new(xr * yr + xi * yi, xi * yr - xr * yi) * nm;
            self.saa[k] = l * self.saa[k] + (1.0 - l) * pa;
            self.sbb[k] = l * self.sbb[k] + (1.0 - l) * pb;
            self.sab[k] = self.sab[k] * l + pab * (1.0 - l);
            self.gaa[k] += pa;
            self.gbb[k] += pb;
            self.gab[k] += pab;
        }
        self.g_frames += 1;
        self.frames += 1;
        self.frame_end = self.samples;
        true
    }

    /// The analyser bin of a frequency (Hz from the centre), signed.
    pub fn bin_of(&self, hz: f64, fs: f64) -> i64 {
        (hz / fs * self.n as f64).round() as i64
    }

    /// The array index of a signed bin.
    #[inline]
    pub fn idx(&self, k: i64) -> usize {
        k.rem_euclid(self.n as i64) as usize
    }

    /// Sums over the bins from `lo` to `hi` Hz off the centre: (S_AA, S_BB, S_AB).
    pub fn band(&self, lo: f64, hi: f64, fs: f64) -> (f64, f64, C64) {
        let (k0, k1) = (self.bin_of(lo, fs), self.bin_of(hi, fs));
        let (mut aa, mut bb, mut ab) = (0.0, 0.0, C64::new(0.0, 0.0));
        for k in k0.min(k1)..=k0.max(k1) {
            let i = self.idx(k);
            aa += self.saa[i];
            bb += self.sbb[i];
            ab += self.sab[i];
        }
        (aa, bb, ab)
    }

    /// The last frame's power over the bins from `lo` to `hi` Hz: (A, B′).
    pub fn frame_band(&self, lo: f64, hi: f64, fs: f64) -> (f64, f64) {
        let (k0, k1) = (self.bin_of(lo, fs), self.bin_of(hi, fs));
        let (mut a, mut b) = (0.0, 0.0);
        for k in k0.min(k1)..=k0.max(k1) {
            let i = self.idx(k);
            a += self.fa[i].norm_sqr() as f64;
            b += self.fb[i].norm_sqr() as f64;
        }
        (a * self.norm, b * self.norm)
    }

    /// B's delay behind A (samples), its standard error (samples) and how much of the band it was measured on
    /// (0..1), from the bins within ±`usable` of the centre (a fraction of fs).
    ///
    /// A delay d turns the cross-spectrum's phase by 2π k d / n across bins k, but only within one signal: each
    /// station reaches two antennas from its own direction, with its own phase between them, and a carrier carries no
    /// delay at all (its window's bins all hold its one phase). So the band is cut into segments, runs of bins where A
    /// and B clearly share a signal (coherence above what F averaged frames of unrelated noise give: 10 / F), at least
    /// 16 bins wide (wider than a carrier's window lobe); the phase is unwrapped bin to bin within each (unambiguous
    /// for |d| < n / 2), and one slope fitted to all of them with an offset of its own for each. Bins mostly made of a
    /// stronger signal's window leakage are left out (they hold that signal's phase, not their own). Each bin counts
    /// by its coherence g (phase variance (1 − g) / (2 F g)); the standard error is scaled by the fit's measured
    /// scatter (reduced χ²), so a slope the data doesn't bear out comes out unsure.
    pub fn delay(&self, usable: f64) -> Option<(f64, f64, f64)> {
        let n = self.n as i64;
        let f = self.g_frames.max(1) as f64 * 0.7; // (frames overlapping by half: ~0.7 independent each)
        let kmax = (usable * self.n as f64) as i64;
        let at = |k: i64| self.gaa[k.rem_euclid(n) as usize];
        // the leakage sources: peaks 30 dB over the band's median bin
        let mut sorted: Vec<f64> = (-kmax..=kmax).map(at).collect();
        let mid = sorted.len() / 2;
        let floor = sorted.select_nth_unstable_by(mid, f64::total_cmp).1.max(1e-300);
        let peaks: Vec<(i64, f64)> = (-kmax..=kmax)
            .filter(|&k| at(k) > 1000.0 * floor && at(k) >= at(k - 1) && at(k) >= at(k + 1))
            .map(|k| (k, at(k)))
            .collect();
        // carriers: peaks 20 dB above their own surroundings (the median 8 to 24 bins either side). A carrier is one
        // frequency: no slope to give, and inside or over another signal its phase is not that signal's
        let carriers: Vec<i64> = peaks
            .iter()
            .filter(|&&(j, pj)| {
                let mut around: Vec<f64> = (8..=24).flat_map(|m| [at(j - m), at(j + m)]).collect();
                let mid = around.len() / 2;
                pj > 100.0 * *around.select_nth_unstable_by(mid, f64::total_cmp).1
            })
            .map(|&(j, _)| j)
            .collect();
        let leaky = |k: i64| -> bool {
            if carriers.iter().any(|&j| (k - j).abs() <= 4) {
                return true;
            }
            let mut l = 0.0;
            for &(j, pj) in &peaks {
                let m = (k - j).unsigned_abs() as usize;
                if m > 4 && m < self.leak_env.len() {
                    l += pj * self.leak_env[m];
                }
            }
            l > 0.1 * at(k)
        };
        // each usable bin: Some(weight) if it clearly holds a signal common to both
        let weight = |k: i64| -> Option<f64> {
            let i = k.rem_euclid(n) as usize;
            let den = self.gaa[i] * self.gbb[i];
            if den <= 0.0 || leaky(k) {
                return None;
            }
            let coh = (self.gab[i].norm_sqr() / den).min(0.99);
            // (its phase is never taken as surer than 0.1 rad, however strong: two antennas and receivers don't respond
            // alike to within less across a band, and without this a few strong bins outvote the rest)
            (coh >= 10.0 / f).then(|| 1.0 / ((1.0 - coh) / (2.0 * f * coh) + 0.01))
        };
        // the segments: runs of such bins, gaps of up to 2 bridged
        let mut segs: Vec<Vec<(i64, f64)>> = Vec::new();
        let mut cur: Vec<(i64, f64)> = Vec::new();
        for k in -kmax..=kmax {
            if let Some(w) = weight(k) {
                if cur.last().is_some_and(|&(j, _)| k - j > 3) {
                    segs.push(std::mem::take(&mut cur));
                }
                cur.push((k, w));
            }
        }
        segs.push(cur);
        segs.retain(|s| s.len() >= 12 && s.last().unwrap().0 - s[0].0 + 1 >= 16);
        let used: usize = segs.iter().map(|s| s.len()).sum();
        let coverage = used as f64 / (2 * kmax + 1) as f64;
        if segs.is_empty() {
            return Some((0.0, f64::INFINITY, coverage));
        }
        // The fit, with the phases first turned back by a delay of `gross` whole samples (so it finds what is left):
        // unwrap within each segment; per segment the weighted sums, then the common slope. (delay, error) in samples.
        let fit = |gross: i64| -> (f64, f64) {
            let mut data: Vec<Vec<(f64, f64, f64)>> = Vec::new(); // (k, unwrapped phase, weight)
            let (mut sxx, mut sxy) = (0.0, 0.0);
            for sg in &segs {
                let mut v = Vec::with_capacity(sg.len());
                let mut prev: Option<(f64, f64)> = None; // (raw, unwrapped)
                for &(k, w) in sg {
                    let back = C64::from_polar(1.0, -TAU * (k * gross).rem_euclid(n) as f64 / n as f64);
                    let q = (self.gab[k.rem_euclid(n) as usize] * back).arg();
                    let u = match prev {
                        Some((r, u)) => u + wrap(q - r),
                        None => q,
                    };
                    prev = Some((q, u));
                    v.push((k as f64, u, w));
                }
                let sw: f64 = v.iter().map(|x| x.2).sum();
                let mk = v.iter().map(|x| x.2 * x.0).sum::<f64>() / sw;
                let mu = v.iter().map(|x| x.2 * x.1).sum::<f64>() / sw;
                sxx += v.iter().map(|x| x.2 * (x.0 - mk).powi(2)).sum::<f64>();
                sxy += v.iter().map(|x| x.2 * (x.0 - mk) * (x.1 - mu)).sum::<f64>();
                data.push(v);
            }
            if sxx <= 0.0 {
                return (gross as f64, f64::INFINITY);
            }
            let slope = sxy / sxx;
            let (mut chi2, mut m) = (0.0, 0usize);
            for v in &data {
                let sw: f64 = v.iter().map(|x| x.2).sum();
                let c = v.iter().map(|x| x.2 * (x.1 - slope * x.0)).sum::<f64>() / sw;
                for x in v {
                    chi2 += x.2 * (x.1 - c - slope * x.0).powi(2);
                    m += 1;
                }
            }
            let dof = m.saturating_sub(data.len() + 1).max(1);
            let red = (chi2 / dof as f64).max(1.0);
            // (twice the variance: neighbouring bins share much of their samples through the window)
            let sd = (2.0 * red / sxx).sqrt() * self.n as f64 / TAU;
            let d = slope * self.n as f64 / TAU + gross as f64;
            // A fit whose scatter is far beyond its noise is the wrong model for what's in the band: unsure. Unless
            // its error, that scatter counted in, is still small: a band of strong signals both hear well claims a
            // precision per bin that two antennas' and receivers' responses never bear out.
            if red > 50.0 && sd > 0.25 {
                return (d, f64::INFINITY);
            }
            (d, sd)
        };
        // As the phases come, and with a gross delay taken out first: the cross-correlation's peak (the segments' bins,
        // each at unit size, transformed), to the nearest sample. Unwrapping bin to bin alone can't follow a large
        // one (the phase climbs fast through bins of little coherence). The better fit of the two stands.
        let mut x = vec![C32::new(0.0, 0.0); self.n];
        for &(k, _) in segs.iter().flatten() {
            let i = k.rem_euclid(n) as usize;
            let v = self.gab[i] / self.gab[i].norm().max(1e-300);
            x[i] = C32::new(v.re as f32, v.im as f32);
        }
        // (forward: bins e^{+j 2π k d / n} for a delay d sum to a peak at lag d)
        let mut scratch = vec![C32::new(0.0, 0.0); self.fft.get_inplace_scratch_len()];
        self.fft.process_with_scratch(&mut x, &mut scratch);
        let mag: Vec<f64> = x.iter().map(|c| c.norm() as f64).collect();
        let (m, &pk) = mag.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        let mut sorted = mag.clone();
        let mid = sorted.len() / 2;
        let median = *sorted.select_nth_unstable_by(mid, f64::total_cmp).1;
        let lag = if m as i64 >= n / 2 { m as i64 - n } else { m as i64 };
        let plain = fit(0);
        // (a peak of chance among n lags of unrelated phases is about 3.5 times the median)
        let (d, sd) = if lag != 0 && pk > 8.0 * median {
            let turned = fit(lag);
            if turned.1 < plain.1 { turned } else { plain }
        } else {
            plain
        };
        Some((d, sd, coverage))
    }
}
