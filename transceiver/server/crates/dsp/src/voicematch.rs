//! Match my voice: the microphone's long-term average spectrum, measured over a stretch of the operator's speech, and
//! the graphic EQ that brings it to standard speech's. The TX profiles are designed against standard speech, so with
//! this correction in front of them they give their intended sound whatever the microphone and voice. It runs once,
//! when the operator asks, and the correction then stays as it is: it belongs to the microphone, not the profile.

use crate::eq::GRAPHIC_HZ;
use crate::tx::RATE;
use rustfft::num_complex::Complex32 as C;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// ANSI S3.5-1997's standard speech spectrum level at normal vocal effort: (1/3-octave centre, Hz; dB/Hz).
pub const LTASS: [(f32, f32); 17] = [
    (160.0, 32.41),
    (200.0, 34.48),
    (250.0, 34.75),
    (315.0, 33.98),
    (400.0, 34.59),
    (500.0, 34.27),
    (630.0, 32.06),
    (800.0, 28.30),
    (1_000.0, 25.01),
    (1_250.0, 23.00),
    (1_600.0, 20.15),
    (2_000.0, 17.32),
    (2_500.0, 13.18),
    (3_150.0, 11.55),
    (4_000.0, 9.33),
    (5_000.0, 5.31),
    (6_300.0, 2.59),
];

/// Standard speech's spectrum level at `f` (dB/Hz): the table interpolated in log frequency, flat beyond its ends.
pub fn ltass_db(f: f32) -> f32 {
    let (first, last) = (LTASS[0], LTASS[LTASS.len() - 1]);
    // (NaN and below the table alike take its first value)
    if !(f > first.0) {
        return first.1;
    }
    if f >= last.0 {
        return last.1;
    }
    let i = LTASS.iter().position(|p| p.0 > f).unwrap_or(LTASS.len() - 1);
    let (a, b) = (LTASS[i - 1], LTASS[i]);
    let t = (f / a.0).ln() / (b.0 / a.0).ln();
    a.1 + t * (b.1 - a.1)
}

/// Frame (43 ms at 48 kHz, 23 Hz bins: fine enough for the bottom graphic bands) and hop (50 % overlap).
pub const N: usize = 2048;
const HOP: usize = N / 2;
/// Seconds of speech the measurement wants: enough for a long-term average that no one sentence colours.
pub const NEED_S: f32 = 20.0;
/// A frame is speech when it's over this (dBFS RMS) and within `RANGE_DB` of the loudest lately: pauses, breaths
/// and room noise then don't count, however long the operator takes.
const FLOOR_DBFS: f32 = -60.0;
const RANGE_DB: f32 = 30.0;
/// The loudest lately falls 1 dB a second: a thump on the microphone stops quieter speech counting only briefly.
const DECAY_DB: f32 = HOP as f32 / RATE;
/// The correction's range, dB.
pub const MAX_DB: f32 = 12.0;

/// The measurement: fed the microphone's audio a block at a time, it gathers the power spectrum of the frames that
/// are speech until it has `NEED_S` seconds of them.
pub struct Meter {
    fft: Arc<dyn Fft<f32>>,
    win: Vec<f32>,
    inbuf: Vec<f32>,
    buf: Vec<C>,
    scratch: Vec<C>,
    /// The speech frames' power spectra summed (bins 0..=N/2), and how many.
    pow: Vec<f64>,
    frames: u32,
    /// The loudest frame lately, dBFS RMS.
    max_db: f32,
}

impl Default for Meter {
    fn default() -> Self {
        Meter::new()
    }
}

impl Meter {
    pub fn new() -> Meter {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let scratch = vec![C::default(); fft.get_inplace_scratch_len()];
        Meter {
            fft,
            win: (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).collect(),
            inbuf: Vec::with_capacity(N + crate::tx::BLOCK),
            buf: vec![C::default(); N],
            scratch,
            pow: vec![0.0; N / 2 + 1],
            frames: 0,
            max_db: -120.0,
        }
    }

    /// Seconds of speech gathered.
    pub fn speech_s(&self) -> f32 {
        self.frames as f32 * HOP as f32 / RATE
    }

    pub fn done(&self) -> bool {
        self.speech_s() >= NEED_S
    }

    /// More audio (any length); nothing once done.
    pub fn push(&mut self, x: &[f32]) {
        for &v in x {
            if self.done() {
                self.inbuf.clear();
                return;
            }
            self.inbuf.push(v);
            if self.inbuf.len() == N {
                self.frame();
                self.inbuf.drain(..HOP);
            }
        }
    }

    fn frame(&mut self) {
        let ms = self.inbuf.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / N as f64;
        let level = (10.0 * ms.max(1e-20).log10()) as f32;
        self.max_db = level.max(self.max_db - DECAY_DB);
        if level < FLOOR_DBFS || level < self.max_db - RANGE_DB {
            return;
        }
        for ((b, &v), &w) in self.buf.iter_mut().zip(&self.inbuf).zip(&self.win) {
            *b = C::new(v * w, 0.0);
        }
        self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
        for (p, b) in self.pow.iter_mut().zip(&self.buf) {
            *p += b.norm_sqr() as f64;
        }
        self.frames += 1;
    }

