//! WSJT-X's UDP messages with programs that take them (GridTracker, JTAlert, loggers): a session's own broadcaster,
//! to its host and port, under its own id. As the receiver project's broadcaster: a Heartbeat at once and every 15 s,
//! a Decode (FT8, FT4) or WSPRDecode for each decode, and a Close when it stops; and as WSJT-X itself, a Status
//! whenever anything in it changes (before the decodes of another dial or mode, always), a Clear when the decodes are
//! cleared, and QSOLogged with LoggedADIF for each QSO the session logs. The fields are WSJT-X's own
//! (Network/NetworkMessage.hpp, schema 3, as its main window fills them): a decode's time is its period's start, its
//! DT the decoder's, its frequency offset the audio frequency above the dial, its mode the decoder's one-character
//! symbol ("~" FT8, "+" FT4).
//!
//! The pages decode, and run the QSOs: more than one may be on a session. A cycle's message is sent once, whichever
//! page gives it (only live cycles go: one a page sends again long after, from its outbox, is not news). The Status is
//! one page's: the one transmitting, else the one the operator turned to last.
//!
//! Requests come back to the same socket (wsjtxin.rs), if the session takes them (off unless it's switched on), and
//! only from the address the messages go to, with the session's id. One that starts or changes a QSO goes to that same
//! one page, so it's done once; halting goes to all of them, and cuts the over in the server too. Whether a request may
//! transmit is a switch of its own, passed on to the page.

use super::Cycle;
use super::wsjtxin::{self, Request, Said};
use station::adif::Fields;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use wire::pb;
use wire::pb::digi_request::What;
use wire::pb::server_message::Msg as S;

/// The session setting: written only by the server (`PUT /api/sessions/{id}/wsjtx-udp`), so ids are checked.
pub const SETTINGS_KEY: &str = "hl2trx.wsjtx_udp";
pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 2237;
/// Ids made for sessions: this, then the session's name.
pub const ID_PREFIX: &str = "HL2TRX";

pub(super) const MAGIC: u32 = 0xadbc_cbda;
pub(super) const SCHEMA: u32 = 3;
const HEARTBEAT: u32 = 0;
const STATUS: u32 = 1;
const DECODE: u32 = 2;
const CLEAR: u32 = 3;
const QSO_LOGGED: u32 = 5;
const CLOSE: u32 = 6;
const WSPR_DECODE: u32 = 10;
const LOGGED_ADIF: u32 = 12;
const HEARTBEAT_EVERY: Duration = Duration::from_secs(15);
/// A cycle older than this (its start) is not sent: WSPR's come 2 minutes and its decoding after theirs.
pub const LIVE_MS: i64 = 5 * 60 * 1000;

/// The oldest start a mode's cycle may have, ms ago: FST4's and FST4W's periods are as long as that or longer, so
/// theirs counts from the period's end (FST4's longest, as its cycles don't say which).
fn live_ms(mode: &str) -> i64 {
    let period_s = if mode == "FST4" { 300 } else { super::fst4w::period(mode).unwrap_or(0) };
    LIVE_MS + i64::from(period_s) * 1_000
}
/// Messages sent, remembered this long (a page's late copy of a cycle is not sent twice).
const SEEN_KEEP: Duration = Duration::from_secs(10 * 60);
/// A host that didn't resolve: tried again this often.
const RESOLVE_EVERY: Duration = Duration::from_secs(30);
/// Decodes kept to be sent again (Replay) and answered (Reply), as many as WSJT-X keeps.
const HISTORY: usize = 5000;
/// Old decodes sent in one look at the sockets (every 50 ms): a listener's buffer isn't overrun.
const REPLAY_BATCH: usize = 50;
/// Callsigns highlighted at most.
const HIGHLIGHTS: usize = 5000;
/// WSJT-X's "not applicable" for the Status's frequency tolerance, and its T/R period where the mode has only one (FT8,
/// FT4).
const NA: u32 = u32::MAX;

/// A session's setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub on: bool,
    pub host: String,
    pub port: u16,
    /// Its id ("" until the server makes one).
    pub id: String,
    /// Requests taken from the program it sends to.
    pub accept: bool,
    /// Those requests may transmit (Reply turning Enable Tx on, a free text sent). Nothing without `accept`.
    pub transmit: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            on: false,
            host: DEFAULT_HOST.into(),
            port: DEFAULT_PORT,
            id: String::new(),
            accept: false,
            transmit: false,
        }
    }
}

