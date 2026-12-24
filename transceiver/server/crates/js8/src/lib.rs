//! JS8, JS8Call's keyboard-to-keyboard weak-signal mode: typed text to frames of 72 bits and back ([`pack`], its word
//! list [`words`]), a frame to 79 tones ([`code`]: CRC-12 and the (174,87) LDPC code) and to audio ([`wave`]). The
//! receiver is the page's (web/js8).
//!
//! A message is as many frames as its text needs, sent one a period on one frequency, the first and last marked. Each
//! is 8-FSK of 79 symbols, 21 of them three 7-tone Costas arrays, as FT8 was before its 77-bit messages; the speeds
//! ([`Speed`]) differ in symbol length, period and (Normal alone keeps FT8's) Costas arrays.
//!
//! The messages are ported from JS8Call (varicode.cpp, jsc.cpp and its tables jsc_map.cpp and jsc_list.cpp,
//! decodedtext.cpp: copyright (C) 2018 Jordan Sherer, KN4CRD), under the GNU GPL v3; and so is this. The code's
//! numbers (its generator matrix, Costas arrays and CRC) are the mode's, as JS8Call's JS8.cpp has them (copyright (C)
//! 2025 Allan Bazinet, W6BAZ, from the Fortran of WSJT-X, copyright Joe Taylor, K1JT, and the WSJT-X developers).
//! Checked against JS8Call's own code (oracle/, tests/).

pub mod code;
pub mod pack;
mod scan;
mod wave;
pub mod words;

pub use pack::{Frame, Read};
pub use wave::wave;

/// The rate the mode is defined at, Hz.
pub const RX_RATE: usize = 12_000;
/// A frame's symbols.
pub const SYMBOLS: usize = 79;

/// JS8's speeds (JS8Call's submodes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Speed {
    Slow,
    Normal,
    Fast,
    Turbo,
    /// "JS8 60" in JS8Call 3, the first to send and decode it.
    Ultra,
}

impl Speed {
    pub const ALL: [Speed; 5] = [Speed::Slow, Speed::Normal, Speed::Fast, Speed::Turbo, Speed::Ultra];

    /// "slow", "normal", "fast", "turbo", "ultra".
    pub fn id(self) -> &'static str {
        match self {
            Speed::Slow => "slow",
            Speed::Normal => "normal",
            Speed::Fast => "fast",
            Speed::Turbo => "turbo",
            Speed::Ultra => "ultra",
        }
    }

    pub fn from_id(id: &str) -> Option<Speed> {
        Speed::ALL.into_iter().find(|s| s.id() == id)
    }

    /// JS8Call's number for it (Varicode::SubmodeType).
    pub fn submode(self) -> u32 {
        match self {
            Speed::Normal => 0,
            Speed::Fast => 1,
            Speed::Turbo => 2,
            Speed::Slow => 4,
            Speed::Ultra => 8,
        }
    }

    pub fn from_submode(n: u32) -> Option<Speed> {
        Speed::ALL.into_iter().find(|s| s.submode() == n)
    }

    /// Samples a symbol at 12 kHz.
    pub fn nsps(self) -> usize {
        match self {
            Speed::Slow => 3840,
            Speed::Normal => 1920,
            Speed::Fast => 1200,
            Speed::Turbo => 600,
            Speed::Ultra => 384,
        }
    }

    /// The period, s.
    pub fn period_s(self) -> u32 {
        match self {
            Speed::Slow => 30,
            Speed::Normal => 15,
            Speed::Fast => 10,
            Speed::Turbo => 6,
            Speed::Ultra => 4,
        }
    }

    /// Where in the period the signal starts, ms.
    pub fn start_ms(self) -> u32 {
        match self {
            Speed::Slow | Speed::Normal => 500,
            Speed::Fast => 200,
            Speed::Turbo | Speed::Ultra => 100,
        }
    }

    /// How long a frame is on the air, s.
    pub fn duration_s(self) -> f64 {
        (SYMBOLS * self.nsps()) as f64 / RX_RATE as f64
    }

    /// Hz between tones (the symbol rate).
    pub fn tone_spacing(self) -> f64 {
        RX_RATE as f64 / self.nsps() as f64
    }

    /// The Costas arrays at its frames' start, middle and end.
    pub fn costas(self) -> [[u8; 7]; 3] {
        if self == Speed::Normal {
            [[4, 2, 5, 6, 1, 3, 0]; 3]
        } else {
            [[0, 6, 2, 3, 5, 4, 1], [1, 5, 0, 2, 3, 6, 4], [2, 5, 0, 6, 4, 1, 3]]
        }
    }
}
