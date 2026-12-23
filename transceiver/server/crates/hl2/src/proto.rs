//! Packet formats: commands, discovery, run/stop, and the radio's replies.
//!
//! References: `gateware/README.md` (Control) and `gateware/tx/protocol.md` (commands added for transmit).

use std::net::Ipv4Addr;

/// The ADC's sample clock, which is also the tick clock (48-bit counter).
pub const ADC_HZ: f64 = 76.8e6;
/// Discovery, run/stop and the stream (from the radio).
pub const PORT_DATA: u16 = 1024;
/// Commands and their replies.
pub const PORT_CMD: u16 = 1025;
/// Every command and discovery packet is padded to this length; replies are this long.
pub const PACKET_LEN: usize = 60;

/// A register write: `EF FE 05 7F <addr << 1> d3 d2 d1 d0`, zero-padded.
pub fn command(addr: u8, data: u32) -> [u8; PACKET_LEN] {
    let mut p = [0u8; PACKET_LEN];
    p[..5].copy_from_slice(&[0xef, 0xfe, 0x05, 0x7f, (addr & 0x3f) << 1]);
    p[5..9].copy_from_slice(&data.to_be_bytes());
    p
}

/// Discovery request, sent to port 1024 (unicast or broadcast).
pub fn discovery() -> [u8; PACKET_LEN + 3] {
    let mut p = [0u8; PACKET_LEN + 3];
    p[..3].copy_from_slice(&[0xef, 0xfe, 0x02]);
    p
}

/// Start or stop the stream, sent to port 1024 from the socket the stream should go to. With `watchdog` the radio
/// stops streaming if the host goes quiet, so the host must keep sending packets (keepalives).
pub fn run(on: bool, watchdog: bool) -> [u8; PACKET_LEN + 4] {
    let mut p = [0u8; PACKET_LEN + 4];
    p[..3].copy_from_slice(&[0xef, 0xfe, 0x04]);
    p[3] = (on as u8) | if watchdog { 0 } else { 0x80 };
    p
}

/// A discovery reply, or a command's reply (the same 60-byte packet).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    /// The radio is streaming (to someone).
    pub running: bool,
    pub mac: [u8; 6],
    pub gateware_major: u8,
    pub gateware_minor: u8,
    /// 6 for the Hermes-Lite.
    pub radio_id: u8,
    pub board_id: u8,
    /// Number of receivers (DDCs).
    pub receivers: u8,
    /// Capability bits (kiwi-offload gateware): bit 0 = transmit.
    pub caps: u8,
    /// The command reply's data word (register readback for I2C reads).
    pub response: u32,
}

impl Reply {
    /// An HPSDR server answering for a radio (hl2trx's own, or another program's): its MAC is locally
    /// administered. A Hermes-Lite's never is (its own 00:1c:c0:…, or the alternate its EEPROM gives, the same
    /// prefix), so this is no radio to take.
    pub fn is_server(&self) -> bool {
        self.mac[0] & 0x02 != 0
    }

    pub fn parse(b: &[u8]) -> Option<Reply> {
        if b.len() < PACKET_LEN || b[0] != 0xef || b[1] != 0xfe || !(b[2] == 2 || b[2] == 3) {
            return None;
        }
        let mut mac = [0u8; 6];
        mac.copy_from_slice(&b[3..9]);
        Some(Reply {
            running: b[2] == 3,
            mac,
            gateware_major: b[0x09],
            radio_id: b[0x0a],
            receivers: b[0x13],
            board_id: b[0x14] & 0x3f,
            gateware_minor: b[0x15],
            caps: b[0x16],
            response: u32::from_be_bytes([b[0x17], b[0x18], b[0x19], b[0x1a]]),
        })
    }

    /// The kiwi-offload gateware reports a minor version of 200 or more.
    pub fn is_kiwi_offload(&self) -> bool {
        self.gateware_minor >= 200
    }

    pub fn can_transmit(&self) -> bool {
        self.is_kiwi_offload() && self.caps & 1 != 0
    }

