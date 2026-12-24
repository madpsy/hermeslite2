//! FST4's code, LDPC (240,101): 77 message bits with a 24-bit CRC; and FST4W's, (240,74), 50 bits with the same CRC. To
//! encode only (encode240_101.f90, encode240_74.f90, get_crc24.f90): the receivers are the page's (web/fst4).

use crate::tables::{GEN_74, GEN_101};
use std::sync::LazyLock;

/// Code bits in a transmission of either.
pub const N: usize = 240;

/// get_crc24: the remainder of `bits` by x^24 + x^10 + x^9 + x^6 + x^4 + x^3 + x + 1. Its last 24 zero: the CRC to send;
/// the CRC in them: 0 if it's right.
pub fn crc24(bits: &[u8]) -> u32 {
    const POLY: u32 = 0x0100_065B;
    let mut r = 0u32;
    for &b in bits {
        r = (r << 1) | b as u32;
        if r & (1 << 24) != 0 {
            r ^= POLY;
        }
    }
    r
}

/// `K` information bits: the message and its CRC.
fn with_crc<const K: usize>(msg: &[u8]) -> [u8; K] {
    let mut m = [0u8; K];
    m[..K - 24].copy_from_slice(msg);
    let c = crc24(&m);
    for (i, b) in m[K - 24..].iter_mut().enumerate() {
        *b = (c >> (23 - i)) as u8 & 1;
    }
    m
}

/// An FST4 message (77 bits, already scrambled) and its CRC.
pub fn add_crc_101(msg: &[u8; 77]) -> [u8; 101] {
    with_crc(msg)
}

/// An FST4W message (50 bits) and its CRC.
pub fn add_crc_74(msg: &[u8; 50]) -> [u8; 74] {
    with_crc(msg)
}

/// A code's parity bits, each the message bits its row of `table` (hex, most significant bit first) marks, summed.
struct Code(Vec<Vec<bool>>);

impl Code {
    fn new(k: usize, table: &[&str]) -> Code {
        let bit = |row: &str, i: usize| {
            (row.as_bytes()[i / 4] as char).to_digit(16).expect("a hex digit") >> (3 - i % 4) & 1 != 0
        };
        Code(table.iter().map(|row| (0..k).map(|i| bit(row, i)).collect()).collect())
    }

    /// The message's bits, then the parity bits.
    fn encode(&self, msg: &[u8]) -> [u8; N] {
        let mut cw = [0; N];
        cw[..msg.len()].copy_from_slice(msg);
        for (p, row) in cw[msg.len()..].iter_mut().zip(&self.0) {
            *p = row.iter().zip(msg).filter(|(on, _)| **on).fold(0, |s, (_, &b)| s ^ b);
        }
        cw
    }
}

static CODE_101: LazyLock<Code> = LazyLock::new(|| Code::new(101, &GEN_101));
static CODE_74: LazyLock<Code> = LazyLock::new(|| Code::new(74, &GEN_74));

/// encode240_101.
pub fn encode_101(msg: &[u8; 101]) -> [u8; N] {
    CODE_101.encode(msg)
}

/// encode240_74.
pub fn encode_74(msg: &[u8; 74]) -> [u8; N] {
    CODE_74.encode(msg)
}
