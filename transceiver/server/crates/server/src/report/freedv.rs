//! FreeDV Reporter (qso.freedv.org): the stations on air in FreeDV's modes, for the pages' RADE panel, and this
//! station among them while one of its pages has a receiver in RADE. It speaks as FreeDV's own program does
//! (Engine.IO 4 and Socket.IO over a WebSocket, the service's protocol version 2):
//!
//! - It connects as `report` (callsign, grid square, software, receive-only, OS) when the session has a callsign
//!   and a locator, reporting is on for FreeDV Reporter (the session's `hl2trx.reporting`, `freedv`, on unless
//!   false) and a signed-in page is among its pages; else as `view`, which only sees the list.
//! - Once the service says `connection_successful`, a station shown sends its frequency and sideband (`freq_change`,
//!   the sideband as FreeDV 3 adds it: USB or LSB, the side its receiver in RADE is on), its mode
//!   and whether it's transmitting (`tx_report`) and its message (`message_update`); a station hidden says
//!   `hide_self`. Showing again (`show_self`) sends the three again. Each is sent again only when it changes.
//! - A station shown is one with a receiver in RADE that the operator hasn't hidden ("show us as on air"), as
//!   FreeDV hides itself when it isn't running RADE.
//! - Each callsign the decoder reads from an end of over goes as `rx_report` (callsign, mode, SNR); while it's in
//!   sync with no callsign, an empty one about once a second, as FreeDV does.
//!
//! One connection per session (its pages share it: one station, however many pages), started when a page asks
//! and closed a minute after its last page has gone. The stations come to the pages at most once a second.

use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const URL: &str = "wss://qso.freedv.org/socket.io/?EIO=4&transport=websocket";
/// RADE V1, as FreeDV names it.
pub const MODE: &str = "RADEV1";
/// RADE V2's.
pub const MODE_V2: &str = "RADEV2";

/// A page's mode as the service is told it: RADEV2, or else RADEV1 (FreeDV's names; nothing else is sent).
pub fn mode(page: &str) -> &'static str {
    if page.trim().eq_ignore_ascii_case(MODE_V2) { MODE_V2 } else { MODE }
}

/// A page's sideband as the service is told it: "USB", "LSB", or "" not known (FreeDV 3's `freq_change`).
pub fn sideband(page: &str) -> &'static str {
    match page.trim().to_ascii_uppercase().as_str() {
        "USB" => "USB",
        "LSB" => "LSB",
        _ => "",
    }
}
pub const PROTOCOL_VERSION: u32 = 2;
/// The pages get the list at most this often.
const PUBLISH_EVERY: Duration = Duration::from_secs(1);
/// A session's connection outlives its last page by this.
const LINGER: Duration = Duration::from_secs(60);
/// The same callsign heard on more than one page of a session: reported once in this.
const SAME_RX: Duration = Duration::from_secs(5);
/// While in sync with no callsign: an empty report at most this often.
const SYNC_EVERY: Duration = Duration::from_secs(1);

// ---------------------------------------------------------------------------------------------------------------
// The frames

/// An Engine.IO frame from the service, with the Socket.IO message in it.
#[derive(Clone, Debug, PartialEq)]
pub enum Frame {
    /// The transport is open: a ping comes every `ping_interval` ms, and is late after `ping_timeout` more.
    Open {
        ping_interval: u64,
        ping_timeout: u64,
    },
    Close,
    Ping,
    /// The Socket.IO namespace accepted the connection.
    Connected,
    /// It refused it (why).
    Refused(String),
    Event(String, Value),
    /// Anything else (an upgrade's, a Socket.IO disconnect): ignored.
    Other,
    /// Not Engine.IO at all.
    Bad,
}

pub fn parse(s: &str) -> Frame {
    let mut c = s.chars();
    match c.next() {
        Some('0') => {
            let v: Value = serde_json::from_str(c.as_str()).unwrap_or_default();
            Frame::Open {
                ping_interval: v["pingInterval"].as_u64().unwrap_or(25_000),
                ping_timeout: v["pingTimeout"].as_u64().unwrap_or(20_000),
            }
        }
        Some('1') => Frame::Close,
        Some('2') => Frame::Ping,
        Some('4') => {
            let rest = c.as_str();
            match rest.chars().next() {
                Some('0') => Frame::Connected,
                Some('4') => {
                    let v: Value = serde_json::from_str(&rest[1..]).unwrap_or_default();
                    Frame::Refused(v["message"].as_str().unwrap_or("refused").to_string())
                }
                Some('2') => match serde_json::from_str::<Value>(&rest[1..]) {
                    Ok(Value::Array(a)) if a.first().is_some_and(Value::is_string) => Frame::Event(
                        a[0].as_str().unwrap_or_default().to_string(),
                        a.get(1).cloned().unwrap_or(Value::Null),
                    ),
                    _ => Frame::Other,
                },
                _ => Frame::Other,
            }
        }
        Some(d) if d.is_ascii_digit() => Frame::Other,
        _ => Frame::Bad,
    }
}

