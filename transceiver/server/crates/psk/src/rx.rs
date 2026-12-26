//! The receiver for one signal (built to WebAssembly for the browser, `crates/pskwasm`; tested here against
//! [`crate::Tx`] and in noise).
//!
//! - **Front end:** mixed to 0 Hz and decimated to 16 samples a symbol, then the symbol filter ([`dsp::symbol_filter`]).
//! - **Timing:** the signal's power dips where the phase changes, so it has a line at the symbol rate; its phase, over
//!   the last 24 symbols or so, says where the symbols' middles are.
//! - **Detection:** each symbol's phase against the last ones' (each turned by what was decided since, the older the
//!   less: nearly as good as a carrier recovered, and it follows a fading path). BPSK: turned round or not. QPSK: a
//!   Viterbi decoder over the code's 16 states, for each phase sense at once (Auto shows the one that fits).
//! - **Frequency (AFC):** locked, each symbol's phase error pulls it; not locked, the line that the signal squared
//!   (QPSK: to the fourth) has at twice (four times) its offset finds it up to 12 Hz (QPSK 4 Hz) away, and what was just heard is
//!   read again at the right frequency: nothing of the start is lost.
//! - **Squelch:** how well the phases keep to their places over the 32 symbols around each bit. A character is
//!   given only while that's good, and while there are reversals at all: a carrier, or noise, reads as nothing.

use crate::dsp::{C, Front, Ring, SPS, blur, dot, fft, symbol_filter};
use crate::text::Reader;
use crate::{Mode, step_of, unvaricode};
use std::collections::VecDeque;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sense {
    Auto,
    Normal,
    Reverse,
}

/// How much is let through: everything (noise too), what's readable, or only what's solid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Squelch {
    Open,
    Normal,
    Tight,
}

