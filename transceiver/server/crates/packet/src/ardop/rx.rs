//! The receiver. The original's, step for step, with its state in one place.

use super::{DATA, HEADER, HEADER_DATA, HEADER_RS, MODES, Mode, Modulation, NO_SESSION, PI};
use super::{block_len, crc, rs, share, template, type_parity};
use crate::rx::{Own, Settings};
use crate::trig::{cos, sin};

const TAU: f32 = 2.0 * PI;
/// A symbol at 50 and at 100 Bd.
const LONG: usize = 240;
const SHORT: usize = 120;

/// How loud a leader must be against what's about it, dB (the original's squelch of 5, times 3).
const SQUELCH: f32 = 15.0;
/// How far off tune a leader may be, Hz.
const TUNING: f32 = 100.0;
/// How long after a leader was found it must have ended, ms.
const LEADER_TIMEOUT: u64 = 1000;

/// How far off the beginning of the symbols is looked for with the frame type's tones, in samples; and how much before
/// the place found is best for the data (measured, with every mode: 8PSK on ten carriers loses one frame in ten without
/// any noise if it's 3 samples late, none if it's right).
const SLIP: usize = 72;
const EARLY: usize = 3;

/// The leader is looked for in 12.5 Hz bins over 80 ms: these.
const FIRST_BIN: usize = 98 + 8;
const LEADER_BINS: usize = 29;
const LEADER_WINDOW: usize = 960;

/// Whether the channel is in use is worked out over this many samples, in bins of 11.7 Hz from 1149 to 1852 Hz.
const BUSY_WINDOW: usize = 1024;
const BUSY_FIRST: usize = 98;
const BUSY_BINS: usize = 61;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    /// Looking for a leader.
    Searching,
    /// Found one: where do its symbols begin.
    Symbols,
    /// Where does it end.
    LeaderEnd,
    Type,
    Header,
    Data,
}

pub(crate) struct Receiver {
    state: State,
    /// Samples in so far.
    at: u64,
    leader_at: u64,
    /// Audio as it came, not yet searched for a leader.
    raw: Vec<i16>,
    /// Audio mixed (which turns the spectrum over, about 1500 Hz) and filtered, and how far it's been used.
    mixed: Vec<i16>,
    used: usize,

    /// How loud the best leader was the last time, dB.
    prior: f32,
    offset: f32,
    phase: f32,
    /// What the audio is multiplied by.
    gain: f32,
    filter: Filter,
    windows: Box<Windows>,
    bins: Box<Bins<LEADER_BINS>>,

    /// What the header said.
    mode: Mode,
    size: (usize, usize),
    /// Bytes of each block still to come.
    left: usize,
    /// Each carrier's block as received (4FSK), or its symbols' phases and sizes (the others).
    blocks: [Vec<u8>; 10],
    phases: [Vec<(i16, i16)>; 10],
    /// Whether the PSK modes' first symbol has been had; each carrier's last phase, and what is an outer point of 16QAM.
    referenced: bool,
    last: [i16; 10],
    threshold: [i16; 10],
    tones: Bins<16>,
    carriers: Bins<10>,

    busy: Busy,

    /// With the original's faults.
    #[cfg(test)]
    pub(super) as_original: bool,
}

/// The windows the original's detectors use.
struct Windows {
    /// Meant to be a raised cosine over 960 samples, which it is not: it is indexed wrongly, so the first half is all
    /// but silenced and the second all but let through, 40 ms in all. Kept: how a leader is found depends on it.
    search: [f32; LEADER_WINDOW],
    /// Raised cosines over 960, 240 and 120 samples (60 values, each used 8, 2 or 1 times running).
    hann: [f32; 60],
    /// And one that begins and ends at 0, over 120.
    hanning: [f32; SHORT],
}

impl Windows {
    fn new() -> Windows {
        let hann = |n: usize, i: usize| (0.5 - 0.5 * cos(i as f32 * (TAU / n as f32) + TAU / n as f32) as f64) as f32;
        Windows {
            search: std::array::from_fn(|i| hann(960, if i < 480 { i / 8 % 60 } else { 479 - i / 8 % 60 })),
            hann: std::array::from_fn(|i| hann(120, i)),
            hanning: std::array::from_fn(|i| (0.5 - 0.5 * cos(i as f32 * (TAU / 119.0)) as f64) as f32),
        }
    }
}

/// Goertzel's filter for K frequencies at once, each worked out just as on its own.
#[derive(Clone)]
struct Bins<const K: usize> {
    n: usize,
    cos: [f32; K],
    sin: [f32; K],
}

impl<const K: usize> Bins<K> {
    /// `m`: the frequencies in 1/n of the sample rate.
    fn new(n: usize, m: [f32; K]) -> Bins<K> {
        let angle = m.map(|m| TAU * m / n as f32);
        Bins { n, cos: angle.map(cos), sin: angle.map(sin) }
    }

