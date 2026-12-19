//! SPE Expert 1.3K-FA, 1.5K-FA and 2K-FA on their USB (or 2K-FA RS-232) port.
//!
//! "Expert 1.3K-FA / 1.5K-FA / 2K-FA Application Programmer's Guide" rev 1.1 (2015): 8N1, up to 115200 (the amplifier
//! follows the host's speed). Host packets `55 55 55 CNT DATA CHK`, CHK the sum of DATA mod 256; every command is a
//! front-panel key (OPERATE toggles, BAND− and BAND+ step, ANT cycles), answered by an acknowledgement `AA AA AA 01 key
//! key`. `0x90` asks for the status: `AA AA AA 43` then 67 ASCII characters (19 comma-separated fixed-width fields,
//! starting and ending with a comma), a 16-bit sum (low byte first) and CR LF. Another program's driver sent CR LF after each command
//! too (a 1.5K-FA over a network bridge ignored some without); so does this.
//!
//! No firmware or serial number on the wire; temperatures in °C or °F as the amplifier is set (the unit isn't sent).
//! Its band can only be stepped. It follows the radio by its CAT input, band data, or its own counter while driven
//! (SPE: "absolutely recommended" to use CAT; the counter alone is the mode they warn against): band following here
//! steps it in standby or operate, unkeyed, and reads it back. Switching on is its REMOTE ON line (not this port);
//! switching off is its OFF key, refused by the amplifier while REMOTE ON holds it.

use super::{Caps, Command, Driver, Link, PowerOn, Reading, State, Status, first_band};
use std::time::{Duration, Instant};

pub const CAPS: Caps = Caps {
    kind: super::Kind::Spe,
    maker: "SPE",
    family: "Expert 1.3K-FA, 1.5K-FA, 2K-FA",
    bauds: &[9600, 19200, 38400, 57600, 115200],
    default_baud: 115200,
    baud_auto: false,
    power_on: PowerOn::None,
    power_off: true,
    tx_reported: true,
    standby: true,
    band_set: true,
    guard: true,
    bands: (1 << 12) - 1,
    readings: &[Reading::Fwd, Reading::Swr, Reading::SwrAtu, Reading::Temp, Reading::SupplyV, Reading::DrainA],
    fault_clear: false,
    atu_modes: false,
    atu_manual: false,
    antennas: 6,
    antenna_next_only: true,
    levels: true,
    inputs: 2,
    serial_ptt: false,
    fresh: Duration::from_millis(800),
    drive_full_w: 50.0,
    drive_max_w: 60.0,
    transport: super::Transport::Serial,
    note: "Its USB port (or the 2K-FA's RS-232 PORT; not both). Its CAT input to the radio is what SPE recommend for band changes: without one, band following here steps its band. Switch it on at its panel or REMOTE ON; the radio's PTT output keys it (RELAY: ground to transmit).",
};

pub const KEY_INPUT: u8 = 0x01;
pub const KEY_BAND_DOWN: u8 = 0x02;
pub const KEY_BAND_UP: u8 = 0x03;
pub const KEY_ANTENNA: u8 = 0x04;
pub const KEY_TUNE: u8 = 0x09;
pub const KEY_OFF: u8 = 0x0A;
pub const KEY_POWER: u8 = 0x0B;
pub const KEY_OPERATE: u8 = 0x0D;
pub const STATUS: u8 = 0x90;

/// A host packet with the CR LF another program's driver found needed.
pub fn packet(data: &[u8]) -> Vec<u8> {
    let mut p = vec![0x55, 0x55, 0x55, data.len() as u8];
    p.extend_from_slice(data);
    p.push(data.iter().fold(0u8, |a, &b| a.wrapping_add(b)));
    p.extend_from_slice(b"\r\n");
    p
}

pub fn key(k: u8) -> Vec<u8> {
    packet(&[k])
}

/// Asked for its status this often.
const POLL: Duration = Duration::from_millis(200);
/// Nothing from it this long once it answered: it's gone (switched off: the USB port stays).
pub const SILENCE: Duration = Duration::from_secs(3);
/// A key's effect is waited for this long before the status is trusted again.
const KEY_SETTLE: Duration = Duration::from_millis(400);

