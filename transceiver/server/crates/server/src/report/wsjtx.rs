//! Decodes to programs that listen for WSJT-X's UDP messages (GridTracker, JTAlert, loggers): a session's own
//! broadcaster, to its host and port, under its own id. As the receiver project's broadcaster: a Heartbeat at once and every 15 s,
//! a Status before a decode whenever the dial or the mode changed, a Decode (FT8, FT4) or WSPRDecode for each, and a
//! Close when it stops. The fields are WSJT-X's own (Network/NetworkMessage.hpp, schema 3, as its main window fills
//! them): a decode's time is its period's start, its DT the decoder's, its frequency offset the audio frequency above
//! the dial, its mode the decoder's one-character symbol ("~" FT8, "+" FT4).
//!
//! The pages decode, and more than one may decode the same receiver: a message is sent once a cycle, whichever page
//! gives it. Only live cycles go (a cycle a page sends again long after, from its outbox, is not news).

use super::Cycle;
use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The session setting: written only by the server (`PUT /api/sessions/{id}/wsjtx-udp`), so ids are checked.
pub const SETTINGS_KEY: &str = "hl2trx.wsjtx_udp";
pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 2237;
/// Ids made for sessions: this, then the session's name.
pub const ID_PREFIX: &str = "HL2TRX";

const MAGIC: u32 = 0xadbc_cbda;
const SCHEMA: u32 = 3;
const HEARTBEAT: u32 = 0;
const STATUS: u32 = 1;
const DECODE: u32 = 2;
const CLOSE: u32 = 6;
const WSPR_DECODE: u32 = 10;
const HEARTBEAT_EVERY: Duration = Duration::from_secs(15);
/// A cycle older than this (its start) is not sent: WSPR's come 2 minutes and its decoding after theirs.
pub const LIVE_MS: i64 = 5 * 60 * 1000;
/// Messages sent, remembered this long (a page's late copy of a cycle is not sent twice).
const SEEN_KEEP: Duration = Duration::from_secs(10 * 60);
/// A host that didn't resolve: tried again this often.
const RESOLVE_EVERY: Duration = Duration::from_secs(30);
/// WSJT-X's "not applicable" for the Status's frequency tolerance and T/R period (it sends it for FT8 and FT4).
const NA: u32 = u32::MAX;

/// A session's setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub on: bool,
    pub host: String,
    pub port: u16,
    /// Its id ("" until the server makes one).
    pub id: String,
}

impl Default for Config {
    fn default() -> Config {
        Config { on: false, host: DEFAULT_HOST.into(), port: DEFAULT_PORT, id: String::new() }
    }
}

impl Config {
    /// As the session keeps it (off, to 127.0.0.1:2237, where it says nothing).
    pub fn parse(json: Option<&str>) -> Config {
        let v: serde_json::Value = json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
        let d = Config::default();
        Config {
            on: v.get("on").and_then(|x| x.as_bool()).unwrap_or(false),
            host: v
                .get("host")
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .filter(|h| !h.is_empty())
                .unwrap_or(d.host),
            port: v
                .get("port")
                .and_then(|x| x.as_u64())
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p > 0)
                .unwrap_or(d.port),
            id: v.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        }
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({ "on": self.on, "host": self.host, "port": self.port, "id": self.id })
    }
}

/// A host as typed: a name or an address, nothing else ("" or junk: why not).
pub fn check_host(h: &str) -> Result<(), &'static str> {
    let ok = !h.is_empty()
        && h.len() <= 253
        && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'));
    if ok { Ok(()) } else { Err("the host is a name or an IP address (127.0.0.1, 239.255.0.1, a computer's name)") }
}

/// An id as typed: 1–40 printable characters.
pub fn check_id(id: &str) -> Result<(), &'static str> {
    let n = id.chars().count();
    if (1..=40).contains(&n) && id.chars().all(|c| !c.is_control()) {
        Ok(())
    } else {
        Err("the id is 1 to 40 characters")
    }
}

