//! The broadcast rack's voice stages, after the EQ and before the leveller (the order of an eSSB rack: EQ, de-esser,
//! enhancer, then the compressors):
//!
//! - **De-esser**: the "s" sounds (their energy, 4.5 to 9 kHz in the mic, a side-chain taken before the pre-filter
//!   cuts it) turn down the voice above a crossover, so a presence boost and heavy compression don't make them
//!   harsh. Split band: the part under the crossover is never touched, and low + high = the input exactly.
//! - **Bass enhancer** (the "big bottom" of the rack enhancers): the band under a tuning frequency, compressed hard
//!   (so quiet and loud lows come out alike) and mixed back in: a dense, even bottom end that a plain EQ boost
//!   (which only makes the loud lows louder) doesn't give.
//! - **Exciter**: the band over a tuning frequency through a soft saturator; only the harmonics it makes (not the
//!   band itself) are mixed back, high-passed: brightness and presence that follow the voice, without an EQ's hiss.
//!
//! Off, each passes the audio untouched; switching or changing the amounts moves smoothly (no click).

use crate::tx::{Biquad, RATE};
use std::f32::consts::FRAC_1_SQRT_2;

fn coef(ms: f32) -> f32 {
    1.0 - (-1.0 / (ms.max(0.01) / 1000.0 * RATE)).exp()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeEsserParams {
    pub on: bool,
    /// The "s" band's level (dBFS, a sine's peak) above which it acts.
    pub threshold_dbfs: f32,
    /// The deepest cut of the voice above the crossover, dB (≤ 0).
    pub range_db: f32,
    /// The crossover: what's above it is turned down, Hz.
    pub hz: f32,
}

impl Default for DeEsserParams {
    fn default() -> Self {
        DeEsserParams { on: false, threshold_dbfs: -30.0, range_db: -8.0, hz: 3_000.0 }
    }
}

impl DeEsserParams {
    pub fn clamped(self) -> Self {
        DeEsserParams {
            on: self.on,
            threshold_dbfs: self.threshold_dbfs.clamp(-60.0, 0.0),
            range_db: self.range_db.clamp(-20.0, 0.0),
            hz: self.hz.clamp(1_500.0, 5_000.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnhancerParams {
    pub bass_on: bool,
    /// The bass band's top, Hz.
    pub bass_hz: f32,
    /// How much of the compressed bass is added: its level at the reference, dB over the dry (0..12).
    pub bass_db: f32,
    pub exciter_on: bool,
    /// The band that's excited starts here, Hz.
    pub exciter_hz: f32,
    /// How much of the harmonics is added, 0..100 %.
    pub exciter_pct: f32,
}

impl Default for EnhancerParams {
    fn default() -> Self {
        EnhancerParams {
            bass_on: false,
            bass_hz: 120.0,
            bass_db: 6.0,
            exciter_on: false,
            exciter_hz: 1_500.0,
            exciter_pct: 30.0,
        }
    }
}

impl EnhancerParams {
    pub fn clamped(self) -> Self {
        EnhancerParams {
            bass_on: self.bass_on,
            bass_hz: self.bass_hz.clamp(60.0, 250.0),
            bass_db: self.bass_db.clamp(0.0, 12.0),
            exciter_on: self.exciter_on,
            exciter_hz: self.exciter_hz.clamp(800.0, 4_000.0),
            exciter_pct: self.exciter_pct.clamp(0.0, 100.0),
        }
    }
}

pub struct DeEsser {
    side_hp: [Biquad; 2],
    side_lp: Biquad,
    split: [Biquad; 2],
    split_hz: f32,
    ms: f32,
    /// The cut in force, dB (≤ 0).
    pub gain_db: f32,
    /// The "s" band's level now (a sine's peak, dBFS): what the threshold is against.
    pub level_dbfs: f32,
}

impl Default for DeEsser {
    fn default() -> Self {
        Self::new()
    }
}

impl DeEsser {
    pub fn new() -> DeEsser {
        DeEsser {
            side_hp: [Biquad::highpass(4_500.0, FRAC_1_SQRT_2); 2],
            side_lp: Biquad::lowpass(9_000.0, FRAC_1_SQRT_2),
            split: [Biquad::lowpass(3_000.0, FRAC_1_SQRT_2); 2],
            split_hz: 3_000.0,
            ms: 0.0,
            gain_db: 0.0,
            level_dbfs: -120.0,
        }
    }

    /// One sample: `side` is the voice before the pre-filter (where the "s" energy still is), `x` the voice to
    /// treat. Returns the treated sample; `gain_db` is the cut in force.
    #[inline]
    pub fn run(&mut self, side: f32, x: f32, p: &DeEsserParams) -> f32 {
        if (p.hz - self.split_hz).abs() > 0.5 {
            self.split_hz = p.hz;
            for b in self.split.iter_mut() {
                b.retune(Biquad::lowpass(p.hz, FRAC_1_SQRT_2));
            }
        }
        let mut s = side;
        for b in self.side_hp.iter_mut() {
            s = b.run(s);
        }
        s = self.side_lp.run(s);
        self.ms += coef(2.0) * (s * s - self.ms);
        let lvl = 10.0 * self.ms.max(1e-12).log10() + 3.01;
        self.level_dbfs = lvl;
        let want = if p.on && lvl > p.threshold_dbfs {
            (-(lvl - p.threshold_dbfs) * 0.75).max(p.range_db.min(0.0))
        } else {
            0.0
        };
        let a = if want < self.gain_db { coef(0.5) } else { coef(60.0) };
        self.gain_db += a * (want - self.gain_db);
        let mut lo = x;
        for b in self.split.iter_mut() {
            lo = b.run(lo);
        }
        if self.gain_db > -0.001 && !p.on {
            self.gain_db = 0.0;
            return x;
        }
        lo + (x - lo) * 10f32.powf(self.gain_db / 20.0)
    }
}

pub struct Enhancer {
    bass_lp: Biquad,
    bass_tuned: f32,
    bass_env: f32,
    bass_mix: f32,
    exc_hp: Biquad,
    exc_out_hp: Biquad,
    exc_tuned: f32,
    exc_mix: f32,
    /// The last sample's lift of the bass band, dB (for the meter).
    pub bass_lift_db: f32,
    /// The last sample's added harmonics, magnitude (for the meter).
    pub exciter_level: f32,
}

impl Default for Enhancer {
    fn default() -> Self {
        Self::new()
    }
}

/// The bass band's level the enhancer holds it to (before the mix), linear: about −18 dBFS.
const BASS_REF: f32 = 0.126;
/// The exciter's drive into its saturator.
const EXC_DRIVE: f32 = 6.0;

impl Enhancer {
    pub fn new() -> Enhancer {
        Enhancer {
            bass_lp: Biquad::lowpass(120.0, FRAC_1_SQRT_2),
            bass_tuned: 120.0,
            bass_env: 0.0,
            bass_mix: 0.0,
            exc_hp: Biquad::highpass(1_500.0, FRAC_1_SQRT_2),
            exc_out_hp: Biquad::highpass(1_500.0, FRAC_1_SQRT_2),
            exc_tuned: 1_500.0,
            exc_mix: 0.0,
            bass_lift_db: 0.0,
            exciter_level: 0.0,
        }
    }

    #[inline]
    pub fn run(&mut self, x: f32, p: &EnhancerParams) -> f32 {
        if (p.bass_hz - self.bass_tuned).abs() > 0.5 {
            self.bass_tuned = p.bass_hz;
            self.bass_lp.retune(Biquad::lowpass(p.bass_hz, FRAC_1_SQRT_2));
        }
        if (p.exciter_hz - self.exc_tuned).abs() > 0.5 {
            self.exc_tuned = p.exciter_hz;
            self.exc_hp.retune(Biquad::highpass(p.exciter_hz, FRAC_1_SQRT_2));
            self.exc_out_hp.retune(Biquad::highpass(p.exciter_hz, FRAC_1_SQRT_2));
        }
        // The mixes glide to their settings over ~20 ms.
        let glide = coef(20.0);
        let bass_to = if p.bass_on { 10f32.powf(p.bass_db.clamp(0.0, 12.0) / 20.0) - 1.0 } else { 0.0 };
        self.bass_mix += glide * (bass_to - self.bass_mix);
        let exc_to = if p.exciter_on { p.exciter_pct.clamp(0.0, 100.0) / 100.0 * 2.0 } else { 0.0 };
        self.exc_mix += glide * (exc_to - self.exc_mix);
        // Bass: the band, held near the reference level (a 4:1 compressor, fast attack, slow release; at most
        // 12 dB of make-up, so silence isn't raised), added.
        // (One second-order low-pass: its phase lag stays near 60° in the band, so what's added reinforces the
        // dry bass; a steeper one would lag past 90° and partly cancel it.)
        let lo = self.bass_lp.run(x);
        let a = lo.abs();
        self.bass_env += if a > self.bass_env { coef(5.0) } else { coef(150.0) } * (a - self.bass_env);
        let g = (BASS_REF / self.bass_env.max(1e-6)).powf(0.75).clamp(0.25, 4.0);
        // Exciter: the harmonics only (the saturated band less the band), high-passed again.
        let hi = self.exc_hp.run(x);
        let h = self
            .exc_out_hp
            .run((EXC_DRIVE * hi).tanh() / EXC_DRIVE - hi + 0.15 * (EXC_DRIVE * hi).tanh().powi(2) / EXC_DRIVE);
        if self.bass_mix.abs() < 1e-5 && self.exc_mix.abs() < 1e-5 && !p.bass_on && !p.exciter_on {
            self.bass_lift_db = 0.0;
            self.exciter_level = 0.0;
            return x;
        }
        self.bass_lift_db = 20.0 * (1.0 + self.bass_mix * g).log10();
        self.exciter_level = (self.exc_mix * h).abs();
        x + self.bass_mix * lo * g + self.exc_mix * h
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sine(f: f32, db: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| 10f32.powf(db / 20.0) * (2.0 * PI * f * i as f32 / RATE).sin()).collect()
    }
    fn amp(x: &[f32], f: f32) -> f32 {
        let s = &x[x.len() / 2..];
        let (mut re, mut im) = (0f32, 0f32);
        for (i, &v) in s.iter().enumerate() {
            let w = 2.0 * PI * f * i as f32 / RATE;
            re += v * w.cos();
            im -= v * w.sin();
        }
        2.0 * (re * re + im * im).sqrt() / s.len() as f32
    }
    fn db(v: f32) -> f32 {
        20.0 * v.max(1e-9).log10()
    }

    #[test]
    fn de_esser_cuts_the_top_on_an_s_and_leaves_the_rest() {
        let p = DeEsserParams { on: true, ..Default::default() };
        // A voice at 500 Hz and 3.5 kHz, with a loud "s" (6 kHz) in the side-chain.
        let voice: Vec<f32> =
            sine(500.0, -12.0, 24_000).iter().zip(sine(3_500.0, -20.0, 24_000)).map(|(a, b)| a + b).collect();
        let s = sine(6_000.0, -10.0, 24_000);
        let mut d = DeEsser::new();
        let out: Vec<f32> = voice.iter().zip(&s).map(|(&v, &si)| d.run(v + si, v, &p)).collect();
        assert!((d.gain_db - -8.0).abs() < 0.1, "{}", d.gain_db);
        assert!((db(amp(&out, 500.0)) - db(amp(&voice, 500.0))).abs() < 0.5);
        assert!(db(amp(&out, 3_500.0)) < db(amp(&voice, 3_500.0)) - 6.0);
        // No "s": nothing changes.
        let mut d = DeEsser::new();
        let out: Vec<f32> = voice.iter().map(|&v| d.run(v, v, &p)).collect();
        assert!(out.iter().zip(&voice).all(|(a, b)| (a - b).abs() < 1e-5));
        // Off: the input exactly.
        let mut d = DeEsser::new();
        let off = DeEsserParams::default();
        assert!(voice.iter().zip(&s).all(|(&v, &si)| d.run(v + si, v, &off) == v));
    }

    #[test]
    fn bass_enhancer_evens_out_and_raises_the_lows() {
        let p = EnhancerParams { bass_on: true, bass_db: 6.0, ..Default::default() };
        let gain_at = |lvl: f32| {
            let x = sine(80.0, lvl, 48_000);
            let mut e = Enhancer::new();
            let y: Vec<f32> = x.iter().map(|&v| e.run(v, &p)).collect();
            db(amp(&y, 80.0)) - db(amp(&x, 80.0))
        };
        // Quiet lows are lifted more than loud ones (the band is compressed before it's added).
        let (quiet, loud) = (gain_at(-36.0), gain_at(-12.0));
        assert!(quiet > loud + 3.0 && quiet > 6.0 && loud > 0.5, "quiet {quiet} loud {loud}");
        // The mids are hardly touched (the band's filter lets −37 dB of 1 kHz through, raised at most 12 dB).
        let x = sine(1_000.0, -12.0, 48_000);
        let mut e = Enhancer::new();
        let y: Vec<f32> = x.iter().map(|&v| e.run(v, &p)).collect();
        assert!((db(amp(&y, 1_000.0)) - -12.0).abs() < 1.0, "{}", db(amp(&y, 1_000.0)));
    }

    #[test]
    fn exciter_adds_harmonics_over_its_band_only() {
        let p = EnhancerParams { exciter_on: true, exciter_pct: 50.0, ..Default::default() };
        let x = sine(1_800.0, -6.0, 48_000);
        let mut e = Enhancer::new();
        let y: Vec<f32> = x.iter().map(|&v| e.run(v, &p)).collect();
        // The 3rd harmonic appears (and the 2nd, from the even part), well under the tone.
        assert!(db(amp(&y, 5_400.0)) > -50.0 && db(amp(&y, 3_600.0)) > -60.0);
        assert!(db(amp(&y, 5_400.0)) < -12.0);
        // A low tone (under the band) gets nothing.
        let x = sine(300.0, -6.0, 48_000);
        let mut e = Enhancer::new();
        let y: Vec<f32> = x.iter().map(|&v| e.run(v, &p)).collect();
        assert!(db(amp(&y, 900.0)) < -60.0);
    }

    #[test]
    fn off_passes_exactly_and_switching_glides() {
        let x = sine(1_000.0, -6.0, 9_600);
        let mut e = Enhancer::new();
        let off = EnhancerParams::default();
        assert!(x.iter().all(|&v| e.run(v, &off) == v));
        let on =
            EnhancerParams { bass_on: true, bass_db: 12.0, exciter_on: true, exciter_pct: 100.0, ..Default::default() };
        let y: Vec<f32> = x.iter().map(|&v| e.run(v, &on)).collect();
        let worst = y.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
        assert!(worst < 0.2, "{worst}");
    }

    #[test]
    fn clamps() {
        let d = DeEsserParams { on: true, threshold_dbfs: 9.0, range_db: -99.0, hz: 1.0 }.clamped();
        assert_eq!((d.threshold_dbfs, d.range_db, d.hz), (0.0, -20.0, 1_500.0));
        let e = EnhancerParams {
            bass_on: true,
            bass_hz: 9_999.0,
            bass_db: -3.0,
            exciter_on: true,
            exciter_hz: 1.0,
            exciter_pct: 300.0,
        }
        .clamped();
        assert_eq!((e.bass_hz, e.bass_db, e.exciter_hz, e.exciter_pct), (250.0, 0.0, 800.0, 100.0));
    }
}
