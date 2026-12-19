//! Manual notches on a channel's complex baseband: each a pole-zero pair at its frequency,
//! `H(z) = g·(1 − e^{jω₀}z⁻¹)/(1 − r·e^{jω₀}z⁻¹)`, the zero on the unit circle (an infinitely deep null) and the pole
//! just inside it setting the width: r = 1 − π·bw/fs for a −3 dB width of `bw`; g = (1 + r)/2 for unity gain away
//! from it. Complex, so a notch acts on its own side of the carrier only (a heterodyne in LSB is notched where it is,
//! not mirrored).
//!
//! The filter's own length is no help here: a notch tens of Hz wide needs a time response far longer than the
//! channel filter's 20 ms, which would leave it a few dB deep. The recursive section has no such limit.

use num_complex::Complex32 as C;
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    /// Baseband frequency (Hz, either sign).
    pub hz: f64,
    /// −3 dB width (Hz).
    pub width: f64,
}

struct Section {
    spec: Spec,
    zero: C,
    pole: C,
    g: f32,
    x1: C,
    y1: C,
}

impl Section {
    fn new(spec: Spec, fs: f64) -> Section {
        let mut s = Section {
            spec,
            zero: C::new(1.0, 0.0),
            pole: C::new(0.0, 0.0),
            g: 1.0,
            x1: C::new(0.0, 0.0),
            y1: C::new(0.0, 0.0),
        };
        s.design(spec, fs);
        s
    }

    fn design(&mut self, spec: Spec, fs: f64) {
        let w = TAU * spec.hz / fs;
        let r = (1.0 - std::f64::consts::PI * spec.width / fs).clamp(0.5, 0.999_999);
        self.zero = C::from_polar(1.0, w as f32);
        self.pole = C::from_polar(r as f32, w as f32);
        self.g = ((1.0 + r) / 2.0) as f32;
        self.spec = spec;
    }

