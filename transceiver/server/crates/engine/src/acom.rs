//! An ACOM solid-state amplifier (500S, 600S, 700S, 1200S, 2020S) on a serial port of the server computer: its band
//! follows the transmit frequency, and its state is read back.
//!
//! The amplifier's remote RS-232 protocol (9600 8N1, DTR and RTS low): frames `0x55, type, length, payload, checksum`,
//! the length counting the whole frame and every byte of it summing to 0 mod 256. The host asks for message 0x11 (the
//! amplifier's versions), turns on its telemetry (0x92) when that comes back, acknowledges each frame it gets (0x86,
//! its type), and turns telemetry off (0x91) when it lets go. Commands are 0x81 with `sub, 0, arg, 0`: 0x01 asks for a
//! message, 0x02 sets the mode, 0x09 the band. The status message (0x2F, 72 bytes) streams while telemetry is on.
//! Known from ACOM Director Plus 0.6.0 (M0YOM) and ACOM Controller (SM7IUN); ACOM give it out through dealers.
//!
//! Keying is not this module's: the radio's PTT output keys the amplifier. Its band is changed only while the radio
//! is unkeyed and the amplifier says it isn't transmitting (a change under power is a hot-switching fault), and only
//! once the frequency has rested on a band a moment (tuning across bands doesn't click every relay on the way).

use crate::tx::TxStatus;
use parking_lot::Mutex;
use std::io::{ErrorKind, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The settings: the serial port (its name as the system gives it: `/dev/ttyUSB0`, `COM3`), whether the band
/// follows the transmit frequency, whether the amplifier is switched on with the link (the radio taken) and off when
/// the radio is let go, and whether transmitting waits while it's in line on another band than the radio's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub port: String,
    pub follow: bool,
    pub auto_power: bool,
    pub guard: bool,
}

/// Where the link stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    /// Opening the port (or waiting to try it again: `Status::error` says why).
    #[default]
    Opening,
    /// The port is open; the amplifier hasn't answered (off, or another cable).
    NoAnswer,
    /// The amplifier answers.
    Up,
}

/// What's known of the amplifier.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub port: String,
    pub link: Link,
    /// Why the port can't be used ("" none).
    pub error: String,
    /// From its versions (0x11): the model's code (`model_name`), firmware, serial number.
    pub model: u8,
    pub firmware: String,
    pub serial: String,
    /// From its status (0x2F): the mode (`mode_name`; 0 none yet), its band (its own numbering, `amp_band_name`;
    /// 0 not known), the fan's step, and the readings.
    pub mode: u8,
    pub band: u8,
    pub fan: u8,
    pub drive_w: f32,
    pub fwd_w: f32,
    pub rev_w: f32,
    pub swr: f32,
    /// The PA's temperature as sent (`temp_c`).
    pub temp_raw: u16,
    /// From its band state (0x27, once a second): the band's edges, kHz (0: not known).
    pub band_lo_khz: u16,
    pub band_hi_khz: u16,
    /// The fault it reports (`fault_name`), None while none.
    pub fault: Option<u8>,
    /// Band following: on, the band wanted for the transmit frequency (the amplifier's numbering; 0: none, as when
    /// the frequency is on none of its bands or a transverter is in use), and a note when it didn't follow.
    pub follow: bool,
    pub want: u8,
    pub note: String,
    /// Switching it on now (its remote power-on lines raised).
    pub powering: bool,
    /// Frames received.
    pub frames: u64,
}

impl Status {
    /// The PA's temperature, °C: the reading less an offset by model (ACOM Controller's; a 700S's 282 reads room
    /// temperature cold, where ACOM Director's Kelvin read 9 °C high).
    pub fn temp_c(&self) -> f32 {
        let off = match self.model {
            1 => 273.0,
            2 => 281.0,
            _ => 282.0,
        };
        self.temp_raw as f32 - off
    }
}

/// The model, by its code in the versions message (3 from a 700S; 1 and 2 as ACOM Director has them).
pub fn model_name(code: u8) -> &'static str {
    match code {
        1 => "ACOM 600S",
        2 => "ACOM 1200S",
        3 => "ACOM 700S",
        _ => "ACOM",
    }
}

/// A band: where it is (Hz), the amplifier's number for it (as its status reports), and the number its band command
/// takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub name: &'static str,
    pub lo: f64,
    pub hi: f64,
    pub amp: u8,
    pub cmd: u8,
}

/// The bands. The amplifier reports its band in its own numbering (status byte 69's low nibble: 60 m and 40 m share
/// one); its band command takes ACOM Director's segments (1–11, 60 m apart from 40 m). Both seen on a 700S (firmware
/// 1.8): command 6 put it on 20 m, reported as 5, edges 14000–14350 kHz, within 0.2 s. What it reports after each
/// change is checked all the same (`Status::note` if it went elsewhere).
pub const BANDS: &[Band] = &[
    Band {
        name: "160 m",
        lo: 1.8e6,
        hi: 2.0e6,
        amp: 1,
        cmd: 1,
    },
    Band {
        name: "80 m",
        lo: 3.5e6,
        hi: 4.0e6,
        amp: 2,
        cmd: 2,
    },
    Band {
        name: "60 m",
        lo: 5.06e6,
        hi: 5.45e6,
        amp: 3,
        cmd: 3,
    },
    Band {
        name: "40 m",
        lo: 7.0e6,
        hi: 7.3e6,
        amp: 3,
        cmd: 4,
    },
    Band {
        name: "30 m",
        lo: 10.1e6,
        hi: 10.15e6,
        amp: 4,
        cmd: 5,
    },
    Band {
        name: "20 m",
        lo: 14.0e6,
        hi: 14.35e6,
        amp: 5,
        cmd: 6,
    },
    Band {
        name: "17 m",
        lo: 18.068e6,
        hi: 18.168e6,
        amp: 6,
        cmd: 7,
    },
    Band {
        name: "15 m",
        lo: 21.0e6,
        hi: 21.45e6,
        amp: 7,
        cmd: 8,
    },
    Band {
        name: "12 m",
        lo: 24.89e6,
        hi: 24.99e6,
        amp: 8,
        cmd: 9,
    },
    Band {
        name: "10 m",
        lo: 28.0e6,
        hi: 29.7e6,
        amp: 9,
        cmd: 10,
    },
    Band {
        name: "6 m",
        lo: 50.0e6,
        hi: 54.0e6,
        amp: 10,
        cmd: 11,
    },
];

