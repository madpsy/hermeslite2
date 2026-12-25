//! The framing of the 4×100 Bd modem (MODEM "BPSK FEC 4×100"): a header (two flags, a length and its check) and the
//! AX.25 frame in blocks of 8 bytes, each with 8 Reed-Solomon check bytes, interleaved and scrambled. No HDLC.
//!
//! The original of this port sends it wrongly and has no working receiver for it: its Reed-Solomon coder reduces
//! exponents wrongly (`% nn`, with `nn` a macro of a difference), its interleaver is one byte out for a frame whose
//! last block isn't full, and the check bytes go behind the data and not before it. The receiver it was itself
//! translated from is still there, in comments, and says what the blocks have to be: that is what is sent here. Both
//! are received.

use crate::{ax25, rs};

const FLAG: u8 = 0x7e;
/// Data bytes, and as many check bytes, in a block.
const DATA: usize = 8;
const BLOCK: usize = 2 * DATA;
/// Flags, length, check; then the check bytes.
const HEADER: usize = 6;
const HEADER_LEN: usize = HEADER + DATA;
/// The header's length field holds this much.
const MAX_LEN: usize = 1023;

/// The longest frame (without FCS) that can be sent.
pub const MAX_FRAME: usize = MAX_LEN / BLOCK * DATA - 2;

/// The check bytes of up to 8 bytes. This code counts from the other end: the last check byte is the first the common
/// coder gives, and the first data byte the last it takes.
pub(crate) fn parity(data: &[u8]) -> [u8; DATA] {
    let mut back = [0; DATA];
    back.iter_mut().zip(data.iter().rev()).for_each(|(b, d)| *b = *d);
    let mut parity = [0; DATA];
    rs::mpsk().encode(&back[..data.len()], &mut parity);
    parity.reverse();
    parity
}

/// Puts check bytes and the data behind them right; how many bytes were wrong.
fn correct(block: &mut [u8]) -> Option<usize> {
    let mut full = [0; rs::N];
    let pad = rs::N - block.len();
    full[pad..].iter_mut().zip(block.iter().rev()).for_each(|(f, b)| *f = *b);
    let mut at = [0; rs::MAX_ROOTS];
    let wrong = rs::mpsk().decode(&mut full, &mut at)?;
    if at[..wrong].iter().any(|&a| (a as usize) < pad) {
        return None;
    }
    block.iter_mut().rev().zip(&full[pad..]).for_each(|(b, f)| *b = *f);
    Some(wrong)
}

/// Scrambles, and undoes it.
fn scramble(data: &mut [u8]) {
    let mut reg = 0x1ffu16;
    for b in data {
        for i in 0..8 {
            *b ^= ((reg & 1) << i) as u8;
            reg = (reg << 4 ^ reg << 8) & 0x200 | reg >> 1;
        }
    }
}

/// The order the bytes of `len` go in: the first of each block, then the second of each…
fn order(len: usize) -> impl Iterator<Item = usize> {
    (0..BLOCK).flat_map(move |i| (i..len).step_by(BLOCK))
}

/// What goes out for a frame (with its FCS): bytes, the lowest bit first. The bits go to the four carriers in turn, the
/// lowest carrier first.
pub fn encode(frame: &[u8]) -> Vec<u8> {
    let line: Vec<u8> = frame.chunks(DATA).flat_map(|c| parity(c).into_iter().chain(c.iter().copied())).collect();
    let mut body: Vec<u8> = order(line.len()).map(|i| line[i]).collect();
    scramble(&mut body);
    let mut out = vec![FLAG, FLAG, (line.len() >> 8) as u8, line.len() as u8];
    out.extend(ax25::fcs(&out).to_be_bytes());
    out.extend(parity(&out));
    out.extend(body);
    out
}

/// The frame in a body as received, and how many bytes were put right. None if its FCS is wrong.
fn decode(mut body: Vec<u8>) -> Option<(Vec<u8>, usize)> {
    scramble(&mut body);
    let len = body.len();
    let mut line = vec![0; len];
    order(len).zip(&body).for_each(|(i, b)| line[i] = *b);
    let (mut frame, mut corrected, mut bad) = (Vec::new(), 0, false);
    for block in line.chunks_mut(BLOCK) {
        match correct(block) {
            Some(n) => corrected += n,
            None => bad = true,
        }
        frame.extend(block.iter().skip(DATA));
    }
    let ok = |f: &Vec<u8>| f.len() >= crate::fx25::MIN_RAW && ax25::fcs_ok(f);
    if !bad && ok(&frame) {
        return Some((frame, corrected));
    }

    // As the original sends it: data first, its check bytes no use; and a stray byte in the middle when the last block
    // is a short one, in place of the last check byte.
    let (blocks, rest) = (len.div_ceil(BLOCK), len % BLOCK);
    if rest != 0 {
        body.remove((rest * blocks + blocks - 1).min(len - 1));
    }
    line.fill(0);
    order(len).zip(&body).for_each(|(i, b)| line[i] = *b);
    let frame: Vec<u8> = line.chunks(BLOCK).flat_map(|b| &b[..b.len().saturating_sub(DATA)]).copied().collect();
    ok(&frame).then_some((frame, 0))
}

/// How long a body a header announces, if it is one (put right if need be).
fn header(h: &[u8; HEADER_LEN]) -> Option<usize> {
    let read = |h: &[u8]| {
        let len = u16::from_be_bytes([h[2], h[3]]) as usize & MAX_LEN;
        (h[..2] == [FLAG, FLAG] && ax25::fcs(&h[..4]).to_be_bytes() == h[4..6] && len > 0).then_some(len)
    };
    read(h).or_else(|| {
        let mut block = [&h[HEADER..], &h[..HEADER]].concat();
        correct(&mut block)?;
        read(&block[DATA..])
    })
}

/// A receiver of this framing for one stream of bits (the four carriers' in turn).
#[derive(Clone, Default)]
pub struct Decoder {
    /// The last 112 bits, the newest highest.
    last: u128,
    /// The body being received, and its length (0: looking for a header).
    body: Vec<u8>,
    want: usize,
    byte: u8,
    bits: u8,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder::default()
    }

    /// Whether a frame is being received (the channel is in use then).
    pub fn loading(&self) -> bool {
        self.want != 0
    }

    /// The next bit. A frame when it completes one: with its FCS, which is right, and how many bytes were put right.
    pub fn push_bit(&mut self, bit: bool) -> Option<(Vec<u8>, usize)> {
        if self.want == 0 {
            self.last = self.last >> 1 | (bit as u128) << (HEADER_LEN * 8 - 1);
            // both flags, up to four of their bits wrong
            if ((self.last as u16) ^ 0x7e7e).count_ones() <= 4 {
                let bytes = self.last.to_le_bytes();
                if let Some(len) = bytes.first_chunk().and_then(header) {
                    self.want = len;
                    self.body.clear();
                    self.bits = 0;
                }
            }
            return None;
        }
        self.byte = self.byte >> 1 | (bit as u8) << 7;
        self.bits += 1;
        if self.bits < 8 {
            return None;
        }
        self.bits = 0;
        self.body.push(self.byte);
        if self.body.len() < self.want {
            return None;
        }
        self.want = 0;
        self.last = 0;
        decode(std::mem::take(&mut self.body))
    }
}