    /// The measured spectrum level in each graphic band (dB/Hz, a full-scale RMS of 1), and standard speech's over
    /// the same bins; None before any speech.
    pub fn band_levels(&self) -> Option<([f32; 10], [f32; 10])> {
        if self.frames == 0 {
            return None;
        }
        // One-sided PSD of the Hann-windowed frames.
        let w2: f64 = self.win.iter().map(|&w| (w as f64) * (w as f64)).sum();
        let scale = 2.0 / (RATE as f64 * w2 * self.frames as f64);
        let hz = RATE / N as f32;
        let mut meas = [0f32; 10];
        let mut refr = [0f32; 10];
        for i in 0..10 {
            let (a, b) = band_bins(i);
            let (mut m, mut r) = (0f64, 0f64);
            for k in a..=b {
                m += self.pow[k] * scale;
                r += 10f64.powf(ltass_db(k as f32 * hz) as f64 / 10.0);
            }
            let n = (b - a + 1) as f64;
            meas[i] = (10.0 * (m / n).max(1e-20).log10()) as f32;
            refr[i] = (10.0 * (r / n).log10()) as f32;
        }
        Some((meas, refr))
    }

    /// The correction at the graphic EQ's centres (dB), from what's been gathered; None before any speech.
    pub fn gains_db(&self) -> Option<[f32; 10]> {
        self.band_levels().map(|(m, r)| correction(&m, &r))
    }
}

/// The FFT bins of graphic band `i`: between the geometric midpoints to its neighbours (the end bands as wide
/// again beyond their centres), at least one.
fn band_bins(i: usize) -> (usize, usize) {
    let c = GRAPHIC_HZ[i];
    let lo = if i == 0 { c * c / (c * GRAPHIC_HZ[1]).sqrt() } else { (c * GRAPHIC_HZ[i - 1]).sqrt() };
    let hi = if i == 9 { c * c / (c * GRAPHIC_HZ[8]).sqrt() } else { (c * GRAPHIC_HZ[i + 1]).sqrt() };
    let bin = |f: f32| f / RATE * N as f32;
    let a = (bin(lo).ceil() as usize).clamp(1, N / 2);
    let b = ((bin(hi).ceil() as usize).saturating_sub(1)).clamp(a, N / 2);
    (a, b)
}

