//! The transmitter.

use std::collections::VecDeque;

use crate::trig::{cos, sin};
use crate::{Fx25, Il2p, Modem, ax25, fx25, il2p, mpsk};

/// With the original's own defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub modem: Modem,
    /// The signal's middle, Hz.
    pub hz: f32,
    pub txdelay_ms: u16,
    pub txtail_ms: u16,
    pub fx25: Fx25,
    pub il2p: Il2p,
    pub il2p_crc: bool,
    /// AFSK: the high tone raised over the low one, dB (0–…).
    pub hi_tone_db: u8,
    /// ARDOP packet: its data mode, 0–12 (4PSK/200, 4FSK/500 … 16QAM/2000).
    pub ardop_mode: u8,
}

impl Settings {
    pub fn new(modem: Modem) -> Settings {
        Settings {
            modem,
            hz: 1700.0,
            txdelay_ms: 250,
            txtail_ms: 50,
            fx25: Fx25::Receive,
            il2p: Il2p::Off,
            il2p_crc: false,
            hi_tone_db: 0,
            ardop_mode: 0,
        }
    }
}

/// A modulator of its own behind [`Transmitter`] (ARDOP packet, G3RUH). As Transmitter's: `sent` counts frames whose last
/// sample has been given; `fill` gives fewer samples than asked once the transmission is over.
pub(crate) trait Own: Send {
    /// A frame without its FCS, 15 to `ax25::MAX_FRAME` bytes; an error in words if it can't be carried.
    fn push(&mut self, frame: &[u8]) -> Result<(), String>;
    fn sent(&self) -> usize;
    fn fill(&mut self, out: &mut [f32]) -> usize;
    /// As [`Transmitter::open`].
    fn open(&self) -> bool {
        true
    }
}

/// The transmitters with a modulator of their own.
fn own(s: &Settings) -> Option<Box<dyn Own>> {
    match s.modem {
        Modem::Ardop => Some(Box::new(crate::ardop::Tx::new(s))),
        Modem::Ruh4800 | Modem::Ruh9600 => Some(Box::new(crate::ruh::Tx::new(s))),
        _ => None,
    }
}

/// One transmission: the frames queued before and while it runs, back to back, then its tail and its end.
///
/// A frame pushed when the tail has begun isn't in it any more: `fill` ends as it would have, and called again it begins
/// the next transmission with that frame.
pub struct Transmitter {
    modem: Modem,
    kind: Kind,
}

enum Kind {
    Psk(Box<Modulator>),
    Own(Box<dyn Own>),
}

impl Transmitter {
    pub fn new(s: Settings) -> Transmitter {
        let kind = own(&s).map_or_else(|| Kind::Psk(Box::new(Modulator::settled(&s))), Kind::Own);
        Transmitter { modem: s.modem, kind }
    }

    /// A frame (without its FCS) to go in this transmission; refused if it's one the modem can't carry.
    pub fn push(&mut self, frame: &[u8]) -> Result<(), String> {
        let most = if self.modem == Modem::Mpsk400 { mpsk::MAX_FRAME } else { ax25::MAX_FRAME };
        if frame.len() < ax25::MIN_FRAME {
            return Err(format!("too short for an AX.25 frame ({} bytes)", frame.len()));
        }
        if frame.len() > most {
            return Err(format!("too long for this modem ({} bytes, it takes {most})", frame.len()));
        }
        match &mut self.kind {
            Kind::Psk(m) if m.framing == Framing::Il2p && il2p::encode(frame, true, false).is_none() => {
                return Err(format!("IL2P can't carry this frame of {} bytes", frame.len()));
            }
            Kind::Psk(m) => m.queue.push_back(frame.to_vec()),
            Kind::Own(o) => o.push(frame)?,
        }
        Ok(())
    }

    /// As the original does it where we don't: its bytes for the 4×100 Bd modem's frames, its level
    /// and what it does with samples that don't fit.
    #[cfg(test)]
    pub fn as_original(&mut self, framed: &[Vec<u8>]) {
        if let Kind::Psk(m) = &mut self.kind {
            m.framed = framed.to_vec().into();
            m.as_original = true;
            m.amplitude = 32_000.0;
        }
    }