    /// The gateware's key-down limit (`0x36`) has 12 bits (to 4095 s; capability bit 1), not 8 (255 s).
    pub fn long_key(&self) -> bool {
        self.can_transmit() && self.caps & 2 != 0
    }

    pub fn mac_string(&self) -> String {
        self.mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
    }
}

/// A radio found by discovery.
#[derive(Clone, Debug)]
pub struct Found {
    pub ip: Ipv4Addr,
    pub reply: Reply,
    /// Another radio answered with the same MAC address, from here (as shipped, Hermes-Lites often share one).
    pub twin: Option<Ipv4Addr>,
}

impl Found {
    /// Another reply with this one's MAC: whether it's another radio's. The same radio answers several times (once
    /// for each way it was asked), always from one address with one gateware; one still waiting for its address
    /// answers from 0.0.0.0.
    pub fn is_twin(&self, ip: Ipv4Addr, r: &Reply) -> bool {
        let same = |a: &Reply, b: &Reply| {
            (a.gateware_major, a.gateware_minor, a.board_id, a.receivers)
                == (b.gateware_major, b.gateware_minor, b.board_id, b.receivers)
        };
        r.mac == self.reply.mac
            && !ip.is_unspecified()
            && !self.ip.is_unspecified()
            && (ip != self.ip || !same(r, &self.reply))
    }
}

/// NCO phase increment for a frequency, relative to the ADC clock (with a ppm correction of that clock).
pub fn phase_inc(hz: f64, ppm: f64) -> u32 {
    let w = (hz / (ADC_HZ * (1.0 + ppm * 1e-6)) * 4_294_967_296.0).round();
    (w as i64 & 0xffff_ffff) as u32
}

/// The frequency a DDC really turns at for `hz` (its phase increment's, a 32-bit word): within 0.009 Hz of `hz`.
/// Two radios on one clock tuned to the same frequency through different window centres differ by this much
/// unless their channels are placed from the exact centres.
pub fn tuned_hz(hz: f64, ppm: f64) -> f64 {
    let w = phase_inc(hz, ppm) as f64;
    // (a negative frequency's word wraps: its true value is below zero)
    let w = if hz < 0.0 && w > 0.0 { w - 4_294_967_296.0 } else { w };
    w / 4_294_967_296.0 * (ADC_HZ * (1.0 + ppm * 1e-6))
}

/// DDC output configuration as the gateware takes it (`0x30`, `0x31`) and reports it in markers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DdcCfg {
    /// Decimation after the first stage: rate = 768 kHz / r2, r2 = 1..=20.
    pub r2: u16,
    /// Mantissa width: 8, 10, 12, 14 or 16 bits.
    pub bits: u8,
    pub enable: bool,
}

/// Mantissa width for each mantissa code, and the number of complex samples a 16-word group carries.
pub const MANTISSA_BITS: [u8; 5] = [12, 10, 8, 14, 16];
pub const GROUP_SAMPLES: [usize; 5] = [21, 25, 31, 18, 15];

pub fn mantissa_code(bits: u8) -> Option<u8> {
    MANTISSA_BITS.iter().position(|&b| b == bits).map(|c| c as u8)
}

impl DdcCfg {
    /// How long the DDC's filters hold a signal (ADC ticks): a sample dated by its marker (the release tick + 2R·n)
    /// was at the antenna this long before. Measured on the gateware's own CIC and FIR code in a simulator, a pulse
    /// through ko_s1, ko_cic_engine, the scaler and ko_fir: 975·r2 + 53 ticks for every r2 from 1 to 20, to the
    /// tick (both filters are linear phase, so it's the same at every frequency): 13.4 µs at 768 kHz, 255 µs at
    /// r2 = 20. (Within a few ticks of the release: the mixer's and the ADC's own pipelines are left out.)
    pub fn delay_ticks(&self) -> u64 {
        975 * u64::from(self.r2) + 53
    }

    pub fn rate(&self) -> f64 {
        768e3 / self.r2 as f64
    }

