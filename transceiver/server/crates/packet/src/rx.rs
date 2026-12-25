//! The receiver.

mod bank;
mod bits;
mod dcd;
mod filter;
mod found;
mod framing;
mod fsk;
mod math;
mod modes;
mod mpsk;
mod psk;
#[cfg(test)]
mod tests;
mod timing;

use crate::{Fx25, Il2p, Modem};
use framing::Framing;

/// Pre-emphasis ahead of the demodulator (undoes a receiver's roll-off).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Emphasis {
    #[default]
    None = 0,
    Db6 = 1,
    Db12 = 2,
    /// All three at once, a demodulator each.
    All = 3,
}

/// With the original's own defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub modem: Modem,
    /// The signal's middle, Hz.
    pub hz: f32,
    /// Extra demodulators each side of the middle (0–8), and how far apart, Hz.
    pub pairs: u8,
    pub pair_hz: u16,
    pub emphasis: Emphasis,
    /// A frame whose check fails tried again with each doubtful bit turned over.
    pub bit_recovery: bool,
    /// How many raw frames are kept to repair repeats of one another (memory ARQ).
    pub memory: u16,
    pub fx25: Fx25,
    pub il2p: Il2p,
    pub il2p_crc: bool,
    /// IL2P: a frame whose CRC is wrong is given all the same (its `how` says "BADCRC").
    pub il2p_keep: bool,
    pub dcd_threshold: u16,
}

impl Settings {
    pub fn new(modem: Modem) -> Settings {
        Settings {
            modem,
            hz: 1700.0,
            pairs: 0,
            pair_hz: 30,
            emphasis: Emphasis::None,
            bit_recovery: false,
            memory: 200,
            fx25: Fx25::Receive,
            il2p: Il2p::Off,
            il2p_crc: false,
            il2p_keep: false,
            dcd_threshold: 40,
        }
    }
}

/// A frame received.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    /// The AX.25 frame, without its FCS.
    pub data: Vec<u8>,
    /// How it was got, as the original reports it (which demodulators, FX.25, IL2P and its corrections).
    pub how: String,
    /// The receiver's input samples up to the end of the block it came in.
    pub at: u64,
}

/// Where a PSK demodulator's symbols fall: phase (radians) and size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub phase: f32,
    pub mag: f32,
}

/// A demodulator of its own behind [`Receiver`] (ARDOP packet, G3RUH): blocks in, frames out.
pub(crate) trait Own: Send {
    /// One block of the original's 16-bit samples: 512 at 12 kHz, 2048 at 48 kHz (`Receiver` cuts and clips them).
    /// Each frame got in it: the AX.25 frame without its FCS, and how, as the original reports it ("ARDOP", "|][RUH…").
    /// Duplicates within a block are the implementation's to drop (as the original's detect_list does).
    fn block(&mut self, x: &[i16], out: &mut Vec<(Vec<u8>, String)>);
    /// Whether the channel is in use after the last block (its own DCD constants).
    fn busy(&self) -> bool;
}

/// The receivers with a demodulator of their own.
fn own(s: &Settings) -> Option<Box<dyn Own>> {
    match s.modem {
        Modem::Ardop => Some(Box::new(crate::ardop::Receiver::new(s))),
        Modem::Ruh4800 | Modem::Ruh9600 => Some(Box::new(crate::ruh::Receiver::new(s))),
        _ => None,
    }
}

/// The samples worked on at a time, at 12 kHz.
const BLOCK: usize = 512;

enum Kind {
    Bank(Box<bank::Bank>),
    Own(Box<dyn Own>, Vec<i16>),
    Nothing,
}

pub struct Receiver {
    s: Settings,
    kind: Kind,
    /// The block being filled: the original's 16-bit samples.
    x: Vec<f32>,
    n: usize,
    at: u64,
    heard: Vec<Heard>,
}

impl Receiver {
    pub fn new(s: Settings) -> Receiver {
        let kind = match (modes::Mode::of(s.modem), own(&s)) {
            (Some(m), _) => Kind::Bank(Box::new(bank::Bank::new(&s, m))),
            (_, Some(o)) => Kind::Own(o, Vec::new()),
            _ => Kind::Nothing,
        };
        let block = BLOCK * (s.modem.rate() / 12_000) as usize;
        Receiver { s, kind, x: vec![0.0; block], n: 0, at: 0, heard: Vec::new() }
    }

    pub fn settings(&self) -> &Settings {
        &self.s
    }

    /// Mono audio at the modem's rate, ±1; any number of samples.
    pub fn feed(&mut self, mut x: &[f32]) {
        while !x.is_empty() {
            let n = x.len().min(self.x.len() - self.n);
            for (o, x) in self.x[self.n..].iter_mut().zip(&x[..n]) {
                // (clipped; not a number: 0)
                *o = (x * 32768.0).round_ties_even() as i16 as f32;
            }
            self.n += n;
            x = &x[n..];
            if self.n == self.x.len() {
                self.n = 0;
                self.at += self.x.len() as u64;
                self.block();
            }
        }
    }

    fn block(&mut self) {
        match &mut self.kind {
            Kind::Bank(b) => {
                if let Some(x) = self.x.first_chunk() {
                    b.block(x, self.at, &mut self.heard);
                }
            }
            Kind::Own(o, x) => {
                x.clear();
                x.extend(self.x.iter().map(|&x| x as i16));
                let mut out = Vec::new();
                o.block(x, &mut out);
                self.heard.extend(out.into_iter().map(|(data, how)| Heard { data, how, at: self.at }));
            }
            Kind::Nothing => {}
        }
    }

    /// The frames since last asked, each once.
    pub fn take(&mut self) -> Vec<Heard> {
        std::mem::take(&mut self.heard)
    }

    /// Whether the channel is in use (data carrier detect).
    pub fn busy(&self) -> bool {
        match &self.kind {
            Kind::Bank(b) => b.busy,
            Kind::Own(o, _) => o.busy(),
            Kind::Nothing => false,
        }
    }

    /// The last block's symbols of the middle demodulator (PSK modems).
    pub fn points(&self) -> &[Point] {
        match &self.kind {
            Kind::Bank(b) => &b.points,
            _ => &[],
        }
    }
}