    /// Whether a frame pushed now would still go in this transmission: its tail hasn't begun.
    pub fn open(&self) -> bool {
        match &self.kind {
            Kind::Psk(m) => {
                matches!(m.status, Status::Silence | Status::Delay) || m.status == Status::Frame && !m.closing
            }
            Kind::Own(o) => o.open(),
        }
    }

    /// Frames whose last sample has been given out.
    pub fn sent(&self) -> usize {
        match &self.kind {
            Kind::Psk(m) => m.sent,
            Kind::Own(o) => o.sent(),
        }
    }

    /// The next samples at the modem's rate (`Modem::rate`), ±1, exactly the original's (its 16-bit samples ÷ 32768);
    /// how many: fewer than asked, the transmission is over.
    pub fn fill(&mut self, out: &mut [f32]) -> usize {
        match &mut self.kind {
            Kind::Psk(m) => m.fill(out),
            Kind::Own(o) => o.fill(out),
        }
    }
}

/// The original's: the f32 below the one nearest to π, which shows in the samples.
#[allow(clippy::approx_constant)]
const PI: f32 = 3.141_592_5;
const RATE: f32 = 12_000.0;
/// Samples made at once: the original's block, which a transmission is a whole number of.
const BLOCK: usize = 512;
const TAPS: usize = 256;
/// To find the level: this many symbols, three seconds of them at most.
const TRIAL: usize = 1000;
const COS45: f32 = 0.707_106_77;
/// The eight phases of 8PSK, I and Q; π/4 QPSK goes round them too.
const PHASES: [(f32, f32); 8] = [
    (0.0, 1.0),
    (COS45, COS45),
    (1.0, 0.0),
    (COS45, -COS45),
    (0.0, -1.0),
    (-COS45, -COS45),
    (-1.0, 0.0),
    (-COS45, COS45),
];
const QPSK_PHASES: [(f32, f32); 4] = [(COS45, COS45), (-COS45, COS45), (-COS45, -COS45), (COS45, -COS45)];
/// How far each group of bits turns the phase.
const GRAY_8PSK: [usize; 8] = [7, 0, 6, 5, 2, 1, 3, 4];
const GRAY_PI4: [usize; 4] = [3, 1, 5, 7];
const GRAY_QPSK: [usize; 4] = [0, 1, 2, 3];
const GRAY_V26A: [usize; 4] = [2, 3, 1, 0];
/// The carriers of the 4×100 Bd modem, from the middle.
const CARRIERS: [f32; 4] = [-262.5, -87.5, 87.5, 262.5];
const FLAG: u8 = 0x7e;

#[derive(Clone, Copy, PartialEq)]
enum Keying {
    Fsk,
    Bpsk,
    Qpsk([usize; 4]),
    Pi4,
    Psk8,
    Mpsk,
}

