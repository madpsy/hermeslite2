//! A device's stream narrowed before the receivers' front end: shifted to the middle of what its receivers and panes
//! need, low-passed and decimated by 2, 4, 8 or 16, so the front end's FFT runs on a fraction of the samples (on a
//! Raspberry Pi 4 a 2 MS/s stream's 65536-point FFT and its copies cost about half a core; an RSPduo's diversity
//! partner needs a slice a few kHz across).
//!
//! The samples keep the device's count: an output is dated at the input sample at its filter's centre (the filter
//! odd and symmetric, so that's a whole sample), on the device samples divisible by the decimation. The shift's
//! phase runs from the count both tuners of an RSPduo share when there is one, so two narrowed alike are shifted
//! alike, sample for sample.

use num_complex::Complex32;
use std::f64::consts::PI;

/// The decimations tried, most first.
pub const DECIMATIONS: [usize; 4] = [16, 8, 4, 2];
/// The part of the narrowed rate kept clean (alias-free, flat within a fraction of a dB): ±0.4 of it.
pub const USABLE: f64 = 0.8;
/// Stopband, dB.
const STOP_DB: f64 = 75.0;

/// The narrowing for a window: decimated by `d` round `center_hz` (absolute).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub d: usize,
    pub center_hz: f64,
}

impl Plan {
    /// The span it keeps clean, absolute.
    pub fn span(&self, fs: f64) -> (f64, f64) {
        let half = USABLE * fs / self.d as f64 / 2.0;
        (self.center_hz - half, self.center_hz + half)
    }
    pub fn holds(&self, fs: f64, lo: f64, hi: f64) -> bool {
        let (a, b) = self.span(fs);
        lo >= a && hi <= b
    }
}

/// The most narrowing that keeps `lo..hi` (absolute: the receivers' needs and the panes' parts inside the window)
/// inside a window at `fs` spanning `win_lo..win_hi`, and leaves at least `min_rate` (the receivers' output rates);
/// with `diversity`, only one whose diversity slice comes at the rate the whole window's would (its partner's, so the
/// two meet). None: none does (the stream as it is).
pub fn choose(fs: f64, win_lo: f64, win_hi: f64, lo: f64, hi: f64, min_rate: f64, diversity: bool) -> Option<Plan> {
    if !(lo.is_finite() && hi.is_finite() && hi > lo) {
        return None;
    }
    DECIMATIONS.into_iter().find_map(|d| {
        let fo = fs / d as f64;
        let half = USABLE * fo / 2.0;
        if fo < min_rate || hi - lo > 2.0 * half || (diversity && slice_rate(fo) != slice_rate(fs)) {
            return None;
        }
        // (centred on what's needed, moved in as far as the window's edges ask)
        let c = ((lo + hi) / 2.0).clamp(win_lo + half, (win_hi - half).max(win_lo + half));
        let p = Plan { d, center_hz: c };
        p.holds(fs, lo, hi).then_some(p)
    })
}

/// The diversity slice's rate from a front end at `fs`.
pub fn slice_rate(fs: f64) -> f64 {
    let (n, l) = crate::receivers::block_sizes(fs);
    fs / crate::receivers::div::slice_decimation(fs, n, l) as f64
}

/// The narrowing running: the filter (one phase, applied at every `d`th sample), what it has of the stream.
pub struct Narrow {
    pub plan: Plan,
    fs: f64,
    taps: Vec<f32>,
    /// The shifted samples not yet used up: re and im apart (the dot product vectorises), the first's number.
    re: Vec<f32>,
    im: Vec<f32>,
    first: u64,
    /// The next input expected (None: none yet, or a gap: started afresh).
    next: Option<u64>,
}

impl Narrow {
    pub fn new(plan: Plan, fs: f64) -> Narrow {
        Narrow { plan, fs, taps: design(plan.d), re: Vec::new(), im: Vec::new(), first: 0, next: None }
    }

    /// Its rate.
    pub fn rate(&self) -> f64 {
        self.fs / self.plan.d as f64
    }

