//! Elecraft KXPA100 and KPA500 on their PC serial port: Elecraft's text protocol, `^CMD;` commands, polled one at a
//! time.
//!
//! KXPA100: "KXPA100 Amplifier Serial Command Reference", firmware 01.18 (2014). Its "PC DATA" 3.5 mm jack (a KXUSB
//! cable), 4800, 9600, 19200 or 38400 8N1 (38400 after a firmware load; Elecraft's own utility finds the speed by
//! trying each); fixed-length fields, leading zeros kept. It starts in operate, has no transmit flag (told here from
//! its output power) and no serial power on or off. It changes band from its own counter when driven; `^MT` with a
//! frequency sets the band and recalls the tuner's memory for it.
//!
//! KPA500: "KPA500 Programmer's Reference" rev A2 and its owner's manual. Its "RS232 (PC)" port, 4800 to 38400 8N1
//! (38400 as it comes); upper or lower case, replies upper case, bad commands ignored, SETs silent. While its front
//! panel is off its boot loader listens on the same port and acts on upper-case `P` (switch on), `D` (firmware
//! download: may need its rear switch to recover) and `I`: everything here is sent in lower case but the deliberate
//! `P`, and the KPA500 is never tried at other speeds (bytes at the wrong speed arrive as other bytes). No transmit
//! flag either.

use super::{Atu, Caps, Command, Driver, Link, PowerOn, Reading, State, Status, HF_6M};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const KXPA100_CAPS: Caps = Caps {
    kind: super::Kind::Kxpa100,
    maker: "Elecraft",
    family: "KXPA100",
    bauds: &[4800, 9600, 19200, 38400],
    default_baud: 38400,
    baud_auto: true,
    power_on: PowerOn::None,
    power_off: false,
    tx_reported: false,
    standby: true,
    band_set: true,
    guard: false,
    bands: HF_6M,
    readings: &[
        Reading::Fwd,
        Reading::Rev,
        Reading::Swr,
        Reading::Drive,
        Reading::Temp,
        Reading::SupplyV,
        Reading::DrainA,
        Reading::Diss,
        Reading::MeasuredKhz,
        Reading::SwrAtu,
    ],
    fault_clear: true,
    atu_modes: true,
    antennas: 2,
    antenna_next_only: false,
    levels: false,
    inputs: 0,
    serial_ptt: false,
    fresh: Duration::from_millis(1000),
    drive_full_w: 7.0,
    drive_max_w: 10.0,
    note: "Its PC DATA jack (3.5 mm, a KXUSB cable). Its speed is found by trying each unless one is set. The radio's PTT output keys it (PA KEY: ground to transmit); it can't be switched on or off over this link.",
};

pub const KPA500_CAPS: Caps = Caps {
    kind: super::Kind::Kpa500,
    maker: "Elecraft",
    family: "KPA500",
    bauds: &[4800, 9600, 19200, 38400],
    default_baud: 38400,
    baud_auto: false,
    power_on: PowerOn::Command,
    power_off: true,
    tx_reported: false,
    standby: true,
    band_set: true,
    guard: false,
    bands: HF_6M,
    readings: &[Reading::Fwd, Reading::Swr, Reading::Temp, Reading::SupplyV, Reading::DrainA],
    fault_clear: true,
    atu_modes: false,
    antennas: 0,
    antenna_next_only: false,
    levels: false,
    inputs: 0,
    serial_ptt: false,
    fresh: Duration::from_millis(1000),
    drive_full_w: 35.0,
    drive_max_w: 40.0,
    note: "Its RS232 (PC) port, not XCVR, at the speed its RS232 P menu is set to (38400 as it comes). The radio's PTT output keys it (PA KEY: ground to transmit).",
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Kxpa100,
    Kpa500,
}

/// A reply is waited for this long before the next poll.
const REPLY_WAIT: Duration = Duration::from_millis(300);
/// Asked what it is this often while it doesn't answer.
const HELLO_EVERY: Duration = Duration::from_secs(1);
/// Nothing from it this long once it answered: it's gone.
pub const SILENCE: Duration = Duration::from_secs(3);
/// After switching a KPA500 on: its boot loader's checks, with nothing sent meanwhile.
const BOOT_QUIET: Duration = Duration::from_secs(2);
/// Output power that means it's transmitting (W), in operate.
const TX_W: f32 = 1.0;

