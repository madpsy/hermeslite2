//! FX.25: an AX.25 frame, flags, bit stuffing and all, put in a Reed-Solomon block behind a 64-bit tag that says which
//! block it is. A receiver that knows nothing of it finds the plain frame inside.

use crate::{ax25, rs};

/// The tags, and the block (whole, and its check bytes) each stands for. Bit 0 goes first.
pub(crate) const TAGS: [(u64, u8, u8); 11] = [
    (0xB74D_B7DF_8A53_2F3E, 255, 16),
    (0x26FF_60A6_00CC_8FDE, 144, 16),
    (0xC7DC_0508_F3D9_B09E, 80, 16),
    (0x8F05_6EB4_3696_60EE, 48, 16),
    (0x6E26_0B1A_C583_5FAE, 255, 32),
    (0xFF94_DC63_4F1C_FF4E, 160, 32),
    (0x1EB7_B9CD_BC09_C00E, 96, 32),
    (0xDBF8_69BD_2DBB_1776, 64, 32),
    (0x3ADB_0C13_DEAE_2836, 255, 64),
    (0xAB69_DB6A_5431_88D6, 192, 64),
    (0x4A4A_BEC4_A724_B796, 128, 64),
];

/// The ones that are sent, biggest first (tag, and the most bits of frame).
const SENT: [(usize, usize); 6] = [(0, 1912), (4, 1784), (8, 1528), (5, 1024), (2, 512), (3, 256)];

/// How many of a tag's bits may be wrong.
const TAG_ERRORS: u32 = 8;

const FLAG: u8 = 0x7e;

/// The shortest frame there is any point in looking at, with its FCS.
pub(crate) const MIN_RAW: usize = 8;

/// Bits put into bytes, the first one lowest.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    count: usize,
}

impl Bits {
    fn push(&mut self, bit: bool) {
        if self.count.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if bit {
            self.bytes[self.count / 8] |= 1 << (self.count % 8);
        }
        self.count += 1;
    }

    fn flag(&mut self) {
        (0..8).for_each(|i| self.push(FLAG >> i & 1 != 0));
    }
}

/// What goes out for a frame (with its FCS), without NRZI: bytes, the lowest bit first, and how many bits of them.
/// A frame too long for a block (or too short to be worth one) goes as plain HDLC between two flags, and then the bits
/// need not fill the last byte.
pub fn encode(frame: &[u8]) -> (Vec<u8>, usize) {
    let mut b = Bits::default();
    b.flag();
    let mut ones = 0;
    for byte in frame {
        for i in 0..8 {
            let bit = byte >> i & 1 != 0;
            b.push(bit);
            ones = if bit { ones + 1 } else { 0 };
            if ones == 5 {
                b.push(false);
                ones = 0;
            }
        }
    }
    b.flag();
    if !(168..=1912).contains(&b.count) {
        return (b.bytes, b.count);
    }

    // the smallest block it goes in, flags to its end
    let &(tag, room) = SENT.iter().rfind(|t| b.count <= t.1).unwrap_or(&SENT[0]);
    let (tag, _, roots) = TAGS[tag];
    for i in 0..room - b.count {
        b.push(FLAG >> (i % 8) & 1 != 0);
    }
    let mut block = [0; rs::N];
    block[..b.bytes.len()].copy_from_slice(&b.bytes);
    let mut parity = [0; rs::MAX_ROOTS];
    let parity = &mut parity[..roots as usize];
    if let Some(rs) = rs::fx25(parity.len()) {
        rs.encode(&block[..rs::N - parity.len()], parity);
    }
    let out = [&tag.to_le_bytes(), &b.bytes[..], parity].concat();
    let bits = out.len() * 8;
    (out, bits)
}

/// The frame (its FCS still on it, not looked at) in a block as received: its data, then `roots` check bytes. None if it
/// has too many errors to put right.
pub fn decode(received: &[u8], roots: usize) -> Option<Vec<u8>> {
    let rs = rs::fx25(roots)?;
    let len = received.len().checked_sub(roots)?;
    if received.len() > rs::N {
        return None;
    }
    let mut block = [0; rs::N];
    block[..len].copy_from_slice(&received[..len]);
    block[rs::N - roots..].copy_from_slice(&received[len..]);
    rs.decode(&mut block, &mut [0; rs::MAX_ROOTS])?;

    // HDLC out of the block: what's between two flags, a whole number of bytes. (Loading starts with the first one bit
    // as well as with a flag, as the original's does; the opening flag then starts it again.)
    let (mut stream, mut loading) = (0u8, false);
    let (mut byte, mut bits, mut ones) = (0u8, 0, 0);
    let mut data = Vec::new();
    for i in 0..len * 8 {
        let bit = block[i / 8] >> (i % 8) & 1;
        stream = stream >> 1 | bit << 7;
        if stream & FLAG == FLAG && loading {
            loading = false;
            if bits == 6 && !data.is_empty() {
                return Some(data);
            }
        }
        if loading {
            if ones == 5 {
                ones = 0;
            } else {
                ones = if bit != 0 { ones + 1 } else { 0 };
                byte = byte >> 1 | bit << 7;
                bits += 1;
            }
            if bits == 8 {
                data.push(byte);
                bits = 0;
            }
        }
        if stream != 0 && !loading {
            loading = true;
            (bits, ones) = (0, 0);
            data.clear();
        }
    }
    Some(data)
}

/// The block a tag stands for (its length and check bytes), some of its bits being allowed to be wrong. (Its lowest bit
/// isn't compared: it is zero in all of them.)
pub(crate) fn tag_block(tag: u64) -> Option<(u8, u8)> {
    TAGS.iter().find(|t| ((tag & !1) ^ t.0).count_ones() <= TAG_ERRORS).map(|t| (t.1, t.2))
}

/// A receiver of FX.25 for one stream of bits.
#[derive(Clone, Default)]
pub struct Decoder {
    tag: u64,
    /// The block being received: its length and check bytes (zero when looking for a tag).
    size: u8,
    roots: u8,
    data: Vec<u8>,
    byte: u8,
    bits: u8,
    synced: bool,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder::default()
    }

    /// The next bit, NRZI already undone. A frame when it completes one whose FCS is right: with that FCS, which is
    /// what the original compares when several demodulators hear the same frame.
    pub fn push_bit(&mut self, bit: bool) -> Option<Vec<u8>> {
        self.synced = false;
        if self.size == 0 {
            self.tag = self.tag >> 1 | (bit as u64) << 63;
            if let Some((size, roots)) = tag_block(self.tag) {
                (self.size, self.roots) = (size, roots);
                self.data.clear();
                self.bits = 0;
                self.synced = true;
            }
            return None;
        }
        self.byte = self.byte >> 1 | (bit as u8) << 7;
        self.bits += 1;
        if self.bits < 8 {
            return None;
        }
        self.bits = 0;
        self.data.push(self.byte);
        if self.data.len() < self.size as usize {
            return None;
        }
        self.size = 0;
        decode(&self.data, self.roots as usize).filter(|f| f.len() >= MIN_RAW && ax25::fcs_ok(f))
    }

    /// Whether the last bit completed a tag (where the original measures the signal's frequency).
    pub fn synced(&self) -> bool {
        self.synced
    }

    /// Whether a block is being received.
    pub fn loading(&self) -> bool {
        self.size != 0
    }

    /// Back to looking for a tag: another demodulator has the frame.
    pub fn cancel(&mut self) {
        self.size = 0;
    }
}