pub fn band_of(hz: f64) -> Option<&'static Band> {
    BANDS.iter().find(|b| hz >= b.lo && hz <= b.hi)
}

/// The amplifier's band number, by name.
pub fn amp_band_name(n: u8) -> &'static str {
    match n {
        1 => "160 m",
        2 => "80 m",
        3 => "60/40 m",
        4 => "30 m",
        5 => "20 m",
        6 => "17 m",
        7 => "15 m",
        8 => "12 m",
        9 => "10 m",
        10 => "6 m",
        11 => "4 m",
        _ => "",
    }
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

/// The transmitter as band following sees it.
#[derive(Clone, Copy, Debug, Default)]
pub struct TxView {
    pub freq_hz: f64,
    pub keyed: bool,
    pub transverter: bool,
}

/// The frequency must rest on a band this long before the amplifier is moved to it.
pub const SETTLE: Duration = Duration::from_millis(300);
/// The amplifier's answer to a band command is waited for this long; it's asked again once, then a note says so.
pub const BAND_WAIT: Duration = Duration::from_millis(1500);
const BAND_TRIES: u32 = 2;
/// No answer to the versions request for this long: asked again.
pub const HELLO_WAIT: Duration = Duration::from_secs(5);
/// Nothing from the amplifier for this long once it answered: it's gone (switched off, unplugged).
pub const SILENCE: Duration = Duration::from_secs(3);

/// The protocol, without the port: bytes in, frames out.
pub struct Session {
    pub st: Status,
    parser: Parser,
    detected: bool,
    hello_at: Instant,
    last_rx: Option<Instant>,
    /// The band the frequency is on and since when.
    rest: Option<(u8, Instant)>,
    /// The band command last sent: the amplifier's number wanted, when, how many times.
    sent: Option<(u8, Instant, u32)>,
}

impl Session {
    pub fn new(port: &str, follow: bool, now: Instant) -> Session {
        Session {
            st: Status {
                port: port.to_string(),
                follow,
                link: Link::NoAnswer,
                ..Default::default()
            },
            parser: Parser::default(),
            detected: false,
            hello_at: now,
            last_rx: None,
            rest: None,
            sent: None,
        }
    }

    /// The first frames: the versions asked for.
    pub fn start(&mut self, now: Instant) -> Vec<Vec<u8>> {
        self.hello_at = now;
        vec![request(MSG_VERSIONS)]
    }

