//! G3RUH: 4800 or 9600 bit/s straight into an FM transmitter, scrambled (x¹⁷+x¹²+1) so its spectrum doesn't depend on the
//! data. 48 kHz audio, flat from a few Hz up, both ways. The original took these modems from Dire Wolf.

use crate::{Fx25, Il2p, Modem, ax25, fx25, il2p, rx, tx};
use std::collections::VecDeque;

const RATE: u32 = 48_000;
const FLAG: u8 = 0x7e;

fn bitrate(m: Modem) -> u32 {
    if m == Modem::Ruh4800 { 4800 } else { 9600 }
}

/// How much a phase of 32 bits, a turn its whole range, goes on in one sample at `hz`.
fn step(hz: f64) -> u32 {
    (hz * 4_294_967_296.0 / RATE as f64 + 0.5) as u32
}

// ---- the transmitter ----

/// The original gives its sound card a frame in blocks of this size, the last one filled up.
const CARD_BLOCK: usize = 4096;

pub(crate) struct Tx {
    fx25: bool,
    il2p: Option<bool>,
    txdelay_ms: u16,
    bitrate: u32,
    /// The least silence behind it all.
    tail: usize,
    waiting: VecDeque<Vec<u8>>,
    /// What is going out, bit by bit, before scrambling: NRZI done.
    bits: Vec<bool>,
    at: usize,
    /// A frame is in `bits`.
    frame: bool,
    silence: usize,
    state: Sending,
    sent: usize,
    level: bool,
    tone: Tone,
    ready: Vec<i16>,
    given: usize,
    out: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sending {
    Begin,
    Frames,
    Tail,
    Over,
}

impl Tx {
    pub fn new(s: &tx::Settings) -> Tx {
        let bitrate = bitrate(s.modem);
        Tx {
            fx25: s.fx25 == Fx25::Both,
            il2p: matches!(s.il2p, Il2p::Both | Il2p::Only).then_some(s.il2p_crc),
            txdelay_ms: s.txdelay_ms,
            bitrate,
            tail: s.txtail_ms as usize * RATE as usize / 1000,
            waiting: VecDeque::new(),
            bits: Vec::new(),
            at: 0,
            frame: false,
            silence: 0,
            state: Sending::Begin,
            sent: 0,
            level: false,
            tone: Tone::new(bitrate),
            ready: Vec::new(),
            given: 0,
            out: 0,
        }
    }

    /// A bit, NRZI done: no change is a one.
    fn nrzi(&mut self, bit: bool) {
        self.level ^= !bit;
        self.bits.push(self.level);
    }

    fn flag(&mut self) {
        (0..8).for_each(|i| self.nrzi(FLAG >> i & 1 != 0));
    }

    fn encode(&mut self, frame: &[u8], first: bool) {
        self.bits.clear();
        self.at = 0;
        if let Some(crc) = self.il2p {
            // IL2P has a scrambler of its own, and no NRZI. (The original sends a frame that follows another without
            // any preamble after up to 85 ms of silence, when a receiver has lost its place. No silence here.)
            let mut bytes = if first { il2p::preamble(self.txdelay_ms, self.bitrate, false) } else { Vec::new() };
            bytes.extend(il2p::encode(frame, true, crc).unwrap_or_default());
            self.bits.extend(bytes.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 != 0)));
            return;
        }
        // The original sends TXDELAY's flags before every frame, and fills up its card's last block behind each with
        // silence. Here the frames of a transmission follow one another, a flag between them.
        if first {
            let flags = (self.txdelay_ms as u32 * self.bitrate / 8000).clamp(1, 1024);
            (0..flags).for_each(|_| self.flag());
        }
        let frame = ax25::with_fcs(frame);
        if self.fx25 {
            let (bytes, n) = fx25::encode(&frame);
            (0..n).for_each(|i| self.nrzi(bytes[i / 8] >> (i % 8) & 1 != 0));
            return;
        }
        let mut ones = 0;
        for i in 0..frame.len() * 8 {
            let bit = frame[i / 8] >> (i % 8) & 1 != 0;
            self.nrzi(bit);
            ones = if bit { ones + 1 } else { 0 };
            if ones == 5 {
                self.nrzi(false);
                ones = 0;
            }
        }
        self.flag();
    }

    /// More samples ready; false: it's over.
    fn more(&mut self) -> bool {
        self.ready.clear();
        self.given = 0;
        if self.at == self.bits.len() && !self.next() {
            if self.state != Sending::Tail {
                // (a frame that comes now begins another transmission)
                self.state = Sending::Begin;
                self.out = 0;
                return false;
            }
            self.state = Sending::Over;
            // (at least the original's silence, so what it sends is what is sent here)
            let block = CARD_BLOCK - self.out % CARD_BLOCK;
            self.silence = block.max(self.tail);
        }
        if self.silence > 0 {
            self.ready.resize(self.silence, 0);
            self.silence = 0;
        } else {
            let end = (self.at + 64).min(self.bits.len());
            for i in self.at..end {
                self.tone.bit(self.bits[i], self.il2p.is_none(), &mut self.ready);
            }
            self.at = end;
        }
        self.out += self.ready.len();
        true
    }

    /// The next frame's bits; false: there is none.
    fn next(&mut self) -> bool {
        if self.state == Sending::Over {
            return false;
        }
        match self.waiting.pop_front() {
            Some(f) => {
                self.encode(&f, self.state == Sending::Begin);
                self.state = Sending::Frames;
                self.frame = true;
                true
            }
            None => {
                if self.state == Sending::Frames {
                    self.state = Sending::Tail;
                }
                false
            }
        }
    }
}