/// Whether two ids would be taken for the same program (case and surrounding spaces aside).
pub fn same_id(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// An id for a session called `name` that none of `taken` is: HL2TRX-name (its letters, digits, - and _), with -2,
/// -3… after it if that's taken.
pub fn make_id(name: &str, taken: &[String]) -> String {
    let part: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(30).collect();
    let base = if part.is_empty() { ID_PREFIX.to_string() } else { format!("{ID_PREFIX}-{part}") };
    let free = |id: &str| !taken.iter().any(|t| same_id(t, id));
    if free(&base) {
        return base;
    }
    (2..).map(|n| format!("{base}-{n}")).find(|id| free(id)).unwrap()
}

// ---- WSJT-X's messages: QDataStream, big endian ----

struct Msg(Vec<u8>);

impl Msg {
    fn new(kind: u32, id: &str) -> Msg {
        let mut m = Msg(Vec::with_capacity(128));
        m.u32(MAGIC);
        m.u32(SCHEMA);
        m.u32(kind);
        m.str(id);
        m
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    fn bool(&mut self, v: bool) {
        self.0.push(v as u8);
    }
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    /// utf8: its length, then its bytes.
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
}

fn heartbeat(id: &str) -> Vec<u8> {
    let mut m = Msg::new(HEARTBEAT, id);
    m.u32(SCHEMA); // the highest schema it speaks
    m.str(super::PROGRAM); // version
    m.str(env!("CARGO_PKG_VERSION")); // revision
    m.0
}

fn close(id: &str) -> Vec<u8> {
    Msg::new(CLOSE, id).0
}

/// What the receiving program shows of the station, as a Status says it.
struct Status<'a> {
    dial_hz: u64,
    mode: &'a str,
    de_call: &'a str,
    de_grid: &'a str,
    config: &'a str,
}

fn status(id: &str, s: &Status) -> Vec<u8> {
    let mut m = Msg::new(STATUS, id);
    m.u64(s.dial_hz);
    m.str(s.mode);
    m.str(""); // DX call
    m.str(""); // report
    m.str(s.mode); // Tx mode
    m.bool(false); // Tx enabled
    m.bool(false); // transmitting
    m.bool(true); // decoding
    m.u32(0); // Rx DF
    m.u32(0); // Tx DF
    m.str(s.de_call);
    m.str(s.de_grid);
    m.str(""); // DX grid
    m.bool(false); // Tx watchdog
    m.str(""); // sub-mode
    m.bool(false); // fast mode
    m.u8(0); // special operation mode: none
    m.u32(NA); // frequency tolerance
    m.u32(NA); // T/R period
    m.str(s.config); // configuration name
    m.str(""); // Tx message
    m.0
}

/// A QTime: ms since midnight UTC.
fn qtime(ms: i64) -> u32 {
    ms.rem_euclid(86_400_000) as u32
}

struct Ft<'a> {
    period_ms: i64,
    snr: i32,
    dt: f64,
    df_hz: u32,
    symbol: &'a str,
    message: &'a str,
    low_confidence: bool,
}

fn decode(id: &str, d: &Ft) -> Vec<u8> {
    let mut m = Msg::new(DECODE, id);
    m.bool(true); // new
    m.u32(qtime(d.period_ms));
    m.i32(d.snr);
    m.f64(d.dt);
    m.u32(d.df_hz);
    m.str(d.symbol);
    m.str(d.message);
    m.bool(d.low_confidence);
    m.bool(false); // off air
    m.0
}

fn wspr_decode(id: &str, period_ms: i64, s: &super::wspr::Spot) -> Vec<u8> {
    let mut m = Msg::new(WSPR_DECODE, id);
    m.bool(true); // new
    m.u32(qtime(period_ms));
    m.i32(s.snr);
    m.f64(s.dt);
    m.u64((s.freq_mhz * 1e6).round() as u64);
    m.i32(s.drift);
    m.str(&s.call);
    m.str(&s.grid);
    m.i32(s.dbm);
    m.bool(false); // off air
    m.0
}

