//! Adaptive predistortion (PureSignal's correction): a memoryless amplitude-binned correction of the outgoing I/Q,
//! learnt from what the transmitter actually sent.
//!
//! - **Reference** `u`: the I/Q sent to the DAC (after this predistorter). **Feedback** `f`: the transmitted signal
//!   as the receiver hears it, at the same rate and aligned with `u` (delay, then gain and phase).
//! - **Learning (indirect):** normalise the feedback by the amplifier's small-signal gain `G`, `y = f / G`; then, in
//!   bins of `|y|`, fit the complex gain `p` that takes `y` back to `u` (least squares). `p(|y|)` is the inverse of
//!   the amplifier; used as the predistorter it makes `PA(x · p(|x|)) ≈ G · x`. With the predistorter already in
//!   the loop the fit is still of the whole inverse, so each update replaces the table (damped).
//! - **Curves for the user:** the amplifier's AM/AM (output over input amplitude, both normalised) and AM/PM (its
//!   phase shift) in bins of `|u|`, from the same data.
//!
//! The table covers input amplitudes 0..1 (the DAC's full scale). Bins the data didn't reach are filled from their
//! neighbours; above the highest reached the last value holds. The correction never asks for more than `MAX_EXPAND`
//! (the amplifier can't give what it hasn't got: chasing saturation only makes splatter).

use num_complex::Complex32;

/// Amplitude bins over 0..1.
pub const BINS: usize = 48;
/// The most the correction may raise a sample's amplitude.
pub const MAX_EXPAND_DB: f32 = 4.0;
/// The most it may lower one: an amplifier whose gain rises with level by more than this (referred to its
/// small-signal gain) isn't one; a fit asking for it learned from feedback that wasn't the PA's output (a
/// mismatch's reflection in the coupler, a fault). Kept, such a correction cost FT8 3.6 dB on the HL2 (its constant
/// envelope runs at the top of the curve, and teaches nothing to put it right); the HL2's own ask at most 1.8 dB.
pub const MAX_CUT_DB: f32 = 3.0;
/// The most the input may be scaled up, or down, so the corrected peak is the DAC's full scale (`full_scale`).
pub const MAX_SCALE_UP_DB: f32 = 2.0;
pub const MAX_SCALE_DOWN_DB: f32 = 6.0;
/// Samples a bin needs before its fit counts.
const MIN_PER_BIN: u32 = 24;
/// The small-signal gain is fitted below this fraction of the peak.
const LINEAR_BELOW: f32 = 0.35;

/// The correction applied to the outgoing I/Q: a complex gain for each input amplitude, interpolated.
#[derive(Clone, Debug, PartialEq)]
pub struct Predistorter {
    table: Vec<Complex32>,
}

impl Default for Predistorter {
    fn default() -> Self {
        Predistorter { table: vec![Complex32::new(1.0, 0.0); BINS] }
    }
}

impl Predistorter {
    /// The complex gain at input amplitude `a` (0..1).
    pub fn gain(&self, a: f32) -> Complex32 {
        interp(&self.table, a)
    }

    pub fn apply(&self, x: Complex32) -> Complex32 {
        let a = x.norm();
        let y = x * self.gain(a);
        // Never past the DAC's full scale.
        let n = y.norm();
        if n > 1.0 { y / n } else { y }
    }

    /// The input's scale that puts the corrected peak at the DAC's full scale: `s` where `s · |gain(s)| = 1` (the
    /// gain held above an input of 1). The correction is referred to the amplifier's small-signal gain, so on its
    /// own it lowers the peak of an amplifier whose gain rises with level (and asks for more than full scale of one
    /// that compresses, which the DAC can't give). Scaled by this, a full-scale input is the amplifier's full output,
    /// linear: the most power it can give clean, and no more than it gives uncorrected.
    pub fn full_scale(&self) -> f32 {
        let h = |s: f32| s * self.gain(s.min(1.0)).norm();
        let (lo, hi) = (10f32.powf(-MAX_SCALE_DOWN_DB / 20.0), 10f32.powf(MAX_SCALE_UP_DB / 20.0));
        if h(hi) <= 1.0 {
            return hi;
        }
        if h(lo) >= 1.0 {
            return lo;
        }
        // The first crossing (scanning: a gain curve needn't make h monotonic), then bisection within its step.
        let steps = 64;
        let mut a = lo;
        for i in 1..=steps {
            let b = lo * (hi / lo).powf(i as f32 / steps as f32);
            if h(b) >= 1.0 {
                let (mut x, mut y) = (a, b);
                for _ in 0..24 {
                    let m = 0.5 * (x + y);
                    if h(m) >= 1.0 { y = m } else { x = m }
                }
                return x;
            }
            a = b;
        }
        hi
    }