impl tx::Own for Tx {
    fn push(&mut self, frame: &[u8]) -> Result<(), String> {
        if self.il2p.is_some() && il2p::encode(frame, true, false).is_none() {
            return Err(format!("IL2P can't carry this frame of {} bytes", frame.len()));
        }
        self.waiting.push_back(frame.to_vec());
        Ok(())
    }

    fn open(&self) -> bool {
        matches!(self.state, Sending::Begin | Sending::Frames)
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
            if self.given == self.ready.len() && self.at == self.bits.len() && std::mem::take(&mut self.frame) {
                self.sent += 1;
            }
        }
        n
    }
}

/// The scrambled bits as a wave: a half turn of a sine from one level to the other, or a level held.
struct Tone {
    sine: [i16; 256],
    /// The scrambler's last 17 bits.
    scrambler: u32,
    last: bool,
    phase: u32,
    /// How much a bit of change turns the phase each sample: half a turn in a bit.
    turn: u32,
    /// The time into the bit, and what a sample and a bit take.
    time: u32,
    sample: u32,
    bit: u32,
}

impl Tone {
    fn new(bitrate: u32) -> Tone {
        let sine = std::array::from_fn(|i| ((i as f64 / 256.0 * std::f64::consts::TAU).sin() * 32767.0) as i16);
        Tone {
            sine,
            scrambler: 0,
            last: false,
            phase: 0,
            turn: step(bitrate as f64 * 0.5),
            time: 0,
            sample: step(1.0),
            bit: (4_294_967_296.0 / bitrate as f64 + 0.5) as u32,
        }
    }

    fn bit(&mut self, mut bit: bool, scrambled: bool, out: &mut Vec<i16>) {
        if scrambled {
            bit ^= (self.scrambler >> 16 ^ self.scrambler >> 11) & 1 != 0;
            self.scrambler = self.scrambler << 1 | bit as u32;
        }
        loop {
            if bit != self.last {
                self.phase = self.phase.wrapping_add(self.turn);
            } else {
                self.phase = if self.phase & 0x8000_0000 != 0 { 0xc000_0000 } else { 0x4000_0000 };
            }
            out.push(self.sine[(self.phase >> 24) as usize]);
            self.time += self.sample;
            if self.time >= self.bit {
                break;
            }
        }
        self.time -= self.bit;
        self.last = bit;
    }
}

// ---- the receiver ----

/// The most samples of the audio a bit is averaged over.
const MOST_TAPS: usize = 10;
/// Samples in a block.
const BLOCK: usize = 2048;

const FAST_ATTACK: f32 = 0.080;
const SLOW_DECAY: f32 = 0.00012;
/// How much of the clock's phase is kept at a zero crossing: with a signal, and without.
const LOCKED: f32 = 0.89;
const SEARCHING: f32 = 0.67;

pub(crate) struct Receiver {
    taps: usize,
    lowpass: [f32; MOST_TAPS],
    /// The block, scaled, behind the samples the filter still needs of the one before.
    audio: Box<[f32; MOST_TAPS + BLOCK]>,
    filtered: Box<[f32; BLOCK]>,
    /// The signal's highest and lowest, as they decay.
    peak: f32,
    valley: f32,
    clock: Clock,
    bits: Bits,
}

