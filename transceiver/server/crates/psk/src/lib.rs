//! PSK31 as amateurs send it, with PSK63 (the same, twice as fast) and QPSK31 (four phases, a convolutional code).
//!
//! Text goes as Varicode: short codes for the common letters, never two zeros together, two zeros between characters.
//! BPSK: a zero reverses the carrier's phase, a one leaves it; so with nothing to send (zeros) it reverses all the
//! time, which is what keeps the receivers in step. QPSK31: each bit goes through a rate ½ code of constraint length 5
//! (polynomials 10111 and 11001), its two outputs choosing one of four phase steps ([`step_of`]); a phase that steps
//! the other way round is another sideband's (`reverse`).
//!
//! The amplitude is shaped: between two symbols the old phase fades out and the new one in, each a half cosine, so a
//! reversal passes through zero and the signal stays within its few tens of hertz. It must go out linearly: anything
//! that flattens its peaks brings back the splatter.
//!
//! Text is fed as it's typed ([`Tx::push`]); [`Tx::end`] finishes what's queued, then a tail of steady carrier (ones),
//! which shuts the receivers' squelch. A transmission that has idled for [`IDLE_LIMIT_S`] ends itself.

pub mod band;
pub mod dsp;
pub mod rx;
pub mod text;

use std::collections::VecDeque;
use std::f64::consts::PI;

/// Varicode for ASCII, as published for PSK31. (The codes over 127 follow on: see [`varicode`].)
const ASCII: [u16; 128] = [
    0x2AB, 0x2DB, 0x2ED, 0x377, 0x2EB, 0x35F, 0x2EF, 0x2FD, 0x2FF, 0x0EF, 0x01D, 0x36F, 0x2DD, 0x01F, 0x375, 0x3AB,
    0x2F7, 0x2F5, 0x3AD, 0x3AF, 0x35B, 0x36B, 0x36D, 0x357, 0x37B, 0x37D, 0x3B7, 0x355, 0x35D, 0x3BB, 0x2FB, 0x37F,
    0x001, 0x1FF, 0x15F, 0x1F5, 0x1DB, 0x2D5, 0x2BB, 0x17F, 0x0FB, 0x0F7, 0x16F, 0x1DF, 0x075, 0x035, 0x057, 0x1AF,
    0x0B7, 0x0BD, 0x0ED, 0x0FF, 0x177, 0x15B, 0x16B, 0x1AD, 0x1AB, 0x1B7, 0x0F5, 0x1BD, 0x1ED, 0x055, 0x1D7, 0x2AF,
    0x2BD, 0x07D, 0x0EB, 0x0AD, 0x0B5, 0x077, 0x0DB, 0x0FD, 0x155, 0x07F, 0x1FD, 0x17D, 0x0D7, 0x0BB, 0x0DD, 0x0AB,
    0x0D5, 0x1DD, 0x0AF, 0x06F, 0x06D, 0x157, 0x1B5, 0x15D, 0x175, 0x17B, 0x2AD, 0x1F7, 0x1EF, 0x1FB, 0x2BF, 0x16D,
    0x2DF, 0x00B, 0x05F, 0x02F, 0x02D, 0x003, 0x03D, 0x05B, 0x02B, 0x00D, 0x1EB, 0x0BF, 0x01B, 0x03B, 0x00F, 0x007,
    0x03F, 0x1BF, 0x015, 0x017, 0x005, 0x037, 0x07B, 0x06B, 0x0DF, 0x05D, 0x1D5, 0x2B7, 0x1BB, 0x2B5, 0x2D7, 0x3B5,
];

/// No two zeros together (and a one at each end): a code Varicode can use.
const fn usable(code: u16) -> bool {
    if code & 1 == 0 {
        return false;
    }
    let top = 16 - code.leading_zeros();
    let mut i = 0;
    while i + 1 < top {
        if (code >> i) & 3 == 0 {
            return false;
        }
        i += 1;
    }
    true
}

/// The whole table: ASCII's, then for 128–255 the next codes Varicode can use, in order (the alphabet's 8-bit
/// extension, as every program has it).
const TABLE: [u16; 256] = {
    let mut t = [0u16; 256];
    let mut i = 0;
    while i < 128 {
        t[i] = ASCII[i];
        i += 1;
    }
    let mut code = 0x3BC;
    while i < 256 {
        while !usable(code) {
            code += 1;
        }
        t[i] = code;
        code += 1;
        i += 1;
    }
    t
};

/// A byte's Varicode, its first bit the highest one set.
pub fn varicode(byte: u8) -> u16 {
    TABLE[byte as usize]
}