/// A modem's keying, shift, symbols a second, bits a second, transmit filter's width, and whether it idles in flags.
fn modem(m: Modem) -> (Keying, u16, u16, u32, f32, bool) {
    use Keying::*;
    let (v26a, sm) = (Qpsk(GRAY_V26A), Qpsk(GRAY_QPSK));
    match m {
        Modem::Afsk300 => (Fsk, 200, 300, 300, 500.0, false),
        Modem::Afsk1200 => (Fsk, 1000, 1200, 1200, 1600.0, false),
        Modem::Afsk600 => (Fsk, 450, 600, 600, 900.0, false),
        Modem::Afsk2400 => (Fsk, 1805, 2400, 2400, 2800.0, false),
        Modem::Bpsk1200 => (Bpsk, 1200, 1200, 1200, 2500.0, false),
        Modem::Bpsk600 => (Bpsk, 600, 600, 600, 1250.0, false),
        Modem::Bpsk300 => (Bpsk, 300, 300, 300, 625.0, false),
        Modem::Bpsk2400 => (Bpsk, 2400, 2400, 2400, 2800.0, false),
        Modem::Qpsk4800 => (sm, 2400, 2400, 4800, 2800.0, false),
        Modem::Qpsk3600 => (v26a, 1800, 1800, 3600, 2800.0, true),
        Modem::Qpsk2400 => (sm, 1200, 1200, 2400, 2500.0, false),
        Modem::Mpsk400 => (Mpsk, 525, 100, 400, 850.0, false),
        Modem::V26a2400 => (v26a, 1200, 1200, 2400, 2500.0, true),
        Modem::Psk8_4800 => (Psk8, 1600, 1600, 4800, 2800.0, true),
        Modem::V26b2400 => (Pi4, 1200, 1200, 2400, 2500.0, true),
        Modem::Qpsk600 => (v26a, 300, 300, 600, 625.0, true),
        Modem::Psk8_900 => (Psk8, 300, 300, 900, 625.0, true),
        Modem::Ardop | Modem::Ruh4800 | Modem::Ruh9600 => unreachable!("has a modulator of its own"),
    }
}

/// How a frame becomes bits.
#[derive(Clone, Copy, PartialEq)]
enum Framing {
    Hdlc,
    Fx25,
    Il2p,
    Mpsk,
}

#[derive(Clone, Copy, PartialEq)]
enum Status {
    Silence,
    Delay,
    Frame,
    Tail,
    /// Nothing but the filter's delay still to come out.
    Flush,
    Over,
}

/// All the modems but ARDOP's and G3RUH's.
struct Modulator {
    keying: Keying,
    framing: Framing,
    il2p_crc: bool,
    txdelay_ms: u16,
    hz: f32,
    shift: f32,
    baud: u16,
    bitrate: u32,
    flags: bool,
    /// How many bits of idling TXDELAY and TXTAIL come to.
    delay: u32,
    tail: u32,
    /// The level of the low tone (the high one's is 1).
    low_tone: f32,

    /// Frames still to come, without their FCS.
    queue: VecDeque<Vec<u8>>,
    /// What the original makes of them, for the 4×100 Bd modem.
    #[cfg(test)]
    framed: VecDeque<Vec<u8>>,
    #[cfg(test)]
    as_original: bool,
    /// What is going out now, bit for bit, and how far it is.
    bits: Vec<u8>,
    at: usize,
    /// The flag behind the last frame is going out.
    closing: bool,
    /// Another frame has gone before in this transmission: no preamble.
    follows: bool,
    status: Status,
    count: u32,
    flushed: usize,

    /// The bit keyed now (AFSK), and the level after NRZI.
    bit: u8,
    level: u8,
    osc: f32,
    /// The bit's phase, 0–π over it.
    bit_osc: f32,
    inverted: bool,
    turns: bool,
    envelope: f32,
    phase: usize,
    iq: (f32, f32),
    old_iq: (f32, f32),
    carriers: [Carrier; 4],

    core: [f32; TAPS],
    /// The filter's input: what it still needs of the last block, and this one.
    input: Box<[f32; TAPS + BLOCK]>,
    amplitude: f32,
    block: Box<[f32; BLOCK]>,
    given: usize,

    /// Samples made for the filter so far in this transmission, and given out.
    made: usize,
    out: usize,
    /// Where each frame not yet out ends.
    ends: VecDeque<usize>,
    sent: usize,
}

#[derive(Clone, Copy)]
struct Carrier {
    osc: f32,
    sign: f32,
    old_sign: f32,
}