    pub fn apply_all(&self, x: &mut [Complex32]) {
        for v in x {
            *v = self.apply(*v);
        }
    }

    pub fn table(&self) -> &[Complex32] {
        &self.table
    }

    /// A correction kept from before: BINS finite gains within the correction's own limits (else None).
    pub fn from_table(t: Vec<Complex32>) -> Option<Predistorter> {
        plausible(&t).then_some(Predistorter { table: t })
    }

    pub fn is_identity(&self) -> bool {
        self.table.iter().all(|c| (c - Complex32::new(1.0, 0.0)).norm() < 1e-6)
    }

    /// Move towards a new table by `mu` (0..1).
    pub fn update(&mut self, new: &[Complex32], mu: f32) {
        let (lo, hi) = (10f32.powf(-MAX_CUT_DB / 20.0), 10f32.powf(MAX_EXPAND_DB / 20.0));
        for (c, n) in self.table.iter_mut().zip(new) {
            let mut v = *c + (*n - *c) * mu;
            if v.norm() > hi {
                v = v / v.norm() * hi;
            } else if v.norm() < lo {
                v = v / v.norm().max(1e-9) * lo;
            }
            *c = v;
        }
    }
}

/// Whether a table is one a correction may be: BINS finite gains, none raising past MAX_EXPAND_DB or lowering past
/// MAX_CUT_DB. A fit that isn't is refused (the feedback was wrong), and a kept one is ignored.
pub fn plausible(t: &[Complex32]) -> bool {
    let (lo, hi) = (10f32.powf(-MAX_CUT_DB / 20.0) * 0.999, 10f32.powf(MAX_EXPAND_DB / 20.0) * 1.001);
    t.len() == BINS && t.iter().all(|c| c.re.is_finite() && c.im.is_finite() && c.norm() >= lo && c.norm() <= hi)
}

fn interp(t: &[Complex32], a: f32) -> Complex32 {
    let p = (a.clamp(0.0, 1.0) * (t.len() - 1) as f32).max(0.0);
    let i = (p as usize).min(t.len() - 2);
    let f = p - i as f32;
    t[i] * (1.0 - f) + t[i + 1] * f
}

/// One fit: the predistorter table it implies, the amplifier's curves, and how good the data was.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fit {
    /// The inverse, as a predistorter table (BINS entries over input amplitude 0..1).
    pub table: Vec<Complex32>,
    /// The amplifier's AM/AM: normalised output amplitude at each input bin (NAN where there was no data).
    pub am_am: Vec<f32>,
    /// The amplifier's AM/PM, degrees, at each input bin (NAN where there was no data).
    pub am_pm_deg: Vec<f32>,
    /// The small-signal gain the feedback was normalised by.
    pub gain: Complex32,
    /// The highest input amplitude with data (0..1).
    pub peak: f32,
    /// How well the fitted inverse explains the data: residual power over signal power, dB (lower is better).
    pub residual_db: f32,
}

/// Collects aligned reference/feedback pairs and fits the inverse.
#[derive(Clone, Debug)]
pub struct Learner {
    u: Vec<Complex32>,
    f: Vec<Complex32>,
}

impl Default for Learner {
    fn default() -> Self {
        Learner { u: Vec::new(), f: Vec::new() }
    }
}

impl Learner {
    /// Aligned pairs (same rate, same instants).
    pub fn push(&mut self, u: &[Complex32], f: &[Complex32]) {
        self.u.extend_from_slice(u);
        self.f.extend_from_slice(&f[..u.len().min(f.len())]);
        self.u.truncate(self.f.len());
    }

    pub fn len(&self) -> usize {
        self.u.len()
    }

    pub fn is_empty(&self) -> bool {
        self.u.is_empty()
    }

    pub fn clear(&mut self) {
        self.u.clear();
        self.f.clear();
    }