    /// A block of the device's samples (`first`: its first's number in the device's count; `phase_at`: that sample's
    /// number in the count the shift runs from; `center`: the device's centre for them): the outputs it completes,
    /// into `out`, and the first's number (None: none).
    pub fn push(
        &mut self,
        first: u64,
        phase_at: u64,
        center: f64,
        iq: &[Complex32],
        out: &mut Vec<Complex32>,
    ) -> Option<u64> {
        out.clear();
        if iq.is_empty() {
            return None;
        }
        if self.next != Some(first) {
            self.re.clear();
            self.im.clear();
            self.first = first;
        }
        self.next = Some(first + iq.len() as u64);
        // Shifted by (centre − narrowed centre), the phase exact at each block's first sample (from the count, its
        // cycles' fraction taken in integers and f64 so hours in it stays exact), then stepped.
        let shift = center - self.plan.center_hz;
        let step = shift / self.fs;
        let cycles = (phase_at as f64 * step).rem_euclid(1.0);
        let mut ph = Complex32::from_polar(1.0, (2.0 * PI * cycles) as f32);
        let rot = Complex32::from_polar(1.0, (2.0 * PI * step) as f32);
        self.re.reserve(iq.len());
        self.im.reserve(iq.len());
        for (k, &x) in iq.iter().enumerate() {
            let y = x * ph;
            self.re.push(y.re);
            self.im.push(y.im);
            ph *= rot;
            // (kept on the unit circle)
            if k & 1023 == 1023 {
                ph /= ph.norm();
            }
        }
        // Outputs centred on samples divisible by d, each with its filter's whole span in hand.
        let (d, n, half) = (self.plan.d as u64, self.taps.len(), (self.taps.len() / 2) as u64);
        let end = self.first + self.re.len() as u64;
        let mut c = (self.first + half).div_ceil(d) * d;
        let first_out = (c + half < end).then_some(c);
        while c + half < end {
            let at = (c - half - self.first) as usize;
            let (r, i) = (&self.re[at..at + n], &self.im[at..at + n]);
            let (mut sr, mut si) = (0.0f32, 0.0f32);
            for k in 0..n {
                sr += r[k] * self.taps[k];
                si += i[k] * self.taps[k];
            }
            out.push(Complex32::new(sr, si));
            c += d;
        }
        // (what the next output needs onwards kept)
        let keep_from = c.saturating_sub(half).max(self.first);
        let drop = (keep_from - self.first) as usize;
        self.re.drain(..drop);
        self.im.drain(..drop);
        self.first = keep_from;
        first_out
    }
}