impl Modulator {
    fn new(s: &Settings) -> Modulator {
        let (keying, shift, baud, bitrate, width, flags) = modem(s.modem);
        let framing = match keying {
            Keying::Mpsk => Framing::Mpsk,
            _ if matches!(s.il2p, Il2p::Both | Il2p::Only) => Framing::Il2p,
            // (the original sends FX.25 with these two only, and plain AX.25 with the others)
            Keying::Fsk | Keying::Bpsk if s.fx25 == Fx25::Both => Framing::Fx25,
            _ => Framing::Hdlc,
        };
        // (inside the audio band, as the original keeps it)
        let hz = if s.hz.is_finite() { s.hz } else { 1700.0 };
        let hz = hz.clamp((shift / 2 + 1) as f32, (6000 - shift / 2) as f32);
        let per_symbol = bitrate / baud as u32;
        // (the original asks for at least 400 ms here, for the receiver to find the frequency)
        let txdelay = if keying == Keying::Mpsk { s.txdelay_ms.max(400) } else { s.txdelay_ms };
        let bits = |ms: u16| ms as u32 * per_symbol * baud as u32 / 1000;
        Modulator {
            keying,
            framing,
            il2p_crc: s.il2p_crc,
            txdelay_ms: s.txdelay_ms,
            hz,
            shift: shift as f32,
            baud,
            bitrate,
            flags,
            delay: bits(txdelay),
            // (IL2P's tail is counted in symbols, not bits)
            tail: if framing == Framing::Il2p { s.txtail_ms as u32 * baud as u32 / 1000 } else { bits(s.txtail_ms) },
            low_tone: if baud > 600 { 10f64.powf((-(s.hi_tone_db as f32) / 20.0) as f64) as f32 } else { 1.0 },
            queue: VecDeque::new(),
            #[cfg(test)]
            framed: VecDeque::new(),
            #[cfg(test)]
            as_original: false,
            bits: Vec::new(),
            at: 0,
            closing: false,
            follows: false,
            status: Status::Silence,
            count: 0,
            flushed: 0,
            bit: 0,
            level: 0,
            osc: 0.0,
            bit_osc: 0.0,
            inverted: false,
            turns: false,
            envelope: 1.0,
            phase: 0,
            iq: (0.0, 0.0),
            old_iq: (0.0, 0.0),
            carriers: [Carrier { osc: 0.0, sign: 1.0, old_sign: 1.0 }; 4],
            core: band_pass(hz, width),
            input: Box::new([0.0; TAPS + BLOCK]),
            amplitude: 32000.0,
            block: Box::new([0.0; BLOCK]),
            given: BLOCK,
            made: 0,
            out: 0,
            ends: VecDeque::new(),
            sent: 0,
        }
    }

