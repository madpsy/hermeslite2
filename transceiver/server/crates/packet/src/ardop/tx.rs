//! The transmitter.

use super::{DATA, FSK50, FSK100, HEADER, HEADER_DATA, HEADER_RS, MODES, Mode, Modulation, NO_SESSION, QAM};
use super::{block_len, crc, longest, rs, share, template, type_parity};
use crate::trig::cos;
use crate::tx::{Own, Settings};
use std::collections::VecDeque;

/// The leader, and what TXDELAY can make of a transmission's first. (The receiver gives up on a leader that hasn't
/// ended a second after it was found.)
const LEADER_MS: u16 = 300;
const LONGEST_LEADER_MS: u16 = 1000;
const LEADER_SYMBOL_MS: u16 = 20;

const LONG: usize = 240;
const SHORT: usize = 120;
/// The original gives its sound card a frame in blocks of this size, the last one filled up; so much is there between
/// two frames.
const CARD_BLOCK: usize = 1024;

/// How much louder the outer than the inner of 16QAM's circles is.
const QAM_RATIO: f32 = 1.0 / 1.765;

pub(crate) struct Tx {
    mode: Mode,
    leader_ms: u16,
    /// The least silence at the end, in samples.
    tail: usize,
    waiting: VecDeque<Vec<u8>>,
    frame: Option<Frame>,
    /// How much silence the last frame ended with; None: nothing sent yet.
    silence: Option<usize>,
    /// There were no more frames: one that comes now is the next transmission's.
    ending: bool,
    /// Samples made and not yet given.
    ready: Vec<i16>,
    given: usize,
    sent: usize,
}

impl Tx {
    pub fn new(s: &Settings) -> Tx {
        // The original's TXDELAY does nothing here: its leader is always 300 ms. A longer one is a longer leader.
        let leader = s.txdelay_ms.clamp(LEADER_MS, LONGEST_LEADER_MS).next_multiple_of(LEADER_SYMBOL_MS);
        Tx {
            mode: MODES[(s.ardop_mode as usize).min(MODES.len() - 1)],
            leader_ms: leader,
            tail: s.txtail_ms as usize * 12,
            waiting: VecDeque::new(),
            frame: None,
            silence: None,
            ending: false,
            ready: Vec::new(),
            given: 0,
            sent: 0,
        }
    }
}

impl Own for Tx {
    /// The original has no such check: with more than a block's 255 bytes on a carrier it overruns a buffer and dies.
    fn push(&mut self, frame: &[u8]) -> Result<(), String> {
        let most = longest(self.mode.carriers);
        if frame.is_empty() {
            return Err("an empty frame".into());
        }
        if frame.len() > most {
            let (name, n) = (self.mode.name, frame.len());
            return Err(format!("ARDOP {name} carries frames of at most {most} bytes; this one has {n}"));
        }
        self.waiting.push_back(frame.to_vec());
        Ok(())
    }

    fn open(&self) -> bool {
        !self.ending
    }

    fn sent(&self) -> usize {
        self.sent
    }

    fn fill(&mut self, out: &mut [f32]) -> usize {
        let mut n = 0;
        while n < out.len() {
            if self.given == self.ready.len() && !self.more() {
                break;
            }
            let m = (out.len() - n).min(self.ready.len() - self.given);
            for (o, &x) in out[n..n + m].iter_mut().zip(&self.ready[self.given..]) {
                *o = x as f32 / 32768.0;
            }
            n += m;
            self.given += m;
            if self.given == self.ready.len()
                && let Some(f) = self.frame.take_if(|f| f.done())
            {
                self.sent += 1;
                self.silence = Some(f.silence);
            }
        }
        n
    }
}

impl Tx {
    /// More samples ready; false: it's over.
    fn more(&mut self) -> bool {
        self.ready.clear();
        self.given = 0;
        if self.ending {
            (self.ending, self.silence) = (false, None);
            return false;
        }
        if self.frame.is_none()
            && let Some(f) = self.waiting.pop_front()
        {
            let leader = if self.silence.is_none() { self.leader_ms } else { LEADER_MS };
            self.frame = Some(Frame::new(&f, self.mode, leader));
        }
        if let Some(f) = &mut self.frame {
            f.next(&mut self.ready);
            return true;
        }
        // TXTAIL, unless the last frame ended with that much silence already.
        let short = self.silence.map_or(0, |s| self.tail.saturating_sub(s));
        self.ready.resize(short, 0);
        self.ending = short > 0;
        if short == 0 {
            self.silence = None;
        }
        short > 0
    }
}

