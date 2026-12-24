//! Spots for the panadapter from sources a browser can't reach itself: a DX cluster and the Reverse Beacon Network
//! (telnet, followed while a page asks, one connection shared by the pages asking for the same; signed-in pages send
//! them commands and post spots) and PSKReporter (its query API has no cross-origin access: fetched here, at most every five
//! minutes a band, as it asks). The activators' lists are `feeds.rs`'s.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use wire::pb;
use wire::pb::server_message::Msg as S;

use crate::App;

// ---------------------------------------------------------------------------------------------------------------
// The DX cluster, and the Reverse Beacon Network (a cluster of its skimmers' spots, followed the same way).

/// The sources followed by telnet: a DX cluster, and RBN.
pub const SOURCES: [&str; 2] = ["cluster", "rbn"];

/// A cluster's spot line, "DX de SPOTTER:  14025.0  CALL  comment  1234Z", as `source`'s.
pub fn parse_dx(line: &str, now_ms: i64, source: &str) -> Option<pb::Spot> {
    let rest = line.trim_start().strip_prefix("DX de ")?;
    let (spotter, rest) = rest.split_once(':')?;
    let mut words = rest.split_whitespace();
    let khz: f64 = words.next()?.parse().ok()?;
    let call = words.next()?.to_ascii_uppercase();
    if !(1.0..=500_000_000.0).contains(&khz) || !valid_call(&call) {
        return None;
    }
    let tail: Vec<&str> = words.collect();
    // (the time, HHMMZ, ends the line; a locator may follow it)
    let (comment, _) =
        match tail.iter().rposition(|w| w.len() == 5 && w.ends_with('Z') && w[..4].bytes().all(|b| b.is_ascii_digit()))
        {
            Some(i) => (tail[..i].join(" "), Some(tail[i])),
            None => (tail.join(" "), None),
        };
    Some(pb::Spot {
        source: source.into(),
        call,
        hz: (khz * 1000.0).round() as u64,
        mode: mode_in(&comment).unwrap_or_default().into(),
        comment,
        spotter: spotter.trim().trim_end_matches("-#").to_ascii_uppercase(),
        time_ms: now_ms,
        argb: 0,
        remove: false,
    })
}

/// A mode a spot's comment names.
fn mode_in(comment: &str) -> Option<&'static str> {
    const MODES: [&str; 18] = [
        "CW", "SSB", "USB", "LSB", "AM", "FM", "FT8", "FT4", "FT2", "FST4", "FST4W", "JTTY", "RTTY", "PSK31", "PSK",
        "JS8", "SSTV", "OLIVIA",
    ];
    comment
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|w| MODES.iter().find(|m| w.eq_ignore_ascii_case(m)).copied())
}

fn valid_call(c: &str) -> bool {
    (3..=15).contains(&c.len())
        && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/')
        && c.bytes().any(|b| b.is_ascii_digit())
}

/// A cluster asking for the call to log in with: "login:", "Please enter your call:", "callsign:".
pub fn is_login_prompt(line: &str) -> bool {
    let l = line.trim().to_ascii_lowercase();
    l.ends_with("login:")
        || l.ends_with("call:")
        || l.ends_with("callsign:")
        || l.contains("enter your call")
        || l.contains("your call")
}

/// A line as shown and sent on: control characters (but tabs) left out, trimmed.
fn clean_line(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .chars()
        .filter(|&c| c == '\t' || !(c < ' ' || ('\u{7f}'..='\u{9f}').contains(&c)))
        .collect::<String>()
        .trim()
        .to_string()
}

/// A command for a cluster, checked: printable ASCII, one line, at most 240 characters.
pub fn check_command(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty() && t.len() <= 240 && t.bytes().all(|b| (0x20..0x7f).contains(&b))).then(|| t.to_string())
}