    /// At the level its loudest samples just fit in.
    ///
    /// The original starts at 32000 and turns itself down at each sample too high, by up to a third in all: its first
    /// transmission after a start gets quieter as it goes, which bends its first frames so that its own receiver loses
    /// them with the faster modems. The later ones have about the level it came to; here all of a transmission has it,
    /// and the odd sample beyond is cut. (A sample too low the original doesn't look at: it wraps round to a loud
    /// positive one, a click.)
    fn settled(s: &Settings) -> Modulator {
        let mut trial = Modulator::new(&Settings { txdelay_ms: 20, ..*s });
        let mut seed = 1u32;
        for _ in 0..4 {
            let random = std::iter::repeat_with(|| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            });
            trial.queue.push_back(random.take(250).collect());
        }
        trial.start();
        let mut peak = 0f32;
        for _ in 0..(TRIAL * 12_000 / trial.baud as usize).min(36_000).div_ceil(BLOCK) {
            trial.filter_block();
            peak = trial.block.iter().fold(peak, |p, x| p.max(x.abs()));
        }
        let mut m = Modulator::new(s);
        m.amplitude = m.amplitude.min(32_767.0 / peak);
        m
    }

    fn fill(&mut self, out: &mut [f32]) -> usize {
        let mut n = 0;
        while n < out.len() {
            if self.given == BLOCK {
                if self.status == Status::Over {
                    self.sent += std::mem::take(&mut self.ends).len();
                    self.status = Status::Silence;
                    break;
                }
                if self.status == Status::Silence {
                    if self.queue.is_empty() {
                        break;
                    }
                    self.start();
                }
                self.next_block();
            }
            let m = (out.len() - n).min(BLOCK - self.given);
            out[n..n + m].copy_from_slice(&self.block[self.given..self.given + m]);
            n += m;
            self.given += m;
            self.out += m;
            while self.ends.front().is_some_and(|&e| e <= self.out) {
                self.ends.pop_front();
                self.sent += 1;
            }
        }
        n
    }

    /// The key goes down: the first samples fill the filter.
    fn start(&mut self) {
        self.bit_osc = 0.0;
        self.phase = 0;
        self.level = 0;
        self.carriers.iter_mut().for_each(|c| c.sign = 1.0);
        self.iq = if matches!(self.keying, Keying::Qpsk(_)) { QPSK_PHASES[0] } else { PHASES[0] };
        self.old_iq = self.iq;
        self.follows = false;
        self.made = 0;
        self.out = 0;
        for i in 0..TAPS {
            self.input[BLOCK + i] = self.sample();
        }
    }

    fn next_block(&mut self) {
        self.filter_block();
        for sample in self.block.iter_mut() {
            let v = (*sample * self.amplitude) as i32;
            #[cfg(test)]
            let v = match v {
                32768.. if self.as_original => {
                    self.amplitude = self.amplitude * 32767.0 / v as f32;
                    32767
                }
                _ if self.as_original => v as i16 as i32,
                _ => v,
            };
            *sample = v.clamp(-32768, 32767) as f32 / 32768.0;
        }
        self.given = 0;
    }

    /// The next samples through the filter, at no level yet.
    fn filter_block(&mut self) {
        const LANES: usize = 8;
        self.input.copy_within(BLOCK.., 0);
        for i in 0..BLOCK {
            self.input[TAPS + i] = self.sample();
        }
        // eight samples of the filter's output at a time, each summed in the original's order
        self.block.fill(0.0);
        for (n, block) in self.block.as_chunks_mut::<LANES>().0.iter_mut().enumerate() {
            let input = &self.input[n * LANES..];
            for (k, tap) in self.core.iter().enumerate() {
                for (sum, x) in block.iter_mut().zip(&input[k..k + LANES]) {
                    *sum += x * tap;
                }
            }
        }
    }

    /// The next frame's bits; false when there's none.
    fn next_frame(&mut self) -> bool {
        self.at = 0;
        let Some(frame) = self.queue.pop_front() else {
            return false;
        };
        let raw = ax25::with_fcs(&frame);
        self.bits.clear();
        match self.framing {
            Framing::Hdlc => {
                low_first(&mut self.bits, &[FLAG]);
                stuff(&mut self.bits, &raw);
            }
            Framing::Fx25 => {
                let (bytes, count) = fx25::encode(&raw);
                low_first(&mut self.bits, &bytes);
                self.bits.truncate(count);
            }
            Framing::Il2p => {
                let mut bytes = Vec::new();
                if !self.follows {
                    bytes = il2p::preamble(self.txdelay_ms, self.bitrate, self.keying != Keying::Fsk);
                }
                bytes.extend(il2p::encode(&frame, true, self.il2p_crc).unwrap_or_default());
                self.bits.extend(bytes.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)));
            }
            Framing::Mpsk => {
                low_first(&mut self.bits, &[FLAG]);
                let bytes = mpsk::encode(&raw);
                #[cfg(test)]
                let bytes = self.framed.pop_front().unwrap_or(bytes);
                low_first(&mut self.bits, &bytes);
            }
        }
        self.follows = true;
        true
    }

    /// The next bit of the transmission, and where that is in it.
    fn next_bit(&mut self) -> u8 {
        if self.status == Status::Silence {
            self.count = 0;
            self.at = 0;
            self.bits.clear();
            self.closing = false;
            // (IL2P's preamble is part of its first frame)
            self.status = if self.framing == Framing::Il2p { Status::Frame } else { Status::Delay };
        }
        if self.status == Status::Delay {
            if self.count < self.delay {
                self.count += 1;
                return if self.flags { FLAG >> ((7 - self.delay % 8 + self.count) % 8) & 1 } else { 0 };
            }
            self.status = Status::Frame;
        }
        match self.status {
            Status::Frame if matches!(self.framing, Framing::Hdlc | Framing::Mpsk) => self.flagged_bit(),
            Status::Frame => self.unflagged_bit(),
            Status::Tail if self.framing == Framing::Il2p => {
                if self.count > self.tail {
                    self.status = Status::Flush;
                }
                self.count += 1;
                (self.count & 1) as u8
            }
            Status::Tail if self.count < self.tail => {
                self.count += 1;
                if self.flags { FLAG >> ((self.count - 1) % 8) & 1 } else { 0 }
            }
            Status::Tail => {
                self.status = Status::Flush;
                0
            }
            _ => 0,
        }
    }

    /// A bit of frames with a flag before each, and one behind the last.
    fn flagged_bit(&mut self) -> u8 {
        if self.at == self.bits.len() {
            let first = self.bits.is_empty();
            if !first {
                // (its end is the flag now coming)
                self.frame_ends(8);
            }
            if !self.next_frame() {
                self.bits.clear();
                low_first(&mut self.bits, &[FLAG]);
                self.closing = true;
            }
        }
        let bit = self.bits[self.at];
        self.at += 1;
        if self.closing && self.at == self.bits.len() {
            self.tail();
        }
        bit
    }

    fn unflagged_bit(&mut self) -> u8 {
        if self.at == self.bits.len() && !self.next_frame() {
            self.tail();
            return 0;
        }
        let bit = self.bits[self.at];
        self.at += 1;
        if self.at == self.bits.len() {
            self.frame_ends(1);
            if !self.next_frame() {
                self.tail();
            }
        }
        bit
    }

    fn tail(&mut self) {
        self.count = 0;
        self.status = Status::Tail;
    }

    /// The frame going out is over in so many bits (at most a symbol more), and the filter's length later out of here.
    fn frame_ends(&mut self, bits: usize) {
        let symbols = bits.div_ceil((self.bitrate / self.baud as u32) as usize) + 1;
        self.ends.push_back(self.made + (symbols * 12_000).div_ceil(self.baud as usize));
    }

    /// As it is after NRZI.
    fn line_bit(&mut self) -> u8 {
        let bit = self.next_bit();
        if self.framing == Framing::Il2p {
            return bit;
        }
        self.level ^= bit ^ 1;
        self.level
    }

    fn line_bits(&mut self, n: usize) -> usize {
        (0..n).fold(0, |v, _| v << 1 | self.line_bit() as usize)
    }

    /// One sample before the filter.
    fn sample(&mut self) -> f32 {
        const TURN: f32 = 2.0 * PI;
        let pi2 = 2.0 * PI / RATE;
        let step = |osc: &mut f32, hz: f32| {
            *osc += pi2 * hz;
            if *osc > TURN {
                *osc -= TURN;
            }
        };
        let x = match self.keying {
            Keying::Fsk => {
                let (hz, amp) = if self.bit == 0 {
                    (self.hz + 0.5 * self.shift, 1.0)
                } else {
                    (self.hz - 0.5 * self.shift, self.low_tone)
                };
                step(&mut self.osc, hz);
                amp * sin(self.osc)
            }
            Keying::Bpsk => {
                if self.turns {
                    let sign = if self.inverted { -1.0 } else { 1.0 };
                    self.envelope = (sign * (self.bit_osc as f64).cos()) as f32;
                }
                step(&mut self.osc, self.hz);
                sin(self.osc) * self.envelope
            }
            Keying::Qpsk(_) | Keying::Pi4 | Keying::Psk8 => {
                let level = |old: f32, new: f32| {
                    if old == new { new } else { 0.5 * (old + new) + 0.5 * (old - new) * turn(self.bit_osc) }
                };
                let (i, q) = (level(self.old_iq.0, self.iq.0), level(self.old_iq.1, self.iq.1));
                step(&mut self.osc, self.hz);
                let osc = self.osc as f64;
                (osc.sin() * i as f64 + osc.cos() * q as f64) as f32
            }
            Keying::Mpsk => {
                let bit_osc = (self.bit_osc as f64).cos();
                let mut sum = 0.0;
                for (c, off) in self.carriers.iter_mut().zip(CARRIERS) {
                    step(&mut c.osc, self.hz + off);
                    let envelope = if c.old_sign != c.sign { (c.sign as f64 * bit_osc) as f32 } else { -c.sign };
                    sum += sin(c.osc) * envelope;
                }
                (0.35 * sum as f64) as f32
            }
        };
        self.made += 1;

        self.bit_osc += PI * self.baud as f32 / RATE;
        if self.bit_osc > PI {
            self.bit_osc -= PI;
            self.next_symbol();
        }
        if self.status == Status::Flush {
            self.flushed += 1;
            if self.flushed == TAPS {
                self.flushed = 0;
                self.status = Status::Over;
            }
        }
        x
    }

    fn next_symbol(&mut self) {
        let (turn, phases): (usize, &[(f32, f32)]) = match self.keying {
            Keying::Fsk => {
                self.bit = self.line_bit();
                return;
            }
            Keying::Bpsk => {
                // (NRZI by itself: a 0 turns the phase)
                self.turns = self.next_bit() == 0;
                self.inverted ^= self.turns;
                return;
            }
            Keying::Mpsk => {
                for i in 0..4 {
                    let bit = self.next_bit();
                    let c = &mut self.carriers[i];
                    c.old_sign = c.sign;
                    if bit == 0 {
                        c.sign = -c.sign;
                    }
                }
                return;
            }
            Keying::Qpsk(gray) => (gray[self.line_bits(2)], &QPSK_PHASES),
            Keying::Pi4 => (GRAY_PI4[self.line_bits(2)], &PHASES),
            Keying::Psk8 => (GRAY_8PSK[self.line_bits(3)], &PHASES),
        };
        self.phase = (self.phase + turn) % phases.len();
        self.old_iq = self.iq;
        self.iq = phases[self.phase];
    }
}