/// An event to the service.
pub fn emit(name: &str, args: Option<Value>) -> String {
    let a = match args {
        Some(v) => json!([name, v]),
        None => json!([name]),
    };
    format!("42{a}")
}

/// Who connects: reporting as a station, or only looking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ident {
    /// (callsign, grid square): reporting; None: `view`.
    pub station: Option<(String, String)>,
    /// The software, as the list shows it.
    pub version: String,
    /// It can't transmit in RADE.
    pub rx_only: bool,
}

/// FreeDV's names for the operating systems.
fn os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "linux" => "linux",
        "windows" => "windows",
        _ => "other",
    }
}

/// The Socket.IO connect, with its auth.
pub fn connect_frame(i: &Ident) -> String {
    let a = match &i.station {
        Some((call, grid)) => json!({
            "role": "report", "callsign": call, "grid_square": grid, "version": i.version, "rx_only": i.rx_only,
            "os": os(), "protocol_version": PROTOCOL_VERSION,
        }),
        None => json!({ "role": "view", "protocol_version": PROTOCOL_VERSION }),
    };
    format!("40{a}")
}

// ---------------------------------------------------------------------------------------------------------------
// The stations

/// A station on the list, as the service last said.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Station {
    pub sid: String,
    pub callsign: String,
    pub grid: String,
    pub version: String,
    pub rx_only: bool,
    pub connect_time: String,
    pub last_update: String,
    pub freq_hz: u64,
    /// The sideband it says it's on (FreeDV 3: USB, LSB; "" not said).
    pub sideband: String,
    pub mode: String,
    pub transmitting: bool,
    pub last_tx: String,
    pub message: String,
    /// The last station it heard: its callsign, the SNR and the mode.
    pub rx_callsign: String,
    pub rx_snr: Option<f64>,
    pub rx_mode: String,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// An event into the list (`bulk_update` is a list of them). True if it changed.
