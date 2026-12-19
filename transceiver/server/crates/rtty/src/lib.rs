//! RTTY as amateurs send it: Baudot (ITA2 letters, US TTY figures), one start bit, five data bits least significant
//! first, 1.5 stop bits, at 45.45 baud with 170 Hz between the tones; the mark the higher radio frequency (so, on USB,
//! the higher tone). 50 and 75 baud, the wider shifts and reverse are offered for the odd station that uses them.
//!
//! The waveform is frequency-shift keying with continuous phase and a constant envelope, its tone changes shaped (a
//! raised cosine over [`TRANSITION`] of a bit, centred on the bit boundary) so the keying doesn't splatter; the middle
//! of every bit, where a receiver reads it, is the pure tone.
//!
//! Text is fed as it's typed ([`Tx::push`]); with nothing to send the transmitter idles on LTRS characters (diddles),
//! so the receivers stay in step; [`Tx::end`] finishes what's queued, then a short tail of mark. A transmission that
//! has idled for [`IDLE_LIMIT_S`] ends itself.

pub mod rx;

use std::collections::VecDeque;
use std::f64::consts::PI;

/// The letters, by code (index): `\0` none.
const LETTERS: [char; 32] = [
    '\0', 'E', '\n', 'A', ' ', 'S', 'I', 'U', '\r', 'D', 'R', 'J', 'N', 'F', 'C', 'K', 'T', 'Z', 'L', 'W', 'H', 'Y',
    'P', 'Q', 'O', 'B', 'G', '\0', 'M', 'X', 'V', '\0',
];
/// The figures (US TTY, as amateur software uses), by code: `\0` none, `\x07` the bell.
const FIGURES: [char; 32] = [
    '\0', '3', '\n', '-', ' ', '\x07', '8', '7', '\r', '$', '4', '\'', ',', '!', ':', '(', '5', '"', ')', '2', '#',
    '6', '0', '1', '9', '?', '&', '\0', '.', '/', ';', '\0',
];
pub const LTRS: u8 = 0x1f;
pub const FIGS: u8 = 0x1b;
pub const SPACE: u8 = 0x04;
pub const CR: u8 = 0x08;
pub const LF: u8 = 0x02;

/// The share of a bit its tone changes take, centred on the bit boundary.
pub const TRANSITION: f64 = 0.4;
/// A transmission with nothing but diddles for this long ends.
pub const IDLE_LIMIT_S: f64 = 30.0;
/// Mark sent before the first character, and after the last, seconds.
pub const LEAD_S: f64 = 0.15;
pub const TAIL_S: f64 = 0.1;
/// LTRS sent after the lead, before the text: a receiver locks on them.
pub const LEAD_LTRS: usize = 3;

/// The standard speeds and shifts.
pub const BAUDS: [f64; 3] = [45.45, 50.0, 75.0];
pub const SHIFTS: [f64; 5] = [170.0, 200.0, 425.0, 450.0, 850.0];

/// How it's sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub baud: f64,
    pub shift: f64,
    /// The mark the lower tone (the higher by default, as amateurs send on USB).
    pub reverse: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { baud: 45.45, shift: 170.0, reverse: false }
    }
}

impl Settings {
    /// From the encoder's options (`baud`, `shift`, `reverse`), each optional; an unknown key or value is an error.
    pub fn from_options<'a>(opts: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Settings, String> {
        let mut s = Settings::default();
        for (k, v) in opts {
            match k {
                "baud" => {
                    let b: f64 = v.parse().map_err(|_| format!("baud {v:?} isn't a number"))?;
                    s.baud = *BAUDS
                        .iter()
                        .find(|x| (*x - b).abs() < 0.01)
                        .ok_or_else(|| format!("{v} baud isn't offered (45.45, 50 or 75)"))?;
                }
                "shift" => {
                    let h: f64 = v.parse().map_err(|_| format!("shift {v:?} isn't a number"))?;
                    s.shift = *SHIFTS
                        .iter()
                        .find(|x| (*x - h).abs() < 0.5)
                        .ok_or_else(|| format!("a {v} Hz shift isn't offered (170, 200, 425, 450 or 850)"))?;
                }
                "reverse" => s.reverse = matches!(v, "1" | "true"),
                _ => return Err(format!("RTTY takes no option {k:?}")),
            }
        }
        Ok(s)
    }

    /// The space tone, Hz, given the mark's.
    pub fn space_hz(&self, mark_hz: f64) -> f64 {
        if self.reverse { mark_hz + self.shift } else { mark_hz - self.shift }
    }
}

