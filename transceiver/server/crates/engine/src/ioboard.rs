//! The HL2 I/O board (I2C bus 2): its registers at 0x1d, its hardware version at 0x41. It takes the TX frequency
//! (an amplifier's band), antenna choices, and runs its own tuner protocol; it reports input pins, the tuner's
//! state and a fault code.
//!
//! An I2C read returns four registers from the one asked for, that one in the low byte. With nothing on the bus
//! every byte reads 0xff.

use hl2::io::Control;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};

const BUS: u8 = 0x3d;
const ADDR: u8 = 0x1d;
const VERSION_ADDR: u8 = 0x41;

pub mod reg {
    /// The TX frequency in Hz, most significant byte first: writing `TX_FREQ0` (the last) commits it.
    pub const TX_FREQ4: u8 = 0;
    pub const TX_FREQ0: u8 = 4;
    pub const CONTROL: u8 = 5;
    pub const INPUT_PINS: u8 = 6;
    pub const TUNER: u8 = 7;
    pub const FAULT: u8 = 8;
    pub const FW_MAJOR: u8 = 9;
    /// 2: receive on the receive-only input; 0: the main antenna.
    pub const RF_INPUTS: u8 = 11;
    /// Receive antenna (1–3) in the low nibble, transmit antenna in the high.
    pub const ANTENNA: u8 = 31;
}

/// The tuner protocol's values (`reg::TUNER`): written to start and stop, read to follow.
pub mod tuner {
    pub const IDLE: u8 = 0x00;
    pub const REQUEST_TUNE: u8 = 0x01;
    /// The tuner wants a carrier.
    pub const REQUEST_RF: u8 = 0xee;
    /// From here up: a fault code.
    pub const FAULT: u8 = 0xf0;
}

pub fn write(r: u8, v: u8) -> (u8, u32) {
    (BUS, 0x06 << 24 | (0x80 | ADDR as u32) << 16 | (r as u32) << 8 | v as u32)
}

fn read(addr: u8, r: u8) -> (u8, u32) {
    (BUS, 0x07 << 24 | (0x80 | addr as u32) << 16 | (r as u32) << 8)
}

/// The writes that set the TX frequency (the last commits).
pub fn tx_freq(hz: f64) -> [(u8, u32); 5] {
    let f = hz.round().max(0.0) as u64;
    std::array::from_fn(|i| write(reg::TX_FREQ4 + i as u8, (f >> (8 * (4 - i))) as u8))
}

/// The antenna register: receive antenna low nibble, transmit high (each 1–3).
pub fn antennas(rx: u8, tx: u8) -> u8 {
    (rx.clamp(1, 3)) | (tx.clamp(1, 3)) << 4
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IoStatus {
    pub version: u8,
    pub fw: (u8, u8),
    pub inputs: u8,
    pub tuner: u8,
    pub fault: u8,
    /// When the status was last read.
    pub at: Option<Instant>,
}

impl IoStatus {
    /// Read in the last 2 s (polled every 200 ms: ten misses in a row and it isn't).
    pub fn answering(&self, now: Instant) -> bool {
        self.at.is_some_and(|t| now.duration_since(t) < Duration::from_secs(2))
    }
}

/// Four registers from a read reply, the asked-for one first.
pub fn bytes(response: u32) -> [u8; 4] {
    [response as u8, (response >> 8) as u8, (response >> 16) as u8, (response >> 24) as u8]
}

/// The board's status, shared with the transmitter (None: no board).
pub type Shared = Arc<Mutex<Option<IoStatus>>>;

/// Reads the board's status every 200 ms (on the command thread).
pub struct Poller {
    st: IoStatus,
    next: Instant,
    misses: u32,
}

impl Poller {
    /// Look for a board: its version (version 1 is the one known).
    pub fn probe(ctl: &Control, shared: &Shared) -> Option<Poller> {
        let v = ctl.write(read(VERSION_ADDR, 0).0, read(VERSION_ADDR, 0).1).ok()?.response & 0xff;
        if v == 0xff || v & 0x0f != 1 {
            tracing::debug!("I/O board: none (0x{v:02x})");
            return None;
        }
        let fw = ctl
            .write(read(ADDR, reg::FW_MAJOR).0, read(ADDR, reg::FW_MAJOR).1)
            .ok()
            .map(|r| bytes(r.response))
            .unwrap_or_default();
        let (a, d) = write(reg::CONTROL, 1);
        let _ = ctl.write(a, d);
        let st = IoStatus { version: (v & 0x0f) as u8, fw: (fw[0], fw[1]), ..Default::default() };
        tracing::info!("I/O board: version {}, firmware {}.{}", st.version, st.fw.0, st.fw.1);
        *shared.lock() = Some(st);
        Some(Poller { st, next: Instant::now(), misses: 0 })
    }

    pub fn tick(&mut self, ctl: &Control, shared: &Shared) {
        let now = Instant::now();
        if now < self.next {
            return;
        }
        self.next = now + Duration::from_millis(200);
        let (a, d) = read(ADDR, reg::INPUT_PINS);
        match ctl.write(a, d) {
            Ok(r) if r.response != u32::MAX => {
                let [inputs, tuner, fault, _] = bytes(r.response);
                (self.st.inputs, self.st.tuner, self.st.fault, self.st.at) = (inputs, tuner, fault, Some(now));
                self.misses = 0;
                *shared.lock() = Some(self.st);
            }
            _ => {
                self.misses += 1;
                if self.misses == 10 {
                    tracing::warn!("I/O board: no answer for 2 s");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings() {
        assert_eq!(write(reg::TUNER, tuner::REQUEST_TUNE), (0x3d, 0x069d_0701));
        assert_eq!(read(VERSION_ADDR, 0), (0x3d, 0x07c1_0000));
        let f = tx_freq(14_074_000.0);
        // 14,074,000 = 0x00_00_D6_C0_90: MSB first, committed by register 4.
        assert_eq!(f.map(|w| (w.1 >> 8 & 0xff, w.1 & 0xff)), [(0, 0), (1, 0), (2, 0xd6), (3, 0xc0), (4, 0x90)]);
        assert_eq!(antennas(2, 3), 0x32);
        assert_eq!(antennas(0, 9), 0x31);
        assert_eq!(bytes(0x0100_ee05), [0x05, 0xee, 0x00, 0x01]);
    }
}
