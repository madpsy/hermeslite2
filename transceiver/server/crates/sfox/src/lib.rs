//! SuperFox reception: WSJT-X's DXpedition mode in which the Fox answers up to nine hounds in one constant-envelope
//! signal. The hounds send ordinary FT8; only the Fox's side is here, and only to be received.
//!
//! The signal: 151 symbols of 1024 samples at 12 kHz, each one of 129 tones 11.71875 Hz apart. The lowest, at 750 Hz, is
//! the sync tone, sent in 24 of them; the other 128 are the 7-bit symbols of the code ([`code`]). It starts half a second
//! into the even 15 s periods. A frame is 47 symbols of message ([`msg`]) and 3 of check ([`crc`]).

pub mod abi;
pub mod code;
pub mod crc;
pub mod msg;
pub mod others;
pub mod rx;