/// A cluster's settings, checked: its source, host, port, login, and the startup commands (the valid ones, at most 20).
pub fn check(c: &pb::ClusterConfig) -> Result<Key, &'static str> {
    let source = if c.source.is_empty() { "cluster" } else { c.source.as_str() };
    if !SOURCES.contains(&source) {
        return Err("no such spot source");
    }
    let host = c.host.trim();
    if host.is_empty()
        || host.len() > 253
        || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':')
    {
        return Err("the cluster's host name isn't one");
    }
    let port = u16::try_from(c.port).ok().filter(|&p| p > 0).ok_or("the cluster's port isn't one")?;
    let call = c.call.trim().to_ascii_uppercase();
    if !valid_call(&call) {
        return Err("the cluster needs your callsign to log in (set it under Station)");
    }
    Ok(Key { source: source.into(), host: host.into(), port, call })
}

/// Startup commands as sent: the valid ones, at most 20.
pub fn startup_of(c: &pb::ClusterConfig) -> Vec<String> {
    c.startup.iter().filter_map(|l| check_command(l)).take(20).collect()
}

fn status(source: &str, state: &str, text: impl Into<String>) -> S {
    S::ClusterStatus(pb::ClusterStatus { state: state.into(), text: text.into(), source: source.into() })
}

fn console(source: &str, text: impl Into<String>) -> S {
    S::ClusterLine(pb::ClusterLine { source: source.into(), text: text.into() })
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// A cluster connection's source, host, port and login.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub source: String,
    pub host: String,
    pub port: u16,
    pub call: String,
}

/// The clusters followed now: one connection for each source, host, port and call, its spots to every page that
/// asks. (A cluster closes a call's earlier login when it logs in again: a connection a page would have them closing
/// each other's for ever.)
#[derive(Default)]
pub struct Clusters {
    live: Mutex<HashMap<Key, Shared>>,
    next: AtomicU64,
}

struct Shared {
    /// Which connection this is (a later one to the same cluster has another).
    run: u64,
    /// Its state as last said, for a page that comes later.
    state: S,
    pages: HashMap<u64, mpsc::UnboundedSender<S>>,
    /// The commands sent after each login: the last page to join's.
    startup: Vec<String>,
    /// Commands for it, from its pages.
    commands: mpsc::UnboundedSender<String>,
    task: tokio::task::JoinHandle<()>,
}

/// A page's part in a cluster's connection: gone, its spots stop, and the last one's ends the connection.
pub struct Following {
    hub: Arc<Clusters>,
    key: Key,
    id: u64,
}

impl Clusters {
    /// The cluster's spots, lines and state to `out`, from the connection there is or a new one; `startup` its
    /// commands after each login from now.
    pub fn join(self: &Arc<Self>, key: Key, startup: Vec<String>, out: mpsc::UnboundedSender<S>) -> Following {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut live = self.live.lock().unwrap();
        let shared = live.entry(key.clone()).or_insert_with(|| {
            let (commands, rx) = mpsc::unbounded_channel();
            let feed = Feed { hub: self.clone(), key: key.clone(), run: id };
            Shared {
                run: id,
                state: status(&key.source, "connecting", format!("{}:{}", key.host, key.port)),
                pages: HashMap::new(),
                startup: Vec::new(),
                commands,
                task: tokio::spawn(cluster(feed, rx)),
            }
        });
        let _ = out.send(shared.state.clone());
        shared.pages.insert(id, out);
        shared.startup = startup;
        drop(live);
        Following { hub: self.clone(), key, id }
    }
}

impl Following {
    /// A line for the cluster (sent once it's logged in; before, it's said it can't be).
    pub fn command(&self, text: String) {
        if let Some(shared) = self.hub.live.lock().unwrap().get(&self.key) {
            let _ = shared.commands.send(text);
        }
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        let mut live = self.hub.live.lock().unwrap();
        let Some(shared) = live.get_mut(&self.key) else { return };
        shared.pages.remove(&self.id);
        if shared.pages.is_empty() {
            shared.task.abort();
            live.remove(&self.key);
        }
    }
}

/// Where a connection's spots and state go: every page following it.
struct Feed {
    hub: Arc<Clusters>,
    key: Key,
    run: u64,
}

impl Feed {
    fn send(&self, m: S) {
        let mut live = self.hub.live.lock().unwrap();
        // (its pages all gone, or another connection in its place: nobody's)
        let Some(shared) = live.get_mut(&self.key).filter(|x| x.run == self.run) else { return };
        for p in shared.pages.values() {
            let _ = p.send(m.clone());
        }
        if matches!(m, S::ClusterStatus(_)) {
            shared.state = m;
        }
    }

