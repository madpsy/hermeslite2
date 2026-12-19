//! The PureSignal panel's measurement (no correction yet): the transmitted signal as the ADC sees it during key-down
//! (a raw receiver's I/Q at the TX frequency), its spectrum around the carrier and, with a two-tone test, the
//! intermodulation products.

use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// FFT length: at 24 kHz, 2.9 Hz bins and 0.34 s a block.
const N: usize = 8_192;
/// Blocks in the average's memory.
const TRACK: u32 = 8;
/// The spectrum sent: this many points over ±SPAN Hz of the carrier.
pub const POINTS: usize = 600;
pub const SPAN_HZ: f32 = 6_000.0;
/// Between the passband's edge and where splatter is measured (the filter's skirt).
pub const SPLATTER_GUARD_HZ: f32 = 300.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imd {
    /// Each order's worse product, dB relative to one tone (both tones' mean).
    pub imd3_dbc: f32,
    pub imd5_dbc: f32,
    pub imd7_dbc: f32,
    /// The two tones' difference, dB (an unequal pair reads as a gain slope or a tone in the filter's skirt).
    pub tone_balance_db: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PsResult {
    /// dB relative to the strongest bin, POINTS over −SPAN_HZ..+SPAN_HZ of the carrier (each the peak of its bins).
    pub spectrum: Vec<f32>,
    /// FFT blocks measured (this over); the average weighs the latest `TRACK`.
    pub blocks: u32,
    pub imd: Option<Imd>,
}

pub struct PsAnalyser {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
    acc: Vec<f32>,
    blocks: u32,
    fill: Vec<Complex32>,
    rate: f32,
}

impl Default for PsAnalyser {
    fn default() -> Self {
        Self::new(24_000.0)
    }
}

impl PsAnalyser {
    pub fn new(rate: f32) -> PsAnalyser {
        let fft = FftPlanner::new().plan_fft_forward(N);
        // 4-term Blackman–Harris: −92 dB sidelobes, so −60 dBc products aren't hidden by the tones' leakage.
        let window = (0..N)
            .map(|i| {
                let x = 2.0 * std::f32::consts::PI * i as f32 / N as f32;
                0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos()
            })
            .collect();
        PsAnalyser {
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            window,
            buf: vec![Complex32::default(); N],
            acc: vec![0.0; N],
            blocks: 0,
            fill: Vec::with_capacity(N),
            rate,
        }
    }

    /// A new over: start again.
    pub fn reset(&mut self) {
        self.acc.iter_mut().for_each(|v| *v = 0.0);
        self.blocks = 0;
        self.fill.clear();
    }

    pub fn blocks(&self) -> u32 {
        self.blocks
    }

    /// I/Q at the carrier (0 Hz = the TX frequency), at the analyser's rate.
    pub fn push(&mut self, iq: &[Complex32]) {
        for &z in iq {
            self.fill.push(z);
            if self.fill.len() == N {
                for ((b, &x), &w) in self.buf.iter_mut().zip(&self.fill).zip(&self.window) {
                    *b = x * w;
                }
                self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
                // The mean of the blocks so far, then an exponential average over the last TRACK of them (about 1.4 s
                // at 48 kHz): the IMD follows the correction as it learns.
                let k = 1.0 / (self.blocks + 1).min(TRACK) as f32;
                for (a, b) in self.acc.iter_mut().zip(&self.buf) {
                    *a += (b.norm_sqr() - *a) * k;
                }
                self.blocks += 1;
                // Half overlap.
                self.fill.drain(..N / 2);
            }
        }
    }

    /// Power at an offset from the carrier (Hz): the window's main lobe summed (±4 bins), so a tone between bins
    /// reads the same as one on a bin.
    fn at(&self, hz: f32) -> f32 {
        let bin = hz / self.rate * N as f32;
        let c = bin.round() as i64;
        (c - 4..=c + 4).map(|k| self.acc[k.rem_euclid(N as i64) as usize]).sum()
    }

    /// Splatter: the mean power density in the kilohertz just outside the passband `lo..hi` (Hz from the carrier,
    /// beyond a `SPLATTER_GUARD_HZ` guard), the worse side, relative to the passband's own, dB. Any signal (voice,
    /// data, CW), unlike the two-tone IMD: what the neighbours get. None before anything was measured.
    pub fn splatter_db(&self, lo: f32, hi: f32) -> Option<f32> {
        if self.blocks == 0 || hi <= lo {
            return None;
        }
        let hz_per_bin = self.rate / N as f32;
        let mean = |a: f32, b: f32| {
            let (k0, k1) = ((a / hz_per_bin).round() as i64, (b / hz_per_bin).round() as i64);
            let n = (k1 - k0).max(1) as f32;
            (k0..k1).map(|k| self.acc[k.rem_euclid(N as i64) as usize]).sum::<f32>() / n
        };
        let inside = mean(lo, hi);
        let g = SPLATTER_GUARD_HZ;
        let out = mean(hi + g, hi + g + 1_000.0).max(mean(lo - g - 1_000.0, lo - g));
        (inside > 0.0).then(|| 10.0 * (out.max(1e-30) / inside).log10())
    }

    /// The result so far; `tones`: the two tones' offsets from the carrier (Hz, signed: negative for LSB).
    pub fn result(&self, tones: Option<(f32, f32)>) -> PsResult {
        if self.blocks == 0 {
            return PsResult::default();
        }
        let peak = self.acc.iter().copied().fold(1e-30, f32::max);
        let hz_per_bin = self.rate / N as f32;
        let mut spectrum = Vec::with_capacity(POINTS);
        for p in 0..POINTS {
            let f0 = -SPAN_HZ + 2.0 * SPAN_HZ * p as f32 / POINTS as f32;
            let f1 = f0 + 2.0 * SPAN_HZ / POINTS as f32;
            let (k0, k1) = ((f0 / hz_per_bin).floor() as i64, (f1 / hz_per_bin).ceil() as i64);
            let v = (k0..k1).map(|k| self.acc[k.rem_euclid(N as i64) as usize]).fold(0.0, f32::max);
            spectrum.push(10.0 * (v.max(1e-30) / peak).log10());
        }
        let imd = tones.map(|(f1, f2)| {
            let (p1, p2) = (self.at(f1), self.at(f2));
            let tone = 0.5 * (p1 + p2);
            let d = f2 - f1;
            let worst = |n: f32| {
                // Order 2n+1: n+1 of one tone less n of the other, each side.
                let lo = self.at(f1 - n * d);
                let hi = self.at(f2 + n * d);
                10.0 * (lo.max(hi).max(1e-30) / tone.max(1e-30)).log10()
            };
            Imd {
                imd3_dbc: worst(1.0),
                imd5_dbc: worst(2.0),
                imd7_dbc: worst(3.0),
                tone_balance_db: 10.0 * (p2.max(1e-30) / p1.max(1e-30)).log10(),
            }
        });
        PsResult { spectrum, blocks: self.blocks, imd }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two tones and their 3rd and 5th order products at known levels, plus noise.
    fn two_tone(f1: f32, f2: f32, imd3_db: f32, imd5_db: f32, n: usize) -> Vec<Complex32> {
        let d = f2 - f1;
        let a3 = 10f32.powf(imd3_db / 20.0);
        let a5 = 10f32.powf(imd5_db / 20.0);
        let comps =
            [(f1, 1.0), (f2, 1.0), (f1 - d, a3), (f2 + d, a3 * 0.7), (f1 - 2.0 * d, a5 * 0.5), (f2 + 2.0 * d, a5)];
        let mut seed = 1u32;
        (0..n)
            .map(|i| {
                let t = i as f32 / 24_000.0;
                let mut z = Complex32::default();
                for (f, a) in comps {
                    z += Complex32::from_polar(0.2 * a, 2.0 * std::f32::consts::PI * f * t);
                }
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let r = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                z + Complex32::new(r * 2e-5, 0.0)
            })
            .collect()
    }

    #[test]
    fn splatter_is_read_beside_the_passband() {
        // Two tones in a 300..2700 Hz passband with products 30 dB down beside it: the splatter reads them.
        let mut a = PsAnalyser::new(48_000.0);
        let n = 48_000;
        let x: Vec<Complex32> = (0..n)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                let c = |f: f32, a: f32| Complex32::from_polar(a, 2.0 * std::f32::consts::PI * f * t);
                c(1_000.0, 1.0) + c(2_000.0, 1.0) + c(3_500.0, 0.0316) + c(-500.0, 0.01)
            })
            .collect();
        a.push(&x);
        let s = a.splatter_db(300.0, 2_700.0).unwrap();
        // (a tone's power spread over the kilohertz it's measured in, against two tones' over 2.4 kHz)
        let want = 10.0 * ((0.0316f32 * 0.0316) / 1_000.0 / (2.0 / 2_400.0)).log10();
        assert!((s - want).abs() < 1.5, "{s} vs {want}");
        assert!(a.splatter_db(300.0, 2_700.0).unwrap() > a.splatter_db(-2_700.0, -300.0).map_or(-200.0, |v| v - 100.0));
    }

    #[test]
    fn close_tones_imd_is_read_out() {
        // The default pair, 190 Hz apart (an ACOM amplifies no wider two-tone): the products as well read
        let mut a = PsAnalyser::new(24_000.0);
        a.push(&two_tone(1_000.0, 1_190.0, -32.0, -45.0, 48_000));
        let imd = a.result(Some((1_000.0, 1_190.0))).imd.unwrap();
        assert!((imd.imd3_dbc + 32.0).abs() < 0.5, "{imd:?}");
        assert!((imd.imd5_dbc + 45.0).abs() < 0.5, "{imd:?}");
        assert!(imd.imd7_dbc < -80.0, "{imd:?}");
        assert!(imd.tone_balance_db.abs() < 0.2);
    }

    #[test]
    fn two_tone_imd_is_read_out() {
        let mut a = PsAnalyser::new(24_000.0);
        a.push(&two_tone(700.0, 1_900.0, -32.0, -45.0, 48_000));
        let r = a.result(Some((700.0, 1_900.0)));
        assert!(r.blocks >= 10);
        let imd = r.imd.unwrap();
        assert!((imd.imd3_dbc + 32.0).abs() < 0.5, "{imd:?}");
        assert!((imd.imd5_dbc + 45.0).abs() < 0.5, "{imd:?}");
        assert!(imd.imd7_dbc < -80.0, "{imd:?}");
        assert!(imd.tone_balance_db.abs() < 0.2);
        // The spectrum: 0 dB at the tones, the products where they belong.
        let point = |hz: f32| r.spectrum[((hz + SPAN_HZ) / (2.0 * SPAN_HZ) * POINTS as f32) as usize];
        assert!(point(700.0) > -1.0 && point(1_900.0) > -1.0);
        assert!((point(-500.0) + 32.0).abs() < 1.5, "{}", point(-500.0));
        assert!(point(-3_000.0) < -80.0);
    }

    #[test]
    fn lsb_tones_below_the_carrier() {
        let mut a = PsAnalyser::new(24_000.0);
        let x: Vec<Complex32> = two_tone(700.0, 1_900.0, -30.0, -50.0, 30_000).iter().map(|z| z.conj()).collect();
        a.push(&x);
        let imd = a.result(Some((-700.0, -1_900.0))).imd.unwrap();
        assert!((imd.imd3_dbc + 30.0).abs() < 0.5, "{imd:?}");
        a.reset();
        assert_eq!(a.result(None), PsResult::default());
    }
}