impl Squelch {
    /// The phases' quality that opens it, and that shuts it (QPSK's four are nearer each other: noise shows more, over
    /// twice as many symbols).
    fn gates(self, qpsk: bool) -> (f32, f32) {
        match (self, qpsk) {
            (Squelch::Open, _) => (-2.0, -3.0),
            (Squelch::Normal, false) => (0.52, 0.34),
            (Squelch::Normal, true) => (0.34, 0.18),
            (Squelch::Tight, false) => (0.72, 0.55),
            (Squelch::Tight, true) => (0.6, 0.4),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RxSettings {
    pub mode: Mode,
    /// The signal's middle, Hz in the audio.
    pub hz: f64,
    /// QPSK's phase sense.
    pub sense: Sense,
    pub afc: bool,
    pub squelch: Squelch,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A character, and how sure (0..1). `\x08` takes back the one before.
    Char(char, f64),
    /// Reading (QPSK: whether its phases go the other way round).
    Locked(bool),
    Unlocked,
}

/// What a signal idling (reversing all the time) shows of how cleanly it's sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Imd {
    /// The third-order products against the signal, dB.
    pub db: f64,
    /// They're lost in the noise: the signal is at least this clean.
    pub at_best: bool,
}

/// Symbols the quality is taken over, centred on the one it's for; QPSK's (its decoder holds bits back as long).
const WINDOW: usize = 32;
const WINDOW_QPSK: usize = 64;
/// The share of symbols that must change phase: text and idling do (a third and more), a carrier doesn't.
const MOVES: f32 = 0.12;
/// How much of the older symbols' phase is kept each symbol. (More gains nothing in plain noise and loses copy on a path
/// that fades fast; none costs a decibel and a half.)
const KEEP: f32 = 0.5;
const KEEP_QPSK: f32 = 0.6;
/// Samples kept for finding the frequency, and read again once found: 64 symbols.
const LOOK: usize = 64 * SPS;
/// The Viterbi decoder's depth, symbols.
const DEPTH: usize = 32;
/// Symbols kept.
const SYMS: usize = 80;

/// One symbol as decided: its step, how well it kept to its place, its bit's certainty.
#[derive(Clone, Copy, Default)]
struct Sym {
    fit: f32,
    power: f32,
    step: u8,
}

/// A bit stream's characters: Varicode put together.
#[derive(Clone, Default)]
struct Bits {
    code: u32,
    sure: f32,
    /// Zeros in a row, till two show where a character starts.
    zeros: u8,
}

impl Bits {
    /// The byte a bit completes, if any, and how sure.
    fn push(&mut self, bit: bool, sure: f32) -> Option<(u8, f32)> {
        if self.zeros < 2 {
            self.zeros = if bit { 0 } else { self.zeros + 1 };
            return None;
        }
        if self.code == 0 {
            if !bit {
                return None;
            }
            self.sure = 1.0;
        }
        self.sure = self.sure.min(sure);
        self.code = (self.code << 1 | bit as u32) & 0xffff;
        if self.code & 3 != 0 {
            return None;
        }
        let code = std::mem::take(&mut self.code) >> 2;
        unvaricode(code as u16).map(|b| (b, self.sure))
    }
}

/// QPSK31's decoder for one phase sense: 16 states (the last four bits), each path's bits kept.
#[derive(Clone)]
struct Viterbi {
    sense: u8,
    metric: [f32; 16],
    paths: [u64; 16],
    /// The steps each of the 32 five-bit runs sends.
    steps: [u8; 32],
    /// How well the best path has fitted lately, a symbol.
    score: f32,
    bits: Bits,
}

impl Viterbi {
    fn new(reverse: bool) -> Viterbi {
        let steps = std::array::from_fn(|i| {
            let s = step_of(i as u8);
            if reverse { (4 - s) & 3 } else { s }
        });
        Viterbi { sense: reverse as u8, metric: [0.0; 16], paths: [0; 16], steps, score: 0.0, bits: Bits::default() }
    }

    /// A symbol's phase step in; the bit from [`DEPTH`] symbols ago out.
    fn push(&mut self, z: C) -> bool {
        let fit: [f32; 4] = std::array::from_fn(|s| z.quarters(4 - s as u8).re);
        let mut metric = [0f32; 16];
        let mut paths = [0u64; 16];
        for (s, (m, p)) in metric.iter_mut().zip(&mut paths).enumerate() {
            let (a, b) = (s >> 1, s >> 1 | 8);
            let bit = s & 1;
            let ma = self.metric[a] + fit[self.steps[a << 1 | bit] as usize];
            let mb = self.metric[b] + fit[self.steps[b << 1 | bit] as usize];
            let (from, best) = if ma >= mb { (a, ma) } else { (b, mb) };
            *m = best;
            *p = self.paths[from] << 1 | bit as u64;
        }
        let best = (0..16).max_by(|&a, &b| metric[a].total_cmp(&metric[b])).unwrap_or(0);
        let top = metric[best];
        self.score += (top - self.score) / 24.0;
        self.metric = metric.map(|m| m - top);
        self.paths = paths;
        (paths[best] >> DEPTH) & 1 == 1
    }
}

#[derive(Clone)]
pub struct Rx {
    set: RxSettings,
    front: Front,
    taps: Vec<f32>,
    /// How much of a symbol's neighbours its filter lets by, in power.
    blur: f32,
    line: Ring<C>,
    /// Decimated samples so far (since the last fresh start), and how many are in `line`.
    n: u64,
    filled: usize,
    prev: C,
    /// The line at the symbol rate, and the power.
    beat: C,
    power: f32,
    next: f64,
    reference: C,
    /// The symbol before, and how well the steps between symbols keep to two phases, and to four.
    before: C,
    two: f32,
    four: f32,
    /// Symbols it has been plainly four, without a break.
    fours: u32,
    symbols: u64,
    syms: Ring<Sym>,
    /// Bits awaiting their quality: BPSK's.
    held: VecDeque<(bool, f32)>,
    bits: Bits,
    trellis: [Viterbi; 2],
    reverse: bool,
    open: bool,
    quality: f32,
    level: f32,
    noise: f32,
    moves: f32,
    /// Reversals in a row, and the IMD last measured over some.
    idle: usize,
    imd: Option<Imd>,
    reader: Reader,
    quiet: usize,
    /// Decimated samples in all, and how many when a character was last given: what's read again isn't given twice.
    clock: u64,
    given: u64,
    out: Vec<Event>,
}

impl Rx {
    /// A receiver for mono audio at `rate` (a whole number of times 500 Hz; PSK63: 1000).
    pub fn new(set: RxSettings, rate: u32) -> Rx {
        let taps = symbol_filter();
        Rx {
            front: Front::new(rate, set.mode.baud(), set.hz),
            blur: blur(&taps),
            taps,
            line: Ring::new(LOOK),
            n: 0,
            filled: 0,
            prev: C::default(),
            beat: C::default(),
            power: 0.0,
            next: SPS as f64,
            reference: C::default(),
            before: C::default(),
            two: 0.0,
            four: 0.0,
            fours: 0,
            symbols: 0,
            syms: Ring::new(SYMS),
            held: VecDeque::new(),
            bits: Bits::default(),
            trellis: [Viterbi::new(false), Viterbi::new(true)],
            reverse: set.sense == Sense::Reverse,
            open: false,
            quality: 0.0,
            level: 0.0,
            noise: 0.0,
            moves: 0.0,
            idle: 0,
            imd: None,
            reader: Reader::default(),
            quiet: 0,
            clock: 0,
            given: 0,
            out: Vec::new(),
            set,
        }
    }

    pub fn settings(&self) -> &RxSettings {
        &self.set
    }

    /// New settings but for the mode (another takes a new receiver); a frequency more than 1 Hz from the last set
    /// starts it afresh there.
    pub fn set(&mut self, set: RxSettings) {
        if (set.hz - self.set.hz).abs() > 1.0 {
            self.front.set_hz(set.hz);
            self.filled = 0;
            self.fresh();
        }
        self.settle(set);
    }

    /// New settings taken as they are, reading on from where it is.
    pub fn settle(&mut self, set: RxSettings) {
        if set.sense != Sense::Auto {
            self.reverse = set.sense == Sense::Reverse;
        }
        self.set = RxSettings { mode: self.set.mode, ..set };
    }

    /// Everything learnt of the signal forgotten.
    fn fresh(&mut self) {
        self.shut();
        self.n = 0;
        self.prev = C::default();
        self.beat = C::default();
        self.power = 0.0;
        self.next = SPS as f64;
        self.reference = C::default();
        self.before = C::default();
        (self.two, self.four, self.fours) = (0.0, 0.0, 0);
        self.symbols = 0;
        self.syms = Ring::new(SYMS);
        self.held.clear();
        self.bits = Bits::default();
        self.trellis = [Viterbi::new(false), Viterbi::new(true)];
        (self.quality, self.level, self.noise, self.moves) = (0.0, 0.0, 0.0, 0.0);
        self.idle = 0;
    }

    fn shut(&mut self) {
        if std::mem::take(&mut self.open) {
            self.flush();
            self.out.push(Event::Unlocked);
            self.imd = None;
        }
    }

    fn flush(&mut self) {
        let mut chars = Vec::new();
        self.reader.flush(&mut chars);
        self.out.extend(chars.into_iter().map(|(c, q)| Event::Char(c, q as f64)));
    }

    /// 0 nothing, 1 a steady signal with nothing to read (a carrier, or the end of an over), 2 reading.
    pub fn state(&self) -> u32 {
        let solid = self.quality > Squelch::Normal.gates(self.set.mode.qpsk()).0;
        if self.open && (solid && self.moves >= MOVES || self.set.squelch != Squelch::Open) {
            2
        } else if solid && self.moves < MOVES {
            1
        } else {
            0
        }
    }

    /// The signal's middle as tuned now, Hz.
    pub fn hz(&self) -> f64 {
        self.front.hz()
    }

    /// How well the phases keep to their places, 0..1.
    pub fn quality(&self) -> f64 {
        self.quality.clamp(0.0, 1.0) as f64
    }

    pub fn reverse(&self) -> bool {
        self.reverse
    }

    /// The signal's power as it's sent now against the noise in 2.5 kHz, dB.
    pub fn snr_db(&self) -> f64 {
        // (what each symbol's neighbours leave in QPSK's looks like noise, and isn't)
        let noise = (self.noise - if self.set.mode.qpsk() { self.blur * self.level } else { 0.0 }).max(0.0);
        let peak = (self.level - noise).max(self.level * 0.01) as f64;
        // (each reversal halves the power across its symbol)
        let mean = peak * (1.0 - 0.5 * self.moves as f64);
        let gather: f32 = self.taps.iter().map(|t| t * t).sum();
        let hz = SPS as f64 * self.set.mode.baud();
        let noise = (noise / gather) as f64 * 2500.0 / hz;
        if noise > 0.0 { (10.0 * (mean / noise).log10()).clamp(-30.0, 60.0) } else { -30.0 }
    }

    /// How cleanly it's sent, last measured while it idled (none yet this over: None).
    pub fn imd(&self) -> Option<Imd> {
        self.imd
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.out)
    }

    pub fn process(&mut self, x: &[f32]) {
        for &x in x {
            let Some(v) = self.front.push(if x.is_finite() { x } else { 0.0 }) else { continue };
            self.line.push(v);
            self.filled = (self.filled + 1).min(LOOK);
            self.clock += 1;
            self.sample_at(0);
            if self.set.afc && !(self.open && self.quality > 0.5) && self.n.is_multiple_of(16 * SPS as u64) {
                self.acquire();
            }
        }
    }

    /// The newest sample of `line` (or, reading again, the one `back` before it).
    fn sample_at(&mut self, back: usize) {
        let all = self.line.all();
        let end = all.len() - back;
        if end < self.taps.len() {
            return;
        }
        let y = dot(&self.taps, &all[end - self.taps.len()..end]);
        let p = y.norm();
        let slow = 1.0 / (24.0 * SPS as f32);
        let a = slow.max(1.0 / (self.n + 1) as f32);
        let turn = C::turn(-2.0 * PI * (self.n % SPS as u64) as f64 / SPS as f64);
        self.beat = self.beat * (1.0 - a) + turn * (p * a);
        self.power += (p - self.power) * a;
        if self.n as f64 >= self.next {
            let f = (self.n as f64 - self.next) as f32;
            let at = y * (1.0 - f) + self.prev * f;
            self.symbol(at, self.clock - back as u64);
            let middle = -self.beat.arg() as f64 / (2.0 * PI) * SPS as f64;
            let half = SPS as f64 / 2.0;
            let off = (middle - self.next + half).rem_euclid(SPS as f64) - half;
            self.next += SPS as f64 + if self.open { 0.15 * off.clamp(-2.0, 2.0) } else { 0.5 * off };
        }
        self.prev = y;
        self.n += 1;
    }

    fn symbol(&mut self, y: C, clock: u64) {
        self.symbols += 1;
        let qpsk = self.set.mode.qpsk();
        let d = (y * self.before.conj()).arg();
        self.before = y;
        self.two += ((2.0 * d).cos() - self.two) / 32.0;
        self.four += ((4.0 * d).cos() - self.four) / 32.0;
        self.fours = if self.four > 0.45 && self.two < 0.4 { self.fours + 1 } else { 0 };
        let size = self.reference.norm().sqrt();
        let z = if size > 0.0 { y * self.reference.conj() * (1.0 / size) } else { C::default() };
        let step = if qpsk && z.im.abs() > z.re.abs() {
            if z.im > 0.0 { 1 } else { 3 }
        } else if z.re < 0.0 {
            2
        } else {
            0
        };
        let on = z.quarters(4 - step);
        let error = on.arg();
        // (off its frequency, with nothing to pull it on, the older symbols' phase would only mislead)
        let keep = if !self.set.afc {
            0.0
        } else if qpsk {
            KEEP_QPSK
        } else {
            KEEP
        };
        self.reference = y + self.reference.quarters(step) * keep;
        // The level (the noise in it too) and the noise: across the phase decided, half of it, and the reference's own.
        let a = (1.0f32 / 40.0).max(1.0 / self.symbols as f32);
        self.level += (y.norm() - self.level) * a;
        let own = (1.0 - keep) / (1.0 + keep);
        self.noise += (2.0 * on.im * on.im / (1.0 + own) - self.noise) * a;
        let fit = if z.norm() > 0.0 { (error * if qpsk { 4.0 } else { 2.0 }).cos() } else { 0.0 };
        self.syms.push(Sym { fit, power: y.norm(), step });
        self.idle = if step == 2 { self.idle + 1 } else { 0 };
        if self.set.afc && self.quality > 0.3 {
            // (a big error is as likely the noise's: it counts by how far along the phase the symbol reached)
            let pull = error * (on.re / self.level.sqrt().max(1e-12)).clamp(0.0, 1.0);
            let gain = if qpsk { 0.02 } else { 0.03 };
            let hz = self.front.hz() + gain * pull as f64 * self.set.mode.baud() / (2.0 * PI);
            let far = self.reach() * 2.0;
            self.front.set_hz(hz.clamp(self.set.hz - far, self.set.hz + far));
        }
        if self.idle >= 32 && self.idle.is_multiple_of(8) {
            self.measure_imd();
        }
        // This symbol's bit (BPSK's now, QPSK's from its decoder), and the quality around the symbol it's from.
        let back = if qpsk { DEPTH } else { WINDOW / 2 };
        let window = if qpsk { WINDOW_QPSK } else { WINDOW };
        let share = |w: &[Sym]| {
            let n = w.len() as f32;
            (w.iter().map(|s| s.fit).sum::<f32>() / n, w.iter().filter(|s| s.step != 0).count() as f32 / n)
        };
        let s = self.syms.all();
        let end = SYMS - back + window / 2;
        let (quality, moves) = share(&s[end - window..end]);
        // (it opens at the first symbol that's the signal's own: from it on, and it, they're good)
        let from = SYMS - 1 - back;
        let ahead = share(&s[from..from + 16]).0;
        let clean = s[from - 1..=from].iter().all(|s| s.fit > 0.0 && s.power > 0.15 * self.level)
            && !self.keyed(&s[end - WINDOW.min(window)..end])
            || self.set.squelch == Squelch::Open;
        self.quality = share(&s[SYMS - WINDOW / 2..]).0;
        self.moves = share(&s[SYMS - WINDOW..]).1;
        let (opens, shuts) = self.set.squelch.gates(qpsk);
        let moving = moves >= MOVES || self.set.squelch == Squelch::Open;
        let had = self.symbols >= (back + window / 2) as u64 || self.set.squelch == Squelch::Open;
        if !self.open && quality > opens && ahead > opens && clean && moving && had {
            self.open = true;
            self.bits = Bits::default();
            for t in &mut self.trellis {
                t.bits = Bits::default();
            }
            self.out.push(Event::Locked(self.reverse));
        } else if self.open && (quality < shuts || !moving) {
            self.shut();
        }
        let mut read = None;
        if qpsk {
            let unit = z * (1.0 / self.level.sqrt().max(1e-12));
            // (a noise burst counts no more than a good symbol)
            let big = unit.norm().sqrt();
            let unit = if big > 1.5 { unit * (1.5 / big) } else { unit };
            let sure = (quality.clamp(0.0, 1.0) * 1.3).min(1.0);
            for t in &mut self.trellis {
                let bit = t.push(unit);
                let r = if self.open { t.bits.push(bit, sure) } else { None };
                if t.sense == self.reverse as u8 {
                    read = r;
                }
            }
            if self.set.sense == Sense::Auto {
                let d = self.trellis[1].score - self.trellis[0].score;
                if (d > 0.08 && !self.reverse) || (d < -0.08 && self.reverse) {
                    self.reverse = !self.reverse;
                    if self.open {
                        self.out.push(Event::Locked(self.reverse));
                    }
                }
            }
        } else {
            // (how sure: the odds of this side of the boundary against the other, from the level and the noise)
            let good = (self.level - self.noise).max(0.0).sqrt();
            let odds = 4.0 * on.re.max(0.0) * good / self.noise.max(1e-20);
            self.held.push_back((step == 0, 1.0 / (1.0 + (-odds).exp())));
            if self.held.len() > back
                && let Some((bit, sure)) = self.held.pop_front()
                && self.open
            {
                read = self.bits.push(bit, (2.0 * sure - 1.0).max(0.0));
            }
        }
        let mut chars = Vec::new();
        if let Some((b, q)) = read {
            self.quiet = 0;
            if self.open && clock > self.given {
                self.given = clock;
                self.reader.push(b, q, &mut chars);
            }
        } else {
            self.quiet += 1;
            if self.quiet == 24 && self.open {
                self.reader.flush(&mut chars);
            }
        }
        self.out.extend(chars.into_iter().map(|(c, q)| Event::Char(c, q as f64)));
    }

    /// The mode it's really in, if not this one: BPSK31's receiver on phases that are plainly four, or QPSK31's on text
    /// with only two. (Both are the same while they idle.)
    pub fn really(&self) -> Option<Mode> {
        match self.set.mode {
            // (for a while: as a signal stops, the noise may look like it for a moment)
            Mode::Psk31 if self.fours >= 32 => Some(Mode::Qpsk31),
            Mode::Qpsk31 if self.two > 0.6 => {
                let s = &self.syms.all()[SYMS - 64..];
                let quarters = s.iter().filter(|s| s.step & 1 == 1).count();
                let changes = s.windows(2).filter(|w| w[0].step != w[1].step).count();
                (self.symbols >= 64 && quarters <= 3 && changes >= 16).then_some(Mode::Psk31)
            }
            _ => None,
        }
    }

    /// Whether symbols come and go, more than the noise makes them: a CW station's, not PSK's (all of one size).
    fn keyed(&self, s: &[Sym]) -> bool {
        let n = s.len() as f32;
        let mean = s.iter().map(|s| s.power).sum::<f32>() / n;
        let square = s.iter().map(|s| s.power * s.power).sum::<f32>() / n;
        let noise = (self.noise / self.level.max(1e-20)).clamp(0.0, 1.0);
        square > mean * mean * (1.4 + 2.0 * noise - noise * noise)
    }

    /// How far from where it's set the frequency is looked for, Hz.
    fn reach(&self) -> f64 {
        self.set.mode.baud() * if self.set.mode.qpsk() { 0.13 } else { 0.38 }
    }

    /// Not reading: the frequency looked for in the last 64 symbols and, if it's elsewhere, those read again there.
    fn acquire(&mut self) {
        if self.filled < LOOK / 2 {
            return;
        }
        let x = &self.line.all()[LOOK - self.filled..];
        let Some(found) = carrier(x, self.set.mode.qpsk(), self.reach() / self.set.mode.baud(), true) else { return };
        // (a signal's line has a weaker one half a symbol rate either side of it, its keying's: having strayed that way in
        // the noise, only that one is within reach, and read there every bit is the other way round)
        let off = found.offset * self.set.mode.baud();
        let hz = self.front.hz() + off;
        let least = if self.set.mode.qpsk() { 0.3 } else { 0.6 };
        if off.abs() < least || (hz - self.set.hz).abs() > self.reach() * 1.5 {
            return;
        }
        // The samples kept, turned to the new frequency (the newest where the mixer goes on from).
        let turned: Vec<C> = {
            let all = self.line.all();
            let step = found.offset / SPS as f64;
            all.iter().enumerate().map(|(i, &v)| v * C::turn(2.0 * PI * step * (LOOK - 1 - i) as f64)).collect()
        };
        for v in turned {
            self.line.push(v);
        }
        self.front.set_hz(hz);
        self.fresh();
        // (the timing from all of them at once, then each symbol)
        let from = self.filled.min(LOOK - self.taps.len());
        for back in (0..from).rev() {
            self.sample_at(back);
        }
    }

    /// The products of an idling signal's two tones beside them: three times as far out, against the noise between.
    fn measure_imd(&mut self) {
        // (the symbol just decided is three back from the newest samples)
        let x = &self.line.all()[LOOK - 35 * SPS..LOOK - 3 * SPS];
        let n = x.len() as f64;
        let at = |halves: f64| -> f64 {
            let w = 2.0 * PI * halves / 2.0 / SPS as f64;
            let s = x.iter().enumerate().fold(C::default(), |s, (i, &v)| {
                let hann = 0.5 - 0.5 * (2.0 * PI * (i as f64 + 0.5) / n).cos();
                s + v * C::turn(-w * i as f64) * hann as f32
            });
            s.norm() as f64
        };
        let tones = at(1.0) + at(-1.0);
        let third = at(3.0) + at(-3.0);
        let noise = (at(2.0) + at(-2.0) + at(2.5) + at(-2.5)) / 2.0;
        if tones <= 0.0 || tones < 20.0 * noise {
            return;
        }
        let at_best = third < 3.0 * noise;
        let p = if at_best { third.max(noise) } else { third - noise };
        let db = 10.0 * (p / tones).max(1e-6).log10();
        // (averaged over the idling: each look is a third of it)
        let imd = match self.imd {
            Some(was) if self.idle > 32 && was.at_best == at_best => was.db + 0.3 * (db - was.db),
            _ => db,
        };
        self.imd = Some(Imd { db: imd, at_best });
    }
}

/// A filter one symbol long, for looking at a signal whose timing isn't known.
pub(crate) fn smoothing() -> Vec<f32> {
    let n = (SPS + 1) as f64;
    (0..SPS + 1).map(|i| ((1.0 - (2.0 * PI * (i as f64 + 0.5) / n).cos()) / SPS as f64) as f32).collect()
}

/// A carrier found under a signal's keying.
#[derive(Clone, Copy, Debug)]
pub struct Carrier {
    /// Its offset, in symbol rates.
    pub offset: f64,
    /// How far its line stands over the noise's.
    pub strength: f64,
}

/// How strong a line BPSK's square has at twice `offset` (in symbol rates), heard with that in the middle of a filter half
/// a symbol long.
fn line_at(x: &[C], offset: f64) -> f64 {
    const LEN: usize = SPS / 2 + 1;
    let hann: [f32; LEN] = std::array::from_fn(|i| (1.0 - (2.0 * PI * (i as f64 + 0.5) / LEN as f64).cos()) as f32);
    let step = -2.0 * PI * offset / SPS as f64;
    let mixed: Vec<C> = x.iter().enumerate().map(|(i, &v)| v * C::turn(step * i as f64)).collect();
    let sum = mixed.windows(LEN).fold(C::default(), |s, w| {
        let y = dot(&hann, w);
        s + y * y
    });
    sum.norm() as f64
}

/// The carrier under PSK, by the line its square (QPSK: its fourth power) has, within `reach` symbol rates of 0;
/// None: nothing certain. `x`: 16 samples a symbol, at most 1024 of them. `beyond`: a line that is only the keying's of a
/// stronger one out of reach gives that one.
pub fn carrier(x: &[C], qpsk: bool, reach: f64, beyond: bool) -> Option<Carrier> {
    const N: usize = 4096;
    let smooth = smoothing();
    let mut p = vec![C::default(); N];
    let mut total = 0f64;
    for (v, w) in p.iter_mut().zip(x.windows(smooth.len())) {
        let y = dot(&smooth, w);
        let s = y * y;
        *v = if qpsk { s * s } else { s };
        total += v.norm() as f64;
    }
    if total <= 0.0 {
        return None;
    }
    fft(&mut p);
    let times = if qpsk { 4.0 } else { 2.0 };
    let per = SPS as f64 / N as f64;
    let span = (times * reach / per).round() as i32;
    let at = |k: i32| p[k.rem_euclid(N as i32) as usize].norm() as f64;
    let near = (-span..=span).max_by(|&a, &b| at(a).total_cmp(&at(b)))?;
    let keying = (1.0 / per).round() as i32;
    let best = if !beyond {
        near
    } else if qpsk {
        [near, near - keying, near + keying]
            .into_iter()
            .max_by(|&a, &b| (at(a) * if a == near { 1.5 } else { 1.0 }).total_cmp(&at(b)))?
    } else {
        // (each as if tuned there: the filter takes from a line off its middle, and idling, the keying's then looks as
        // strong as the carrier's own)
        let seen = [near, near - keying, near + keying].map(|k| (k, line_at(x, k as f64 * per / times)));
        seen.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?.0
    };
    // (between the bins, by the peak's neighbours)
    let (a, b, c) = (at(best - 1).sqrt(), at(best).sqrt(), at(best + 1).sqrt());
    let fine = if a + c < 2.0 * b { 0.5 * (a - c) / (a - 2.0 * b + c) } else { 0.0 };
    let strength = at(best) / total;
    (strength > if qpsk { 90.0 } else { 60.0 })
        .then(|| Carrier { offset: (best as f64 + fine) * per / times, strength })
}