    /// Fit; None when the data doesn't reach far enough up the amplitude range to say anything.
    pub fn fit(&self) -> Option<Fit> {
        let peak = self.u.iter().map(|v| v.norm()).fold(0.0f32, f32::max);
        if peak < 0.05 || self.u.len() < BINS * MIN_PER_BIN as usize {
            return None;
        }
        // Small-signal gain: least squares over the quiet samples.
        let (mut num, mut den) = (Complex32::new(0.0, 0.0), 0.0f32);
        for (u, f) in self.u.iter().zip(&self.f) {
            if u.norm() < LINEAR_BELOW * peak && u.norm() > 0.02 * peak {
                num += f * u.conj();
                den += u.norm_sqr();
            }
        }
        if den <= 0.0 {
            return None;
        }
        let g = num / den;
        if g.norm() < 1e-9 {
            return None;
        }
        // Inverse in bins of |y|; the amplifier's own curves in bins of |u|.
        let mut inv_num = vec![Complex32::new(0.0, 0.0); BINS];
        let mut inv_den = vec![0.0f32; BINS];
        let mut inv_n = vec![0u32; BINS];
        let mut pa_num = vec![Complex32::new(0.0, 0.0); BINS];
        let mut pa_den = vec![0.0f32; BINS];
        let mut pa_n = vec![0u32; BINS];
        let bin = |a: f32| ((a.clamp(0.0, 1.0) * (BINS - 1) as f32).round() as usize).min(BINS - 1);
        for (u, f) in self.u.iter().zip(&self.f) {
            let y = f / g;
            let k = bin(y.norm());
            inv_num[k] += u * y.conj();
            inv_den[k] += y.norm_sqr();
            inv_n[k] += 1;
            let j = bin(u.norm());
            pa_num[j] += y * u.conj();
            pa_den[j] += u.norm_sqr();
            pa_n[j] += 1;
        }
        let fill = |num: &[Complex32], den: &[f32], n: &[u32]| -> Vec<Option<Complex32>> {
            (0..BINS).map(|k| (n[k] >= MIN_PER_BIN && den[k] > 0.0).then(|| num[k] / den[k])).collect()
        };
        let inv = fill(&inv_num, &inv_den, &inv_n);
        let pa = fill(&pa_num, &pa_den, &pa_n);
        // Bin 0 (near zero amplitude) has little weight: the small-signal inverse there is 1.
        let mut table: Vec<Option<Complex32>> = inv;
        table[0] = Some(Complex32::new(1.0, 0.0));
        let table = fill_gaps(&table);
        let am_am: Vec<f32> =
            (0..BINS).map(|k| pa[k].map_or(f32::NAN, |p| p.norm() * k as f32 / (BINS - 1) as f32)).collect();
        let am_pm_deg: Vec<f32> = (0..BINS).map(|k| pa[k].map_or(f32::NAN, |p| p.arg().to_degrees())).collect();
        // How well the inverse explains the data.
        let (mut err, mut sig) = (0.0f32, 0.0f32);
        for (u, f) in self.u.iter().zip(&self.f) {
            let y = f / g;
            let e = y * interp(&table, y.norm()) - u;
            err += e.norm_sqr();
            sig += u.norm_sqr();
        }
        let top = (0..BINS).rev().find(|&k| inv_n[k] >= MIN_PER_BIN).unwrap_or(0);
        Some(Fit {
            table,
            am_am,
            am_pm_deg,
            gain: g,
            peak: top as f32 / (BINS - 1) as f32,
            residual_db: 10.0 * (err.max(1e-30) / sig.max(1e-30)).log10(),
        })
    }
}

/// Fill missing bins: linear between known ones, the last known held above, the first known below.
fn fill_gaps(t: &[Option<Complex32>]) -> Vec<Complex32> {
    let known: Vec<usize> = (0..t.len()).filter(|&k| t[k].is_some()).collect();
    let one = Complex32::new(1.0, 0.0);
    (0..t.len())
        .map(|k| {
            if let Some(v) = t[k] {
                return v;
            }
            let below = known.iter().rev().find(|&&j| j < k);
            let above = known.iter().find(|&&j| j > k);
            match (below, above) {
                (Some(&a), Some(&b)) => {
                    let f = (k - a) as f32 / (b - a) as f32;
                    t[a].unwrap() * (1.0 - f) + t[b].unwrap() * f
                }
                (Some(&a), None) => t[a].unwrap(),
                (None, Some(&b)) => t[b].unwrap(),
                (None, None) => one,
            }
        })
        .collect()
}