/// The decoder's symbol for a mode, as its lines (and so WSJT-X's Decode messages) give it.
fn symbol(mode: &str) -> &'static str {
    if mode == "FT4" { "+" } else { "~" }
}

/// The messages a cycle makes, one a message text (the first of any repeated), in the order decoded.
pub(super) fn cycle_messages(id: &str, c: &Cycle) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    let mut seen = HashSet::new();
    match c.mode.as_str() {
        "FT8" | "FT4" => {
            for h in &c.ft {
                let text = h.message.trim();
                if text.is_empty() || !seen.insert(text.to_string()) {
                    continue;
                }
                let d = Ft {
                    period_ms: c.period_ms,
                    snr: h.snr,
                    dt: h.dt as f64,
                    df_hz: h.freq.max(0.0).round() as u32,
                    symbol: symbol(&c.mode),
                    message: text,
                    low_confidence: h.low_confidence,
                };
                out.push((text.to_string(), decode(id, &d)));
            }
        }
        "WSPR" => {
            for s in c.wspr.iter().filter_map(|l| super::wspr::parse_all_wspr(l)) {
                if seen.insert(s.message.clone()) {
                    out.push((s.message.clone(), wspr_decode(id, c.period_ms, &s)));
                }
            }
        }
        _ => {}
    }
    out
}

// ---- the broadcasters ----

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    mode: String,
    dial_hz: i64,
    period_ms: i64,
}

struct Broadcaster {
    cfg: Config,
    sock: Option<UdpSocket>,
    to: Option<SocketAddr>,
    resolved_at: Instant,
    beat_at: Instant,
    /// The dial and mode the last Status gave.
    last: Option<(u64, String)>,
    seen: HashMap<Key, (Instant, HashSet<String>)>,
    sent: u64,
    errors: u64,
    last_error: String,
}

impl Broadcaster {
    fn new(cfg: Config, now: Instant) -> Broadcaster {
        let mut b = Broadcaster {
            cfg,
            sock: None,
            to: None,
            resolved_at: now,
            beat_at: now,
            last: None,
            seen: HashMap::new(),
            sent: 0,
            errors: 0,
            last_error: String::new(),
        };
        b.resolve(now);
        b.beat(now);
        tracing::info!("WSJT-X UDP: {} to {}:{}", b.cfg.id, b.cfg.host, b.cfg.port);
        b
    }

    /// The host looked up (once, as the receiver project's; again now and then while it doesn't resolve), and a socket for it.
    fn resolve(&mut self, now: Instant) {
        self.resolved_at = now;
        let addr = (self.cfg.host.as_str(), self.cfg.port).to_socket_addrs().ok().and_then(|mut a| a.next());
        let Some(addr) = addr else {
            self.to = None;
            self.last_error = format!("{} doesn't resolve", self.cfg.host);
            return;
        };
        let bind: SocketAddr = if addr.is_ipv6() { "[::]:0".parse().unwrap() } else { "0.0.0.0:0".parse().unwrap() };
        match UdpSocket::bind(bind) {
            Ok(s) => {
                // (a broadcast address works too; a multicast group's packets stay on this network)
                let _ = s.set_broadcast(true);
                let _ = s.set_nonblocking(true);
                self.sock = Some(s);
                self.to = Some(addr);
                self.last_error.clear();
            }
            Err(e) => {
                self.to = None;
                self.last_error = format!("no socket: {e}");
            }
        }
    }

    /// One message out. Nobody listening is no error (the program may not be running), nor counted as one.
    fn send(&mut self, m: &[u8]) {
        let (Some(s), Some(to)) = (&self.sock, self.to) else { return };
        match s.send_to(m, to) {
            Ok(_) => self.sent += 1,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {}
            Err(e) => {
                self.errors += 1;
                self.last_error = e.to_string();
            }
        }
    }

    fn beat(&mut self, now: Instant) {
        self.beat_at = now;
        let m = heartbeat(&self.cfg.id);
        self.send(&m);
    }