/// The low-pass for decimating by `d`: flat to ±0.4 of the narrowed rate, `STOP_DB` down from ±0.6 of it (what folds
/// onto the kept part), unity at DC; a Kaiser-windowed sinc, odd length.
pub fn design(d: usize) -> Vec<f32> {
    let fo = 1.0 / d as f64; // the narrowed rate, in cycles a sample
    let (pass, stop) = (0.4 * fo, 0.6 * fo);
    let fc = (pass + stop) / 2.0;
    let dw = 2.0 * PI * (stop - pass);
    let beta = 0.1102 * (STOP_DB - 8.7);
    let mut n = ((STOP_DB - 8.0) / (2.285 * dw)).ceil() as usize + 1;
    if n.is_multiple_of(2) {
        n += 1;
    }
    let m = (n - 1) as f64 / 2.0;
    let i0b = bessel_i0(beta);
    let mut h: Vec<f64> = (0..n)
        .map(|k| {
            let t = k as f64 - m;
            let sinc = if t == 0.0 { 2.0 * fc } else { (2.0 * PI * fc * t).sin() / (PI * t) };
            let r = t / m;
            sinc * bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0b
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter_mut().for_each(|x| *x /= sum);
    h.into_iter().map(|x| x as f32).collect()
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone at `f` (absolute) through a device centred on `center`, its samples numbered from `first`.
    fn tone(f: f64, center: f64, fs: f64, first: u64, n: usize, amp: f32) -> Vec<Complex32> {
        (0..n)
            .map(|k| {
                let t = (first + k as u64) as f64;
                let c = ((f - center) / fs * t).rem_euclid(1.0);
                Complex32::from_polar(amp, (2.0 * PI * c) as f32)
            })
            .collect()
    }

    fn run(nw: &mut Narrow, x: &[Complex32], first: u64, center: f64, block: usize) -> (u64, Vec<Complex32>) {
        let (mut all, mut start, mut out) = (Vec::new(), None, Vec::new());
        for (i, ch) in x.chunks(block).enumerate() {
            let at = first + (i * block) as u64;
            if let Some(s) = nw.push(at, at, center, ch, &mut out) {
                start.get_or_insert(s);
            }
            all.extend_from_slice(&out);
        }
        (start.expect("outputs"), all)
    }

    /// Each output is the tone as it was at the input sample it's dated by, shifted to the narrowed centre: its
    /// level and its phase, wherever the blocks fall and whatever their size.
    #[test]
    fn an_output_is_the_input_at_the_sample_it_is_dated_by() {
        let fs = 2e6;
        for d in DECIMATIONS {
            let plan = Plan { d, center_hz: 909_000.0 };
            let (center, f) = (1_000_000.0, 909_000.0 + 0.3 * fs / d as f64);
            let first = 123_457u64;
            let x = tone(f, center, fs, first, 200_000, 0.5);
            for block in [1008usize, 4096, 777] {
                let mut nw = Narrow::new(plan, fs);
                let (start, y) = run(&mut nw, &x, first, center, block);
                assert_eq!(start % d as u64, 0, "dated on the decimation's grid");
                for (j, v) in y.iter().enumerate().skip(10).step_by(97) {
                    let t = start + (j * d) as u64;
                    let want = ((f - plan.center_hz) / fs * t as f64).rem_euclid(1.0);
                    let want = Complex32::from_polar(0.5, (2.0 * PI * want) as f32);
                    assert!((v - want).norm() < 0.5 * 0.006, "d {d} block {block} at {t}: {v} vs {want}");
                }
            }
        }
    }

    /// What would fold onto the kept part is gone: a tone just past its edge, and one far out, 70 dB down at least;
    /// one inside it within 0.05 dB.
    #[test]
    fn what_would_fold_in_is_taken_out() {
        let fs = 2e6;
        for d in DECIMATIONS {
            let fo = fs / d as f64;
            let plan = Plan { d, center_hz: 0.0 };
            let level = |f: f64| {
                let mut nw = Narrow::new(plan, fs);
                let x = tone(f, 0.0, fs, 0, 50 * design(d).len() + 20_000, 1.0);
                let (_, y) = run(&mut nw, &x, 0, 0.0, 4096);
                let tail = &y[y.len() / 2..];
                let p: f32 = tail.iter().map(|v| v.norm_sqr()).sum::<f32>() / tail.len() as f32;
                10.0 * (p as f64).log10()
            };
            assert!(level(0.39 * fo).abs() < 0.05, "d {d}: in band {:.3}", level(0.39 * fo));
            for f in [0.61 * fo, -0.61 * fo, 0.9 * fo, 3.3 * fo] {
                if f.abs() < fs / 2.0 {
                    assert!(level(f) < -70.0, "d {d}: {f} Hz {:.1} dB", level(f));
                }
            }
        }
    }

    /// A gap starts it afresh, its outputs still on the grid.
    #[test]
    fn a_gap_starts_it_afresh_on_the_grid() {
        let fs = 2e6;
        let mut nw = Narrow::new(Plan { d: 8, center_hz: 0.0 }, fs);
        let mut out = Vec::new();
        let x = tone(1000.0, 0.0, fs, 0, 50_000, 0.5);
        assert!(nw.push(0, 0, 0.0, &x, &mut out).is_some());
        let s = nw.push(1_000_003, 1_000_003, 0.0, &x, &mut out).expect("outputs");
        assert_eq!(s % 8, 0);
        assert!(s >= 1_000_003 + (design(8).len() / 2) as u64);
    }

    /// The most narrowing that holds what's needed and leaves the rate asked for; none for a span too wide.
    #[test]
    fn it_chooses_the_most_narrowing_that_holds_what_is_needed() {
        let fs = 2e6;
        let (wl, wh) = (909e3 - 700e3, 909e3 + 700e3);
        // a diversity tap's slice: 16, round it
        let p = choose(fs, wl, wh, 909e3 - 8e3, 909e3 + 8e3, 48e3, false).unwrap();
        assert_eq!((p.d, p.center_hz), (16, 909e3));
        // 300 kHz of panes: 4 (400 kHz clean at 500 kS/s)
        assert_eq!(choose(fs, wl, wh, 800e3, 1_100e3, 48e3, false).unwrap().d, 4);
        // an I/Q receiver wanting 192 kS/s out: 8 at most (250 kS/s)
        assert_eq!(choose(fs, wl, wh, 900e3, 918e3, 192e3, false).unwrap().d, 8);
        // near the window's edge: moved in, still holding it
        let p = choose(fs, wl, wh, wl + 1e3, wl + 10e3, 48e3, false).unwrap();
        assert!(p.holds(fs, wl + 1e3, wl + 10e3) && p.span(fs).0 >= wl);
        // the whole window: none
        assert!(choose(fs, wl, wh, wl, wh, 48e3, false).is_none());
    }

    /// The diversity slice comes at one rate (62.5 kS/s from 2 MS/s) at every narrowing, so a narrowed tuner's meets
    /// its partner's; with diversity, a narrowing whose slice wouldn't is never taken.
    #[test]
    fn the_diversity_slice_rate_is_the_same_at_every_narrowing() {
        let fs = 2e6;
        assert_eq!(slice_rate(fs), 62_500.0);
        for d in DECIMATIONS {
            assert_eq!(slice_rate(fs / d as f64), 62_500.0, "d {d}");
        }
        // (the HL2's 768 kS/s: 48 kS/s, as it was)
        assert_eq!(slice_rate(crate::windows::DDC_RATE), 48_000.0);
        let (wl, wh) = (209e3, 1_609e3);
        assert_eq!(choose(fs, wl, wh, 901e3, 917e3, 48e3, true).unwrap().d, 16);
        assert_eq!(choose(fs, wl, wh, 850e3, 1_000e3, 48e3, true).unwrap().d, 8);
    }
}