/// A character's codes and which shift it needs (None: either, as space, CR and LF).
fn lookup(c: char) -> Option<(u8, Option<bool>)> {
    let c = c.to_ascii_uppercase();
    if c == ' ' {
        return Some((SPACE, None));
    }
    if let Some(i) = LETTERS.iter().position(|&x| x == c && x != '\0' && x != '\n' && x != '\r') {
        return Some((i as u8, Some(false)));
    }
    if let Some(i) = FIGURES.iter().position(|&x| x == c && x != '\0' && x != '\n' && x != '\r' && x != '\x07') {
        return Some((i as u8, Some(true)));
    }
    None
}

/// The text as it will go out: upper case, a line end as CR LF (shown as a newline), what Baudot can't send dropped.
pub fn sendable(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\r' => {}
            '\n' => out.push('\n'),
            _ => {
                if lookup(c).is_some() {
                    out.push(c.to_ascii_uppercase());
                }
            }
        }
    }
    out
}

/// The letters/figures state a receiver is in, as far as we know.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Shift {
    Letters,
    Figures,
    /// After a space sent in figures: a receiver that unshifts on space is in letters, one that doesn't in figures;
    /// the next character that cares says which, explicitly.
    Unknown,
}

/// One element of the keying: a level (mark or space) for some bits.
#[derive(Clone, Copy, Debug)]
struct Bit {
    mark: bool,
    bits: f64,
}

/// The streamed RTTY transmitter.
pub struct Tx {
    s: Settings,
    rate: f64,
    mark_hz: f64,
    space_hz: f64,
    bit_samples: f64,
    /// Characters accepted, not yet started (a newline is CR LF).
    queue: VecDeque<char>,
    bits: VecDeque<Bit>,
    shift: Shift,
    started: bool,
    ended: bool,
    tail_sent: bool,
    finished: bool,
    /// Samples made so far.
    n: u64,
    phase: f64,
    /// The tone now (Hz) and the shaped change under way: from, to, and the sample times it starts and ends.
    level: f64,
    trans: Option<(f64, f64, f64, f64, f64)>,
    /// The next bit boundary (sample time).
    boundary: f64,
    /// Accepted characters, in order, and the sample at which each one's last code ends.
    accepted: u32,
    ends: VecDeque<(f64, u32)>,
    done_chars: u32,
    /// How far behind the samples made the air is (samples).
    lag: u64,
    /// Seconds of nothing but diddles in a row.
    idle_s: f64,
    /// (tests: the tone of every sample, Hz)
    #[cfg(test)]
    pub(crate) trace: Vec<f64>,
}

impl Tx {
    /// A transmitter whose mark is `mark_hz` in the audio, at `rate` samples a second.
    pub fn new(s: Settings, mark_hz: f64, rate: u32) -> Tx {
        let rate = rate as f64;
        Tx {
            s,
            rate,
            mark_hz,
            space_hz: s.space_hz(mark_hz),
            bit_samples: rate / s.baud,
            queue: VecDeque::new(),
            bits: VecDeque::new(),
            shift: Shift::Letters,
            started: false,
            ended: false,
            tail_sent: false,
            finished: false,
            n: 0,
            phase: 0.0,
            level: mark_hz,
            trans: None,
            boundary: 0.0,
            accepted: 0,
            ends: VecDeque::new(),
            done_chars: 0,
            lag: 0,
            idle_s: 0.0,
            #[cfg(test)]
            trace: Vec::new(),
        }
    }

