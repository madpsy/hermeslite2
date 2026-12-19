//! NR for audio at the receiver's rate (12, 24 or 48 kHz).
//!
//! The model works at 9.6 kHz, so on its own it would cut everything above about 4.4 kHz: wide SSB (to 6 kHz) and
//! AM would lose their top. Instead the audio is split in two, complementarily:
//!   low  = up(down(x)), through the model's delay with the model bypassed: the band the model sees;
//!   high = x (delayed) − low: everything above it.
//! The output is up(model(down(x))) + g·high, where g follows the model's own gain over its top bins (3.3–4.3
//! kHz), so noise above the model's band falls with the noise below it. With the strength at 0 the output is x,
//! delayed; in between it mixes.
//!
//! Quiet input (below −70 dBFS for 0.5 s) skips the model; when it starts again it fades in over 80 ms.

use crate::model::Model;
use crate::net::Net;
use crate::resample::Resampler;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NrModel {
    Voice,
    Cw,
}

/// Resampler length (taps per side at 9.6 kHz) and its cut-off.
const R: usize = 40;
const CUTOFF: f64 = 4_320.0;
const BETA: f64 = 8.0;
/// The bins whose mean gain the band above the model follows (25 Hz each).
const TOP_LO_HZ: f32 = 3_300.0;
const TOP_HI_HZ: f32 = 4_300.0;
const QUIET_DBFS: f32 = -70.0;
const QUIET_S: f32 = 0.5;
const FADE_S: f32 = 0.08;