/// What a warning letter means ('N' none).
pub fn warning(c: char) -> &'static str {
    match c {
        'M' => "amplifier alarm",
        'A' => "no antenna selected",
        'S' => "antenna SWR",
        'B' => "no valid band",
        'P' => "power limit exceeded",
        'O' => "overheating",
        'Y' => "ATU not available",
        'W' => "tuning with no power",
        'K' => "ATU bypassed",
        'R' => "power switch held by remote",
        'T' => "combiner overheating",
        'C' => "combiner fault",
        _ => "",
    }
}

/// What an alarm letter means ('N' none).
pub fn alarm(c: char) -> &'static str {
    match c {
        'S' => "SWR exceeding limits",
        'A' => "amplifier protection",
        'D' => "input overdriving",
        'H' => "excess overheating",
        'C' => "combiner fault",
        _ => "",
    }
}

/// The model by its status ID, its rated output and the most it should give (W; as another program's driver has them, from a 1.5K-FA), and its
/// antenna outputs.
fn model(id: &str) -> Option<(&'static str, f32, f32, u8)> {
    match id {
        "13K" => Some(("SPE Expert 1.3K-FA", 1300.0, 1400.0, 4)),
        "15K" => Some(("SPE Expert 1.5K-FA", 1500.0, 1600.0, 4)),
        "20K" => Some(("SPE Expert 2K-FA", 2000.0, 2100.0, 6)),
        _ => None,
    }
}

/// Frames out of the amplifier's bytes: acknowledgements (one byte, one-byte sum) and status strings (67 bytes,
/// two-byte sum).
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
}

impl Parser {
    pub fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut i = 0;
        while i + 4 <= self.buf.len() {
            if self.buf[i..i + 3] != [0xAA; 3] {
                i += 1;
                continue;
            }
            let n = self.buf[i + 3] as usize;
            if n == 0 || n > 72 {
                i += 1;
                continue;
            }
            let sum_len = if n == 1 { 1 } else { 2 };
            if i + 4 + n + sum_len > self.buf.len() {
                break;
            }
            let d = &self.buf[i + 4..i + 4 + n];
            let sum: u32 = d.iter().map(|&b| b as u32).sum();
            let ok = if n == 1 {
                self.buf[i + 5] == sum as u8
            } else {
                self.buf[i + 4 + n] == sum as u8 && self.buf[i + 5 + n] == (sum >> 8) as u8
            };
            if ok {
                out.push(d.to_vec());
                i += 4 + n + sum_len;
            } else {
                i += 1;
            }
        }
        self.buf.drain(..i);
        if self.buf.len() > 512 {
            self.buf.clear();
        }
        out
    }
}

pub struct Spe {
    st: Status,
    parser: Parser,
    detected: bool,
    poll_at: Option<Instant>,
    last_rx: Option<Instant>,
    /// A key was sent then: the status may not show it yet.
    key_at: Option<Instant>,
    /// A command held back meanwhile.
    queued: Option<Command>,
    /// Operate (not standby), from its status.
    pub operate: bool,
}

impl Spe {
    pub fn new(port: &str, _now: Instant) -> Spe {
        Spe {
            st: Status {
                kind: super::Kind::Spe,
                port: port.to_string(),
                link: Link::NoAnswer,
                baud: CAPS.default_baud,
                temp_unit_unknown: true,
                ..Default::default()
            },
            parser: Parser::default(),
            detected: false,
            poll_at: None,
            last_rx: None,
            key_at: None,
            queued: None,
            operate: false,
        }
    }

    /// A command's key, sent only to change something (OPERATE toggles).
    fn key_for(&mut self, c: Command, now: Instant) -> Vec<Vec<u8>> {
        let k = match c {
            Command::Operate if self.operate => return vec![],
            Command::Standby if !self.operate => return vec![],
            Command::Operate | Command::Standby => KEY_OPERATE,
            Command::PowerOff => KEY_OFF,
            Command::Antenna(_) => KEY_ANTENNA,
            Command::Level => KEY_POWER,
            Command::Input => KEY_INPUT,
            _ => return vec![],
        };
        self.key_at = Some(now);
        vec![key(k)]
    }