    /// The real and imaginary part at each, scaled to the signal's size. `x`: samples, already windowed.
    #[inline(always)]
    fn run(&self, x: impl Iterator<Item = f32>) -> ([f32; K], [f32; K]) {
        let coef = self.cos.map(|c| 2.0 * c);
        let (mut z1, mut z2) = ([0f32; K], [0f32; K]);
        for x in x {
            for k in 0..K {
                let w = x + z1[k] * coef[k] - z2[k];
                (z2[k], z1[k]) = (z1[k], w);
            }
        }
        let n = self.n as f32;
        let mut out = ([0f32; K], [0f32; K]);
        for k in 0..K {
            let w = z1[k] * coef[k] - z2[k];
            out.0[k] = 2.0 * (w - self.cos[k] * z1[k]) / n;
            out.1[k] = 2.0 * (self.sin[k] * z1[k]) / n;
        }
        out
    }

    fn flat(&self, x: &[i16]) -> ([f32; K], [f32; K]) {
        self.run(x[..self.n].iter().map(|&x| x as f32))
    }

    fn windowed(&self, x: &[i16], w: &[f32]) -> ([f32; K], [f32; K]) {
        self.run(x[..self.n].iter().zip(w).map(|(&x, w)| x as f32 * w))
    }

    /// With a raised cosine over 120, 240 or 960 samples.
    fn hann(&self, x: &[i16], w: &[f32; 60]) -> ([f32; K], [f32; K]) {
        let each = self.n / 120;
        let w = |i: usize| if i < self.n / 2 { w[i / each % 60] } else { w[59 - i / each % 60] };
        self.run(x[..self.n].iter().enumerate().map(|(i, &x)| x as f32 * w(i)))
    }
}

/// Rounded once from double precision: the same everywhere but for a last bit once in a blue moon.
fn atan2(y: f32, x: f32) -> f32 {
    (y as f64).atan2(x as f64) as f32
}

fn power(re: f32, im: f32) -> f32 {
    re * re + im * im
}

/// What brings weak audio up to where whole numbers are fine enough; the rest is left as it is. (The original has no
/// such thing: it hears nothing below about -45 dBFS, however clear.)
fn gain(x: &[i16]) -> f32 {
    const ENOUGH: u32 = 1024;
    let peak = x.iter().fold(0, |p, x| p.max(x.unsigned_abs())) as u32;
    if peak == 0 || peak >= ENOUGH { 1.0 } else { (ENOUGH / peak).next_power_of_two() as f32 }
}

/// How far a peak is from its bin, in bins, from the sizes at the bins below, at and above it. (The factor is
/// Blackman's window's, not that of the one in use: the original asks for the wrong one.)
fn peak_offset(below: f32, at: f32, above: f32) -> f32 {
    (1.75 * (above - below) as f64 / (below + at + above) as f64) as f32
}

impl Receiver {
    pub fn new(s: &Settings) -> Receiver {
        Receiver {
            state: State::Searching,
            at: 0,
            leader_at: 0,
            raw: Vec::with_capacity(4096),
            mixed: Vec::with_capacity(8192),
            used: 0,
            prior: 0.0,
            offset: 0.0,
            phase: 0.0,
            gain: 1.0,
            filter: Filter::new(),
            windows: Box::new(Windows::new()),
            bins: Box::new(Bins::new(LEADER_WINDOW, std::array::from_fn(|i| (FIRST_BIN + i) as f32))),
            mode: MODES[0],
            size: (0, 0),
            left: 0,
            blocks: std::array::from_fn(|_| Vec::with_capacity(258)),
            phases: std::array::from_fn(|_| Vec::with_capacity(1100)),
            referenced: false,
            last: [0; 10],
            threshold: [0; 10],
            tones: Bins::new(SHORT, [0.0; 16]),
            carriers: Bins::new(SHORT, [0.0; 10]),
            busy: Busy::new(s.dcd_threshold),
            #[cfg(test)]
            as_original: false,
        }
    }

    /// Whether to do it with the original's faults, to compare it with the original: in tests only.
    fn exact(&self) -> bool {
        #[cfg(test)]
        return self.as_original;
        #[cfg(not(test))]
        false
    }

    fn ms(&self) -> u64 {
        self.at / 12
    }

    fn clear(&mut self) {
        self.state = State::Searching;
        self.mixed.clear();
        self.used = 0;
        self.raw.clear();
    }

    /// Drops what of the mixed samples has been used, but for as much as `align` may go back.
    fn shift(&mut self) {
        let keep = if self.exact() { 0 } else { SLIP };
        let drop = self.used.min(self.mixed.len()).saturating_sub(keep);
        self.mixed.drain(..drop);
        self.used -= drop;
    }

    // ---- the leader ----