/// The phase-locked loop that finds the middle of the bits, and whether it is locked.
struct Clock {
    phase: i32,
    step: i32,
    last: f32,
    good: bool,
    bad: bool,
    good_past: u8,
    bad_past: u8,
    score: u32,
    locked: bool,
}

impl Receiver {
    pub fn new(s: &rx::Settings) -> Receiver {
        let bitrate = bitrate(s.modem);
        let taps = (RATE / bitrate) as usize;
        Receiver {
            taps,
            lowpass: lowpass(bitrate as f32 / RATE as f32, taps),
            audio: Box::new([0.0; MOST_TAPS + BLOCK]),
            filtered: Box::new([0.0; BLOCK]),
            peak: 0.0,
            valley: 0.0,
            clock: Clock {
                phase: 0,
                step: (4_294_967_296.0 * bitrate as f64 / RATE as f64).round() as i32,
                last: 0.0,
                good: false,
                bad: false,
                good_past: 0,
                bad_past: 0,
                score: 0,
                locked: false,
            },
            bits: Bits::new(s),
        }
    }
}

/// A low-pass of one bit's length, windowed with a cosine, its gain 1.
fn lowpass(cutoff: f32, taps: usize) -> [f32; MOST_TAPS] {
    use std::f64::consts::PI;
    let mut h = [0f32; MOST_TAPS];
    let middle = (0.5 * (taps - 1) as f64) as f32;
    for (j, h) in h[..taps].iter_mut().enumerate() {
        let at = j as f32 - middle;
        let sinc = if at == 0.0 {
            2.0 * cutoff
        } else {
            ((2.0 * PI * cutoff as f64 * at as f64).sin() / (PI * at as f64)) as f32
        };
        *h = sinc * ((at / taps as f32) as f64 * PI).cos() as f32;
    }
    let gain = h[..taps].iter().fold(0f32, |g, h| g + h);
    h.iter_mut().for_each(|h| *h /= gain);
    h
}

impl rx::Own for Receiver {
    fn block(&mut self, x: &[i16], out: &mut Vec<(Vec<u8>, String)>) {
        self.bits.found = 0;
        for x in x.chunks(BLOCK) {
            self.part(x, out);
        }
    }

    /// The original's looks for a carrier louder than the noise about it, which FM hasn't got: its noise goes when a
    /// signal comes. Here the clock's lock, which it works out but doesn't use, or an IL2P frame being received.
    fn busy(&self) -> bool {
        self.clock.locked || self.bits.il2p.as_ref().is_some_and(|r| !r.searching())
    }
}

impl Receiver {
    fn part(&mut self, x: &[i16], out: &mut Vec<(Vec<u8>, String)>) {
        let n = x.len();
        for (a, &x) in self.audio[MOST_TAPS..].iter_mut().zip(x) {
            *a = x as f32 / 16384.0;
        }
        // Each tap over the whole block: many samples at once, each still the same sum in the same order.
        self.filtered[..n].fill(0.0);
        for (j, &h) in self.lowpass[..self.taps].iter().enumerate() {
            for (y, a) in self.filtered[..n].iter_mut().zip(&self.audio[MOST_TAPS - j..]) {
                *y += h * a;
            }
        }
        self.audio.copy_within(n..n + MOST_TAPS, 0);

        for i in 0..n {
            let y = self.filtered[i];
            let up = if y >= self.peak { FAST_ATTACK } else { SLOW_DECAY };
            self.peak = y * up + self.peak * (1.0 - up);
            let down = if y <= self.valley { FAST_ATTACK } else { SLOW_DECAY };
            self.valley = y * down + self.valley * (1.0 - down);
            // (its level and its middle don't matter: mistuning is an offset here)
            let y = if self.peak > self.valley {
                (y - 0.5 * (self.peak + self.valley)) / (self.peak - self.valley)
            } else {
                0.0
            };
            if self.clock.sample(y) {
                self.bits.push(y > 0.0, out);
                self.clock.symbol();
            }
            self.clock.crossing(y);
        }
    }
}

impl Clock {
    /// One sample on: whether it is a bit's middle (where the phase wraps round).
    fn sample(&mut self, _y: f32) -> bool {
        let before = self.phase;
        self.phase = before.wrapping_add(self.step);
        before > 1_000_000_000 && self.phase < -1_000_000_000
    }