/// A KXPA100 fault: its code letter's meaning, and the detail's unit and scale.
fn kxpa_fault(code: char) -> (&'static str, &'static str, f32) {
    match code {
        'A' => ("no tuner match", "SWR", 10.0),
        'C' => ("drain current too high", "A", 10.0),
        'D' => ("dissipation too high", "W", 10.0),
        'H' => ("supply voltage too high", "V", 1000.0),
        'I' => ("input power too high", "W", 10.0),
        'L' => ("supply voltage too low", "V", 1000.0),
        'P' => ("output power too high", "W", 10.0),
        'R' => ("reflected power too high", "W", 10.0),
        'S' => ("SWR too high", "SWR", 10.0),
        'T' => ("temperature too high", "°C", 10.0),
        _ => ("", "", 1.0),
    }
}

/// A KPA500 fault by number (its owner's manual: the numbers a K3 shows; taken to be what `^FL` gives).
pub fn kpa500_fault(n: u32) -> &'static str {
    match n {
        2 => "PA current too high",
        4 => "PA temperature too high",
        6 => "drive power too high",
        8 => "60 V supply too high",
        9 => "reflected power too high",
        11 => "PA dissipation too high",
        12 => "output power too high",
        13 => "60 V supply failed",
        14 => "270 V supply failed",
        15 => "gain too high",
        _ => "",
    }
}

/// Digits only, as a number.
fn num(s: &str) -> Option<u32> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

pub struct Elecraft {
    model: Model,
    st: Status,
    buf: Vec<u8>,
    /// The GET awaiting its reply, and when it went.
    pending: Option<Instant>,
    /// Frames to send ahead of the polls (SETs and the GETs that read them back).
    queue: VecDeque<String>,
    step: usize,
    fast_i: usize,
    slow_i: usize,
    detected: bool,
    hello_at: Option<Instant>,
    last_rx: Option<Instant>,
    quiet_until: Option<Instant>,
    /// Operate (Some(true)) or standby; tuning.
    op: Option<bool>,
    tuning: bool,
}

impl Elecraft {
    pub fn new(model: Model, port: &str, _now: Instant) -> Elecraft {
        let kind = match model {
            Model::Kxpa100 => super::Kind::Kxpa100,
            Model::Kpa500 => super::Kind::Kpa500,
        };
        Elecraft {
            model,
            st: Status { kind, port: port.to_string(), link: Link::NoAnswer, baud: kind.caps().default_baud, ..Default::default() },
            buf: Vec::new(),
            pending: None,
            queue: VecDeque::new(),
            step: 0,
            fast_i: 0,
            slow_i: 0,
            detected: false,
            hello_at: None,
            last_rx: None,
            quiet_until: None,
            op: None,
            tuning: false,
        }
    }

    /// A command as it's sent: a KPA500's in lower case (its boot loader acts on upper case).
    fn cmd(&self, s: &str) -> String {
        match self.model {
            Model::Kxpa100 => s.to_string(),
            Model::Kpa500 => s.to_ascii_lowercase(),
        }
    }

    fn hello_cmd(&self) -> String {
        self.cmd(match self.model {
            Model::Kxpa100 => "^I;",
            Model::Kpa500 => "^RVM;",
        })
    }