    /// Whether there's a leader in the first 1200 samples, and how far off tune (`offset`).
    fn find_leader(&mut self, x: &[i16]) -> bool {
        self.gain = gain(x);
        let (re, im) = self.bins.windowed(x, &self.windows.search);
        let mag: [f32; LEADER_BINS] = std::array::from_fn(|i| power(re[i], im[i]));
        let all = mag.iter().fold(0f32, |a, m| a + m);
        // The two tones, 4 bins apart, that stand out best from what's left without them and their neighbours.
        let (mut best, mut at, mut noise) = (-100f32, None, 0f32);
        for i in 4..=LEADER_BINS - 9 {
            let signal = (mag[i] * mag[i + 4]).sqrt();
            let near = mag[i..=i + 5].iter().fold(mag[i - 1], |a, m| a + m);
            let rest = (all - near) / (LEADER_BINS - 8) as f32;
            let sn = signal / rest;
            if sn > best {
                (best, at, noise) = (sn, Some(i), rest.max(1000.0 / (self.gain * self.gain)));
            }
        }
        // (none: digital silence. The original then reads outside its arrays.)
        let Some(p) = at else {
            self.prior = f32::NEG_INFINITY;
            return false;
        };
        let db = |sn: f32| 10.0 * (sn as f64).log10() as f32;
        let sn = db((mag[p] + mag[p + 4]) / noise);
        // It must be there twice running.
        if !(sn > SQUELCH && self.prior > SQUELCH) {
            self.prior = sn;
            return false;
        }
        let size = |i: usize| mag[i].sqrt();
        let (left, right) = (size(p), size(p + 4));
        let (l, r) = (peak_offset(size(p - 1), left, size(p + 1)), peak_offset(size(p + 3), right, size(p + 5)));
        let bin = (FIRST_BIN + p) as f32;
        let offset = (12.5 * (bin + l * left / (left + right) + r * right / (left + right) - 118.0) as f64) as f32;
        if offset.abs() > TUNING + 7.0 {
            self.prior = sn;
            return false;
        }
        // Again at the frequencies found, 20 ms later. (The original also works it out at 0 and 10 ms, and overwrites it.)
        // The original looks as far from the bins of the peaks, not from the tones' own, as it is off tune: twice as far
        // off, where there's nothing. It has the frames of a station that is right on its frequency, or 50 Hz off it
        // (one tone is where the other should be then), and loses all of one that is 25 Hz off, however strong.
        let bin = if self.exact() { FIRST_BIN + p } else { 118 } as f64;
        let tones = [bin, bin + 4.0].map(|b| (b + offset as f64 / 12.5) as f32);
        let (re, im) = Bins::new(LEADER_WINDOW, tones).hann(&x[LONG..], &self.windows.hann);
        if db((re[0] * re[0] + im[0] * im[0] + re[1] * re[1] + im[1] * im[1]) / noise) > SQUELCH {
            self.offset = offset;
            return true;
        }
        false
    }

    /// Puts `used` at the beginning of one of the leader's symbols.
    fn find_symbols(&mut self) -> bool {
        let x = &self.mixed[self.used..];
        if x.len() < LEADER_WINDOW {
            return false;
        }
        let narrow = narrow(x.first_chunk().unwrap_or(&[0; LEADER_WINDOW]));
        // Where it matches the leader's symbol best, of 240 places. (Eight at a time; each sum in the original's order.)
        const LANES: usize = 8;
        let (mut best, mut at, mut biggest) = (-1_000_000f32, 0, 0f32);
        for j in (360..600).step_by(LANES) {
            let (mut sum, mut most) = ([0f32; LANES], [0f32; LANES]);
            for i in 0..LONG {
                let t = template(i) as i32;
                for (k, &y) in narrow[120 + i + j..][..LANES].iter().enumerate() {
                    let p = (t * y as i32) as f32;
                    sum[k] += p;
                    most[k] = if p.abs() > most[k] { p.abs() } else { most[k] };
                }
            }
            for k in 0..LANES {
                biggest = biggest.max(most[k]);
                if sum[k].abs() > best {
                    (best, at) = (sum[k].abs(), j + k);
                }
            }
        }
        if best <= 40.0 * biggest {
            return false;
        }
        // Within two samples of there, where the phase at 1500 Hz is nearest to 0 or a half turn (from below).
        let bin = Bins::new(LONG, [30.0]);
        let (mut least, mut by) = (5000f32, 0);
        for i in 0..5 {
            let (re, im) = bin.hann(&x[at + i - 2..], &self.windows.hann);
            let phase = atan2(im[0], re[0]);
            let off = ((phase as f64 - (phase / PI).ceil() as f64 * PI as f64) as f32).abs();
            if off < least {
                (least, by) = (off, i);
            }
        }
        self.used += at + by - 2;
        true
    }

    /// Looks for the symbol that isn't turned over from the one before, and puts `used` behind it.
    fn find_leader_end(&mut self) -> bool {
        let symbols = (self.mixed.len() - self.used) / LONG;
        if symbols < 3 {
            return false;
        }
        let bin = Bins::new(LONG, [30.0]);
        let mut at = self.used;
        let phase = |at: usize| {
            let (re, im) = bin.flat(&self.mixed[at..]);
            atan2(im[0], re[0])
        };
        let turn = |a: f32, b: f32| {
            let d = a - b;
            if d > PI {
                d - TAU
            } else if d < -PI {
                d + TAU
            } else {
                d
            }
        };
        let (mut p1, mut p2) = (phase(at), phase(at + LONG));
        at += 2 * LONG;
        for _ in 0..symbols - 2 {
            let p3 = phase(at);
            at += LONG;
            if turn(p1, p2).abs() > 0.6667 * PI && turn(p2, p3).abs() < 0.3333 * PI {
                self.used = at;
                return true;
            }
            (p1, p2) = (p2, p3);
        }
        self.used = at - 2 * LONG;
        false
    }