    /// The status string's fields read into the status. False: not one.
    fn status(&mut self, d: &[u8]) -> bool {
        let Ok(text) = std::str::from_utf8(d) else { return false };
        let f: Vec<&str> = text.split(',').map(str::trim).collect();
        // ",ID,S,R,...,W,A," : an empty field first and last
        let f = if f.first() == Some(&"") { &f[1..] } else { &f[..] };
        if f.len() < 19 {
            return false;
        }
        let Some((name, rated, max, antennas)) = model(f[0]) else { return false };
        let st = &mut self.st;
        st.model = name.into();
        (st.rated_w, st.max_w, st.antennas) = (rated, max, antennas);
        self.operate = f[1] == "O";
        let tx = f[2] == "T";
        st.state = match (self.operate, tx) {
            (true, true) => State::Transmitting,
            (true, false) => State::Operate,
            // (in standby it isn't amplifying, whatever passes through)
            (false, _) => State::Standby,
        };
        st.input = f[4].parse().unwrap_or(0);
        st.band = f[5].parse::<u32>().ok().filter(|&b| b <= 11).map_or(0, |b| 1 << b);
        let ant = f[6];
        st.antenna = ant.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
        // (the second character: t a tunable antenna, b its tuner bypassed, a its tuner in)
        st.atu = match ant.chars().last() {
            Some('a') => super::Atu::Auto,
            Some('b') => super::Atu::Bypass,
            Some('t') => super::Atu::Fitted,
            _ => super::Atu::None,
        };
        st.level = match f[8] {
            "L" => "LOW",
            "M" => "MID",
            "H" => "MAX",
            _ => "",
        }
        .into();
        st.fwd_w = f[9].parse().unwrap_or(0.0);
        st.swr_atu = f[10].parse().unwrap_or(0.0);
        st.swr = f[11].parse().unwrap_or(0.0);
        st.supply_v = f[12].parse().unwrap_or(0.0);
        st.drain_a = f[13].parse().unwrap_or(0.0);
        st.temp_c = f[14].parse().unwrap_or(0.0);
        st.temp2_c = f[15].parse().unwrap_or(0.0);
        st.temp3_c = f[16].parse().unwrap_or(0.0);
        let w = f[17].chars().next().unwrap_or('N');
        let a = f[18].chars().next().unwrap_or('N');
        // (an alarm: its protection acting, a fault; a warning: no fault)
        (st.fault, st.fault_code) = match a {
            'N' => (String::new(), String::new()),
            _ => (
                match alarm(a) {
                    "" => format!("alarm {a}"),
                    t => t.to_string(),
                },
                a.to_string(),
            ),
        };
        (st.warning, st.warning_code) = match w {
            'N' => (String::new(), String::new()),
            _ => (
                match warning(w) {
                    "" => format!("warning {w}"),
                    t => t.to_string(),
                },
                w.to_string(),
            ),
        };
        true
    }
}

impl Driver for Spe {
    fn st(&self) -> &Status {
        &self.st
    }

    fn st_mut(&mut self) -> &mut Status {
        &mut self.st
    }

    fn start(&mut self, now: Instant) -> Vec<Vec<u8>> {
        self.poll_at = Some(now);
        vec![key(STATUS)]
    }

    fn on_bytes(&mut self, data: &[u8], now: Instant) -> Vec<Vec<u8>> {
        for d in self.parser.push(data) {
            if d.len() == 1 {
                // (a key's acknowledgement)
                self.last_rx = Some(now);
                continue;
            }
            if self.status(&d) {
                self.st.frames += 1;
                self.last_rx = Some(now);
                self.detected = true;
                self.st.link = Link::Up;
            }
        }
        vec![]
    }

