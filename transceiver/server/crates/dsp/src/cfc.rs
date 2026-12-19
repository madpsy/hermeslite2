//! The continuous-frequency compressor (CFC): a multiband compressor and post-equaliser in the frequency domain.
//! Each bin of a short-time spectrum is raised by the pre-compression gain plus the compression curve at its
//! frequency (the curve through the band points, linear in between), but never past a ceiling: quiet bins are
//! brought up by as much as the curve says, loud ones held, so each part of the voice is compressed on its own. The
//! post-EQ curve then shapes the result.
//!
//! Ported from WDSP's `cfcomp.c`: Copyright (C) 2017, 2021, 2026 Warren Pratt, NR0V, GPL-2.0-or-later. Here the
//! frame is 2048 (43 ms at 48 kHz, 23 Hz bins: speech harmonics still resolved) rather than WDSP's 16384, for a
//! monitor delay that suits break-in, with 4× overlap and sqrt-Hann windows. The bin ceiling is −16 dB (a sine of
//! that amplitude): the loudest a single bin of speech gets when the voice peaks at −6 dBFS, as the leveller and
//! compressor ahead of it deliver it (measured: the loudest bin of each frame has a median of −27 dB and never passed
//! −16.5). So with nothing set it changes nothing, and pre-compression holds the strongest harmonics while raising
//! the rest.

use rustfft::num_complex::Complex32 as C;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

pub const N: usize = 2048;
const HOP: usize = N / 4;
/// A bin's ceiling: a sine's amplitude (−16 dB).
const CEIL: f32 = 0.158;

/// The meter's points: `GAINS` of them, evenly spaced in log frequency from `GAIN_LO` to `GAIN_HI` Hz.
pub const GAINS: usize = 48;
pub const GAIN_LO: f32 = 50.0;
pub const GAIN_HI: f32 = 10_000.0;

/// A band point: frequency (Hz), compression (0..16 dB), post-EQ (±24 dB).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub hz: f32,
    pub compress_db: f32,
    pub post_eq_db: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CfcSpec {
    pub on: bool,
    /// Gain into every bin before its ceiling (0..16 dB).
    pub precomp_db: f32,
    pub post_eq: bool,
    /// The post-EQ's overall gain (±24 dB).
    pub post_eq_pre_db: f32,
    /// 1..10 points.
    pub points: Vec<Point>,
}

impl Default for CfcSpec {
    fn default() -> Self {
        CfcSpec {
            on: false,
            precomp_db: 0.0,
            post_eq: false,
            post_eq_pre_db: 0.0,
            points: [200.0, 1000.0, 2000.0, 3000.0, 4000.0]
                .iter()
                .map(|&hz| Point { hz, compress_db: 0.0, post_eq_db: 0.0 })
                .collect(),
        }
    }
}

impl CfcSpec {
    /// Limits applied: points sorted, 1..10, each value in range.
    pub fn clamped(&self) -> CfcSpec {
        let mut points: Vec<Point> = self
            .points
            .iter()
            .filter(|p| p.hz.is_finite() && p.compress_db.is_finite() && p.post_eq_db.is_finite())
            .map(|p| Point {
                hz: p.hz.clamp(20.0, 12_000.0),
                compress_db: p.compress_db.clamp(0.0, 16.0),
                post_eq_db: p.post_eq_db.clamp(-24.0, 24.0),
            })
            .collect();
        points.sort_by(|a, b| a.hz.total_cmp(&b.hz));
        points.truncate(10);
        if points.is_empty() {
            points = CfcSpec::default().points;
        }
        let f = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { 0.0 };
        CfcSpec {
            on: self.on,
            precomp_db: f(self.precomp_db, 0.0, 16.0),
            post_eq: self.post_eq,
            post_eq_pre_db: f(self.post_eq_pre_db, -24.0, 24.0),
            points,
        }
    }

    /// A curve through the points at frequency `f` (dB): flat beyond the ends, linear between.
    pub fn curve(points: &[Point], f: f32, val: impl Fn(&Point) -> f32) -> f32 {
        match points.iter().position(|p| p.hz > f) {
            Some(0) => val(&points[0]),
            None => points.last().map(&val).unwrap_or(0.0),
            Some(i) => {
                let (a, b) = (&points[i - 1], &points[i]);
                let t = (f - a.hz) / (b.hz - a.hz).max(1e-3);
                val(a) + t * (val(b) - val(a))
            }
        }
    }
}