impl Config {
    /// As the session keeps it (off, to 127.0.0.1:2237, where it says nothing).
    pub fn parse(json: Option<&str>) -> Config {
        let v: serde_json::Value = json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
        let d = Config::default();
        let flag = |k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        Config {
            on: flag("on"),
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
            accept: flag("accept"),
            transmit: flag("transmit"),
        }
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({ "on": self.on, "host": self.host, "port": self.port, "id": self.id, "accept": self.accept, "transmit": self.transmit })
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
    /// A QDateTime (`ms` since 1970): the Julian day, ms since midnight, and that it's UTC.
    fn datetime(&mut self, ms: i64) {
        self.0.extend_from_slice(&(ms.div_euclid(86_400_000) + 2_440_588).to_be_bytes());
        self.u32(qtime(ms));
        self.u8(1);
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
#[derive(Default)]
struct Status<'a> {
    dial_hz: u64,
    mode: &'a str,
    /// The T/R period, s, of a mode that has several (FST4, FST4W); 0: none.
    period_s: u32,
    dx_call: &'a str,
    dx_grid: &'a str,
    report: &'a str,
    tx_on: bool,
    transmitting: bool,
    decoding: bool,
    rx_df: u32,
    tx_df: u32,
    de_call: &'a str,
    de_grid: &'a str,
    watchdog: bool,
    activity: u8,
    config: &'a str,
    tx_message: &'a str,
}

fn status(id: &str, s: &Status) -> Vec<u8> {
    let mut m = Msg::new(STATUS, id);
    m.u64(s.dial_hz);
    m.str(s.mode);
    m.str(s.dx_call);
    m.str(s.report);
    m.str(s.mode); // Tx mode
    m.bool(s.tx_on);
    m.bool(s.transmitting);
    m.bool(s.decoding);
    m.u32(s.rx_df);
    m.u32(s.tx_df);
    m.str(s.de_call);
    m.str(s.de_grid);
    m.str(s.dx_grid);
    m.bool(s.watchdog);
    m.str(""); // sub-mode
    m.bool(false); // fast mode
    m.u8(s.activity);
    m.u32(NA); // frequency tolerance
    m.u32(if s.period_s == 0 { NA } else { s.period_s }); // T/R period
    m.str(s.config); // configuration name
    m.str(s.tx_message);
    m.0
}

/// A configuration's name for a dial and mode: its band and the mode.
fn config_name(dial_hz: f64, mode: &str) -> String {
    let band = station::adif::band_of(dial_hz);
    if band.is_empty() { mode.to_string() } else { format!("{band}_{mode}") }
}

/// A page's QSO as a Status.
fn status_of(id: &str, s: &pb::DigiState) -> Vec<u8> {
    status(
        id,
        &Status {
            dial_hz: s.dial_hz.round().max(0.0) as u64,
            mode: &s.mode,
            period_s: s.period_s,
            dx_call: &s.dx_call,
            dx_grid: &s.dx_grid,
            report: &s.report,
            tx_on: s.tx_on,
            transmitting: s.transmitting,
            decoding: s.decoding,
            rx_df: s.rx_hz,
            tx_df: s.tx_hz,
            de_call: &s.my_call,
            de_grid: &s.my_grid,
            watchdog: s.watchdog,
            activity: u8::try_from(s.activity).unwrap_or(0),
            config: &config_name(s.dial_hz, &s.mode),
            tx_message: &s.tx_message,
        },
    )
}

fn clear(id: &str) -> Vec<u8> {
    Msg::new(CLEAR, id).0
}

/// A QSO logged (its ADIF fields), as WSJT-X's log dialog says it: the times UTC, the frequency transmitted on.
/// None: no call, or no time.
fn qso_logged(id: &str, f: &Fields) -> Option<Vec<u8>> {
    let g = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let or = |a: &str, b: &str| if g(a).is_empty() { g(b).to_string() } else { g(a).to_string() };
    let on = station::adif::when(g("QSO_DATE"), g("TIME_ON"))?;
    // (an end without a date is the start's, or the next day's)
    let off = match (g("QSO_DATE_OFF"), g("TIME_OFF")) {
        (_, "") => on,
        ("", t) => station::adif::when(g("QSO_DATE"), t).map_or(on, |o| if o < on { o + 86_400_000 } else { o }),
        (d, t) => station::adif::when(d, t).unwrap_or(on),
    };
    if g("CALL").is_empty() {
        return None;
    }
    let mut m = Msg::new(QSO_LOGGED, id);
    m.datetime(off);
    m.str(g("CALL"));
    m.str(g("GRIDSQUARE"));
    m.u64(station::cabrillo::freq_hz(g("FREQ")).unwrap_or(0));
    m.str(&or("SUBMODE", "MODE"));
    m.str(g("RST_SENT"));
    m.str(g("RST_RCVD"));
    m.str(g("TX_PWR"));
    m.str(g("COMMENT"));
    m.str(g("NAME"));
    m.datetime(on);
    m.str(g("OPERATOR"));
    m.str(g("STATION_CALLSIGN"));
    m.str(g("MY_GRIDSQUARE"));
    m.str(&or("STX_STRING", "STX"));
    m.str(&or("SRX_STRING", "SRX"));
    m.str(g("PROP_MODE"));
    m.str(g("SAT_NAME"));
    m.str(g("SAT_MODE"));
    m.str(g("FREQ_RX"));
    Some(m.0)
}

/// The same QSO as an ADIF file of one record, laid out as WSJT-X's (the whole message reads as one).
fn logged_adif(id: &str, f: &Fields) -> Vec<u8> {
    let mut m = Msg::new(LOGGED_ADIF, id);
    let prog = super::PROGRAM;
    m.str(&format!(
        "\n<adif_ver:5>{}\n<programid:{}>{prog}\n<EOH>\n{}",
        station::adif::ADIF_VER,
        prog.len(),
        station::adif::write_record(&crate::upload::services::upload_fields(f))
    ));
    m.0
}

/// A QTime: ms since midnight UTC.
fn qtime(ms: i64) -> u32 {
    ms.rem_euclid(86_400_000) as u32
}

struct Ft<'a> {
    new: bool,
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
    m.bool(d.new);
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

fn wspr_decode(id: &str, new: bool, period_ms: i64, s: &super::wspr::Spot) -> Vec<u8> {
    let mut m = Msg::new(WSPR_DECODE, id);
    m.bool(new);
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
    match mode {
        "FT4" | "FT2" => "+",
        "FT8" => "~",
        _ => "`", // FST4
    }
}

/// A decode sent, kept to be answered or sent again.
struct Old {
    receiver: u32,
    mode: String,
    dial_hz: f64,
    period_ms: i64,
    /// FT8, FT4 and FST4: the decode, its message as it was sent. None: WSPR's and FST4W's, which have no answering.
    heard: Option<super::FtHeard>,
    /// Its message, not new any more.
    again: Vec<u8>,
}

/// The messages a cycle makes, one a message text (the first of any repeated), in the order decoded; each with what's
/// kept of it.
fn cycle_messages(id: &str, receiver: u32, c: &Cycle) -> Vec<(String, Vec<u8>, Old)> {
    let mut out = vec![];
    let mut seen = HashSet::new();
    let old =
        |heard, again| Old { receiver, mode: c.mode.clone(), dial_hz: c.dial_hz, period_ms: c.period_ms, heard, again };
    match c.mode.as_str() {
        "FT8" | "FT4" | "FT2" | "FST4" => {
            for h in &c.ft {
                let text = h.message.trim();
                if text.is_empty() || !seen.insert(text.to_string()) {
                    continue;
                }
                let d = |new| Ft {
                    new,
                    period_ms: c.period_ms,
                    snr: h.snr,
                    dt: h.dt as f64,
                    df_hz: h.freq.max(0.0).round() as u32,
                    symbol: symbol(&c.mode),
                    message: text,
                    low_confidence: h.low_confidence,
                };
                let kept = super::FtHeard { message: text.to_string(), ..h.clone() };
                out.push((text.to_string(), decode(id, &d(true)), old(Some(kept), decode(id, &d(false)))));
            }
        }
        "WSPR" => {
            for s in c.wspr.iter().filter_map(|l| super::wspr::parse_all_wspr(l)) {
                if seen.insert(s.message.clone()) {
                    let m = |new| wspr_decode(id, new, c.period_ms, &s);
                    out.push((s.message.clone(), m(true), old(None, m(false))));
                }
            }
        }
        m => {
            for s in super::fst4w::period(m).map(|p| super::fst4w::spots(c, p)).unwrap_or_default() {
                if seen.insert(s.message.clone()) {
                    let m = |new| wspr_decode(id, new, c.period_ms, &s);
                    out.push((s.message.clone(), m(true), old(None, m(false))));
                }
            }
        }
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
    /// The last Status sent (one the same isn't sent again).
    last: Vec<u8>,
    seen: HashMap<Key, (Instant, HashSet<String>)>,
    /// The decodes sent and not cleared since, oldest first.
    history: VecDeque<Old>,
    /// Decodes being sent again, and what came up meanwhile, to go after them.
    waiting: VecDeque<Vec<u8>>,
    /// The callsigns marked: their colours.
    marks: BTreeMap<String, (String, String)>,
    sent: u64,
    errors: u64,
    last_error: String,
    /// Requests taken; and datagrams not (from another address, for another id), the last one's sender.
    taken: u64,
    refused: u64,
    last_refused: String,
    /// The programs that have sent it anything (requests or only a greeting), the latest last.
    heard: Vec<Peer>,
}

/// A program talking to a broadcaster, from the address it sends to.
struct Peer {
    from: SocketAddr,
    /// What it calls itself, where it says (a heartbeat's version).
    says: String,
    at_ms: i64,
    /// The last thing it asked ("": nothing yet).
    asked: String,
}

/// Programs remembered, at most.
const PEERS: usize = 8;

impl Broadcaster {
    fn new(cfg: Config, now: Instant) -> Broadcaster {
        let mut b = Broadcaster {
            cfg,
            sock: None,
            to: None,
            resolved_at: now,
            beat_at: now,
            last: vec![],
            seen: HashMap::new(),
            history: VecDeque::new(),
            waiting: VecDeque::new(),
            marks: BTreeMap::new(),
            sent: 0,
            errors: 0,
            last_error: String::new(),
            taken: 0,
            refused: 0,
            last_refused: String::new(),
            heard: vec![],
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

    /// One message out, after any waiting.
    fn say(&mut self, m: Vec<u8>) {
        if self.waiting.is_empty() {
            self.send(&m);
        } else {
            self.waiting.push_back(m);
        }
    }

    /// A Status, unless it's the last one again.
    fn say_status(&mut self, m: Vec<u8>) {
        if self.last != m {
            self.last = m.clone();
            self.say(m);
        }
    }

    /// Whether requests can come from where it sends to: one computer's address, not a group's.
    fn hears(&self) -> bool {
        self.cfg.accept
            && self.to.is_some_and(|a| {
                !a.ip().is_multicast() && !matches!(a.ip(), IpAddr::V4(v) if v.is_broadcast() || v.is_unspecified())
            })
    }

    /// The next request come in: from the address sent to, for this id. (None: no more.)
    fn hear(&mut self, buf: &mut [u8]) -> Option<Request> {
        for _ in 0..256 {
            let (Some(s), Some(to)) = (&self.sock, self.to) else { return None };
            let (n, from) = match s.recv_from(buf) {
                Ok(r) => r,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return None,
                // (Windows says here that nobody was listening)
                Err(_) => continue,
            };
            let read = wsjtxin::read(&buf[..n]);
            // (one of a group's listeners, or another computer: not what this sends to)
            if from.ip().to_canonical() != to.ip().to_canonical() {
                self.refused += 1;
                self.last_refused = format!("{} isn't where the messages go", from.ip());
                continue;
            }
            if let Some((id, q)) = &read
                && *id == self.cfg.id
            {
                self.met(from, q);
            }
            match read {
                // (its switch off: only that it's there)
                _ if !self.cfg.accept => {}
                Some((id, Said::Asked(q))) if id == self.cfg.id => {
                    self.taken += 1;
                    return Some(q);
                }
                Some((id, Said::Asked(_))) => {
                    self.refused += 1;
                    let id: String = id.chars().filter(|c| !c.is_control()).take(40).collect();
                    self.last_refused = format!("for the id {id:?}");
                }
                // (a heartbeat, or something newer than this)
                Some(_) => {}
                None => {
                    self.refused += 1;
                    self.last_refused = "not a WSJT-X message".into();
                }
            }
        }
        None
    }

    /// A program has sent it something.
    fn met(&mut self, from: SocketAddr, q: &Said) {
        let mut p = match self.heard.iter().position(|p| p.from == from) {
            Some(i) => self.heard.remove(i),
            None => Peer { from, says: String::new(), at_ms: 0, asked: String::new() },
        };
        p.at_ms = station::db::now_ms();
        match q {
            Said::Asked(q) => p.asked = q.said(),
            Said::Hello(v) => p.says = v.chars().filter(|c| !c.is_control()).take(40).collect(),
            Said::Other => {}
        }
        if self.heard.len() >= PEERS {
            self.heard.remove(0);
        }
        self.heard.push(p);
    }

    /// The decode a Reply describes, among those sent.
    fn find(&self, time: u32, snr: i32, dt: f64, df: u32, mode: &str, message: &str) -> Option<&Old> {
        let message = message.trim();
        self.history.iter().rev().find(|o| {
            o.heard.as_ref().is_some_and(|h| {
                qtime(o.period_ms) == time
                    && h.snr == snr
                    && (h.dt as f64 - dt).abs() < 0.01
                    && h.freq.max(0.0).round() as u32 == df
                    && symbol(&o.mode) == mode
                    && h.message == message
            })
        })
    }

    /// Every decode again, then the Status: a batch at a time (`drain`).
    fn replay(&mut self) {
        if !self.waiting.is_empty() {
            return;
        }
        self.waiting.extend(self.history.iter().map(|o| o.again.clone()));
        if !self.last.is_empty() {
            self.waiting.push_back(self.last.clone());
        }
    }

    fn drain(&mut self) {
        for _ in 0..REPLAY_BATCH {
            let Some(m) = self.waiting.pop_front() else { return };
            self.send(&m);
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

    /// `lead`: the receiver's QSO, as the page that speaks for it has it.
    fn cycle(
        &mut self,
        receiver: u32,
        c: &Cycle,
        call: &str,
        locator: &str,
        lead: Option<&pb::DigiState>,
        now: Instant,
    ) {
        let key = Key { mode: c.mode.clone(), dial_hz: c.dial_hz.round() as i64, period_ms: c.period_ms };
        let msgs = cycle_messages(&self.cfg.id, receiver, c);
        let seen = &mut self.seen.entry(key).or_insert_with(|| (now, HashSet::new())).1;
        let fresh: Vec<(Vec<u8>, Old)> =
            msgs.into_iter().filter(|(text, ..)| seen.insert(text.clone())).map(|(_, m, o)| (m, o)).collect();
        if fresh.is_empty() {
            return;
        }
        // (FST4W's cycles have their period in their mode)
        let beacon = super::fst4w::period(&c.mode);
        let mode = if beacon.is_some() { "FST4W" } else { &c.mode };
        // (the dial and mode these are of, said first: with the QSO, if its receiver is still there)
        let m = match lead.filter(|s| s.mode == c.mode && s.dial_hz.round() == c.dial_hz.round()) {
            Some(s) => status_of(&self.cfg.id, s),
            None => status(
                &self.cfg.id,
                &Status {
                    dial_hz: c.dial_hz.round().max(0.0) as u64,
                    mode,
                    period_s: beacon.unwrap_or(0),
                    decoding: true,
                    de_call: call,
                    de_grid: locator,
                    config: &config_name(c.dial_hz, mode),
                    ..Default::default()
                },
            ),
        };
        self.say_status(m);
        for (m, o) in fresh {
            self.say(m);
            if self.history.len() >= HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(o);
        }
    }

    fn stop(&mut self) {
        let m = close(&self.cfg.id);
        self.send(&m);
        tracing::info!("WSJT-X UDP: {} stopped", self.cfg.id);
    }
}

/// A page that may transmit, and its FT8 and FT4 decoders' QSOs (by receiver).
struct Page {
    session: String,
    tx: UnboundedSender<S>,
    states: BTreeMap<u32, Kept>,
}

struct Kept {
    state: pb::DigiState,
    /// Counted up each time the operator turned to it, over every page.
    turned: u64,
}

#[derive(Default)]
struct Pages {
    on: HashMap<u64, Page>,
    turns: u64,
}

impl Pages {
    /// The page that speaks for a session (for one receiver of it): the one with Enable Tx on or transmitting, else
    /// the one the operator turned to last.
    fn lead(&self, session: &str, receiver: Option<u32>) -> Option<(&Page, &pb::DigiState)> {
        self.on
            .iter()
            .filter(|(_, p)| p.session == session)
            .flat_map(|(id, p)| p.states.iter().map(move |(rx, k)| (id, p, rx, k)))
            .filter(|(_, _, rx, _)| receiver.is_none_or(|r| r == **rx))
            .max_by_key(|(id, _, rx, k)| (k.state.transmitting, k.state.tx_on, k.turned, **id, std::cmp::Reverse(**rx)))
            .map(|(_, p, _, k)| (p, &k.state))
    }

    fn all(&self, session: &str, m: &pb::DigiRequest) {
        for p in self.on.values().filter(|p| p.session == session) {
            let _ = p.tx.send(S::DigiRequest(m.clone()));
        }
    }
}

fn ask(what: What, may_transmit: bool) -> pb::DigiRequest {
    pb::DigiRequest { what: Some(what), may_transmit }
}

fn mark(call: &str, background: &str, foreground: &str, last: bool) -> pb::DigiHighlight {
    pb::DigiHighlight { call: call.into(), background: background.into(), foreground: foreground.into(), last }
}

type Halt = Box<dyn Fn(&str, bool) + Send + Sync>;

/// What it needs of the rest of the server.
pub struct Hooks {
    /// Cuts what a session has waiting to go, and on the air too (`true`).
    pub halt: Halt,
    /// A session's own locator.
    pub locator: Box<dyn Fn(&str) -> String + Send + Sync>,
}

/// Every session's broadcaster, and the pages on them. (Locked in this order: `on`, `pages`, `moved`.)
#[derive(Default)]
pub struct Udp {
    on: Mutex<HashMap<String, Broadcaster>>,
    pages: Mutex<Pages>,
    /// Sessions given a location by their program: it, and the station's own it stands in for (which, changed by the
    /// operator, stands again).
    moved: Mutex<HashMap<String, (String, String)>>,
    hooks: std::sync::OnceLock<Hooks>,
    /// The server stopping: none started again.
    stopped: std::sync::atomic::AtomicBool,
}

impl Udp {
    pub fn hook(&self, h: Hooks) {
        let _ = self.hooks.set(h);
    }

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
        // (what its program asked for goes with it)
        let forget = |s: &str, b: &mut Broadcaster| {
            let pages = self.pages.lock().unwrap();
            if !std::mem::take(&mut b.marks).is_empty() {
                pages.all(s, &ask(What::Highlights(pb::DigiHighlights { reset: true, calls: vec![] }), false));
            }
            if self.moved.lock().unwrap().remove(s).is_some() {
                pages.all(s, &ask(What::Locator(String::new()), false));
            }
        };
        // Only what its program may ask changed: the decodes it was sent can still be answered.
        for (s, b) in on.iter_mut() {
            let Some(c) = wanted.get(s.as_str()) else { continue };
            if b.cfg != **c && b.cfg == (Config { accept: b.cfg.accept, transmit: b.cfg.transmit, ..(*c).clone() }) {
                if b.cfg.accept && !c.accept {
                    forget(s, b);
                }
                b.cfg = (*c).clone();
            }
        }
        let gone: Vec<String> =
            on.keys().filter(|s| wanted.get(s.as_str()).is_none_or(|c| **c != on[*s].cfg)).cloned().collect();
        for s in gone {
            if let Some(mut b) = on.remove(&s) {
                b.stop();
                forget(&s, &mut b);
            }
        }
        for (s, c) in wanted {
            if !on.contains_key(s) {
                let mut b = Broadcaster::new(c.clone(), now);
                if let Some((_, st)) = self.pages.lock().unwrap().lead(s, None) {
                    let m = status_of(&c.id, st);
                    b.say_status(m);
                }
                on.insert(s.to_string(), b);
            }
        }
    }

    /// A page on session `session` that may transmit: requests go to it from now on. Told what stands already.
    pub fn attach(&self, page: u64, session: &str, tx: UnboundedSender<S>) {
        let on = self.on.lock().unwrap();
        let calls: Vec<_> = on
            .get(session)
            .map(|b| b.marks.iter().map(|(c, (bg, fg))| mark(c, bg, fg, false)).collect())
            .unwrap_or_default();
        if !calls.is_empty() {
            let m = What::Highlights(pb::DigiHighlights { reset: true, calls });
            let _ = tx.send(S::DigiRequest(ask(m, false)));
        }
        let mut pages = self.pages.lock().unwrap();
        if let Some((l, _)) = self.moved.lock().unwrap().get(session) {
            let _ = tx.send(S::DigiRequest(ask(What::Locator(l.clone()), false)));
        }
        pages.on.insert(page, Page { session: session.into(), tx, states: BTreeMap::new() });
    }

    pub fn detach(&self, page: u64) {
        let mut on = self.on.lock().unwrap();
        let mut pages = self.pages.lock().unwrap();
        if let Some(p) = pages.on.remove(&page) {
            Self::speak(&mut on, &pages, &p.session);
        }
    }

    /// A page's QSO as it is now (its decoder gone: no longer one).
    pub fn state(&self, page: u64, s: pb::DigiState) {
        let mut on = self.on.lock().unwrap();
        let mut g = self.pages.lock().unwrap();
        let pages = &mut *g;
        let Some(p) = pages.on.get_mut(&page) else { return };
        let (session, rx) = (p.session.clone(), s.receiver_id);
        if s.gone {
            p.states.remove(&rx);
        } else {
            let before = p.states.get(&rx);
            let turned = match before {
                Some(k) if k.state.touched_ms == s.touched_ms => k.turned,
                _ => {
                    pages.turns += 1;
                    pages.turns
                }
            };
            p.states.insert(rx, Kept { state: s, turned });
        }
        Self::speak(&mut on, pages, &session);
    }

    /// The session's Status, if it's another now.
    fn speak(on: &mut HashMap<String, Broadcaster>, pages: &Pages, session: &str) {
        let Some(b) = on.get_mut(session) else { return };
        let Some((_, s)) = pages.lead(session, None) else { return };
        let m = status_of(&b.cfg.id, s);
        b.say_status(m);
    }

    /// A page cleared a receiver's decodes: they can't be answered any more, nor sent again.
    pub fn cleared(&self, page: u64, receiver: u32) {
        let mut on = self.on.lock().unwrap();
        let session = self.pages.lock().unwrap().on.get(&page).map(|p| p.session.clone());
        let Some(b) = session.and_then(|s| on.get_mut(&s)) else { return };
        b.history.retain(|o| o.receiver != receiver);
        // (the message means all of them: another receiver's still there go again after it)
        let m = clear(&b.cfg.id);
        b.say(m);
        if !b.history.is_empty() {
            b.replay();
        }
    }

    /// A page's cycle on session `session`: its decodes to the session's broadcaster, if it has one on.
    pub fn cycle(&self, session: &str, receiver: u32, c: &Cycle, call: &str, locator: &str) {
        let now_ms = station::db::now_ms();
        if c.period_ms < now_ms - live_ms(&c.mode)
            || c.period_ms > now_ms + super::MAX_AHEAD_MS
            || !c.dial_hz.is_finite()
            || c.dial_hz <= 0.0
        {
            return;
        }
        if let Some(b) = self.on.lock().unwrap().get_mut(session) {
            let pages = self.pages.lock().unwrap();
            b.cycle(receiver, c, call, locator, pages.lead(session, Some(receiver)).map(|(_, s)| s), Instant::now());
            // (another receiver's QSO going on: the Status is its again)
            if let Some((_, s)) = pages.lead(session, None) {
                let m = status_of(&b.cfg.id, s);
                b.say_status(m);
            }
        }
    }

    /// A QSO session `session` logged.
    pub fn logged(&self, session: &str, f: &Fields) {
        if let Some(b) = self.on.lock().unwrap().get_mut(session)
            && let Some(m) = qso_logged(&b.cfg.id, f)
        {
            b.say(m);
            let m = logged_adif(&b.cfg.id, f);
            b.say(m);
        }
    }

    /// The locator a session's program gave it, in place of its station's (`own`).
    pub fn locator(&self, session: &str, own: &str) -> Option<String> {
        self.moved.lock().unwrap().get(session).filter(|(_, was)| was == own).map(|(l, _)| l.clone())
    }

    /// Heartbeats due, hosts not found tried again, old memories gone.
    pub fn tick(&self) {
        let now = Instant::now();
        for b in self.on.lock().unwrap().values_mut() {
            b.tick(now);
        }
    }

    /// The requests come in done, and a batch of any decodes going again. True: look again soon.
    pub fn poll(&self) -> bool {
        let mut buf = [0u8; 4096];
        let mut on = self.on.lock().unwrap();
        let mut soon = false;
        for (session, b) in on.iter_mut() {
            soon |= b.hears();
            for _ in 0..64 {
                let Some(q) = b.hear(&mut buf) else { break };
                if b.hears() {
                    self.take(session, b, q);
                }
            }
            b.drain();
            soon |= !b.waiting.is_empty();
        }
        soon
    }

    fn take(&self, session: &str, b: &mut Broadcaster, q: Request) {
        let may = b.cfg.transmit;
        let pages = self.pages.lock().unwrap();
        // (done once: by the page that speaks for the session)
        let one = |rx: Option<u32>, what: What| {
            if let Some((p, _)) = pages.lead(session, rx) {
                let _ = p.tx.send(S::DigiRequest(ask(what, may)));
            }
        };
        match q {
            Request::Halt { auto_only } => {
                tracing::info!("WSJT-X UDP: {}: halt Tx{}", b.cfg.id, if auto_only { " after this over" } else { "" });
                pages.all(session, &ask(What::Halt(pb::DigiHalt { auto_only }), may));
                if let Some(h) = self.hooks.get() {
                    (h.halt)(session, !auto_only);
                }
            }
            Request::Reply { time, snr, dt, df, mode, message, modifiers } => {
                let Some(o) = b.find(time, snr, dt, df, &mode, &message) else {
                    tracing::info!("WSJT-X UDP: {}: a reply to a decode not sent, not done", b.cfg.id);
                    return;
                };
                tracing::info!("WSJT-X UDP: {}: reply to {:?}", b.cfg.id, message.trim());
                let heard = o.heard.as_ref().map(|h| pb::FtHeard {
                    snr: h.snr,
                    freq: h.freq,
                    message: h.message.clone(),
                    dt: h.dt,
                    low_confidence: h.low_confidence,
                    ap: h.ap.into(),
                });
                let what = pb::DigiReply {
                    receiver_id: o.receiver,
                    mode: o.mode.clone(),
                    dial_hz: o.dial_hz,
                    period_ms: o.period_ms,
                    heard,
                    modifiers: modifiers as u32,
                };
                one(Some(o.receiver), What::Reply(what));
            }
            Request::FreeText { text, send } => {
                if wsjtxin::text_ok(&text) {
                    one(None, What::FreeText(pb::DigiFreeText { text, send }));
                }
            }
            Request::Replay => b.replay(),
            Request::Clear { window } if window <= 2 => {
                if window != 1 {
                    b.history.clear();
                }
                pages.all(session, &ask(What::Clear(window as u32), may));
            }
            Request::Clear { .. } => {}
            Request::Location(l) => {
                let Some(l) = wsjtxin::locator(&l) else { return };
                pages.all(session, &ask(What::Locator(l.clone()), may));
                let own = self.hooks.get().map(|h| (h.locator)(session)).unwrap_or_default();
                self.moved.lock().unwrap().insert(session.to_string(), (l, own));
            }
            Request::Highlight { call, .. } if call == wsjtxin::CLEAR_ALL => {
                b.marks.clear();
                pages.all(session, &ask(What::Highlights(pb::DigiHighlights { reset: true, calls: vec![] }), may));
            }
            Request::Highlight { call, background, foreground, last } => {
                let call = call.trim().to_ascii_uppercase();
                if !wsjtxin::call_ok(&call) {
                    return;
                }
                if !last {
                    if background.is_empty() && foreground.is_empty() {
                        b.marks.remove(&call);
                    } else if b.marks.len() < HIGHLIGHTS || b.marks.contains_key(&call) {
                        b.marks.insert(call.clone(), (background.clone(), foreground.clone()));
                    } else {
                        return;
                    }
                }
                let calls = vec![mark(&call, &background, &foreground, last)];
                pages.all(session, &ask(What::Highlights(pb::DigiHighlights { reset: false, calls }), may));
            }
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
                "hears": b.hears(),
                "taken": b.taken,
                "refused": b.refused,
                "last_refused": b.last_refused,
                "heard": b.heard.iter().rev().map(|p| serde_json::json!({
                    "from": p.from.ip().to_canonical().to_string(), "says": p.says, "at_ms": p.at_ms, "asked": p.asked,
                })).collect::<Vec<_>>(),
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
                    ap: 0,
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
            &Status {
                dial_hz: 14_074_000,
                mode: "FT8",
                decoding: true,
                de_call: "M9PSY",
                de_grid: "IO86ha",
                config: "20m_FT8",
                ..Default::default()
            },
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
        // (FST4's period, where FT8 has "not applicable": the third field from the end)
        let tail = |s: &pb::DigiState| {
            let m = status_of("id", s);
            let name = config_name(s.dial_hz, &s.mode).len();
            let at = m.len() - 4 - 4 - name - 4;
            u32::from_be_bytes(m[at..at + 4].try_into().unwrap())
        };
        assert_eq!(tail(&qso_state(1, 0.0)), u32::MAX);
        assert_eq!(tail(&pb::DigiState { mode: "FST4".into(), period_s: 300, ..qso_state(1, 0.0) }), 300);
    }

    #[test]
    fn a_long_period_is_live_when_its_decoded() {
        let (udp, l, _) = station_with(false, false);
        let _p = page(&udp, 1, "s1");
        // (each as it comes: its period, and ten seconds' decoding)
        for (mode, period_ms) in [("FST4", 300_000), ("FST4W-300", 300_000), ("FST4W-1800", 1_800_000)] {
            let text = if mode == "FST4" { "CQ K1ABC FN42" } else { "K1ABC FN42 37" };
            let mut c = ft_cycle(mode, &[(-31, 0.1, 1_500.0, text, false)]);
            c.period_ms = station::db::now_ms() - period_ms - 10_000;
            udp.cycle("s1", 1, &c, "M9PSY", "IO86ha");
            assert_eq!(l.next().unwrap().0, STATUS, "{mode}");
            assert!(matches!(l.next().unwrap().0, DECODE | WSPR_DECODE), "{mode}");
        }
        assert_eq!(live_ms("FT8"), LIVE_MS);
    }

    #[test]
    fn an_fst4w_cycle_says_its_mode_and_period_apart() {
        let (udp, l, _) = station_with(false, false);
        let _p = page(&udp, 1, "s1");
        let mut c = ft_cycle("FST4W-900", &[(-31, 0.1, 1_500.0, "K1ABC FN42 37", false)]);
        (c.dial_hz, c.period_ms) = (474_200.0, station::db::now_ms() - 910_000);
        udp.cycle("s1", 1, &c, "M9PSY", "IO86ha");
        let (k, m, _) = l.next().unwrap();
        assert_eq!(k, STATUS);
        let mut r = Rd(&m);
        r.header(STATUS, "HL2TRX-t");
        assert_eq!(r.u64(), 474_200);
        assert_eq!(r.str(), "FST4W");
        let end = "630m_FST4W";
        assert!(m.windows(end.len()).any(|w| w == end.as_bytes()));
        assert!(m.windows(4).any(|w| w == 900u32.to_be_bytes()));
        assert_eq!(l.next().unwrap().0, WSPR_DECODE);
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
        let ms = cycle_messages("id", 1, &c);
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
        let ms = cycle_messages("id", 1, &ft_cycle("FT8", &[(-1, 0.0, 10.0, "CQ K1ABC FN42", false)]));
        let mut r = Rd(&ms[0].1);
        r.header(2, "id");
        r.take(1 + 4 + 4 + 8 + 4);
        assert_eq!(r.str(), "~");
        let ms = cycle_messages("id", 1, &ft_cycle("FT2", &[(-1, 0.0, 10.0, "CQ K1ABC FN42", false)]));
        let mut r = Rd(&ms[0].1);
        r.header(2, "id");
        r.take(1 + 4 + 4 + 8 + 4);
        assert_eq!(r.str(), "+");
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
        let ms = cycle_messages("id", 1, &c);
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
        assert_eq!(
            c,
            Config { on: true, host: "10.0.0.2".into(), port: 2238, id: "Mine".into(), accept: false, transmit: false }
        );
        let c = Config { accept: true, transmit: true, ..c };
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
        let cfg = Config { on: true, port, id: "T1".into(), ..Default::default() };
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
        udp.cycle("s1", 1, &c, "M9PSY", "IO86ha");
        assert_eq!(next().0, STATUS);
        assert_eq!(next().0, DECODE);
        // (the same cycle from another page, with one more decode: only that one; the dial unchanged, no Status)
        c.ft.push(super::super::FtHeard {
            snr: -3,
            dt: 0.0,
            freq: 900.0,
            message: "M9PSY DL1ABC -05".into(),
            low_confidence: false,
            ap: 0,
        });
        udp.cycle("s1", 1, &c, "M9PSY", "IO86ha");
        assert_eq!(next().0, DECODE);
        // (an old cycle: not sent; another session's: none of this one's)
        let mut old = c.clone();
        old.period_ms = p - LIVE_MS - 15_000;
        old.ft[0].message = "CQ OLD1 AA00".into();
        udp.cycle("s1", 1, &old, "M9PSY", "IO86ha");
        udp.cycle("s2", 1, &c, "M9PSY", "IO86ha");
        // (another mode: a Status first)
        let mut w = ft_cycle("FT4", &[(-5, 0.0, 700.0, "CQ K1ABC FN42", false)]);
        w.period_ms = p;
        udp.cycle("s1", 1, &w, "M9PSY", "IO86ha");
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

    use super::super::wsjtxin::tests::{hex, real};
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    fn fields(f: &[(&str, &str)]) -> Fields {
        f.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn a_qso() -> Fields {
        fields(&[
            ("CALL", "DL1ABC"),
            ("GRIDSQUARE", "JO62"),
            ("FREQ", "14.075234"),
            ("MODE", "MFSK"),
            ("SUBMODE", "FT4"),
            ("RST_SENT", "-12"),
            ("RST_RCVD", "-07"),
            ("TX_PWR", "50"),
            ("COMMENT", "Tnx"),
            ("NAME", "Hans"),
            ("QSO_DATE", "20251224"),
            ("TIME_ON", "120000"),
            ("QSO_DATE_OFF", "20251224"),
            ("TIME_OFF", "120115"),
            ("OPERATOR", "M9PSY"),
            ("STATION_CALLSIGN", "GM9PSY"),
            ("MY_GRIDSQUARE", "IO86ha"),
            ("STX_STRING", "001"),
            ("SRX_STRING", "002"),
            ("PROP_MODE", "F2"),
        ])
    }

    #[test]
    fn a_qso_logged_is_byte_for_byte_qts() {
        // (made by Qt's QDataStream from the same fields, in the order WSJT-X's MessageClient writes them)
        let want = hex(
            "adbccbda00000003000000050000000269640000000000258d6a029452f80100000006444c31414243000000044a4f36320000000000d6c56200000003465434000000032d3132000000032d303700000002353000000003546e780000000448616e730000000000258d6a02932e0001000000054d3950535900000006474d3950535900000006494f383668610000000330303100000003303032000000024632000000000000000000000000",
        );
        assert_eq!(qso_logged("id", &a_qso()).unwrap(), want);
        // (an end with no date, past midnight; none at all; no start or call: nothing to say)
        let mut f = a_qso();
        f.remove("QSO_DATE_OFF");
        f.insert("TIME_ON".into(), "235900".into());
        f.insert("TIME_OFF".into(), "000100".into());
        let m = qso_logged("id", &f).unwrap();
        let mut r = Rd(&m);
        r.header(QSO_LOGGED, "id");
        assert_eq!((r.u64(), r.u32(), r.u8()), (2_461_035, 60_000, 1));
        f.remove("TIME_OFF");
        let m = qso_logged("id", &f).unwrap();
        let mut r = Rd(&m);
        r.header(QSO_LOGGED, "id");
        assert_eq!((r.u64(), r.u32()), (2_461_034, 86_340_000));
        f.remove("CALL");
        assert_eq!(qso_logged("id", &f), None);
        let mut f = a_qso();
        f.remove("TIME_ON");
        assert_eq!(qso_logged("id", &f), None);
    }

    #[test]
    fn the_adif_of_a_qso_is_a_file_without_what_is_private() {
        let mut f = a_qso();
        f.insert("NOTES".into(), "between us".into());
        f.insert("APP_X_Y".into(), "z".into());
        let m = logged_adif("id", &f);
        let mut r = Rd(&m);
        r.header(LOGGED_ADIF, "id");
        let t = r.str();
        assert!(r.0.is_empty());
        assert!(t.starts_with("\n<adif_ver:5>3.1.5\n<programid:6>HL2TRX\n<EOH>\n"), "{t}");
        assert!(t.ends_with("<EOR>") && t.contains("<CALL:6>DL1ABC"));
        assert!(!t.contains("between us") && !t.contains("APP_X"));
        assert_eq!(station::adif::read_adi(&t).1.len(), 1);
    }

    /// A program listening: what comes to it, and what it sends back.
    struct Listener(UdpSocket);
    impl Listener {
        fn new() -> Listener {
            let s = UdpSocket::bind("127.0.0.1:0").unwrap();
            s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
            Listener(s)
        }
        fn cfg(&self, accept: bool, transmit: bool) -> Config {
            let port = self.0.local_addr().unwrap().port();
            Config { on: true, port, id: "HL2TRX-t".into(), accept, transmit, ..Default::default() }
        }
        /// The next message: its kind, itself, and where from.
        fn next(&self) -> Option<(u32, Vec<u8>, SocketAddr)> {
            let mut buf = [0u8; 4096];
            let (n, from) = self.0.recv_from(&mut buf).ok()?;
            Some((u32::from_be_bytes(buf[8..12].try_into().unwrap()), buf[..n].to_vec(), from))
        }
        fn kinds(&self) -> Vec<u32> {
            std::iter::from_fn(|| self.next()).map(|m| m.0).collect()
        }
    }

    /// A broadcaster on "s1" to a listener, which knows where to answer.
    fn station_with(accept: bool, transmit: bool) -> (Udp, Listener, SocketAddr) {
        let l = Listener::new();
        let udp = Udp::default();
        udp.reconcile(&[("s1".into(), l.cfg(accept, transmit))]);
        let from = l.next().unwrap().2;
        let at = SocketAddr::new("127.0.0.1".parse().unwrap(), from.port());
        (udp, l, at)
    }

    fn page(udp: &Udp, id: u64, session: &str) -> UnboundedReceiver<S> {
        let (tx, rx) = unbounded_channel();
        udp.attach(id, session, tx);
        rx
    }

    fn qso_state(rx: u32, touched_ms: f64) -> pb::DigiState {
        pb::DigiState {
            receiver_id: rx,
            mode: "FT8".into(),
            dial_hz: 14_074_000.0,
            my_call: "M9PSY".into(),
            my_grid: "IO86ha".into(),
            touched_ms,
            ..Default::default()
        }
    }

    /// A poll, once what was sent has come in.
    fn poll(udp: &Udp) -> bool {
        std::thread::sleep(Duration::from_millis(30));
        udp.poll()
    }

    fn got(p: &mut UnboundedReceiver<S>) -> Vec<pb::DigiRequest> {
        std::iter::from_fn(|| p.try_recv().ok())
            .map(|m| match m {
                S::DigiRequest(r) => r,
                m => panic!("{m:?}"),
            })
            .collect()
    }

    /// A live cycle with the decode the real Reply answers, but for its time.
    fn heard_now(udp: &Udp, rx: u32) -> i64 {
        let now = station::db::now_ms();
        let mut c = ft_cycle("FT8", &[(-12, 0.3, 1235.2, "CQ DL1ABC JO62", false)]);
        c.period_ms = now - now.rem_euclid(15_000);
        udp.cycle("s1", rx, &c, "M9PSY", "IO86ha");
        c.period_ms
    }

    fn reply_at(period_ms: i64) -> Vec<u8> {
        let mut b = real("reply");
        b[24..28].copy_from_slice(&qtime(period_ms).to_be_bytes());
        b
    }

    #[test]
    fn a_status_is_the_qso_of_the_page_that_leads() {
        let (udp, l, _) = station_with(false, false);
        let _p1 = page(&udp, 1, "s1");
        let _p2 = page(&udp, 2, "s1");
        let mut s = qso_state(1, 10.0);
        s.dx_call = "DL1ABC".into();
        s.dx_grid = "JO62".into();
        s.report = "-12".into();
        (s.tx_on, s.transmitting, s.watchdog) = (true, true, true);
        (s.rx_hz, s.tx_hz, s.activity) = (1200, 1500, 7);
        s.tx_message = "DL1ABC M9PSY IO86".into();
        udp.state(1, s.clone());
        let (k, m, _) = l.next().unwrap();
        assert_eq!(k, STATUS);
        let mut r = Rd(&m);
        r.header(STATUS, "HL2TRX-t");
        assert_eq!(
            (r.u64(), r.str(), r.str(), r.str(), r.str()),
            (14_074_000, "FT8".into(), "DL1ABC".into(), "-12".into(), "FT8".into())
        );
        assert_eq!((r.bool(), r.bool(), r.bool(), r.u32(), r.u32()), (true, true, false, 1200, 1500));
        assert_eq!((r.str(), r.str(), r.str()), ("M9PSY".into(), "IO86ha".into(), "JO62".into()));
        assert_eq!((r.bool(), r.str(), r.bool(), r.u8()), (true, "".into(), false, 7));
        assert_eq!((r.u32(), r.u32(), r.str(), r.str()), (NA, NA, "20m_FT8".into(), "DL1ABC M9PSY IO86".into()));
        assert!(r.0.is_empty());
        // (the same again: not sent; another page, turned to later, but this one transmits: nor its)
        udp.state(1, s.clone());
        udp.state(2, qso_state(1, 99.0));
        assert!(l.next().is_none());
        // (done transmitting: the other's, turned to last)
        (s.tx_on, s.transmitting) = (false, false);
        udp.state(1, s.clone());
        let (_, m, _) = l.next().unwrap();
        assert!(!String::from_utf8_lossy(&m).contains("DL1ABC"));
        // (it goes: this one's again)
        udp.detach(2);
        let (_, m, _) = l.next().unwrap();
        assert!(String::from_utf8_lossy(&m).contains("DL1ABC"));
        // (a page not attached: nothing)
        udp.state(9, qso_state(1, 1000.0));
        assert!(l.next().is_none());
    }

    #[test]
    fn nothing_is_done_with_requests_switched_off() {
        let (udp, l, at) = station_with(false, true);
        let mut p = page(&udp, 1, "s1");
        udp.state(1, qso_state(1, 1.0));
        let t = heard_now(&udp, 1);
        let halted = std::sync::Arc::new(Mutex::new(0));
        let h = halted.clone();
        udp.hook(Hooks { halt: Box::new(move |_, _| *h.lock().unwrap() += 1), locator: Box::new(|_| "".into()) });
        l.kinds();
        for n in ["clear", "halt_now", "free", "location", "highlight", "replay", "heartbeat"] {
            l.0.send_to(&real(n), at).unwrap();
        }
        l.0.send_to(&reply_at(t), at).unwrap();
        assert!(!poll(&udp), "no need to look often");
        assert!(got(&mut p).is_empty());
        assert_eq!(*halted.lock().unwrap(), 0);
        assert!(l.next().is_none(), "nothing replayed");
        assert_eq!(udp.locator("s1", ""), None);
        let s = udp.status("s1");
        assert_eq!((&s["taken"], &s["hears"]), (&0.into(), &false.into()));
        // (but it's known who is there, for the operator to see)
        assert_eq!(s["heard"][0]["says"], "2.7.0");
        assert_eq!(s["heard"][0]["from"], "127.0.0.1");
    }

    #[test]
    fn switched_on_later_what_was_sent_before_is_answered_and_off_again_what_was_asked_goes() {
        let (udp, l, at) = station_with(false, false);
        let mut p = page(&udp, 1, "s1");
        udp.state(1, qso_state(1, 1.0));
        let t = heard_now(&udp, 1);
        let cfg = udp.on.lock().unwrap()["s1"].cfg.clone();
        let set = |accept, transmit| udp.reconcile(&[("s1".into(), Config { accept, transmit, ..cfg.clone() })]);
        set(true, false);
        l.0.send_to(&reply_at(t), at).unwrap();
        let mut keep = real("highlight");
        *keep.last_mut().unwrap() = 0;
        l.0.send_to(&keep, at).unwrap();
        poll(&udp);
        let q = got(&mut p);
        assert!(matches!(q[0].what, Some(What::Reply(_))) && !q[0].may_transmit, "{q:?}");
        assert_eq!(q.len(), 2);
        set(true, true);
        l.0.send_to(&reply_at(t), at).unwrap();
        poll(&udp);
        assert!(got(&mut p)[0].may_transmit);
        set(false, false);
        let q = got(&mut p);
        assert!(matches!(&q[..], [pb::DigiRequest { what: Some(What::Highlights(h)), .. }] if h.reset), "{q:?}");
        l.0.send_to(&reply_at(t), at).unwrap();
        poll(&udp);
        assert!(got(&mut p).is_empty());
    }

    #[test]
    fn a_request_acts_once_whichever_pages_are_open() {
        for transmit in [false, true] {
            let (udp, l, at) = station_with(true, transmit);
            let mut a = page(&udp, 1, "s1");
            let mut b = page(&udp, 2, "s1");
            let mut other = page(&udp, 3, "s2");
            udp.state(1, qso_state(1, 5.0));
            udp.state(2, qso_state(1, 1.0));
            udp.state(3, qso_state(1, 9.0));
            let t = heard_now(&udp, 1);
            // (page 2's was reported last: turned to last)
            l.0.send_to(&reply_at(t), at).unwrap();
            l.0.send_to(&real("free"), at).unwrap();
            assert!(poll(&udp), "looked for often");
            assert!(got(&mut a).is_empty());
            let q = got(&mut b);
            assert_eq!(q.len(), 2);
            assert!(q.iter().all(|q| q.may_transmit == transmit));
            let Some(What::Reply(r)) = &q[0].what else { panic!("{q:?}") };
            assert_eq!((r.receiver_id, r.period_ms, r.modifiers, r.mode.as_str()), (1, t, 4, "FT8"));
            assert_eq!(r.heard.as_ref().unwrap().message, "CQ DL1ABC JO62");
            let Some(What::FreeText(f)) = &q[1].what else { panic!("{q:?}") };
            assert!(f.send && f.text == "TNX BOB 73 GL");
            // (the operator turns to page 1: now it)
            udp.state(1, qso_state(1, 6.0));
            l.0.send_to(&reply_at(t), at).unwrap();
            poll(&udp);
            assert_eq!((got(&mut a).len(), got(&mut b).len()), (1, 0));
            assert!(got(&mut other).is_empty(), "another session's page");
        }
    }

    #[test]
    fn a_halt_goes_to_every_page_and_the_server() {
        let (udp, l, at) = station_with(true, false);
        let mut a = page(&udp, 1, "s1");
        let mut b = page(&udp, 2, "s1");
        let halted = std::sync::Arc::new(Mutex::new(vec![]));
        let h = halted.clone();
        udp.hook(Hooks {
            halt: Box::new(move |s, now| h.lock().unwrap().push((s.to_string(), now))),
            locator: Box::new(|_| "".into()),
        });
        l.0.send_to(&real("halt_now"), at).unwrap();
        l.0.send_to(&real("halt_auto"), at).unwrap();
        poll(&udp);
        for p in [&mut a, &mut b] {
            let q = got(p);
            assert_eq!(q[0].what, Some(What::Halt(pb::DigiHalt { auto_only: false })));
            assert_eq!(q[1].what, Some(What::Halt(pb::DigiHalt { auto_only: true })));
        }
        assert_eq!(*halted.lock().unwrap(), [("s1".to_string(), true), ("s1".to_string(), false)]);
        // (no page at all: the server still cuts it)
        udp.detach(1);
        udp.detach(2);
        l.0.send_to(&real("halt_now"), at).unwrap();
        poll(&udp);
        assert_eq!(halted.lock().unwrap().len(), 3);
    }

    #[test]
    fn only_a_decode_that_was_sent_is_answered() {
        let (udp, l, at) = station_with(true, true);
        let mut p = page(&udp, 1, "s1");
        udp.state(1, qso_state(1, 1.0));
        let t = heard_now(&udp, 1);
        let mut bad = vec![reply_at(t - 15_000)];
        // (its report, DT, frequency, mode and message each wrong)
        for (i, v) in [(31, 0), (32, 0x40), (43, 0), (48, b'+'), (54, b'X')] {
            let mut b = reply_at(t);
            b[i] = v;
            bad.push(b);
        }
        for b in &bad {
            l.0.send_to(b, at).unwrap();
        }
        poll(&udp);
        assert!(got(&mut p).is_empty());
        l.0.send_to(&reply_at(t), at).unwrap();
        poll(&udp);
        assert_eq!(got(&mut p).len(), 1);
        // (cleared: nothing to answer; the page's decoder gone: nobody to)
        l.0.send_to(&real("clear"), at).unwrap();
        l.0.send_to(&reply_at(t), at).unwrap();
        poll(&udp);
        assert_eq!(got(&mut p).iter().map(|q| q.what.clone().unwrap()).collect::<Vec<_>>(), [What::Clear(2)]);
        heard_now(&udp, 1);
        udp.state(1, pb::DigiState { receiver_id: 1, gone: true, ..Default::default() });
        l.0.send_to(&reply_at(t), at).unwrap();
        poll(&udp);
        assert!(got(&mut p).is_empty());
    }

    #[test]
    fn another_id_or_address_or_rubbish_is_refused() {
        let (udp, l, at) = station_with(true, true);
        let mut p = page(&udp, 1, "s1");
        udp.state(1, qso_state(1, 1.0));
        for i in [12 + 4, 12 + 11] {
            let mut b = real("halt_now");
            b[i] ^= 0x20;
            l.0.send_to(&b, at).unwrap();
        }
        l.0.send_to(b"hello", at).unwrap();
        l.0.send_to(&[], at).unwrap();
        l.0.send_to(&vec![0xff; 9000], at).unwrap();
        poll(&udp);
        assert!(got(&mut p).is_empty());
        assert_eq!(udp.status("s1")["taken"], 0);
        assert!(udp.status("s1")["refused"].as_u64().unwrap() >= 4);
        // (after it all, one that's right still works)
        l.0.send_to(&real("halt_now"), at).unwrap();
        poll(&udp);
        assert_eq!(got(&mut p).len(), 1);
        // (from an address that isn't the one sent to: the same broadcaster, sending elsewhere)
        let mut on = udp.on.lock().unwrap();
        let b = on.get_mut("s1").unwrap();
        b.to = Some("127.0.0.2:2237".parse().unwrap());
        drop(on);
        l.0.send_to(&real("halt_now"), at).unwrap();
        poll(&udp);
        assert!(got(&mut p).is_empty());
        assert!(udp.status("s1")["last_refused"].as_str().unwrap().starts_with("127.0.0.1 isn't"));
        // (a group's address: it can't tell whose request it is, so none)
        udp.on.lock().unwrap().get_mut("s1").unwrap().to = Some("239.255.0.1:2237".parse().unwrap());
        assert_eq!(udp.status("s1")["hears"], false);
        l.0.send_to(&real("halt_now"), at).unwrap();
        poll(&udp);
        assert!(got(&mut p).is_empty());
    }

    #[test]
    fn a_replay_is_every_decode_not_new_then_the_status() {
        let (udp, l, at) = station_with(true, false);
        let _p = page(&udp, 1, "s1");
        udp.state(1, qso_state(1, 1.0));
        let now = station::db::now_ms();
        let texts: Vec<String> = (0..120).map(|i| format!("CQ K1A{i:03} FN42")).collect();
        let mut c = ft_cycle("FT8", &texts.iter().map(|t| (-3, 0.0, 700.0, t.as_str(), false)).collect::<Vec<_>>());
        c.period_ms = now - now.rem_euclid(15_000);
        udp.cycle("s1", 1, &c, "M9PSY", "IO86ha");
        l.kinds();
        l.0.send_to(&real("replay"), at).unwrap();
        poll(&udp);
        // (a second while it runs is the same one; what comes up meanwhile waits its turn)
        l.0.send_to(&real("replay"), at).unwrap();
        udp.logged("s1", &a_qso());
        while !udp.on.lock().unwrap()["s1"].waiting.is_empty() {
            poll(&udp);
        }
        let ms: Vec<_> = std::iter::from_fn(|| l.next()).collect();
        assert_eq!(ms.len(), 120 + 3);
        for (m, t) in ms.iter().zip(&texts) {
            assert_eq!(m.0, DECODE);
            assert_eq!(m.1[24], 0, "not new");
            assert!(String::from_utf8_lossy(&m.1).contains(t.as_str()), "in order");
        }
        assert_eq!(ms[120..].iter().map(|m| m.0).collect::<Vec<_>>(), [STATUS, QSO_LOGGED, LOGGED_ADIF]);
    }

    #[test]
    fn clearing_on_the_page_tells_the_program() {
        let (udp, l, at) = station_with(true, false);
        let mut p = page(&udp, 1, "s1");
        udp.state(1, qso_state(1, 1.0));
        heard_now(&udp, 1);
        l.kinds();
        udp.cleared(1, 2);
        assert_eq!(l.next().unwrap().0, CLEAR);
        while udp.poll() && !udp.on.lock().unwrap()["s1"].waiting.is_empty() {}
        assert_eq!(l.kinds(), [DECODE, STATUS], "another receiver's still there");
        udp.cleared(1, 1);
        assert_eq!(l.kinds(), [CLEAR]);
        l.0.send_to(&real("replay"), at).unwrap();
        poll(&udp);
        assert_eq!(l.kinds(), [STATUS]);
        assert!(got(&mut p).is_empty(), "not told back to the page");
    }

    #[test]
    fn marks_and_the_locator_reach_pages_opened_later_and_go_with_the_program() {
        let (udp, l, at) = station_with(true, false);
        udp.hook(Hooks { halt: Box::new(|_, _| ()), locator: Box::new(|_| "IO86ha".into()) });
        let mut a = page(&udp, 1, "s1");
        let mut keep = real("highlight");
        *keep.last_mut().unwrap() = 0;
        l.0.send_to(&real("highlight"), at).unwrap(); // (last period only: not kept)
        poll(&udp);
        let mut b = page(&udp, 2, "s1");
        assert!(got(&mut b).is_empty());
        l.0.send_to(&keep, at).unwrap();
        l.0.send_to(&real("location"), at).unwrap();
        poll(&udp);
        assert_eq!(got(&mut a).len(), 3);
        let mut c = page(&udp, 3, "s1");
        let q = got(&mut c);
        let Some(What::Highlights(h)) = &q[0].what else { panic!("{q:?}") };
        assert!(h.reset && h.calls == [mark("K1ABC", "#ff0010", "", false)]);
        assert_eq!(q[1].what, Some(What::Locator("IO91wm".into())));
        // (the station's own stands again once the operator changes it)
        assert_eq!(udp.locator("s1", "IO86ha").as_deref(), Some("IO91wm"));
        assert_eq!(udp.locator("s1", "JO01aa"), None);
        assert_eq!(udp.locator("s2", "IO86ha"), None);
        // (unmarked: nothing to tell a new page; switched off: all of it taken back)
        l.0.send_to(&real("unhighlight"), at).unwrap();
        l.0.send_to(&keep, at).unwrap();
        poll(&udp);
        got(&mut a);
        udp.reconcile(&[]);
        let q = got(&mut a);
        assert_eq!(q[0].what, Some(What::Highlights(pb::DigiHighlights { reset: true, calls: vec![] })));
        assert_eq!(q[1].what, Some(What::Locator("".into())));
        assert_eq!(udp.locator("s1", "IO86ha"), None);
    }
}