    pub fn on_bytes(&mut self, data: &[u8], now: Instant) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for f in self.parser.push(data) {
            self.st.frames += 1;
            self.last_rx = Some(now);
            out.push(ack(f[1]));
            match f[1] {
                MSG_VERSIONS if f.len() >= 30 => {
                    self.st.model = f[3];
                    self.st.firmware = format!("{}.{}", f[5], f[4]);
                    self.st.serial = f[16..28]
                        .iter()
                        .map(|&c| c as char)
                        .filter(|c| !c.is_control())
                        .collect::<String>()
                        .trim()
                        .to_string();
                    if !self.detected {
                        out.push(telemetry(true));
                    }
                    self.up();
                }
                MSG_STATUS if f.len() >= 68 => {
                    self.st.mode = if f[3] == COOLING { COOLING } else { f[3] >> 4 };
                    self.st.temp_raw = u16le(&f, 16);
                    self.st.drive_w = u16le(&f, 20) as f32 / 10.0;
                    self.st.fwd_w = u16le(&f, 22) as f32;
                    self.st.rev_w = u16le(&f, 24) as f32;
                    self.st.swr = u16le(&f, 26) as f32 / 100.0;
                    self.st.fault = Some(f[66]).filter(|&c| c != 0xFF);
                    if f.len() >= 71 {
                        self.st.band = f[69] & 0x0F;
                        self.st.fan = f[69] >> 4;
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

    /// A mode command's frames (`check` first; switching on is the port's lines, not a frame: none here).
    pub fn command(&mut self, c: Command, tx: TxView) -> Result<Vec<Vec<u8>>, String> {
        check(&self.st, c, tx.keyed)?;
        Ok(match c {
            Command::Operate => vec![set_mode(MODE_OPERATE)],
            Command::Standby => vec![set_mode(MODE_STANDBY)],
            Command::PowerOff => vec![set_mode(10)],
            Command::PowerOn => vec![],
        })
    }

    fn up(&mut self) {
        self.detected = true;
        self.st.link = Link::Up;
    }

    /// Time passing: ask again for an amplifier that doesn't answer; move its band to the transmit frequency's.
    pub fn tick(&mut self, now: Instant, tx: TxView) -> Vec<Vec<u8>> {
        if self.detected && self.last_rx.is_some_and(|t| now.duration_since(t) >= SILENCE) {
            self.detected = false;
            self.st.link = Link::NoAnswer;
            self.st.mode = 0;
            self.sent = None;
            self.hello_at = now;
            return vec![request(MSG_VERSIONS)];
        }
        if !self.detected {
            if now.duration_since(self.hello_at) >= HELLO_WAIT {
                self.hello_at = now;
                return vec![request(MSG_VERSIONS)];
            }
            return vec![];
        }
        self.follow(now, tx)
    }

    fn follow(&mut self, now: Instant, tx: TxView) -> Vec<Vec<u8>> {
        let want = if !self.st.follow || tx.transverter {
            None
        } else {
            band_of(tx.freq_hz)
        };
        self.st.want = want.map_or(0, |b| b.amp);
        let Some(b) = want else {
            (self.rest, self.sent) = (None, None);
            self.st.note.clear();
            return vec![];
        };
        match self.rest {
            Some((cmd, _)) if cmd == b.cmd => {}
            _ => {
                self.rest = Some((b.cmd, now));
                self.sent = None;
                self.st.note.clear();
            }
        }
        let settled = self.rest.is_some_and(|(_, t)| now.duration_since(t) >= SETTLE);
        // Never under power: the radio keyed, or the amplifier transmitting; and only in standby or operate.
        if !settled || tx.keyed || !matches!(self.st.mode, MODE_STANDBY | MODE_OPERATE) || self.st.band == 0 {
            return vec![];
        }
        if self.st.band == b.amp {
            self.sent = None;
            self.st.note.clear();
            return vec![];
        }
        match self.sent {
            Some((amp, t, n)) if amp == b.amp => {
                if now.duration_since(t) < BAND_WAIT {
                    return vec![];
                }
                if n >= BAND_TRIES {
                    if self.st.note.is_empty() {
                        self.st.note = format!(
                            "the amplifier stayed on {} when asked for {}",
                            amp_band_name(self.st.band),
                            b.name
                        );
                        tracing::warn!("ACOM on {}: {}", self.st.port, self.st.note);
                    }
                    return vec![];
                }
                self.sent = Some((amp, now, n + 1));
            }
            _ => self.sent = Some((b.amp, now, 1)),
        }
        tracing::info!(
            "ACOM on {}: band {} (from {})",
            self.st.port,
            b.name,
            amp_band_name(self.st.band)
        );
        vec![set_band(b.cmd)]
    }
}

/// The amplifier as the transmitter sees it, from its latest status frame (None: no link, or not answering). While it
/// transmits (in operate, keyed) its readings are the power and SWR at the antenna, where the radio's bridge sees only
/// its input; in standby it's bypassed and the radio's own readings are the antenna's. Its mode and band guard keying:
/// in line on another band than the radio's, transmitting is refused.
#[derive(Clone, Debug, PartialEq)]
pub struct AmpNow {
    pub at: Instant,
    pub model: String,
    pub mode: u8,
    /// Its own band number (`amp_band_name`; 0: not known).
    pub band: u8,
    pub fwd_w: f32,
    pub rev_w: f32,
    /// None: too little power to tell.
    pub swr: Option<f32>,
    pub drive_w: f32,
    /// Its temperature (°C; 0: not known).
    pub temp_c: f32,
    /// Moving to the radio's band now (band following).
    pub moving: bool,
    /// Transmitting waits while it's in line on another band (the setting).
    pub guard: bool,
}

/// A frame this old is no longer the amplifier's state (it reports about 5 times a second).
pub const FRESH: Duration = Duration::from_millis(600);

pub type Shared = Arc<Mutex<Option<AmpNow>>>;

impl AmpNow {
    pub fn fresh(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) < FRESH
    }

    /// Transmitting, its readings fresh: they stand for the antenna's.
    pub fn reading(&self, now: Instant) -> Option<&AmpNow> {
        (self.mode == MODE_TX && self.fresh(now)).then_some(self)
    }

    /// Why keying at `freq_hz` must wait: in line (operate) and not on that frequency's band (another band, its band
    /// not known, or a frequency it has no band for). In standby it's bypassed: nothing to wait for.
    pub fn refusal(&self, freq_hz: f64) -> Option<String> {
        if !self.guard || !matches!(self.mode, MODE_OPERATE | MODE_TX) {
            return None;
        }
        let mhz = freq_hz / 1e6;
        let Some(b) = band_of(freq_hz) else {
            return Some(format!("the {} is in operate, but has no band for {mhz:.3} MHz: put it in standby", self.model));
        };
        if self.band == b.amp {
            return None;
        }
        Some(match (self.band, self.moving) {
            (_, true) => format!("the {} is moving to {}", self.model, b.name),
            (0, _) => format!("the {} is in operate, its band not known yet", self.model),
            (have, _) => format!(
                "the {} is on {}, not {} ({mhz:.3} MHz): set its band, or put it in standby",
                self.model,
                amp_band_name(have),
                b.name
            ),
        })
    }
}

impl Status {
    /// As the transmitter sees it (None unless answering).
    pub fn now(&self, at: Instant, guard: bool) -> Option<AmpNow> {
        (self.link == Link::Up && self.mode != 0).then(|| AmpNow {
            at,
            model: model_name(self.model).into(),
            mode: self.mode,
            band: self.band,
            fwd_w: self.fwd_w,
            rev_w: self.rev_w,
            swr: (self.fwd_w >= 1.0 && self.swr >= 1.0).then_some(self.swr),
            drive_w: self.drive_w,
            temp_c: self.temp_c(),
            moving: self.follow && self.want != 0 && self.want != self.band,
            guard,
        })
    }
}

/// What the operator can do to the amplifier. Keying isn't among them: the radio's PTT output keys it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// In line: it amplifies when keyed.
    Operate,
    /// Bypassed: the radio's signal goes straight through.
    Standby,
    /// Its own switch-off (and cooling, if it's warm).
    PowerOff,
    /// Its remote power-on input: pins 6 (DSR) and 8 (CTS) of its RS-232 port, both raised (by the host's DTR and RTS,
    /// as a cable with those crossed gives them) until it answers. One alone doesn't do it; a second is too short
    /// (it starts, then stops); held, it answers in about 1.5 s and stays on when they drop (a 700S).
    PowerOn,
}

impl Command {
    pub fn name(self) -> &'static str {
        match self {
            Command::Operate => "operate",
            Command::Standby => "standby",
            Command::PowerOff => "switch off",
            Command::PowerOn => "switch on",
        }
    }
}

/// Whether a command may go now, and why not: never while transmitting (the radio keyed or the amplifier saying so:
/// its relays would switch under power), and only from the states it makes sense in.
pub fn check(st: &Status, c: Command, keyed: bool) -> Result<(), String> {
    if c == Command::PowerOn {
        return match st.link {
            Link::Up => Err("it's on already".into()),
            _ if st.powering => Err("it's being switched on".into()),
            Link::Opening if st.error.is_empty() => Err("its serial port isn't open yet".into()),
            Link::Opening => Err(format!("its serial port can't be opened: {}", st.error)),
            Link::NoAnswer => Ok(()),
        };
    }
    if st.link != Link::Up {
        return Err("the amplifier doesn't answer".into());
    }
    if keyed || st.mode == MODE_TX {
        return Err("not while transmitting".into());
    }
    match (c, st.mode) {
        (Command::Operate | Command::Standby, MODE_STANDBY | MODE_OPERATE) => Ok(()),
        (Command::PowerOff, 10 | COOLING) => Err("it's switching off already".into()),
        (Command::PowerOff, m) if m != 0 => Ok(()),
        (_, 0) => Err("its state isn't known yet".into()),
        (_, m) => Err(format!("not while it's {}", mode_name(m))),
    }
}

/// How long the power-on lines are held at most, and how often it's asked for its versions meanwhile.
pub const POWER_ON_HOLD: Duration = Duration::from_secs(5);
const POWER_ON_ASK: Duration = Duration::from_millis(500);

/// The serial ports the system has: the name to open, and what it is (a USB adapter's maker and product, if it
/// says). On Linux a port with a stable name (`/dev/serial/by-id/...`, kept across reboots and replugging, where
/// `/dev/ttyUSB0` can become `ttyUSB1`) is listed by that; on macOS only the `/dev/cu.*` side of each device (its
/// `/dev/tty.*` twin waits for a carrier); on Windows `COM3` and the like.
#[derive(Clone, Debug, serde::Serialize)]
pub struct PortInfo {
    pub name: String,
    pub description: String,
}

pub fn ports() -> Result<Vec<PortInfo>, String> {
    let by_id = stable_names();
    let mut l: Vec<PortInfo> = serialport::available_ports()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|p| !(cfg!(target_os = "macos") && p.port_name.starts_with("/dev/tty.")))
        .map(|p| {
            let mut description = match p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    let s = [u.manufacturer, u.product]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if s.is_empty() {
                        format!("USB {:04x}:{:04x}", u.vid, u.pid)
                    } else {
                        s
                    }
                }
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                serialport::SerialPortType::PciPort => "built in".into(),
                serialport::SerialPortType::Unknown => String::new(),
            };
            let name = match by_id.iter().find(|(_, dev)| *dev == p.port_name) {
                Some((stable, _)) => {
                    description = if description.is_empty() {
                        p.port_name.clone()
                    } else {
                        format!("{description} ({})", p.port_name)
                    };
                    stable.clone()
                }
                None => p.port_name,
            };
            PortInfo { name, description }
        })
        .collect();
    l.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(l)
}