    fn tick(&mut self, now: Instant) {
        if self.to.is_none() && now.duration_since(self.resolved_at) >= RESOLVE_EVERY {
            self.resolve(now);
        }
        if now.duration_since(self.beat_at) >= HEARTBEAT_EVERY {
            self.beat(now);
        }
        self.seen.retain(|_, (at, _)| now.duration_since(*at) < SEEN_KEEP);
    }

    fn cycle(&mut self, c: &Cycle, call: &str, locator: &str, now: Instant) {
        let key = Key { mode: c.mode.clone(), dial_hz: c.dial_hz.round() as i64, period_ms: c.period_ms };
        let msgs = cycle_messages(&self.cfg.id, c);
        let seen = &mut self.seen.entry(key).or_insert_with(|| (now, HashSet::new())).1;
        let fresh: Vec<Vec<u8>> =
            msgs.into_iter().filter(|(text, _)| seen.insert(text.clone())).map(|(_, m)| m).collect();
        if fresh.is_empty() {
            return;
        }
        let dial = c.dial_hz.round().max(0.0) as u64;
        if self.last.as_ref() != Some(&(dial, c.mode.clone())) {
            self.last = Some((dial, c.mode.clone()));
            let band = station::adif::band_of(c.dial_hz);
            let config = if band.is_empty() { c.mode.clone() } else { format!("{band}_{}", c.mode) };
            let m = status(
                &self.cfg.id,
                &Status { dial_hz: dial, mode: &c.mode, de_call: call, de_grid: locator, config: &config },
            );
            self.send(&m);
        }
        for m in &fresh {
            self.send(m);
        }
    }

    fn stop(&mut self) {
        let m = close(&self.cfg.id);
        self.send(&m);
        tracing::info!("WSJT-X UDP: {} stopped", self.cfg.id);
    }
}

/// Every session's broadcaster.
#[derive(Default)]
pub struct Udp {
    on: Mutex<HashMap<String, Broadcaster>>,
    /// The server stopping: none started again.
    stopped: std::sync::atomic::AtomicBool,
}

impl Udp {
    /// The sessions' settings as they are now (every session's): a broadcaster for each one on, started, changed
    /// (stopped, started again) or stopped to match.
    pub fn reconcile(&self, want: &[(String, Config)]) {
        let now = Instant::now();
        let mut on = self.on.lock().unwrap();
        if self.stopped.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let wanted: HashMap<&str, &Config> =
            want.iter().filter(|(_, c)| c.on && !c.id.is_empty()).map(|(s, c)| (s.as_str(), c)).collect();
        let gone: Vec<String> =
            on.keys().filter(|s| wanted.get(s.as_str()).is_none_or(|c| **c != on[*s].cfg)).cloned().collect();
        for s in gone {
            if let Some(mut b) = on.remove(&s) {
                b.stop();
            }
        }
        for (s, c) in wanted {
            if !on.contains_key(s) {
                on.insert(s.to_string(), Broadcaster::new(c.clone(), now));
            }
        }
    }

    /// A page's cycle on session `session`: its decodes to the session's broadcaster, if it has one on.
    pub fn cycle(&self, session: &str, c: &Cycle, call: &str, locator: &str) {
        let now_ms = station::db::now_ms();
        if c.period_ms < now_ms - LIVE_MS
            || c.period_ms > now_ms + super::MAX_AHEAD_MS
            || !c.dial_hz.is_finite()
            || c.dial_hz <= 0.0
        {
            return;
        }
        if let Some(b) = self.on.lock().unwrap().get_mut(session) {
            b.cycle(c, call, locator, Instant::now());
        }
    }

    /// Heartbeats due, hosts not found tried again, old memories gone.
    pub fn tick(&self) {
        let now = Instant::now();
        for b in self.on.lock().unwrap().values_mut() {
            b.tick(now);
        }
    }

    /// How a session's is going: null when it has none running.
    pub fn status(&self, session: &str) -> serde_json::Value {
        match self.on.lock().unwrap().get(session) {
            None => serde_json::Value::Null,
            Some(b) => serde_json::json!({
                "to": b.to.map(|a| a.to_string()),
                "sent": b.sent,
                "errors": b.errors,
                "last_error": b.last_error,
            }),
        }
    }