    #[inline]
    fn step(&mut self, x: C) -> C {
        // Direct form I: y = g·x − g·zero·x₁ + pole·y₁.
        let y = (x - self.zero * self.x1) * self.g + self.pole * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

/// The notches a channel has: set each block (a retune moves them all); a notch that stays keeps its state.
pub struct Bank {
    fs: f64,
    sections: Vec<Section>,
}

impl Bank {
    pub fn new(fs: f64) -> Bank {
        Bank { fs, sections: Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    /// The notches wanted now. Matched to the ones running by order; a moved or resized one is redesigned in place
    /// (its state carries on, so dragging one doesn't click), an added one starts from rest.
    pub fn set(&mut self, want: &[Spec], fs: f64) {
        if fs != self.fs {
            self.fs = fs;
            self.sections.clear();
        }
        self.sections.truncate(want.len());
        for (i, &s) in want.iter().enumerate() {
            match self.sections.get_mut(i) {
                Some(sec) if sec.spec != s => sec.design(s, fs),
                Some(_) => {}
                None => self.sections.push(Section::new(s, fs)),
            }
        }
    }

    pub fn process(&mut self, x: &mut [C]) {
        for sec in &mut self.sections {
            for v in x.iter_mut() {
                *v = sec.step(*v);
            }
            // (Denormals: settle the state to zero once it is negligible.)
            if sec.y1.norm_sqr() < 1e-30 {
                sec.y1 = C::new(0.0, 0.0);
            }
        }
    }
}

/// The strongest carrier among bins `from..=to` of an unwindowed spectrum (indices relative to bin 0, wrapping), if
/// it stands `min_db` over `n0` (the noise per bin): its position in bins, to a fraction (Jacobsen's three-bin
/// estimator, which suits the rectangular window), and how far it stands over the noise (dB). Bins inside `skip`
/// (ranges of bins, e.g. notches already placed) are passed over.
pub fn carrier(spectrum: &[C], from: i64, to: i64, n0: f32, min_db: f32, skip: &[(f64, f64)]) -> Option<(f64, f32)> {
    let n = spectrum.len() as i64;
    if !(n0 > 0.0) || to < from || n < 3 {
        return None;
    }
    let at = |k: i64| spectrum[k.rem_euclid(n) as usize];
    let (mut best, mut kb) = (0.0f32, from);
    for k in from..=to {
        if skip.iter().any(|&(a, b)| (k as f64) >= a && (k as f64) <= b) {
            continue;
        }
        let p = at(k).norm_sqr();
        if p > best {
            best = p;
            kb = k;
        }
    }
    let over = 10.0 * (best / n0).log10();
    let (a, b, c) = (at(kb - 1), at(kb), at(kb + 1));
    // A peak standing out of its surroundings, not a slope: with no window, a strong carrier outside the range leaks
    // into it, falling away bin by bin (and the noise on that makes little bumps). A carrier's main lobe is down
    // 20 dB or more three bins away; leakage is nearly flat over three bins.
    let side = at(kb - 3).norm_sqr().max(at(kb + 3).norm_sqr());
    if over < min_db || a.norm_sqr() > best || c.norm_sqr() > best || best < 4.0 * side {
        return None;
    }
    let den = b * 2.0 - a - c;
    let d = if den.norm_sqr() > 0.0 { ((a - c) / den).re.clamp(-0.5, 0.5) } else { 0.0 };
    Some((kb as f64 + d as f64, over))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_carrier_is_found_to_a_fraction_of_a_bin() {
        use rustfft::FftPlanner;
        let n = 30_720;
        let fft = FftPlanner::new().plan_fft_forward(n);
        let mut seed = 5u64;
        let mut u = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        for &k in &[200.0, 200.25, -731.5, 1_000.83] {
            // A tone 30 dB over the noise per bin, between bins; another search range without it finds nothing.
            let mut x: Vec<C> = (0..n)
                .map(|i| C::from_polar(0.05, (TAU * k * i as f64 / n as f64) as f32) + C::new(u(), u()) * 0.002)
                .collect();
            fft.process(&mut x);
            let n0 = noise_floor(&x);
            let lo = (k as i64) - 40;
            let (got, db) = carrier(&x, lo, lo + 80, n0, 15.0, &[]).expect("found");
            assert!((got - k).abs() < 0.06, "{k}: {got}");
            assert!(db > 20.0, "{k}: {db} dB");
            // Away from it, its leakage (well over the noise here) is not a carrier, on either side.
            assert!(carrier(&x, lo + 200, lo + 280, n0, 15.0, &[]).is_none());
            assert!(carrier(&x, lo - 280, lo - 200, n0, 15.0, &[]).is_none());
            // Under a notch already: passed over (nothing else here).
            assert!(carrier(&x, lo, lo + 80, n0, 15.0, &[(k - 3.0, k + 3.0)]).is_none());
        }
    }

    /// The median bin's energy: the noise under a single tone.
    fn noise_floor(x: &[C]) -> f32 {
        let mut p: Vec<f32> = x.iter().map(|z| z.norm_sqr()).collect();
        p.sort_by(|a, b| a.total_cmp(b));
        p[p.len() / 2] / std::f32::consts::LN_2
    }

    const FS: f64 = 48_000.0;

    /// The bank's steady-state gain (dB) for a tone at `hz`.
    fn gain_db(bank: &mut Bank, hz: f64) -> f64 {
        let n = 48_000;
        let mut x: Vec<C> = (0..n).map(|i| C::from_polar(1.0, (TAU * hz * i as f64 / FS) as f32)).collect();
        bank.process(&mut x);
        let p: f32 = x[n / 2..].iter().map(|z| z.norm_sqr()).sum::<f32>() / (n / 2) as f32;
        10.0 * (p as f64).log10()
    }

    #[test]
    fn a_notch_is_deep_at_its_frequency_and_flat_away() {
        for (hz, width) in [(1_000.0, 50.0), (-700.0, 20.0), (2_400.0, 200.0)] {
            let mut b = Bank::new(FS);
            b.set(&[Spec { hz, width }], FS);
            let at = gain_db(&mut b, hz);
            assert!(at < -60.0, "{hz}: {at} dB at the notch");
            // −3 dB at the half width either side.
            for e in [hz - width / 2.0, hz + width / 2.0] {
                let g = gain_db(&mut b, e);
                assert!((g + 3.0).abs() < 0.6, "{hz}: {g} dB at {e}");
            }
            // Flat a few widths away, on both sides (and on the other side of the carrier).
            for f in [hz - 10.0 * width, hz + 10.0 * width, -hz] {
                let g = gain_db(&mut b, f);
                assert!(g.abs() < 0.1, "{hz}: {g} dB at {f}");
            }
        }
    }

    #[test]
    fn notches_stack_and_follow_a_move() {
        let mut b = Bank::new(FS);
        b.set(&[Spec { hz: 600.0, width: 40.0 }, Spec { hz: 1_500.0, width: 40.0 }], FS);
        assert!(gain_db(&mut b, 600.0) < -60.0);
        assert!(gain_db(&mut b, 1_500.0) < -60.0);
        assert!(gain_db(&mut b, 1_050.0).abs() < 0.2);
        // Moved (a retune shifts the baseband): the null goes with it.
        b.set(&[Spec { hz: 700.0, width: 40.0 }, Spec { hz: 1_500.0, width: 40.0 }], FS);
        assert!(gain_db(&mut b, 700.0) < -60.0);
        assert!(gain_db(&mut b, 600.0) > -1.0);
        b.set(&[], FS);
        assert!(b.is_empty());
        assert!(gain_db(&mut b, 1_500.0).abs() < 1e-6);
    }
}