/// The byte a code is, if it's one of Varicode's.
pub fn unvaricode(code: u16) -> Option<u8> {
    TABLE.iter().position(|&c| c == code).map(|i| i as u8)
}

/// QPSK31's code: from the last five bits (the newest the lowest), the phase step in quarter turns, 0–3
/// (1 forward: the frequency rises; 3 back).
pub fn step_of(bits: u8) -> u8 {
    // (each polynomial's parity; the pair says the step: a run of zeros reverses, a run of ones is steady carrier)
    let a = (bits & 0x17).count_ones() & 1;
    let b = (bits & 0x19).count_ones() & 1;
    match (a, b) {
        (0, 0) => 2,
        (0, 1) => 0,
        (1, 0) => 3,
        _ => 1,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Psk31,
    Psk63,
    Qpsk31,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Psk31, Mode::Psk63, Mode::Qpsk31];

    pub fn by_id(id: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.id() == id)
    }

    pub fn id(self) -> &'static str {
        match self {
            Mode::Psk31 => "psk31",
            Mode::Psk63 => "psk63",
            Mode::Qpsk31 => "qpsk31",
        }
    }

    /// Its name, as it's logged (ADIF's submodes of PSK).
    pub fn name(self) -> &'static str {
        match self {
            Mode::Psk31 => "PSK31",
            Mode::Psk63 => "PSK63",
            Mode::Qpsk31 => "QPSK31",
        }
    }

    pub fn baud(self) -> f64 {
        if self == Mode::Psk63 { 62.5 } else { 31.25 }
    }

    pub fn qpsk(self) -> bool {
        self == Mode::Qpsk31
    }
}

/// How it's sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub mode: Mode,
    /// QPSK31: the phase steps the other way round, for a station on the other sideband. (BPSK is the same on both.)
    pub reverse: bool,
}

impl Settings {
    /// From the encoder's options (`mode`: psk31, psk63 or qpsk31; `reverse`), each optional; an unknown key or value
    /// is an error.
    pub fn from_options<'a>(opts: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Settings, String> {
        let mut s = Settings { mode: Mode::Psk31, reverse: false };
        for (k, v) in opts {
            match k {
                "mode" => {
                    s.mode = Mode::by_id(v).ok_or_else(|| format!("no PSK mode {v:?} (psk31, psk63 or qpsk31)"))?;
                }
                "reverse" => s.reverse = matches!(v, "1" | "true"),
                _ => return Err(format!("PSK takes no option {k:?}")),
            }
        }
        Ok(s)
    }
}

/// A transmission with nothing typed for this long ends.
pub const IDLE_LIMIT_S: f64 = 30.0;
/// Reversals before the text, seconds: the receivers tune, find the timing and open.
pub const LEAD_S: f64 = 1.024;
/// Steady carrier after it, seconds. QPSK's is longer: the other end's decoder holds the last characters back until it
/// has heard this much more.
pub const TAIL_S: f64 = 1.024;
pub const TAIL_QPSK_S: f64 = 2.048;

/// The streamed transmitter.
pub struct Tx {
    s: Settings,
    rate: f64,
    hz: f64,
    symbol_samples: f64,
    queue: VecDeque<char>,
    /// Varicode bits to send.
    bits: VecDeque<bool>,
    /// QPSK's last bits (the newest the lowest).
    shift: u8,
    lead: u32,
    tail: u32,
    ended: bool,
    finished: bool,
    /// Samples made; the symbol being faded out of and into (I, Q), and when it's reached.
    n: u64,
    phase: f64,
    from: (f64, f64),
    to: (f64, f64),
    symbols: u64,
    last: bool,
    accepted: u32,
    ends: VecDeque<(f64, u32)>,
    done_chars: u32,
    lag: u64,
    idle_s: f64,
}

impl Tx {
    /// A transmitter centred on `hz` in the audio, at `rate` samples a second.
    pub fn new(s: Settings, hz: f64, rate: u32) -> Tx {
        let baud = s.mode.baud();
        Tx {
            s,
            rate: rate as f64,
            hz,
            symbol_samples: rate as f64 / baud,
            queue: VecDeque::new(),
            bits: VecDeque::new(),
            shift: 0,
            lead: (LEAD_S * baud).round() as u32,
            tail: (if s.mode.qpsk() { TAIL_QPSK_S } else { TAIL_S } * baud).round() as u32,
            ended: false,
            finished: false,
            n: 0,
            phase: 0.0,
            from: (0.0, 0.0),
            to: (1.0, 0.0),
            symbols: 1,
            last: false,
            accepted: 0,
            ends: VecDeque::new(),
            done_chars: 0,
            lag: 0,
            idle_s: 0.0,
        }
    }