/// The delay (samples, fractional) by which `f` lags `u`, within ±`max`: the peak of their cross-correlation's
/// magnitude, refined by a parabola through its neighbours.
pub fn delay(u: &[Complex32], f: &[Complex32], max: usize) -> Option<f32> {
    let n = u.len().min(f.len());
    if n <= 2 * max + 8 {
        return None;
    }
    let corr = |d: isize| -> f32 {
        let mut s = Complex32::new(0.0, 0.0);
        for i in max..n - max {
            let j = i as isize + d;
            s += f[j as usize] * u[i].conj();
        }
        s.norm()
    };
    let lags: Vec<f32> = (-(max as isize)..=max as isize).map(corr).collect();
    let (k, _) = lags.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let frac = if k > 0 && k + 1 < lags.len() {
        let (a, b, c) = (lags[k - 1], lags[k], lags[k + 1]);
        let d = a - 2.0 * b + c;
        if d.abs() > 1e-12 { 0.5 * (a - c) / d } else { 0.0 }
    } else {
        0.0
    };
    Some(k as f32 - max as f32 + frac)
}

/// Where in the reference `r` (the newest seconds sent) the feedback block `f` lines up: the offset `o` and a
/// fractional part `d` (0..1 either way), so that `f[i]` matches `r` at `o + i + d`. By FFT cross-correlation of the
/// whole reference; None if the best match is poor (the feedback isn't this signal).
pub fn locate(r: &[Complex32], f: &[Complex32]) -> Option<(usize, f32)> {
    use rustfft::FftPlanner;
    if f.is_empty() || r.len() < f.len() {
        return None;
    }
    let n = (r.len() + f.len()).next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(n);
    let inv = planner.plan_fft_inverse(n);
    let mut a: Vec<Complex32> = r.iter().copied().chain(std::iter::repeat(Complex32::new(0.0, 0.0))).take(n).collect();
    let mut b: Vec<Complex32> = f.iter().copied().chain(std::iter::repeat(Complex32::new(0.0, 0.0))).take(n).collect();
    fwd.process(&mut a);
    fwd.process(&mut b);
    for (x, y) in a.iter_mut().zip(&b) {
        *x *= y.conj();
    }
    inv.process(&mut a);
    // c[o] = Σ r[i + o] · conj(f[i]), for offsets where all of f fits.
    let last = r.len() - f.len();
    let mag: Vec<f32> = a[..=last].iter().map(|v| v.norm()).collect();
    let (k, &peak) = mag.iter().enumerate().max_by(|x, y| x.1.total_cmp(y.1))?;
    // How alike they are there (1: the same shape): a periodic signal (a two-tone) peaks at every period, any of
    // which pairs the samples correctly; something unrelated stays low.
    let ef: f32 = f.iter().map(|v| v.norm_sqr()).sum();
    let er: f32 = r[k..k + f.len()].iter().map(|v| v.norm_sqr()).sum();
    if ef <= 0.0 || er <= 0.0 || peak / (ef * er).sqrt() < 0.7 {
        return None;
    }
    let frac = if k > 0 && k < last {
        let (p, q, s) = (mag[k - 1], mag[k], mag[k + 1]);
        let d = p - 2.0 * q + s;
        if d.abs() > 1e-12 { 0.5 * (p - s) / d } else { 0.0 }
    } else {
        0.0
    };
    Some((k, frac))
}