/// A block: how many of the bytes are data, the data (zeros behind it), the CRC, the check bytes.
fn encode_block(data: &[u8], (size, rs_len): (usize, usize), kind: u8, out: &mut Vec<u8>) {
    let start = out.len();
    out.push(data.len() as u8);
    out.extend_from_slice(data);
    // The original leaves here what a frame before had in the buffer.
    out.resize(start + 1 + size, 0);
    let sum = crc(&out[start..], kind);
    out.extend_from_slice(&sum);
    let mut parity = [0; 64];
    rs::encode(&out[start..], &mut parity[..rs_len]);
    out.extend_from_slice(&parity[..rs_len]);
}

/// A frame being sent, a symbol at a time.
struct Frame {
    mode: Mode,
    header: Vec<u8>,
    /// Each carrier's block, one behind the other.
    data: Vec<u8>,
    /// A block's bytes.
    each: usize,
    leader: usize,
    /// The symbols of data (with the PSK modes' first, which carries nothing), and all there are.
    data_symbols: usize,
    symbols: usize,
    at: usize,
    /// Each carrier's last symbol.
    last: [u8; 10],
    filter: Filter,
    /// How many samples are out, and how many of silence it ended with.
    out: usize,
    silence: usize,
}

impl Frame {
    fn new(frame: &[u8], mode: Mode, leader_ms: u16) -> Frame {
        let number = MODES.iter().position(|m| m.name == mode.name).unwrap_or(0) as u8;
        let mut header = Vec::with_capacity(7);
        let about = [number << 2 | (frame.len() >> 8) as u8, frame.len() as u8];
        encode_block(&about, (HEADER_DATA, HEADER_RS), HEADER, &mut header);

        let split = share(frame.len(), mode.carriers);
        let each = block_len(split);
        let mut data = Vec::with_capacity(each * mode.carriers);
        // (a short frame leaves the last carriers with nothing: they send empty blocks)
        for c in 0..mode.carriers {
            let from = (c * split.0).min(frame.len());
            encode_block(&frame[from..(from + split.0).min(frame.len())], split, DATA, &mut data);
        }
        let data_symbols = match mode.modulation {
            Modulation::Fsk4 => 4 * each,
            Modulation::Psk4 => 1 + 4 * each,
            Modulation::Psk8 => 1 + 8 * each.div_ceil(3),
            Modulation::Qam16 => 1 + 2 * each,
        };
        let leader = (leader_ms / LEADER_SYMBOL_MS) as usize;
        Frame {
            mode,
            symbols: leader + 8 + 4 * header.len() + data_symbols + 1,
            header,
            data,
            each,
            leader,
            data_symbols,
            at: 0,
            last: [0; 10],
            filter: Filter::new(mode.wide),
            out: 0,
            silence: 0,
        }
    }

    fn done(&self) -> bool {
        self.at > self.symbols
    }

    /// The next symbol's samples.
    fn next(&mut self, out: &mut Vec<i16>) {
        let mut i = self.at;
        self.at += 1;
        if i == self.symbols {
            // The original fills its last block up with what it finds behind the frame: silence, or the end of a longer
            // frame sent before. Always silence here.
            self.silence = CARD_BLOCK - self.out % CARD_BLOCK;
            out.resize(out.len() + self.silence, 0);
            return;
        }
        let mut x = [0i16; LONG];
        let x = if i < self.leader {
            // Turned over at each symbol but the last, so the receiver can tell where it ends.
            let odd = !(i + self.leader).is_multiple_of(2);
            let over = odd != (i == self.leader - 1);
            for (n, x) in x.iter_mut().enumerate() {
                *x = if over { -template(n) } else { template(n) };
            }
            &x[..]
        } else {
            i -= self.leader;
            if i < 8 {
                let kind = if i < 4 { HEADER } else { HEADER ^ NO_SESSION };
                let tone = if i % 4 < 3 { kind >> (4 - 2 * (i % 4)) & 3 } else { type_parity(kind) };
                for (n, x) in x.iter_mut().enumerate() {
                    *x = template(FSK50 + LONG * (4 + tone as usize) + n);
                }
                &x[..]
            } else {
                i -= 8;
                let x = &mut x[..SHORT];
                if i < 4 * self.header.len() {
                    let tone = dibit(self.header[i / 4], i % 4);
                    for (n, x) in x.iter_mut().enumerate() {
                        *x = template(FSK100 + SHORT * tone + n);
                    }
                } else if i - 4 * self.header.len() < self.data_symbols {
                    self.data_symbol(i - 4 * self.header.len(), x);
                } else {
                    // the end: 10 ms at 1500 Hz
                    for (n, x) in x.iter_mut().enumerate() {
                        *x = template(QAM + 5 * 4 * SHORT + n % 60);
                    }
                }
                x
            }
        };
        let before = out.len();
        self.filter.run(x, out);
        self.out += out.len() - before;
    }

