//! What each demodulator looks for besides plain HDLC: FX.25 and IL2P.

use super::Settings;
use super::found::{FEC, Found, Kind, Marks, PLAIN};
use super::modes::Keying;
use crate::{Fx25, Il2p, fx25, il2p};

pub struct Framing {
    pub fx25: Option<fx25::Decoder>,
    pub il2p: Option<Il2pRx>,
    /// No HDLC then.
    pub only_il2p: bool,
    /// Raw frames kept to repair repeats.
    pub memory: usize,
    pub recovery: bool,
}

impl Framing {
    pub fn new(s: &Settings, keying: Keying) -> Framing {
        Framing {
            // The original sends FX.25 with AFSK and BPSK, but looks for it in AFSK alone.
            fx25: (s.fx25 != Fx25::Off && matches!(keying, Keying::Fsk | Keying::Bpsk)).then(fx25::Decoder::new),
            il2p: (s.il2p != Il2p::Off).then(|| Il2pRx::new(s.il2p_crc, s.il2p_keep, keying)),
            only_il2p: s.il2p == Il2p::Only,
            memory: s.memory as usize,
            recovery: s.bit_recovery,
        }
    }
}

pub struct Il2pRx {
    rx: il2p::Decoder,
    /// Frames whose CRC is wrong, too.
    keep: bool,
    /// PSK: between two of its phases, and how far this frame's symbols have been off them (radians, summed).
    step: Option<f32>,
    off: f32,
    n: u32,
}

impl Il2pRx {
    fn new(crc: bool, keep: bool, keying: Keying) -> Il2pRx {
        let states = match keying {
            Keying::Fsk | Keying::Mpsk => None,
            Keying::Bpsk => Some(2.0),
            Keying::Qpsk => Some(4.0),
            Keying::Pi4Qpsk | Keying::Psk8 => Some(8.0),
        };
        let step = states.map(|n| (2.0 * std::f64::consts::PI / n) as f32);
        Il2pRx { rx: il2p::Decoder::new(crc), keep, step, off: 0.0, n: 0 }
    }

    /// A bit as demodulated, NRZI not undone; `phase`: its symbol's.
    pub fn bit(&mut self, bit: bool, phase: Option<f32>, marks: &mut Marks, found: &mut Found) {
        if let (Some(p), Some(step), false) = (phase, self.step, self.rx.searching()) {
            // (as many as the original keeps)
            if self.n < 4090 {
                self.off += (p - (p / step).round() * step).abs();
                self.n += 1;
            }
        }
        let got = self.rx.push_bit(bit);
        if self.rx.synced() {
            (self.off, self.n) = (0.0, 0);
        }
        let Some(f) = got else { return };
        let bad = f.crc_ok == Some(false);
        if bad && !self.keep {
            return;
        }
        marks.got(if f.corrected > 0 { FEC } else { PLAIN });
        // SMUpdatePhaseConstellation
        let quality = self.step.map(|step| {
            if self.n == 0 { 0 } else { (100.0 - 200.0 * (self.off / self.n as f32) / step).max(0.0) as u8 }
        });
        found.add(&f.data, Kind::Il2p { corrected: f.corrected, quality, bad });
    }
}
