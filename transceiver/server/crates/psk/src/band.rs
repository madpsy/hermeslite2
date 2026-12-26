//! Every PSK signal in the passband at once: who's there, and what each is saying.
//!
//! Twice a second the audio's spectrum is searched for something the width of PSK standing over the noise beside it.
//! What's found is looked at closer in the last two seconds: under it, a carrier (by the signal's square) keyed at 31.25
//! or 62.5 a second (by its power's beat). One that is gets a receiver ([`crate::rx::Rx`]) of its own, and what was
//! heard of it already is read first. It keeps it over the pauses between overs. A station whose phases turn out to be
//! four is read as QPSK31.
//!
//! The last [`KEPT_S`] of audio are kept, so a signal picked can be read from before it was picked ([`Band::replay`]).

use crate::Mode;
use crate::dsp::{C, Front, SPS, dot, fft};
use crate::rx::{Event, Rx, RxSettings, Sense, Squelch, carrier, smoothing};
use std::f64::consts::PI;

/// Audio kept, seconds; and how much of it a signal just found is read from.
pub const KEPT_S: usize = 20;
const FOUND_S: usize = 10;
/// The most signals read at once.
pub const MOST: usize = 24;
/// A signal that never read as PSK is given up after this long; one that did, this long after it was last read.
const TRY_S: u64 = 4;
const HOLD_S: u64 = 90;
/// Signals nearer than this are one, Hz.
const SAME_HZ: f64 = 12.0;

const FFT: usize = 4096;
/// Over the noise beside it, a signal's width of spectrum must be this strong to be looked at.
const STANDS: f32 = 2.2;
/// Looked at closer each time, at most.
const LOOKS: usize = 12;

/// Something heard of a signal.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// As its own receiver has it.
    Rx(Event),
    /// Found, or found to be in another mode: read from here on, nothing before it counts.
    Found(Mode),
    /// Its receiver's gone (nothing for [`HOLD_S`], or it was another's).
    Gone,
}

pub struct Signal {
    pub id: u32,
    pub rx: Rx,
    /// Whether it has read as PSK at all; when it was found, and last read (samples).
    pub read: bool,
    found: u64,
    last: u64,
}

pub struct Band {
    rate: u32,
    lo: f64,
    hi: f64,
    /// The audio kept: the newest at `total` − 1, round and round.
    kept: Vec<f32>,
    total: u64,
    power: Vec<f32>,
    window: Vec<f32>,
    looked: u64,
    signals: Vec<Signal>,
    next: u32,
    out: Vec<(u32, Heard)>,
}

impl Band {
    /// Over `lo`–`hi` Hz of mono audio at `rate`.
    pub fn new(rate: u32, lo: f64, hi: f64) -> Band {
        Band {
            rate,
            lo,
            hi,
            kept: vec![0.0; KEPT_S * rate as usize],
            total: 0,
            power: vec![0.0; FFT / 2],
            window: (0..FFT).map(|i| (0.5 - 0.5 * (2.0 * PI * (i as f64 + 0.5) / FFT as f64).cos()) as f32).collect(),
            looked: 0,
            signals: Vec::new(),
            next: 1,
            out: Vec::new(),
        }
    }

    /// Another frequency altogether: everything forgotten.
    pub fn reset(&mut self) {
        for s in self.signals.drain(..) {
            self.out.push((s.id, Heard::Gone));
        }
        self.total = 0;
        self.looked = 0;
        self.power.fill(0.0);
    }

    /// The signals being read, or tried.
    pub fn signals(&self) -> &[Signal] {
        &self.signals
    }

    pub fn take(&mut self) -> Vec<(u32, Heard)> {
        std::mem::take(&mut self.out)
    }

    /// The last `n` samples kept, the oldest first (fewer if there haven't been as many).
    fn last(&self, n: usize) -> Vec<f32> {
        let len = self.kept.len() as u64;
        let n = (n as u64).min(self.total).min(len);
        (self.total - n..self.total).map(|i| self.kept[(i % len) as usize]).collect()
    }