/// The graphic EQ that takes the measured band levels to standard speech's (both dB, at `GRAPHIC_HZ`): the
/// difference, less its mean over 400 Hz–2.5 kHz (the voice's middle keeps its level, so the drive and the
/// compression stay where they were), limited: the two lowest bands only cut (boosting rumble and handling noise
/// helps no one), 6.3 kHz left alone (outside an SSB passband), the rest ±`MAX_DB`.
pub fn correction(measured: &[f32; 10], reference: &[f32; 10]) -> [f32; 10] {
    let d: Vec<f32> = reference.iter().zip(measured).map(|(r, m)| r - m).collect();
    let mid: Vec<usize> = (0..10).filter(|&i| (400.0..=2_500.0).contains(&GRAPHIC_HZ[i])).collect();
    let norm = mid.iter().map(|&i| d[i]).sum::<f32>() / mid.len() as f32;
    std::array::from_fn(|i| {
        let v = d[i] - norm;
        let v = if v.is_finite() { v } else { 0.0 };
        match i {
            0 | 1 => v.clamp(-MAX_DB, 0.0),
            9 => 0.0,
            _ => v.clamp(-MAX_DB, MAX_DB),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pseudo-random sequence (an LCG's top bits), uniform in −1..1.
    fn lcg(seed: &mut u64) -> f32 {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((*seed >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }

    /// Noise of the spectrum `shape` (dB at each frequency), 2^`log2n` samples at `rms_dbfs`: random phases at
    /// every frequency of one long inverse FFT.
    fn shaped(log2n: u32, shape: impl Fn(f32) -> f32, rms_dbfs: f32, mut seed: u64) -> Vec<f32> {
        let n = 1usize << log2n;
        let mut x = vec![C::default(); n];
        for k in 1..n / 2 {
            let f = k as f32 * RATE / n as f32;
            let a = 10f32.powf(shape(f) / 20.0);
            let ph = std::f32::consts::PI * lcg(&mut seed);
            x[k] = C::from_polar(a, ph);
            x[n - k] = x[k].conj();
        }
        FftPlanner::new().plan_fft_inverse(n).process(&mut x);
        let y: Vec<f32> = x.iter().map(|z| z.re).collect();
        let rms = (y.iter().map(|v| v * v).sum::<f32>() / n as f32).sqrt();
        let g = 10f32.powf(rms_dbfs / 20.0) / rms;
        y.iter().map(|v| v * g).collect()
    }

    fn white(n: usize, rms_dbfs: f32, seed: &mut u64) -> Vec<f32> {
        // (uniform: RMS 1/√3)
        let g = 10f32.powf(rms_dbfs / 20.0) * 3f32.sqrt();
        (0..n).map(|_| lcg(seed) * g).collect()
    }

    fn measure(x: &[f32]) -> Meter {
        let mut m = Meter::new();
        for b in x.chunks(crate::tx::BLOCK) {
            m.push(b);
        }
        m
    }

    #[test]
    fn the_standard_speech_spectrum_is_interpolated_in_log_frequency() {
        assert_eq!(ltass_db(1_000.0), 25.01);
        assert_eq!(ltass_db(50.0), 32.41);
        assert_eq!(ltass_db(10_000.0), 2.59);
        assert_eq!(ltass_db(f32::NAN), 32.41);
        // Halfway in log frequency between 1 and 1.25 kHz: halfway in dB.
        assert!((ltass_db((1_000f32 * 1_250.0).sqrt()) - (25.01 + 23.00) / 2.0).abs() < 1e-3);
    }

    #[test]
    fn standard_speech_needs_no_correction() {
        let m = measure(&shaped(21, ltass_db, -20.0, 1));
        assert!(m.done(), "{} s", m.speech_s());
        let g = m.gains_db().unwrap();
        assert!(g.iter().all(|v| v.abs() < 1.5), "{g:?}");
    }

    #[test]
    fn a_bass_heavy_voice_is_lifted_towards_the_top() {
        // Standard speech falling a further 6 dB an octave above 500 Hz.
        let tilt = |f: f32| if f > 500.0 { 6.0 * (f / 500.0).log2() } else { 0.0 };
        let m = measure(&shaped(21, |f| ltass_db(f) - tilt(f), -20.0, 2));
        let g = m.gains_db().unwrap();
        // What it lacks at each centre, less the mean over 400 Hz–2.5 kHz.
        let mid = [400.0, 630.0, 1_000.0, 1_600.0, 2_500.0].map(tilt).iter().sum::<f32>() / 5.0;
        for (i, &f) in GRAPHIC_HZ.iter().enumerate().take(9) {
            let want = (tilt(f) - mid).min(if i < 2 { 0.0 } else { MAX_DB });
            assert!((g[i] - want).abs() < 1.5, "{f} Hz: {} dB, want {want} ({g:?})", g[i]);
        }
        assert!(g[3..9].windows(2).all(|w| w[1] > w[0]), "{g:?}");
        assert_eq!(g[9], 0.0);
    }

    #[test]
    fn only_speech_counts() {
        let mut seed = 3;
        // Silence, and noise under the floor: nothing.
        assert_eq!(measure(&vec![0.0; 96_000]).speech_s(), 0.0);
        assert!(measure(&vec![0.0; 96_000]).gains_db().is_none());
        assert_eq!(measure(&white(96_000, -70.0, &mut seed)).speech_s(), 0.0);
        // Two seconds of voice, then five of room noise 45 dB under it (over the floor): the voice's two seconds.
        let mut x = white(96_000, -12.0, &mut seed);
        x.extend(white(240_000, -57.0, &mut seed));
        let s = measure(&x).speech_s();
        assert!((1.9..=2.1).contains(&s), "{s} s");
        // The same noise alone counts (nothing louder to judge it by).
        assert!(measure(&white(96_000, -57.0, &mut seed)).speech_s() > 1.9);
    }

    #[test]
    fn it_stops_when_it_has_enough() {
        let mut seed = 4;
        let m = measure(&white(48_000 * 25, -20.0, &mut seed));
        assert!(m.done());
        assert!((m.speech_s() - NEED_S).abs() < 0.05, "{} s", m.speech_s());
    }

    #[test]
    fn the_correction_is_limited() {
        let r = [0.0; 10];
        // 63 and 125 Hz lacking 30 dB: never boosted. 250 Hz 30 dB too loud: cut 12. 4 kHz lacking 30: boosted 12.
        // 6.3 kHz lacking: left. The middle (400 Hz–2.5 kHz) as it should be, so nothing moves the normalisation.
        let m = [-30.0, -30.0, 30.0, 0.0, 0.0, 0.0, 0.0, 0.0, -30.0, -30.0];
        assert_eq!(correction(&m, &r), [0.0, 0.0, -12.0, 0.0, 0.0, 0.0, 0.0, 0.0, 12.0, 0.0]);
        // The bottom bands too loud: cut, within the limit.
        let m = [6.0, 20.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(correction(&m, &r)[..2], [-6.0, -12.0]);
        // The level overall doesn't matter: the middle's mean is taken off.
        let m = [10.0; 10];
        assert_eq!(correction(&m, &r), [0.0; 10]);
        // Nothing at all in a band (no energy): a finite limit, not NaN.
        let m = [-200.0, -200.0, -200.0, 0.0, 0.0, 0.0, 0.0, 0.0, -200.0, -200.0];
        assert_eq!(correction(&m, &r), [0.0, 0.0, 12.0, 0.0, 0.0, 0.0, 0.0, 0.0, 12.0, 0.0]);
    }

    #[test]
    fn the_bands_meet_without_gaps() {
        for i in 0..9 {
            assert_eq!(band_bins(i).1 + 1, band_bins(i + 1).0, "band {i}");
        }
        assert!(band_bins(0).0 >= 1);
    }
}