    fn tick(&mut self, now: Instant, tx: super::TxView) -> Vec<Vec<u8>> {
        if self.detected && self.last_rx.is_some_and(|t| now.duration_since(t) >= SILENCE) {
            self.detected = false;
            let keep = Status {
                kind: self.st.kind,
                port: std::mem::take(&mut self.st.port),
                baud: self.st.baud,
                follow: self.st.follow,
                temp_unit_unknown: true,
                link: Link::NoAnswer,
                frames: self.st.frames,
                ..Default::default()
            };
            self.st = keep;
        }
        // (a command held back: once the last key has had its effect, if it can still go)
        if let Some(c) = self.queued
            && self.key_at.is_none_or(|t| now.duration_since(t) >= KEY_SETTLE)
        {
            self.queued = None;
            match super::check(&self.st, c, tx.keyed) {
                Ok(()) => return self.key_for(c, now),
                Err(e) => tracing::info!("{} on {}: not {}: {e}", self.st.model, self.st.port, c.name()),
            }
        }
        let every = if self.detected { POLL } else { Duration::from_secs(1) };
        if self.poll_at.is_none_or(|t| now.duration_since(t) >= every) {
            self.poll_at = Some(now);
            return vec![key(STATUS)];
        }
        vec![]
    }

    /// A key held back if the last one went too recently (sent from `tick`, checked again then).
    fn command(&mut self, c: Command, now: Instant) -> Result<Vec<Vec<u8>>, String> {
        if !matches!(
            c,
            Command::Operate
                | Command::Standby
                | Command::PowerOff
                | Command::Antenna(_)
                | Command::Level
                | Command::Input
        ) {
            return Err(format!("an SPE Expert can't {} over its link", c.name()));
        }
        if self.key_at.is_some_and(|t| now.duration_since(t) < KEY_SETTLE) {
            self.queued = Some(c);
            return Ok(vec![]);
        }
        Ok(self.key_for(c, now))
    }

    /// One step toward band `b` (BAND− or BAND+); the next once its status shows this one taken.
    fn band_to(&mut self, b: usize, _hz: f64, now: Instant) -> Vec<Vec<u8>> {
        let Some(have) = first_band(self.st.band) else { return vec![] };
        if have == b {
            return vec![];
        }
        self.key_at = Some(now);
        vec![key(if b > have { KEY_BAND_UP } else { KEY_BAND_DOWN })]
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Session, TxView, check};
    use super::*;

    /// A status frame as the amplifier sends it: the fields, its sum and CR LF.
    fn frame(fields: &str) -> Vec<u8> {
        let d = fields.as_bytes();
        assert_eq!(d.len(), 67, "{fields}");
        let sum: u32 = d.iter().map(|&b| b as u32).sum();
        let mut f = vec![0xAA, 0xAA, 0xAA, 0x43];
        f.extend_from_slice(d);
        f.extend_from_slice(&[sum as u8, (sum >> 8) as u8, b'\r', b'\n']);
        f
    }

    /// The guide's own example (a 2K-FA in standby, receiving).
    const EXAMPLE: &str = ",20K,S,R,x,1,00,1a,0r,L,0000, 0.00, 0.00, 0.0, 0.0, 33,  0,  0,N,N,";

    #[test]
    fn packets_are_the_guides() {
        assert_eq!(key(KEY_OPERATE), vec![0x55, 0x55, 0x55, 0x01, 0x0D, 0x0D, b'\r', b'\n']);
        assert_eq!(key(STATUS), vec![0x55, 0x55, 0x55, 0x01, 0x90, 0x90, b'\r', b'\n']);
        assert_eq!(packet(&[0x90, 0x80]), vec![0x55, 0x55, 0x55, 0x02, 0x90, 0x80, 0x10, b'\r', b'\n']);
    }

    #[test]
    fn the_guides_example_is_read() {
        let t0 = Instant::now();
        let mut d = Spe::new("test", t0);
        assert_eq!(d.start(t0), vec![key(STATUS)]);
        d.on_bytes(&frame(EXAMPLE), t0);
        let st = d.st();
        assert_eq!(
            (st.link, st.model.as_str(), st.state, st.band, st.input),
            (Link::Up, "SPE Expert 2K-FA", State::Standby, 1, 1)
        );
        assert_eq!((st.antenna, st.antennas, st.atu, st.level.as_str()), (1, 6, super::super::Atu::Auto, "LOW"));
        assert_eq!((st.fwd_w, st.swr, st.temp_c, st.fault.as_str()), (0.0, 0.0, 33.0, ""));
        assert!(st.temp_unit_unknown);
        assert!(d.identified());
    }