    fn polls(&self) -> (&'static [&'static str], &'static [&'static str], usize) {
        match self.model {
            Model::Kxpa100 if self.st.atu != Atu::None => (
                &["^PF;", "^SW;", "^PV;", "^PI;"],
                &["^OP;", "^BN;", "^FL;", "^TP;", "^TM;", "^SV;", "^OP;", "^PC;", "^PD;", "^F;", "^FL;", "^AN;", "^MD;", "^AT;", "^AD;", "^SB;", "^TU;"],
                4,
            ),
            Model::Kxpa100 => (&["^PF;", "^SW;", "^PV;", "^PI;"], &["^OP;", "^BN;", "^FL;", "^TM;", "^SV;", "^OP;", "^PC;", "^PD;", "^F;", "^FL;", "^AT;", "^AD;", "^TU;"], 4),
            Model::Kpa500 => (&["^WS;"], &["^OS;", "^BN;", "^FL;", "^TM;", "^VI;"], 1),
        }
    }

    fn next_poll(&mut self) -> String {
        let (fast, slow, per) = self.polls();
        let s = if self.step % (per + 1) < per {
            self.fast_i = (self.fast_i + 1) % fast.len();
            fast[self.fast_i]
        } else {
            self.slow_i = (self.slow_i + 1) % slow.len();
            slow[self.slow_i]
        };
        self.step += 1;
        self.cmd(s)
    }

    /// A SET, then the GET that reads it back.
    fn set(&mut self, set: &str, get: &str) -> Vec<Vec<u8>> {
        self.queue.push_back(self.cmd(get));
        vec![self.cmd(set).into_bytes()]
    }

    fn update_state(&mut self) {
        self.st.state = if self.tuning {
            State::Tuning
        } else {
            match self.op {
                Some(true) if self.st.fwd_w >= TX_W => State::Transmitting,
                Some(true) => State::Operate,
                Some(false) => State::Standby,
                None => State::Unknown,
            }
        };
    }

    fn lost(&mut self) {
        self.detected = false;
        self.st.link = Link::NoAnswer;
        self.op = None;
        self.tuning = false;
        self.pending = None;
        self.queue.clear();
        let keep = Status { kind: self.st.kind, port: std::mem::take(&mut self.st.port), baud: self.st.baud, follow: self.st.follow, link: Link::NoAnswer, powering: self.st.powering, frames: self.st.frames, ..Default::default() };
        self.st = keep;
    }

    /// One reply (without its `;`): what it says read into the status. False: not one of its replies.
    fn reply(&mut self, f: &str) -> bool {
        let Some(r) = f.strip_prefix('^') else { return false };
        let tenths = |s: &str| num(s).map(|n| n as f32 / 10.0);
        let st = &mut self.st;
        match self.model {
            Model::Kxpa100 => {
                if r == "IKXPA100" {
                    st.model = "KXPA100".into();
                    (st.rated_w, st.max_w) = (100.0, 110.0);
                } else if let Some(v) = r.strip_prefix("RV") {
                    st.firmware = v.to_string();
                } else if let Some(v) = r.strip_prefix("SN") {
                    st.serial = v.to_string();
                } else if let Some(v) = r.strip_prefix("OP") {
                    self.op = Some(v == "1");
                } else if let Some(v) = r.strip_prefix("BN") {
                    st.band = num(v).filter(|&b| b <= 10).map_or(0, |b| 1 << b);
                } else if let Some(v) = r.strip_prefix("FL") {
                    let mut c = v.chars();
                    match c.next() {
                        Some('N') | None => (st.fault, st.fault_code, st.fault_detail) = (String::new(), String::new(), String::new()),
                        Some(code) => {
                            let (name, unit, scale) = kxpa_fault(code);
                            st.fault = if name.is_empty() { format!("fault {code}") } else { name.to_string() };
                            st.fault_code = code.to_string();
                            st.fault_detail = num(c.as_str()).map_or(String::new(), |d| {
                                let v = d as f32 / scale;
                                if unit == "SWR" { format!("SWR {v:.1}") } else { format!("{v:.1} {unit}") }
                            });
                        }
                    }
                } else if r.starts_with("FE") || r.starts_with("FT") {
                    // (a tune ended; read again by ^TP)
                } else if let Some(v) = r.strip_prefix("F") {
                    st.carrier_khz = num(v).unwrap_or(0);
                } else if let Some(v) = r.strip_prefix("PF") {
                    st.fwd_w = tenths(v).unwrap_or(0.0);
                } else if let Some(v) = r.strip_prefix("PV") {
                    st.rev_w = tenths(v).unwrap_or(0.0);
                } else if let Some(v) = r.strip_prefix("PI") {
                    st.drive_w = tenths(v).unwrap_or(0.0);
                } else if let Some(v) = r.strip_prefix("PC") {
                    st.drain_a = tenths(v).unwrap_or(0.0);
                } else if let Some(v) = r.strip_prefix("PD") {
                    st.diss_w = tenths(v).unwrap_or(0.0);
                } else if let Some(v) = r.strip_prefix("SV") {
                    st.supply_v = num(v).map_or(0.0, |n| n as f32 / 1000.0);
                } else if let Some(v) = r.strip_prefix("TM") {
                    st.temp_c = tenths(v).unwrap_or(0.0);
                } else if let Some(v) = r.strip_prefix("SW") {
                    // "nn.n" as documented; firmware 01.39 has been seen giving "nnn"
                    st.swr = tenths(&v.replace('.', "")).unwrap_or(0.0);
                } else if let Some(v) = r.strip_prefix("SB") {
                    st.swr_atu = tenths(v).unwrap_or(0.0);
                } else if let Some(v) = r.strip_prefix("TU") {
                    if v == "1" {
                        st.antennas = 2;
                        if st.atu == Atu::None {
                            st.atu = Atu::Fitted;
                        }
                    } else {
                        (st.antennas, st.antenna, st.atu) = (0, 0, Atu::None);
                    }
                } else if let Some(v) = r.strip_prefix("AN") {
                    st.antenna = num(v).filter(|&a| a <= 2).unwrap_or(0) as u8;
                } else if let Some(v) = r.strip_prefix("MD") {
                    if st.atu != Atu::None {
                        st.atu = match v {
                            "A" => Atu::Auto,
                            "M" => Atu::Manual,
                            "B" => Atu::Bypass,
                            _ => Atu::Fitted,
                        };
                    }
                } else if let Some(v) = r.strip_prefix("TP") {
                    self.tuning = v == "1";
                } else if let Some(v) = r.strip_prefix("AT") {
                    st.attenuator = v != "0";
                } else if let Some(v) = r.strip_prefix("AD") {
                    st.atten_reason = match v {
                        "D" => "dissipation limit",
                        "F" => "output power limit",
                        "I" => "input power limit",
                        "J" => "JA mobile power limit",
                        "V" => "reflected power limit",
                        _ => "",
                    }
                    .into();
                } else {
                    return false;
                }
            }
            Model::Kpa500 => {
                if let Some(v) = r.strip_prefix("RVM") {
                    st.model = "KPA500".into();
                    (st.rated_w, st.max_w) = (500.0, 600.0);
                    st.firmware = v.to_string();
                } else if let Some(v) = r.strip_prefix("SN") {
                    st.serial = v.to_string();
                } else if let Some(v) = r.strip_prefix("OS") {
                    self.op = Some(v == "1");
                } else if let Some(v) = r.strip_prefix("BN") {
                    st.band = num(v).filter(|&b| b <= 10).map_or(0, |b| 1 << b);
                } else if let Some(v) = r.strip_prefix("FL") {
                    match num(v) {
                        Some(0) | None => (st.fault, st.fault_code) = (String::new(), String::new()),
                        Some(n) => {
                            st.fault = match kpa500_fault(n) {
                                "" => format!("fault {n}"),
                                t => t.to_string(),
                            };
                            st.fault_code = n.to_string();
                        }
                    }
                } else if let Some(v) = r.strip_prefix("WS") {
                    // "ppp sss": watts, SWR with one decimal implied ("000" while not transmitting)
                    let mut it = v.split(' ');
                    st.fwd_w = it.next().and_then(num).unwrap_or(0) as f32;
                    st.swr = it.next().and_then(num).map_or(0.0, |n| n as f32 / 10.0);
                } else if let Some(v) = r.strip_prefix("VI") {
                    // "vvv iii": volts and amperes, each with one decimal implied
                    let mut it = v.split(' ');
                    st.supply_v = it.next().and_then(num).map_or(0.0, |n| n as f32 / 10.0);
                    st.drain_a = it.next().and_then(num).map_or(0.0, |n| n as f32 / 10.0);
                } else if let Some(v) = r.strip_prefix("TM") {
                    st.temp_c = num(v).unwrap_or(0) as f32;
                } else if r.starts_with("ON") || r.starts_with("FC") || r.starts_with("SP") {
                } else {
                    return false;
                }
            }
        }
        true
    }
}