pub struct Cfc {
    fs: f32,
    spec: CfcSpec,
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
    win: Vec<f32>,
    /// Per bin (0..=N/2): the compression gain (pre-compression included) and the post-EQ (its gain included).
    gain: Vec<f32>,
    peq: Vec<f32>,
    inbuf: Vec<f32>,
    out: Vec<f32>,
    ready: std::collections::VecDeque<f32>,
    fill: usize,
    buf: Vec<C>,
    scratch: Vec<C>,
    /// The last frame's mean boost over its loud bins, dB (a meter).
    pub boost_db: f32,
    /// The last frame's bins as they came (power) and what each was multiplied by (the post-EQ apart).
    pow: Vec<f32>,
    mask: Vec<f32>,
}

impl Cfc {
    pub fn new(fs: f32) -> Cfc {
        let mut pl = FftPlanner::new();
        let fwd = pl.plan_fft_forward(N);
        let inv = pl.plan_fft_inverse(N);
        let scratch = vec![C::default(); fwd.get_inplace_scratch_len().max(inv.get_inplace_scratch_len())];
        // sqrt-Hann (periodic): analysis × synthesis = Hann, which sums to 2 at 4× overlap.
        let win = (0..N).map(|i| (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).sqrt()).collect();
        let mut c = Cfc {
            fs,
            spec: CfcSpec::default(),
            fwd,
            inv,
            win,
            gain: vec![1.0; N / 2 + 1],
            peq: vec![1.0; N / 2 + 1],
            inbuf: vec![0.0; N],
            out: vec![0.0; N],
            // (a hop less a sample of silence: enough that the output never waits, for a delay of a frame)
            ready: std::iter::repeat_n(0.0, HOP - 1).collect(),
            fill: 0,
            buf: vec![C::default(); N],
            scratch,
            boost_db: 0.0,
            pow: vec![0.0; N / 2 + 1],
            mask: vec![1.0; N / 2 + 1],
        };
        c.configure(&CfcSpec::default());
        c
    }

    /// Samples from input to output.
    pub fn delay(&self) -> usize {
        N - 1
    }

    pub fn configure(&mut self, s: &CfcSpec) {
        let s = s.clamped();
        if s == self.spec && self.gain.len() == N / 2 + 1 {
            return;
        }
        let pre = 10f32.powf(s.precomp_db / 20.0);
        let ppre = 10f32.powf(s.post_eq_pre_db / 20.0);
        for k in 0..=N / 2 {
            let f = k as f32 * self.fs / N as f32;
            self.gain[k] = pre * 10f32.powf(CfcSpec::curve(&s.points, f, |p| p.compress_db) / 20.0);
            self.peq[k] =
                if s.post_eq { ppre * 10f32.powf(CfcSpec::curve(&s.points, f, |p| p.post_eq_db) / 20.0) } else { 1.0 };
        }
        self.spec = s;
    }

    /// The curve's response at `f` for a signal well under the ceiling (compression and post-EQ), dB.
    pub fn small_signal_db(&self, f: f32) -> f32 {
        let k = ((f / self.fs * N as f32).round() as usize).min(N / 2);
        20.0 * (self.gain[k] * self.peq[k]).log10()
    }

    /// What the compressor is doing at each frequency, dB (the post-EQ apart): the last frame's gain round each of the
    /// `GAINS` points, the loud bins counting most (the ones that are heard, and held). In silence: what the settings
    /// would give.
    pub fn gains_db(&self) -> [f32; GAINS] {
        let step = (GAIN_HI / GAIN_LO).powf(1.0 / (GAINS - 1) as f32);
        let bin = |f: f32| f / self.fs * N as f32;
        std::array::from_fn(|i| {
            let f = GAIN_LO * step.powi(i as i32);
            let mid = (bin(f).round() as usize).min(N / 2);
            let (a, b) = (
                (bin(f / step.sqrt()).ceil() as usize).min(mid),
                (bin(f * step.sqrt()).floor() as usize).clamp(mid, N / 2),
            );
            let (mut s, mut w) = (0f32, 0f32);
            for k in a..=b {
                let p = self.pow[k] + 1e-14;
                s += p * 20.0 * self.mask[k].max(1e-6).log10();
                w += p;
            }
            s / w
        })
    }