/// How a symbol's level goes to the next: still, over in half the time, still.
fn turn(x: f32) -> f32 {
    if x <= 0.25 * PI {
        1.0
    } else if x >= 0.75 * PI {
        -1.0
    } else {
        cos(2.0 * x - 0.5 * PI)
    }
}

fn low_first(bits: &mut Vec<u8>, bytes: &[u8]) {
    bits.extend(bytes.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)));
}

/// The bytes' bits, with a 0 after each five 1s.
fn stuff(bits: &mut Vec<u8>, bytes: &[u8]) {
    let mut ones = 0;
    for bit in bytes.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)) {
        bits.push(bit);
        ones = if bit == 1 { ones + 1 } else { 0 };
        if ones == 5 {
            bits.push(0);
            ones = 0;
        }
    }
}

/// The band-pass everything goes through.
fn band_pass(hz: f32, width: f32) -> [f32; TAPS] {
    let edge = |f: f32| 2.0 * PI * f.clamp(1.0, RATE / 2.0) / RATE;
    let low_pass = |x: f32| {
        let mut taps = [0f32; TAPS];
        let mut sum = 0.0;
        for (i, t) in taps.iter_mut().enumerate() {
            let window = (0.5 - 0.5 * cos(2.0 * PI * i as f32 / (TAPS - 1) as f32) as f64) as f32;
            let at = i as f32 - 127.0;
            *t = if at == 0.0 { x } else { sin(x * at) / at } * window;
            sum += *t;
        }
        taps.map(|t| t / sum)
    };
    let (low, high) = (low_pass(edge(hz - width / 2.0)), low_pass(edge(hz + width / 2.0)));
    std::array::from_fn(|i| {
        let middle = i == TAPS / 2;
        let high = if middle { -high[i] + 1.0 } else { -high[i] };
        let sum = -(low[i] + high);
        if middle { sum + 1.0 } else { sum }
    })
}
