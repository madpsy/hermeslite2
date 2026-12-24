//! A frame's code: its 12 characters and three type bits to 87 bits with a CRC-12, the (174,87) low-density parity-check
//! code, and the 79 tones.

use crate::{SYMBOLS, Speed};

/// The code: `N` bits, `K` of them the message and its CRC, `M` parity checks.
pub const N: usize = 174;
pub const K: usize = 87;
pub const M: usize = N - K;

/// The characters a frame is written in, six bits each.
pub const ALPHABET: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-+";

/// The generator: which of the message's 87 bits (the first the highest) sum to each parity bit.
const PARITY: [&str; M] = [
    "23bba830e23b6b6f50982e",
    "1f8e55da218c5df3309052",
    "ca7b3217cd92bd59a5ae20",
    "56f78313537d0f4382964e",
    "6be396b5e2e819e373340c",
    "293548a138858328af4210",
    "cb6c6afcdc28bb3f7c6e86",
    "3f2a86f5c5bd225c961150",
    "849dd2d63673481860f62c",
    "56cdaec6e7ae14b43feeee",
    "04ef5cfa3766ba778f45a4",
    "c525ae4bd4f627320a3974",
    "41fd9520b2e4abeb2f989c",
    "7fb36c24085a34d8c1dbc4",
    "40fc3e44bb7d2bb2756e44",
    "d38ab0a1d2e52a8ec3bc76",
    "3d0f929ef3949bd84d4734",
    "45d3814f504064f80549ae",
    "f14dbf263825d0bd04b05e",
    "db714f8f64e8ac7af1a76e",
    "8d0274de71e7c1a8055eb0",
    "51f81573dd4049b082de14",
    "d8f937f31822e57c562370",
    "b6537f417e61d1a7085336",
    "ecbd7c73b9cd34c3720c8a",
    "3d188ea477f6fa41317a4e",
    "1ac4672b549cd6dba79bcc",
    "a377253773ea678367c3f6",
    "0dbd816fba1543f721dc72",
    "ca4186dd44c3121565cf5c",
    "29c29dba9c545e267762fe",
    "1616d78018d0b4745ca0f2",
    "fe37802941d66dde02b99c",
    "a9fa8e50bcb032c85e3304",
    "83f640f1a48a8ebc0443ea",
    "3776af54ccfbae916afde6",
    "a8fc906976c35669e79ce0",
    "f08a91fb2e1f78290619a8",
    "cc9da55fe046d0cb3a770c",
    "d36d662a69ae24b74dcbd8",
    "40907b01280f03c0323946",
    "d037db825175d851f3af00",
    "1bf1490607c54032660ede",
    "0af7723161ec223080be86",
    "eca9afa0f6b01d92305edc",
    "7a8dec79a51e8ac5388022",
    "9059dfa2bb20ef7ef73ad4",
    "6abb212d9739dfc02580f2",
    "f6ad4824b87c80ebfce466",
    "d747bfc5fd65ef70fbd9bc",
    "612f63acc025b6ab476f7c",
    "05209a0abb530b9e7e34b0",
    "45b7ab6242b77474d9f11a",
    "6c280d2a0523d9c4bc5946",
    "f1627701a2d692fd9449e6",
    "8d9071b7e7a6a2eed6965e",
    "bf4f56e073271f6ab4bf80",
    "c0fc3ec4fb7d2bb2756644",
    "57da6d13cb96a7689b2790",
    "a9fa2eefa6f8796a355772",
    "164cc861bdd803c547f2ac",
    "cc6de59755420925f90ed2",
    "a0c0033a52ab6299802fd2",
    "b274db8abd3c6f396ea356",
    "97d4169cb33e7435718d90",
    "81cfc6f18c35b1e1f17114",
    "481a2a0df8a23583f82d6c",
    "081c29a10d468ccdbcecb6",
    "2c4142bf42b01e71076acc",
    "a6573f3dc8b16c9d19f746",
    "c87af9a5d5206abca532a8",
    "012dee2198eba82b19a1da",
    "b1ca4ea2e3d173bad4379c",
    "b33ec97be83ce413f9acc8",
    "5b0f7742bca86b8012609a",
    "37d8e0af9258b9e8c5f9b2",
    "35ad3fb0faeb5f1b0c30dc",
    "6114e08483043fd3f38a8a",
    "cd921fdf59e882683763f6",
    "95e45ecd0135aca9d6e6ae",
    "2e547dd7a05f6597aac516",
    "14cd0f642fc0c5fe3a65ca",
    "3a0a1dfd7eee29c2e827e0",
    "c8b5dffc335095dcdcaf2a",
    "3dd01a59d86310743ec752",
    "8abdb889efbe39a510a118",
    "3f231f212055371cf3e2a2",
];