    /// In place, a block at a time (any length); the output is `delay()` behind.
    pub fn process(&mut self, x: &mut [f32]) {
        for v in x.iter_mut() {
            self.inbuf.rotate_left(1);
            self.inbuf[N - 1] = *v;
            self.fill += 1;
            if self.fill == HOP {
                self.fill = 0;
                self.frame();
            }
            *v = self.ready.pop_front().unwrap_or(0.0);
        }
    }

    fn frame(&mut self) {
        // A full-scale sine's bin reads its amplitude: sum(w) / 2 normalises.
        let norm = 2.0 / self.win.iter().sum::<f32>();
        for i in 0..N {
            self.buf[i] = C::new(self.inbuf[i] * self.win[i], 0.0);
        }
        self.fwd.process_with_scratch(&mut self.buf, &mut self.scratch);
        let (mut boost, mut wsum) = (0f32, 0f32);
        for k in 0..=N / 2 {
            let mag = self.buf[k].norm() * norm;
            let g = self.gain[k];
            // Raised by the curve, held at the ceiling.
            let mask = if g * mag > CEIL { CEIL / mag } else { g };
            if mag > 1e-4 {
                boost += mag * mag * 20.0 * mask.max(1e-6).log10();
                wsum += mag * mag;
            }
            (self.pow[k], self.mask[k]) = (mag * mag, mask);
            let m = mask * self.peq[k];
            self.buf[k] *= m;
            if k > 0 && k < N / 2 {
                self.buf[N - k] = self.buf[k].conj();
            }
        }
        self.boost_db = if wsum > 0.0 { boost / wsum } else { 0.0 };
        self.inv.process_with_scratch(&mut self.buf, &mut self.scratch);
        // Overlap-add: the window again, 1/N for the inverse FFT, 1/2 for the Hann overlap.
        let s = 1.0 / (N as f32 * 2.0);
        for i in 0..N {
            self.out[i] += self.buf[i].re * self.win[i] * s;
        }
        self.ready.extend(self.out[..HOP].iter().copied());
        self.out.copy_within(HOP.., 0);
        self.out[N - HOP..].fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn tone(f: f32, a: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| a * (TAU * f * i as f32 / 48_000.0).sin()).collect()
    }

    fn amp(x: &[f32], f: f32) -> f32 {
        let s = &x[x.len() / 2..];
        let mut acc = C::default();
        for (i, &v) in s.iter().enumerate() {
            acc += v * C::from_polar(1.0, -TAU * f * i as f32 / 48_000.0);
        }
        2.0 * acc.norm() / s.len() as f32
    }

    #[test]
    fn flat_settings_pass_the_audio_untouched_after_its_delay() {
        let mut c = Cfc::new(48_000.0);
        let x: Vec<f32> = (0..48_000).map(|i| ((i * 7919) % 1000) as f32 / 1000.0 - 0.5).map(|v| v * 0.2).collect();
        let mut y = x.clone();
        for b in y.chunks_mut(960) {
            c.process(b);
        }
        let d = c.delay();
        let err = x[..x.len() - d].iter().zip(&y[d..]).skip(N).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(err < 1e-4, "max error {err}");
    }

    #[test]
    fn quiet_bands_come_up_and_loud_ones_are_held() {
        let mut s = CfcSpec { on: true, precomp_db: 10.0, ..Default::default() };
        let run = |s: &CfcSpec, f: f32, a: f32| {
            let mut c = Cfc::new(48_000.0);
            c.configure(s);
            let mut y = tone(f, a, 48_000);
            c.process(&mut y);
            amp(&y, f)
        };
        // A quiet tone: raised by the pre-compression (10 dB).
        let q = run(&s, 1_000.0, 0.01);
        assert!((20.0 * (q / 0.01).log10() - 10.0).abs() < 0.3, "{q}");
        // A loud one: held near the ceiling (its window's side bins, under the ceiling, still come up: as in WDSP),
        // nowhere near the 10 dB it would have had.
        let l = run(&s, 1_000.0, 0.4);
        assert!(l > CEIL * 0.95 && l < CEIL * 1.35, "{l}");
        // Per-band compression: 2 kHz's point at 6 dB, interpolated to 3 dB at 1.5 kHz.
        s.points[2].compress_db = 6.0;
        let c = Cfc::new(48_000.0);
        let mut c2 = c;
        c2.configure(&s);
        assert!((c2.small_signal_db(2_000.0) - 16.0).abs() < 0.2);
        assert!((c2.small_signal_db(1_500.0) - 13.0).abs() < 0.2);
        let q2 = run(&s, 2_000.0, 0.01);
        assert!((20.0 * (q2 / 0.01).log10() - 16.0).abs() < 0.4, "{q2}");
    }

