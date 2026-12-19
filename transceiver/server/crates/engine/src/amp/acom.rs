//! ACOM solid-state amplifiers (500S, 600S, 700S, 1200S, 1400S, 2020S) on their remote RS-232 port.
//!
//! The protocol (9600 8N1, DTR and RTS low): frames `0x55, type, length, payload, checksum`, the length counting the
//! whole frame and every byte of it summing to 0 mod 256. The host asks for message 0x11 (the amplifier's versions),
//! turns on its telemetry (0x92) when that comes back, acknowledges each frame it gets (0x86, its type), and turns
//! telemetry off (0x91) when it lets go. Commands are 0x81 with `sub, 0, arg, 0`: 0x01 asks for a message, 0x02 sets
//! the mode, 0x08 clears soft faults, 0x09 sets the band. The status message (0x2F, 72 bytes) streams while telemetry
//! is on (about 5 a second), the band's edges (0x27) once a second. Known from ACOM Director Plus 0.6.0 (M0YOM) and
//! ACOM Controller (SM7IUN); ACOM give it out through dealers. Seen on a 700S, firmware 1.8.
//!
//! Its remote power-on input is pins 6 (DSR) and 8 (CTS) of that port, both raised (by the host's DTR and RTS, as a
//! cable with those crossed gives them) until it answers. One alone doesn't do it; a second is too short (it starts,
//! then stops); held, it answers in about 1.5 s and stays on when they drop (a 700S).

use super::{Caps, Command, Driver, HF_6M, Link, PowerOn, Reading, State, Status};
use std::time::{Duration, Instant};

pub const CAPS: Caps = Caps {
    kind: super::Kind::Acom,
    maker: "ACOM",
    family: "S-series (500S, 600S, 700S, 1200S, 2020S)",
    bauds: &[9600],
    default_baud: 9600,
    baud_auto: false,
    power_on: PowerOn::Lines,
    power_off: true,
    tx_reported: true,
    standby: true,
    band_set: true,
    guard: true,
    bands: HF_6M,
    readings: &[
        Reading::Fwd,
        Reading::Rev,
        Reading::Swr,
        Reading::Drive,
        Reading::Temp,
        Reading::HighV,
        Reading::DrainA,
        Reading::Diss,
        Reading::DcIn,
        Reading::Rails,
        Reading::MeasuredKhz,
        Reading::OpTime,
        Reading::Fan,
    ],
    fault_clear: true,
    atu_modes: false,
    atu_manual: false,
    antennas: 0,
    antenna_next_only: false,
    levels: false,
    inputs: 0,
    serial_ptt: false,
    fresh: Duration::from_millis(600),
    drive_full_w: 0.0,
    drive_max_w: 0.0,
    transport: super::Transport::Serial,
    note: "Its remote RS-232 port (not CAT), 9600 bit/s; power on through DSR and CTS (the host's DTR and RTS). The radio's PTT output keys it.",
};

/// The model, by its code in the versions message (3 from a 700S; 1 and 2 as ACOM Director has them).
pub fn model_name(code: u8) -> &'static str {
    match code {
        1 => "ACOM 600S",
        2 => "ACOM 1200S",
        3 => "ACOM 700S",
        _ => "ACOM",
    }
}

/// A model's meter limits (W, °C): its rated output and the most it should give, the reflected power it's rated to
/// take and the most it takes (ACOM Controller's, SM7IUN; ACOM Director's scales agree), and where its temperature is a
/// warning. Not known: zeros.
pub fn limits(model: &str) -> (f32, f32, f32, f32, f32) {
    match model.trim_start_matches("ACOM ") {
        "500S" => (500.0, 600.0, 99.0, 130.0, 65.0),
        "600S" => (600.0, 700.0, 114.0, 150.0, 65.0),
        "700S" => (700.0, 800.0, 129.0, 170.0, 65.0),
        "1200S" => (1200.0, 1400.0, 228.0, 300.0, 65.0),
        "2020S" => (1800.0, 2000.0, 228.0, 300.0, 65.0),
        _ => (0.0, 0.0, 0.0, 0.0, 65.0),
    }
}

/// The band it reports (status byte 69's low nibble, its own numbering: 60 m and 40 m share one) as `HAM` bits.
pub fn reported_band(n: u8) -> u16 {
    match n {
        1 | 2 => 1 << (n - 1),
        3 => 0b1100,
        4..=11 => 1 << n,
        _ => 0,
    }
}

/// Its band command's number for a band (`HAM` index; ACOM Director's segments 1–11, 60 m apart from 40 m). Seen on a
/// 700S: command 6 put it on 20 m, reported as 5, edges 14000–14350 kHz, within 0.2 s.
pub fn band_cmd(b: usize) -> Option<u8> {
    (b <= 10).then_some(b as u8 + 1)
}

/// The PA's temperature, °C: the reading is in kelvin, every model (ACOM Director's; a 700S's 310 is the 37 °C its own
/// display shows, where the 282 offset some clients use reads it 9 °C low).
pub fn temp_c(raw: u16) -> f32 {
    raw as f32 - 273.0
}

pub fn mode_name(m: u8) -> &'static str {
    match m {
        1 => "reset",
        2 => "starting",
        3 => "debug",
        4 => "service",
        5 => "standby",
        6 => "operate",
        7 => "transmitting",
        8 => "tuning",
        9 => "system menu",
        10 => "switching off",
        COOLING => "cooling",
        _ => "",
    }
}