    /// The 25-bit cfg word (`0x30` [24:0], and markers): R = 50·r2 in [8:0] and [24], enable [22], code [21:19].
    pub fn word(&self) -> u32 {
        let r = 50 * self.r2 as u32;
        let code = mantissa_code(self.bits).expect("mantissa width") as u32;
        (r & 0x1ff) | (((r >> 9) & 1) << 24) | ((self.enable as u32) << 22) | (code << 19)
    }

    pub fn from_word(w: u32) -> Option<DdcCfg> {
        let r = (w & 0x1ff) | (((w >> 24) & 1) << 9);
        let code = ((w >> 19) & 7) as usize;
        if r == 0 || r % 50 != 0 || code >= MANTISSA_BITS.len() {
            return None;
        }
        Some(DdcCfg { r2: (r / 50) as u16, bits: MANTISSA_BITS[code], enable: (w >> 22) & 1 != 0 })
    }

    /// The commands that set DDC `n` to this configuration at `hz`, in order (`0x20 + n`, `0x31`, `0x30`).
    pub fn commands(&self, n: u8, hz: f64, ppm: f64) -> [(u8, u32); 3] {
        let r2 = self.r2 as u32;
        let shift = if r2 > 1 { (4.0 * (r2 as f64).log2()).ceil() as u32 } else { 0 };
        [
            (0x20 + n, phase_inc(hz, ppm)),
            (0x31, ((n as u32) << 28) | (shift << 8) | r2),
            (0x30, ((n as u32) << 28) | self.word()),
        ]
    }
}

/// `0x38`: full-band snapshots on, one per `period_1024` × 1,024 ticks (750 = 100 a second).
pub fn snapshots(on: bool, period_1024: u16) -> (u8, u32) {
    (0x38, (on as u32) | ((period_1024 as u32) << 8))
}

/// `0x0a`: receive LNA gain, −12..=48 dB.
/// `0x0e`: the LNA gain while keyed (dB, as `lna`), applied at key-on and removed at key-off, CW included.
pub fn tx_lna(db: i32) -> (u8, u32) {
    (0x0e, 1 << 15 | 1 << 14 | ((db.clamp(-12, 48) + 12) as u32) << 8)
}