    // ---- the frame type and the header ----

    /// The frame type; None: none it could be is near enough.
    fn frame_type(&mut self) -> Option<u8> {
        // (1650 Hz's tone is 0's: the spectrum is turned over)
        let bins = Bins::new(LONG, [27.0, 29.0, 31.0, 33.0]);
        let mut mags = [[0i32; 4]; 8];
        for (i, m) in mags.iter_mut().enumerate() {
            let (re, im) = bins.hann(&self.mixed[self.used + i * LONG..], &self.windows.hann);
            *m = std::array::from_fn(|k| ((re[k] * re[k]) as i32 as f32 + im[k] * im[k]) as i32);
        }
        self.used += 8 * LONG;
        nearest_type(&mags)
    }

    /// Puts `used`, just behind the frame type, where the type's tones say it should be.
    ///
    /// Where the symbols begin was worked out from one of the leader's alone, and in some noise (6 dB in 3 kHz will do) is
    /// often wrong by a quarter of a symbol of what follows or more. The original then loses the frame at its header,
    /// though each of its tones is 20 dB out of the noise.
    fn align(&mut self) {
        let start = self.used - 8 * LONG;
        let bins = Bins::new(LONG, [27.0, 29.0, 31.0, 33.0]);
        let heard = |at: usize| {
            (0..8).fold(0f32, |sum, i| {
                let kind = if i < 4 { HEADER } else { HEADER ^ NO_SESSION };
                let tone = if i % 4 < 3 { kind >> (4 - 2 * (i % 4)) & 3 } else { type_parity(kind) };
                let (re, im) = bins.flat(&self.mixed[at + i * LONG..]);
                let k = 3 - tone as usize;
                sum + power(re[k], im[k])
            })
        };
        // (as far as there are samples)
        let (first, last) = (start.saturating_sub(SLIP), (start + SLIP).min(self.mixed.len() - 8 * LONG));
        let best = |places: &mut dyn Iterator<Item = usize>| {
            places.map(|at| (heard(at), at)).fold((-1f32, start), |b, h| if h.0 > b.0 { h } else { b }).1
        };
        let near = best(&mut (first..=last).step_by(6));
        let at = best(&mut (near.saturating_sub(5).max(first)..=(near + 5).min(last)));
        self.used = at + 8 * LONG - EARLY;
    }

    /// Ready for `size` data and check bytes to a carrier.
    fn expect(&mut self, state: State, mode: Mode, size: (usize, usize)) {
        (self.state, self.mode, self.size) = (state, mode, size);
        self.left = block_len(size);
        self.referenced = false;
        self.blocks.iter_mut().for_each(Vec::clear);
        self.phases.iter_mut().for_each(Vec::clear);
        let n = mode.carriers;
        // The highest carrier first, which was sent lowest.
        if mode.modulation == Modulation::Fsk4 {
            let middle = [1500.0, 1750.0, 2250.0][n / 2];
            self.tones = Bins::new(
                SHORT,
                std::array::from_fn(|i| {
                    let highest = middle - 500.0 * (i / 4) as f32 + 150.0;
                    (highest - 100.0 * (i % 4) as f32) / 100.0
                }),
            );
        } else {
            let highest = if n == 1 { 1500.0 } else { 1400.0 + (n / 2) as f32 * 200.0 };
            self.carriers = Bins::new(SHORT, std::array::from_fn(|c| (highest - 200.0 * c as f32) / 100.0));
        }
    }

    // ---- the data ----

    /// Demodulates what is there; true: every block is complete.
    fn demodulate(&mut self) -> bool {
        match self.mode.modulation {
            Modulation::Fsk4 => {
                while self.left > 0 {
                    // (more than is needed: the original meant to follow the symbols' clock)
                    if self.mixed.len() - self.used < 4 * SHORT + 20 {
                        return false;
                    }
                    let mut bytes = [0u8; 4];
                    for _ in 0..4 {
                        let (re, im) = self.tones.flat(&self.mixed[self.used..]);
                        for (c, b) in bytes[..self.mode.carriers].iter_mut().enumerate() {
                            let m: [f32; 4] = std::array::from_fn(|k| power(re[4 * c + k], im[4 * c + k]));
                            let loudest = (0..3).find(|&k| (0..4).all(|l| l == k || m[k] > m[l]));
                            *b = *b << 2 | loudest.unwrap_or(3) as u8;
                        }
                        self.used += SHORT;
                    }
                    for (block, b) in self.blocks.iter_mut().zip(bytes).take(self.mode.carriers) {
                        block.push(b);
                    }
                    self.left -= 1;
                }
                true
            }
            _ => self.demodulate_psk(),
        }
    }

