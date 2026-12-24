//! FST4 and FST4W, WSJT-X's modes for the long wave and medium wave bands and weak HF paths: FST4 for contacts (FT8's
//! 77-bit messages), FST4W for beacons (WSPR's). A message to its bits ([`Packer`]), the bits to tones ([`tones`],
//! [`tones_wspr`]: a 24-bit CRC and an LDPC code, [`ldpc`]), the tones to audio ([`Wave`]). The
//! receivers are the page's (web/fst4).
//!
//! ```
//! use fst4::{Packer, Period, Wave};
//! let p = Packer::new().pack("CQ K1ABC FN42").unwrap();
//! let audio = Wave::new(fst4::tones(&p.bits), Period::S60, 1500.0, 12_000).collect();
//! assert_eq!(audio.len(), 160 * 3888);
//! ```
//!
//! Derived from WSJT-X (lib/fst4, lib/fst4_decode.f90, lib/77bit/packjt77.f90 and its grammar and schema, at commit
//! 567ad29ce), copyright Steven Franke, K9AN, Joe Taylor, K1JT, and the WSJT-X developers, under the GNU GPL v3; and
//! so is this.

pub mod ldpc;
mod pack;
mod tables;
mod wave;

pub use pack::{PackError, Packed, Packer};
pub use wave::{RVEC, SYMBOLS, Wave, tones, tones_wspr};

/// A transmit/receive period, UTC slots of that length from midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Period {
    S15,
    S30,
    S60,
    S120,
    S300,
    S900,
    S1800,
}

impl Period {
    pub const ALL: [Period; 7] =
        [Period::S15, Period::S30, Period::S60, Period::S120, Period::S300, Period::S900, Period::S1800];

    pub fn from_seconds(s: u32) -> Option<Period> {
        Period::ALL.into_iter().find(|p| p.seconds() == s)
    }

    pub const fn seconds(self) -> u32 {
        match self {
            Period::S15 => 15,
            Period::S30 => 30,
            Period::S60 => 60,
            Period::S120 => 120,
            Period::S300 => 300,
            Period::S900 => 900,
            Period::S1800 => 1800,
        }
    }

    /// Samples a symbol at 12 kHz.
    pub const fn nsps(self) -> usize {
        match self {
            Period::S15 => 720,
            Period::S30 => 1680,
            Period::S60 => 3888,
            Period::S120 => 8200,
            Period::S300 => 21_504,
            Period::S900 => 66_560,
            Period::S1800 => 134_400,
        }
    }

    /// The symbol rate, and the tones' spacing: Hz.
    pub fn baud(self) -> f64 {
        12_000.0 / self.nsps() as f64
    }

    /// How long a transmission is, s.
    pub fn duration(self) -> f64 {
        (SYMBOLS * self.nsps()) as f64 / 12_000.0
    }

    /// Where in the period a transmission starts (WSJT-X's modulator: 1 s in; half of that in the 15 s one).
    pub const fn start_ms(self) -> u32 {
        match self {
            Period::S15 => 500,
            _ => 1_000,
        }
    }
}
