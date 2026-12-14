//! The error control both modes share: a 14-bit CRC on the 77 message bits (91 bits), then the (174,91) LDPC code's
//! 83 parity bits. WSJT-X's lib/ft8/encode174_91.f90, get_crc14.f90, lib/crc14.cpp and the generator matrix of
//! ldpc_174_91_c_generator.f90.
//!
//! Bits are one per byte, 0 or 1, most significant first, as WSJT-X's arrays hold them.

/// Message bits.
pub const K77: usize = 77;
/// Message and CRC bits.
pub const K91: usize = 91;
/// Codeword bits.
pub const N174: usize = 174;

/// The generator matrix, 83 rows of 91 columns in hex (the last digit's low bit is padding).
const GEN_HEX: [&str; 83] = [
    "8329ce11bf31eaf509f27fc",
    "761c264e25c259335493132",
    "dc265902fb277c6410a1bdc",
    "1b3f417858cd2dd33ec7f62",
    "09fda4fee04195fd034783a",
    "077cccc11b8873ed5c3d48a",
    "29b62afe3ca036f4fe1a9da",
    "6054faf5f35d96d3b0c8c3e",
    "e20798e4310eed27884ae90",
    "775c9c08e80e26ddae56318",
    "b0b811028c2bf997213487c",
    "18a0c9231fc60adf5c5ea32",
    "76471e8302a0721e01b12b8",
    "ffbccb80ca8341fafb47b2e",
    "66a72a158f9325a2bf67170",
    "c4243689fe85b1c51363a18",
    "0dff739414d1a1b34b1c270",
    "15b48830636c8b99894972e",
    "29a89c0d3de81d665489b0e",
    "4f126f37fa51cbe61bd6b94",
    "99c47239d0d97d3c84e0940",
    "1919b75119765621bb4f1e8",
    "09db12d731faee0b86df6b8",
    "488fc33df43fbdeea4eafb4",
    "827423ee40b675f756eb5fe",
    "abe197c484cb74757144a9a",
    "2b500e4bc0ec5a6d2bdbdd0",
    "c474aa53d70218761669360",
    "8eba1a13db3390bd6718cec",
    "753844673a27782cc42012e",
    "06ff83a145c37035a5c1268",
    "3b37417858cc2dd33ec3f62",
    "9a4a5a28ee17ca9c324842c",
    "bc29f465309c977e89610a4",
    "2663ae6ddf8b5ce2bb29488",
    "46f231efe457034c1814418",
    "3fb2ce85abe9b0c72e06fbe",
    "de87481f282c153971a0a2e",
    "fcd7ccf23c69fa99bba1412",
    "f0261447e9490ca8e474cec",
    "4410115818196f95cdd7012",
    "088fc31df4bfbde2a4eafb4",
    "b8fef1b6307729fb0a078c0",
    "5afea7acccb77bbc9d99a90",
    "49a7016ac653f65ecdc9076",
    "1944d085be4e7da8d6cc7d0",
    "251f62adc4032f0ee714002",
    "56471f8702a0721e00b12b8",
    "2b8e4923f2dd51e2d537fa0",
    "6b550a40a66f4755de95c26",
    "a18ad28d4e27fe92a4f6c84",
    "10c2e586388cb82a3d80758",
    "ef34a41817ee02133db2eb0",
    "7e9c0c54325a9c15836e000",
    "3693e572d1fde4cdf079e86",
    "bfb2cec5abe1b0c72e07fbe",
    "7ee18230c583cccc57d4b08",
    "a066cb2fedafc9f52664126",
    "bb23725abc47cc5f4cc4cd2",
    "ded9dba3bee40c59b5609b4",
    "d9a7016ac653e6decdc9036",
    "9ad46aed5f707f280ab5fc4",
    "e5921c77822587316d7d3c2",
    "4f14da8242a8b86dca73352",
    "8b8b507ad467d4441df770e",
    "22831c9cf1169467ad04b68",
    "213b838fe2ae54c38ee7180",
    "5d926b6dd71f085181a4e12",
    "66ab79d4b29ee6e69509e56",
    "958148682d748a38dd68baa",
    "b8ce020cf069c32a723ab14",
    "f4331d6d461607e95752746",
    "6da23ba424b9596133cf9c8",
    "a636bcbc7b30c5fbeae67fe",
    "5cb0d86a07df654a9089a20",
    "f11f106848780fc9ecdd80a",
    "1fbb5364fb8d2c9d730d5ba",
    "fcb86bc70a50c9d02a5d034",
    "a534433029eac15f322e34c",
    "c989d9c7c3d3b8c55d75130",
    "7bb38b2f0186d46643ae962",
    "2644ebadeb44b9467d1f42c",
    "608cc857594bfbb55d69600",
];