/// The mode byte's whole value for the extra cooling after switching off (its high nibble isn't a mode then).
pub const COOLING: u8 = 0xA2;
pub const MODE_STANDBY: u8 = 5;
pub const MODE_OPERATE: u8 = 6;
pub const MODE_TX: u8 = 7;

/// Codes that are warnings or notices, not its protection acting: the ones its own table names warnings, and the CAT
/// error (its CAT interface set on in its menu with nothing connected to it).
pub fn is_warning(code: u8) -> bool {
    matches!(code, 4 | 26 | 27 | 36 | 68 | 112)
}

/// A fault's text (ACOM Director's table, the common ones): "" for a code it doesn't know.
pub fn fault_name(code: u8) -> &'static str {
    match code {
        0 | 8 => "hot switching attempt",
        1 => "output relay closed, should be open",
        2 => "output relay open, should be closed",
        3 => "drive power at the wrong time",
        4 => "reflected power warning",
        5 => "excessive reflected power",
        6 => "drive power too high",
        7 => "excessive drive power",
        9 => "drive frequency out of range",
        10 => "frequency violation",
        11 => "output disbalance",
        12 => "RF power at the wrong time",
        13 => "PA load SWR too high",
        14 => "stop transmission first",
        15 => "remove drive power immediately",
        16 => "5 V too low",
        17 => "5 V too high",
        18 => "26 V too low",
        19 => "26 V too high",
        21 => "PAM1 fan speed too low",
        22 => "PAM2 fan speed too low",
        23 => "LPF fan speed too low",
        24 => "PAM1 dissipation too high",
        25 => "PAM2 dissipation too high",
        26 => "PAM1 dissipation warning",
        27 => "PAM2 dissipation warning",
        28 | 51 => "PAM1 temperature too high",
        29 | 83 => "PAM2 temperature too high",
        30 | 50 => "PAM1 excessive temperature",
        31 | 82 => "PAM2 excessive temperature",
        32 => "PAM1 HV too low",
        33 => "PAM1 HV too high",
        36 => "PAM1 current warning",
        37 | 57 => "PAM1 excessive current",
        64 => "PAM2 HV too low",
        65 => "PAM2 HV too high",
        68 => "PAM2 current warning",
        69 | 89 => "PAM2 excessive current",
        96 => "PSU1 / control malfunction",
        97 => "PSU2 / control malfunction",
        56 | 98 => "PSU1 excessive temperature",
        88 | 99 => "PSU2 excessive temperature",
        112 => "CAT error",
        128 => "ATU not responding",
        131 => "antenna selector not responding",
        138 => "ATU tuning unsuccessful",
        _ => "",
    }
}

const START: u8 = 0x55;
pub const MSG_VERSIONS: u8 = 0x11;
pub const MSG_STATUS: u8 = 0x2F;
pub const MSG_BAND: u8 = 0x27;

/// A frame: start, type, length, payload, checksum.
pub fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(payload.len() + 4);
    f.extend_from_slice(&[START, kind, (payload.len() + 4) as u8]);
    f.extend_from_slice(payload);
    let sum = f.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    f.push(sum.wrapping_neg());
    f
}

pub fn request(msg: u8) -> Vec<u8> {
    frame(0x81, &[0x01, 0, msg, 0])
}

pub fn set_mode(mode: u8) -> Vec<u8> {
    frame(0x81, &[0x02, 0, mode, 0])
}

pub fn set_band(cmd: u8) -> Vec<u8> {
    frame(0x81, &[0x09, 0, cmd, 0])
}

pub fn ack(kind: u8) -> Vec<u8> {
    frame(0x86, &[kind])
}

/// Clear its soft faults (command 0x08; a standing condition stays reported).
pub fn clear_faults() -> Vec<u8> {
    frame(0x81, &[0x08, 0, 0, 0])
}

pub fn telemetry(on: bool) -> Vec<u8> {
    frame(if on { 0x92 } else { 0x91 }, &[])
}

/// The messages an amplifier sends (types below 0x40; the host's commands are 0x80 and up): a start byte followed by
/// anything else is noise, skipped at once rather than waited on for a length that may never come.
fn amp_message(kind: u8) -> bool {
    matches!(kind, 0x01 | 0x02 | 0x11..=0x19 | 0x21 | 0x23..=0x28 | 0x2F | 0x31..=0x34)
}

/// Frames out of a byte stream: a start byte, a known type, a length, a good checksum; anything else is skipped a
/// byte at a time (a false start with a plausible length costs a frame: it's skipped when its checksum fails).
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
}

impl Parser {
    pub fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.buf.len() {
            if self.buf[i] != START {
                i += 1;
                continue;
            }
            if i + 2 >= self.buf.len() {
                break;
            }
            let n = self.buf[i + 2] as usize;
            if n < 4 || !amp_message(self.buf[i + 1]) {
                i += 1;
                continue;
            }
            if i + n > self.buf.len() {
                break;
            }
            let f = &self.buf[i..i + n];
            if f.iter().fold(0u8, |a, &b| a.wrapping_add(b)) == 0 {
                out.push(f.to_vec());
                i += n;
            } else {
                i += 1;
            }
        }
        self.buf.drain(..i);
        // (a start byte with a length that never comes: let it go rather than grow)
        if self.buf.len() > 512 {
            self.buf.clear();
        }
        out
    }
}

