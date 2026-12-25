//! AX.25 packet radio: the modems, their framing (HDLC, FX.25, IL2P) and KISS, receiving and transmitting. A port, step
//! for step, of UZ7HO's SoundModem in G8BPQ's QtSoundModem (0.0.0.76), whose signals and frames these are; what is done
//! otherwise, and why, is said where it is done.
//!
//! The transmitter ([`tx::Transmitter`]) runs in the server; the receiver ([`rx::Receiver`]) is built to WebAssembly for
//! the page (`packetwasm`).

mod ardop;
pub mod ax25;
pub mod fx25;
pub mod il2p;
pub mod kiss;
pub mod mpsk;
pub mod rs;
mod ruh;
pub mod rx;
#[cfg(test)]
mod tests;
pub mod trig;
pub mod tx;

/// The modems, numbered as the original numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Modem {
    Afsk300 = 0,
    Afsk1200,
    Afsk600,
    Afsk2400,
    Bpsk1200,
    Bpsk600,
    Bpsk300,
    Bpsk2400,
    Qpsk4800,
    Qpsk3600,
    Qpsk2400,
    /// Four BPSK carriers of 100 Bd, Reed-Solomon coded.
    Mpsk400,
    /// QPSK, V.26A, 2400 bit/s.
    V26a2400,
    /// 8PSK, V.27, 4800 bit/s.
    Psk8_4800,
    /// π/4 QPSK, V.26B, 2400 bit/s.
    V26b2400,
    /// AX.25 frames in ARDOP's packet frames.
    Ardop,
    /// QPSK, V.26A, 600 bit/s.
    Qpsk600,
    /// 8PSK, 900 bit/s.
    Psk8_900,
    /// G3RUH, 4800 bit/s (FM, flat audio).
    Ruh4800,
    /// G3RUH, 9600 bit/s (FM, flat audio).
    Ruh9600,
}

impl Modem {
    pub const ALL: [Modem; 20] = [
        Modem::Afsk300,
        Modem::Afsk1200,
        Modem::Afsk600,
        Modem::Afsk2400,
        Modem::Bpsk1200,
        Modem::Bpsk600,
        Modem::Bpsk300,
        Modem::Bpsk2400,
        Modem::Qpsk4800,
        Modem::Qpsk3600,
        Modem::Qpsk2400,
        Modem::Mpsk400,
        Modem::V26a2400,
        Modem::Psk8_4800,
        Modem::V26b2400,
        Modem::Ardop,
        Modem::Qpsk600,
        Modem::Psk8_900,
        Modem::Ruh4800,
        Modem::Ruh9600,
    ];

    pub fn from_number(n: u32) -> Option<Modem> {
        Modem::ALL.get(n as usize).copied()
    }

    /// Its id in settings and messages.
    pub fn id(self) -> &'static str {
        [
            "afsk300", "afsk1200", "afsk600", "afsk2400", "bpsk1200", "bpsk600", "bpsk300", "bpsk2400", "qpsk4800",
            "qpsk3600", "qpsk2400", "mpsk400", "v26a2400", "8psk4800", "v26b2400", "ardop", "qpsk600", "8psk900",
            "ruh4800", "ruh9600",
        ][self as usize]
    }

    pub fn by_id(id: &str) -> Option<Modem> {
        Modem::ALL.into_iter().find(|m| m.id() == id)
    }

    /// Its name for people.
    pub fn name(self) -> &'static str {
        [
            "AFSK 300",
            "AFSK 1200",
            "AFSK 600",
            "AFSK 2400",
            "BPSK 1200",
            "BPSK 600",
            "BPSK 300",
            "BPSK 2400",
            "QPSK 4800",
            "QPSK 3600",
            "QPSK 2400",
            "BPSK FEC 4×100",
            "QPSK V.26A 2400",
            "8PSK V.27 4800",
            "QPSK V.26B 2400",
            "ARDOP packet",
            "QPSK V.26A 600",
            "8PSK 900",
            "G3RUH 4800",
            "G3RUH 9600",
        ][self as usize]
    }

    /// The audio rate it is received and made at, Hz.
    pub fn rate(self) -> u32 {
        if matches!(self, Modem::Ruh4800 | Modem::Ruh9600) { 48_000 } else { 12_000 }
    }

    /// Where its signal always is, Hz; None: where it's put.
    pub fn fixed_hz(self) -> Option<f32> {
        (self == Modem::Ardop).then_some(1500.0)
    }

    /// Whether it needs an FM transmitter and receiver with flat audio (no centre frequency to choose).
    pub fn fm_only(self) -> bool {
        self.rate() == 48_000
    }
}

/// FX.25: AX.25 frames inside Reed-Solomon blocks, readable as plain AX.25 too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Fx25 {
    Off = 0,
    #[default]
    Receive = 1,
    Both = 2,
}

/// IL2P, in place of HDLC framing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Il2p {
    #[default]
    Off = 0,
    /// Received as well as AX.25; AX.25 sent.
    Receive = 1,
    /// Received as well as AX.25; IL2P sent.
    Both = 2,
    /// Nothing but IL2P, either way.
    Only = 3,
}