/// The rows as 91-bit numbers, column 1 the most significant (bit 90).
const GEN: [u128; 83] = {
    let mut g = [0u128; 83];
    let mut i = 0;
    while i < 83 {
        let s = GEN_HEX[i].as_bytes();
        let mut v = 0u128;
        let mut j = 0;
        while j < 23 {
            let c = s[j];
            let d = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => panic!("generator digit"),
            };
            v = (v << 4) | d as u128;
            j += 1;
        }
        g[i] = v >> 1;
        i += 1;
    }
    g
};

/// The CRC of a bit sequence: augmented (the register starts at zero and the message is followed by the zeros that
/// flush it), polynomial 0x2757 (x^14 implied), no reflection or final XOR. boost::augmented_crc<14, 0x2757>, as
/// WSJT-X uses.
fn crc14_of(bits: impl Iterator<Item = u8>) -> u16 {
    let mut rem: u16 = 0;
    for b in bits {
        let top = (rem >> 13) & 1;
        rem = ((rem << 1) | (b & 1) as u16) & 0x3fff;
        if top != 0 {
            rem ^= 0x2757;
        }
    }
    rem
}

/// The 14-bit CRC FT8 and FT4 send: of the 77 message bits followed by 19 zeros (the twelve bytes
/// encode174_91 hands to crc14).
pub fn crc14(msg77: &[u8; K77]) -> u16 {
    crc14_of(msg77.iter().copied().chain(std::iter::repeat_n(0, 96 - K77)))
}

/// The 77 message bits and their CRC (bits 78..91, most significant first).
pub fn add_crc14(msg77: &[u8; K77]) -> [u8; K91] {
    let mut m = [0u8; K91];
    m[..K77].copy_from_slice(msg77);
    let crc = crc14(msg77);
    for b in 0..14 {
        m[K77 + b] = ((crc >> (13 - b)) & 1) as u8;
    }
    m
}

/// Whether a 91-bit message's CRC is right (a decoder's check).
pub fn crc14_ok(msg91: &[u8; K91]) -> bool {
    let msg77: &[u8; K77] = msg91[..K77].try_into().unwrap();
    add_crc14(msg77)[K77..] == msg91[K77..]
}

/// The (174,91) codeword: the 91 bits, then the 83 parity bits (encode174_91_nocrc).
pub fn encode174_91(msg91: &[u8; K91]) -> [u8; N174] {
    let mut m = 0u128;
    for &b in msg91 {
        m = (m << 1) | (b & 1) as u128;
    }
    let mut cw = [0u8; N174];
    cw[..K91].copy_from_slice(msg91);
    for (i, row) in GEN.iter().enumerate() {
        cw[K91 + i] = ((row & m).count_ones() & 1) as u8;
    }
    cw
}

/// The codeword of 77 message bits: CRC added, then encoded (encode174_91).
pub fn codeword(msg77: &[u8; K77]) -> [u8; N174] {
    encode174_91(&add_crc14(msg77))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// get_crc14.f90's bitwise long division, against which the byte-wise CRC above is checked: the decoder's form,
    /// zero over the message, five zeros and the CRC.
    fn get_crc14(mc: &[u8]) -> u16 {
        const P: [u8; 15] = [1, 1, 0, 0, 1, 1, 1, 0, 1, 0, 1, 0, 1, 1, 1];
        let mut r = [0u8; 15];
        r.copy_from_slice(&mc[..15]);
        for i in 0..=mc.len() - 15 {
            r[14] = mc[i + 14];
            let r1 = r[0];
            for j in 0..15 {
                r[j] = (r[j] + r1 * P[j]) % 2;
            }
            r.rotate_left(1);
        }
        r[..14].iter().fold(0, |a, &b| 2 * a + b as u16)
    }

    #[test]
    fn crc_forms_agree() {
        let mut x = 0x1234_5678_9abc_def0u64;
        for _ in 0..200 {
            let mut m = [0u8; K77];
            for b in m.iter_mut() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *b = (x & 1) as u8;
            }
            let m91 = add_crc14(&m);
            assert!(crc14_ok(&m91));
            let mut m96 = [0u8; 96];
            m96[..77].copy_from_slice(&m);
            m96[82..].copy_from_slice(&m91[77..]);
            assert_eq!(get_crc14(&m96), 0);
            let mut bad = m91;
            bad[5] ^= 1;
            assert!(!crc14_ok(&bad));
        }
    }

    #[test]
    fn parity_checks_hold() {
        // Each codeword of a unit message is the generator's column: the parity bits of message bit c are column c.
        for c in 0..K91 {
            let mut m = [0u8; K91];
            m[c] = 1;
            let cw = encode174_91(&m);
            for (i, row) in GEN.iter().enumerate() {
                assert_eq!(cw[K91 + i] as u128, (row >> (90 - c)) & 1);
            }
        }
    }
}
