//! The four-carrier BPSK modem (decode_stream_MPSK). The original has no working receiver for it: what it was itself
//! translated from is still there, unfinished, compiled out and with its frames going nowhere; this is that, finished.
//! Four carriers 175 Hz apart, 100 Bd each, with one clock, one level and one frequency correction for all.

use super::bank::{LPF, SMOOTH};
use super::dcd::{Dcd, Sums};
use super::filter::low_pass;
use super::found::{FEC, Found, Kind, Marks, PLAIN};
use super::modes::Mode;
use super::{BLOCK, Point, math};
use crate::mpsk;
use std::f32::consts::{FRAC_PI_2, PI};

const CARRIERS: usize = 4;
const OFF: [f32; CARRIERS] = [-262.5, -87.5, 87.5, 262.5];
/// One sample in this many is worked on.
const EVERY: usize = 4;
const RATE: f32 = 12000.0;
/// Room for a symbol's samples, then: 30, and what the clock is off.
const ROOM: usize = 60;
/// How far off tune is followed, Hz.
const REACH: f32 = 10.0;

/// The four carriers' in-phase arms, then their quadrature ones.
type Arms = [f32; 2 * CARRIERS];

pub struct Mpsk {
    hz: f32,
    /// How far off tune it is, Hz.
    off: f32,
    osc: [f32; CARRIERS],
    thin: Vec<f32>,
    bit: Vec<f32>,
    afc: Vec<f32>,
    /// The mixer's output, and what's kept of it filtered; their past first.
    mixed: Vec<Arms>,
    kept: Vec<Arms>,
    agc: f32,
    /// The last two outputs of the frequency correction's filter.
    past: [Arms; 2],
    /// This symbol's samples, and their size.
    now: [Arms; ROOM],
    size: [[f32; CARRIERS]; ROOM],
    n: usize,
    phase: f32,
    /// The size at each sample of a symbol, averaged, and where it was greatest.
    strength: [f32; ROOM],
    middle: usize,
    /// The last symbols, and the steady turn between them.
    last: Arms,
    turn: [f32; CARRIERS],
    frame: mpsk::Decoder,
}

fn filter(taps: &[f32], x: &[Arms]) -> Arms {
    let mut acc = [0.0; 2 * CARRIERS];
    for (x, t) in x.iter().zip(taps) {
        for (a, x) in acc.iter_mut().zip(x) {
            *a += x * t;
        }
    }
    acc
}

impl Mpsk {
    pub fn new(hz: f32, m: &Mode) -> Mpsk {
        let rate = RATE / EVERY as f32;
        Mpsk {
            hz,
            off: 0.0,
            osc: [0.0; CARRIERS],
            thin: low_pass(m.smooth, SMOOTH, RATE),
            bit: low_pass(m.low, LPF, rate),
            afc: low_pass(m.baud as f32, LPF, rate),
            mixed: vec![Arms::default(); SMOOTH + BLOCK],
            kept: vec![Arms::default(); LPF + BLOCK / EVERY],
            agc: 0.0,
            past: [Arms::default(); 2],
            now: [Arms::default(); ROOM],
            size: [[0.0; CARRIERS]; ROOM],
            n: 0,
            phase: 0.0,
            strength: [0.0; ROOM],
            middle: 0,
            last: Arms::default(),
            turn: [0.0; CARRIERS],
            frame: mpsk::Decoder::new(),
        }
    }

    /// Whether a frame is being received.
    pub fn loading(&self) -> bool {
        self.frame.loading()
    }