    /// More text; what of it will go out (as [`sendable`]), the rest dropped. Nothing after [`Tx::end`].
    pub fn push(&mut self, text: &str) -> String {
        if self.ended {
            return String::new();
        }
        let s = sendable(text);
        for c in s.chars() {
            self.queue.push_back(c);
        }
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

    /// Characters accepted so far, and those on the air already (all of their codes sent).
    pub fn accepted(&self) -> u32 {
        self.accepted
    }

    pub fn sent(&self) -> u32 {
        self.done_chars
    }

    /// The bits of one code: start (space), five data bits least significant first, 1.5 stop (mark).
    fn code(&mut self, code: u8) {
        self.bits.push_back(Bit { mark: false, bits: 1.0 });
        for i in 0..5 {
            self.bits.push_back(Bit { mark: (code >> i) & 1 == 1, bits: 1.0 });
        }
        self.bits.push_back(Bit { mark: true, bits: 1.5 });
    }

    /// The next character's codes into the bits (with any shift it needs); false: nothing to send.
    fn next_char(&mut self) -> bool {
        let Some(c) = self.queue.pop_front() else { return false };
        self.accepted += 1;
        if c == '\n' {
            self.code(CR);
            self.code(LF);
        } else if let Some((code, figs)) = lookup(c) {
            match (figs, self.shift) {
                (Some(true), Shift::Letters | Shift::Unknown) => {
                    self.code(FIGS);
                    self.shift = Shift::Figures;
                }
                (Some(false), Shift::Figures | Shift::Unknown) => {
                    self.code(LTRS);
                    self.shift = Shift::Letters;
                }
                _ => {}
            }
            self.code(code);
            if code == SPACE && self.shift == Shift::Figures {
                self.shift = Shift::Unknown;
            }
        }
        // (where this character's last bit ends: the bits queued, from the boundary they start at)
        let end = self.boundary + self.bits.iter().map(|b| b.bits).sum::<f64>() * self.bit_samples;
        self.ends.push_back((end, self.accepted));
        true
    }

    /// The next bit to send, None: the stream is over.
    fn next_bit(&mut self) -> Option<Bit> {
        if self.bits.is_empty() {
            if !self.started {
                self.started = true;
                self.bits.push_back(Bit { mark: true, bits: LEAD_S * self.s.baud });
                for _ in 0..LEAD_LTRS {
                    self.code(LTRS);
                }
                self.shift = Shift::Letters;
            } else if self.next_char() {
                self.idle_s = 0.0;
            } else if self.ended || self.idle_s >= IDLE_LIMIT_S {
                if self.tail_sent {
                    return None;
                }
                self.tail_sent = true;
                self.ended = true;
                self.bits.push_back(Bit { mark: true, bits: TAIL_S * self.s.baud });
            } else {
                // Nothing to send: a diddle (LTRS), and the receivers are in letters after it.
                self.code(LTRS);
                self.shift = Shift::Letters;
                self.idle_s += 7.5 / self.s.baud;
            }
        }
        self.bits.pop_front()
    }

    /// The next samples into `out` (peak 1); fewer than `out.len()`: the transmission has ended after them.
    pub fn fill(&mut self, out: &mut [f32]) -> usize {
        let half = TRANSITION * self.bit_samples / 2.0;
        for (i, o) in out.iter_mut().enumerate() {
            if self.finished {
                return i;
            }
            let t = self.n as f64;
            // A tone change starts half a transition before its boundary.
            if self.trans.is_none() && t >= self.boundary - half {
                match self.next_bit() {
                    Some(b) => {
                        let to = if b.mark { self.mark_hz } else { self.space_hz };
                        let start = self.boundary - half;
                        self.trans = Some((self.level, to, start, start + 2.0 * half, b.bits * self.bit_samples));
                    }
                    None => {
                        // (over: everything accepted has gone)
                        self.finished = true;
                        self.done_chars = self.accepted;
                        self.ends.clear();
                        return i;
                    }
                }
            }
            let mut f = self.level;
            if let Some((from, to, t0, t1, len)) = self.trans {
                if t >= t1 {
                    self.level = to;
                    f = to;
                    self.trans = None;
                    self.boundary += len;
                } else {
                    let x = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
                    f = from + (to - from) * (0.5 - 0.5 * (PI * x).cos());
                }
            }
            *o = self.phase.sin() as f32;
            #[cfg(test)]
            self.trace.push(f);
            self.phase += 2.0 * PI * f / self.rate;
            if self.phase > 2.0 * PI {
                self.phase -= 2.0 * PI;
            }
            self.n += 1;
        }
        // (the characters whose last bit is on the air now)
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

/// Text from codes, for tests and checks: letters/figures followed as a receiver does (no unshift on space).
pub fn decode_codes(codes: &[u8]) -> String {
    let mut figs = false;
    let mut out = String::new();
    for &c in codes {
        match c {
            LTRS => figs = false,
            FIGS => figs = true,
            _ => {
                let ch = if figs { FIGURES[c as usize] } else { LETTERS[c as usize] };
                if ch != '\0' && ch != '\r' {
                    out.push(ch);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