fn u16le(f: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([f[at], f[at + 1]])
}

/// No answer to the versions request for this long: asked again.
pub const HELLO_WAIT: Duration = Duration::from_secs(5);
/// Nothing from the amplifier for this long once it answered: it's gone (switched off, unplugged).
pub const SILENCE: Duration = Duration::from_secs(3);

/// The protocol, without the port.
pub struct Acom {
    st: Status,
    parser: Parser,
    /// Its mode byte as sent (`mode_name`; 0 none yet) and its model's code.
    pub mode: u8,
    pub model: u8,
    detected: bool,
    /// The band byte last logged when it gave no band, and whether a short status was logged.
    raw_said: Option<u8>,
    short_said: bool,
    probe: bool,
    hello_at: Instant,
    last_rx: Option<Instant>,
}

impl Acom {
    pub fn new(port: &str, now: Instant) -> Acom {
        Acom {
            st: Status {
                kind: super::Kind::Acom,
                port: port.to_string(),
                link: Link::NoAnswer,
                baud: 9600,
                ..Default::default()
            },
            parser: Parser::default(),
            mode: 0,
            model: 0,
            detected: false,
            raw_said: None,
            short_said: false,
            probe: false,
            hello_at: now,
            last_rx: None,
        }
    }

    fn up(&mut self) {
        self.detected = true;
        self.st.link = Link::Up;
    }

    fn set_mode_byte(&mut self, m: u8) {
        self.mode = m;
        let (state, own) = match m {
            1 | 2 => (State::Starting, mode_name(m)),
            3 | 4 | 9 => (State::Menu, mode_name(m)),
            MODE_STANDBY => (State::Standby, ""),
            MODE_OPERATE => (State::Operate, ""),
            MODE_TX => (State::Transmitting, ""),
            8 => (State::Tuning, ""),
            10 => (State::SwitchingOff, ""),
            COOLING => (State::Cooling, ""),
            _ => (State::Unknown, ""),
        };
        self.st.state = state;
        self.st.state_name = if own == state.name() { String::new() } else { own.to_string() };
    }
}

impl Driver for Acom {
    fn st(&self) -> &Status {
        &self.st
    }

    fn st_mut(&mut self) -> &mut Status {
        &mut self.st
    }

    /// The versions asked for.
    fn start(&mut self, now: Instant) -> Vec<Vec<u8>> {
        self.hello_at = now;
        vec![request(MSG_VERSIONS)]
    }

