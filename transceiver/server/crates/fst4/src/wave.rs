//! A message's tones (genfst4.f90's get_fst4_tones_from_bits) and their audio (gen_fst4wave.f90): 160 symbols of
//! 4-tone GFSK, five sync groups of eight with thirty data symbols between them.

use crate::Period;
use crate::ldpc::{add_crc_74, add_crc_101, encode_74, encode_101};

/// Symbols in a transmission, every period.
pub const SYMBOLS: usize = 160;
/// The sync groups, first, third and fifth, and second and fourth.
pub(crate) const SYNC: [[u8; 8]; 2] = [[0, 1, 3, 2, 1, 0, 2, 3], [2, 3, 1, 0, 3, 2, 0, 1]];
/// Every this many symbols a sync group starts.
pub(crate) const GROUP: usize = 38;

/// What an FST4 message's bits are scrambled with, so that none is a run of one tone.
pub const RVEC: [u8; 77] = [
    0, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0, 0, 1, 1, 0, 1, 1, 0, 1, 0, 0, 1, 0, 1, 1, 0, 0,
    0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 1, 1, 1, 1, 0, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0, 1, 1, 1, 1, 1, 0, 0, 0, 1, 0,
    1,
];

/// A codeword's tones.
pub(crate) fn tones_of(cw: &[u8; 240]) -> [u8; SYMBOLS] {
    // (Gray coded: 00 0, 01 1, 11 2, 10 3)
    let mut data = cw.chunks(2).map(|b| [0, 1, 3, 2][(2 * b[0] + b[1]) as usize]);
    std::array::from_fn(|i| {
        let (g, at) = (i / GROUP, i % GROUP);
        if at < 8 { SYNC[g % 2][at] } else { data.next().unwrap() }
    })
}

/// An FST4 message's tones, from its 77 bits.
pub fn tones(msg: &[u8; 77]) -> [u8; SYMBOLS] {
    tones_of(&encode_101(&add_crc_101(&std::array::from_fn(|i| msg[i] ^ RVEC[i]))))
}

/// An FST4W message's tones, from the first 50 of its bits (the rest say only that it's WSPR's).
pub fn tones_wspr(msg: &[u8; 77]) -> [u8; SYMBOLS] {
    tones_of(&encode_74(&add_crc_74(msg.first_chunk().unwrap())))
}

/// gfsk_pulse.f90 with BT = 2: a symbol's shift, smoothed, `t` symbols from its middle.
fn pulse(t: f64) -> f64 {
    let c = std::f64::consts::PI * (2.0 / std::f64::consts::LN_2).sqrt() * 2.0;
    0.5 * (erf(c * (t + 0.5)) - erf(c * (t - 0.5)))
}

/// The error function to about 1e-10 (its series below 3, its continued fraction above).
fn erf(x: f64) -> f64 {
    let a = x.abs();
    if a > 6.0 {
        return x.signum();
    }
    if a < 3.0 {
        let (mut t, mut s) = (a, a);
        for n in 1..60 {
            t *= -a * a / n as f64;
            s += t / (2 * n + 1) as f64;
        }
        return x.signum() * s * 2.0 / std::f64::consts::PI.sqrt();
    }
    let mut f = 0.0;
    for k in (1..40).rev() {
        f = k as f64 / 2.0 / (a + f);
    }
    x.signum() * (1.0 - (-a * a).exp() / (std::f64::consts::PI.sqrt() * (a + f)))
}

/// A transmission's audio made as it's asked for, amplitude 1, its lowest tone at `f0_hz`: half an hour at 48 kHz is
/// too much to make at once. The first and last quarter symbols are ramped with raised cosines.
#[derive(Clone)]
pub struct Wave {
    tones: [u8; SYMBOLS],
    /// Samples a symbol.
    nsps: usize,
    /// A symbol's shift over the three symbols it reaches, as phase steps of a unit tone.
    pulse: std::sync::Arc<Vec<f32>>,
    carrier: f64,
    phase: f64,
    at: usize,
}

impl Wave {
    /// Panics unless `rate` gives whole samples a symbol (12 or 48 kHz does, every period).
    pub fn new(tones: [u8; SYMBOLS], period: Period, f0_hz: f64, rate: u32) -> Wave {
        let n = period.nsps() * rate as usize;
        assert!(n.is_multiple_of(12_000), "whole samples a symbol");
        let nsps = n / 12_000;
        let step = std::f64::consts::TAU / nsps as f64;
        let pulse = (1..=3 * nsps).map(|i| (pulse(i as f64 / nsps as f64 - 1.5) * step) as f32).collect();
        Wave {
            tones,
            nsps,
            pulse: std::sync::Arc::new(pulse),
            carrier: std::f64::consts::TAU * f0_hz / rate as f64,
            phase: 0.0,
            at: 0,
        }
    }

    /// Samples in all.
    pub fn len(&self) -> usize {
        SYMBOLS * self.nsps
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// Samples made so far.
    pub fn position(&self) -> usize {
        self.at
    }

    /// The next samples; how many (fewer than asked: that's the end).
    pub fn fill(&mut self, out: &mut [f32]) -> usize {
        let (n, nramp) = (self.nsps, self.nsps / 4);
        let made = out.len().min(self.len() - self.at);
        for o in &mut out[..made] {
            let (sym, m) = (self.at / n, self.at % n);
            let mut v = self.phase.sin();
            let (from_start, to_end) = (self.at, self.len() - self.at);
            if from_start < nramp {
                v *= 0.5 - 0.5 * (std::f64::consts::PI * from_start as f64 / nramp as f64).cos();
            } else if to_end <= nramp {
                v *= 0.5 - 0.5 * (std::f64::consts::PI * to_end as f64 / nramp as f64).cos();
            }
            *o = v as f32;
            // This symbol's shift and what reaches here of its neighbours'.
            let mut d = self.carrier + (self.tones[sym] as f32 * self.pulse[n + m]) as f64;
            if sym > 0 {
                d += (self.tones[sym - 1] as f32 * self.pulse[2 * n + m]) as f64;
            }
            if sym + 1 < SYMBOLS {
                d += (self.tones[sym + 1] as f32 * self.pulse[m]) as f64;
            }
            self.phase = (self.phase + d) % std::f64::consts::TAU;
            self.at += 1;
        }
        made
    }

    /// All that's left of it.
    pub fn collect(mut self) -> Vec<f32> {
        let mut v = vec![0f32; self.len() - self.at];
        self.fill(&mut v);
        v
    }
}