    pub fn block(
        &mut self,
        x: &[f32; BLOCK],
        mut dcd: Option<&mut Dcd>,
        marks: &mut Marks,
        found: &mut Found,
        mut points: Option<&mut Vec<Point>>,
    ) {
        self.mixed.copy_within(BLOCK.., 0);
        self.kept.copy_within(BLOCK / EVERY.., 0);
        for (i, &x) in x.iter().enumerate() {
            let mut arms = Arms::default();
            for c in 0..CARRIERS {
                self.osc[c] += (self.hz + self.off + OFF[c]) * 2.0 * PI / RATE;
                if self.osc[c] > 2.0 * PI {
                    self.osc[c] -= 2.0 * PI;
                }
                let (s, k) = math::sin_cos(self.osc[c]);
                (arms[c], arms[CARRIERS + c]) = (x * s, x * k);
            }
            self.mixed[SMOOTH + i] = arms;
            if i % EVERY != 0 {
                continue;
            }
            let k = i / EVERY;
            self.kept[LPF + k] = filter(&self.thin, &self.mixed[i..i + SMOOTH]);
            let mut bit = filter(&self.bit, &self.kept[k..k + LPF]);
            let mut afc = filter(&self.afc, &self.kept[k..k + LPF]);
            self.level(&mut bit, &mut afc);
            self.tune(afc);
            self.now[self.n] = bit;
            self.n += 1;
            self.phase += 400.0 / RATE;
            if self.phase >= 1.0 || self.n == ROOM {
                self.symbol(dcd.as_deref_mut(), marks, found, points.as_deref_mut());
            }
        }
    }

    /// One level for all: quick up, slow down.
    fn level(&mut self, bit: &mut Arms, afc: &mut Arms) {
        for c in 0..CARRIERS {
            let mut amp = (bit[c] * bit[c] + bit[CARRIERS + c] * bit[CARRIERS + c]).sqrt();
            let k = if amp > self.agc { 0.01 } else { 0.0025 };
            self.agc = self.agc * (1.0 - k) + amp * k;
            if self.agc > 1.0 {
                for a in [c, CARRIERS + c] {
                    bit[a] /= self.agc;
                    afc[a] /= self.agc;
                }
                amp /= self.agc;
            }
            self.size[self.n][c] = amp;
        }
    }

    /// The frequency followed: by how the carriers turn from sample to sample.
    fn tune(&mut self, now: Arms) {
        let [one, two] = &self.past;
        for c in 0..CARRIERS {
            let q = CARRIERS + c;
            self.off -= ((now[c] - two[c]) * one[q] - (now[q] - two[q]) * one[c]) * 0.07;
        }
        self.off = self.off.clamp(-REACH, REACH);
        self.past = [now, self.past[0]];
    }

    fn symbol(
        &mut self,
        mut dcd: Option<&mut Dcd>,
        marks: &mut Marks,
        found: &mut Found,
        mut points: Option<&mut Vec<Point>>,
    ) {
        for c in 0..CARRIERS {
            let mut best = 0.0;
            for (k, s) in self.strength[..self.n].iter_mut().enumerate() {
                *s = *s * 0.95 + self.size[k][c] * 0.05;
                if *s > best {
                    best = *s;
                    self.middle = k;
                }
            }
            // each carrier moves the clock a quarter of the way
            let place = self.middle as f32 / (self.n - 1).max(1) as f32;
            let pull = (1.0 / 35.0) * (1.0 - 2.0 * place.min(1.0 - place)) * 0.25;
            self.phase += if place > 0.5 { -pull } else { pull };

            // the turn since the last symbol, less the steady part of it
            let (i, q) = (self.now[self.middle][c], self.now[self.middle][CARRIERS + c]);
            let (i1, q1) = (self.last[c], self.last[CARRIERS + c]);
            (self.last[c], self.last[CARRIERS + c]) = (i, q);
            let angle = math::atan2(q * i1 - i * q1, i * i1 + q * q1);
            let off = if angle.abs() < FRAC_PI_2 { angle } else { angle - PI.copysign(angle) };
            self.turn[c] = self.turn[c] * 0.9 - off * 0.1;
            let angle = angle + self.turn[c];
            let bit = angle.abs() < FRAC_PI_2;
            if let Some(p) = &mut points {
                p.push(Point { phase: angle, mag: (i * i + q * q).sqrt() });
            }
            if let Some(d) = &mut dcd {
                d.bit(bit);
            }
            if let Some((data, corrected)) = self.frame.push_bit(bit) {
                marks.got(if corrected > 0 { FEC } else { PLAIN });
                found.add(&data, Kind::Mpsk { corrected, off: self.off });
            }
        }
        // (once for all four: they share it, and counted each time noise looks steady)
        if let Some(d) = &mut dcd {
            d.middle(self.middle as u8, Sums::F32);
        }
        // (what this symbol had no samples for)
        for s in &mut self.strength[self.n..] {
            *s *= 0.95;
        }
        self.n = 0;
        self.phase -= 1.0;
    }
}