impl Driver for Elecraft {
    fn st(&self) -> &Status {
        &self.st
    }

    fn st_mut(&mut self) -> &mut Status {
        &mut self.st
    }

    fn start(&mut self, now: Instant) -> Vec<Vec<u8>> {
        self.hello_at = Some(now);
        self.pending = Some(now);
        vec![self.hello_cmd().into_bytes()]
    }

    fn on_bytes(&mut self, data: &[u8], now: Instant) -> Vec<Vec<u8>> {
        for &b in data {
            match b {
                b';' => {
                    let f = String::from_utf8_lossy(&self.buf).trim().to_string();
                    self.buf.clear();
                    // (one GET at a time: whatever answers ends the wait; a bare ";" is the null command's echo)
                    self.pending = None;
                    if f.is_empty() {
                        continue;
                    }
                    if self.reply(&f) {
                        self.st.frames += 1;
                        self.last_rx = Some(now);
                        let ours = match self.model {
                            Model::Kxpa100 => !self.st.model.is_empty(),
                            Model::Kpa500 => !self.st.firmware.is_empty(),
                        };
                        if !self.detected && ours {
                            self.detected = true;
                            self.st.link = Link::Up;
                            let first: &[&str] = match self.model {
                                // (its tuner and its mode before its state: band following waits for the state, and goes by frequency only
                                // with the tuner in auto or manual)
                                Model::Kxpa100 => &["^RV;", "^SN;", "^TU;", "^MD;", "^OP;", "^BN;", "^FL;"],
                                Model::Kpa500 => &["^SN;", "^OS;", "^BN;", "^FL;"],
                            };
                            for c in first {
                                self.queue.push_back(self.cmd(c));
                            }
                        }
                        self.update_state();
                    }
                }
                b'\r' | b'\n' => {}
                32..=126 if self.buf.len() < 128 => self.buf.push(b),
                _ => self.buf.clear(),
            }
        }
        vec![]
    }

