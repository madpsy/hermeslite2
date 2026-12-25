//! ARDOP packet: AX.25 frames in ARDOP's packet frames (version 2's), one frame to each, 12 kHz, always about 1500 Hz.
//!
//! A frame is a two-tone leader (its last symbol's phase says where it ends), the frame type in 4FSK at 50 Bd, a header
//! in 4FSK at 100 Bd that says which of thirteen data modes follows and how long it is, and the data: 4FSK, 4PSK, 8PSK
//! or 16QAM at 100 Bd on 1 to 10 carriers, each carrier's share a Reed-Solomon block of its own.
//!
//! Only packet frames are here, not ARDOP's own connections, FEC protocol or identification.
//!
//! What the original does of the thirteen modes, and what is done here:
//! - 0, 1, 2, 4, 5, 10, 12: the same, sample for sample.
//! - 3, 7, 11 (8PSK): the original sends 4PSK symbols, which its receiver, listening for 8PSK, can't read. 8PSK is sent
//!   here, and the original reads it.
//! - 6, 7, 8 (four carriers): the original's transmitter has no such case, so its first carrier and level are whatever was
//!   on the stack. They are sent where its receiver listens, and it reads them.
//! - 9 (4FSK on four carriers): the original has it in neither its transmitter (which stops after the header) nor its
//!   receiver (commented out). It is sent here where those comments would have listened; only this program reads it.
//!
//! The original's receiver hasn't room for the longest frames; it reads those of up to, in bytes: mode 1: 135, 2: 142,
//! 3: 212, 4: 290, 5: 214, 6: 284, 7: 424, 8: 556, 10: about 650; 0, 11 and 12: all (measured). Longer ones only this
//! program reads.

mod rs;
mod rx;
#[cfg(test)]
mod tests;
mod tx;

pub(crate) use rx::Receiver;
pub(crate) use tx::Tx;

/// The original's π, of single precision and a digit short: every phase and coefficient depends on it.
#[allow(clippy::approx_constant)]
const PI: f32 = 3.1415926;

/// The frame types used: a packet's header, and its data (never sent as a type of its own: it is in the data's CRC).
const HEADER: u8 = 0x3a;
const DATA: u8 = 0x3b;
/// What a session's number is when there's no session; the type is sent a second time combined with it.
const NO_SESSION: u8 = 0x3f;

/// A header's block: a length, two bytes, CRC, two check bytes.
const HEADER_DATA: usize = 2;
const HEADER_RS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Modulation {
    Fsk4,
    Psk4,
    Psk8,
    Qam16,
}

/// A data mode: how it is modulated, on how many carriers.
#[derive(Clone, Copy, Debug)]
struct Mode {
    name: &'static str,
    modulation: Modulation,
    carriers: usize,
    /// Whether it needs the transmitter's wide filter.
    wide: bool,
}

const MODES: [Mode; 13] = {
    use Modulation::*;
    const fn m(name: &'static str, modulation: Modulation, carriers: usize, wide: bool) -> Mode {
        Mode { name, modulation, carriers, wide }
    }
    [
        m("4PSK/200", Psk4, 1, false),
        m("4FSK/500", Fsk4, 1, false),
        m("4PSK/500", Psk4, 2, false),
        m("8PSK/500", Psk8, 2, false),
        m("16QAM/500", Qam16, 2, false),
        m("4FSK/1000", Fsk4, 2, true),
        m("4PSK/1000", Psk4, 4, true),
        m("8PSK/1000", Psk8, 4, true),
        m("16QAM/1000", Qam16, 4, true),
        m("4FSK/2000", Fsk4, 4, true),
        m("4PSK/2000", Psk4, 10, true),
        m("8PSK/2000", Psk8, 10, true),
        m("16QAM/2000", Qam16, 10, true),
    ]
};

/// How a frame of `len` bytes goes on a number of carriers: the data bytes and the check bytes of each. The sender
/// doesn't say: the receiver works it out the same way from the header.
fn share(len: usize, carriers: usize) -> (usize, usize) {
    let data = len.div_ceil(carriers);
    (data, ((data >> 2) + (data >> 2 & 1)).max(4))
}

/// A block's bytes on the air: a length, the data, the CRC, the check bytes.
fn block_len((data, rs): (usize, usize)) -> usize {
    data + 3 + rs
}

/// The longest frame a mode can carry: its header has ten bits for the length, and a Reed-Solomon block 255 bytes.
fn longest(carriers: usize) -> usize {
    (carriers * 202).min(1023)
}

/// ARDOP's CRC: a polynomial of 16 bits, but shifted as if it had 17, so not the CCITT's. The frame type is in its low byte.
fn crc(data: &[u8], kind: u8) -> [u8; 2] {
    let mut r = 0xffffu32;
    for i in 0..data.len() * 8 {
        let bit = data[i / 8] >> (7 - i % 8) & 1;
        r = (r << 1 | bit as u32) ^ if r & 0x8000 != 0 { 0x8810 } else { 0 };
        r &= 0xffff;
    }
    [(r >> 8) as u8, r as u8 ^ kind]
}

/// The two bits that go behind a frame type's three symbols.
fn type_parity(kind: u8) -> u8 {
    (3 ^ kind >> 4 ^ kind >> 2 ^ kind) & 3
}

/// A value of the original's tables of tones (ardopSampleArrays.c, which was made by a program not kept with it, whose
/// rounding no formula gives back for every value): the leader's 240; twelve tones of 240, 1100–1400, 1350–1650 and
/// 1600–1900 Hz; four of 120, 1350–1650 Hz; and eleven carriers' four phases of 120, 600–2400 Hz.
fn template(i: usize) -> i16 {
    const T: &[u8; 17_760] = include_bytes!("templates.s16");
    i16::from_le_bytes([T[2 * i], T[2 * i + 1]])
}
const FSK50: usize = 240;
const FSK100: usize = FSK50 + 12 * 240;
const QAM: usize = FSK100 + 4 * 120;