    fn status(&self, state: &str, text: impl Into<String>) {
        self.send(status(&self.key.source, state, text));
    }

    fn line(&self, text: impl Into<String>) {
        self.send(console(&self.key.source, text));
    }

    fn startup(&self) -> Vec<String> {
        self.hub
            .live
            .lock()
            .unwrap()
            .get(&self.key)
            .filter(|x| x.run == self.run)
            .map(|x| x.startup.clone())
            .unwrap_or_default()
    }
}

/// The wait before connecting again: 5 s, doubled each failure to a minute.
pub fn backoff(failures: u32) -> Duration {
    Duration::from_millis((5_000u64 << failures.min(4)).min(60_000))
}

/// Follow a cluster, again after a drop (5 s later, longer as it keeps failing, a minute at most), until no page asks
/// (the task is ended).
async fn cluster(out: Feed, mut commands: mpsc::UnboundedReceiver<String>) {
    let Key { host, port, call, .. } = out.key.clone();
    let mut failures = 0;
    loop {
        out.status("connecting", format!("{host}:{port}"));
        let mut reached = false;
        let why = match follow(&host, port, &call, &out, &mut commands, &mut reached).await {
            Ok(()) => "the cluster closed the connection".to_string(),
            Err(e) => e,
        };
        failures = if reached { 0 } else { failures + 1 };
        let wait = backoff(failures);
        tracing::info!("{} {host}:{port}: {why}", out.key.source);
        out.status("closed", format!("{why}; again in {} s", wait.as_secs()));
        tokio::time::sleep(wait).await;
        // (commands sent while it was down aren't kept for later)
        while commands.try_recv().is_ok() {}
    }
}