    #[test]
    fn transmitting_and_its_warnings_are_read() {
        let t0 = Instant::now();
        let mut d = Spe::new("test", t0);
        d.on_bytes(&frame(",15K,O,T,A,2,05,3a,0r,H,1452, 1.85, 1.32,48.1,41.5, 45,  0,  0,K,S,"), t0);
        let st = d.st();
        assert_eq!(
            (st.model.as_str(), st.state, st.band, st.input, st.antenna, st.level.as_str()),
            ("SPE Expert 1.5K-FA", State::Transmitting, 1 << 5, 2, 3, "MAX")
        );
        assert_eq!((st.fwd_w, st.swr_atu, st.swr, st.supply_v, st.drain_a), (1452.0, 1.85, 1.32, 48.1, 41.5));
        assert_eq!(
            (st.fault.as_str(), st.fault_code.as_str(), st.warning.as_str(), st.warning_code.as_str()),
            ("SWR exceeding limits", "S", "ATU bypassed", "K")
        );
        assert_eq!((st.rated_w, st.max_w, st.antennas), (1500.0, 1600.0, 4));
        d.on_bytes(&frame(",13K,O,R,A,1,11,1b,0r,M,0000, 0.00, 0.00, 0.0, 0.0, 30,  0,  0,R,N,"), t0);
        let st = d.st();
        assert_eq!(
            (st.model.as_str(), st.state, st.band, st.level.as_str()),
            ("SPE Expert 1.3K-FA", State::Operate, 1 << 11, "MID")
        );
        assert_eq!((st.fault.as_str(), st.warning.as_str()), ("", "power switch held by remote"));
    }

    #[test]
    fn parser_takes_acks_and_status_and_skips_noise() {
        let mut p = Parser::default();
        let st = frame(EXAMPLE);
        let mut bytes = vec![0xAA, 0x00, 0xAA, 0xAA, 0xAA, 0x01, 0x0D, 0x0D];
        bytes.extend_from_slice(&st[..40]);
        assert_eq!(p.push(&bytes), vec![vec![0x0D]]);
        assert_eq!(p.push(&st[40..]), vec![EXAMPLE.as_bytes().to_vec()]);
        let mut bad = st.clone();
        bad[20] ^= 1;
        bad.extend_from_slice(&st);
        assert_eq!(p.push(&bad), vec![EXAMPLE.as_bytes().to_vec()], "a bad sum skipped");
    }

    fn up(t0: Instant, fields: &str) -> Session {
        let mut s = Session::new(Box::new(Spe::new("test", t0)));
        s.start(t0);
        s.on_bytes(&frame(fields), t0);
        s.d.st_mut().follow = true;
        s
    }

