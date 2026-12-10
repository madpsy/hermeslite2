//! Channel symbols: the codeword's bits as tone numbers, with the sync arrays between.
//!
//! FT8 (genft8.f90): 79 symbols of 8 tones, three 7x7 Costas arrays (symbols 0-6, 36-42, 72-78) around 58 data
//! symbols of three Gray-coded bits each. FT4 (genft4.f90): 103 symbols of 4 tones, four 4-symbol sync arrays
//! (0-3, 33-36, 66-69, 99-102) around 87 data symbols of two Gray-coded bits; the message bits are first XORed with
//! a fixed pattern (rvec) so that a run of zeros does not send one tone throughout.

use crate::ldpc::{K77, codeword};

/// FT8's channel symbols.
pub const FT8_SYMBOLS: usize = 79;
/// FT8's data symbols.
pub const FT8_DATA_SYMBOLS: usize = 58;
/// FT4's channel symbols.
pub const FT4_SYMBOLS: usize = 103;
/// FT4's data symbols.
pub const FT4_DATA_SYMBOLS: usize = 87;

/// FT8's Costas array.
pub const FT8_COSTAS: [u8; 7] = [3, 1, 4, 0, 6, 5, 2];
/// FT8's Gray code: three bits (first most significant) to a tone.
const FT8_GRAY: [u8; 8] = [0, 1, 3, 2, 5, 6, 4, 7];

/// FT4's four sync arrays.
pub const FT4_SYNC: [[u8; 4]; 4] = [[0, 1, 3, 2], [1, 0, 2, 3], [2, 3, 1, 0], [3, 2, 0, 1]];
/// FT4's scrambling pattern, XORed onto the 77 message bits before the CRC.
pub const FT4_RVEC: [u8; K77] = [
    0, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0, 0, 1, 1, 0, 1, 1, 0, 1, 0, 0, 1, 0, 1, 1, 0, 0,
    0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 1, 1, 1, 1, 0, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0, 1, 1, 1, 1, 1, 0, 0, 0, 1, 0,
    1,
];
/// FT4's Gray code: two bits (first most significant) to a tone.
const FT4_GRAY: [u8; 4] = [0, 1, 3, 2];

/// FT8's 79 tones (0..7) for 77 message bits (get_ft8_tones_from_77bits).
pub fn ft8_tones(msg77: &[u8; K77]) -> [u8; FT8_SYMBOLS] {
    let cw = codeword(msg77);
    let mut t = [0u8; FT8_SYMBOLS];
    for (i, &c) in FT8_COSTAS.iter().enumerate() {
        t[i] = c;
        t[36 + i] = c;
        t[72 + i] = c;
    }
    for j in 0..FT8_DATA_SYMBOLS {
        let k = if j < 29 { 7 + j } else { 14 + j };
        let b = &cw[3 * j..3 * j + 3];
        t[k] = FT8_GRAY[(b[0] * 4 + b[1] * 2 + b[2]) as usize];
    }
    t
}

/// FT4's 103 tones (0..3) for 77 message bits (get_ft4_tones_from_77bits): the bits scrambled with
/// [`FT4_RVEC`] first.
pub fn ft4_tones(msg77: &[u8; K77]) -> [u8; FT4_SYMBOLS] {
    let mut m = *msg77;
    for (b, r) in m.iter_mut().zip(FT4_RVEC) {
        *b = (*b + r) % 2;
    }
    let cw = codeword(&m);
    let mut t = [0u8; FT4_SYMBOLS];
    for (s, sync) in FT4_SYNC.iter().enumerate() {
        t[33 * s..33 * s + 4].copy_from_slice(sync);
    }
    for j in 0..FT4_DATA_SYMBOLS {
        let k = 4 + j + 4 * (j / 29);
        t[k] = FT4_GRAY[(2 * cw[2 * j] + cw[2 * j + 1]) as usize];
    }
    t
}
