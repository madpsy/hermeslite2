//! The transmitted audio's spectrum, for the pages' graph: `POINTS` points evenly in log frequency from `LO_HZ` to
//! `HI_HZ`, dBFS (a full-scale sine 0 dB), from `N`-point Blackman-Harris FFTs half overlapped, the power averaged
//! over each status interval. It goes in the TX status all the time, so a graph needs no audio stream.

use std::sync::Arc;
use std::time::{Duration, Instant};

use num_complex::Complex32;

pub const POINTS: usize = 192;
pub const LO_HZ: f32 = 30.0;
pub const HI_HZ: f32 = 12_000.0;
const N: usize = 4_096;
const HOP: usize = N / 2;
const RATE: f32 = 48_000.0;
/// No audio for this long: none (the graph empties).
const STALE: Duration = Duration::from_millis(300);

pub struct AudioSpectrum {
    fft: Arc<dyn rustfft::Fft<f32>>,
    win: Vec<f32>,
    /// (a full-scale sine's power through the window, to 0 dB)
    norm: f32,
    buf: Vec<f32>,
    work: Vec<Complex32>,
    acc: Vec<f32>,
    n: u32,
    last: Option<Instant>,
}

impl Default for AudioSpectrum {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioSpectrum {
    pub fn new() -> AudioSpectrum {
        Self::scaled(1.0)
    }

    /// Its input read `k` times larger (the monitor's audio, 6 dB under the chain's own level: 2).
    pub fn scaled(k: f32) -> AudioSpectrum {
        let tau = std::f64::consts::TAU;
        let win: Vec<f32> = (0..N)
            .map(|i| {
                let x = tau * i as f64 / N as f64;
                (0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos()) as f32
            })
            .collect();
        let sum: f32 = win.iter().sum();
        AudioSpectrum {
            fft: rustfft::FftPlanner::new().plan_fft_forward(N),
            norm: k * k / (sum / 2.0).powi(2),
            win,
            buf: Vec::with_capacity(N),
            work: vec![Complex32::default(); N],
            acc: vec![0.0; N / 2 + 1],
            n: 0,
            last: None,
        }
    }

    /// Audio (48 kHz) as it comes.
    pub fn feed(&mut self, x: &[f32], now: Instant) {
        self.last = Some(now);
        for &v in x {
            self.buf.push(v);
            if self.buf.len() == N {
                for (w, (b, h)) in self.work.iter_mut().zip(self.buf.iter().zip(&self.win)) {
                    *w = Complex32::new(b * h, 0.0);
                }
                self.fft.process(&mut self.work);
                for (a, w) in self.acc.iter_mut().zip(&self.work) {
                    *a += w.norm_sqr() * self.norm;
                }
                self.n += 1;
                self.buf.drain(..HOP);
            }
        }
    }

    /// Audio came lately.
    pub fn fresh(&self, now: Instant) -> bool {
        self.last.is_some_and(|t| now.saturating_duration_since(t) < STALE)
    }

    /// The spectrum averaged since last taken, if there's been any.
    pub fn take(&mut self) -> Option<Vec<f32>> {
        if self.n == 0 {
            return None;
        }
        let k = 1.0 / self.n as f32;
        self.acc.iter_mut().for_each(|a| *a *= k);
        let v = points(&self.acc);
        self.acc.fill(0.0);
        self.n = 0;
        Some(v)
    }

    pub fn reset(&mut self) {
        self.buf.clear();
        self.acc.fill(0.0);
        self.n = 0;
        self.last = None;
    }
}

/// A point's lower edge, Hz.
pub fn edge(i: usize) -> f32 {
    LO_HZ * (HI_HZ / LO_HZ).powf(i as f32 / POINTS as f32)
}

/// Power by FFT bin as the `POINTS` dB points: each the strongest bin inside it (a tone keeps its height), or, a
/// point narrower than a bin, the power between the two bins about its middle.
pub fn points(p: &[f32]) -> Vec<f32> {
    let bin = RATE / N as f32;
    let last = p.len() - 1;
    (0..POINTS)
        .map(|i| {
            let (a, b) = (edge(i) / bin, edge(i + 1) / bin);
            let (ka, kb) = (a.ceil() as usize, (b.ceil() as usize).saturating_sub(1).min(last));
            let m = if ka <= kb {
                p[ka..=kb].iter().fold(0f32, |m, &v| m.max(v))
            } else {
                let c = 0.5 * (a + b);
                let k = (c.floor() as usize).min(last);
                let f = c - k as f32;
                p[k] + f * (p[(k + 1).min(last)] - p[k])
            };
            10.0 * (m + 1e-14).log10()
        })
        .collect()
}

/// dB points as the wire's bytes: (dB + 120) × 2.
pub fn bytes(v: &[f32]) -> Vec<u8> {
    v.iter()
        .map(|d| ((d + 120.0) * 2.0).round().clamp(0.0, 255.0) as u8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / RATE).sin())
            .collect()
    }

    fn at(hz: f32) -> usize {
        (0..POINTS).find(|&i| edge(i + 1) > hz).unwrap()
    }

    #[test]
    fn a_full_scale_tone_is_0_db_at_its_point() {
        let mut s = AudioSpectrum::new();
        s.feed(&tone(1_000.0, 1.0, 3 * N), Instant::now());
        let v = s.take().unwrap();
        assert_eq!(v.len(), POINTS);
        let i = at(1_000.0);
        assert!(v[i].abs() < 1.0, "{}", v[i]);
        // (a Blackman-Harris window's sidelobes: far from the tone, nothing)
        assert!(v[at(200.0)] < -90.0 && v[at(5_000.0)] < -90.0);
    }

    #[test]
    fn a_tone_6_db_down_reads_6_db_down_and_low_points_interpolate() {
        let mut s = AudioSpectrum::new();
        s.feed(&tone(60.0, 0.5, 3 * N), Instant::now());
        let v = s.take().unwrap();
        let i = at(60.0);
        assert!((v[i] + 6.0).abs() < 1.5, "{}", v[i]);
        assert!(v.iter().all(|d| d.is_finite()));
    }

    #[test]
    fn taken_once_then_none_until_more_and_stale_after_300_ms() {
        let mut s = AudioSpectrum::new();
        let t0 = Instant::now();
        s.feed(&tone(500.0, 0.3, N / 2), t0);
        assert!(s.take().is_none());
        assert!(s.fresh(t0));
        s.feed(&tone(500.0, 0.3, N), t0);
        assert!(s.take().is_some());
        assert!(s.take().is_none());
        assert!(!s.fresh(t0 + Duration::from_millis(400)));
        s.reset();
        assert!(!s.fresh(t0));
    }

    #[test]
    fn scaled_reads_its_input_k_times_larger() {
        let mut s = AudioSpectrum::scaled(2.0);
        s.feed(&tone(1_000.0, 0.5, 3 * N), Instant::now());
        let v = s.take().unwrap();
        assert!(v[at(1_000.0)].abs() < 1.0, "{}", v[at(1_000.0)]);
    }

    #[test]
    fn edges_run_lo_to_hi_and_bytes_scale() {
        assert!((edge(0) - LO_HZ).abs() < 1e-3);
        assert!((edge(POINTS) - HI_HZ).abs() < 0.5);
        assert_eq!(bytes(&[0.0, -120.0, -200.0, 10.0, -60.0]), vec![240, 0, 0, 255, 120]);
    }
}