    /// Byte `i` of carrier `c`'s block. (8PSK takes three at a time: zeros fill the last three up.)
    fn byte(&self, c: usize, i: usize) -> u8 {
        if i < self.each { self.data[c * self.each + i] } else { 0 }
    }

    fn data_symbol(&mut self, i: usize, x: &mut [i16]) {
        if self.mode.modulation == Modulation::Fsk4 {
            let mut tones = [0; 4];
            for (c, t) in tones[..self.mode.carriers].iter_mut().enumerate() {
                *t = dibit(self.byte(c, i / 4), i % 4);
            }
            return fsk(&tones[..self.mode.carriers], x);
        }
        // This symbol on each carrier: its phase in eighths of a turn, and 8 for the inner of 16QAM's circles.
        let cars = self.mode.carriers;
        if i == 0 {
            self.last = [0; 10];
        } else {
            let i = i - 1;
            for c in 0..cars {
                let last = self.last[c];
                self.last[c] = match self.mode.modulation {
                    Modulation::Psk8 => {
                        let three = (0..3).fold(0, |t, k| t << 8 | self.byte(c, i / 8 * 3 + k) as u32);
                        (last + (three >> (21 - 3 * (i % 8)) & 7) as u8) & 7
                    }
                    Modulation::Qam16 => {
                        let nibble = self.byte(c, i / 2) >> (4 - 4 * (i % 2)) & 15;
                        ((last & 7) + (nibble & 7)) & 7 | nibble & 8
                    }
                    _ => (last + 2 * dibit(self.byte(c, i / 4), i % 4) as u8) & 7,
                };
            }
        }
        // (how loud each carrier is, so few peaks are clipped)
        let scale: f32 = match (self.mode.modulation, cars) {
            (_, 1) => 2.0,
            (Modulation::Qam16, 2) => 1.0,
            (_, 2) => 1.2,
            (Modulation::Qam16, 4) => 0.8,
            (_, 4) => 0.9,
            (Modulation::Qam16, _) => 0.4,
            _ => 0.35,
        };
        for (n, x) in x.iter_mut().enumerate() {
            let mut sum = 0i32;
            for (c, &s) in self.last[..cars].iter().enumerate() {
                let t = template(QAM + SHORT * (4 * carrier(c, cars) + (s & 3) as usize) + n);
                let t = if s & 4 != 0 { -(t as i32) } else { t as i32 };
                // (each carrier's inner symbol rounded on its own, as the original does)
                sum = if s & 8 != 0 { (sum as f32 + QAM_RATIO * t as f32) as i32 } else { sum + t };
            }
            *x = soft_clip((sum as f64 * 0.5 * scale as f64) as i32);
        }
    }
}

/// Bits two by two, the highest first.
fn dibit(b: u8, k: usize) -> usize {
    (b >> (6 - 2 * k) & 3) as usize
}

/// Where in the table the `c`th of `n` carriers is: 1500 Hz alone, else 200 Hz apart about it, 1500 left out.
fn carrier(c: usize, n: usize) -> usize {
    match n {
        1 => 5,
        _ => {
            let i = 5 - n / 2 + c;
            if i < 5 { i } else { i + 1 }
        }
    }
}