    /// Every broadcaster closed (the server stopping).
    pub fn stop(&self) {
        let mut on = self.on.lock().unwrap();
        self.stopped.store(true, std::sync::atomic::Ordering::SeqCst);
        for (_, mut b) in on.drain() {
            b.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A QDataStream reader, as a program reading the messages would.
    struct Rd<'a>(&'a [u8]);
    impl Rd<'_> {
        fn take(&mut self, n: usize) -> &[u8] {
            let (a, b) = self.0.split_at(n);
            self.0 = b;
            a
        }
        fn u32(&mut self) -> u32 {
            u32::from_be_bytes(self.take(4).try_into().unwrap())
        }
        fn i32(&mut self) -> i32 {
            i32::from_be_bytes(self.take(4).try_into().unwrap())
        }
        fn u64(&mut self) -> u64 {
            u64::from_be_bytes(self.take(8).try_into().unwrap())
        }
        fn f64(&mut self) -> f64 {
            f64::from_be_bytes(self.take(8).try_into().unwrap())
        }
        fn bool(&mut self) -> bool {
            self.take(1)[0] != 0
        }
        fn u8(&mut self) -> u8 {
            self.take(1)[0]
        }
        fn str(&mut self) -> String {
            let n = self.u32() as usize;
            String::from_utf8(self.take(n).to_vec()).unwrap()
        }
        fn header(&mut self, kind: u32, id: &str) {
            assert_eq!(self.u32(), MAGIC);
            assert_eq!(self.u32(), 3);
            assert_eq!(self.u32(), kind);
            assert_eq!(self.str(), id);
        }
    }

    const T: i64 = 1_765_540_815_000; // 2025-12-12 12:00:15 UTC

    fn ft_cycle(mode: &str, decodes: &[(i32, f32, f32, &str, bool)]) -> Cycle {
        Cycle {
            mode: mode.into(),
            dial_hz: 14_074_000.0,
            period_ms: T,
            ft: decodes
                .iter()
                .map(|&(snr, dt, freq, m, lc)| super::super::FtHeard {
                    snr,
                    dt,
                    freq,
                    message: m.into(),
                    low_confidence: lc,
                })
                .collect(),
            wspr: vec![],
        }
    }

    #[test]
    fn heartbeat_and_close_are_wsjtxs() {
        let h = heartbeat("HL2TRX-test");
        let mut r = Rd(&h);
        r.header(0, "HL2TRX-test");
        assert_eq!(r.u32(), 3);
        assert_eq!(r.str(), "HL2TRX");
        assert_eq!(r.str(), env!("CARGO_PKG_VERSION"));
        assert!(r.0.is_empty());
        let c = close("x");
        let mut r = Rd(&c);
        r.header(6, "x");
        assert!(r.0.is_empty());
        // (the bytes themselves: magic, schema, type, id's length and bytes)
        assert_eq!(c, [0xad, 0xbc, 0xcb, 0xda, 0, 0, 0, 3, 0, 0, 0, 6, 0, 0, 0, 1, b'x']);
    }

    #[test]
    fn a_status_has_every_field_in_order() {
        let m = status(
            "id",
            &Status { dial_hz: 14_074_000, mode: "FT8", de_call: "M9PSY", de_grid: "IO86ha", config: "20m_FT8" },
        );
        let mut r = Rd(&m);
        r.header(1, "id");
        assert_eq!(r.u64(), 14_074_000);
        assert_eq!(r.str(), "FT8");
        assert_eq!(r.str(), "");
        assert_eq!(r.str(), "");
        assert_eq!(r.str(), "FT8");
        assert!(!r.bool());
        assert!(!r.bool());
        assert!(r.bool());
        assert_eq!(r.u32(), 0);
        assert_eq!(r.u32(), 0);
        assert_eq!(r.str(), "M9PSY");
        assert_eq!(r.str(), "IO86ha");
        assert_eq!(r.str(), "");
        assert!(!r.bool());
        assert_eq!(r.str(), "");
        assert!(!r.bool());
        assert_eq!(r.u8(), 0);
        assert_eq!(r.u32(), u32::MAX);
        assert_eq!(r.u32(), u32::MAX);
        assert_eq!(r.str(), "20m_FT8");
        assert_eq!(r.str(), "");
        assert!(r.0.is_empty());
    }