    /// More text; what of it will go out (as [`text::sendable`]), the rest dropped. Nothing after [`Tx::end`].
    pub fn push(&mut self, text: &str) -> String {
        if self.ended {
            return String::new();
        }
        let s = text::sendable(text);
        self.queue.extend(s.chars());
        s
    }

    /// Finish: what's queued goes, then the tail, then the stream ends.
    pub fn end(&mut self) {
        self.ended = true;
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// The delay from a sample made here to its being on the air: the echo counts what's gone out.
    pub fn set_lag(&mut self, samples: u64) {
        self.lag = samples;
    }

    /// Characters taken so far, and those on the air already.
    pub fn accepted(&self) -> u32 {
        self.accepted
    }

    pub fn sent(&self) -> u32 {
        self.done_chars
    }

    /// The next character's bits queued (a line end as CR LF); false: nothing to send.
    fn next_char(&mut self) -> bool {
        let Some(c) = self.queue.pop_front() else { return false };
        self.accepted += 1;
        let mut byte = |b: u8| {
            let code = varicode(b);
            for i in (0..16 - code.leading_zeros()).rev() {
                self.bits.push_back((code >> i) & 1 == 1);
            }
            self.bits.extend([false, false]);
        };
        if c == '\n' {
            byte(b'\r');
            byte(b'\n');
        } else if let Some(b) = text::byte_of(c) {
            byte(b);
        }
        let end = (self.symbols as f64 + self.bits.len() as f64) * self.symbol_samples;
        self.ends.push_back((end, self.accepted));
        true
    }

    /// The next bit to send; None: the stream is over.
    fn next_bit(&mut self) -> Option<bool> {
        if self.lead > 0 {
            self.lead -= 1;
            return Some(false);
        }
        if self.bits.is_empty() && self.next_char() {
            self.idle_s = 0.0;
        }
        if let Some(b) = self.bits.pop_front() {
            return Some(b);
        }
        if self.ended || self.idle_s >= IDLE_LIMIT_S {
            self.ended = true;
            if self.tail == 0 {
                return None;
            }
            self.tail -= 1;
            return Some(true);
        }
        self.idle_s += 1.0 / self.s.mode.baud();
        Some(false)
    }

    /// The next symbol faded in, the last one out. False: there are no more.
    fn next_symbol(&mut self) -> bool {
        if self.last {
            return false;
        }
        self.from = self.to;
        self.symbols += 1;
        let (i, q) = self.from;
        let Some(bit) = self.next_bit() else {
            // (the end: faded out)
            self.last = true;
            self.to = (0.0, 0.0);
            return true;
        };
        let step = if self.s.mode.qpsk() {
            self.shift = (self.shift << 1 | bit as u8) & 0x1f;
            let s = step_of(self.shift);
            if self.s.reverse { (4 - s) & 3 } else { s }
        } else if bit {
            0
        } else {
            2
        };
        self.to = match step {
            0 => (i, q),
            1 => (-q, i),
            2 => (-i, -q),
            _ => (q, -i),
        };
        true
    }

    /// The next samples into `out` (peak 1); fewer than `out.len()`: the transmission has ended after them.
    pub fn fill(&mut self, out: &mut [f32]) -> usize {
        for (k, o) in out.iter_mut().enumerate() {
            if self.finished {
                return k;
            }
            let end = self.symbols as f64 * self.symbol_samples;
            if self.n as f64 >= end && !self.next_symbol() {
                self.finished = true;
                self.done_chars = self.accepted;
                self.ends.clear();
                return k;
            }
            let x = 1.0 - (self.symbols as f64 * self.symbol_samples - self.n as f64) / self.symbol_samples;
            let a = 0.5 + 0.5 * (PI * x).cos();
            let i = self.from.0 * a + self.to.0 * (1.0 - a);
            let q = self.from.1 * a + self.to.1 * (1.0 - a);
            let (sin, cos) = self.phase.sin_cos();
            *o = (i * cos - q * sin) as f32;
            self.phase = (self.phase + 2.0 * PI * self.hz / self.rate) % (2.0 * PI);
            self.n += 1;
        }
        let aired = self.n as f64 - self.lag as f64;
        while let Some(&(end, k)) = self.ends.front() {
            if end > aired {
                break;
            }
            self.done_chars = k;
            self.ends.pop_front();
        }
        out.len()
    }
}

#[cfg(test)]
mod tests;