    /// At a zero crossing the phase ought to be 0, or what it had gone on from it when this sample was taken.
    fn crossing(&mut self, y: f32) {
        if (self.last < 0.0 && y > 0.0) || (self.last > 0.0 && y < 0.0) {
            const GOOD: i32 = 512 * 1024 * 1024;
            if self.phase > -GOOD && self.phase < GOOD {
                self.good = true;
            } else {
                self.bad = true;
            }
            let target = self.step as f32 * y / (y - self.last);
            let keep = if self.locked { LOCKED } else { SEARCHING };
            self.phase = (self.phase as f32 * keep + target * (1.0 - keep)) as i32;
        }
        self.last = y;
    }

    /// Whether the crossings have lately been where they should.
    fn symbol(&mut self) {
        self.good_past = self.good_past << 1 | std::mem::take(&mut self.good) as u8;
        self.bad_past = self.bad_past << 1 | std::mem::take(&mut self.bad) as u8;
        // (2: a flag has two crossings)
        let fits = self.good_past.count_ones() as i32 - self.bad_past.count_ones() as i32 >= 2;
        self.score = self.score << 1 | fits as u32;
        match self.score.count_ones() {
            30.. => self.locked = true,
            ..=6 => self.locked = false,
            _ => {}
        }
    }
}

/// The most bits kept between two flags: a frame of 2125 bytes, stuffed.
const MOST_BITS: usize = MOST_FRAME * 8 * 6 / 5;
const MOST_FRAME: usize = 10 * 7 + 2 + 3 + 2048 + 2;
/// The shortest frame: two addresses, a control byte, an FCS.
const LEAST_FRAME: usize = 17;
/// The longest that is worth trying again with each of its bits turned over: 330 bytes and stuffing.
const MOST_RECOVERED: usize = 332 * 8 * 6 / 5;

/// What undoes scrambling and NRZI.
#[derive(Clone, Copy, Default)]
struct Undo {
    past: u32,
    last: bool,
}

impl Undo {
    fn bit(&mut self, raw: bool) -> bool {
        let bit = raw ^ ((self.past >> 16 ^ self.past >> 11) & 1 != 0);
        self.past = self.past << 1 | raw as u32;
        let same = bit == self.last;
        self.last = bit;
        same
    }
}

/// The demodulated bits, until frames come out of them.
struct Bits {
    undo: Undo,
    pattern: u8,
    /// The bits as demodulated since the last flag, from its last bit on, and how things stood before the first.
    raw: Vec<bool>,
    began: Undo,
    recovery: bool,
    frame: Vec<u8>,
    fx25: Option<fx25::Decoder>,
    il2p: Option<il2p::Decoder>,
    only_il2p: bool,
    /// IL2P frames whose CRC is wrong too.
    keep: bool,
    /// How many of the block's frames there are.
    found: usize,
}

impl Bits {
    fn new(s: &rx::Settings) -> Bits {
        Bits {
            undo: Undo::default(),
            pattern: 0,
            raw: Vec::with_capacity(MOST_BITS),
            began: Undo::default(),
            recovery: s.bit_recovery,
            frame: Vec::with_capacity(MOST_FRAME),
            // (the original doesn't look for FX.25 here: its call of the decoder is commented out)
            fx25: (s.fx25 != Fx25::Off && s.il2p != Il2p::Only).then(fx25::Decoder::new),
            il2p: (s.il2p != Il2p::Off).then(|| il2p::Decoder::new(s.il2p_crc)),
            only_il2p: s.il2p == Il2p::Only,
            keep: s.il2p_keep,
            found: 0,
        }
    }

    fn got(&mut self, frame: &[u8], how: String, out: &mut Vec<(Vec<u8>, String)>) {
        let this_block = out.len() - self.found;
        if out[this_block..].iter().any(|f| f.0 == frame) {
            return;
        }
        out.push((frame.to_vec(), how));
        self.found += 1;
    }