    #[test]
    fn ft_decodes_are_as_wsjtx_sends_them() {
        let c = ft_cycle(
            "FT4",
            &[
                (-12, 0.3, 1234.6, "CQ DL1ABC JO62", false),
                (3, -0.1, 800.0, "M9PSY DL1ABC -05", true),
                (-20, 0.2, 1500.0, "CQ DL1ABC JO62", false),
            ],
        );
        let ms = cycle_messages("id", &c);
        assert_eq!(ms.len(), 2, "a message repeated in a cycle: once");
        let mut r = Rd(&ms[0].1);
        r.header(2, "id");
        assert!(r.bool());
        assert_eq!(r.u32(), 12 * 3_600_000 + 15_000, "the period's start, ms since midnight");
        assert_eq!(r.i32(), -12);
        assert!((r.f64() - 0.3).abs() < 1e-6);
        assert_eq!(r.u32(), 1235, "the audio frequency above the dial");
        assert_eq!(r.str(), "+");
        assert_eq!(r.str(), "CQ DL1ABC JO62");
        assert!(!r.bool());
        assert!(!r.bool());
        assert!(r.0.is_empty());
        let mut r = Rd(&ms[1].1);
        r.header(2, "id");
        r.take(1 + 4 + 4 + 8 + 4);
        assert_eq!(r.str(), "+");
        assert_eq!(r.str(), "M9PSY DL1ABC -05");
        assert!(r.bool(), "low confidence");
        let ms = cycle_messages("id", &ft_cycle("FT8", &[(-1, 0.0, 10.0, "CQ K1ABC FN42", false)]));
        let mut r = Rd(&ms[0].1);
        r.header(2, "id");
        r.take(1 + 4 + 4 + 8 + 4);
        assert_eq!(r.str(), "~");
    }

    #[test]
    fn wspr_decodes_come_from_the_lines() {
        let line = "251212 1200 -21  0.4  14.097087  DL1ABC JO62 37           -1  0.40  1  1    0  0  25     1   818";
        let c = Cycle {
            mode: "WSPR".into(),
            dial_hz: 14_095_600.0,
            period_ms: T - 15_000,
            ft: vec![],
            wspr: vec![line.into(), line.into(), "junk".into()],
        };
        let ms = cycle_messages("id", &c);
        assert_eq!(ms.len(), 1);
        let mut r = Rd(&ms[0].1);
        r.header(10, "id");
        assert!(r.bool());
        assert_eq!(r.u32(), 12 * 3_600_000);
        assert_eq!(r.i32(), -21);
        assert!((r.f64() - 0.4).abs() < 1e-9);
        assert_eq!(r.u64(), 14_097_087);
        assert_eq!(r.i32(), -1);
        assert_eq!(r.str(), "DL1ABC");
        assert_eq!(r.str(), "JO62");
        assert_eq!(r.i32(), 37);
        assert!(!r.bool());
        assert!(r.0.is_empty());
    }