    fn demodulate_psk(&mut self) -> bool {
        // Taken a few symbols at a time, so many bytes' worth.
        let (step, symbols, bytes) = match self.mode.modulation {
            Modulation::Psk8 => (8, 8, 3),
            // (the original waits for 8 symbols here too)
            Modulation::Qam16 => (8, 2, 1),
            _ => (4, 4, 1),
        };
        let qam = self.mode.modulation == Modulation::Qam16;
        while self.left > 0 {
            let there = self.mixed.len() - self.used;
            if there < step * SHORT + 10 {
                return false;
            }
            if !self.referenced {
                if there < if qam { 9 * SHORT + 10 } else { 2 * step * SHORT + 10 } {
                    return false;
                }
                self.reference(qam);
            }
            for _ in 0..symbols {
                let x = &self.mixed[self.used..];
                let (re, im) =
                    if qam { self.carriers.windowed(x, &self.windows.hanning) } else { self.carriers.flat(x) };
                for c in 0..self.mode.carriers {
                    let size = power(re[c], im[c]).sqrt() as i32 as i16;
                    let phase = (-1000.0 * atan2(im[c], re[c])) as i32 as i16;
                    let turn = match phase as i32 - self.last[c] as i32 {
                        d @ ..-3142 => d + 6284,
                        d @ 3143.. => d - 6284,
                        d => d,
                    };
                    self.phases[c].push((turn as i16, size));
                    self.last[c] = phase;
                }
                self.used += SHORT;
            }
            self.left = self.left.saturating_sub(bytes);
        }
        true
    }

    /// The first symbol, which says each carrier's phase and size.
    fn reference(&mut self, qam: bool) {
        let x = &self.mixed[self.used..];
        let (re, im) = if qam {
            self.carriers.windowed(x, &self.windows.hanning)
        } else {
            self.carriers.hann(x, &self.windows.hann)
        };
        for c in 0..self.mode.carriers {
            self.last[c] = (-1000.0 * atan2(im[c], re[c])) as i32 as i16;
            let size = power(re[c], im[c]).sqrt() as i32 as i16;
            self.threshold[c] = (size as f64 * 0.75) as i16;
        }
        self.referenced = true;
        self.used += SHORT;
    }

    /// The frame out of its carriers' blocks, if they can all be put right.
    fn frame(&mut self) -> Option<Vec<u8>> {
        let (mut frame, exact) = (Vec::with_capacity(self.size.0 * self.mode.carriers), self.exact());
        for c in 0..self.mode.carriers {
            let symbols = &self.phases[c];
            let block = &mut self.blocks[c];
            match self.mode.modulation {
                Modulation::Fsk4 => {}
                Modulation::Psk4 => {
                    block.extend(
                        symbols.as_chunks::<4>().0.iter().map(|p| p.iter().fold(0, |b, p| b << 2 | quarter(p.0))),
                    );
                }
                Modulation::Psk8 => block.extend(symbols.as_chunks::<8>().0.iter().flat_map(|p| {
                    let three = p.iter().fold(0u32, |b, p| b << 3 | eighth(p.0) as u32);
                    [(three >> 16) as u8, (three >> 8) as u8, three as u8]
                })),
                Modulation::Qam16 => {
                    qam(symbols, self.threshold[c], block);
                    if correct(block, self.size, DATA, !exact).is_none() && !exact {
                        // The threshold came from the first symbol, in which every carrier has the same phase: together
                        // they are cut off at the top by the sender, and it is so low that the inner circle is taken for
                        // the outer (a quarter of the frames on ten carriers are lost for it at 30 dB). All of the
                        // symbols know better.
                        block.clear();
                        qam(symbols, between(symbols), block);
                    }
                }
            }
            block.truncate(block_len(self.size));
            frame.extend_from_slice(correct(block, self.size, DATA, !exact)?);
        }
        // (too short to be AX.25: the original drops it as well)
        (frame.len() >= crate::ax25::MIN_FRAME).then_some(frame)
    }
}

/// 16QAM's bytes. What is an outer point follows the signal's size.
fn qam(symbols: &[(i16, i16)], threshold: i16, block: &mut Vec<u8>) {
    let mut outer = threshold as i32;
    block.extend(symbols.as_chunks::<2>().0.iter().map(|p| {
        p.iter().fold(0, |b, &(turn, size)| {
            let inner = (size as i32) < outer;
            let weight = if inner { 150 } else { 75 };
            outer = (outer * 900 + size as i32 * weight) / 1000;
            b << 4 | eighth(turn) | (inner as u8) << 3
        })
    }));
}

/// A size halfway between the two circles.
fn between(symbols: &[(i16, i16)]) -> i16 {
    let sizes = || symbols.iter().map(|p| p.1 as i64);
    let (least, most) = (sizes().min().unwrap_or(0), sizes().max().unwrap_or(0));
    let mut middle = (least + most) / 2;
    for _ in 0..4 {
        let mean = |outer: bool| {
            let (sum, n) = sizes().filter(|&s| (s > middle) == outer).fold((0, 0), |(a, n), s| (a + s, n + 1));
            if n == 0 { middle } else { sum / n }
        };
        middle = (mean(true) + mean(false)) / 2;
    }
    middle as i16
}