    fn push(&mut self, raw: bool, out: &mut Vec<(Vec<u8>, String)>) {
        let bit = self.undo.bit(raw);
        if let Some(d) = &mut self.il2p
            && let Some(f) = d.push_bit(raw)
            && (self.keep || f.crc_ok != Some(false))
        {
            let bad = if f.crc_ok == Some(false) { " BADCRC" } else { "" };
            let how = if f.corrected > 0 { format!("F][IL2P{bad}-{}", f.corrected) } else { format!("+][IL2P{bad}") };
            self.got(&f.data, how, out);
        }
        if self.only_il2p {
            return;
        }
        if let Some(d) = &mut self.fx25
            && let Some(f) = d.push_bit(bit)
        {
            self.got(&f[..f.len() - 2], "F][FX25".into(), out);
        }

        self.pattern = self.pattern >> 1 | (bit as u8) << 7;
        if self.raw.len() < MOST_BITS {
            self.raw.push(raw);
        }
        match self.pattern {
            FLAG => {
                if self.raw.len() >= 8 {
                    self.raw.truncate(self.raw.len() - 8);
                }
                if self.raw.len() >= LEAST_FRAME * 8 {
                    self.block(out);
                }
                self.raw.clear();
                self.began = self.undo;
                // the flag's last bit
                self.raw.push(raw);
            }
            // seven ones: no frame has them
            0xfe => {
                self.raw.clear();
                self.began = self.undo;
            }
            _ => {}
        }
    }

    /// What lies between two flags. If it isn't a frame and may be recovered: again with each bit turned over. (Dire
    /// Wolf does so; in the original this can't be switched on.) In scrambled data one wrong bit makes up to six.
    fn block(&mut self, out: &mut Vec<(Vec<u8>, String)>) {
        let mut frame = std::mem::take(&mut self.frame);
        if self.decode(None, &mut frame) {
            self.got(&frame, "+][RUH".into(), out);
            // (its check bytes, still to come, aren't needed)
            if let Some(d) = &mut self.fx25 {
                d.cancel();
            }
        } else if self.recovery && self.raw.len() <= MOST_RECOVERED {
            let turned = (0..self.raw.len()).find(|&i| self.decode(Some(i), &mut frame) && sane(&frame));
            if turned.is_some() {
                self.got(&frame, "$][RUH".into(), out);
            }
        }
        self.frame = frame;
    }

    /// Whether the bits are a frame with its FCS right; it is put in `frame`, without the FCS.
    fn decode(&self, turned: Option<usize>, frame: &mut Vec<u8>) -> bool {
        let mut undo = self.began;
        let (mut pattern, mut byte, mut n) = (0u8, 0u8, 0);
        frame.clear();
        if turned == Some(0) {
            // (the flag's last bit, of which nothing but the descrambler's state would have come)
            return false;
        }
        for (i, &raw) in self.raw.iter().enumerate().skip(1) {
            let bit = undo.bit(raw ^ (turned == Some(i)));
            pattern = pattern >> 1 | (bit as u8) << 7;
            if pattern == 0xfe || pattern == FLAG {
                return false;
            }
            if !bit && pattern >> 2 == 0x1f {
                continue;
            }
            byte = byte >> 1 | (bit as u8) << 7;
            n += 1;
            if n == 8 {
                n = 0;
                if frame.len() < MOST_FRAME {
                    frame.push(byte);
                }
            }
        }
        if n != 0 || frame.len() < LEAST_FRAME || !ax25::fcs_ok(frame) {
            return false;
        }
        frame.truncate(frame.len() - 2);
        true
    }
}

/// Whether a frame starts with 2 to 10 addresses of capitals, digits and spaces: one got by turning bits over may have
/// its FCS right by chance.
fn sane(frame: &[u8]) -> bool {
    let Some(end) = frame.iter().position(|b| b & 1 != 0) else { return false };
    (end + 1) % 7 == 0
        && (2..=10).contains(&((end + 1) / 7))
        && frame[..=end].chunks(7).all(|a| {
            let c = |i: usize| a[i] >> 1;
            let plain = |c: u8| c.is_ascii_uppercase() || c.is_ascii_digit();
            plain(c(0)) && (1..6).all(|i| plain(c(i)) || c(i) == b' ')
        })
}

#[cfg(test)]
impl Receiver {
    /// How things stand after a block, as the original's harness gives them.
    fn stage(&self, g: &mut crate::tests::Gen) {
        for v in [self.peak.to_bits(), self.valley.to_bits(), self.clock.phase as u32, self.clock.last.to_bits()] {
            g.number(v);
        }
        g.number(self.clock.locked as u32);
    }
}

#[cfg(test)]
mod tests;
