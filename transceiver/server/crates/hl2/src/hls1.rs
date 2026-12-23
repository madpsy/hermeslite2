//! `HLS1`: the transmitter's status, radio → host (`gateware/tx/protocol.md`, HLS1).

pub const LEN: usize = 48;

pub const FAULT_NAMES: [&str; 12] = [
    "underrun",
    "overflow",
    "gap",
    "late",
    "watchdog",
    "TX inhibit input",
    "over-temperature",
    "reflected power",
    "not settled",
    "key-down limit",
    "abort",
    "clock",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TxState {
    NotAllowed = 0,
    Idle = 1,
    Waiting = 2,
    Sequencing = 3,
    Keyed = 4,
    Ending = 5,
    Tune = 6,
    KeyJack = 7,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hls1 {
    /// Sequence number of the last `HLT1` received.
    pub seq: u32,
    pub burst: u16,
    /// Samples in the radio's TX FIFO.
    pub fifo: u16,
    pub state: TxState,
    pub atu: u8,
    /// Latched fault bits (see `FAULT_NAMES`), cleared by `0x34` [1].
    pub faults: u16,
    pub tick_now: u64,
    pub key_on_tick: u64,
    pub key_off_tick: u64,
    /// Raw 12-bit readings of the slow ADC.
    pub fwd: u16,
    pub rev: u16,
    pub temp: u16,
    pub current: u16,
    pub zero_filled: u16,
    pub late: u16,
    /// Bit 0 key jack tip, bit 1 ring (PTT), bit 2 TX inhibit input.
    pub inputs: u8,
}

fn u16le(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}

fn u48le(d: &[u8], o: usize) -> u64 {
    let mut b = [0u8; 8];
    b[..6].copy_from_slice(&d[o..o + 6]);
    u64::from_le_bytes(b)
}

impl Hls1 {
    /// Parse and check an `HLS1` datagram (anything malformed is rejected, as the stream's datagrams are).
    pub fn parse(d: &[u8]) -> Option<Hls1> {
        if d.len() != LEN || &d[..4] != b"HLS1" || d[47] != 0 || d[12] > 7 || d[13] > 7 {
            return None;
        }
        let faults = u16le(d, 14);
        // (only the bits that have a name: the rest are always 0)
        if faults >> FAULT_NAMES.len() != 0 {
            return None;
        }
        let state = match d[12] {
            0 => TxState::NotAllowed,
            1 => TxState::Idle,
            2 => TxState::Waiting,
            3 => TxState::Sequencing,
            4 => TxState::Keyed,
            5 => TxState::Ending,
            6 => TxState::Tune,
            _ => TxState::KeyJack,
        };
        Some(Hls1 {
            seq: u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
            burst: u16le(d, 8),
            fifo: u16le(d, 10),
            state,
            atu: d[13],
            faults,
            tick_now: u48le(d, 16),
            key_on_tick: u48le(d, 22),
            key_off_tick: u48le(d, 28),
            fwd: u16le(d, 34),
            rev: u16le(d, 36),
            temp: u16le(d, 38),
            current: u16le(d, 40),
            zero_filled: u16le(d, 42),
            late: u16le(d, 44),
            inputs: d[46],
        })
    }

    /// The board's temperature sensor in °C: raw = ((T·0.01 + 0.5) / 3.26) · 4096 (gateware control.v).
    pub fn temperature_c(&self) -> f32 {
        (self.temp as f32 * 3.26 / 4096.0 - 0.5) * 100.0
    }

    pub fn fault_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        FAULT_NAMES.iter().enumerate().filter(|(i, _)| self.faults >> i & 1 != 0).map(|(_, n)| *n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_temperature() {
        let mut d = [0u8; LEN];
        d[..4].copy_from_slice(b"HLS1");
        d[12] = 1;
        d[14] = 0x80; // reflected power
        // 40 °C: ((0.4 + 0.5) / 3.26) * 4096 = 1130.8 (the gateware's TEMP_40C is 0x46b = 1131)
        d[38..40].copy_from_slice(&1131u16.to_le_bytes());
        let h = Hls1::parse(&d).unwrap();
        assert_eq!(h.state, TxState::Idle);
        assert_eq!(h.fault_names().collect::<Vec<_>>(), vec!["reflected power"]);
        assert!((h.temperature_c() - 40.0).abs() < 0.1);
        d[47] = 1;
        assert!(Hls1::parse(&d).is_none());
    }

    #[test]
    fn every_fault_is_taken_and_named() {
        let mut d = [0u8; LEN];
        d[..4].copy_from_slice(b"HLS1");
        for bit in 0..16 {
            d[14..16].copy_from_slice(&(1u16 << bit).to_le_bytes());
            let got = Hls1::parse(&d).map(|h| h.fault_names().collect::<Vec<_>>());
            assert_eq!(got, FAULT_NAMES.get(bit).map(|n| vec![*n]), "bit {bit}");
        }
        d[14..16].copy_from_slice(&0x0fffu16.to_le_bytes());
        assert_eq!(Hls1::parse(&d).unwrap().fault_names().count(), 12);
    }
}
