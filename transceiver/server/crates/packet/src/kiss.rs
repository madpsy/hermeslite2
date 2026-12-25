//! KISS framing (Chepponis & Karn, 1987): what a host program and a TNC say to each other over a stream, here a TCP
//! connection.

use crate::ax25;

pub const FEND: u8 = 0xc0;
pub const FESC: u8 = 0xdb;
pub const TFEND: u8 = 0xdc;
pub const TFESC: u8 = 0xdd;

/// The low nibble of a KISS frame's first byte.
pub const DATA: u8 = 0;
/// A data frame with two bytes to be sent back once it has been on the air.
pub const ACKMODE: u8 = 12;

/// The longest there is: the command, the two bytes of ACKMODE and a frame.
const MAX: usize = 3 + ax25::MAX_FRAME;

/// One KISS frame: its port (0–15), command and what follows, unescaped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub port: u8,
    pub command: u8,
    pub data: Vec<u8>,
}

/// A KISS frame as bytes for the stream, FENDs round it.
pub fn encode(port: u8, command: u8, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 8);
    out.push(FEND);
    // (the first byte too: port 12's is a FEND. The original has ports 0 to 3 only, and puts an ACKMODE frame's two
    // bytes in as they are, a FEND among them ending the reply early)
    for &b in [port << 4 | command & 15].iter().chain(data) {
        match b {
            FEND => out.extend([FESC, TFEND]),
            FESC => out.extend([FESC, TFESC]),
            _ => out.push(b),
        }
    }
    out.push(FEND);
    out
}

/// A connection's incoming bytes made into frames.
///
/// The original counts escaped bytes and drops a frame of 350 or more, which a full-length one with some FENDs in it
/// comes to; here a frame may have [`ax25::MAX_FRAME`] bytes, whatever they are. What is longer is dropped whole.
#[derive(Default)]
pub struct Decoder {
    /// The frame so far, unescaped, its command first.
    frame: Vec<u8>,
    escaped: bool,
    too_long: bool,
}

impl Decoder {
    /// More of the stream; the frames it completes.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Frame> {
        let mut frames = Vec::new();
        for &b in bytes {
            let b = match (std::mem::take(&mut self.escaped), b) {
                (_, FEND) => {
                    if let (Some((&c, data)), false) = (self.frame.split_first(), self.too_long) {
                        frames.push(Frame { port: c >> 4, command: c & 15, data: data.to_vec() });
                    }
                    self.frame.clear();
                    self.too_long = false;
                    continue;
                }
                (false, FESC) => {
                    self.escaped = true;
                    continue;
                }
                (true, TFEND) => FEND,
                (true, TFESC) => FESC,
                // (an escape of anything else: that, as the original takes it)
                (_, b) => b,
            };
            if self.frame.len() < MAX {
                self.frame.push(b);
            } else {
                self.too_long = true;
            }
        }
        frames
    }
}