    fn tick(&mut self, now: Instant, _tx: super::TxView) -> Vec<Vec<u8>> {
        if self.quiet_until.is_some_and(|t| now < t) {
            return vec![];
        }
        self.quiet_until = None;
        if self.detected && self.last_rx.is_some_and(|t| now.duration_since(t) >= SILENCE) {
            self.lost();
        }
        if self.pending.is_some_and(|t| now.duration_since(t) < REPLY_WAIT) {
            return vec![];
        }
        self.pending = None;
        if !self.detected {
            if self.hello_at.is_none_or(|t| now.duration_since(t) >= HELLO_EVERY) {
                self.hello_at = Some(now);
                self.pending = Some(now);
                return vec![self.hello_cmd().into_bytes()];
            }
            return vec![];
        }
        let c = match self.queue.pop_front() {
            Some(c) => c,
            None => self.next_poll(),
        };
        self.pending = Some(now);
        vec![c.into_bytes()]
    }

    fn command(&mut self, c: Command, now: Instant) -> Result<Vec<Vec<u8>>, String> {
        Ok(match (self.model, c) {
            (Model::Kxpa100, Command::Operate) => self.set("^OP1;", "^OP;"),
            (Model::Kxpa100, Command::Standby) => self.set("^OP0;", "^OP;"),
            // (turns its FAULT LED off)
            (Model::Kxpa100, Command::ClearFaults) => self.set("^FLC;", "^FL;"),
            (Model::Kxpa100, Command::Antenna(n)) => self.set(&format!("^AN{n};"), "^AN;"),
            (Model::Kxpa100, Command::AtuMode(m)) => {
                let x = match m {
                    Atu::Auto => 'A',
                    Atu::Manual => 'M',
                    _ => 'B',
                };
                self.set(&format!("^MD{x};"), "^MD;")
            }
            (Model::Kpa500, Command::Operate) => self.set("^OS1;", "^OS;"),
            (Model::Kpa500, Command::Standby) => self.set("^OS0;", "^OS;"),
            (Model::Kpa500, Command::ClearFaults) => self.set("^FLC;", "^FL;"),
            (Model::Kpa500, Command::PowerOff) => vec![self.cmd("^ON0;").into_bytes()],
            // Its boot loader's command (upper case: the one upper-case byte ever sent); nothing sent while it boots.
            (Model::Kpa500, Command::PowerOn) => {
                self.quiet_until = Some(now + BOOT_QUIET);
                self.pending = None;
                vec![b"P".to_vec()]
            }
            (_, c) => return Err(format!("the {} can't {} over its link", self.st.kind.caps().family, c.name())),
        })
    }