/// One symbol of 4FSK on 1, 2 or 4 carriers.
fn fsk(tones: &[usize], x: &mut [i16]) {
    match *tones {
        [a] => {
            for (n, x) in x.iter_mut().enumerate() {
                *x = template(FSK100 + SHORT * a + n);
            }
        }
        [a, b] => {
            for (n, x) in x.iter_mut().enumerate() {
                let (a, b) = (template(FSK50 + LONG * a + n) as i32, template(FSK50 + LONG * (8 + b) + n) as i32);
                *x = soft_clip((0.6f32 * (a + b) as f32) as i32);
            }
        }
        _ => {
            // The original has no four carriers of 4FSK. As its receiver's comments have them: about 750, 1250, 1750
            // and 2250 Hz.
            for (n, x) in x.iter_mut().enumerate() {
                let sum: i32 = tones.iter().enumerate().map(|(c, &t)| tone(6 + 5 * c + t, n)).sum();
                *x = soft_clip((0.4f32 * sum as f32) as i32);
            }
        }
    }
}

/// The nth sample of a tone of `k` hundred Hz, as loud as the tables' (the 1200 Hz of which it is made from).
fn tone(k: usize, n: usize) -> i32 {
    (28600.0 * (std::f64::consts::TAU * (k * n % SHORT) as f64 / SHORT as f64).sin()) as i32
}

fn soft_clip(x: i32) -> i16 {
    x.clamp(-30000, 30000) as i16
}

/// The filter all of it goes through: a comb and resonators 100 Hz apart, 500 or 2500 Hz wide about 1500 Hz.
struct Filter {
    /// How many samples it has had (it gives none for the first 60).
    n: usize,
    first: usize,
    /// How much of the outermost two resonators goes in.
    edge: f32,
    rn: f32,
    r2: f32,
    coef: [f32; 27],
    count: usize,
    /// The last 120 samples in, for the comb.
    past: [i16; SHORT],
    z1: f32,
    z2: f32,
    y1: [f32; 27],
    y2: [f32; 27],
}

impl Filter {
    fn new(wide: bool) -> Filter {
        const R: f32 = 0.9995;
        let (first, count) = if wide { (2, 27) } else { (12, 7) };
        let mut coef = [0.0; 27];
        for (i, c) in coef[..count].iter_mut().enumerate() {
            let angle = std::f64::consts::TAU * (first + i) as f64 / SHORT as f64;
            *c = (2.0 * R as f64 * cos(angle as f32) as f64) as f32;
        }
        Filter {
            n: 0,
            first,
            edge: if wide { 0.3891 } else { 0.389 },
            rn: (R as f64).powi(SHORT as i32) as f32,
            r2: R * R,
            coef,
            count,
            past: [0; SHORT],
            z1: 0.0,
            z2: 0.0,
            y1: [0.0; 27],
            y2: [0.0; 27],
        }
    }

    fn run(&mut self, x: &[i16], out: &mut Vec<i16>) {
        for &x in x {
            let past = std::mem::replace(&mut self.past[self.n % SHORT], x);
            let z = if self.n < SHORT { x as f32 } else { x as f32 - self.rn * past as f32 };
            let comb = z - self.z2 * self.r2;
            (self.z2, self.z1) = (self.z1, z);
            for ((y1, y2), c) in self.y1.iter_mut().zip(&mut self.y2).zip(&self.coef) {
                let y = comb + c * *y1 - self.r2 * *y2;
                (*y2, *y1) = (*y1, y);
            }
            if self.n >= SHORT / 2 {
                let mut sum = 0f32;
                for (i, &y) in self.y1[..self.count].iter().enumerate() {
                    // (all but the outermost rounded, to no purpose, but it is in every sample the original sends)
                    if i == 0 || i == self.count - 1 {
                        sum += self.edge * y;
                    } else if (self.first + i).is_multiple_of(2) {
                        sum += y as i32 as f32;
                    } else {
                        sum -= y as i32 as f32;
                    }
                }
                #[allow(clippy::excessive_precision)]
                let y = sum * 0.00833333333;
                out.push(y.clamp(-32700.0, 32700.0) as i16);
            }
            self.n += 1;
        }
    }
}

/// A leader, frame type and header that says these two bytes, and nothing behind it.
#[cfg(test)]
pub(super) fn with_header(about: [u8; 2]) -> Vec<i16> {
    let mut f = Frame::new(&[0; 15], MODES[0], LEADER_MS);
    f.header.clear();
    encode_block(&about, (HEADER_DATA, HEADER_RS), HEADER, &mut f.header);
    let mut out = Vec::new();
    (0..f.leader + 8 + 4 * f.header.len()).for_each(|_| f.next(&mut out));
    out
}
