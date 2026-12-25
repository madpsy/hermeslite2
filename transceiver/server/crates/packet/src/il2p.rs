//! IL2P (version 0.6, with its optional trailing CRC): instead of HDLC's flags and bit stuffing, a sync word, a header
//! and blocks of payload, scrambled, each with Reed-Solomon check bytes.
//!
//! A header of type 1 holds the addresses and control field of the usual two-address frame, only its information being
//! payload; with type 0 the whole AX.25 frame is.

use crate::{ax25, rs};

const SYNC: u32 = 0xF1_5E48;
const HEADER: usize = 13;
const HEADER_PARITY: usize = 2;
/// A header with its check bytes.
const HEADER_LEN: usize = HEADER + HEADER_PARITY;
/// The most a header can say the payload has.
pub const MAX_PAYLOAD: usize = 1023;
/// The shortest frame: two addresses and a control byte.
const MIN_FRAME: usize = 15;
/// What the original receives at most; a longer payload in a header is taken to be noise.
pub const MAX_RX_PAYLOAD: usize = 340;
const MAX_ADDRESSES: usize = 10;

/// Hamming (7,4), for the CRC: a nibble as sent.
const HAMMING: [u8; 16] =
    [0x00, 0x71, 0x62, 0x13, 0x54, 0x25, 0x36, 0x47, 0x38, 0x49, 0x5a, 0x2b, 0x6c, 0x1d, 0x0e, 0x7f];

/// The nibble whose code is nearest to a byte received (never more than a bit from one: the code is perfect).
pub(crate) fn unhamming(b: u8) -> u8 {
    (0..16).min_by_key(|&n| (HAMMING[n as usize] ^ (b & 0x7f)).count_ones()).unwrap_or(0)
}

/// Scrambles a block. The register starts afresh for each; what it gives first is five bits late.
pub(crate) fn scramble(data: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    out.resize(start + data.len(), 0);
    let mut state = 0x00fu32;
    let bits = data.len() * 8;
    for i in 0..bits + 5 {
        let bit = if i < bits { data[i / 8] >> (7 - i % 8) & 1 } else { 0 } as u32;
        let s = (state >> 4 ^ state) & 1;
        state = ((bit ^ state) & 1) << 8 | (state ^ (state & 1) << 4) >> 1;
        if s != 0 && i >= 5 {
            out[start + (i - 5) / 8] |= 0x80 >> ((i - 5) % 8);
        }
    }
}

pub(crate) fn descramble(data: &mut [u8]) {
    let mut state = 0x1f0u32;
    for b in data {
        let mut out = 0;
        for m in (0..8).rev() {
            let bit = (*b >> m & 1) as u32;
            out = out << 1 | ((bit ^ state) & 1) as u8;
            state = (state >> 1 | bit << 8) ^ bit << 3;
        }
        *b = out;
    }
}

/// Data scrambled, its check bytes behind it.
fn encode_block(data: &[u8], roots: usize, out: &mut Vec<u8>) {
    let start = out.len();
    scramble(data, out);
    let mut parity = [0; 16];
    if let Some(rs) = rs::il2p(roots) {
        rs.encode(&out[start..], &mut parity[..roots]);
    }
    out.extend_from_slice(&parity[..roots]);
}

/// A block's data put right and descrambled, and how many of its bytes were wrong. None past repair.
pub(crate) fn decode_block(received: &[u8], roots: usize, out: &mut Vec<u8>) -> Option<usize> {
    let mut block = [0; rs::N];
    let pad = rs::N - received.len();
    block[pad..].copy_from_slice(received);
    let mut at = [0; rs::MAX_ROOTS];
    let wrong = rs::il2p(roots)?.decode(&mut block, &mut at)?;
    // a byte "put right" in the zeros in front, which were never sent: too many errors
    if at[..wrong].iter().any(|&a| (a as usize) < pad) {
        return None;
    }
    let start = out.len();
    out.extend_from_slice(&block[pad..rs::N - roots]);
    descramble(&mut out[start..]);
    Some(wrong)
}

/// How a payload is cut into blocks: how many (the larger ones, one byte more, first), their size, their check bytes.
struct Blocks {
    large: usize,
    small: usize,
    small_size: usize,
    roots: usize,
}

impl Blocks {
    fn of(payload: usize, max_fec: bool) -> Blocks {
        let most = if max_fec { 239 } else { 247 };
        let count = payload.div_ceil(most);
        if count == 0 {
            return Blocks { large: 0, small: 0, small_size: 0, roots: 0 };
        }
        let small_size = payload / count;
        let large = payload - count * small_size;
        let roots = match small_size {
            _ if max_fec => 16,
            ..=61 => 2,
            62..=123 => 4,
            124..=185 => 6,
            _ => 8,
        };
        Blocks { large, small: count - large, small_size, roots }
    }

