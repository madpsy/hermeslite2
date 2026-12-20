//! The full-band spectrum from the radio's snapshots: 16,384 real ADC samples (12-bit) at 76.8 MS/s, windowed,
//! one real FFT each: 8,193 bins of 4,687.5 Hz over 0–38.4 MHz, in linear power scaled so that a full-scale sine
//! reads 0 dBFS.
//!
//! The ADC's DC offset is taken out first. The AD9866 sits off zero by an amount that grows with the LNA gain (on one
//! radio: −13 of ±2048 at −12 dB, −164 at +48 dB, steady from one snapshot to the next), which would otherwise be a
//! spike at 0 Hz up to 20 dB above everything else, spread by the window over the lowest bins (0–14 kHz). Each
//! snapshot's window-weighted mean is subtracted, which removes a constant exactly (bin 0 and its spread); bin 0, left
//! empty, shows its neighbour's level.

use crate::window;
use num_complex::Complex32;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub const N: usize = 16_384;
pub const BINS: usize = N / 2 + 1;
pub const BIN_HZ: f64 = 76.8e6 / N as f64;

pub struct SnapshotSpectrum {
    fft: Arc<dyn RealToComplex<f32>>,
    win: Vec<f32>,
    input: Vec<f32>,
    output: Vec<Complex32>,
    scratch: Vec<Complex32>,
    norm: f32,
    /// Σw (the window-weighted mean's divisor).
    win_sum: f64,
}

impl Default for SnapshotSpectrum {
    fn default() -> Self {
        Self::new()
    }
}

impl SnapshotSpectrum {
    pub fn new() -> SnapshotSpectrum {
        Self::with_full_scale(2048.0)
    }

    /// For another ADC's snapshots of N samples: `full_scale` its full-scale sine's amplitude in its counts (a
    /// KiwiSDR's 14 bits: 8192). The bins are its rate / N apart.
    pub fn with_full_scale(full_scale: f64) -> SnapshotSpectrum {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(N);
        let win = window::blackman_harris(N);
        // A full-scale sine (amplitude 2048 on the HL2) gives |X| = A · Σw / 2 at its bin.
        let sum: f64 = win.iter().map(|&w| w as f64).sum();
        let full = full_scale * sum / 2.0;
        let win_sum = sum;
        SnapshotSpectrum {
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            win,
            norm: (1.0 / (full * full)) as f32,
            win_sum,
        }
    }

    /// Add one snapshot's power spectrum (linear, dBFS-scaled) into `acc` (length `BINS`).
    pub fn accumulate(&mut self, samples: &[i16], acc: &mut [f32]) {
        assert_eq!(samples.len(), N);
        assert_eq!(acc.len(), BINS);
        // The DC offset: the window-weighted mean, so that Σ(x − dc)·w = 0 (bin 0) and a constant leaves nothing.
        let mut dot = 0f64;
        for ((x, &s), &w) in self.input.iter_mut().zip(samples).zip(&self.win) {
            *x = s as f32 * w;
            dot += *x as f64;
        }
        let dc = (dot / self.win_sum) as f32;
        for (x, &w) in self.input.iter_mut().zip(&self.win) {
            *x -= dc * w;
        }
        self.fft.process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch).expect("FFT length");
        let norm = self.norm;
        for (a, z) in acc.iter_mut().zip(&self.output).skip(1) {
            *a += z.norm_sqr() * norm;
        }
        acc[0] += self.output[1].norm_sqr() * norm;
    }

    /// One snapshot's power, written (not added) into `out`.
    pub fn power(&mut self, samples: &[i16], out: &mut [f32]) {
        out.iter_mut().for_each(|x| *x = 0.0);
        self.accumulate(samples, out);
    }
}

/// Averages power spectra between two emitted lines: every frame counts, none are dropped.
pub struct Averager {
    acc: Vec<f32>,
    frames: u32,
    peak: bool,
}

impl Averager {
    pub fn new(bins: usize, peak: bool) -> Averager {
        Averager { acc: vec![0.0; bins], frames: 0, peak }
    }

    pub fn frames(&self) -> u32 {
        self.frames
    }

    pub fn set_peak(&mut self, peak: bool) {
        if peak != self.peak {
            self.peak = peak;
            self.reset();
        }
    }

    pub fn add(&mut self, p: &[f32]) {
        if self.peak {
            for (a, &x) in self.acc.iter_mut().zip(p) {
                *a = a.max(x);
            }
        } else {
            for (a, &x) in self.acc.iter_mut().zip(p) {
                *a += x;
            }
        }
        self.frames += 1;
    }