    /// KXPA100: by frequency (`^MT`, which recalls the tuner's memory too), unless its tuner is in bypass (`^MT` would
    /// take it out of bypass) or none is fitted; else by number.
    fn band_to(&mut self, b: usize, hz: f64, _now: Instant) -> Vec<Vec<u8>> {
        let khz = (hz / 1e3).round() as u32;
        if self.model == Model::Kxpa100 && matches!(self.st.atu, Atu::Auto | Atu::Manual) && (1500..=60000).contains(&khz) {
            return self.set(&format!("^MT{khz:05};"), "^BN;");
        }
        self.set(&format!("^BN{b:02};"), "^BN;")
    }

    fn identified(&self) -> bool {
        self.st.link == Link::Up && !self.st.model.is_empty() && !self.st.firmware.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Session, TxView};
    use super::*;

    fn s(f: &[Vec<u8>]) -> Vec<String> {
        f.iter().map(|b| String::from_utf8_lossy(b).into_owned()).collect()
    }

    /// Answers to whatever was asked, in the document's formats.
    fn kxpa_up(t0: Instant) -> Elecraft {
        let mut d = Elecraft::new(Model::Kxpa100, "test", t0);
        assert_eq!(s(&d.start(t0)), ["^I;"]);
        d.on_bytes(b"^IKXPA100;", t0);
        assert_eq!((d.st.link, d.st.model.as_str()), (Link::Up, "KXPA100"));
        d
    }