    #[test]
    fn keys_are_sent_only_to_change_something() {
        let t0 = Instant::now();
        let mut s = up(t0, EXAMPLE);
        let none = TxView::default();
        assert_eq!(s.command(Command::Standby, none, t0), Ok(vec![]), "in standby already");
        assert_eq!(s.command(Command::Operate, none, t0), Ok(vec![key(KEY_OPERATE)]));
        // too soon after the last key: held back, then sent (checked again: not while keyed)
        assert_eq!(s.command(Command::Level, none, t0), Ok(vec![]));
        let poll = key(STATUS);
        let sent = |out: Vec<Vec<u8>>| out.into_iter().filter(|f| *f != poll).collect::<Vec<_>>();
        assert!(sent(s.tick(t0 + Duration::from_millis(100), none)).is_empty());
        assert!(sent(s.tick(t0 + KEY_SETTLE, TxView { keyed: true, ..none })).is_empty(), "keyed meanwhile: dropped");
        assert_eq!(s.command(Command::Level, none, t0 + KEY_SETTLE), Ok(vec![key(KEY_POWER)]));
        assert_eq!(s.command(Command::Input, none, t0 + KEY_SETTLE), Ok(vec![]));
        assert_eq!(sent(s.tick(t0 + KEY_SETTLE * 2, none)), vec![key(KEY_INPUT)]);
        let t1 = t0 + KEY_SETTLE * 3;
        assert_eq!(s.command(Command::Level, none, t1), Ok(vec![key(KEY_POWER)]));
        let t2 = t1 + KEY_SETTLE;
        assert_eq!(s.command(Command::Antenna(0), none, t2), Ok(vec![key(KEY_ANTENNA)]));
        let t3 = t2 + KEY_SETTLE;
        assert_eq!(s.command(Command::Input, none, t3), Ok(vec![key(KEY_INPUT)]));
        assert_eq!(s.command(Command::PowerOff, none, t3 + KEY_SETTLE), Ok(vec![key(KEY_OFF)]));
        assert!(check(s.st(), Command::ClearFaults, false).is_err());
        assert!(check(s.st(), Command::PowerOn, false).is_err());
        assert_eq!(
            s.command(Command::Operate, TxView { keyed: true, ..none }, t3 + KEY_SETTLE * 2).unwrap_err(),
            "not while transmitting"
        );
    }

    #[test]
    fn band_following_steps_and_reads_back() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut s = up(t0, EXAMPLE); // on 160 m
        let tx = |hz| TxView { freq_hz: hz, keyed: false, transverter: false };
        let poll = key(STATUS);
        let steps = |out: Vec<Vec<u8>>| out.into_iter().filter(|f| *f != poll).collect::<Vec<_>>();
        assert!(steps(s.tick(t0, tx(7.074e6))).is_empty());
        assert_eq!(steps(s.tick(ms(400), tx(7.074e6))), vec![key(KEY_BAND_UP)]);
        // not again until it moves (or the wait runs out)
        assert!(steps(s.tick(ms(500), tx(7.074e6))).is_empty());
        s.on_bytes(&frame(",20K,S,R,x,1,01,1a,0r,L,0000, 0.00, 0.00, 0.0, 0.0, 33,  0,  0,N,N,"), ms(600));
        assert!(steps(s.tick(ms(650), tx(7.074e6))).is_empty(), "a moment between steps");
        assert_eq!(steps(s.tick(ms(750), tx(7.074e6))), vec![key(KEY_BAND_UP)]);
        s.on_bytes(&frame(",20K,S,R,x,1,02,1a,0r,L,0000, 0.00, 0.00, 0.0, 0.0, 33,  0,  0,N,N,"), ms(900));
        assert_eq!(steps(s.tick(ms(1100), tx(7.074e6))), vec![key(KEY_BAND_UP)]);
        s.on_bytes(&frame(",20K,S,R,x,1,03,1a,0r,L,0000, 0.00, 0.00, 0.0, 0.0, 33,  0,  0,N,N,"), ms(1200));
        assert!(steps(s.tick(ms(1600), tx(7.074e6))).is_empty(), "there");
        // down again for 80 m
        s.tick(ms(1700), tx(3.573e6));
        assert_eq!(steps(s.tick(ms(2100), tx(3.573e6))), vec![key(KEY_BAND_DOWN)]);
    }

    #[test]
    fn silence_drops_the_link_and_polling_slows() {
        let t0 = Instant::now();
        let mut d = Spe::new("test", t0);
        d.start(t0);
        assert!(
            d.tick(t0 + Duration::from_millis(500), TxView::default()).is_empty(),
            "once a second while it doesn't answer"
        );
        assert_eq!(d.tick(t0 + Duration::from_secs(1), TxView::default()), vec![key(STATUS)]);
        d.on_bytes(&frame(EXAMPLE), t0 + Duration::from_secs(1));
        assert_eq!(d.tick(t0 + Duration::from_millis(1200), TxView::default()), vec![key(STATUS)]);
        d.tick(t0 + Duration::from_secs(4) + Duration::from_millis(100), TxView::default());
        assert_eq!((d.st().link, d.st().model.as_str(), d.st().state), (Link::NoAnswer, "", State::Unknown));
    }
}
