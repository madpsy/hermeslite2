//! The search for K to the nearest sample: the cross-correlation of A and B, B taken where the coarse K puts it.

use super::ring::Ring;
use num_complex::{Complex32 as C32, Complex64 as C64};
use rustfft::{Fft, FftPlanner};
use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::Arc;

/// What a search found: B's samples are `lag` samples later than the coarse K put them (a whole number and a rough
/// fraction from the peak's shape), and how clear the peak stood (its height over the median lag's).
#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub lag: f64,
    pub clarity: f64,
}

/// How far a search looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    /// ±5 ms.
    Near,
    /// ±50 ms.
    Far,
}

/// A frames of `l` samples (Hann-windowed, zero-padded to `nfft`) against B frames of `nfft` (flat over every lag
/// searched, tapered outside it), so every lag within ±`m` compares the whole of A's frame. Each bin's cross-spectrum,
/// averaged over the frames, counts by its coherence (SCOT: S_AB / √(S_AA S_BB)): the bins where A and B share a
/// signal make the peak, the rest only noise, whatever their power. A carrier is a few bins: its part has no peak.
pub struct Acquirer {
    pub reach: Reach,
    l: usize,
    nfft: usize,
    m: usize,
    p: usize,
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
    wa: Vec<f32>,
    wb: Vec<f32>,
    /// The coarse K (ticks) B is taken by.
    pub coarse: f64,
    tps: f64,
    cur: Vec<C32>,
    cur_tick: u64,
    /// Frames of A waiting for B's samples to come.
    pending: VecDeque<(u64, Vec<C32>)>,
    sab: Vec<C64>,
    saa: Vec<f64>,
    sbb: Vec<f64>,
    pub frames: u32,
    rounding: f64,
    min_frames: u32,
    pub max_frames: u32,
    scratch: Vec<C32>,
}

impl Acquirer {
    pub fn new(reach: Reach, coarse: f64, fs: f64, tps: f64) -> Acquirer {
        // (the frame lengths for 48 kS/s, scaled to other rates)
        let (ms, l0) = match reach {
            Reach::Near => (5e-3, 2048.0),
            Reach::Far => (50e-3, 16384.0),
        };
        let m = (ms * fs).round() as usize;
        let l = ((l0 * fs / 48e3).log2().round().exp2() as usize).max(4 * m.next_power_of_two()).max(256);
        let nfft = 2 * l;
        let p = (nfft - l) / 2;
        let mut pl = FftPlanner::<f32>::new();
        let wa = (0..l).map(|i| (0.5 - 0.5 * (TAU * (i as f64 + 0.5) / l as f64).cos()) as f32).collect();
        // B's window: flat over [p − m, p + m + l), raised-cosine tapers either side
        let taper = p - m;
        let wb = (0..nfft)
            .map(|i| {
                let d = if i < taper {
                    i
                } else if i >= nfft - taper {
                    nfft - 1 - i
                } else {
                    return 1.0;
                };
                (0.5 - 0.5 * (std::f64::consts::PI * (d as f64 + 0.5) / taper as f64).cos()) as f32
            })
            .collect();
        let (min_frames, max_frames) = match reach {
            // (about 0.7 s before the first look, then each frame to about 2.7 s; 1.4 to 5.5 s)
            Reach::Near => (((0.7 * fs) / l as f64).ceil() as u32, ((2.7 * fs) / l as f64).ceil() as u32),
            Reach::Far => (((1.4 * fs) / l as f64).ceil() as u32, ((5.5 * fs) / l as f64).ceil() as u32),
        };
        Acquirer {
            reach,
            l,
            nfft,
            m,
            p,
            fwd: pl.plan_fft_forward(nfft),
            inv: pl.plan_fft_inverse(nfft),
            wa,
            wb,
            coarse,
            tps,
            cur: Vec::with_capacity(l),
            cur_tick: 0,
            pending: VecDeque::new(),
            sab: vec![C64::new(0.0, 0.0); nfft],
            saa: vec![0.0; nfft],
            sbb: vec![0.0; nfft],
            frames: 0,
            rounding: 0.0,
            min_frames,
            max_frames,
            scratch: vec![C32::new(0.0, 0.0); nfft],
        }
    }