    /// A new receiver given what's kept of the last `seconds`, as if it had been there.
    pub fn replay(&self, rx: &mut Rx, seconds: usize) {
        rx.process(&self.last(seconds * self.rate as usize));
    }

    pub fn process(&mut self, x: &[f32]) {
        let len = self.kept.len() as u64;
        // (in steps no longer than the time between looks)
        for x in x.chunks(self.rate as usize / 4) {
            for &v in x {
                self.kept[(self.total % len) as usize] = if v.is_finite() { v } else { 0.0 };
                self.total += 1;
            }
            let now = self.total;
            for s in &mut self.signals {
                s.rx.process(x);
                s.hear(now, &mut self.out);
            }
            if self.total - self.looked >= self.rate as u64 / 2 && self.total >= 2 * self.rate as u64 {
                self.looked = self.total;
                self.look();
            }
        }
    }

    /// What there is to find, and what's over.
    fn look(&mut self) {
        let now = self.total;
        let second = self.rate as u64;
        let out = &mut self.out;
        self.signals.retain(|s| {
            let gone = if s.read { now - s.last > HOLD_S * second } else { now - s.found > TRY_S * second };
            if gone && s.read {
                out.push((s.id, Heard::Gone));
            }
            !gone
        });
        self.merge();
        for i in 0..self.signals.len() {
            if let Some(mode) = self.signals[i].rx.really() {
                self.reread(i, mode);
            }
        }
        let peaks = self.peaks();
        let recent = self.last(2 * self.rate as usize + 2048);
        let mut looks = 0;
        for hz in peaks {
            if self.signals.iter().any(|s| (s.rx.hz() - hz).abs() < 0.7 * s.rx.settings().mode.baud()) {
                continue;
            }
            looks += 1;
            if looks > LOOKS {
                break;
            }
            let Some((mode, hz)) = self.keyed(&recent, hz) else { continue };
            if !(self.lo..=self.hi).contains(&hz) || self.signals.iter().any(|s| (s.rx.hz() - hz).abs() < SAME_HZ) {
                continue;
            }
            if self.signals.len() >= MOST {
                // (room made: the one quiet the longest)
                let Some(i) =
                    (0..MOST).filter(|&i| self.signals[i].rx.state() < 2).min_by_key(|&i| self.signals[i].last)
                else {
                    break;
                };
                let s = self.signals.remove(i);
                if s.read {
                    self.out.push((s.id, Heard::Gone));
                }
            }
            let set = RxSettings { mode, hz, sense: Sense::Auto, afc: true, squelch: Squelch::Normal };
            let id = self.next;
            self.next += 1;
            self.signals.push(Signal { id, rx: Rx::new(set, self.rate), read: false, found: now, last: now });
            self.reread(self.signals.len() - 1, mode);
        }
    }

    /// Signal `i`'s receiver new, in `mode`, and given what's kept.
    fn reread(&mut self, i: usize, mode: Mode) {
        let s = &self.signals[i];
        let mut rx = Rx::new(RxSettings { mode, hz: s.rx.hz(), ..*s.rx.settings() }, self.rate);
        self.replay(&mut rx, FOUND_S);
        let s = &mut self.signals[i];
        if s.read {
            self.out.push((s.id, Heard::Found(mode)));
        }
        s.rx = rx;
        s.hear(self.total, &mut self.out);
    }

    /// Two that have come to the same signal: the later found goes.
    fn merge(&mut self) {
        let mut i = 1;
        while i < self.signals.len() {
            let hz = self.signals[i].rx.hz();
            if self.signals[..i].iter().any(|s| (s.rx.hz() - hz).abs() < SAME_HZ / 2.0) {
                let s = self.signals.remove(i);
                if s.read {
                    self.out.push((s.id, Heard::Gone));
                }
            } else {
                i += 1;
            }
        }
    }