    /// Each block's data length.
    fn sizes(&self) -> impl Iterator<Item = usize> + use<> {
        let (large, small_size) = (self.large, self.small_size);
        (0..self.large + self.small).map(move |i| small_size + (i < large) as usize)
    }

    /// The payload as sent, check bytes and all.
    fn encoded_len(&self) -> usize {
        self.sizes().map(|s| s + self.roots).sum()
    }
}

/// A field of the header: one bit (6 or 7) of each of `width` bytes, the last of them (`last`) its lowest.
fn set_field(h: &mut [u8; HEADER], bit: u8, last: usize, width: usize, value: usize) {
    for i in 0..width {
        h[last - i] |= ((value >> i & 1) as u8) << bit;
    }
}

fn field(h: &[u8; HEADER], bit: u8, last: usize, width: usize) -> usize {
    h[last + 1 - width..=last].iter().fold(0, |v, b| v << 1 | (b >> bit & 1) as usize)
}

/// Where each field is: which bit, its last byte, its width.
const UI: (u8, usize, usize) = (6, 0, 1);
const PID: (u8, usize, usize) = (6, 4, 4);
const CONTROL: (u8, usize, usize) = (6, 11, 7);
pub(crate) const FEC_LEVEL: (u8, usize, usize) = (7, 0, 1);
pub(crate) const TYPE: (u8, usize, usize) = (7, 1, 1);
pub(crate) const COUNT: (u8, usize, usize) = (7, 11, 10);

pub(crate) fn set(h: &mut [u8; HEADER], f: (u8, usize, usize), value: usize) {
    set_field(h, f.0, f.1, f.2, value);
}

fn get(h: &[u8; HEADER], f: (u8, usize, usize)) -> usize {
    field(h, f.0, f.1, f.2)
}

/// The unnumbered frames a type 1 header has a code for, in the order of the codes. (UI is one of them.)
const U_FRAMES: [u8; 8] = [0x2f, 0x43, 0x0f, 0x63, 0x87, 0x03, 0xaf, 0xe3];
const UI_CODE: usize = 5;

/// The protocol identifiers' four-bit codes (2 onwards; 0 and 1 are S and U frames), 7–10 not in use.
const PIDS: [u8; 16] = [0xf0, 0xf0, 0x20, 0x01, 0x06, 0x07, 0x08, 0xf0, 0xf0, 0xf0, 0xf0, 0xcc, 0xcd, 0xce, 0xcf, 0xf0];

fn pid_code(pid: u8) -> Option<usize> {
    if matches!(pid & 0x30, 0x10 | 0x20) {
        return Some(2);
    }
    (3..16).find(|&i| !(7..=10).contains(&i) && PIDS[i] == pid)
}

/// How many addresses a frame starts with, 0 when it doesn't start with 2 to 10 of them.
fn addresses(frame: &[u8]) -> usize {
    match frame.iter().position(|b| b & 1 != 0) {
        Some(end) if (end + 1) % 7 == 0 && (2..=MAX_ADDRESSES).contains(&((end + 1) / 7)) => (end + 1) / 7,
        _ => 0,
    }
}

/// A header of type 1 for a frame, and where in the frame its payload starts. None if there's no such header for it.
///
/// Some frames it accepts don't come out of the header as they went in: a PID it has only a family's code for, an I
/// frame sent as a response, odd bits in an address. [`encode`] looks for that.
pub(crate) fn type_1(frame: &[u8], max_fec: bool) -> Option<([u8; HEADER], usize)> {
    let mut h = [0; HEADER];
    // (both C bits the same, as in the protocol's first version, can't be said)
    if frame.len() < MIN_FRAME || addresses(frame) != 2 || (frame[6] ^ frame[13]) & 0x80 == 0 {
        return None;
    }
    for (address, h) in frame.chunks(7).zip(h.chunks_mut(6)).take(2) {
        let end = address[..6].iter().rposition(|&b| b >> 1 != b' ').map_or(0, |i| i + 1);
        for (h, b) in h.iter_mut().zip(&address[..end]) {
            match b >> 1 {
                0 => break,
                c @ b' '..=b'_' => *h = c - b' ',
                _ => return None,
            }
        }
    }
    h[12] = (frame[6] >> 1 & 15) << 4 | frame[13] >> 1 & 15;

    let control = frame[14];
    let command = (frame[6] >> 7) as usize;
    let pf = (control >> 4 & 1) as usize;
    let nr = (control >> 5) as usize;
    let mut info = MIN_FRAME;
    if control & 1 == 0 {
        set(&mut h, PID, pid_code(*frame.get(info)?)?);
        set(&mut h, CONTROL, pf << 6 | nr << 3 | (control >> 1 & 7) as usize);
        info += 1;
    } else if control & 2 == 0 {
        set(&mut h, CONTROL, pf << 6 | nr << 3 | command << 2 | (control >> 2 & 3) as usize);
    } else {
        let code = U_FRAMES.iter().position(|&u| u == control & 0xef)?;
        if code == UI_CODE {
            set(&mut h, UI, 1);
            set(&mut h, PID, pid_code(*frame.get(info)?)?);
            info += 1;
        } else {
            set(&mut h, PID, 1);
        }
        set(&mut h, CONTROL, pf << 6 | code << 3 | command << 2);
    }
    set(&mut h, FEC_LEVEL, max_fec as usize);
    set(&mut h, TYPE, 1);
    set(&mut h, COUNT, frame.len() - info);
    Some((h, info))
}