async fn follow(
    host: &str,
    port: u16,
    call: &str,
    out: &Feed,
    commands: &mut mpsc::UnboundedReceiver<String>,
    reached: &mut bool,
) -> Result<(), String> {
    let mut s = tokio::time::timeout(Duration::from_secs(15), tokio::net::TcpStream::connect((host, port)))
        .await
        .map_err(|_| "no answer".to_string())?
        .map_err(|e| e.to_string())?;
    *reached = true;
    let source = out.key.source.clone();
    let mut buf = vec![0u8; 4096];
    let mut line: Vec<u8> = Vec::new();
    let mut logged_in = false;
    let mut connected = false;
    // The call, then the startup commands (each said in the console).
    async fn log_in(s: &mut tokio::net::TcpStream, call: &str, out: &Feed) -> Result<(), String> {
        s.write_all(format!("{call}\r\n").as_bytes()).await.map_err(|e| e.to_string())?;
        for c in out.startup() {
            s.write_all(format!("{c}\r\n").as_bytes()).await.map_err(|e| e.to_string())?;
            out.line(format!("> {c}"));
        }
        out.status("connected", "");
        Ok(())
    }
    // (a cluster that never prompts: log in anyway after a moment)
    let prompt_wait = tokio::time::sleep(Duration::from_secs(3));
    tokio::pin!(prompt_wait);
    loop {
        tokio::select! {
            n = s.read(&mut buf) => {
                let n = n.map_err(|e| e.to_string())?;
                if n == 0 { return Ok(()); }
                let mut i = 0;
                while i < n {
                    let b = buf[i];
                    // Telnet's negotiation (IAC ...): refused by silence, skipped.
                    if b == 0xFF {
                        i += if buf.get(i + 1).is_some_and(|c| (0xFB..=0xFE).contains(c)) { 3 } else { 2 };
                        continue;
                    }
                    i += 1;
                    if b == b'\n' {
                        let l = clean_line(&line);
                        line.clear();
                        if l.is_empty() {
                            continue;
                        }
                        out.line(l.clone());
                        if !logged_in && is_login_prompt(&l) {
                            log_in(&mut s, call, out).await?;
                            logged_in = true;
                            connected = true;
                        } else if let Some(sp) = parse_dx(&l, now_ms(), &source) {
                            if !connected {
                                connected = true;
                                out.status("connected", "");
                            }
                            out.send(S::Spot(sp));
                        }
                    } else if line.len() < 512 {
                        line.push(b);
                    }
                }
                // A prompt (no newline): "login:", "Please enter your call:".
                if !logged_in && is_login_prompt(&clean_line(&line)) {
                    out.line(clean_line(&line));
                    line.clear();
                    log_in(&mut s, call, out).await?;
                    logged_in = true;
                    connected = true;
                }
            }
            _ = &mut prompt_wait, if !logged_in => {
                log_in(&mut s, call, out).await?;
                logged_in = true;
                connected = true;
            }
            Some(c) = commands.recv() => {
                if logged_in {
                    s.write_all(format!("{c}\r\n").as_bytes()).await.map_err(|e| e.to_string())?;
                    out.line(format!("> {c}"));
                } else {
                    out.line(format!("(not sent, not logged in yet: {c})"));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// PSKReporter: who was heard on a band in the last ten minutes, by anyone (the senders, each once).

/// The bands it is asked about, and their edges (Hz).
const BANDS: [(&str, u64, u64); 12] = [
    ("160m", 1_800_000, 2_000_000),
    ("80m", 3_500_000, 4_000_000),
    ("60m", 5_250_000, 5_450_000),
    ("40m", 7_000_000, 7_300_000),
    ("30m", 10_100_000, 10_150_000),
    ("20m", 14_000_000, 14_350_000),
    ("17m", 18_068_000, 18_168_000),
    ("15m", 21_000_000, 21_450_000),
    ("12m", 24_890_000, 24_990_000),
    ("10m", 28_000_000, 29_700_000),
    ("6m", 50_000_000, 54_000_000),
    ("2200m", 135_700, 137_800),
];
const EVERY: Duration = Duration::from_secs(300);
const MAX_SPOTS: usize = 400;

#[derive(Default)]
pub struct Psk {
    cache: tokio::sync::Mutex<HashMap<&'static str, (Instant, Arc<String>)>>,
}

pub async fn pskreporter(State(app): State<Arc<App>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let Some(&(band, lo, hi)) = BANDS.iter().find(|b| Some(b.0) == q.get("band").map(String::as_str)) else {
        return (StatusCode::BAD_REQUEST, "no such band").into_response();
    };
    let mut cache = app.psk.cache.lock().await;
    if let Some((at, body)) = cache.get(band)
        && at.elapsed() < EVERY
    {
        return json(body.as_str().to_owned());
    }
    let url = format!(
        "https://retrieve.pskreporter.info/query?flowStartSeconds=-600&rronly=1&noactive=1&nolocator=1&frange={lo}-{hi}"
    );
    let got = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut r = agent.get(&url).call().map_err(|e| e.to_string())?;
        r.body_mut().with_config().limit(8 << 20).read_to_string().map_err(|e| e.to_string())
    })
    .await;
    match got.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(xml) => {
            let body = Arc::new(serde_json::to_string(&reports(&xml)).unwrap_or_else(|_| "[]".into()));
            cache.insert(band, (Instant::now(), body.clone()));
            json(body.as_str().to_owned())
        }
        Err(e) => {
            tracing::info!("PSKReporter: {e}");
            // (asked again too soon, or down: the last answer, if any, rather than nothing)
            match cache.get(band) {
                Some((_, body)) => json(body.as_str().to_owned()),
                None => (StatusCode::BAD_GATEWAY, format!("PSKReporter: {e}")).into_response(),
            }
        }
    }
}

fn json(body: String) -> Response {
    ([(axum::http::header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// An attribute of an XML element (the reports are flat, one element each).
fn attr<'a>(el: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let i = el.find(&key)? + key.len();
    let j = el[i..].find('"')?;
    Some(&el[i..i + j])
}

/// The reports as spots: each sender once (heard last), by frequency, at most `MAX_SPOTS`.
pub fn reports(xml: &str) -> Vec<serde_json::Value> {
    let mut by: HashMap<String, (u64, String, i64, i32, String)> = HashMap::new();
    for el in xml.split("<receptionReport ").skip(1) {
        let el = el.split("/>").next().unwrap_or("");
        let el = format!(" {el}");
        let (Some(call), Some(hz)) =
            (attr(&el, "senderCallsign"), attr(&el, "frequency").and_then(|f| f.parse::<u64>().ok()))
        else {
            continue;
        };
        let call = call.to_ascii_uppercase();
        if !valid_call(&call) || hz == 0 {
            continue;
        }
        let t: i64 = attr(&el, "flowStartSeconds").and_then(|v| v.parse().ok()).unwrap_or(0);
        let snr: i32 = attr(&el, "sNR").and_then(|v| v.parse().ok()).unwrap_or(-99);
        let mode = attr(&el, "mode").unwrap_or("").to_string();
        let loc = attr(&el, "senderLocator").unwrap_or("").chars().take(6).collect::<String>();
        let e = by.entry(call).or_insert((hz, mode.clone(), t, snr, loc.clone()));
        if t > e.2 {
            *e = (hz, mode, t, snr.max(e.3), loc);
        } else {
            e.3 = e.3.max(snr);
        }
    }
    let mut v: Vec<_> = by.into_iter().collect();
    v.sort_by_key(|(_, (_, _, t, _, _))| std::cmp::Reverse(*t));
    v.truncate(MAX_SPOTS);
    v.sort_by_key(|(_, (hz, ..))| *hz);
    v.into_iter()
        .map(|(call, (hz, mode, t, snr, loc))| serde_json::json!({ "call": call, "hz": hz, "mode": mode, "timeMs": t * 1000, "snr": snr, "locator": loc }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_names_its_mode() {
        assert_eq!(mode_in("JTTY cq 1500 Hz"), Some("JTTY"));
        assert_eq!(mode_in("tnx jtty qso"), Some("JTTY"));
        assert_eq!(mode_in("RTTY contest"), Some("RTTY"));
        assert_eq!(mode_in("ft8 -10"), Some("FT8"));
        assert_eq!(mode_in("FST4-60 weak"), Some("FST4"));
        assert_eq!(mode_in("tnx qso 73"), None);
    }

    /// The next spot a page is sent (the console's lines and states before it passed over).
    async fn next_spot(rx: &mut mpsc::UnboundedReceiver<S>) -> S {
        loop {
            let m = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
            if matches!(m, S::Spot(_)) {
                return m;
            }
        }
    }

    #[test]
    fn cluster_lines() {
        let s = parse_dx("DX de SP5XYZ:     14025.0  dl1abc       CW 599 tnx QSO                1234Z", 7, "cluster")
            .unwrap();
        assert_eq!(
            (s.call.as_str(), s.hz, s.mode.as_str(), s.spotter.as_str()),
            ("DL1ABC", 14_025_000, "CW", "SP5XYZ")
        );
        assert_eq!(s.comment, "CW 599 tnx QSO");
        let s =
            parse_dx("DX de W3LPL-#:    7074.0  JA1XYZ       FT8 -12 dB                     0102Z JO91", 7, "cluster")
                .unwrap();
        assert_eq!((s.spotter.as_str(), s.mode.as_str(), s.hz), ("W3LPL", "FT8", 7_074_000));
        assert_eq!(parse_dx("DX de K1TTT:  3799.5  VE3XYZ  up 5", 0, "cluster").unwrap().mode, "");
        for junk in ["", "WWV de W0MU <18>:   SFI=140, A=5", "DX de X: abc CALL1", "DX de X:  14025.0  ???", "hello"] {
            assert!(parse_dx(junk, 0, "cluster").is_none(), "{junk}");
        }
    }

    /// Pages following the same cluster share one login, which ends with the last of them.
    #[tokio::test]
    async fn one_connection_for_all_the_pages() {
        let wait = |d| Duration::from_secs(d);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let key = Key {
            source: "cluster".into(),
            host: "127.0.0.1".into(),
            port: l.local_addr().unwrap().port(),
            call: "N0CALL".into(),
        };
        let hub = Arc::new(Clusters::default());
        let (tx1, mut rx1) = mpsc::unbounded_channel();
        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let one = hub.join(key.clone(), Vec::new(), tx1);
        let (mut c, _) = tokio::time::timeout(wait(5), l.accept()).await.unwrap().unwrap();
        c.write_all(b"login: ").await.unwrap();
        let mut b = [0u8; 8];
        tokio::time::timeout(wait(5), c.read_exact(&mut b)).await.unwrap().unwrap();
        assert_eq!(&b, b"N0CALL\r\n");
        // Connected, as the first page is told.
        let connected = status("cluster", "connected", "");
        while tokio::time::timeout(wait(5), rx1.recv()).await.unwrap().unwrap() != connected {}
        // A second page: told so at once, and no second login.
        let two = hub.join(key.clone(), Vec::new(), tx2);
        assert_eq!(rx2.try_recv().unwrap(), connected);
        assert!(tokio::time::timeout(Duration::from_millis(200), l.accept()).await.is_err());
        // A spot goes to both.
        c.write_all(b"DX de SP5XYZ:  14025.0  DL1ABC  CW  1234Z\r\n").await.unwrap();
        for rx in [&mut rx1, &mut rx2] {
            let m = next_spot(rx).await;
            assert!(matches!(&m, S::Spot(s) if s.call == "DL1ABC"), "{m:?}");
        }
        // The first page goes: the other still hears; then none, and the connection closes.
        drop(one);
        c.write_all(b"DX de SP5XYZ:  7025.0  K0GUT  CW  1235Z\r\n").await.unwrap();
        let m = next_spot(&mut rx2).await;
        assert!(matches!(&m, S::Spot(s) if s.call == "K0GUT"), "{m:?}");
        assert!(!std::iter::from_fn(|| rx1.try_recv().ok()).any(|m| matches!(m, S::Spot(_))));
        drop(two);
        assert_eq!(tokio::time::timeout(wait(5), c.read(&mut b)).await.unwrap().unwrap(), 0);
        assert!(hub.live.lock().unwrap().is_empty());
        // Asked for again: a new login.
        let (tx3, _rx3) = mpsc::unbounded_channel();
        let _three = hub.join(key, Vec::new(), tx3);
        tokio::time::timeout(wait(5), l.accept()).await.unwrap().unwrap();
    }

    #[test]
    fn login_prompts_and_lines() {
        for p in ["login:", "Please enter your call:", "callsign: ", "Please enter your callsign", "LOGIN:"] {
            assert!(is_login_prompt(p), "{p}");
        }
        for p in ["DX de SP5XYZ:  14025.0  DL1ABC  CW  1234Z", "Hello N0CALL", "73 call"] {
            assert!(!is_login_prompt(p), "{p}");
        }
        assert_eq!(clean_line(b"  a\x07b\tc\r "), "ab\tc");
        assert_eq!(check_command(" sh/dx 20 ").as_deref(), Some("sh/dx 20"));
        for bad in ["", "   ", "a\r\nbye", "\u{e9}", &"x".repeat(241)] {
            assert!(check_command(bad).is_none(), "{bad:?}");
        }
        assert_eq!([0, 1, 2, 3, 4, 9].map(|n| backoff(n).as_secs()), [5, 10, 20, 40, 60, 60]);
    }

    /// RBN: its spots as its own, the startup commands after the login, a page's commands sent and said, and every
    /// line in the console.
    #[tokio::test]
    async fn rbn_with_commands() {
        let wait = |d| Duration::from_secs(d);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let key = Key {
            source: "rbn".into(),
            host: "127.0.0.1".into(),
            port: l.local_addr().unwrap().port(),
            call: "N0CALL".into(),
        };
        let hub = Arc::new(Clusters::default());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let page = hub.join(key, vec!["set/skimmer".into(), "set/nofilter".into()], tx);
        let (mut c, _) = tokio::time::timeout(wait(5), l.accept()).await.unwrap().unwrap();
        async fn read_n(c: &mut tokio::net::TcpStream, n: usize) -> String {
            let mut b = vec![0u8; n];
            tokio::time::timeout(Duration::from_secs(5), c.read_exact(&mut b)).await.unwrap().unwrap();
            String::from_utf8(b).unwrap()
        }
        // (a command before the login isn't sent)
        page.command("sh/dx".into());
        tokio::time::sleep(Duration::from_millis(100)).await;
        c.write_all(b"Welcome to RBN\r\nPlease enter your call: ").await.unwrap();
        let sent = "N0CALL\r\nset/skimmer\r\nset/nofilter\r\n";
        assert_eq!(read_n(&mut c, sent.len()).await, sent);
        page.command("sh/dx 5".into());
        assert_eq!(read_n(&mut c, 9).await, "sh/dx 5\r\n");
        c.write_all(b"DX de EA5WU-#:   14025.0  DL1ABC       CW    12 dB  22 WPM  CQ      1234Z\r\n").await.unwrap();
        let mut lines = Vec::new();
        let spot = loop {
            match tokio::time::timeout(wait(5), rx.recv()).await.unwrap().unwrap() {
                S::ClusterLine(x) => {
                    assert_eq!(x.source, "rbn");
                    lines.push(x.text);
                }
                S::ClusterStatus(x) => assert_eq!(x.source, "rbn"),
                S::Spot(sp) => break sp,
                m => panic!("{m:?}"),
            }
        };
        assert_eq!(
            (spot.source.as_str(), spot.call.as_str(), spot.mode.as_str(), spot.spotter.as_str()),
            ("rbn", "DL1ABC", "CW", "EA5WU")
        );
        assert_eq!(spot.comment, "CW 12 dB 22 WPM CQ");
        assert!(lines.contains(&"Welcome to RBN".to_string()), "{lines:?}");
        assert!(lines.iter().any(|l| l == "(not sent, not logged in yet: sh/dx)"), "{lines:?}");
        let i = lines.iter().position(|l| l == "Please enter your call:").unwrap();
        assert_eq!(lines[i + 1..i + 3], ["> set/skimmer", "> set/nofilter"]);
        assert!(lines.contains(&"> sh/dx 5".to_string()));
        assert!(lines.last().unwrap().starts_with("DX de EA5WU-#:"));
    }

    #[test]
    fn cluster_settings_are_checked() {
        let c = |h: &str, p: u32, call: &str| {
            check(&pb::ClusterConfig { host: h.into(), port: p, call: call.into(), ..Default::default() })
        };
        assert_eq!(
            c("dxc.example.org", 7300, "n0call").unwrap(),
            Key { source: "cluster".into(), host: "dxc.example.org".into(), port: 7300, call: "N0CALL".into() }
        );
        let rbn = pb::ClusterConfig {
            host: "telnet.reversebeacon.net".into(),
            port: 7000,
            call: "N0CALL".into(),
            source: "rbn".into(),
            startup: vec!["set/skimmer".into(), "".into(), "bad\u{7}".into(), "  sh/dx 5 ".into()],
        };
        assert_eq!(check(&rbn).unwrap().source, "rbn");
        assert_eq!(startup_of(&rbn), ["set/skimmer", "sh/dx 5"]);
        assert!(check(&pb::ClusterConfig { source: "pota".into(), ..rbn }).is_err());
        assert!(c("", 7300, "N0CALL").is_err());
        assert!(c("a b", 7300, "N0CALL").is_err());
        assert!(c("x.org", 0, "N0CALL").is_err());
        assert!(c("x.org", 70000, "N0CALL").is_err());
        assert!(c("x.org", 7300, "").is_err());
        assert!(c("x.org", 7300, "NOCALL").is_err());
    }

    #[test]
    fn reports_are_senders_once() {
        let xml = r#"<?xml version="1.0"?><receptionReports >
  <receptionReport receiverCallsign="A1AA" senderCallsign="K0GUT" senderLocator="FN20qo51" frequency="14075500" flowStartSeconds="100" mode="FT8" sNR="1" />
  <receptionReport receiverCallsign="B1BB" senderCallsign="K0GUT" senderLocator="FN20qo51" frequency="14075510" flowStartSeconds="160" mode="FT8" sNR="-5" />
  <receptionReport receiverCallsign="C1CC" senderCallsign="DL1ABC" frequency="14025000" flowStartSeconds="120" mode="CW" sNR="12" />
  <receptionReport receiverCallsign="C1CC" senderCallsign="bad call" frequency="14025000" flowStartSeconds="120" mode="CW" />
</receptionReports>"#;
        let r = reports(xml);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["call"], "DL1ABC");
        assert_eq!(r[1]["call"], "K0GUT");
        assert_eq!(r[1]["hz"], 14_075_510);
        assert_eq!(r[1]["snr"], 1);
        assert_eq!(r[1]["locator"], "FN20qo");
        assert_eq!(r[1]["timeMs"], 160_000);
    }
}
