//! FT8 and FT4 encoders, bit for bit WSJT-X's: a typed message to its 77 bits ([`Packer`]), the bits to tones
//! ([`ft8_tones`], [`ft4_tones`]: CRC-14 and the (174,91) LDPC code, [`ldpc`]) and the tones to audio
//! ([`ft8_wave`], [`ft4_wave`]).
//!
//! ```
//! let mut packer = ft::Packer::new();
//! let p = packer.pack("CQ K1ABC FN42").unwrap();
//! assert_eq!((p.i3, p.n3, p.sent.as_str()), (1, 0, "CQ K1ABC FN42"));
//! let audio = ft::ft8_wave(&ft::ft8_tones(&p.bits), 1500.0, 48000);
//! assert_eq!(audio.len(), 79 * 7680);
//! ```
//!
//! Derived from WSJT-X (lib/77bit/packjt77.f90 and its grammar and schema, lib/ft8/genft8.f90, encode174_91.f90,
//! gen_ft8wave.f90, lib/ft4/genft4.f90, gen_ft4wave.f90, lib/gfsk_pulse.f90 at commit 567ad29ce), copyright Joe
//! Taylor, K1JT, Steven Franke, K9AN, and the WSJT-X developers, under the GNU GPL v3; and so is this. The
//! packing is checked against a line-for-line C++ translation of that code on every message type.

pub mod ldpc;
mod pack;
mod tones;
mod wave;

pub use ldpc::{add_crc14, codeword, crc14, crc14_ok, encode174_91};
pub use pack::{PackError, Packed, Packer, pack28, unpack28};
pub use tones::{
    FT4_DATA_SYMBOLS, FT4_RVEC, FT4_SYMBOLS, FT4_SYNC, FT8_COSTAS, FT8_DATA_SYMBOLS, FT8_SYMBOLS, ft4_tones, ft8_tones,
};
pub use wave::{FT4_BT, FT8_BT, ft4_samples_per_symbol, ft4_wave, ft8_samples_per_symbol, ft8_wave, gfsk_pulse};

/// FT8's samples per symbol at 12 kHz (0.16 s symbols).
pub const FT8_NSPS: usize = 1920;
/// FT4's samples per symbol at 12 kHz (0.048 s symbols).
pub const FT4_NSPS: usize = 576;
/// FT8's tone spacing, Hz (the symbol rate: 8 tones span 50 Hz).
pub const FT8_TONE_SPACING: f32 = 6.25;
/// FT4's tone spacing, Hz (12000/576: 4 tones span 83.3 Hz).
pub const FT4_TONE_SPACING: f32 = 12000.0 / 576.0;
/// FT8's transmission, s (79 symbols).
pub const FT8_DURATION: f32 = 12.64;
/// FT4's transmission, s (103 symbols and the two ramp symbols).
pub const FT4_DURATION: f32 = 5.04;
/// FT8's T/R period, s.
pub const FT8_PERIOD: f32 = 15.0;
/// FT4's T/R period, s.
pub const FT4_PERIOD: f32 = 7.5;

/// The mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Ft8,
    Ft4,
}

impl Mode {
    /// Channel symbols (79, 103).
    pub const fn symbols(self) -> usize {
        match self {
            Mode::Ft8 => FT8_SYMBOLS,
            Mode::Ft4 => FT4_SYMBOLS,
        }
    }

    /// Tones (8, 4).
    pub const fn tones(self) -> usize {
        match self {
            Mode::Ft8 => 8,
            Mode::Ft4 => 4,
        }
    }

    /// Tone spacing, Hz.
    pub const fn tone_spacing(self) -> f32 {
        match self {
            Mode::Ft8 => FT8_TONE_SPACING,
            Mode::Ft4 => FT4_TONE_SPACING,
        }
    }

    /// The transmission's length, s.
    pub const fn duration(self) -> f32 {
        match self {
            Mode::Ft8 => FT8_DURATION,
            Mode::Ft4 => FT4_DURATION,
        }
    }

    /// The T/R period, s.
    pub const fn period(self) -> f32 {
        match self {
            Mode::Ft8 => FT8_PERIOD,
            Mode::Ft4 => FT4_PERIOD,
        }
    }

    /// Samples per symbol at a sample rate; None unless whole.
    pub fn samples_per_symbol(self, sample_rate: u32) -> Option<usize> {
        match self {
            Mode::Ft8 => ft8_samples_per_symbol(sample_rate),
            Mode::Ft4 => ft4_samples_per_symbol(sample_rate),
        }
    }

    /// The tones for 77 message bits (FT4's scrambled first, as it sends them).
    pub fn tones_for(self, msg77: &[u8; 77]) -> Vec<u8> {
        match self {
            Mode::Ft8 => ft8_tones(msg77).to_vec(),
            Mode::Ft4 => ft4_tones(msg77).to_vec(),
        }
    }

    /// The waveform for 77 message bits: tone 0 at `f0_hz`, amplitude 1 (`ft8_wave`, `ft4_wave`).
    ///
    /// Panics unless the sample rate gives whole samples per symbol.
    pub fn wave(self, msg77: &[u8; 77], f0_hz: f32, sample_rate: u32) -> Vec<f32> {
        match self {
            Mode::Ft8 => ft8_wave(&ft8_tones(msg77), f0_hz, sample_rate),
            Mode::Ft4 => ft4_wave(&ft4_tones(msg77), f0_hz, sample_rate),
        }
    }
}
