//! What the original sets for each modem (sm_main.c's init_* and get_filter_values, make_core_INTR).

use crate::Modem;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keying {
    Fsk,
    Bpsk,
    /// Quarter turns.
    Qpsk,
    /// Quarter turns, and an eighth.
    Pi4Qpsk,
    Psk8,
    /// Four BPSK carriers.
    Mpsk,
}

#[derive(Clone, Copy, Debug)]
pub struct Mode {
    pub keying: Keying,
    pub baud: i32,
    pub shift: i32,
    /// The band-pass's whole width and the low-pass's, Hz.
    pub band: f32,
    pub low: f32,
    /// Samples made of each ahead of the decision (one in this many kept, for MPSK), and their filter's width, Hz.
    pub times: usize,
    pub smooth: f32,
    /// QPSK: the two bits of each quarter turn (0, 90, 180, −90), first the higher.
    pub dibits: [u8; 4],
}

const PLAIN: [u8; 4] = [0, 1, 2, 3];
const V26: [u8; 4] = [3, 2, 0, 1];

impl Mode {
    /// None: a modem with a receiver of its own.
    pub fn of(m: Modem) -> Option<Mode> {
        use Keying::*;
        let (keying, baud, shift, band, low, times, smooth, dibits) = match m {
            Modem::Afsk300 => (Fsk, 300, 200, 500, 155, 1, 6000, PLAIN),
            Modem::Afsk600 => (Fsk, 600, 450, 800, 325, 2, 3000, PLAIN),
            Modem::Afsk1200 => (Fsk, 1200, 1000, 1400, 650, 4, 1500, PLAIN),
            Modem::Afsk2400 => (Fsk, 2400, 1805, 2800, 1400, 8, 750, PLAIN),
            Modem::Bpsk300 => (Bpsk, 300, 300, 600, 200, 1, 6000, PLAIN),
            Modem::Bpsk600 => (Bpsk, 600, 600, 1200, 400, 2, 3000, PLAIN),
            Modem::Bpsk1200 => (Bpsk, 1200, 1200, 2400, 900, 4, 1500, PLAIN),
            Modem::Bpsk2400 => (Bpsk, 2400, 2400, 2800, 1800, 8, 750, PLAIN),
            Modem::Qpsk2400 => (Qpsk, 1200, 1200, 2400, 900, 4, 300, PLAIN),
            Modem::Qpsk3600 => (Qpsk, 1800, 1800, 2800, 1350, 6, 300, V26),
            Modem::Qpsk4800 => (Qpsk, 2400, 2400, 2800, 1800, 8, 300, PLAIN),
            Modem::Qpsk600 => (Qpsk, 300, 300, 600, 200, 1, 6000, V26),
            Modem::V26a2400 => (Qpsk, 1200, 1200, 2400, 900, 4, 300, V26),
            Modem::V26b2400 => (Pi4Qpsk, 1200, 1200, 2400, 900, 4, 300, V26),
            Modem::Psk8_900 => (Psk8, 300, 300, 600, 200, 1, 6000, PLAIN),
            Modem::Psk8_4800 => (Psk8, 1600, 1600, 2800, 1000, 6, 100, PLAIN),
            Modem::Mpsk400 => (Mpsk, 100, 525, 775, 70, 4, 1500, PLAIN),
            Modem::Ardop | Modem::Ruh4800 | Modem::Ruh9600 => return None,
        };
        Some(Mode { keying, baud, shift, band: band as f32, low: low as f32, times, smooth: smooth as f32, dibits })
    }

    /// Where the middle may be, with `reach` Hz of demodulators to either side (init_speed).
    pub fn hz(&self, hz: f32, reach: i32) -> f32 {
        let low = self.shift / 2 + reach + 1;
        let high = 6000 - (self.shift / 2 + reach);
        hz.max(low as f32).min(high as f32)
    }
}