    /// Where the spectrum stands over the noise by a PSK signal's width, the strongest first, Hz.
    fn peaks(&mut self) -> Vec<f64> {
        let x = self.last(FFT);
        if x.len() < FFT {
            return vec![];
        }
        let mut z: Vec<C> = x.iter().zip(&self.window).map(|(&v, &w)| C::new(v * w, 0.0)).collect();
        fft(&mut z);
        for (p, v) in self.power.iter_mut().zip(&z) {
            *p += 0.4 * (v.norm() - *p);
        }
        let per = self.rate as f64 / FFT as f64;
        let bin = |hz: f64| (hz / per).round() as usize;
        let (lo, hi) = (bin(self.lo - 20.0).max(1), bin(self.hi + 20.0).min(self.power.len() - 1));
        let half = bin(16.0);
        let wide = bin(180.0);
        // The noise beside each: the spectrum's quieter part for 180 Hz either way (a block at a time).
        let mut floor = Vec::new();
        for b in (lo..=hi).step_by(8) {
            let mut near: Vec<f32> = self.power[b.saturating_sub(wide).max(lo)..(b + wide).min(hi) + 1].to_vec();
            let k = near.len() * 3 / 10;
            // (the 30th of a hundred, up to the mean: noise's power is spread as an exponential is)
            floor.push(*near.select_nth_unstable_by(k, f32::total_cmp).1 / 0.55);
        }
        let stands = |b: usize| -> f32 {
            let sum: f32 = self.power[b - half.min(b)..=(b + half).min(self.power.len() - 1)].iter().sum();
            sum / (2 * half + 1) as f32 / floor[((b - lo) / 8).min(floor.len() - 1)].max(1e-20)
        };
        let s: Vec<f32> = (lo..=hi).map(stands).collect();
        let mut found: Vec<(f32, f64)> = Vec::new();
        for i in 0..s.len() {
            let around = &s[i.saturating_sub(half)..(i + half + 1).min(s.len())];
            if s[i] < STANDS || around.iter().any(|&v| v > s[i]) {
                continue;
            }
            // (its middle: the centre of what's over the noise there)
            let b = i + lo;
            let base = floor[(i / 8).min(floor.len() - 1)];
            let (mut sum, mut at) = (0f64, 0f64);
            for k in b.saturating_sub(half + 2)..=(b + half + 2).min(self.power.len() - 1) {
                let p = (self.power[k] - 1.5 * base).max(0.0) as f64;
                sum += p;
                at += p * k as f64;
            }
            found.push((s[i], if sum > 0.0 { at / sum * per } else { b as f64 * per }));
        }
        // (not what's no more than a strong signal's own skirt, out where the noise is lower still)
        let level = |hz: f64| -> f64 {
            let b = bin(hz).min(self.power.len() - 1);
            self.power[b - half.min(b)..=(b + half).min(self.power.len() - 1)].iter().map(|&p| p as f64).sum()
        };
        let levels: Vec<(f64, f64, f64)> = found
            .iter()
            .map(|&(_, hz)| {
                let mode = self.signals.iter().find(|s| (s.rx.hz() - hz).abs() < SAME_HZ).map(|s| s.rx.settings().mode);
                (hz, level(hz), mode.unwrap_or(Mode::Psk31).baud())
            })
            .collect();
        found.retain(|&(_, hz)| {
            let l = level(hz);
            levels.iter().all(|&(at, of, baud)| of <= l || l > of * skirt((hz - at) / baud))
        });
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found.into_iter().map(|f| f.1).collect()
    }