/// A phase's turn in quarters, and in eighths; the angles in thousandths of a radian.
pub(super) fn quarter(turn: i16) -> u8 {
    match turn {
        -785..786 => 0,
        786..2356 => 1,
        2356.. | ..=-2356 => 2,
        _ => 3,
    }
}

pub(super) fn eighth(turn: i16) -> u8 {
    match turn {
        -392..393 => 0,
        393..1179 => 1,
        1179..1965 => 2,
        1965..2751 => 3,
        2751.. | ..-2751 => 4,
        -2751..-1965 => 5,
        -1965..=-1179 => 6,
        _ => 7,
    }
}

/// A block's data, once its CRC is right, with Reed-Solomon's help if need be.
///
/// `strictly`: the check bytes must be right too, or put right. A frame has no other check than this CRC, and its
/// polynomial (8810) has nearly all of its bits where 16QAM says which circle a point is on, the first thing to go wrong:
/// a wrong bit of data and three of those pass it. The original takes such a block, one frame in twenty at the limit.
fn correct(block: &mut [u8], (data, check): (usize, usize), kind: u8, strictly: bool) -> Option<&[u8]> {
    let right = |b: &[u8]| b[data + 1..data + 3] == crc(&b[..data + 1], kind) && b[0] as usize <= data;
    if block.len() != block_len((data, check)) {
        return None;
    }
    if strictly || !right(block) {
        rs::decode(block, check)?;
        if !right(block) {
            return None;
        }
    }
    if strictly {
        let mut again = [0; 64];
        rs::encode(&block[..data + 3], &mut again[..check]);
        if again[..check] != block[data + 3..] {
            return None;
        }
    }
    Some(&block[1..1 + block[0] as usize])
}

/// Every frame type ARDOP has, in the order the original looks through them. All are needed, so that none of them is
/// taken for a packet's.
const TYPES: [u8; 57] = [
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x18, 0x19, 0x0c, 0x0d, 0x0e, 0x0f, 0x10,
    0x11, 0x12, 0x13, 0x14, 0x15, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x26, 0x27, 0x24, 0x25,
    0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x2f, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, HEADER, DATA, 0x3d, 0x3e, 0x3f,
];

/// The frame type nearest to the tones heard: three symbols and a parity symbol, twice, the second time with the
/// session's number (none here) in it.
fn nearest_type(mags: &[[i32; 4]; 8]) -> Option<u8> {
    // How much of the sound isn't where it would be for this type, 0 to 1.
    let distance = |mags: &[[i32; 4]], kind: u8| {
        let sum = mags.iter().enumerate().fold(0f32, |d, (j, m)| {
            let all = m.iter().fold(0i32, |a, &m| a.wrapping_add(m));
            let tone = if j < 3 { kind >> (4 - 2 * j) & 3 } else { type_parity(kind) };
            d + (1.0 - m[3 - tone as usize] as f32 / if all == 0 { 1 } else { all } as f32)
        });
        sum / 4.0
    };
    let nearest = |half: usize, session: u8| {
        TYPES.iter().fold((5f32, 0), |best, &t| {
            let d = distance(&mags[half..half + 4], t ^ session);
            if d < best.0 { (d, t) } else { best }
        })
    };
    let ((d1, t1), (d2, t2)) = (nearest(0, 0), nearest(4, NO_SESSION));
    let near = |d: f32| (d as f64) < 0.3;
    // A data frame's type will do from one half alone, if that half's parity is right.
    let is_data = |t: u8| t == HEADER || ((0x10..=0x35).contains(&t) && !matches!(t, 0x16..=0x19));
    let parity = |half: usize| {
        let sym = |m: &[i32; 4]| 3 - (0..3).find(|&k| (0..4).all(|l| l == k || m[k] > m[l])).unwrap_or(3) as u8;
        let s: [u8; 4] = std::array::from_fn(|j| sym(&mags[half + j]));
        3 ^ s[0] ^ s[1] ^ s[2] == s[3]
    };
    if t1 == t2 && (near(d1) || near(d2)) || near(d1) && parity(0) && is_data(t1) {
        Some(t1)
    } else if near(d2) && parity(4) && is_data(t2) {
        Some(t2)
    } else {
        None
    }
}

impl Own for Receiver {
    fn block(&mut self, x: &[i16], out: &mut Vec<(Vec<u8>, String)>) {
        self.at += x.len() as u64;
        self.busy.feed(x);
        self.step(x, out);
    }

    fn busy(&self) -> bool {
        // From the frame type on it is certain.
        self.busy.loud || matches!(self.state, State::Header | State::Data)
    }
}