/// Linux's stable names for serial devices: (`/dev/serial/by-id/...`, the device it points at).
fn stable_names() -> Vec<(String, String)> {
    let Ok(dir) = std::fs::read_dir("/dev/serial/by-id") else {
        return vec![];
    };
    dir.flatten()
        .filter_map(|e| {
            let dev = std::fs::canonicalize(e.path()).ok()?;
            Some((
                e.path().to_string_lossy().into_owned(),
                dev.to_string_lossy().into_owned(),
            ))
        })
        .collect()
}

/// What a test of a port found: the amplifier's model, firmware and serial number, and its mode and band if its
/// telemetry was already on.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Probe {
    pub model: String,
    pub firmware: String,
    pub serial: String,
    pub mode: String,
    pub band: String,
}

/// Test a port: open it, ask for the amplifier's versions, and wait up to `wait` for them. Nothing else is sent but
/// acknowledgements (no telemetry, mode or band command). The error says what went wrong in words for the page.
pub fn probe(port: &str, wait: Duration) -> Result<Probe, String> {
    let mut p = serialport::new(port, 9600)
        .data_bits(serialport::DataBits::Eight)
        .parity(serialport::Parity::None)
        .stop_bits(serialport::StopBits::One)
        .flow_control(serialport::FlowControl::None)
        .timeout(Duration::from_millis(50))
        .open()
        .map_err(|e| match e.kind() {
            serialport::ErrorKind::NoDevice => format!("{port}: no such port, or it's in use"),
            serialport::ErrorKind::Io(ErrorKind::PermissionDenied) => {
                format!("{port}: permission denied (on Linux, the server's user needs to be in the dialout group)")
            }
            _ => format!("{port}: {e}"),
        })?;
    let _ = p.write_data_terminal_ready(false);
    let _ = p.write_request_to_send(false);
    let t0 = Instant::now();
    let mut s = Session::new(port, false, t0);
    p.write_all(&s.start(t0).concat()).map_err(|e| format!("{port}: {e}"))?;
    let mut buf = [0u8; 256];
    while t0.elapsed() < wait {
        let n = match p.read(&mut buf) {
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                ) =>
            {
                0
            }
            Err(e) => return Err(format!("{port}: {e}")),
        };
        for f in s.on_bytes(&buf[..n], Instant::now()) {
            // (acknowledgements only: the telemetry it would turn on stays as it was)
            if f[1] == 0x86 {
                let _ = p.write_all(&f);
            }
        }
        if !s.st.firmware.is_empty() {
            // a moment more for a status frame, if telemetry is on
            if s.st.mode == 0 && t0.elapsed() < wait {
                let until = Instant::now() + Duration::from_millis(400);
                while Instant::now() < until && s.st.mode == 0 {
                    if let Ok(n) = p.read(&mut buf) {
                        s.on_bytes(&buf[..n], Instant::now());
                    }
                }
            }
            return Ok(Probe {
                model: model_name(s.st.model).into(),
                firmware: s.st.firmware.clone(),
                serial: s.st.serial.clone(),
                mode: mode_name(s.st.mode).into(),
                band: amp_band_name(s.st.band).into(),
            });
        }
    }
    Err(if s.st.frames > 0 {
        format!("{port}: something answers, but not with an ACOM amplifier's versions")
    } else {
        format!("{port}: no answer (is the amplifier on, and the cable its remote RS-232 port, not CAT?)")
    })
}