    #[test]
    fn settings_and_ids() {
        assert_eq!(Config::parse(None), Config::default());
        assert!(!Config::default().on);
        let c = Config::parse(Some(r#"{"on":true,"host":"10.0.0.2","port":2238,"id":"Mine"}"#));
        assert_eq!(c, Config { on: true, host: "10.0.0.2".into(), port: 2238, id: "Mine".into() });
        assert_eq!(Config::parse(Some(&c.json().to_string())), c);
        assert_eq!(Config::parse(Some(r#"{"port":0,"host":""}"#)), Config::default());
        assert_eq!(Config::parse(Some(r#"{"port":70000}"#)).port, DEFAULT_PORT);
        assert_eq!(make_id("ft-tx", &[]), "HL2TRX-ft-tx");
        assert_eq!(make_id("My shack!", &[]), "HL2TRX-Myshack");
        assert_eq!(make_id("", &[]), "HL2TRX");
        let taken = vec!["hl2trx-test".to_string(), "HL2TRX-test-2".to_string()];
        assert_eq!(make_id("test", &taken), "HL2TRX-test-3");
        assert!(same_id(" Mine ", "MINE"));
        assert!(check_id("").is_err());
        assert!(check_id(&"x".repeat(41)).is_err());
        assert!(check_id("JTDX-ish id").is_ok());
        assert!(check_host("239.255.0.1").is_ok());
        assert!(check_host("::1").is_ok());
        assert!(check_host("shack-pc.local").is_ok());
        assert!(check_host("").is_err());
        assert!(check_host("a b").is_err());
    }

    #[test]
    fn a_broadcaster_sends_once_a_message_with_a_status_on_change() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let port = rx.local_addr().unwrap().port();
        let udp = Udp::default();
        let cfg = Config { on: true, host: "127.0.0.1".into(), port, id: "T1".into() };
        udp.reconcile(&[("s1".into(), cfg.clone()), ("s2".into(), Config { on: false, ..cfg.clone() })]);
        let mut buf = [0u8; 2048];
        let mut next = || {
            let n = rx.recv(&mut buf).unwrap();
            let mut r = Rd(&buf[..n]);
            assert_eq!(r.u32(), MAGIC);
            r.u32();
            let kind = r.u32();
            (kind, r.str())
        };
        assert_eq!(next(), (HEARTBEAT, "T1".into()), "a heartbeat at once");
        let now = station::db::now_ms();
        let p = now - now.rem_euclid(15_000);
        let mut c = ft_cycle("FT8", &[(-10, 0.1, 1200.0, "CQ DL1ABC JO62", false)]);
        c.period_ms = p;
        udp.cycle("s1", &c, "M9PSY", "IO86ha");
        assert_eq!(next().0, STATUS);
        assert_eq!(next().0, DECODE);
        // (the same cycle from another page, with one more decode: only that one; the dial unchanged, no Status)
        c.ft.push(super::super::FtHeard {
            snr: -3,
            dt: 0.0,
            freq: 900.0,
            message: "M9PSY DL1ABC -05".into(),
            low_confidence: false,
        });
        udp.cycle("s1", &c, "M9PSY", "IO86ha");
        assert_eq!(next().0, DECODE);
        // (an old cycle: not sent; another session's: none of this one's)
        let mut old = c.clone();
        old.period_ms = p - LIVE_MS - 15_000;
        old.ft[0].message = "CQ OLD1 AA00".into();
        udp.cycle("s1", &old, "M9PSY", "IO86ha");
        udp.cycle("s2", &c, "M9PSY", "IO86ha");
        // (another mode: a Status first)
        let mut w = ft_cycle("FT4", &[(-5, 0.0, 700.0, "CQ K1ABC FN42", false)]);
        w.period_ms = p;
        udp.cycle("s1", &w, "M9PSY", "IO86ha");
        assert_eq!(next().0, STATUS);
        assert_eq!(next().0, DECODE);
        // (changed: closed, started again under its new id; turned off: closed)
        udp.reconcile(&[("s1".into(), Config { id: "T2".into(), ..cfg.clone() })]);
        assert_eq!(next(), (CLOSE, "T1".into()));
        assert_eq!(next(), (HEARTBEAT, "T2".into()));
        assert!(udp.status("s1")["sent"].as_u64().unwrap() >= 1);
        udp.reconcile(&[("s1".into(), Config { on: false, ..cfg })]);
        assert_eq!(next(), (CLOSE, "T2".into()));
        assert!(udp.status("s1").is_null());
        assert!(rx.recv(&mut buf).is_err(), "nothing else");
    }
}