    #[test]
    fn a_kxpa100_is_asked_what_it_is_then_polled() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut d = Elecraft::new(Model::Kxpa100, "test", t0);
        assert_eq!(s(&d.start(t0)), ["^I;"]);
        // no answer: asked again a second later, not before
        assert!(d.tick(ms(500), TxView::default()).is_empty());
        assert_eq!(s(&d.tick(ms(1000), TxView::default())), ["^I;"]);
        // its boot block answers in lower case: not the running amplifier
        d.on_bytes(b"kxpa100;", ms(1100));
        assert_eq!(d.st.link, Link::NoAnswer);
        assert_eq!(s(&d.tick(ms(2000), TxView::default())), ["^I;"]);
        d.on_bytes(b"^IKXPA100;", ms(2010));
        assert_eq!(d.st.link, Link::Up);
        // its versions and state first, one at a time, each sent once the last is answered
        assert_eq!(s(&d.tick(ms(2020), TxView::default())), ["^RV;"]);
        assert!(d.tick(ms(2030), TxView::default()).is_empty(), "awaiting the reply");
        d.on_bytes(b"^RV01.18;", ms(2040));
        assert_eq!(s(&d.tick(ms(2050), TxView::default())), ["^SN;"]);
        // a reply that never comes: the next after the wait
        assert_eq!(s(&d.tick(ms(2050) + REPLY_WAIT, TxView::default())), ["^TU;"]);
        assert_eq!(d.st.firmware, "01.18");
        assert!(d.identified());
    }

    #[test]
    fn kxpa100_replies_are_read_as_documented() {
        let t0 = Instant::now();
        let mut d = kxpa_up(t0);
        let replies = "^RV01.18;^SN01234;^OP1;^BN05;^PF1234;^PV0034;^PI0054;^PC0125;^PD1200;^SV13400;^TM0271;^SW01.5;^SB018;^F14074;^AT0;^ADN;^TU1;^AN2;^MDA;^TP0;^FLN00003;";
        d.on_bytes(replies.as_bytes(), t0);
        let st = &d.st;
        assert_eq!((st.firmware.as_str(), st.serial.as_str(), st.band), ("01.18", "01234", 1 << 5));
        assert_eq!((st.fwd_w, st.rev_w, st.drive_w, st.drain_a, st.diss_w), (123.4, 3.4, 5.4, 12.5, 120.0));
        assert_eq!((st.supply_v, st.temp_c, st.swr, st.swr_atu, st.carrier_khz), (13.4, 27.1, 1.5, 1.8, 14074));
        assert_eq!((st.antennas, st.antenna, st.atu, st.attenuator, st.fault.as_str()), (2, 2, Atu::Auto, false, ""));
        assert_eq!(st.state, State::Transmitting, "operate, 123 W out");
        d.on_bytes(b"^PF0000;", t0);
        assert_eq!(d.st.state, State::Operate);
        d.on_bytes(b"^OP0;", t0);
        assert_eq!(d.st.state, State::Standby);
        d.on_bytes(b"^TP1;", t0);
        assert_eq!(d.st.state, State::Tuning);
        // the compact SWR seen from firmware 01.39
        d.on_bytes(b"^SW013;", t0);
        assert_eq!(d.st.swr, 1.3);
        // faults: the letter and its detail
        d.on_bytes(b"^FLT00652;", t0);
        assert_eq!((d.st.fault.as_str(), d.st.fault_code.as_str(), d.st.fault_detail.as_str()), ("temperature too high", "T", "65.2 °C"));
        d.on_bytes(b"^FLL11800;", t0);
        assert_eq!((d.st.fault.as_str(), d.st.fault_detail.as_str()), ("supply voltage too low", "11.8 V"));
        d.on_bytes(b"^FLA00999;", t0);
        assert_eq!(d.st.fault_detail, "SWR 99.9");
        d.on_bytes(b"^FLN;", t0);
        assert_eq!(d.st.fault, "");
        // no tuner: no antennas, no tuner modes
        d.on_bytes(b"^TU0;", t0);
        assert_eq!((d.st.antennas, d.st.atu), (0, Atu::None));
        d.on_bytes(b"^MDA;", t0);
        assert_eq!(d.st.atu, Atu::None);
        // replies in pieces, with line ends, and noise between
        d.on_bytes(b"\r\n^B", t0);
        d.on_bytes(b"N03;\x00\x01^XX;", t0);
        assert_eq!(d.st.band, 1 << 3);
    }

    #[test]
    fn kxpa100_commands_are_the_documented_ones() {
        let t0 = Instant::now();
        let mut d = kxpa_up(t0);
        assert_eq!(s(&d.command(Command::Operate, t0).unwrap()), ["^OP1;"]);
        assert_eq!(s(&d.command(Command::Standby, t0).unwrap()), ["^OP0;"]);
        assert_eq!(s(&d.command(Command::ClearFaults, t0).unwrap()), ["^FLC;"]);
        assert_eq!(s(&d.command(Command::Antenna(2), t0).unwrap()), ["^AN2;"]);
        assert_eq!(s(&d.command(Command::Antenna(0), t0).unwrap()), ["^AN0;"], "the next antenna");
        assert_eq!(s(&d.command(Command::AtuMode(Atu::Bypass), t0).unwrap()), ["^MDB;"]);
        assert!(d.command(Command::PowerOff, t0).is_err());
        // each read back before the polls go on
        let mut next = vec![];
        for i in 0..6 {
            let t = t0 + REPLY_WAIT * (i + 1);
            next.extend(s(&d.tick(t, TxView::default())));
        }
        assert_eq!(next, ["^RV;", "^SN;", "^TU;", "^MD;", "^OP;", "^BN;"], "its identity first");
    }

    #[test]
    fn kxpa100_band_by_frequency_unless_its_tuner_is_bypassed() {
        let t0 = Instant::now();
        let mut d = kxpa_up(t0);
        assert_eq!(s(&d.band_to(3, 7.074e6, t0)), ["^BN03;"], "no tuner");
        d.on_bytes(b"^TU1;^MDM;", t0);
        assert_eq!(s(&d.band_to(3, 7.074e6, t0)), ["^MT07074;"]);
        assert_eq!(s(&d.band_to(1, 3.5735e6, t0)), ["^MT03574;"]);
        d.on_bytes(b"^MDB;", t0);
        assert_eq!(s(&d.band_to(3, 7.074e6, t0)), ["^BN03;"], "^MT would take it out of bypass");
    }

    #[test]
    fn kxpa100_band_follows_and_polls_go_on() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut s_ = Session::new(Box::new(kxpa_up(t0)));
        s_.d.st_mut().follow = true;
        s_.on_bytes(b"^OP1;^BN05;^PF0000;", t0);
        let tx = |hz| TxView { freq_hz: hz, keyed: false, transverter: false };
        s_.tick(t0, tx(7.074e6));
        let out = s(&s_.tick(ms(400), tx(7.074e6)));
        assert_eq!(out.last().map(String::as_str), Some("^BN03;"), "{out:?}");
        s_.on_bytes(b"^BN03;", ms(450));
        assert_eq!(s_.st().band, 1 << 3);
    }

    #[test]
    fn silence_drops_the_link() {
        let t0 = Instant::now();
        let mut d = kxpa_up(t0);
        d.on_bytes(b"^OP1;^PF0500;", t0);
        assert_eq!(d.st.state, State::Transmitting);
        let gone = t0 + SILENCE;
        assert_eq!(s(&d.tick(gone, TxView::default())), ["^I;"]);
        assert_eq!((d.st.link, d.st.state, d.st.fwd_w, d.st.model.as_str()), (Link::NoAnswer, State::Unknown, 0.0, ""));
    }

    fn kpa_up(t0: Instant) -> Elecraft {
        let mut d = Elecraft::new(Model::Kpa500, "test", t0);
        assert_eq!(s(&d.start(t0)), ["^rvm;"]);
        d.on_bytes(b"^RVM01.54;", t0);
        assert_eq!((d.st.link, d.st.model.as_str(), d.st.firmware.as_str()), (Link::Up, "KPA500", "01.54"));
        d
    }

    #[test]
    fn a_kpa500_is_only_ever_sent_lower_case_but_its_power_on() {
        let t0 = Instant::now();
        let mut d = kpa_up(t0);
        let mut sent: Vec<String> = vec![];
        for i in 1..40 {
            let t = t0 + REPLY_WAIT * i;
            sent.extend(s(&d.tick(t, TxView::default())));
            d.on_bytes(b"^ON1;", t);
        }
        for c in [Command::Operate, Command::Standby, Command::ClearFaults, Command::PowerOff] {
            sent.extend(s(&d.command(c, t0).unwrap()));
        }
        sent.extend(s(&d.band_to(5, 14.074e6, t0)));
        assert!(sent.iter().all(|c| !c.bytes().any(|b| b.is_ascii_uppercase())), "{sent:?}");
        for want in ["^sn;", "^os;", "^bn;", "^fl;", "^ws;", "^tm;", "^vi;", "^os1;", "^os0;", "^flc;", "^on0;", "^bn05;"] {
            assert!(sent.iter().any(|c| c == want), "{want} in {sent:?}");
        }
        assert_eq!(s(&d.command(Command::PowerOn, t0).unwrap()), ["P"], "its boot loader's");
        assert!(d.tick(t0 + Duration::from_secs(1), TxView::default()).is_empty(), "quiet while it boots");
    }

    #[test]
    fn kpa500_replies_are_read_as_documented() {
        let t0 = Instant::now();
        let mut d = kpa_up(t0);
        d.on_bytes(b"^SN01234;^OS1;^BN05;^WS478 012;^VI534 125;^TM043;^FL00;^ON1;", t0);
        let st = &d.st;
        assert_eq!((st.serial.as_str(), st.band, st.fwd_w, st.swr), ("01234", 1 << 5, 478.0, 1.2));
        assert_eq!((st.supply_v, st.drain_a, st.temp_c, st.fault.as_str()), (53.4, 12.5, 43.0, ""));
        assert_eq!(st.state, State::Transmitting);
        d.on_bytes(b"^WS000 000;", t0);
        assert_eq!((d.st.state, d.st.swr), (State::Operate, 0.0));
        d.on_bytes(b"^FL09;", t0);
        assert_eq!((d.st.fault.as_str(), d.st.fault_code.as_str()), ("reflected power too high", "9"));
        d.on_bytes(b"^FL07;", t0);
        assert_eq!(d.st.fault, "fault 7");
        d.on_bytes(b"^OS0;", t0);
        assert_eq!(d.st.state, State::Standby);
    }
}