/// A radio's amplifier link: off, or a thread on its port.
pub struct Acom {
    tx: Arc<Mutex<TxStatus>>,
    amp: Shared,
    status: Arc<Mutex<Option<Status>>>,
    run: Mutex<Option<Runner>>,
}

struct Runner {
    /// The settings in force: band following and auto power change in place (the port is the thread's own).
    cfg: Arc<Mutex<Config>>,
    port: String,
    stop: Arc<AtomicBool>,
    /// Stopping because the radio is let go: auto power switches the amplifier off.
    release: Arc<AtomicBool>,
    cmds: crossbeam_channel::Sender<Command>,
    thread: JoinHandle<()>,
}

impl Runner {
    fn end(self, release: bool) {
        self.release.store(release, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.thread.join();
    }
}

impl Acom {
    pub fn new(tx: Arc<Mutex<TxStatus>>, amp: Shared) -> Acom {
        Acom { tx, amp, status: Default::default(), run: Mutex::new(None) }
    }

    /// The settings: on a port (a new port starts the link again; band following and auto power change in place, the
    /// amplifier left as it is), or off (left as it is too: only letting the radio go switches it off).
    pub fn set(&self, cfg: Option<Config>) {
        let mut run = self.run.lock();
        if let (Some(r), Some(c)) = (run.as_ref(), cfg.as_ref())
            && r.port == c.port
        {
            *r.cfg.lock() = c.clone();
            return;
        }
        if let Some(r) = run.take() {
            r.end(false);
        }
        *self.status.lock() = None;
        let Some(cfg) = cfg else { return };
        let stop = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let shared_cfg = Arc::new(Mutex::new(cfg.clone()));
        let (cmds, rx) = crossbeam_channel::unbounded();
        let link = LinkCtx { cfg: shared_cfg.clone(), stop: stop.clone(), release: release.clone(), shared: self.status.clone(), amp: self.amp.clone(), tx: self.tx.clone(), cmds: rx };
        match std::thread::Builder::new().name("acom".into()).spawn(move || run_port(link)) {
            Ok(thread) => *run = Some(Runner { cfg: shared_cfg, port: cfg.port, stop, release, cmds, thread }),
            Err(e) => tracing::warn!("ACOM: no thread: {e}"),
        }
    }

    /// The radio is let go (or the server stops): the link ends, and with auto power the amplifier is switched off.
    pub fn release(&self) {
        if let Some(r) = self.run.lock().take() {
            r.end(true);
        }
        *self.status.lock() = None;
    }

    /// Operate, standby, switch off or on: refused (and why) unless it can go now; else done by the link's thread.
    pub fn command(&self, c: Command) -> Result<(), String> {
        let run = self.run.lock();
        let r = run.as_ref().ok_or("no ACOM amplifier is set for this radio")?;
        let st = self.status.lock().clone().unwrap_or_default();
        check(&st, c, self.tx.lock().keyed)?;
        r.cmds.send(c).map_err(|_| "the amplifier's link has stopped".to_string())?;
        tracing::info!("ACOM on {}: {}", r.port, c.name());
        Ok(())
    }