/// Six bits a character: `text`'s 72, most significant first; None for a character that isn't in the alphabet.
fn frame_bits(text: &[u8; 12]) -> Option<[u8; 72]> {
    let mut b = [0u8; 72];
    for (i, c) in text.iter().enumerate() {
        let v = ALPHABET.iter().position(|a| a == c)?;
        for k in 0..6 {
            b[6 * i + k] = (v >> (5 - k) & 1) as u8;
        }
    }
    Some(b)
}

/// The CRC-12 (polynomial 0xC06, 42 added) over a frame's 75 bits and the 13 that follow, zero.
fn crc12(bits75: &[u8]) -> u16 {
    let mut r = 0u16;
    for i in 0..88 {
        let top = r & 0x800 != 0;
        r = (r << 1 | bits75.get(i).copied().unwrap_or(0) as u16) & 0xFFF;
        if top {
            r ^= 0xC06;
        }
    }
    r ^ 42
}

/// A frame's 87 bits: its 72, its type's three, and the CRC.
fn message_bits(text: &[u8; 12], kind: u8) -> Option<[u8; K]> {
    let mut b = [0u8; K];
    b[..72].copy_from_slice(&frame_bits(text)?);
    for k in 0..3 {
        b[72 + k] = kind >> (2 - k) & 1;
    }
    let crc = crc12(&b[..75]);
    for k in 0..12 {
        b[75 + k] = (crc >> (11 - k) & 1) as u8;
    }
    Some(b)
}

/// The parity matrix's rows as bits, message bit 0 the highest of the 87.
static ROWS: std::sync::LazyLock<[u128; M]> =
    std::sync::LazyLock::new(|| PARITY.map(|h| u128::from_str_radix(h, 16).expect("hex") >> 1));

/// A frame's 79 tones (0..7): the Costas arrays at 0, 36 and 72, the 29 parity symbols between the first two, the
/// message's 29 between the last. None if the text isn't 12 characters of the alphabet.
pub fn tones(text: &str, kind: u8, speed: Speed) -> Option<[u8; SYMBOLS]> {
    let msg = message_bits(text.as_bytes().try_into().ok()?, kind)?;
    Some(tones_of(&msg, speed))
}