    /// One of A's samples and its tick (consecutive samples, one `tps` apart).
    pub fn feed(&mut self, tick: u64, a: C32) {
        if self.cur.is_empty() {
            self.cur_tick = tick;
        }
        self.cur.push(a);
        if self.cur.len() == self.l {
            let frame = std::mem::replace(&mut self.cur, Vec::with_capacity(self.l));
            self.pending.push_back((self.cur_tick, frame));
            // (B never coming: hold a few frames at most)
            while self.pending.len() > 4 {
                self.pending.pop_front();
            }
        }
    }

    /// A's samples stopped following one another (A's ticks jumped): the frame being gathered is dropped.
    pub fn break_a(&mut self) {
        self.cur.clear();
    }

    /// The frames whose B has come, added in; then a look at the peak. None: not sure yet (or never, once
    /// `exhausted`).
    pub fn work(&mut self, ring: &Ring) -> Option<Found> {
        let t0 = ring.tick0()?;
        let mut added = false;
        while let Some((tick, _)) = self.pending.front() {
            // B's position (absolute sample) of A's first sample by the coarse K
            let pos = ((*tick as i128 - t0 as i128) as f64 + self.coarse) / self.tps;
            let ib = pos.round() as i64 - self.p as i64;
            // (the coarse position less its whole sample: the same for every frame, and the lag counts from it)
            self.rounding = pos - pos.round();
            if ib + self.nfft as i64 > ring.hi() as i64 {
                break; // (B not here yet)
            }
            let (_, frame) = self.pending.pop_front().unwrap();
            let Some(bseg) = ring.get(ib, self.nfft) else { continue };
            let mut xa = vec![C32::new(0.0, 0.0); self.nfft];
            for (d, (s, w)) in xa.iter_mut().zip(frame.iter().zip(&self.wa)) {
                *d = s * w;
            }
            let mut xb: Vec<C32> = bseg.iter().zip(&self.wb).map(|(s, w)| s * w).collect();
            self.fwd.process_with_scratch(&mut xa, &mut self.scratch);
            self.fwd.process_with_scratch(&mut xb, &mut self.scratch);
            for k in 0..self.nfft {
                let (a, b) = (xa[k], xb[k]);
                self.saa[k] += a.norm_sqr() as f64;
                self.sbb[k] += b.norm_sqr() as f64;
                let c = a.conj() * b;
                self.sab[k] += C64::new(c.re as f64, c.im as f64);
            }
            self.frames += 1;
            added = true;
        }
        if !added || self.frames < self.min_frames {
            return None;
        }
        self.look()
    }

    fn look(&mut self) -> Option<Found> {
        let mut g: Vec<C32> = (0..self.nfft)
            .map(|k| {
                let d = (self.saa[k] * self.sbb[k]).sqrt();
                let v = if d > 0.0 { self.sab[k] / d } else { C64::new(0.0, 0.0) };
                C32::new(v.re as f32, v.im as f32)
            })
            .collect();
        self.inv.process_with_scratch(&mut g, &mut self.scratch);
        // conj(A)·B summed: the correlation's peak at index p + lag (B's sample n + lag matches A's n)
        let (lo, hi) = (self.p - self.m, self.p + self.m);
        let mag: Vec<f64> = (lo..=hi).map(|i| g[i].norm() as f64).collect();
        let (pk_i, &pk) = mag.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
        let mut sorted = mag.clone();
        let mid = sorted.len() / 2;
        let median = *sorted.select_nth_unstable_by(mid, f64::total_cmp).1;
        // the highest lag away from the peak's own lobe (1 ms either side)
        let lobe = ((self.m as f64) / 5.0).max(8.0) as usize;
        let side = mag.iter().enumerate().filter(|(i, _)| i.abs_diff(pk_i) > lobe).map(|(_, &v)| v).fold(0.0, f64::max);
        // (a peak of chance among this many lags of unrelated phases is about 4 to 5 times the median)
        if !(pk > 8.0 * median.max(1e-30) && pk > 2.0 * side) || pk_i == 0 || pk_i == mag.len() - 1 {
            return None;
        }
        let (l, c, r) = (mag[pk_i - 1], pk, mag[pk_i + 1]);
        let den = l - 2.0 * c + r;
        let frac = if den.abs() > 1e-30 { (0.5 * (l - r) / den).clamp(-0.5, 0.5) } else { 0.0 };
        let lag = (pk_i + lo) as f64 + frac - self.p as f64 - self.rounding;
        Some(Found { lag, clarity: pk / median.max(1e-30) })
    }

    /// Looked as long as it will without a clear peak.
    pub fn exhausted(&self) -> bool {
        self.frames >= self.max_frames
    }
}