    /// The mean (or peak) power since the last take, into `out`; then starts again.
    pub fn take(&mut self, out: &mut [f32]) -> u32 {
        let n = self.frames.max(1) as f32;
        let k = if self.peak { 1.0 } else { 1.0 / n };
        for (o, &a) in out.iter_mut().zip(&self.acc) {
            *o = a * k;
        }
        let f = self.frames;
        self.reset();
        f
    }

    fn reset(&mut self) {
        self.acc.iter_mut().for_each(|x| *x = 0.0);
        self.frames = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::power_db;

    #[test]
    fn full_scale_sine_is_0_dbfs() {
        let k = 1500; // bin 1500: 7.03 MHz, exactly on a bin
        let s: Vec<i16> = (0..N)
            .map(|i| (2047.0 * (2.0 * std::f64::consts::PI * k as f64 * i as f64 / N as f64).sin()).round() as i16)
            .collect();
        let mut sp = SnapshotSpectrum::new();
        let mut p = vec![0.0; BINS];
        sp.power(&s, &mut p);
        let peak = p.iter().cloned().fold(0.0, f32::max);
        assert_eq!(p.iter().position(|&x| x == peak), Some(k));
        assert!((power_db(peak) - 20.0 * (2047.0f32 / 2048.0).log10()).abs() < 0.05, "{}", power_db(peak));
        // Far from the tone the window keeps leakage below −90 dBc.
        assert!(power_db(p[k + 50]) < -90.0, "{}", power_db(p[k + 50]));
    }

    #[test]
    fn another_adcs_full_scale() {
        // A KiwiSDR's 14 bits (full scale 8192): its full-scale sine reads 0 dBFS, a sine at a quarter -12 dBFS.
        let k = 1747;
        let sine = |a: f64| -> Vec<i16> {
            (0..N)
                .map(|i| (a * (2.0 * std::f64::consts::PI * k as f64 * i as f64 / N as f64).sin()).round() as i16)
                .collect()
        };
        let mut sp = SnapshotSpectrum::with_full_scale(8192.0);
        let mut p = vec![0.0; BINS];
        sp.power(&sine(8191.0), &mut p);
        assert!((power_db(p[k]) - 20.0 * (8191.0f32 / 8192.0).log10()).abs() < 0.05, "{}", power_db(p[k]));
        sp.power(&sine(2048.0), &mut p);
        assert!((power_db(p[k]) + 12.04).abs() < 0.05, "{}", power_db(p[k]));
    }

    #[test]
    fn the_dc_offset_is_taken_out() {
        // A weak tone at bin 40 (188 kHz) and dither, with the ADC's offset at high gain (−164) and without: the
        // spectra are the same, the lowest bins included (no spike, no spread), and the tone keeps its level.
        let sig = |off: f64| -> Vec<i16> {
            let mut seed = 1u32;
            (0..N)
                .map(|i| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let d = 8.0 * ((seed >> 16) as f64 / 65_536.0 - 0.5);
                    (off + 20.0 * (2.0 * std::f64::consts::PI * 40.0 * i as f64 / N as f64).sin() + d).round() as i16
                })
                .collect()
        };
        let mut sp = SnapshotSpectrum::new();
        let (mut p, mut q) = (vec![0.0; BINS], vec![0.0; BINS]);
        sp.power(&sig(-164.0), &mut p);
        sp.power(&sig(0.0), &mut q);
        for b in 0..BINS {
            assert!(
                (power_db(p[b]) - power_db(q[b])).abs() < 0.05,
                "bin {b}: {} against {}",
                power_db(p[b]),
                power_db(q[b])
            );
        }
        assert_eq!(p[0], p[1]);
        // (20/2048 → −40.2 dBFS)
        assert!((power_db(p[40]) - 20.0 * (20.0f32 / 2048.0).log10()).abs() < 0.1, "{}", power_db(p[40]));
    }

    #[test]
    fn averaging() {
        let mut a = Averager::new(3, false);
        a.add(&[1.0, 2.0, 3.0]);
        a.add(&[3.0, 2.0, 1.0]);
        let mut o = [0.0; 3];
        assert_eq!(a.take(&mut o), 2);
        assert_eq!(o, [2.0, 2.0, 2.0]);
        let mut a = Averager::new(3, true);
        a.add(&[1.0, 2.0, 3.0]);
        a.add(&[3.0, 2.0, 1.0]);
        a.take(&mut o);
        assert_eq!(o, [3.0, 2.0, 3.0]);
    }
}
