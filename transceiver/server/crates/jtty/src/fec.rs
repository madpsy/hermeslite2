//! A frame's tones: WSJT-X's lib/jtty/tbcc.f90 (encode_crc12, tbcc_encode with the profile
//! JTTY_TBCC_PROFILE_1167_1545_80F) and genjtty.f90 (genjtty_frames).
//!
//! The 34 payload bits and a CRC-12 (polynomial 0x80F) make 46 information bits, coded by a tail-biting rate-1/2
//! convolutional code of constraint length 10 (generators 1167 and 1545 octal, the register preloaded with the last
//! nine information bits); each pair of coded bits is a tone by the Gray mapping 00, 01, 11, 10 → 0, 1, 2, 3. The
//! frame's 59 tones are the 13 sync tones, then those 46.

use crate::codec::Frame;

pub const PAYLOAD_BITS: usize = 34;
pub const CRC_BITS: usize = 12;
/// Information bits: the payload and its CRC (TOTAL_K).
pub const INFO_BITS: usize = PAYLOAD_BITS + CRC_BITS;
pub const SYNC_SYMBOLS: usize = 13;
pub const CODED_SYMBOLS: usize = INFO_BITS;
pub const FRAME_SYMBOLS: usize = SYNC_SYMBOLS + CODED_SYMBOLS;
/// The sync tones (is13).
pub const SYNC: [u8; SYNC_SYMBOLS] = [0, 2, 2, 3, 0, 0, 3, 2, 1, 3, 1, 2, 0];

const NU: u32 = 9;
const STATE_COUNT: u32 = 1 << NU;
const REGISTER_MASK: u32 = 0x3FF;
const G0: u32 = 0o1167;
const G1: u32 = 0o1545;
const OUTER_POLYNOMIAL: u32 = 0x80F;
const OUTER_TOP_BIT: u32 = 0x800;
const OUTER_MASK: u32 = 0xFFF;

fn payload_bits(f: Frame) -> [u32; PAYLOAD_BITS] {
    std::array::from_fn(|i| ((f >> (PAYLOAD_BITS - 1 - i)) & 1) as u32)
}

/// encode_crc12: the payload and its CRC-12, most significant first.
pub fn info_bits(f: Frame) -> [u32; INFO_BITS] {
    let p = payload_bits(f);
    let mut out = [0u32; INFO_BITS];
    out[..PAYLOAD_BITS].copy_from_slice(&p);
    let mut crc = 0u32;
    for &b in &p {
        crc ^= b << (CRC_BITS - 1);
        crc = if crc & OUTER_TOP_BIT != 0 { (crc << 1) ^ OUTER_POLYNOMIAL } else { crc << 1 };
        crc &= OUTER_MASK;
    }
    for i in 0..CRC_BITS {
        out[PAYLOAD_BITS + i] = (crc >> (CRC_BITS - 1 - i)) & 1;
    }
    out
}

/// tbcc_encode: the 46 coded tones.
pub fn coded_tones(f: Frame) -> [u8; CODED_SYMBOLS] {
    let info = info_bits(f);
    let mut state = 0u32;
    for &b in &info[INFO_BITS - NU as usize..] {
        state = ((state << 1) | b) & (STATE_COUNT - 1);
    }
    let mut tones = [0u8; CODED_SYMBOLS];
    for (t, &b) in tones.iter_mut().zip(&info) {
        let reg = ((state << 1) | b) & REGISTER_MASK;
        let b0 = (reg & G0).count_ones() & 1;
        let b1 = (reg & G1).count_ones() & 1;
        state = ((state << 1) | b) & (STATE_COUNT - 1);
        *t = match (b0, b1) {
            (0, 0) => 0,
            (0, 1) => 1,
            (1, 1) => 2,
            _ => 3,
        };
    }
    tones
}

/// genjtty_frames: the tones of the frames, one after another (59 each).
pub fn tones(frames: &[Frame]) -> Vec<u8> {
    let mut v = Vec::with_capacity(frames.len() * FRAME_SYMBOLS);
    for &f in frames {
        v.extend_from_slice(&SYNC);
        v.extend_from_slice(&coded_tones(f));
    }
    v
}