/// The start of the frame a header of type 1 stands for, up to its information. None if its addresses aren't callsigns
/// (which is how a header made of noise shows).
fn from_type_1(h: &[u8; HEADER]) -> Option<Vec<u8>> {
    let (pid, control) = (get(h, PID), get(h, CONTROL));
    let mut frame = Vec::with_capacity(MIN_FRAME + 1 + get(h, COUNT));
    for sixbit in h[..12].chunks(6) {
        let mut call = [b' '; 6];
        call.iter_mut().zip(sixbit).for_each(|(c, s)| *c = (s & 0x3f) + b' ');
        let end = call.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
        if !call[..end].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
            return None;
        }
        frame.extend(call.map(|c| c << 1));
        frame.push(0x60);
    }
    frame[6] |= h[12] >> 4 << 1;
    frame[13] |= (h[12] & 15) << 1 | 1;

    let ui = get(h, UI) != 0;
    let pf = ((control >> 6) as u8) << 4;
    let code = control >> 3 & 7;
    // an I frame is always a command
    let command = control & 4 != 0 || (pid > 1 && !ui);
    frame[if command { 6 } else { 13 }] |= 0x80;
    match pid {
        0 => frame.push((code as u8) << 5 | pf | (control as u8 & 3) << 2 | 1),
        1 => {
            frame.push(U_FRAMES[code] | pf);
            if code == UI_CODE {
                frame.push(0xf0);
            }
        }
        _ if ui => frame.extend([0x03 | pf, PIDS[pid]]),
        _ => frame.extend([(code as u8) << 5 | pf | (control as u8 & 7) << 1, PIDS[pid]]),
    }
    Some(frame)
}

/// A frame (without its FCS) as IL2P, from the sync word on: bytes, the highest bit first, no NRZI. With `crc`, the
/// frame's FCS behind it all, Hamming coded. `max_fec` is 16 check bytes for each block however short, which is what
/// the original always sends.
///
/// None for a frame IL2P can't carry: over 1023 bytes, or too short to be AX.25.
pub fn encode(frame: &[u8], max_fec: bool, crc: bool) -> Option<Vec<u8>> {
    if frame.len() < MIN_FRAME {
        return None;
    }
    // The original sends a type 1 header whenever it can make one, also when what comes out of it at the other end is
    // another frame (another PID, a command for a response), which then fails its CRC. Such frames go whole, in type 0.
    let head = type_1(frame, max_fec).filter(|(h, info)| from_type_1(h).is_some_and(|f| f == frame[..*info]));
    let (h, info) = head.unwrap_or_else(|| {
        let mut h = [0; HEADER];
        set(&mut h, FEC_LEVEL, max_fec as usize);
        set(&mut h, COUNT, frame.len());
        (h, 0)
    });
    frame_with(&h, &frame[info..], max_fec, crc.then(|| ax25::fcs(frame)))
}

pub(crate) fn frame_with(h: &[u8; HEADER], mut payload: &[u8], max_fec: bool, crc: Option<u16>) -> Option<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD {
        return None;
    }
    let mut out = SYNC.to_be_bytes()[1..].to_vec();
    encode_block(h, HEADER_PARITY, &mut out);
    let blocks = Blocks::of(payload.len(), max_fec);
    for size in blocks.sizes() {
        let (block, rest) = payload.split_at(size);
        encode_block(block, blocks.roots, &mut out);
        payload = rest;
    }
    if let Some(crc) = crc {
        out.extend([12, 8, 4, 0].map(|s| HAMMING[(crc >> s & 15) as usize]));
    }
    Some(out)
}