pub fn lna(db: i32) -> (u8, u32) {
    (0x0a, 0x40 | (db.clamp(-12, 48) + 12) as u32)
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_key_down_limit_has_its_high_bits_where_an_older_gateware_ignores_them() {
        // (watchdog 50, reflected 1000: 3610 s = 0xE1A: 0x1A in [15:8], 0xE in [31:28]; 120 s as before)
        assert_eq!(tx_limits(50, 3610, 1000), (0x36, 50 | 0x1A << 8 | 1000 << 16 | 0xE << 28));
        assert_eq!(tx_limits(50, 120, 1000), (0x36, 50 | 120 << 8 | 1000 << 16));
        assert_eq!(tx_limits(50, 9999, 9999).1, 50 | 0xFF << 8 | 4095 << 16 | 0xF << 28);
    }

    use super::*;

    /// The same radio answering twice isn't two; another with its MAC address is, wherever it answers from.
    #[test]
    fn two_radios_with_one_mac_are_told_apart() {
        let reply = |minor: u8, last: u8| {
            let mut b = [0u8; PACKET_LEN];
            b[..9].copy_from_slice(&[0xef, 0xfe, 2, 0, 0x1c, 0xc0, 0xa2, 0x13, last]);
            (b[0x09], b[0x15]) = (74, minor);
            Reply::parse(&b).unwrap()
        };
        let ip = |n: u8| Ipv4Addr::new(192, 0, 2, n);
        let f = Found { ip: ip(67), reply: reply(204, 0xdd), twin: None };
        assert!(!f.is_twin(ip(67), &reply(204, 0xdd)));
        assert!(!f.is_twin(ip(67), &Reply { running: true, response: 7, ..reply(204, 0xdd) }));
        assert!(!f.is_twin(ip(68), &reply(204, 0x16)), "another address altogether");
        assert!(!f.is_twin(Ipv4Addr::UNSPECIFIED, &reply(204, 0xdd)), "waiting for its address");
        assert!(f.is_twin(ip(68), &reply(204, 0xdd)));
        assert!(f.is_twin(ip(67), &reply(2, 0xdd)), "given one IP address by the router, but other gateware");
    }

    #[test]
    fn command_layout() {
        let p = command(0x0a, 0x0000_0052);
        assert_eq!(&p[..9], &[0xef, 0xfe, 0x05, 0x7f, 0x14, 0, 0, 0, 0x52]);
        assert!(p[9..].iter().all(|&b| b == 0));
    }

    #[test]
    fn ddc_cfg_roundtrip() {
        for r2 in 1..=20 {
            for bits in [8, 10, 12, 14, 16] {
                let c = DdcCfg { r2, bits, enable: true };
                assert_eq!(DdcCfg::from_word(c.word()), Some(c));
            }
        }
        // R = 1000 needs bit 9, which lives in cfg bit 24.
        let c = DdcCfg { r2: 20, bits: 16, enable: true };
        assert_eq!(c.word() & (1 << 24), 1 << 24);
    }

    #[test]
    fn the_ddc_delay_is_the_simulated_one() {
        // (Icarus Verilog on ko_s1 + ko_cic_engine + the scaler + ko_fir: a Gaussian's centroid, out against in)
        for (r2, ticks) in [(1, 1028), (2, 2003), (4, 3953), (5, 4928), (8, 7853), (10, 9803), (16, 15653), (20, 19553)]
        {
            assert_eq!(DdcCfg { r2, bits: 16, enable: true }.delay_ticks(), ticks, "r2 {r2}");
        }
    }

    #[test]
    fn nco() {
        assert_eq!(phase_inc(0.0, 0.0), 0);
        assert_eq!(phase_inc(19.2e6, 0.0), 1 << 30);
    }

    /// The frequency a DDC turns at: its word's, within half a step (76.8 MHz / 2³², 0.0179 Hz) of the one asked for,
    /// exact where the word is; with the clock's correction; negative frequencies too. Two window centres tuned to
    /// carry 909 kHz differ in their errors (what diversity's channels must allow for).
    #[test]
    fn tuned_frequency_is_the_words() {
        let step = ADC_HZ / 4_294_967_296.0;
        assert_eq!(tuned_hz(19.2e6, 0.0), 19.2e6);
        for hz in [909e3, 810e3 + 0.004, 7.074e6, 14.0745e6, -1234.5678, 0.0] {
            for ppm in [0.0, -1.73, 12.5] {
                let t = tuned_hz(hz, ppm);
                let step = step * (1.0 + ppm * 1e-6);
                assert!((t - hz).abs() <= step / 2.0 + 1e-9, "{hz} {ppm}: {t}");
                let k = t / step;
                assert!((k - k.round()).abs() < 1e-6, "a whole number of steps");
            }
        }
        let (a, b) = (tuned_hz(909e3 - 100e3, 0.0) - (909e3 - 100e3), tuned_hz(909e3 + 37e3, 0.0) - (909e3 + 37e3));
        assert!((a - b).abs() > 1e-4, "different centres, different errors: {a} {b}");
    }

    #[test]
    fn reply_parse() {
        let mut b = [0u8; 60];
        b[..3].copy_from_slice(&[0xef, 0xfe, 0x02]);
        b[3..9].copy_from_slice(&[0x00, 0x1c, 0xc0, 0xa2, 0x3f, 0x14]);
        b[0x09] = 74;
        b[0x0a] = 6;
        b[0x13] = 10;
        b[0x14] = 5;
        b[0x15] = 201;
        b[0x16] = 1;
        let r = Reply::parse(&b).unwrap();
        assert_eq!(r.mac_string(), "00:1c:c0:a2:3f:14");
        assert!(r.can_transmit() && !r.running && r.receivers == 10 && r.board_id == 5);
        assert!(!r.is_server());
    }
}