impl Receiver {
    fn step(&mut self, x: &[i16], out: &mut Vec<(Vec<u8>, String)>) {
        if self.state == State::Searching {
            self.raw.extend_from_slice(x);
            let raw = std::mem::take(&mut self.raw);
            let mut at = 0;
            while raw.len() - at >= 1200 {
                if self.find_leader(&raw[at..at + 1200]) {
                    at += 480;
                    self.state = State::Symbols;
                    self.leader_at = self.ms();
                    self.mixed.clear();
                    self.used = 0;
                    self.mix(&raw[at..]);
                    at = raw.len();
                    break;
                }
                at += LONG;
            }
            self.raw = raw;
            self.raw.drain(..at);
            if self.state == State::Searching {
                return;
            }
        } else {
            self.mix(x);
        }

        if self.state == State::Symbols && self.mixed.len() - self.used > LEADER_WINDOW {
            if !self.find_symbols() {
                self.state = State::Searching;
                return;
            }
            self.state = State::LeaderEnd;
        }
        if self.state == State::LeaderEnd {
            let ended = self.find_leader_end();
            self.shift();
            if ended {
                self.state = State::Type;
            } else if self.ms() - self.leader_at > LEADER_TIMEOUT {
                self.clear();
            }
        }
        if self.state == State::Type {
            if self.mixed.len() - self.used < 8 * LONG {
                return;
            }
            // (The original goes on to receive ARDOP's other frames, for as long as each lasts. Here the next leader is
            // looked for at once.)
            if self.frame_type() != Some(HEADER) {
                self.clear();
                return;
            }
            if !self.exact() {
                self.align();
            }
            self.shift();
            self.expect(State::Header, MODES[1], (HEADER_DATA, HEADER_RS));
        }
        if self.state == State::Header {
            if self.demodulate() {
                let about =
                    correct(&mut self.blocks[0], self.size, HEADER, false).and_then(|b| b.first_chunk::<2>()).copied();
                // (The original takes any of the 64 modes six bits can say, and reads its tables' surroundings.)
                let mode = about.and_then(|b| MODES.get((b[0] >> 2) as usize));
                match (about, mode) {
                    (Some(b), Some(&mode)) => {
                        let size = share((b[0] as usize & 3) << 8 | b[1] as usize, mode.carriers);
                        self.shift();
                        if block_len(size) > 255 {
                            self.clear();
                        } else {
                            // (from the next block on, as the original)
                            self.expect(State::Data, mode, size);
                        }
                    }
                    _ => self.clear(),
                }
                return;
            }
            self.shift();
        }
        if self.state == State::Data {
            if self.demodulate() {
                if let Some(frame) = self.frame() {
                    out.push((frame, "ARDOP".into()));
                }
                self.clear();
                // (it's known to be over)
                self.busy.end();
            } else {
                self.shift();
            }
        }
    }

    /// Mixes with 3000 Hz, and what the leader was off, so that the leader comes to 1500 Hz, the spectrum turned over;
    /// filters it and puts it behind the rest.
    fn mix(&mut self, x: &[i16]) {
        let step = (3000.0 + self.offset) * TAU / 12000.0;
        for &x in x {
            let y = (x as f32 * self.gain * cos(self.phase)).ceil() as i32 as i16;
            self.phase += step;
            if self.phase > TAU {
                self.phase -= TAU;
            }
            self.mixed.push(self.filter.run(y));
        }
    }
}

const R: f32 = 0.9995;

/// The filter behind the mixer: a comb and resonators at 200, 300 … 2800 Hz. It is never emptied.
struct Filter {
    n: usize,
    past: [i16; SHORT],
    rn: f32,
    r2: f32,
    coef: [f32; 27],
    z1: f32,
    z2: f32,
    y1: [f32; 27],
    y2: [f32; 27],
}

impl Filter {
    fn new() -> Filter {
        Filter {
            n: 0,
            past: [0; SHORT],
            rn: (R as f64).powi(SHORT as i32) as f32,
            r2: R * R,
            coef: std::array::from_fn(|i| 2.0 * R * cos(TAU * (i + 2) as f32 / SHORT as f32)),
            z1: 0.0,
            z2: 0.0,
            y1: [0.0; 27],
            y2: [0.0; 27],
        }
    }

    fn run(&mut self, x: i16) -> i16 {
        let past = std::mem::replace(&mut self.past[self.n], x);
        self.n = (self.n + 1) % SHORT;
        let z = x as f32 - self.rn * past as f32;
        let comb = z - self.z2 * self.r2;
        (self.z2, self.z1) = (self.z1, z);
        for ((y1, y2), c) in self.y1.iter_mut().zip(&mut self.y2).zip(&self.coef) {
            let y = comb + c * *y1 - self.r2 * *y2;
            (*y2, *y1) = (*y1, y);
        }
        let mut sum = 0f32;
        for (i, y) in self.y1.iter().enumerate() {
            match i {
                0 | 26 => sum += 0.389 * y,
                _ if i % 2 == 0 => sum += y,
                _ => sum -= y,
            }
        }
        #[allow(clippy::excessive_precision)]
        let y = sum * 0.00833333333;
        y as i32 as i16
    }
}