    fn on_bytes(&mut self, data: &[u8], now: Instant) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for f in self.parser.push(data) {
            self.st.frames += 1;
            self.last_rx = Some(now);
            out.push(ack(f[1]));
            match f[1] {
                MSG_VERSIONS if f.len() >= 30 => {
                    self.model = f[3];
                    self.st.model = model_name(f[3]).into();
                    (self.st.rated_w, self.st.max_w, self.st.rev_rated_w, self.st.rev_max_w, self.st.hot_c) =
                        limits(&self.st.model);
                    self.st.firmware = format!("{}.{}", f[5], f[4]);
                    self.st.serial = f[16..28]
                        .iter()
                        .map(|&c| c as char)
                        .filter(|c| !c.is_control())
                        .collect::<String>()
                        .trim()
                        .to_string();
                    self.st.hard_faults = f[28] as u32;
                    if !self.detected && !self.probe {
                        out.push(telemetry(true));
                    }
                    self.up();
                }
                MSG_STATUS if f.len() >= 68 => {
                    self.set_mode_byte(if f[3] == COOLING { COOLING } else { f[3] >> 4 });
                    self.st.temp_c = temp_c(u16le(&f, 16));
                    self.st.drive_w = u16le(&f, 20) as f32 / 10.0;
                    self.st.fwd_w = u16le(&f, 22) as f32;
                    self.st.rev_w = u16le(&f, 24) as f32;
                    self.st.swr = u16le(&f, 26) as f32 / 100.0;
                    // Also (frame offsets as ACOM's protocol gives them; seen on a 700S, firmware 1.8): DC input power (8,
                    // 0.1 W), total operating time (12–15, seconds: high word first, each little-endian), dissipation
                    // (28, 0.1 W), 5 V (36, mV) and 26 V (38, 0.1 V) supplies, the PA's high voltage (40, 0.1 V) and
                    // drain current (44, mA), the frequency its counter measured (48, kHz; 0 undriven).
                    self.st.dc_in_w = u16le(&f, 8) as f32 / 10.0;
                    self.st.op_time_s = (u16le(&f, 12) as u32) << 16 | u16le(&f, 14) as u32;
                    self.st.diss_w = u16le(&f, 28) as f32 / 10.0;
                    self.st.vcc5_v = u16le(&f, 36) as f32 / 1000.0;
                    self.st.vcc26_v = u16le(&f, 38) as f32 / 10.0;
                    self.st.hv_v = u16le(&f, 40) as f32 / 10.0;
                    self.st.drain_a = u16le(&f, 44) as f32 / 1000.0;
                    self.st.carrier_khz = u16le(&f, 48) as u32;
                    let code = Some(f[66]).filter(|&c| c != 0xFF);
                    let param = if f.len() >= 71 { u16le(&f, 67) } else { 0xFFFF };
                    let warning = code.filter(|&c| is_warning(c));
                    let fault = code.filter(|&c| !is_warning(c));
                    self.st.warning = warning.map_or(String::new(), |c| fault_name(c).to_string());
                    self.st.warning_code = warning.map_or(String::new(), |c| c.to_string());
                    self.st.fault = fault.map_or(String::new(), |c| match fault_name(c) {
                        "" => format!("fault {c}"),
                        n => n.to_string(),
                    });
                    self.st.fault_code = fault.map_or(String::new(), |c| c.to_string());
                    self.st.fault_detail =
                        if fault.is_some() && param != 0xFFFF { format!("parameter {param}") } else { String::new() };
                    if f.len() >= 71 {
                        let band = reported_band(f[69] & 0x0F);
                        // (what it sent, when it gives no band: seen on a 700S after a mid-over clock failure, its
                        // display still on the band, a band command not taken)
                        if band == 0 && (self.st.band != 0 || self.raw_said != Some(f[69])) {
                            tracing::info!(
                                "{}: no band in its status: byte 69 {:#04x}, mode {:#04x}, {} bytes: {:02x?}",
                                self.st.model,
                                f[69],
                                f[3],
                                f.len(),
                                &f[..]
                            );
                        }
                        self.raw_said = (band == 0).then_some(f[69]);
                        self.st.band = band;
                        self.st.fan = f[69] >> 4;
                    } else if self.st.band != 0 || !self.short_said {
                        tracing::info!("{}: a status of {} bytes, no band in it", self.st.model, f.len());
                        self.short_said = true;
                    }
                    // (already streaming, as a previous program left it: answering is enough)
                    self.up();
                }
                MSG_BAND if f.len() >= 13 => {
                    self.st.band_lo_khz = u16le(&f, 8);
                    self.st.band_hi_khz = u16le(&f, 10);
                }
                _ => {}
            }
        }
        out
    }

    /// Ask again for an amplifier that doesn't answer; drop one gone quiet.
    fn tick(&mut self, now: Instant, _tx: super::TxView) -> Vec<Vec<u8>> {
        if self.detected && self.last_rx.is_some_and(|t| now.duration_since(t) >= SILENCE) {
            self.detected = false;
            self.st.link = Link::NoAnswer;
            self.set_mode_byte(0);
            self.hello_at = now;
            return vec![request(MSG_VERSIONS)];
        }
        if !self.detected && now.duration_since(self.hello_at) >= HELLO_WAIT {
            self.hello_at = now;
            return vec![request(MSG_VERSIONS)];
        }
        vec![]
    }

    fn command(&mut self, c: Command, _now: Instant) -> Result<Vec<Vec<u8>>, String> {
        Ok(match c {
            Command::Operate => vec![set_mode(MODE_OPERATE)],
            Command::Standby => vec![set_mode(MODE_STANDBY)],
            Command::PowerOff => vec![set_mode(10)],
            Command::ClearFaults => vec![clear_faults()],
            // (switching on is the port's lines)
            Command::PowerOn => vec![],
            c => return Err(format!("an ACOM can't {}", c.name())),
        })
    }

    fn band_to(&mut self, b: usize, _hz: f64, _now: Instant) -> Vec<Vec<u8>> {
        band_cmd(b).map(set_band).into_iter().collect()
    }

    fn hello(&mut self, _now: Instant) -> Vec<Vec<u8>> {
        vec![request(MSG_VERSIONS)]
    }

    fn streams(&self) -> bool {
        true
    }

    fn stop(&mut self) -> Vec<Vec<u8>> {
        vec![telemetry(false)]
    }

    fn probing(&mut self) {
        self.probe = true;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{HAM, Session, TxView, check};
    use super::*;

    fn hex(f: &[u8]) -> String {
        f.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
    }

    /// The frames as ACOM Director and ACOM Controller send them.
    #[test]
    fn frames_match_the_known_ones() {
        assert_eq!(hex(&request(MSG_VERSIONS)), "55 81 08 01 00 11 00 10");
        assert_eq!(hex(&telemetry(true)), "55 92 04 15");
        assert_eq!(hex(&telemetry(false)), "55 91 04 16");
        assert_eq!(hex(&set_mode(MODE_OPERATE)), "55 81 08 02 00 06 00 1A");
        assert_eq!(hex(&set_mode(MODE_STANDBY)), "55 81 08 02 00 05 00 1B");
        assert_eq!(hex(&set_mode(10)), "55 81 08 02 00 0A 00 16");
        assert_eq!(hex(&set_band(6)), "55 81 08 09 00 06 00 13");
        assert_eq!(hex(&ack(MSG_STATUS)), "55 86 05 2F F1");
        assert_eq!(hex(&clear_faults()), "55 81 08 08 00 00 00 1A");
    }

    /// A status frame (72 bytes): mode, band, readings.
    fn status(mode: u8, band: u8, fault: u8) -> Vec<u8> {
        let mut p = vec![0u8; 72 - 4];
        p[0] = mode << 4;
        p[13..15].copy_from_slice(&313u16.to_le_bytes()); // 16: temperature
        p[17..19].copy_from_slice(&52u16.to_le_bytes()); // 20: drive, 5.2 W
        p[19..21].copy_from_slice(&480u16.to_le_bytes()); // 22: forward
        p[21..23].copy_from_slice(&12u16.to_le_bytes()); // 24: reflected
        p[23..25].copy_from_slice(&135u16.to_le_bytes()); // 26: SWR 1.35
        p[63] = fault; // 66
        p[64..66].copy_from_slice(&0xFFFFu16.to_le_bytes()); // 67: no parameter
        p[66] = 0x30 | band; // 69
        frame(MSG_STATUS, &p)
    }

    fn versions() -> Vec<u8> {
        let mut p = vec![0u8; 30 - 4];
        p[0] = 1;
        p[1] = 7; // firmware 2.7
        p[2] = 2;
        p[13..25].copy_from_slice(b"AC7001234567");
        frame(MSG_VERSIONS, &p)
    }

    fn h(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// Frames a 700S sent (firmware 1.8, in standby on 160 m, its CAT input unused).
    #[test]
    fn a_700s_frames_are_read() {
        let t0 = Instant::now();
        let mut a = Acom::new("test", t0);
        let mut bytes = h("55 11 1E 03 08 01 02 01 02 01 01 01 00 00 02 01 32 32 30 32 37 31 20 20 20 20 20 20 01 76");
        bytes.extend(h("55 27 15 00 00 00 00 00 08 07 D0 07 00 00 00 00 00 00 00 00 89"));
        bytes.extend(h("55 2F 48 51 04 89 91 12 00 00 00 00 19 00 14 B0 2E 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 DB 13 FD 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 70 FF FF 01 00 4D"));
        let out = a.on_bytes(&bytes, t0);
        assert_eq!(out, vec![ack(0x11), telemetry(true), ack(0x27), ack(0x2F)]);
        let st = a.st();
        assert_eq!((st.model.as_str(), st.firmware.as_str(), st.serial.as_str()), ("ACOM 700S", "1.8", "220271"));
        assert_eq!((st.rated_w, st.max_w, st.rev_rated_w, st.rev_max_w), (700.0, 800.0, 129.0, 170.0));
        assert_eq!(
            (a.mode, st.state, st.band, st.band_lo_khz, st.band_hi_khz),
            (MODE_STANDBY, State::Standby, 1, 1800, 2000)
        );
        // (its CAT error: a notice, no fault)
        assert_eq!(
            (st.warning.as_str(), st.warning_code.as_str(), st.fault.as_str(), st.fault_code.as_str()),
            ("CAT error", "112", "", "")
        );
        assert_eq!(st.temp_c, 29.0);
    }

    /// Frames the same 700S sent in operate on 40 m (2026-12-14): its supplies, operating time and versions' hard
    /// fault record read as its front panel has them; nothing driven, so no current, dissipation or frequency.
    #[test]
    fn a_700s_supplies_and_clock_are_read() {
        let t0 = Instant::now();
        let mut a = Acom::new("test", t0);
        let mut bytes = h("55111e030801020102010101000002013232303237312020202020200176");
        bytes.extend(h("5527150000000000581b841c00000000000000005c"));
        bytes.extend(h("552f4861109d9112000000001a00a00d3601000000000000000000000000000000000000e013fd00b20100000000000000000000000000000000b20100000000000070ffff0300be"));
        a.on_bytes(&bytes, t0);
        let st = a.st();
        assert_eq!((st.state, st.band, st.band_lo_khz, st.band_hi_khz), (State::Operate, 0b1100, 7000, 7300));
        assert_eq!(super::super::bands_name(st.band), "60/40 m");
        assert_eq!(st.hard_faults, 1);
        assert_eq!(st.op_time_s, 1_707_424, "474:17:04");
        assert_eq!((st.vcc5_v, st.vcc26_v, st.hv_v), (5.088, 25.3, 43.4));
        assert_eq!((st.drain_a, st.diss_w, st.dc_in_w, st.carrier_khz), (0.0, 0.0, 0.0, 0));
        assert_eq!((st.warning.as_str(), st.fault.as_str(), st.fault_detail.as_str()), ("CAT error", "", ""));
        assert_eq!(st.temp_c, 37.0, "as its own display read it");
    }

    /// The fields that move while it transmits, at their offsets and scales.
    #[test]
    fn transmit_readings_are_read() {
        let mut p = status(MODE_TX, 5, 0xFF)[3..71].to_vec();
        p[5..7].copy_from_slice(&9_150u16.to_le_bytes()); // 8: DC input 915.0 W
        p[25..27].copy_from_slice(&4_350u16.to_le_bytes()); // 28: dissipation 435.0 W
        p[37..39].copy_from_slice(&478u16.to_le_bytes()); // 40: HV 47.8 V
        p[41..43].copy_from_slice(&19_250u16.to_le_bytes()); // 44: 19.25 A
        p[45..47].copy_from_slice(&14_074u16.to_le_bytes()); // 48: 14074 kHz
        p[63] = 13; // 66: a fault
        p[64..66].copy_from_slice(&0x0102u16.to_le_bytes()); // 67: its parameter
        let t0 = Instant::now();
        let mut a = up(t0);
        a.on_bytes(&frame(MSG_STATUS, &p), t0);
        let st = a.st();
        assert_eq!(
            (st.state, st.dc_in_w, st.diss_w, st.hv_v, st.drain_a),
            (State::Transmitting, 915.0, 435.0, 47.8, 19.25)
        );
        assert_eq!((st.carrier_khz, st.fwd_w), (14_074, 480.0));
        assert_eq!((st.fault.as_str(), st.fault_detail.as_str()), ("PA load SWR too high", "parameter 258"));
    }

    #[test]
    fn parser_finds_frames_in_noise_and_pieces() {
        let mut p = Parser::default();
        let s = status(MODE_OPERATE, 5, 0xFF);
        // noise: an unknown type is skipped at once; a frame in two pieces
        let mut bytes = vec![0x00, 0x55, 0x92, 0x55];
        bytes.extend_from_slice(&s[..30]);
        assert!(p.push(&bytes).is_empty());
        assert_eq!(p.push(&s[30..]), vec![s.clone()]);
        // a false start with a known type and a long length: waited on, then its checksum fails and both frames come
        let mut bytes = vec![0x55, 0x13, 0x55];
        bytes.extend_from_slice(&s);
        assert!(p.push(&bytes).is_empty());
        assert_eq!(p.push(&s), vec![s.clone(), s.clone()]);
        // a bad checksum is skipped, the next frame found
        let mut bad = s.clone();
        bad[40] ^= 1;
        bad.extend_from_slice(&versions());
        assert_eq!(p.push(&bad), vec![versions()]);
    }

    fn up(now: Instant) -> Acom {
        let mut a = Acom::new("test", now);
        assert_eq!(a.start(now), vec![request(MSG_VERSIONS)]);
        let out = a.on_bytes(&versions(), now);
        assert_eq!(out, vec![ack(MSG_VERSIONS), telemetry(true)]);
        assert_eq!(
            (a.st.link, a.st.model.as_str(), a.st.firmware.as_str(), a.st.serial.as_str()),
            (Link::Up, "ACOM 600S", "2.7", "AC7001234567")
        );
        a
    }

    /// Seen on a 700S (2026-12-16): for minutes it ignored every frame sent (Standby, who it is), its status still
    /// coming, frozen at Operate though keyed. A command not taken is said and the link checked; no answer to that
    /// and the link is not listening, its state published as not known; answering again, it's trusted again.
    #[test]
    fn a_command_not_taken_is_said_and_a_deaf_link_is_not_trusted() {
        use super::super::{PROBE_WAIT, REPROBE, TAKE_WAIT};
        let t0 = Instant::now();
        let mut s = Session::new(Box::new(up(t0)));
        let ms = |n: u64| t0 + Duration::from_millis(n);
        s.on_bytes(&status(MODE_OPERATE, 6, 0xFF), t0);
        let tx = TxView::default();
        // Taken: nothing said.
        assert_eq!(s.command(Command::Standby, tx, ms(100)), Ok(vec![set_mode(MODE_STANDBY)]));
        for t in (400..=4_000).step_by(200) {
            s.on_bytes(&status(MODE_STANDBY, 6, 0xFF), ms(t));
            assert!(s.tick(ms(t), tx).is_empty(), "{t}");
        }
        assert_eq!(s.view().note, "");
        // Not taken: said after TAKE_WAIT, and who it is asked.
        s.on_bytes(&status(MODE_STANDBY, 6, 0xFF), ms(4_800));
        assert_eq!(s.command(Command::Operate, tx, ms(5_000)), Ok(vec![set_mode(MODE_OPERATE)]));
        let mut t = 5_000;
        while t + 200 < 5_000 + TAKE_WAIT.as_millis() as u64 {
            t += 200;
            s.on_bytes(&status(MODE_STANDBY, 6, 0xFF), ms(t));
            assert!(s.tick(ms(t), tx).is_empty(), "{t}");
        }
        t += 200;
        assert_eq!(s.tick(ms(t), tx), vec![request(MSG_VERSIONS)]);
        assert!(s.view().note.contains("didn't take operate"), "{}", s.view().note);
        assert_eq!(s.view().state, State::Standby);
        // No answer, its status still coming: not listening, its state not known (not trusted).
        let asked = t;
        while t < asked + PROBE_WAIT.as_millis() as u64 {
            t += 200;
            s.on_bytes(&status(MODE_STANDBY, 6, 0xFF), ms(t));
            s.tick(ms(t), tx);
        }
        let v = s.view();
        assert!(v.note.contains("isn't listening"), "{}", v.note);
        assert_eq!((v.state, v.state_name.as_str()), (State::Unknown, "not listening"));
        assert!(v.now(ms(t), true).is_none());
        // Asked again every REPROBE.
        let mut again = vec![];
        while t < asked + REPROBE.as_millis() as u64 + 200 {
            t += 200;
            s.on_bytes(&status(MODE_STANDBY, 6, 0xFF), ms(t));
            again.extend(s.tick(ms(t), tx));
        }
        assert_eq!(again, vec![request(MSG_VERSIONS)]);
        // It answers: listening, trusted again.
        s.on_bytes(&versions(), ms(t + 50));
        assert!(s.tick(ms(t + 100), tx).is_empty());
        let v = s.view();
        assert_eq!((v.state, v.note.as_str(), v.model.as_str()), (State::Standby, "", "ACOM 600S"));
    }

    /// Already streaming when the port opened (a previous program left it so) and never saying who it is: asked
    /// after UNIDENT_WAIT; still nothing, not listening.
    #[test]
    fn a_link_that_never_says_what_it_is_is_checked() {
        use super::super::{PROBE_WAIT, UNIDENT_WAIT};
        let t0 = Instant::now();
        let mut s = Session::new(Box::new(Acom::new("test", t0)));
        s.start(t0);
        let tx = TxView::default();
        let mut t = 0u64;
        let mut sent = vec![];
        while t < UNIDENT_WAIT.as_millis() as u64 + PROBE_WAIT.as_millis() as u64 + 400 {
            t += 200;
            let now = t0 + Duration::from_millis(t);
            s.on_bytes(&status(MODE_OPERATE, 6, 0xFF), now);
            sent.extend(s.tick(now, tx));
        }
        assert_eq!(s.st().link, Link::Up);
        assert!(sent.contains(&request(MSG_VERSIONS)));
        assert_eq!(s.view().state, State::Unknown);
    }

    #[test]
    fn a_test_leaves_its_telemetry_alone() {
        let t0 = Instant::now();
        let mut a = Acom::new("test", t0);
        a.probing();
        assert_eq!(a.on_bytes(&versions(), t0), vec![ack(MSG_VERSIONS)]);
        assert!(a.identified());
    }

    #[test]
    fn status_is_read() {
        let t0 = Instant::now();
        let mut a = up(t0);
        assert_eq!(a.on_bytes(&status(MODE_OPERATE, 5, 0xFF), t0), vec![ack(MSG_STATUS)]);
        assert_eq!((a.st.state, a.st.band, a.st.fan, a.st.fault.as_str()), (State::Operate, 1 << 5, 3, ""));
        assert_eq!((a.st.drive_w, a.st.fwd_w, a.st.rev_w, a.st.swr), (5.2, 480.0, 12.0, 1.35));
        assert_eq!(a.st.temp_c, 40.0, "kelvin");
        a.on_bytes(&status(MODE_STANDBY, 5, 13), t0);
        assert_eq!((a.st.state, a.st.fault.as_str()), (State::Standby, "PA load SWR too high"));
        a.on_bytes(&status(9, 5, 0xFF), t0);
        assert_eq!((a.st.state, a.st.state_name.as_str()), (State::Menu, "system menu"));
        let mut p = status(0, 5, 0xFF)[3..71].to_vec();
        p[0] = COOLING;
        a.on_bytes(&frame(MSG_STATUS, &p), t0);
        assert_eq!((a.st.state, a.st.state_name.as_str()), (State::Cooling, ""));
    }

    #[test]
    fn its_bands_by_number() {
        assert_eq!(reported_band(1), 1 << 0);
        assert_eq!(reported_band(3), (1 << 2) | (1 << 3), "60 and 40 m share one");
        assert_eq!(reported_band(5), 1 << 5);
        assert_eq!(reported_band(10), 1 << 10);
        assert_eq!(reported_band(0), 0);
        // the command: ACOM Director's segments
        assert_eq!(
            (band_cmd(2), band_cmd(3), band_cmd(5), band_cmd(10), band_cmd(11)),
            (Some(3), Some(4), Some(6), Some(11), None)
        );
        for (i, b) in HAM.iter().enumerate().take(11) {
            assert_ne!(reported_band(band_cmd(i).unwrap() - u8::from(i >= 3)) & (1 << i), 0, "{}", b.name);
        }
    }

    fn tx(hz: f64) -> TxView {
        TxView { freq_hz: hz, keyed: false, transverter: false }
    }

    fn session(now: Instant) -> Session {
        let mut s = Session::new(Box::new(up(now)));
        s.d.st_mut().follow = true;
        s
    }

    #[test]
    fn band_follows_once_settled_and_never_keyed() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut s = session(t0);
        s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), t0); // on 20 m
        assert!(s.tick(t0, tx(14.074e6)).is_empty(), "already there");
        // tuned to 40 m: nothing until it rests there
        assert!(s.tick(t0, tx(7.074e6)).is_empty());
        assert!(s.tick(ms(200), tx(7.074e6)).is_empty());
        // keyed when it would go: held
        assert!(s.tick(ms(400), TxView { keyed: true, ..tx(7.074e6) }).is_empty());
        assert_eq!(s.tick(ms(450), tx(7.074e6)), vec![set_band(4)]);
        // not again while its answer is awaited; once more after; then a note
        assert!(s.tick(ms(600), tx(7.074e6)).is_empty());
        s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), ms(1900));
        assert_eq!(s.tick(ms(2000), tx(7.074e6)), vec![set_band(4)]);
        s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), ms(2900));
        assert!(s.tick(ms(3500), tx(7.074e6)).is_empty());
        assert!(s.st().note.contains("stayed on 20 m"), "{}", s.st().note);
        // it went: the note clears
        s.on_bytes(&status(MODE_OPERATE, 3, 0xFF), ms(3600));
        assert!(s.tick(ms(3600), tx(7.074e6)).is_empty());
        assert!(s.st().note.is_empty());
        // 60 m: the same setting covers it (it reports 60/40 m as one)
        assert!(s.tick(ms(3700), tx(5.357e6)).is_empty() && s.tick(ms(4100), tx(5.357e6)).is_empty());
    }

    #[test]
    fn one_reporting_no_band_is_asked_for_it() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut s = session(t0);
        s.on_bytes(&status(MODE_OPERATE, 0, 0xFF), t0);
        assert_eq!(s.st().band, 0);
        assert!(s.tick(t0, tx(14.074e6)).is_empty());
        assert_eq!(s.tick(ms(400), tx(14.074e6)), vec![set_band(6)]);
        let now = s.st().now(ms(400), true).unwrap();
        assert_eq!(now.refusal(14.074e6).as_deref(), Some("the ACOM 600S reports no band: asked for 20 m"));
        // still none after the tries: a note that says so
        s.on_bytes(&status(MODE_OPERATE, 0, 0xFF), ms(1900));
        assert_eq!(s.tick(ms(2000), tx(14.074e6)), vec![set_band(6)]);
        s.on_bytes(&status(MODE_OPERATE, 0, 0xFF), ms(2900));
        assert!(s.tick(ms(3500), tx(14.074e6)).is_empty());
        assert!(s.st().note.contains("reported no band when asked for 20 m"), "{}", s.st().note);
        // it answers on 20 m: keying goes ahead
        s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), ms(3600));
        assert!(s.tick(ms(3600), tx(14.074e6)).is_empty());
        assert_eq!(s.st().now(ms(3600), true).unwrap().refusal(14.074e6), None);
    }

    #[test]
    fn band_is_left_alone_off_its_bands_or_not_ready() {
        let t0 = Instant::now();
        let mut s = session(t0);
        s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), t0);
        let later = t0 + Duration::from_secs(1);
        assert!(s.tick(t0, tx(4.5e6)).is_empty() && s.tick(later, tx(4.5e6)).is_empty(), "on no band");
        let xv = TxView { transverter: true, ..tx(28.1e6) };
        assert!(s.tick(t0, xv).is_empty() && s.tick(later, xv).is_empty(), "a transverter's IF");
        s.on_bytes(&status(MODE_TX, 5, 0xFF), later);
        assert!(
            s.tick(later, tx(21.1e6)).is_empty() && s.tick(later + Duration::from_secs(1), tx(21.1e6)).is_empty(),
            "transmitting"
        );
        let l2 = later + Duration::from_secs(2);
        s.on_bytes(&status(10, 5, 0xFF), l2);
        assert!(s.tick(l2, tx(21.1e6)).is_empty(), "switching off");
        s.d.st_mut().follow = false;
        s.on_bytes(&status(MODE_STANDBY, 5, 0xFF), l2);
        assert!(s.tick(l2 + Duration::from_secs(1), tx(21.1e6)).is_empty(), "following off");
    }

    #[test]
    fn silence_drops_the_link_and_asks_again() {
        let t0 = Instant::now();
        let mut a = up(t0);
        assert_eq!(a.tick(t0 + SILENCE, TxView::default()), vec![request(MSG_VERSIONS)]);
        assert_eq!((a.st.link, a.st.state), (Link::NoAnswer, State::Unknown));
        assert!(a.tick(t0 + SILENCE + Duration::from_secs(1), TxView::default()).is_empty());
        assert_eq!(a.tick(t0 + SILENCE + HELLO_WAIT, TxView::default()), vec![request(MSG_VERSIONS)]);
        // a status alone (telemetry still on from before) brings it back
        a.on_bytes(&status(MODE_STANDBY, 2, 0xFF), t0 + Duration::from_secs(9));
        assert_eq!(a.st.link, Link::Up);
    }

    #[test]
    fn commands_go_only_when_they_can() {
        let t0 = Instant::now();
        let mut s = session(t0);
        let cmd = |s: &mut Session, c, keyed| s.command(c, TxView { keyed, ..tx(0.0) }, t0);
        assert_eq!(cmd(&mut s, Command::Operate, false), Err("its state isn't known yet".into()));
        s.on_bytes(&status(MODE_STANDBY, 5, 0xFF), t0);
        assert_eq!(cmd(&mut s, Command::Operate, false), Ok(vec![set_mode(MODE_OPERATE)]));
        assert_eq!(cmd(&mut s, Command::Standby, false), Ok(vec![set_mode(MODE_STANDBY)]));
        assert_eq!(cmd(&mut s, Command::PowerOff, false), Ok(vec![set_mode(10)]));
        assert_eq!(cmd(&mut s, Command::PowerOn, false), Err("it's on already".into()));
        assert_eq!(cmd(&mut s, Command::ClearFaults, false), Ok(vec![clear_faults()]));
        assert!(cmd(&mut s, Command::Level, false).unwrap_err().contains("can't"));
        // never while transmitting: the radio keyed, or the amplifier saying so
        for c in [Command::Operate, Command::Standby, Command::PowerOff, Command::ClearFaults] {
            assert_eq!(cmd(&mut s, c, true), Err("not while transmitting".into()));
        }
        s.on_bytes(&status(MODE_TX, 5, 0xFF), t0);
        assert_eq!(cmd(&mut s, Command::Standby, false), Err("not while transmitting".into()));
        // switching off: operate refused, switching off again too
        s.on_bytes(&status(10, 5, 0xFF), t0);
        assert_eq!(cmd(&mut s, Command::Operate, false), Err("not while it's switching off".into()));
        assert_eq!(cmd(&mut s, Command::PowerOff, false), Err("it's switching off already".into()));
        s.on_bytes(&status(9, 5, 0xFF), t0);
        assert_eq!(cmd(&mut s, Command::Operate, false), Err("not while it's system menu".into()));
        // gone quiet: only switching on (its lines: no frame)
        s.tick(t0 + SILENCE, tx(0.0));
        assert_eq!(cmd(&mut s, Command::Operate, false), Err("the amplifier doesn't answer".into()));
        assert_eq!(cmd(&mut s, Command::PowerOn, false), Ok(vec![]));
        s.d.st_mut().powering = true;
        assert_eq!(check(s.st(), Command::PowerOn, false), Err("it's being switched on".into()));
    }
}