    #[test]
    fn the_gains_shown_are_those_applied() {
        let mut c = Cfc::new(48_000.0);
        let mut s = CfcSpec { on: true, precomp_db: 10.0, ..Default::default() };
        s.points[3].compress_db = 6.0; // 3 kHz
        c.configure(&s);
        let at = |g: &[f32; GAINS], f: f32| {
            g[((f / GAIN_LO).ln() / (GAIN_HI / GAIN_LO).ln() * (GAINS - 1) as f32).round() as usize]
        };
        // Silence: what the settings give (the same everywhere but round 3 kHz).
        c.process(&mut vec![0.0; 4 * N]);
        let g = c.gains_db();
        assert!(
            (at(&g, 200.0) - 10.0).abs() < 0.1
                && (at(&g, 3_000.0) - 16.0).abs() < 0.7
                && (at(&g, 9_000.0) - 10.0).abs() < 0.1,
            "{g:?}"
        );
        // A loud 500 Hz held at the ceiling, a quiet 3 kHz raised by all of it: each shown at its own frequency.
        let mut y: Vec<f32> =
            tone(500.0, 0.3, 48_000).iter().zip(tone(3_000.0, 0.005, 48_000)).map(|(a, b)| a + b).collect();
        c.process(&mut y);
        let g = c.gains_db();
        assert!(at(&g, 500.0) < 0.0, "loud: {}", at(&g, 500.0));
        assert!((at(&g, 3_000.0) - 16.0).abs() < 0.7, "quiet: {}", at(&g, 3_000.0));
    }

    #[test]
    fn post_eq_shapes_after_the_ceiling() {
        let mut s = CfcSpec { on: true, post_eq: true, post_eq_pre_db: -3.0, ..Default::default() };
        s.points[4].post_eq_db = 6.0; // 4 kHz
        let mut c = Cfc::new(48_000.0);
        c.configure(&s);
        assert!((c.small_signal_db(4_000.0) - 3.0).abs() < 0.1);
        assert!((c.small_signal_db(1_000.0) + 3.0).abs() < 0.1);
        // Even a held (loud) tone takes the post-EQ: +3 dB over the same without it.
        let mut y = tone(4_000.0, 0.9, 48_000);
        c.process(&mut y);
        let mut c0 = Cfc::new(48_000.0);
        c0.configure(&CfcSpec { post_eq: false, ..s.clone() });
        let mut y0 = tone(4_000.0, 0.9, 48_000);
        c0.process(&mut y0);
        assert!((20.0 * (amp(&y, 4_000.0) / amp(&y0, 4_000.0)).log10() - 3.0).abs() < 0.1);
        assert!(amp(&y0, 4_000.0) < 0.9 * 0.75, "not held: {}", amp(&y0, 4_000.0));
    }

    #[test]
    fn settings_are_limited() {
        let s = CfcSpec {
            on: true,
            precomp_db: 40.0,
            post_eq: true,
            post_eq_pre_db: f32::NAN,
            points: vec![
                Point { hz: 3000.0, compress_db: 30.0, post_eq_db: -40.0 },
                Point { hz: 5.0, compress_db: -3.0, post_eq_db: 1.0 },
            ],
        }
        .clamped();
        assert_eq!(s.precomp_db, 16.0);
        assert_eq!(s.post_eq_pre_db, 0.0);
        assert_eq!(s.points[0], Point { hz: 20.0, compress_db: 0.0, post_eq_db: 1.0 });
        assert_eq!(s.points[1], Point { hz: 3000.0, compress_db: 16.0, post_eq_db: -24.0 });
    }
}