    /// Where it stands; None while off.
    pub fn status(&self) -> Option<Status> {
        self.status.lock().clone()
    }
}

impl Drop for Acom {
    fn drop(&mut self) {
        self.release();
    }
}

/// Frames to the amplifier at least this far apart.
const GAP: Duration = Duration::from_millis(20);
/// Auto power: an amplifier that hasn't answered this long after the port opened is switched on.
pub const AUTO_ON_AFTER: Duration = Duration::from_millis(1500);

/// What the link's thread has.
struct LinkCtx {
    cfg: Arc<Mutex<Config>>,
    stop: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
    shared: Arc<Mutex<Option<Status>>>,
    amp: Shared,
    tx: Arc<Mutex<TxStatus>>,
    cmds: crossbeam_channel::Receiver<Command>,
}

type Port = Box<dyn serialport::SerialPort>;

/// The power-on lines raised (both: one alone doesn't do it).
fn power_lines(port: &mut Port, on: bool) -> serialport::Result<()> {
    port.write_data_terminal_ready(on)?;
    port.write_request_to_send(on)
}

fn run_port(l: LinkCtx) {
    let name = l.cfg.lock().port.clone();
    let blank = |l: &LinkCtx, error: String| {
        let c = l.cfg.lock();
        Status { port: c.port.clone(), follow: c.follow, error, ..Default::default() }
    };
    {
        let c = l.cfg.lock();
        tracing::info!("ACOM on {name}: band following {}, auto power {}", if c.follow { "on" } else { "off" }, if c.auto_power { "on" } else { "off" });
    }
    let publish = |s: Status| {
        // (a new status frame: the reading from it; the link gone, none)
        let mut r = l.amp.lock();
        if s.link != Link::Up {
            *r = None;
        } else if s.frames != l.shared.lock().as_ref().map_or(0, |o| o.frames) {
            *r = s.now(Instant::now(), l.cfg.lock().guard);
        }
        drop(r);
        *l.shared.lock() = Some(s);
    };
    // Auto power switches it on once per link (taking the radio), not again if it's switched off meanwhile; or when
    // auto power is turned on while the link runs.
    let mut auto_on = l.cfg.lock().auto_power;
    while !l.stop.load(Ordering::SeqCst) {
        publish(blank(&l, String::new()));
        let opened = serialport::new(&name, 9600)
            .data_bits(serialport::DataBits::Eight)
            .parity(serialport::Parity::None)
            .stop_bits(serialport::StopBits::One)
            .flow_control(serialport::FlowControl::None)
            .timeout(Duration::from_millis(50))
            .open();
        let mut port = match opened {
            Ok(p) => p,
            Err(e) => {
                tracing::debug!("ACOM on {name}: {e}");
                publish(blank(&l, e.to_string()));
                sleep_unless(&l.stop, Duration::from_secs(3));
                continue;
            }
        };
        let _ = power_lines(&mut port, false);
        let opened_at = Instant::now();
        let mut s = Session::new(&name, l.cfg.lock().follow, opened_at);
        let mut last = Instant::now() - GAP;
        let mut send = |port: &mut Port, frames: Vec<Vec<u8>>| -> std::io::Result<()> {
            for f in frames {
                let wait = GAP.saturating_sub(last.elapsed());
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
                port.write_all(&f)?;
                last = Instant::now();
            }
            Ok(())
        };
        let mut buf = [0u8; 256];
        // Switching on: since when, and when it was last asked for its versions.
        let mut powering: Option<(Instant, Instant)> = None;
        let mut auto_was = l.cfg.lock().auto_power;
        let first = s.start(Instant::now());
        let err = match send(&mut port, first) {
            Err(e) => e,
            Ok(()) => loop {
                let cfg = l.cfg.lock().clone();
                s.st.follow = cfg.follow;
                if cfg.auto_power && !auto_was {
                    auto_on = true;
                }
                auto_was = cfg.auto_power;
                if l.stop.load(Ordering::SeqCst) {
                    let _ = power_lines(&mut port, false);
                    let keyed = l.tx.lock().keyed;
                    if l.release.load(Ordering::SeqCst) && cfg.auto_power && check(&s.st, Command::PowerOff, keyed).is_ok() {
                        tracing::info!("ACOM on {name}: switched off (auto power: the radio let go)");
                        let _ = send(&mut port, vec![set_mode(10)]);
                    }
                    let _ = send(&mut port, vec![telemetry(false)]);
                    let _ = port.flush();
                    tracing::info!("ACOM on {name}: let go");
                    return;
                }
                let now = Instant::now();
                let frames = match port.read(&mut buf) {
                    Ok(n) => s.on_bytes(&buf[..n], now),
                    Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) => vec![],
                    Err(e) => break e,
                };
                let was = s.st.link;
                if let Err(e) = send(&mut port, frames) {
                    break e;
                }
                let keyed = l.tx.lock().keyed;
                let mut wanted: Vec<Command> = l.cmds.try_iter().collect();
                if auto_on && powering.is_none() {
                    if s.st.link == Link::Up {
                        auto_on = false;
                    } else if opened_at.elapsed() >= AUTO_ON_AFTER {
                        auto_on = false;
                        tracing::info!("ACOM on {name}: switching on (auto power)");
                        wanted.push(Command::PowerOn);
                    }
                }
                for c in wanted {
                    if let Err(e) = check(&s.st, c, keyed) {
                        tracing::info!("ACOM on {name}: not {}: {e}", c.name());
                        continue;
                    }
                    if c == Command::PowerOn {
                        if let Err(e) = power_lines(&mut port, true) {
                            tracing::warn!("ACOM on {name}: its power-on lines: {e}");
                            continue;
                        }
                        let now = Instant::now();
                        powering = Some((now, now - POWER_ON_ASK));
                        s.st.powering = true;
                        continue;
                    }
                    match s.command(c, TxView { keyed, ..Default::default() }) {
                        Ok(f) => {
                            if let Err(e) = send(&mut port, f) {
                                tracing::warn!("ACOM on {name}: {e}");
                            }
                        }
                        Err(e) => tracing::info!("ACOM on {name}: not {}: {e}", c.name()),
                    }
                }
                if let Some((since, asked)) = powering {
                    if s.st.link == Link::Up || since.elapsed() >= POWER_ON_HOLD {
                        let _ = power_lines(&mut port, false);
                        powering = None;
                        s.st.powering = false;
                        if s.st.link == Link::Up {
                            tracing::info!("ACOM on {name}: switched on in {} ms", since.elapsed().as_millis());
                        } else {
                            tracing::warn!("ACOM on {name}: no answer {} s after its power-on lines went up", POWER_ON_HOLD.as_secs());
                        }
                    } else if asked.elapsed() >= POWER_ON_ASK {
                        powering = Some((since, Instant::now()));
                        if let Err(e) = send(&mut port, vec![request(MSG_VERSIONS)]) {
                            break e;
                        }
                    }
                }
                let view = {
                    let t = l.tx.lock();
                    TxView { freq_hz: t.freq_hz, keyed: t.keyed, transverter: !t.transverter.is_empty() }
                };
                if let Err(e) = send(&mut port, s.tick(Instant::now(), view)) {
                    break e;
                }
                if s.st.link != was && s.st.link == Link::Up {
                    tracing::info!("ACOM on {name}: answering ({}, firmware {}, serial {})", model_name(s.st.model), s.st.firmware, s.st.serial);
                }
                publish(s.st.clone());
            },
        };
        tracing::warn!("ACOM on {name}: {err}");
        publish(blank(&l, err.to_string()));
        sleep_unless(&l.stop, Duration::from_secs(3));
    }
}