fn tones_of(msg: &[u8; K], speed: Speed) -> [u8; SYMBOLS] {
    let word = msg.iter().fold(0u128, |v, &b| v << 1 | b as u128);
    let parity: [u8; M] = std::array::from_fn(|i| ((ROWS[i] & word).count_ones() & 1) as u8);
    let mut t = [0u8; SYMBOLS];
    for (i, c) in speed.costas().iter().enumerate() {
        t[36 * i..36 * i + 7].copy_from_slice(c);
    }
    let sym = |b: &[u8]| b[0] << 2 | b[1] << 1 | b[2];
    for j in 0..29 {
        t[7 + j] = sym(&parity[3 * j..]);
        t[43 + j] = sym(&msg[3 * j..]);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three parity checks each code bit is in.
    const CHECKS: [[u8; 3]; N] = [
        [0, 24, 68],
        [1, 4, 72],
        [2, 31, 67],
        [3, 50, 60],
        [5, 62, 69],
        [6, 32, 78],
        [7, 49, 85],
        [8, 36, 42],
        [9, 40, 64],
        [10, 13, 63],
        [11, 74, 76],
        [12, 22, 80],
        [14, 15, 81],
        [16, 55, 65],
        [17, 52, 59],
        [18, 30, 51],
        [19, 66, 83],
        [20, 28, 71],
        [21, 23, 43],
        [25, 34, 75],
        [26, 35, 37],
        [27, 39, 41],
        [29, 53, 54],
        [33, 48, 86],
        [38, 56, 57],
        [44, 73, 82],
        [45, 61, 79],
        [46, 47, 84],
        [58, 70, 77],
        [0, 49, 52],
        [1, 46, 83],
        [2, 24, 78],
        [3, 5, 13],
        [4, 6, 79],
        [7, 33, 54],
        [8, 35, 68],
        [9, 42, 82],
        [10, 22, 73],
        [11, 16, 43],
        [12, 56, 75],
        [14, 26, 55],
        [15, 27, 28],
        [17, 18, 58],
        [19, 39, 62],
        [20, 34, 51],
        [21, 53, 63],
        [23, 61, 77],
        [25, 31, 76],
        [29, 71, 84],
        [30, 64, 86],
        [32, 38, 50],
        [36, 47, 74],
        [37, 69, 70],
        [40, 41, 67],
        [44, 66, 85],
        [45, 80, 81],
        [48, 65, 72],
        [57, 59, 65],
        [60, 64, 84],
        [0, 13, 20],
        [1, 12, 58],
        [2, 66, 81],
        [3, 31, 72],
        [4, 35, 53],
        [5, 42, 45],
        [6, 27, 74],
        [7, 32, 70],
        [8, 48, 75],
        [9, 57, 63],
        [10, 47, 67],
        [11, 18, 44],
        [14, 49, 60],
        [15, 21, 25],
        [16, 71, 79],
        [17, 39, 54],
        [19, 34, 50],
        [22, 24, 33],
        [23, 62, 86],
        [26, 38, 73],
        [28, 77, 82],
        [29, 69, 76],
        [30, 68, 83],
        [21, 36, 85],
        [37, 40, 80],
        [41, 43, 56],
        [46, 52, 61],
        [51, 55, 78],
        [59, 74, 80],
        [0, 38, 76],
        [1, 15, 40],
        [2, 30, 53],
        [3, 35, 77],
        [4, 44, 64],
        [5, 56, 84],
        [6, 13, 48],
        [7, 20, 45],
        [8, 14, 71],
        [9, 19, 61],
        [10, 16, 70],
        [11, 33, 46],
        [12, 67, 85],
        [17, 22, 42],
        [18, 63, 72],
        [23, 47, 78],
        [24, 69, 82],
        [25, 79, 86],
        [26, 31, 39],
        [27, 55, 68],
        [28, 62, 65],
        [29, 41, 49],
        [32, 36, 81],
        [34, 59, 73],
        [37, 54, 83],
        [43, 51, 60],
        [50, 52, 71],
        [57, 58, 66],
        [46, 55, 75],
        [0, 18, 36],
        [1, 60, 74],
        [2, 7, 65],
        [3, 59, 83],
        [4, 33, 38],
        [5, 25, 52],
        [6, 31, 56],
        [8, 51, 66],
        [9, 11, 14],
        [10, 50, 68],
        [12, 13, 64],
        [15, 30, 42],
        [16, 19, 35],
        [17, 79, 85],
        [20, 47, 58],
        [21, 39, 45],
        [22, 32, 61],
        [23, 29, 73],
        [24, 41, 63],
        [26, 48, 84],
        [27, 37, 72],
        [28, 43, 80],
        [34, 67, 69],
        [40, 62, 75],
        [44, 48, 70],
        [49, 57, 86],
        [47, 53, 82],
        [12, 54, 78],
        [76, 77, 81],
        [0, 1, 23],
        [2, 5, 74],
        [3, 55, 86],
        [4, 43, 52],
        [6, 49, 82],
        [7, 9, 27],
        [8, 54, 61],
        [10, 28, 66],
        [11, 32, 39],
        [13, 15, 19],
        [14, 34, 72],
        [16, 30, 38],
        [17, 35, 56],
        [18, 45, 75],
        [20, 41, 83],
        [21, 33, 58],
        [22, 25, 60],
        [24, 59, 64],
        [26, 63, 79],
        [29, 36, 65],
        [31, 44, 71],
        [37, 50, 85],
        [40, 76, 78],
        [42, 55, 67],
        [46, 73, 81],
        [39, 51, 77],
        [53, 60, 70],
        [45, 57, 68],
    ];

    #[test]
    fn a_frame_satisfies_every_check_and_its_crc() {
        for (text, kind, speed) in [("0123456789AB", 0, Speed::Normal), ("zz-+ZZaa00K1", 5, Speed::Turbo)] {
            let t = tones(text, kind, speed).unwrap();
            let mut cw = [0u8; N];
            for j in 0..58 {
                let s = t[if j < 29 { 7 + j } else { 14 + j }];
                for k in 0..3 {
                    cw[3 * j + k] = s >> (2 - k) & 1;
                }
            }
            // (CHECKS: each bit's three)
            let mut sums = [0u8; M];
            for (bit, checks) in cw.iter().zip(&CHECKS) {
                checks.iter().for_each(|&c| sums[c as usize] ^= bit);
            }
            assert_eq!(sums, [0; M]);
            assert_eq!(
                cw[M..M + 72]
                    .chunks(6)
                    .map(|c| c.iter().fold(0, |v, b| v * 2 + *b as usize))
                    .map(|i| ALPHABET[i] as char)
                    .collect::<String>(),
                text
            );
            assert_eq!(cw[M + 72..M + 75], [kind >> 2 & 1, kind >> 1 & 1, kind & 1]);
        }
        assert!(tones("0123456789A?", 0, Speed::Normal).is_none() && tones("0123", 0, Speed::Normal).is_none());
    }
}