pub fn apply(list: &mut BTreeMap<String, Station>, name: &str, a: &Value) -> bool {
    if name == "bulk_update" {
        let mut changed = false;
        for e in a.as_array().into_iter().flatten() {
            if let (Some(n), Some(args)) = (e.get(0).and_then(Value::as_str), e.get(1)) {
                changed |= apply(list, n, args);
            }
        }
        return changed;
    }
    let Some(sid) = s(a, "sid") else { return false };
    match name {
        "new_connection" => {
            let st = Station {
                sid: sid.clone(),
                callsign: s(a, "callsign").unwrap_or_default(),
                grid: s(a, "grid_square").unwrap_or_default(),
                version: s(a, "version").unwrap_or_default(),
                rx_only: a.get("rx_only").and_then(Value::as_bool).unwrap_or(false),
                connect_time: s(a, "connect_time").unwrap_or_default(),
                last_update: s(a, "last_update").unwrap_or_default(),
                ..Default::default()
            };
            list.insert(sid, st);
            true
        }
        "remove_connection" => list.remove(&sid).is_some(),
        "freq_change" | "tx_report" | "rx_report" | "message_update" => {
            let Some(st) = list.get_mut(&sid) else { return false };
            if let Some(u) = s(a, "last_update") {
                st.last_update = u;
            }
            match name {
                "freq_change" => {
                    st.freq_hz = a
                        .get("freq")
                        .and_then(|f| f.as_u64().or_else(|| f.as_f64().map(|x| x.max(0.0) as u64)))
                        .unwrap_or(0);
                    // (from FreeDV 3: only where it's there, as FreeDV takes it; anything but the two, not known)
                    if let Some(sb) = a.get("sideband") {
                        st.sideband = sideband(sb.as_str().unwrap_or_default()).to_string();
                    }
                }
                "tx_report" => {
                    st.mode = s(a, "mode").unwrap_or_default();
                    st.transmitting = a.get("transmitting").and_then(Value::as_bool).unwrap_or(false);
                    st.last_tx = s(a, "last_tx").unwrap_or_default();
                }
                "rx_report" => {
                    st.rx_callsign = s(a, "callsign").unwrap_or_default();
                    st.rx_snr = a.get("snr").and_then(Value::as_f64);
                    st.rx_mode = s(a, "mode").unwrap_or_default();
                }
                _ => st.message = s(a, "message").unwrap_or_default(),
            }
            true
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The protocol, apart from the socket

/// What this station tells the service while it reports.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// On the list as on air.
    pub shown: bool,
    pub freq_hz: u64,
    pub transmitting: bool,
    pub message: String,
    /// The station's RADE (`mode`: RADEV1 or RADEV2; "" is RADEV1).
    pub mode: &'static str,
    /// The side it's on (`sideband`: USB, LSB, "" not known).
    pub sideband: &'static str,
}

/// One connection's state: frames in, frames out. A new one for each connection.
pub struct Proto {
    ident: Ident,
    want: Report,
    /// What the service has been told (None: nothing yet, or hidden).
    told: Option<Report>,
    hidden_told: bool,
    /// `connection_successful` has come.
    pub full: bool,
    pub stations: BTreeMap<String, Station>,
    /// The list changed since it was last taken.
    pub dirty: bool,
    pub ping_deadline: Duration,
}

impl Proto {
    pub fn new(ident: Ident, want: Report) -> Proto {
        Proto {
            ident,
            want,
            told: None,
            hidden_told: false,
            full: false,
            stations: BTreeMap::new(),
            dirty: true,
            ping_deadline: Duration::from_secs(60),
        }
    }

    pub fn reporting(&self) -> bool {
        self.ident.station.is_some()
    }

    /// A frame from the service: what to send back, and Err(why) if the connection is over.
    pub fn on_text(&mut self, text: &str) -> Result<Vec<String>, String> {
        match parse(text) {
            Frame::Open { ping_interval, ping_timeout } => {
                self.ping_deadline = Duration::from_millis(ping_interval + ping_timeout);
                Ok(vec![connect_frame(&self.ident)])
            }
            Frame::Ping => Ok(vec!["3".into()]),
            Frame::Close => Err("the service closed the connection".into()),
            Frame::Refused(m) => Err(format!("the service refused the connection ({m})")),
            Frame::Bad => Err("the service sent something that isn't Engine.IO".into()),
            Frame::Connected | Frame::Other => Ok(vec![]),
            Frame::Event(name, args) => {
                if name == "connection_successful" {
                    self.full = true;
                    self.told = None;
                    self.hidden_told = false;
                    return Ok(self.sync(true));
                }
                if apply(&mut self.stations, &name, &args) {
                    self.dirty = true;
                }
                Ok(vec![])
            }
        }
    }

    /// What to report now: only what changed (once connected, and reporting).
    pub fn set(&mut self, want: Report) -> Vec<String> {
        self.want = want;
        self.sync(false)
    }

    fn sync(&mut self, first: bool) -> Vec<String> {
        let mut out = vec![];
        if !self.full || !self.reporting() {
            return out;
        }
        let w = self.want.clone();
        if !w.shown {
            if !self.hidden_told {
                out.push(emit("hide_self", None));
                self.hidden_told = true;
            }
            self.told = None;
            return out;
        }
        // (shown again after hiding: show_self, then all three, as FreeDV)
        if self.hidden_told && !first {
            out.push(emit("show_self", None));
        }
        self.hidden_told = false;
        let t = self.told.clone();
        if t.as_ref().is_none_or(|t| t.freq_hz != w.freq_hz || t.sideband != w.sideband) {
            out.push(emit("freq_change", Some(json!({ "freq": w.freq_hz, "sideband": w.sideband }))));
        }
        if t.as_ref().is_none_or(|t| t.transmitting != w.transmitting || mode(t.mode) != mode(w.mode)) {
            out.push(emit("tx_report", Some(json!({ "mode": mode(w.mode), "transmitting": w.transmitting }))));
        }
        if t.as_ref().is_none_or(|t| t.message != w.message) {
            out.push(emit("message_update", Some(json!({ "message": w.message }))));
        }
        self.told = Some(w);
        out
    }

    /// A station heard (callsign "" while in sync with none read) by the page's decoder of `mode`.
    pub fn heard(&self, callsign: &str, snr: f32, mode: &str) -> Option<String> {
        (self.full && self.reporting()).then(|| {
            emit(
                "rx_report",
                Some(json!({ "callsign": callsign, "mode": self::mode(mode), "snr": snr.round() as i32 })),
            )
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The connection

/// What the pages are shown.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub connected: bool,
    /// Reporting as this station (else only looking).
    pub reporting: bool,
    pub error: String,
    pub stations: Vec<Station>,
}

enum Cmd {
    Ident(Ident),
    Report(Report),
    Heard(String, f32, &'static str),
    Stop,
}

/// The connection's thread: connects (again after a failure, waiting longer each time up to a minute), passes
/// frames through `Proto`, publishes the list.
fn run(
    url: String,
    mut ident: Ident,
    mut want: Report,
    cmds: std::sync::mpsc::Receiver<Cmd>,
    out: tokio::sync::watch::Sender<Arc<Snapshot>>,
) {
    use tungstenite::Message;
    use tungstenite::stream::MaybeTlsStream;
    let mut wait = Duration::from_secs(5);
    loop {
        let mut req = match tungstenite::client::IntoClientRequest::into_client_request(url.as_str()) {
            Ok(r) => r,
            Err(e) => {
                out.send_replace(Arc::new(Snapshot {
                    error: format!("FreeDV Reporter's address isn't usable ({e})"),
                    ..Default::default()
                }));
                return;
            }
        };
        if let Ok(v) = format!("hl2trx/{}", env!("CARGO_PKG_VERSION")).parse() {
            req.headers_mut().insert("User-Agent", v);
        }
        let conn = tungstenite::connect(req);
        let mut ws = match conn {
            Ok((ws, _)) => ws,
            Err(e) => {
                out.send_replace(Arc::new(Snapshot {
                    error: format!("can't reach FreeDV Reporter ({e})"),
                    ..Default::default()
                }));
                if wait_for(&cmds, &mut ident, &mut want, wait) {
                    return;
                }
                wait = (wait * 2).min(Duration::from_secs(60));
                continue;
            }
        };
        let t = Some(Duration::from_millis(200));
        match ws.get_mut() {
            MaybeTlsStream::Plain(s) => drop(s.set_read_timeout(t)),
            MaybeTlsStream::Rustls(s) => drop(s.sock.set_read_timeout(t)),
            _ => {}
        }
        let mut p = Proto::new(ident.clone(), want.clone());
        let mut last_ping = Instant::now();
        let mut published = Instant::now() - PUBLISH_EVERY;
        let mut was_full = false;
        let why: String = 'conn: loop {
            // the pages' wishes
            loop {
                match cmds.try_recv() {
                    Ok(Cmd::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        let _ = ws.close(None);
                        return;
                    }
                    Ok(Cmd::Ident(i)) if i != ident => {
                        ident = i;
                        let _ = ws.close(None);
                        // (as this station, or only looking, from the start)
                        break 'conn String::new();
                    }
                    Ok(Cmd::Ident(_)) => {}
                    Ok(Cmd::Report(r)) => {
                        want = r.clone();
                        for f in p.set(r) {
                            let _ = ws.send(Message::text(f));
                        }
                    }
                    Ok(Cmd::Heard(c, snr, m)) => {
                        if let Some(f) = p.heard(&c, snr, m) {
                            let _ = ws.send(Message::text(f));
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                }
            }
            match ws.read() {
                Ok(Message::Text(t)) => {
                    if t.starts_with('2') {
                        last_ping = Instant::now();
                    }
                    match p.on_text(&t) {
                        Ok(fs) => {
                            for f in fs {
                                let _ = ws.send(Message::text(f));
                            }
                        }
                        Err(e) => break e,
                    }
                }
                Ok(Message::Close(_)) => break "the service closed the connection".into(),
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) => break format!("FreeDV Reporter's connection failed ({e})"),
            }
            if last_ping.elapsed() > p.ping_deadline {
                break "FreeDV Reporter stopped answering".into();
            }
            if p.full && (!was_full || (p.dirty && published.elapsed() >= PUBLISH_EVERY)) {
                was_full = true;
                p.dirty = false;
                published = Instant::now();
                out.send_replace(Arc::new(Snapshot {
                    connected: true,
                    reporting: p.reporting(),
                    error: String::new(),
                    stations: p.stations.values().cloned().collect(),
                }));
            }
        };
        if why.is_empty() {
            wait = Duration::from_secs(5);
            continue;
        }
        tracing::info!("freedv reporter: {why}");
        out.send_replace(Arc::new(Snapshot { error: why, ..Default::default() }));
        if was_full {
            wait = Duration::from_secs(5);
        }
        if wait_for(&cmds, &mut ident, &mut want, wait) {
            return;
        }
        wait = (wait * 2).min(Duration::from_secs(60));
    }
}

/// Waits before connecting again, keeping up with the pages' wishes; true if told to stop.
fn wait_for(cmds: &std::sync::mpsc::Receiver<Cmd>, ident: &mut Ident, want: &mut Report, d: Duration) -> bool {
    let end = Instant::now() + d;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        match cmds.recv_timeout(left) {
            Ok(Cmd::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return true,
            Ok(Cmd::Ident(i)) => *ident = i,
            Ok(Cmd::Report(r)) => *want = r,
            Ok(Cmd::Heard(..)) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return false,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The sessions' connections

/// One page's part: what it would report, and whether it may report as the station (signed in).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageWant {
    pub full: bool,
    pub report: Report,
    /// When it last changed what it reports (the latest shown page's frequency and message are the station's).
    pub at: Option<Instant>,
}

/// The station's report from its pages: shown if any page shows it, as the latest of those says.
pub fn combine(pages: &HashMap<u64, PageWant>) -> Report {
    pages.values().filter(|p| p.report.shown).max_by_key(|p| p.at).map(|p| p.report.clone()).unwrap_or_default()
}

/// Rate limits for what the pages hear, per session: a callsign once in SAME_RX, an empty one once in SYNC_EVERY.
#[derive(Default)]
pub struct HeardLimit {
    last: HashMap<String, Instant>,
}

impl HeardLimit {
    pub fn pass(&mut self, call: &str, now: Instant) -> bool {
        let every = if call.is_empty() { SYNC_EVERY } else { SAME_RX };
        self.last.retain(|_, t| now.duration_since(*t) < SAME_RX.max(SYNC_EVERY));
        match self.last.get(call) {
            Some(t) if now.duration_since(*t) < every => false,
            _ => {
                self.last.insert(call.to_string(), now);
                true
            }
        }
    }
}

struct Conn {
    cmds: std::sync::mpsc::Sender<Cmd>,
    out: tokio::sync::watch::Receiver<Arc<Snapshot>>,
    pages: HashMap<u64, PageWant>,
    ident: Ident,
    heard: HeardLimit,
    /// When its last page went (it closes LINGER after).
    empty_since: Option<Instant>,
}

/// Every session's connection.
#[derive(Default)]
pub struct Hub {
    conns: parking_lot::Mutex<HashMap<String, Conn>>,
    next_page: std::sync::atomic::AtomicU64,
}

/// A page's place on its session's connection: dropped, the page has gone.
pub struct Page {
    hub: Arc<Hub>,
    session: String,
    id: u64,
}

impl Hub {
    /// A page of `session` joins (its connection made if it has none): `ident` the station as the session has it
    /// now. The list, as it changes.
    pub fn join(
        self: &Arc<Hub>,
        session: &str,
        ident: Ident,
        full: bool,
    ) -> (Page, tokio::sync::watch::Receiver<Arc<Snapshot>>) {
        let id = self.next_page.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut conns = self.conns.lock();
        let c = conns.entry(session.to_string()).or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            let (otx, orx) = tokio::sync::watch::channel(Arc::new(Snapshot::default()));
            // (as the station only for a signed-in page, from the first frame)
            let first = Ident { station: ident.station.clone().filter(|_| full), ..ident.clone() };
            let (i, url) = (first.clone(), URL.to_string());
            std::thread::Builder::new()
                .name("freedv-reporter".into())
                .spawn(move || run(url, i, Report::default(), rx, otx))
                .expect("thread");
            Conn {
                cmds: tx,
                out: orx,
                pages: HashMap::new(),
                ident: first,
                heard: HeardLimit::default(),
                empty_since: None,
            }
        });
        c.pages.insert(id, PageWant { full, ..Default::default() });
        c.empty_since = None;
        let out = c.out.clone();
        drop(conns);
        self.ident(session, ident);
        (Page { hub: self.clone(), session: session.to_string(), id }, out)
    }

    /// The station as the session has it now (`station`: reporting allowed by its settings and complete): it
    /// reports only while a signed-in page is among its pages.
    fn ident(&self, session: &str, mut ident: Ident) {
        let mut conns = self.conns.lock();
        let Some(c) = conns.get_mut(session) else { return };
        if !c.pages.values().any(|p| p.full) {
            ident.station = None;
        }
        if ident != c.ident {
            c.ident = ident.clone();
            let _ = c.cmds.send(Cmd::Ident(ident));
        }
    }

    /// Connections whose last page went LINGER ago: closed.
    pub fn sweep(&self) {
        let mut conns = self.conns.lock();
        conns.retain(|_, c| {
            let keep = c.empty_since.is_none_or(|t| t.elapsed() < LINGER);
            if !keep {
                let _ = c.cmds.send(Cmd::Stop);
            }
            keep
        });
    }
}

impl Page {
    /// What this page would report, and the station as the session has it now.
    pub fn set(&self, ident: Ident, report: Report) {
        {
            let mut conns = self.hub.conns.lock();
            let Some(c) = conns.get_mut(&self.session) else { return };
            let Some(p) = c.pages.get_mut(&self.id) else { return };
            if p.report != report {
                p.report = report;
                p.at = Some(Instant::now());
            }
            let r = combine(&c.pages);
            let _ = c.cmds.send(Cmd::Report(r));
        }
        self.hub.ident(&self.session, ident);
    }

    /// A station this page's decoder of `mode` heard (once per session, however many pages heard it).
    pub fn heard(&self, callsign: &str, snr: f32, mode: &str) {
        let mut conns = self.hub.conns.lock();
        let Some(c) = conns.get_mut(&self.session) else { return };
        if c.heard.pass(callsign, Instant::now()) {
            let _ = c.cmds.send(Cmd::Heard(callsign.to_string(), snr, self::mode(mode)));
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let mut conns = self.hub.conns.lock();
        let Some(c) = conns.get_mut(&self.session) else { return };
        c.pages.remove(&self.id);
        let _ = c.cmds.send(Cmd::Report(combine(&c.pages)));
        if c.pages.is_empty() {
            c.empty_since = Some(Instant::now());
            let hub = self.hub.clone();
            std::thread::spawn(move || {
                std::thread::sleep(LINGER + Duration::from_millis(100));
                hub.sweep();
            });
        } else if !c.pages.values().any(|p| p.full) && c.ident.station.is_some() {
            // (the signed-in page gone: only looking now)
            c.ident.station = None;
            let _ = c.cmds.send(Cmd::Ident(c.ident.clone()));
        }
    }
}

/// The session's switch (`hl2trx.reporting`'s `freedv`): on unless false.
pub fn on(json: Option<&str>) -> bool {
    let v: Value = json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    v.get("freedv").and_then(Value::as_bool).unwrap_or(true)
}

/// A callsign the service takes: FreeDV's own check (letters and digits, a digit among them, 3 to 10, an optional
/// /suffix or prefix).
pub fn valid_call(c: &str) -> bool {
    let parts: Vec<&str> = c.split('/').collect();
    parts.len() <= 3
        && parts.iter().all(|p| !p.is_empty() && p.chars().all(|ch| ch.is_ascii_alphanumeric()))
        && parts.iter().any(|p| {
            (3..=10).contains(&p.len())
                && p.chars().any(|ch| ch.is_ascii_digit())
                && p.chars().any(|ch| ch.is_ascii_alphabetic())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident(report: bool) -> Ident {
        Ident {
            station: report.then(|| ("N0CALL".into(), "JJ00aa".into())),
            version: "hl2trx 1.0".into(),
            rx_only: true,
        }
    }

    /// The frames, as the service sends them (its open, a ping, Socket.IO's connect, an event, a refusal).
    #[test]
    fn frames_parse() {
        assert_eq!(
            parse(
                r#"0{"sid":"x","upgrades":["websocket"],"pingTimeout":5000,"pingInterval":5000,"maxPayload":1000000}"#
            ),
            Frame::Open { ping_interval: 5000, ping_timeout: 5000 }
        );
        assert_eq!(parse("2"), Frame::Ping);
        assert_eq!(parse("1"), Frame::Close);
        assert_eq!(parse(r#"40{"sid":"abc"}"#), Frame::Connected);
        assert_eq!(
            parse(r#"42["freq_change",{"sid":"a","freq":7177000}]"#),
            Frame::Event("freq_change".into(), json!({"sid": "a", "freq": 7177000}))
        );
        assert_eq!(parse(r#"42["connection_successful"]"#), Frame::Event("connection_successful".into(), Value::Null));
        assert_eq!(parse(r#"44{"message":"bad auth"}"#), Frame::Refused("bad auth".into()));
        assert_eq!(parse("6"), Frame::Other);
        assert_eq!(parse("hello"), Frame::Bad);
        assert_eq!(emit("hide_self", None), r#"42["hide_self"]"#);
        assert_eq!(emit("freq_change", Some(json!({"freq": 14236000}))), r#"42["freq_change",{"freq":14236000}]"#);
    }

    /// The connect's auth: FreeDV's fields for a reporting station; only the role and the protocol to look.
    #[test]
    fn auth_as_freedv_sends_it() {
        let v: Value = serde_json::from_str(&connect_frame(&ident(true))[2..]).unwrap();
        assert_eq!(
            v,
            json!({"role": "report", "callsign": "N0CALL", "grid_square": "JJ00aa", "version": "hl2trx 1.0", "rx_only": true, "os": os(), "protocol_version": 2})
        );
        assert!(connect_frame(&ident(true)).starts_with("40{"));
        let v: Value = serde_json::from_str(&connect_frame(&ident(false))[2..]).unwrap();
        assert_eq!(v, json!({"role": "view", "protocol_version": 2}));
    }

    /// The list from the service's events: a station comes, moves, transmits, hears, says, goes; all of it in a
    /// bulk update too.
    #[test]
    fn the_list_follows_the_events() {
        let mut l = BTreeMap::new();
        let evs = [
            (
                "new_connection",
                json!({"sid": "a", "last_update": "t0", "callsign": "DL6YJB", "grid_square": "JO31QP", "version": "FreeDV 2.4.1", "rx_only": false, "connect_time": "t0"}),
            ),
            (
                "freq_change",
                json!({"sid": "a", "last_update": "t1", "callsign": "DL6YJB", "grid_square": "JO31QP", "freq": 7177000}),
            ),
            (
                "tx_report",
                json!({"sid": "a", "last_update": "t2", "callsign": "DL6YJB", "grid_square": "JO31QP", "last_tx": "t2", "mode": "RADEV1", "transmitting": true}),
            ),
            (
                "rx_report",
                json!({"sid": "a", "last_update": "t3", "receiver_callsign": "DL6YJB", "receiver_grid_square": "JO31QP", "callsign": "F5NPK", "snr": 4, "mode": "RADEV1"}),
            ),
            ("message_update", json!({"sid": "a", "last_update": "t4", "message": "CQ"})),
            // (for a station not on the list: nothing)
            ("freq_change", json!({"sid": "zz", "freq": 1})),
        ];
        let mut changed = vec![];
        for (n, a) in &evs {
            changed.push(apply(&mut l, n, a));
        }
        assert_eq!(changed, [true, true, true, true, true, false]);
        let a = &l["a"];
        assert_eq!(
            a,
            &Station {
                sid: "a".into(),
                callsign: "DL6YJB".into(),
                grid: "JO31QP".into(),
                version: "FreeDV 2.4.1".into(),
                rx_only: false,
                connect_time: "t0".into(),
                last_update: "t4".into(),
                freq_hz: 7_177_000,
                sideband: String::new(),
                mode: "RADEV1".into(),
                transmitting: true,
                last_tx: "t2".into(),
                message: "CQ".into(),
                rx_callsign: "F5NPK".into(),
                rx_snr: Some(4.0),
                rx_mode: "RADEV1".into(),
            }
        );
        // FreeDV 3's sideband with the frequency; one without it (an older FreeDV's) leaves it as it was
        apply(&mut l, "freq_change", &json!({"sid": "a", "freq": 7174000, "sideband": "USB"}));
        assert_eq!((l["a"].freq_hz, l["a"].sideband.as_str()), (7_174_000, "USB"));
        apply(&mut l, "freq_change", &json!({"sid": "a", "freq": 7175000}));
        assert_eq!(l["a"].sideband, "USB");
        apply(&mut l, "freq_change", &json!({"sid": "a", "freq": 7175000, "sideband": ""}));
        assert_eq!(l["a"].sideband, "");
        // (last_tx null: never transmitted)
        apply(&mut l, "tx_report", &json!({"sid": "a", "last_tx": null, "mode": "RADEV1", "transmitting": false}));
        assert_eq!((l["a"].last_tx.as_str(), l["a"].transmitting), ("", false));
        assert!(apply(&mut l, "remove_connection", &json!({"sid": "a"})));
        assert!(l.is_empty());
        let bulk = json!(evs.iter().map(|(n, a)| json!([n, a])).collect::<Vec<_>>());
        assert!(apply(&mut l, "bulk_update", &bulk));
        assert_eq!(l["a"].rx_callsign, "F5NPK");
    }

    /// A reporting station's conversation, as FreeDV holds it: the auth on open, pong to each ping, its three
    /// reports once connected, then only what changes; hidden: hide_self once; shown again: show_self and all three.
    #[test]
    fn reports_as_freedv_does() {
        let mut p = Proto::new(
            ident(true),
            Report {
                shown: true,
                freq_hz: 7_177_000,
                transmitting: false,
                message: String::new(),
                mode: "",
                sideband: "LSB",
            },
        );
        assert_eq!(
            p.on_text(r#"0{"pingInterval":5000,"pingTimeout":5000}"#).unwrap(),
            vec![connect_frame(&ident(true))]
        );
        assert_eq!(p.ping_deadline, Duration::from_secs(10));
        assert_eq!(p.on_text("2").unwrap(), vec!["3".to_string()]);
        assert!(p.on_text("40").unwrap().is_empty());
        // (before connection_successful: nothing reported)
        assert!(p.set(Report { shown: true, freq_hz: 7_177_000, sideband: "LSB", ..Default::default() }).is_empty());
        assert!(p.heard("F5NPK", 4.4, "").is_none());
        assert_eq!(
            p.on_text(r#"42["connection_successful"]"#).unwrap(),
            vec![
                r#"42["freq_change",{"freq":7177000,"sideband":"LSB"}]"#,
                r#"42["tx_report",{"mode":"RADEV1","transmitting":false}]"#,
                r#"42["message_update",{"message":""}]"#
            ]
        );
        assert_eq!(
            p.heard("F5NPK", 4.4, "").unwrap(),
            r#"42["rx_report",{"callsign":"F5NPK","mode":"RADEV1","snr":4}]"#
        );
        assert_eq!(p.heard("", -1.6, "").unwrap(), r#"42["rx_report",{"callsign":"","mode":"RADEV1","snr":-2}]"#);
        // only what changed
        assert!(p.set(Report { shown: true, freq_hz: 7_177_000, sideband: "LSB", ..Default::default() }).is_empty());
        assert_eq!(
            p.set(Report { shown: true, freq_hz: 7_177_020, sideband: "LSB", ..Default::default() }),
            vec![r#"42["freq_change",{"freq":7177020,"sideband":"LSB"}]"#]
        );
        // (the sideband alone changed: freq_change, the frequency with it)
        assert_eq!(
            p.set(Report { shown: true, freq_hz: 7_177_020, sideband: "USB", ..Default::default() }),
            vec![r#"42["freq_change",{"freq":7177020,"sideband":"USB"}]"#]
        );
        assert_eq!(
            p.set(Report {
                shown: true,
                freq_hz: 7_177_020,
                sideband: "USB",
                transmitting: true,
                ..Default::default()
            }),
            vec![r#"42["tx_report",{"mode":"RADEV1","transmitting":true}]"#]
        );
        // hidden; hidden again (nothing); shown again
        assert_eq!(p.set(Report { shown: false, ..Default::default() }), vec![r#"42["hide_self"]"#]);
        assert!(p.set(Report { shown: false, freq_hz: 1, ..Default::default() }).is_empty());
        assert_eq!(
            p.set(Report {
                shown: true,
                freq_hz: 14_236_000,
                message: "hl2trx".into(),
                sideband: "USB",
                ..Default::default()
            }),
            vec![
                r#"42["show_self"]"#,
                r#"42["freq_change",{"freq":14236000,"sideband":"USB"}]"#,
                r#"42["tx_report",{"mode":"RADEV1","transmitting":false}]"#,
                r#"42["message_update",{"message":"hl2trx"}]"#
            ]
        );
        // V2: a change of mode alone is a tx_report; what a V2 decoder heard is RADEV2's; nothing but the two names
        let v2 = |transmitting| Report {
            shown: true,
            freq_hz: 14_236_000,
            message: "hl2trx".into(),
            transmitting,
            mode: "RADEV2",
            sideband: "USB",
        };
        assert_eq!(p.set(v2(false)), vec![r#"42["tx_report",{"mode":"RADEV2","transmitting":false}]"#]);
        assert!(p.set(v2(false)).is_empty());
        assert_eq!(p.set(v2(true)), vec![r#"42["tx_report",{"mode":"RADEV2","transmitting":true}]"#]);
        assert_eq!(
            p.heard("F5NPK", 4.4, "radev2").unwrap(),
            r#"42["rx_report",{"callsign":"F5NPK","mode":"RADEV2","snr":4}]"#
        );
        assert_eq!(
            p.heard("F5NPK", 4.4, "RADEV9").unwrap(),
            r#"42["rx_report",{"callsign":"F5NPK","mode":"RADEV1","snr":4}]"#
        );
        assert_eq!((mode(" RADEV2 "), mode(""), mode("FREEDV")), (MODE_V2, MODE, MODE));
        assert_eq!((sideband("usb"), sideband(" LSB"), sideband(""), sideband("DIGU")), ("USB", "LSB", "", ""));
        // the list, and the end
        p.on_text(r#"42["new_connection",{"sid":"a","callsign":"DL6YJB"}]"#).unwrap();
        assert!(p.dirty && p.stations.contains_key("a"));
        assert!(p.on_text("1").is_err());
        assert!(p.on_text(r#"44{"message":"no"}"#).is_err());
    }

    /// Hidden from the start: hide_self once connected, nothing else. Only looking: nothing ever, the list still.
    #[test]
    fn hidden_and_looking() {
        let mut p = Proto::new(ident(true), Report::default());
        assert_eq!(p.on_text(r#"42["connection_successful"]"#).unwrap(), vec![r#"42["hide_self"]"#]);
        let mut v = Proto::new(ident(false), Report { shown: true, freq_hz: 1, ..Default::default() });
        assert!(v.on_text(r#"42["connection_successful"]"#).unwrap().is_empty());
        assert!(v.set(Report { shown: true, freq_hz: 2, ..Default::default() }).is_empty());
        assert!(v.heard("F5NPK", 1.0, "").is_none());
        v.on_text(r#"42["new_connection",{"sid":"a","callsign":"DL6YJB"}]"#).unwrap();
        assert_eq!(v.stations.len(), 1);
    }

    /// The station's report from its pages: any page showing it, the latest of those; none: hidden.
    #[test]
    fn pages_combine() {
        let t = Instant::now();
        let mut pages = HashMap::new();
        assert!(!combine(&pages).shown);
        pages.insert(
            1,
            PageWant {
                full: true,
                report: Report { shown: true, freq_hz: 7_177_000, ..Default::default() },
                at: Some(t),
            },
        );
        pages.insert(
            2,
            PageWant {
                full: false,
                report: Report { shown: false, freq_hz: 3_643_000, ..Default::default() },
                at: Some(t + Duration::from_secs(5)),
            },
        );
        assert_eq!(combine(&pages).freq_hz, 7_177_000);
        pages.insert(
            3,
            PageWant {
                full: false,
                report: Report { shown: true, freq_hz: 14_236_000, ..Default::default() },
                at: Some(t + Duration::from_secs(2)),
            },
        );
        assert_eq!(combine(&pages).freq_hz, 14_236_000);
    }

    /// What the pages hear: a callsign once in five seconds per session, the empty one once a second.
    #[test]
    fn heard_is_limited() {
        let mut h = HeardLimit::default();
        let t = Instant::now();
        assert!(h.pass("F5NPK", t));
        assert!(!h.pass("F5NPK", t + Duration::from_secs(1)));
        assert!(h.pass("DL6YJB", t + Duration::from_secs(1)));
        assert!(h.pass("F5NPK", t + Duration::from_secs(6)));
        assert!(h.pass("", t));
        assert!(!h.pass("", t + Duration::from_millis(500)));
        assert!(h.pass("", t + Duration::from_millis(1000)));
    }

    /// The service itself, only looking (nothing reported): the list comes (`cargo test -- --ignored live`).
    #[test]
    #[ignore]
    fn live_view() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (otx, mut orx) = tokio::sync::watch::channel(Arc::new(Snapshot::default()));
        let t = std::thread::spawn(move || run(URL.into(), ident(false), Report::default(), rx, otx));
        let end = Instant::now() + Duration::from_secs(20);
        let mut snap = Arc::new(Snapshot::default());
        while Instant::now() < end && snap.stations.is_empty() {
            std::thread::sleep(Duration::from_millis(250));
            if orx.has_changed().unwrap_or(false) {
                snap = orx.borrow_and_update().clone();
            }
        }
        tx.send(Cmd::Stop).unwrap();
        t.join().unwrap();
        let rade = snap.stations.iter().filter(|s| s.mode.starts_with("RADE")).count();
        let on = snap.stations.iter().filter(|s| s.freq_hz > 0).count();
        eprintln!(
            "connected {} reporting {} error '{}': {} stations, {rade} in RADE, {on} with a frequency",
            snap.connected,
            snap.reporting,
            snap.error,
            snap.stations.len()
        );
        assert!(snap.connected && !snap.reporting && snap.stations.len() > 5);
    }

    #[test]
    fn the_switch_and_callsigns() {
        assert!(on(None) && on(Some("{}")) && on(Some(r#"{"psk":false}"#)) && on(Some("nonsense")));
        assert!(!on(Some(r#"{"psk":true,"freedv":false}"#)));
        for c in ["M9PSY", "K6AQ", "VK3TPM", "M9PSY/P", "EA8/DL6YJB", "2E0ABC"] {
            assert!(valid_call(c), "{c}");
        }
        for c in ["", "ABC", "123", "M9 PSY", "N0CALL!", "//", "A/B/C/D"] {
            assert!(!valid_call(c), "{c}");
        }
    }
}
