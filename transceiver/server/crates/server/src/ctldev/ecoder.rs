//! The Expert Electronics E-Coder panel's reports, read as the page reads them (web/src/engine/ecoder.ts; the test
//! vectors are both's): 17 bytes, no report ID; bytes 1..3 a 24-bit word of switches (bits 1..14 the keys, 16..18 the
//! knobs' pushes, 19 the footswitch, 20 the paddle's dash, 21 its dot); byte 13 the dial's pulses, bytes 14..16 the
//! knobs' detents (signed). Its output report is one byte: the LEDs and the backlight. Never a feature report: one
//! wedged its firmware until it was plugged in again.

pub const VENDOR: u16 = 0x1fc9;
pub const PRODUCT: u16 = 0x0003;
pub const USAGE_PAGE: u16 = 0xff00;
pub const REPORT_LEN: usize = 17;

pub const FOOT: u32 = 1 << 19;
pub const DASH: u32 = 1 << 20;
pub const DOT: u32 = 1 << 21;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub word: u32,
    pub dial: i8,
    pub knobs: [i8; 3],
}

impl Report {
    /// Anything turned (a report worth passing on even with no switch changed).
    pub fn turned(&self) -> bool {
        self.dial != 0 || self.knobs.iter().any(|&k| k != 0)
    }
}

pub fn parse(b: &[u8]) -> Option<Report> {
    if b.len() < REPORT_LEN {
        return None;
    }
    Some(Report {
        word: b[1] as u32 | (b[2] as u32) << 8 | (b[3] as u32) << 16,
        dial: b[13] as i8,
        knobs: [b[14] as i8, b[15] as i8, b[16] as i8],
    })
}

/// The report with switches cleared (those the server keys from itself).
pub fn strip(b: &[u8], mask: u32) -> Vec<u8> {
    let mut v = b[..REPORT_LEN.min(b.len())].to_vec();
    for (i, byte) in v.iter_mut().enumerate().skip(1).take(3) {
        *byte &= !((mask >> (8 * (i - 1))) as u8);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Vector {
        name: String,
        hex: String,
        word: u32,
        dial: i8,
        knobs: [i8; 3],
    }

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn reads_the_vectors_the_page_reads() {
        let v: Vec<Vector> =
            serde_json::from_str(include_str!("../../../../../web/src/engine/ecoder.vectors.json")).unwrap();
        assert!(v.len() >= 10);
        for t in v {
            assert_eq!(
                parse(&bytes(&t.hex)),
                Some(Report {
                    word: t.word,
                    dial: t.dial,
                    knobs: t.knobs
                }),
                "{}",
                t.name
            );
        }
        assert_eq!(parse(&[0xff; 16]), None);
    }

    #[test]
    fn strips_the_switches_the_server_keys_from() {
        // Button 1, the footswitch and the dot, the dial +3.
        let mut b = vec![0u8; 17];
        b[0] = 0xff;
        b[1] = 0x02;
        b[3] = 0x28;
        b[13] = 3;
        let s = strip(&b, FOOT | DOT | DASH);
        assert_eq!(
            parse(&s),
            Some(Report {
                word: 0x2,
                dial: 3,
                knobs: [0; 3]
            })
        );
        assert!(parse(&s).unwrap().turned());
        assert_eq!(strip(&b, 0), b);
    }
}