/// `HLT1` flags (`gateware/tx/protocol.md`).
pub mod hlt1 {
    pub const KEY: u8 = 1;
    pub const LAST: u8 = 2;
    pub const AT_TICK: u8 = 4;
    pub const ABORT: u8 = 16;
    pub const FORMAT_IQ: u8 = 0;
    pub const FORMAT_CW: u8 = 1;
    /// Samples per datagram at most.
    pub const MAX: usize = 360;
    pub const HEADER: usize = 24;

    /// One `HLT1` datagram of I/Q samples (s16 pairs, already scaled to the DAC's ±32,767).
    #[allow(clippy::too_many_arguments)]
    pub fn iq(out: &mut Vec<u8>, seq: u32, index: u32, start_tick: u64, flags: u8, burst: u16, iq: &[(i16, i16)]) {
        assert!(iq.len() <= MAX);
        out.clear();
        out.extend_from_slice(b"HLT1");
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&start_tick.to_le_bytes()[..6]);
        out.push(flags);
        out.push(FORMAT_IQ);
        out.extend_from_slice(&(iq.len() as u16).to_le_bytes());
        out.extend_from_slice(&burst.to_le_bytes());
        for &(i, q) in iq {
            out.extend_from_slice(&i.to_le_bytes());
            out.extend_from_slice(&q.to_le_bytes());
        }
    }

    /// One `HLT1` datagram of CW key bits (format 1: a u32 per 48 kHz sample, bit 0 the key).
    #[allow(clippy::too_many_arguments)]
    pub fn cw(out: &mut Vec<u8>, seq: u32, index: u32, start_tick: u64, flags: u8, burst: u16, keys: &[bool]) {
        assert!(keys.len() <= MAX);
        out.clear();
        out.extend_from_slice(b"HLT1");
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&start_tick.to_le_bytes()[..6]);
        out.push(flags);
        out.push(FORMAT_CW);
        out.extend_from_slice(&(keys.len() as u16).to_le_bytes());
        out.extend_from_slice(&burst.to_le_bytes());
        for &k in keys {
            out.extend_from_slice(&(k as u32).to_le_bytes());
        }
    }
}

/// `0x34` TX control.
pub fn tx_control(allowed: bool, clear_faults: bool, loopback: bool, tune: bool, tune_amplitude: u16) -> (u8, u32) {
    let mut v = allowed as u32 | (clear_faults as u32) << 1 | (loopback as u32) << 3 | (tune as u32) << 4;
    v |= 15 << 8; // no PureSignal pair
    v |= (tune_amplitude as u32) << 16;
    (0x34, v)
}

/// `0x35` TX sequencing: OC code, relay settle, `rf_delay`, `ptt_out_delay` (ms).
pub fn tx_sequencing(oc: u8, settle_ms: u8, rf_delay_ms: u8, ptt_out_delay_ms: u8) -> (u8, u32) {
    (
        0x35,
        (oc & 0x7f) as u32
            | (settle_ms as u32) << 8
            | (rf_delay_ms.max(settle_ms) as u32) << 16
            | (ptt_out_delay_ms as u32) << 24,
    )
}

/// `0x36` TX limits: watchdog (×10 ms), maximum key-down (s: its low 8 bits in [15:8], its high 4 in [31:28], which
/// only a gateware with capability bit 1 reads: `Reply::long_key`), reflected-power trip (raw).
pub fn tx_limits(watchdog_10ms: u8, max_key_s: u16, reflected_raw: u16) -> (u8, u32) {
    let k = max_key_s.min(MAX_KEY_S) as u32;
    (0x36, watchdog_10ms as u32 | (k & 0xff) << 8 | ((reflected_raw.min(4095)) as u32) << 16 | (k >> 8) << 28)
}

/// The longest key-down `0x36` can set: 12 bits of seconds (a gateware without `Reply::long_key`: 255).
pub const MAX_KEY_S: u16 = 4095;
/// The longest without capability bit 1 (its 8 bits).
pub const MAX_KEY_S_8: u16 = 255;

/// `0x09`: the radio's 4-bit drive and PA enable.
pub fn tx_drive(drive4: u8, pa: bool) -> (u8, u32) {
    (0x09, ((drive4.min(15)) as u32) << 28 | (pa as u32) << 19)
}