/// `x` shifted later by `d` samples (fractional; windowed-sinc interpolation, 16 taps a side). The first samples,
/// without history, are zero.
pub fn shift(x: &[Complex32], d: f32) -> Vec<Complex32> {
    const H: isize = 16;
    let n = x.len() as isize;
    (0..n)
        .map(|i| {
            let t = i as f32 - d;
            let c = t.floor() as isize;
            let mut s = Complex32::new(0.0, 0.0);
            for j in c - H + 1..=c + H {
                if j < 0 || j >= n {
                    continue;
                }
                let u = t - j as f32;
                let w = 0.5 + 0.5 * (std::f32::consts::PI * u / H as f32).cos();
                let sinc =
                    if u.abs() < 1e-6 { 1.0 } else { (std::f32::consts::PI * u).sin() / (std::f32::consts::PI * u) };
                s += x[j as usize] * (sinc * w);
            }
            s
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    /// A Saleh amplifier: gain compression and AM/PM, small-signal gain `g`.
    fn pa(x: Complex32, g: Complex32) -> Complex32 {
        let r = x.norm();
        let a = 1.6 * r / (1.0 + 0.6 * r * r);
        let phi = 0.5 * r * r / (1.0 + 0.6 * r * r);
        if r < 1e-12 {
            return Complex32::new(0.0, 0.0);
        }
        g * Complex32::from_polar(a / 1.6, phi) * (x / r)
    }

    fn two_tone(n: usize, peak: f32) -> Vec<Complex32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                (Complex32::from_polar(1.0, 2.0 * PI * 700.0 * t) + Complex32::from_polar(1.0, 2.0 * PI * 1900.0 * t))
                    * (peak / 2.0)
            })
            .collect()
    }

    /// IMD3 (dBc, the worse of the two) of a two-tone at 700/1900 Hz, by DFT at the tones and products.
    fn imd3(y: &[Complex32]) -> f32 {
        let at = |hz: f32| -> f32 {
            let mut s = Complex32::new(0.0, 0.0);
            let n = y.len();
            for (i, v) in y.iter().enumerate() {
                let w = 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos();
                s += v * Complex32::from_polar(w, -2.0 * PI * hz * i as f32 / 48_000.0);
            }
            s.norm()
        };
        let tone = (at(700.0) + at(1900.0)) / 2.0;
        let p = at(700.0 - 1200.0).max(at(1900.0 + 1200.0));
        20.0 * (p / tone).log10()
    }

    #[test]
    fn learns_the_inverse_and_cuts_imd() {
        let g = Complex32::from_polar(0.3, 1.1);
        // Driven to where the amplifier compresses ~2 dB (and can still be made linear).
        let x = two_tone(48_000, 0.6);
        let before: Vec<Complex32> = x.iter().map(|v| pa(*v, g)).collect();
        let imd_before = imd3(&before);
        let mut pd = Predistorter::default();
        let mut fit = None;
        for _ in 0..6 {
            let u: Vec<Complex32> = x.iter().map(|v| pd.apply(*v)).collect();
            let f: Vec<Complex32> = u.iter().map(|v| pa(*v, g)).collect();
            let mut l = Learner::default();
            l.push(&u, &f);
            let r = l.fit().expect("a fit");
            pd.update(&r.table, 0.7);
            fit = Some(r);
        }
        let after: Vec<Complex32> = x.iter().map(|v| pa(pd.apply(*v), g)).collect();
        let imd_after = imd3(&after);
        assert!(imd_before > -30.0, "the model amplifier should be nonlinear: {imd_before}");
        assert!(imd_after < imd_before - 20.0, "IMD3 {imd_before:.1} → {imd_after:.1} dBc");
        let fit = fit.unwrap();
        assert!((fit.gain - g).norm() < 0.05 * g.norm(), "{:?}", fit.gain);
        // The amplifier's curves: compression and a phase lead at the top.
        let top = (0..BINS).rev().find(|&k| !fit.am_am[k].is_nan()).unwrap();
        assert!(fit.am_pm_deg[top] > 5.0, "{:?}", fit.am_pm_deg);
    }

    #[test]
    fn full_scale_puts_the_corrected_peak_at_full_scale() {
        // Identity: 1.
        assert!((Predistorter::default().full_scale() - 1.0).abs() < 1e-3);
        // A correction that lowers the top by 0.63 dB (an amplifier whose gain rises): scaled up by as much.
        let t: Vec<Complex32> = (0..BINS)
            .map(|k| Complex32::from_polar(10f32.powf(-0.63 * k as f32 / (BINS - 1) as f32 / 20.0), 0.03))
            .collect();
        let p = Predistorter::from_table(t).unwrap();
        let s = p.full_scale();
        assert!((20.0 * s.log10() - 0.63).abs() < 0.02, "{s}");
        assert!((p.apply(Complex32::new(s, 0.0)).norm() - 1.0).abs() < 1e-3);
        // One that raises the top by 2 dB (a compressing amplifier): scaled down so the peak fits.
        let t: Vec<Complex32> = (0..BINS)
            .map(|k| Complex32::new(10f32.powf(2.0 * (k as f32 / (BINS - 1) as f32).powi(2) / 20.0), 0.0))
            .collect();
        let p = Predistorter::from_table(t).unwrap();
        let s = p.full_scale();
        assert!(s < 1.0 && (s * p.gain(s).norm() - 1.0).abs() < 1e-3, "{s}");
        // Never more than the limits.
        // (2.5 dB of cut, within the correction's own limit, past the scale's)
        let t = vec![Complex32::new(0.75, 0.0); BINS];
        assert!((20.0 * Predistorter::from_table(t).unwrap().full_scale().log10() - MAX_SCALE_UP_DB).abs() < 1e-3);
    }

    #[test]
    fn a_correction_that_cuts_past_its_limit_is_refused() {
        // The one kept for 20 m at drive 13 on 2026-12-16: 0.97 at the bottom, 0.53 from half amplitude up.
        let bad: Vec<Complex32> =
            (0..BINS).map(|i| Complex32::new(if i < BINS / 4 { 0.97 } else { 0.53 }, 0.0)).collect();
        assert!(!plausible(&bad));
        assert!(Predistorter::from_table(bad.clone()).is_none());
        // The HL2's own (40 m at drive 15: 1.15 at the bottom to 0.87 at the top) is kept.
        let good: Vec<Complex32> =
            (0..BINS).map(|i| Complex32::new(1.15 - 0.28 * i as f32 / (BINS - 1) as f32, 0.02)).collect();
        assert!(Predistorter::from_table(good).is_some());
        // Learning towards it stops at the limit, so a constant envelope keeps its power within 1 dB.
        let mut p = Predistorter::default();
        p.update(&bad, 1.0);
        let s = p.full_scale();
        assert!(20.0 * (s * p.gain(s.min(1.0)).norm()).log10() > -1.01, "{}", s * p.gain(s.min(1.0)).norm());
    }

    #[test]
    fn the_correction_is_bounded_and_identity_starts_flat() {
        let pd = Predistorter::default();
        assert!(pd.is_identity());
        assert_eq!(pd.apply(Complex32::new(0.3, -0.4)), Complex32::new(0.3, -0.4));
        let mut p = Predistorter::default();
        p.update(&vec![Complex32::new(10.0, 0.0); BINS], 1.0);
        let lim = 10f32.powf(MAX_EXPAND_DB / 20.0);
        assert!((p.gain(0.5).norm() - lim).abs() < 1e-4);
        assert!(p.apply(Complex32::new(0.9, 0.0)).norm() <= 1.0 + 1e-6);
        // Not enough data: no fit.
        let mut l = Learner::default();
        l.push(&[Complex32::new(0.5, 0.0); 100], &[Complex32::new(0.1, 0.0); 100]);
        assert!(l.fit().is_none());
    }

    #[test]
    fn locates_the_feedback_in_the_reference() {
        // A speech-like reference (noise through the two tones), the feedback a stretch of it, delayed and scaled.
        let mut seed = 7u32;
        let r: Vec<Complex32> = two_tone(40_000, 0.5)
            .into_iter()
            .map(|v| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                v * (0.5 + (seed >> 9) as f32 / (1u32 << 23) as f32)
            })
            .collect();
        let late = shift(&r, 0.4);
        let g = Complex32::from_polar(0.02, -2.0);
        let f: Vec<Complex32> = late[25_000..33_000].iter().map(|v| v * g).collect();
        let (o, d) = locate(&r, &f).unwrap();
        let at = o as f32 + d;
        assert!((at - (25_000.0 - 0.4)).abs() < 0.2, "{o} {d}");
        // Something else entirely: no clear peak.
        let other: Vec<Complex32> =
            (0..8_000).map(|i| Complex32::from_polar(0.1, i as f32 * 0.37 + (i as f32 * 0.001).sin() * 40.0)).collect();
        assert!(locate(&r, &other).map_or(true, |(o, _)| (o as i64 - 25_000).abs() > 10));
    }

    #[test]
    fn delay_and_fractional_shift() {
        let x = two_tone(4_000, 0.8);
        let noise_free: Vec<Complex32> = shift(&x, 7.3);
        let d = delay(&x, &noise_free, 20).unwrap();
        assert!((d - 7.3).abs() < 0.15, "{d}");
        // Shifting the reference by the measured delay lines them up.
        let u = shift(&x, d);
        let err: f32 = u[100..3_900].iter().zip(&noise_free[100..3_900]).map(|(a, b)| (a - b).norm_sqr()).sum::<f32>()
            / noise_free[100..3_900].iter().map(|v| v.norm_sqr()).sum::<f32>();
        assert!(10.0 * err.log10() < -30.0, "{}", 10.0 * err.log10());
    }
}