/// The leader's two tones out of 80 ms: three resonators 50 Hz apart about 1500 Hz. (Their sum is never set back to
/// nothing between samples, so what comes out is its integral; the original's, and its correlator is made for it.)
fn narrow(x: &[i16; LEADER_WINDOW]) -> [i16; LEADER_WINDOW] {
    let rn = (R as f64).powi(LONG as i32) as f32;
    let r2 = R * R;
    let coef: [f32; 3] = std::array::from_fn(|i| 2.0 * R * cos(TAU * (29 + i) as f32 / LONG as f32));
    let (mut z1, mut z2) = (0f32, 0f32);
    let (mut y1, mut y2) = ([0f32; 3], [0f32; 3]);
    let mut sum = 0f32;
    std::array::from_fn(|i| {
        let z = if i < LONG { x[i] as f32 } else { x[i] as f32 - rn * x[i - LONG] as f32 };
        let comb = z - z2 * r2;
        (z2, z1) = (z1, z);
        for j in 0..3 {
            let y = comb + coef[j] * y1[j] - r2 * y2[j];
            (y2[j], y1[j]) = (y1[j], y);
            if j == 1 {
                sum += y;
            } else {
                sum -= 0.39811 * y;
            }
        }
        (sum * 0.0041).ceil() as i32 as i16
    })
}

/// Whether the channel is in use: something stands out in the band about 1500 Hz.
///
/// The original has two such detectors. The one here in its receiver is given bins where it wants Hz and never finds
/// anything; the one of its window, which this follows, is not run without a waterfall.
struct Busy {
    x: Vec<i16>,
    since: usize,
    bins: Box<Bins<BUSY_BINS>>,
    /// The averages, and what they must exceed.
    narrow: f32,
    wide: f32,
    most: (f32, f32),
    loud: bool,
}

impl Busy {
    fn new(threshold: u16) -> Busy {
        // (With less than the usual 40, noise alone would be in use for ever, and nothing ever sent.)
        let t = (threshold.max(40) as f32 / 10.0).powi(4);
        Busy {
            x: Vec::with_capacity(BUSY_WINDOW),
            since: 0,
            bins: Box::new(Bins::new(BUSY_WINDOW, std::array::from_fn(|i| (BUSY_FIRST + i) as f32))),
            narrow: 0.0,
            wide: 0.0,
            most: (3.0 + 0.008 * t, 5.0 + 0.02 * t),
            loud: false,
        }
    }

    fn end(&mut self) {
        self.x.clear();
        (self.since, self.narrow, self.wide, self.loud) = (0, 0.0, 0.0, false);
    }

    fn feed(&mut self, x: &[i16]) {
        // Ten times a second.
        self.since += x.len();
        let over = (self.x.len() + x.len()).saturating_sub(BUSY_WINDOW).min(self.x.len());
        self.x.drain(..over);
        self.x.extend_from_slice(&x[x.len().saturating_sub(BUSY_WINDOW)..]);
        if self.x.len() < BUSY_WINDOW || self.since < 1200 {
            return;
        }
        self.since = 0;
        let (re, im) = self.bins.flat(&self.x);
        let mut mag: [f32; BUSY_BINS] = std::array::from_fn(|i| power(re[i], im[i]));
        mag.sort_unstable_by(f32::total_cmp);
        // The loudest few bins against all the others: 94 Hz of them, and two thirds of the band.
        let ratio = |n: usize| {
            let (rest, top) = mag.split_at(BUSY_BINS - n);
            let mean = |m: &[f32]| m.iter().sum::<f32>() / m.len() as f32;
            let r = mean(top) / mean(rest);
            if r.is_finite() { r } else { 0.0 }
        };
        // (No more than twice what it takes goes into the average: after a strong signal the original's stays up for
        // seconds.)
        self.narrow = 0.8 * self.narrow + 0.2 * ratio(8).min(2.0 * self.most.0);
        self.wide = 0.8 * self.wide + 0.2 * ratio(40).min(2.0 * self.most.1);
        self.loud = self.narrow > self.most.0 || self.wide > self.most.1;
    }
}

#[cfg(test)]
impl Receiver {
    /// How things stand after a block, as the original's harness gives them: its state's number, how much of the mixed
    /// samples has been used, those, the tuning and the mixer's phase; and with PSK data coming in, each carrier's
    /// symbols.
    pub(super) fn stage(&self, g: &mut crate::tests::Gen) {
        g.number(match self.state {
            State::Searching => 0,
            State::Symbols => 1,
            State::LeaderEnd => 2,
            State::Type => 3,
            State::Header | State::Data => 5,
        });
        if self.state == State::Searching {
            return;
        }
        g.number(self.used as u32);
        g.number(self.mixed.len() as u32);
        g.number(self.offset.to_bits());
        g.number(self.phase.to_bits());
        g.shorts(self.mixed.iter().copied());
        if self.state == State::Data && self.mode.modulation != Modulation::Fsk4 {
            g.number(self.phases[0].len() as u32);
            // (the original has room for 332 symbols, and writes what comes after over other things)
            let all = self.phases[..self.mode.carriers].iter().map(|p| &p[..p.len().min(332)]);
            g.shorts(all.flat_map(|p| p.iter().map(|p| p.0).chain(p.iter().map(|p| p.1))));
        }
    }
}