fn sleep_unless(stop: &AtomicBool, d: Duration) {
    let end = Instant::now() + d;
    while !stop.load(Ordering::SeqCst) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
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

    /// Frames a 700S sent (firmware 1.8, in standby on 160 m, its CAT input unused).
    #[test]
    fn a_700s_frames_are_read() {
        let h = |s: &str| {
            s.split(' ')
                .map(|b| u8::from_str_radix(b, 16).unwrap())
                .collect::<Vec<u8>>()
        };
        let t0 = Instant::now();
        let mut s = Session::new("test", true, t0);
        let mut bytes = h("55 11 1E 03 08 01 02 01 02 01 01 01 00 00 02 01 32 32 30 32 37 31 20 20 20 20 20 20 01 76");
        bytes.extend(h("55 27 15 00 00 00 00 00 08 07 D0 07 00 00 00 00 00 00 00 00 89"));
        bytes.extend(h("55 2F 48 51 04 89 91 12 00 00 00 00 19 00 14 B0 2E 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 DB 13 FD 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 70 FF FF 01 00 4D"));
        let out = s.on_bytes(&bytes, t0);
        assert_eq!(out, vec![ack(0x11), telemetry(true), ack(0x27), ack(0x2F)]);
        assert_eq!(
            (model_name(s.st.model), s.st.firmware.as_str(), s.st.serial.as_str()),
            ("ACOM 700S", "1.8", "220271")
        );
        assert_eq!(
            (
                s.st.mode,
                s.st.band,
                amp_band_name(s.st.band),
                s.st.band_lo_khz,
                s.st.band_hi_khz
            ),
            (MODE_STANDBY, 1, "160 m", 1800, 2000)
        );
        assert_eq!((s.st.fault, fault_name(112)), (Some(112), "CAT error"));
        assert_eq!(s.st.temp_c(), 20.0);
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

    fn up(now: Instant) -> Session {
        let mut s = Session::new("test", true, now);
        assert_eq!(s.start(now), vec![request(MSG_VERSIONS)]);
        let out = s.on_bytes(&versions(), now);
        assert_eq!(out, vec![ack(MSG_VERSIONS), telemetry(true)]);
        assert_eq!(
            (s.st.link, s.st.model, s.st.firmware.as_str(), s.st.serial.as_str()),
            (Link::Up, 1, "2.7", "AC7001234567")
        );
        s
    }

    #[test]
    fn status_is_read() {
        let t0 = Instant::now();
        let mut s = up(t0);
        assert_eq!(s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), t0), vec![ack(MSG_STATUS)]);
        assert_eq!((s.st.mode, s.st.band, s.st.fan, s.st.fault), (MODE_OPERATE, 5, 3, None));
        assert_eq!(
            (s.st.drive_w, s.st.fwd_w, s.st.rev_w, s.st.swr),
            (5.2, 480.0, 12.0, 1.35)
        );
        assert_eq!(s.st.temp_c(), 40.0, "a 600S: Kelvin");
        s.on_bytes(&status(MODE_STANDBY, 5, 13), t0);
        assert_eq!(
            (s.st.mode, s.st.fault, fault_name(13)),
            (MODE_STANDBY, Some(13), "PA load SWR too high")
        );
    }

    fn tx(hz: f64) -> TxView {
        TxView {
            freq_hz: hz,
            keyed: false,
            transverter: false,
        }
    }

    #[test]
    fn band_follows_once_settled_and_never_keyed() {
        let t0 = Instant::now();
        let mut s = up(t0);
        s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), t0); // on 20 m
        assert!(s.tick(t0, tx(14.074e6)).is_empty(), "already there");
        // tuned to 40 m: nothing until it rests there
        assert!(s.tick(t0, tx(7.074e6)).is_empty());
        assert!(s.tick(t0 + Duration::from_millis(200), tx(7.074e6)).is_empty());
        // keyed when it would go: held
        let k = TxView {
            keyed: true,
            ..tx(7.074e6)
        };
        assert!(s.tick(t0 + Duration::from_millis(400), k).is_empty());
        assert_eq!(s.tick(t0 + Duration::from_millis(450), tx(7.074e6)), vec![set_band(4)]);
        // not again while its answer is awaited; once more after; then a note
        assert!(s.tick(t0 + Duration::from_millis(600), tx(7.074e6)).is_empty());
        s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), t0 + Duration::from_millis(1900));
        assert_eq!(s.tick(t0 + Duration::from_millis(2000), tx(7.074e6)), vec![set_band(4)]);
        s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), t0 + Duration::from_millis(3900));
        assert!(s.tick(t0 + Duration::from_millis(4000), tx(7.074e6)).is_empty());
        assert!(s.st.note.contains("stayed on 20 m"), "{}", s.st.note);
        // it went: the note clears
        s.on_bytes(&status(MODE_OPERATE, 3, 0xFF), t0 + Duration::from_millis(4100));
        assert!(s.tick(t0 + Duration::from_millis(4100), tx(7.074e6)).is_empty());
        assert!(s.st.note.is_empty());
    }

    #[test]
    fn band_is_left_alone_off_its_bands_or_not_ready() {
        let t0 = Instant::now();
        let mut s = up(t0);
        s.on_bytes(&status(MODE_OPERATE, 5, 0xFF), t0);
        let later = t0 + Duration::from_secs(1);
        assert!(
            s.tick(t0, tx(4.5e6)).is_empty() && s.tick(later, tx(4.5e6)).is_empty(),
            "on no band"
        );
        let xv = TxView {
            transverter: true,
            ..tx(28.1e6)
        };
        assert!(
            s.tick(t0, xv).is_empty() && s.tick(later, xv).is_empty(),
            "a transverter's IF"
        );
        s.on_bytes(&status(MODE_TX, 5, 0xFF), later);
        assert!(
            s.tick(later, tx(21.1e6)).is_empty() && s.tick(later + Duration::from_secs(1), tx(21.1e6)).is_empty(),
            "transmitting"
        );
        let l2 = later + Duration::from_secs(2);
        s.on_bytes(&status(10, 5, 0xFF), l2);
        assert!(s.tick(l2, tx(21.1e6)).is_empty(), "switching off");
        s.st.follow = false;
        s.on_bytes(&status(MODE_STANDBY, 5, 0xFF), l2);
        assert!(
            s.tick(l2 + Duration::from_secs(1), tx(21.1e6)).is_empty(),
            "following off"
        );
    }

    #[test]
    fn silence_drops_the_link_and_asks_again() {
        let t0 = Instant::now();
        let mut s = up(t0);
        assert_eq!(s.tick(t0 + SILENCE, tx(0.0)), vec![request(MSG_VERSIONS)]);
        assert_eq!(s.st.link, Link::NoAnswer);
        assert!(s.tick(t0 + SILENCE + Duration::from_secs(1), tx(0.0)).is_empty());
        assert_eq!(s.tick(t0 + SILENCE + HELLO_WAIT, tx(0.0)), vec![request(MSG_VERSIONS)]);
        // a status alone (telemetry still on from before) brings it back
        s.on_bytes(&status(MODE_STANDBY, 2, 0xFF), t0 + Duration::from_secs(9));
        assert_eq!(s.st.link, Link::Up);
    }

    #[test]
    fn commands_go_only_when_they_can() {
        let t0 = Instant::now();
        let mut s = up(t0);
        assert_eq!(s.command(Command::Operate, tx(0.0)), Err("its state isn't known yet".into()));
        s.on_bytes(&status(MODE_STANDBY, 5, 0xFF), t0);
        assert_eq!(s.command(Command::Operate, tx(0.0)), Ok(vec![set_mode(MODE_OPERATE)]));
        assert_eq!(s.command(Command::Standby, tx(0.0)), Ok(vec![set_mode(MODE_STANDBY)]));
        assert_eq!(s.command(Command::PowerOff, tx(0.0)), Ok(vec![set_mode(10)]));
        assert_eq!(s.command(Command::PowerOn, tx(0.0)), Err("it's on already".into()));
        // never while transmitting: the radio keyed, or the amplifier saying so
        let keyed = TxView { keyed: true, ..tx(0.0) };
        for c in [Command::Operate, Command::Standby, Command::PowerOff] {
            assert_eq!(s.command(c, keyed), Err("not while transmitting".into()));
        }
        s.on_bytes(&status(MODE_TX, 5, 0xFF), t0);
        assert_eq!(s.command(Command::Standby, tx(0.0)), Err("not while transmitting".into()));
        // switching off: operate refused, switching off again too
        s.on_bytes(&status(10, 5, 0xFF), t0);
        assert_eq!(s.command(Command::Operate, tx(0.0)), Err("not while it's switching off".into()));
        assert_eq!(s.command(Command::PowerOff, tx(0.0)), Err("it's switching off already".into()));
        // gone quiet: only switching on
        s.tick(t0 + SILENCE, tx(0.0));
        assert_eq!(s.command(Command::Operate, tx(0.0)), Err("the amplifier doesn't answer".into()));
        assert_eq!(s.command(Command::PowerOn, tx(0.0)), Ok(vec![]));
        s.st.powering = true;
        assert_eq!(check(&s.st, Command::PowerOn, false), Err("it's being switched on".into()));
        let closed = Status { link: Link::Opening, error: "No such file or directory".into(), ..Default::default() };
        assert!(check(&closed, Command::PowerOn, false).unwrap_err().contains("can't be opened"));
    }

    #[test]
    fn keying_waits_for_the_amplifier_on_another_band() {
        let t0 = Instant::now();
        let mut st = Status { link: Link::Up, model: 3, mode: MODE_OPERATE, band: 5, follow: true, ..Default::default() };
        let now = |st: &Status, guard| st.now(t0, guard).unwrap();
        assert_eq!(now(&st, true).refusal(14.074e6), None);
        assert_eq!(
            now(&st, true).refusal(7.074e6).as_deref(),
            Some("the ACOM 700S is on 20 m, not 40 m (7.074 MHz): set its band, or put it in standby")
        );
        assert_eq!(now(&st, false).refusal(7.074e6), None, "the guard off");
        assert!(now(&st, true).refusal(5.0e6).unwrap().contains("no band for 5.000 MHz"));
        st.want = 3;
        assert_eq!(now(&st, true).refusal(7.074e6).as_deref(), Some("the ACOM 700S is moving to 40 m"));
        st.mode = MODE_STANDBY;
        assert_eq!(now(&st, true).refusal(7.074e6), None, "bypassed in standby");
        // transmitting: its readings stand for the antenna's, while fresh
        st.mode = MODE_TX;
        st.fwd_w = 650.0;
        st.swr = 1.3;
        let a = now(&st, true);
        assert_eq!(a.reading(t0).map(|r| r.swr), Some(Some(1.3)));
        assert!(a.reading(t0 + FRESH).is_none());
        st.mode = MODE_OPERATE;
        assert!(now(&st, true).reading(t0).is_none());
        assert!(Status { link: Link::NoAnswer, ..st }.now(t0, true).is_none());
    }

    #[test]
    fn bands_cover_the_hf_bands_once() {
        assert_eq!(band_of(14.074e6).map(|b| b.name), Some("20 m"));
        assert_eq!(band_of(5.357e6).map(|b| (b.amp, b.cmd)), Some((3, 3)));
        assert_eq!(band_of(7.1e6).map(|b| (b.amp, b.cmd)), Some((3, 4)));
        assert!(band_of(4.5e6).is_none() && band_of(0.0).is_none());
        for w in BANDS.windows(2) {
            assert!(w[0].hi < w[1].lo);
        }
    }
}
