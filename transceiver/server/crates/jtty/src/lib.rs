//! JTTY's encoder, bit for bit WSJT-X 3.3.0-beta13's: text to source atoms and 34-bit frames ([`pack`], [`codec`]),
//! segments and lines ([`text`]), the CRC-12 and tail-biting convolutional code to 4-FSK tones ([`fec`]), and the
//! tones to 4-GFSK audio ([`wave`]).
//!
//! JTTY is WSJT-X's keyboard-to-keyboard mode: frames of 59 symbols at 31.25 baud (1.888 s), 13 of sync and 46
//! coded, back to back for as long as the transmitter is keyed, each carrying a callsign action, a typed exchange
//! or five characters; the end-of-message flag marks a message's last.
//!
//! Derived from WSJT-X 3.3.0-beta13 (lib/jtty/jtty_source_codec.f90, jtty_mod.f90, genjtty.f90, tbcc.f90,
//! jtty_tbcc_code_profile.f90, JttyTransmit.cpp, JttyUnicode.cpp, gen_jttywave.f90, lib/chkcall.f90,
//! lib/77bit/packjt77_grammar.f90), copyright Joe Taylor, K1JT, and the WSJT-X developers, under the GNU GPL v3; and
//! so is this. Checked against WSJT-X's own functions (oracle/, tests/data/oracle.txt).

pub mod codec;
pub mod fec;
pub mod pack;
pub mod plan;
pub mod text;
pub mod tx;
pub mod wave;

pub use codec::{Atom, Frame, frame_string};
pub use pack::{MAX_FRAMES, Profile};
pub use text::{Encoded, Segment, encode};

/// JTTY's symbol rate (12000/384).
pub const BAUD: f64 = 31.25;
/// Samples per symbol at 12 kHz.
pub const NSPS_12K: usize = 384;
/// Samples per symbol at `rate` (384 at 12 kHz, 1536 at 48 kHz), as renderTransmitTones' 384*rate/12000.
pub fn samples_per_symbol(rate: u32) -> usize {
    NSPS_12K * rate as usize / 12000
}

/// Samples per frame at `rate` (59 symbols).
pub fn samples_per_frame(rate: u32) -> usize {
    fec::FRAME_SYMBOLS * samples_per_symbol(rate)
}

/// gen_jttywave as renderTransmitTones calls it: the tones' waveform at `rate`, tone 0 at `f0_hz`, amplitude 1,
/// ramped an eighth of a symbol at either end (one segment's audio).
pub fn wave(tones: &[u8], f0_hz: f32, rate: u32) -> Vec<f32> {
    wave::gen_wave(tones, samples_per_symbol(rate), f0_hz, rate as f32)
}

/// renderTransmitTones' 16-bit samples (wave × 32767, clamped, rounded half away from zero).
pub fn pcm16(wave: &[f32]) -> Vec<i16> {
    wave.iter().map(|&w| (w * 32767.0).clamp(-32768.0, 32767.0).round() as i16).collect()
}