pub struct Nr {
    model: &'static Model,
    kind: NrModel,
    net: Net,
    rate: u32,
    down: Resampler,
    up: Resampler,
    up_ref: Resampler,
    mid: Vec<f32>,
    hop_in: Vec<f32>,
    hop_out: Vec<f32>,
    /// The model's latency at 9.6 kHz, for the reference path.
    ref_delay: VecDeque<f32>,
    dry: VecDeque<f32>,
    wet: VecDeque<f32>,
    refq: VecDeque<f32>,
    gainq: VecDeque<f32>,
    tmp: Vec<f32>,
    tmp2: Vec<f32>,
    top: (usize, usize),
    g_top: f32,
    quiet_hops: u32,
    /// The mix of the model's output, ramping to `strength`.
    mix: f32,
    pub strength: f32,
    latency: usize,
    /// Tests: bypass the model and hold the top-band gain here.
    force: Option<f32>,
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl Nr {
    /// With the network on two threads where there are 4 cores or more (a Raspberry Pi 4 can't run the voice model in
    /// real time on one).
    pub fn new(kind: NrModel, rate: u32) -> Nr {
        let paired = std::thread::available_parallelism().is_ok_and(|n| n.get() >= 4);
        Nr::with_threads(kind, rate, paired)
    }

    /// `paired`: the network on two threads (the output is the same either way).
    pub fn with_threads(kind: NrModel, rate: u32, paired: bool) -> Nr {
        let model = match kind {
            NrModel::Voice => crate::voice(),
            NrModel::Cw => crate::cw(),
        };
        let fs_mid = model.sample_rate;
        let g = gcd(rate, fs_mid);
        let (u, d) = ((fs_mid / g) as usize, (rate / g) as usize);
        let down = Resampler::new(u, d, R, rate as f64, CUTOFF, BETA);
        let up = Resampler::new(d, u, R, fs_mid as f64, CUTOFF, BETA);
        let up_ref = Resampler::new(d, u, R, fs_mid as f64, CUTOFF, BETA);
        let model_delay = model.n_fft - model.hop;
        assert!((model_delay * d) % u == 0, "rate {rate} doesn't divide the model's delay");
        // Total delay at the input rate: down, model, up; plus one hop of buffering so whole hops can be waited for.
        let hop_in = (model.hop * d).div_ceil(u);
        let delay = down.delay_in(R) + model_delay * d / u + d * R;
        let latency = delay + hop_in;
        let bin_hz = fs_mid as f32 / model.n_fft as f32;
        let top = ((TOP_LO_HZ / bin_hz) as usize, ((TOP_HI_HZ / bin_hz) as usize).min(model.bins));
        let zeros = |n| VecDeque::from(vec![0.0f32; n]);
        Nr {
            model,
            kind,
            net: if paired { Net::paired(model) } else { Net::new(model) },
            rate,
            down,
            up,
            up_ref,
            mid: Vec::new(),
            hop_in: Vec::with_capacity(model.hop),
            hop_out: vec![0.0; model.hop],
            ref_delay: zeros(model_delay),
            dry: zeros(latency),
            wet: zeros(hop_in),
            refq: zeros(hop_in),
            gainq: VecDeque::from(vec![1.0f32; hop_in]),
            tmp: Vec::new(),
            tmp2: Vec::new(),
            top,
            g_top: 1.0,
            quiet_hops: 0,
            mix: 0.0,
            strength: 1.0,
            latency,
            force: None,
        }
    }

    pub fn kind(&self) -> NrModel {
        self.kind
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Delay through NR, samples at the receiver's rate.
    pub fn latency(&self) -> usize {
        self.latency
    }

    /// Mono audio, in place.
    pub fn process(&mut self, x: &mut [f32]) {
        let m = self.model;
        self.mid.clear();
        self.down.process(x, &mut self.mid);
        let quiet_limit = (QUIET_S * m.sample_rate as f32 / m.hop as f32) as u32;
        let quiet_level = 10f32.powf(QUIET_DBFS / 10.0);
        let mut i = 0;
        while i < self.mid.len() {
            let take = (m.hop - self.hop_in.len()).min(self.mid.len() - i);
            self.hop_in.extend_from_slice(&self.mid[i..i + take]);
            i += take;
            if self.hop_in.len() < m.hop {
                break;
            }
            let ms = self.hop_in.iter().map(|v| v * v).sum::<f32>() / m.hop as f32;
            self.quiet_hops = if ms < quiet_level { self.quiet_hops.saturating_add(1) } else { 0 };
            let run = self.strength > 0.0 && self.quiet_hops < quiet_limit && self.force.is_none();
            if !run && self.force.is_none() {
                // Restart the fade when the model next runs.
                self.mix = 0.0;
            }
            self.net.process(m, run, &self.hop_in, &mut self.hop_out);
            let g = if run {
                let s = &self.net.gains[self.top.0..self.top.1];
                s.iter().sum::<f32>() / s.len().max(1) as f32
            } else {
                self.force.unwrap_or(1.0)
            };
            // The wet path and the reference (the same samples, delayed as the model delays them).
            self.tmp.clear();
            self.up.process(&self.hop_out, &mut self.tmp);
            self.wet.extend(self.tmp.iter());
            self.gainq.extend(std::iter::repeat_n(g, self.tmp.len()));
            for &v in &self.hop_in {
                self.ref_delay.push_back(v);
            }
            self.tmp2.clear();
            let n = self.hop_in.len();
            let delayed: Vec<f32> = self.ref_delay.drain(..n).collect();
            self.up_ref.process(&delayed, &mut self.tmp2);
            self.refq.extend(self.tmp2.iter());
            self.hop_in.clear();
        }
        // The fade toward the strength, per sample.
        let step = 1.0 / (FADE_S * self.rate as f32);
        let a = 1.0 - (-1.0 / (0.005 * self.rate as f32)).exp(); // 5 ms smoothing of the top-band gain
        for v in x.iter_mut() {
            self.dry.push_back(*v);
            let dry = self.dry.pop_front().unwrap_or(0.0);
            let wet = self.wet.pop_front().unwrap_or(0.0);
            let rf = self.refq.pop_front().unwrap_or(0.0);
            let g = self.gainq.pop_front().unwrap_or(1.0);
            self.g_top += a * (g - self.g_top);
            let full = wet + self.g_top * (dry - rf);
            if self.mix < self.strength {
                self.mix = (self.mix + step).min(self.strength);
            } else if self.mix > self.strength {
                self.mix = (self.mix - step).max(self.strength);
            }
            *v = dry + self.mix * (full - dry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the strength at zero, NR is a pure delay of the input, at every rate.
    #[test]
    fn transparent_at_zero() {
        for rate in [48_000u32, 24_000, 12_000] {
            let mut nr = Nr::new(NrModel::Voice, rate);
            nr.strength = 0.0;
            let x: Vec<f32> =
                (0..rate as usize).map(|i| ((i as f32) * 0.05).sin() * 0.3 + ((i as f32) * 0.71).sin() * 0.1).collect();
            let mut y = x.clone();
            for c in y.chunks_mut(rate as usize / 50) {
                nr.process(c);
            }
            let d = nr.latency();
            let err = (d..x.len()).map(|i| (y[i] - x[i - d]).abs()).fold(0f32, f32::max);
            assert!(err < 1e-6, "{rate}: {err}");
        }
    }

    /// The split lines up: with the model bypassed and the top-band gain held at 0.5, a tone in the model's band
    /// passes whole and one above it comes out at half amplitude, at every rate.
    #[test]
    fn complementary_split() {
        for rate in [48_000u32, 24_000, 12_000] {
            let fs = rate as f32;
            for (f, want) in [(1_000.0f32, 1.0f32), (3_000.0, 1.0), (5_200.0, 0.5)] {
                let mut nr = Nr::new(NrModel::Voice, rate);
                nr.force = Some(0.5);
                let x: Vec<f32> =
                    (0..rate as usize).map(|i| 0.3 * (2.0 * std::f32::consts::PI * f * i as f32 / fs).sin()).collect();
                let mut y = x.clone();
                for c in y.chunks_mut(rate as usize / 50) {
                    nr.process(c);
                }
                let d = nr.latency();
                let err = (d + 4000..x.len()).map(|i| (y[i] - want * x[i - d]).abs()).fold(0f32, f32::max);
                assert!(err < 6e-3, "{rate} Hz rate, {f} Hz tone: error {err}");
            }
        }
    }

    /// Noise alone comes out much quieter with the model on.
    #[test]
    fn reduces_noise() {
        let rate = 48_000;
        let mut nr = Nr::new(NrModel::Voice, rate);
        let mut s = 12345u32;
        let mut noise = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s as f32 / u32::MAX as f32 - 0.5) * 0.2
        };
        let x: Vec<f32> = (0..rate as usize * 3).map(|_| noise()).collect();
        let mut y = x.clone();
        let t = std::time::Instant::now();
        for c in y.chunks_mut(960) {
            nr.process(c);
        }
        let rtf = t.elapsed().as_secs_f64() / 3.0;
        let p = |v: &[f32]| (v.iter().map(|a| a * a).sum::<f32>() / v.len() as f32).log10() * 10.0;
        let (pin, pout) = (p(&x[rate as usize..]), p(&y[rate as usize * 2..]));
        println!("noise in {pin:.1} dB, out {pout:.1} dB; real-time factor {rtf:.3}");
        assert!(pout < pin - 10.0);
    }
}