/// What goes before a transmission's first frame for TXDELAY: 01s, or for the PSK modems zeros but for each byte's
/// last bit.
pub fn preamble(txdelay_ms: u16, bitrate: u32, psk: bool) -> Vec<u8> {
    let n = (txdelay_ms as u32 * bitrate / 8000).min(1024);
    vec![if psk { 0x01 } else { 0x55 }; n as usize]
}

/// A frame received.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The AX.25 frame, without an FCS (IL2P sends none).
    pub data: Vec<u8>,
    /// How many bytes the Reed-Solomon codes put right, header and payload.
    pub corrected: u8,
    /// With the trailing CRC: whether it was right.
    pub crc_ok: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum State {
    #[default]
    Searching,
    Header,
    Payload,
    Crc,
    /// It has everything, and gives the frame with the next bit, whatever that is: the original's timing.
    Done,
}

/// A receiver of IL2P for one stream of bits.
#[derive(Clone, Default)]
pub struct Decoder {
    crc: bool,
    state: State,
    /// The last 24 bits, the newest lowest.
    acc: u32,
    bits: u8,
    inverted: bool,
    synced: bool,
    header: [u8; HEADER],
    corrected: usize,
    /// The part being received, and how long it will be.
    got: Vec<u8>,
    want: usize,
    payload: Vec<u8>,
}

impl Decoder {
    /// `crc`: a CRC is expected behind each frame.
    pub fn new(crc: bool) -> Decoder {
        Decoder { crc, ..Decoder::default() }
    }

    /// Whether it is looking for a sync word (and not in the middle of a frame).
    pub fn searching(&self) -> bool {
        self.state == State::Searching
    }

    /// Whether the last bit completed a sync word (where the original empties its phase plot and measures the signal's
    /// frequency).
    pub fn synced(&self) -> bool {
        self.synced
    }

    /// The next bit as demodulated, of either polarity, no NRZI undone. A frame, the bit after its last.
    pub fn push_bit(&mut self, bit: bool) -> Option<Frame> {
        self.acc = (self.acc << 1 | bit as u32) & 0xff_ffff;
        self.synced = false;
        match self.state {
            State::Searching => {
                // one bit of the sync word may be wrong
                let wrong = (self.acc ^ SYNC).count_ones();
                if wrong <= 1 || wrong >= 23 {
                    self.inverted = wrong > 1;
                    self.synced = true;
                    self.expect(State::Header, HEADER_LEN);
                }
                None
            }
            State::Done => {
                self.state = State::Searching;
                self.frame()
            }
            _ => {
                self.bits += 1;
                if self.bits == 8 {
                    self.bits = 0;
                    self.got.push(if self.inverted { !self.acc } else { self.acc } as u8);
                    if self.got.len() == self.want {
                        self.complete();
                    }
                }
                None
            }
        }
    }

    fn expect(&mut self, state: State, want: usize) {
        self.state = state;
        self.want = want;
        self.bits = 0;
        self.got.clear();
    }

    /// Every byte of the part being received is there.
    fn complete(&mut self) {
        match self.state {
            State::Header => {
                self.state = State::Searching;
                let mut h = Vec::with_capacity(HEADER);
                let Some(wrong) = decode_block(&self.got, HEADER_PARITY, &mut h) else { return };
                self.header.copy_from_slice(&h);
                self.corrected = wrong;
                self.payload.clear();
                let count = get(&self.header, COUNT);
                if count > MAX_RX_PAYLOAD {
                    return;
                }
                match Blocks::of(count, get(&self.header, FEC_LEVEL) != 0).encoded_len() {
                    0 => self.end(),
                    n => self.expect(State::Payload, n),
                }
            }
            State::Payload => {
                std::mem::swap(&mut self.payload, &mut self.got);
                self.end();
            }
            _ => self.state = State::Done,
        }
    }

    fn end(&mut self) {
        if self.crc { self.expect(State::Crc, 4) } else { self.state = State::Done }
    }

    fn frame(&self) -> Option<Frame> {
        let count = get(&self.header, COUNT);
        let mut data = if get(&self.header, TYPE) != 0 { from_type_1(&self.header)? } else { Vec::new() };
        let mut corrected = self.corrected;
        let blocks = Blocks::of(count, get(&self.header, FEC_LEVEL) != 0);
        let mut at = 0;
        for size in blocks.sizes() {
            let end = at + size + blocks.roots;
            corrected += decode_block(self.payload.get(at..end)?, blocks.roots, &mut data)?;
            at = end;
        }
        if data.len() < MIN_FRAME {
            return None;
        }
        let crc_ok =
            self.crc.then(|| self.got.iter().fold(0, |c, &b| c << 4 | unhamming(b) as u16) == ax25::fcs(&data));
        Some(Frame { data, corrected: corrected as u8, crc_ok })
    }
}