    /// Whether there's PSK at about `hz` in `x` (the last two seconds): its mode and frequency.
    fn keyed(&self, x: &[f32], hz: f64) -> Option<(Mode, f64)> {
        let mut best: Option<(f64, Mode, f64)> = None;
        for mode in [Mode::Psk31, Mode::Psk63] {
            let baud = mode.baud();
            let mixed = |hz: f64| {
                let mut front = Front::new(self.rate, baud, hz);
                let z: Vec<C> = x.iter().filter_map(|&v| front.push(v)).collect();
                z[z.len().saturating_sub(64 * SPS)..].to_vec()
            };
            let z = mixed(hz);
            let beat = beat(&z);
            if beat < 25.0 || best.is_some_and(|b| b.0 >= beat) {
                continue;
            }
            if let Some(c) = carrier(&z, false, 0.5, false) {
                // (a signal squared has a line half the speed either side of its middle too: whichever's strongest
                // seen from there is the middle)
                let hz = hz + c.offset * baud;
                let middle = [0.0, -0.5, 0.5]
                    .into_iter()
                    .filter_map(|d| {
                        let at = hz + d * baud;
                        carrier(&mixed(at), false, 0.1, false).map(|c| (c.strength, at + c.offset * baud))
                    })
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                best = middle.map(|m| (beat, mode, m.1)).or(best);
            } else if mode == Mode::Psk31
                && let Some(c) = carrier(&z, true, 0.13, false)
            {
                best = Some((beat, Mode::Qpsk31, hz + c.offset * baud));
            }
        }
        best.map(|b| (b.1, b.2))
    }

    /// The PSK signal nearest `near`, within `range` Hz: its middle, and its mode if it's known. One being read, else
    /// whatever stands over the noise.
    pub fn find(&mut self, near: f64, range: f64) -> Option<(f64, Option<Mode>)> {
        let away = |hz: f64| (hz - near).abs();
        let reading = self
            .signals
            .iter()
            .filter(|s| s.read && away(s.rx.hz()) <= range)
            .min_by(|a, b| away(a.rx.hz()).total_cmp(&away(b.rx.hz())));
        if let Some(s) = reading {
            return Some((s.rx.hz(), Some(s.rx.settings().mode)));
        }
        let hz = self.peaks().into_iter().filter(|&p| away(p) <= range).min_by(|a, b| away(*a).total_cmp(&away(*b)))?;
        let recent = self.last(2 * self.rate as usize + 2048);
        Some(match self.keyed(&recent, hz) {
            Some((mode, hz)) => (hz, Some(mode)),
            None => (hz, None),
        })
    }
}

/// The most a signal's own keying puts `x` symbol rates from its middle, against the signal, with 10 dB to spare: its
/// symbols' raised cosine falls 18 dB an octave.
fn skirt(x: f64) -> f64 {
    let u = (2.0 * x).abs();
    if u < 2.0 { 1.0 } else { 10.0 / (PI * u * u * u).powi(2) }
}

impl Signal {
    fn hear(&mut self, now: u64, out: &mut Vec<(u32, Heard)>) {
        for e in self.rx.take_events() {
            if !self.read {
                if !matches!(e, Event::Locked(_)) {
                    continue;
                }
                self.read = true;
                out.push((self.id, Heard::Found(self.rx.settings().mode)));
            }
            out.push((self.id, Heard::Rx(e)));
        }
        if self.rx.state() == 2 {
            self.last = now;
        }
    }
}

/// How far the line at the symbol rate in a signal's power stands over noise's.
fn beat(z: &[C]) -> f64 {
    let smooth = smoothing();
    let (mut line, mut total, mut mean) = (C::default(), 0f64, 0f64);
    let p: Vec<f32> = z.windows(smooth.len()).map(|w| dot(&smooth, w).norm()).collect();
    for v in &p {
        mean += *v as f64 / p.len().max(1) as f64;
    }
    for (i, &v) in p.iter().enumerate() {
        let v = v - mean as f32;
        line = line + C::turn(-2.0 * PI * (i % SPS) as f64 / SPS as f64) * v;
        total += (v * v) as f64;
    }
    if total > 0.0 { line.norm() as f64 / total } else { 0.0 }
}
