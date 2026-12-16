//! The antenna rotator, through Hamlib's rotctld (TCP; its extended answers, each ending "RPRT n"): the station's one
//! rotator, set up (address, on or off) by signed-in pages and kept in the database. Its heading is read each second
//! and sent to every page; signed-in pages point it (a spot, a lookup, a map click), stop it or park it.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use wire::pb;

use crate::App;
use crate::access::{self, Level};

const SETTING: &str = "rotator";
pub const DEFAULT_PORT: u16 = 4533;
const POLL: Duration = Duration::from_secs(1);
const ANSWER: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
}

impl Default for Config {
    fn default() -> Self {
        Config { enabled: false, host: "127.0.0.1".into(), port: DEFAULT_PORT }
    }
}

impl Config {
    /// Made sane: a host name or address (no spaces, at most 253), a port.
    pub fn clean(mut self) -> Result<Self, String> {
        self.host = self.host.trim().to_string();
        if self.host.is_empty() || self.host.len() > 253 || self.host.chars().any(|c| c.is_whitespace() || c == '/') {
            return Err("the rotator's host isn't a host name or address".into());
        }
        if self.port == 0 {
            return Err("the rotator's port must be 1–65535".into());
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Point(f64),
    Stop,
    Park,
}

pub struct Rotator {
    db: Arc<station::Db>,
    cfg: Mutex<Config>,
    state: watch::Sender<pb::RotatorState>,
    cmd: mpsc::UnboundedSender<Option<Cmd>>,
}

/// The heading from a `+p` answer ("Azimuth: 123.4"), or a plain one (the first number).
pub fn parse_pos(lines: &[String]) -> Option<(f64, f64)> {
    let field = |k: &str| lines.iter().find_map(|l| l.strip_prefix(k).and_then(|v| v.trim().parse::<f64>().ok()));
    if let (Some(a), e) = (field("Azimuth:"), field("Elevation:")) {
        return Some((a, e.unwrap_or(0.0)));
    }
    let n: Vec<f64> = lines.iter().filter_map(|l| l.trim().parse::<f64>().ok()).collect();
    n.first().map(|&a| (a, n.get(1).copied().unwrap_or(0.0)))
}

/// The azimuth range from `+\dump_caps` ("Min Azimuth:  -180.00"); 0–360 when it doesn't say.
pub fn parse_caps(lines: &[String]) -> (f64, f64) {
    let field = |k: &str| lines.iter().find_map(|l| l.trim().strip_prefix(k).and_then(|v| v.trim().parse::<f64>().ok()));
    match (field("Min Azimuth:"), field("Max Azimuth:")) {
        (Some(a), Some(b)) if b > a => (a, b),
        _ => (0.0, 360.0),
    }
}

/// A bearing (any degrees) as the rotator takes it: 0–360, or the same direction within its range (−180–180, or
/// past 360 on an overlap rotator: the nearer way from where it points).
pub fn target(bearing: f64, min: f64, max: f64, now: Option<f64>) -> f64 {
    let b = bearing.rem_euclid(360.0);
    let mut c: Vec<f64> = [b - 360.0, b, b + 360.0].into_iter().filter(|x| *x >= min - 1e-9 && *x <= max + 1e-9).collect();
    if c.is_empty() {
        return b.clamp(min, max);
    }
    let from = now.unwrap_or(b);
    c.sort_by(|x, y| (x - from).abs().total_cmp(&(y - from).abs()));
    c[0]
}

/// The rotator's answer to a command: its lines up to "RPRT n", and whether n was 0.
async fn ask<S>(r: &mut BufReader<S>, line: &str) -> Result<(Vec<String>, bool), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    r.get_mut().write_all(format!("{line}\n").as_bytes()).await.map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let read = async {
        loop {
            let mut l = String::new();
            if r.read_line(&mut l).await.map_err(|e| e.to_string())? == 0 {
                return Err("rotctld closed the connection".to_string());
            }
            let l = l.trim_end().to_string();
            if let Some(code) = l.strip_prefix("RPRT ") {
                return Ok(code.trim() == "0");
            }
            if out.len() < 400 {
                out.push(l);
            }
        }
    };
    let ok = tokio::time::timeout(ANSWER, read).await.map_err(|_| "rotctld didn't answer".to_string())??;
    Ok((out, ok))
}

impl Rotator {
    pub fn start(db: Arc<station::Db>) -> Arc<Self> {
        let cfg = db.setting(SETTING).and_then(|j| serde_json::from_str::<Config>(&j).ok()).unwrap_or_default();
        let (state, _) = watch::channel(Self::idle(&cfg, ""));
        let (cmd, rx) = mpsc::unbounded_channel();
        let me = Arc::new(Rotator { db, cfg: Mutex::new(cfg), state, cmd });
        tokio::spawn(me.clone().run(rx));
        me
    }

    fn idle(c: &Config, error: &str) -> pb::RotatorState {
        pb::RotatorState { enabled: c.enabled, address: format!("{}:{}", c.host, c.port), min_az: 0.0, max_az: 360.0, error: error.into(), ..Default::default() }
    }

    pub fn subscribe(&self) -> watch::Receiver<pb::RotatorState> {
        self.state.subscribe()
    }

    pub fn config(&self) -> Config {
        self.cfg.lock().clone()
    }

    pub fn set_config(&self, c: Config) {
        self.db.set_setting(SETTING, Some(&serde_json::to_string(&c).unwrap_or_default()));
        *self.cfg.lock() = c;
        // (None: the settings changed, connect again)
        let _ = self.cmd.send(None);
    }

    pub fn command(&self, c: Cmd) -> Result<(), String> {
        let s = self.state.borrow();
        if !s.enabled {
            return Err("the rotator isn't set up".into());
        }
        if !s.connected {
            return Err(if s.error.is_empty() { "the rotator isn't connected".into() } else { s.error.clone() });
        }
        drop(s);
        self.cmd.send(Some(c)).map_err(|_| "the rotator stopped".to_string())
    }

    async fn run(self: Arc<Self>, mut rx: mpsc::UnboundedReceiver<Option<Cmd>>) {
        loop {
            let c = self.config();
            if !c.enabled {
                self.state.send_replace(Self::idle(&c, ""));
                // (asleep until the settings change)
                match rx.recv().await {
                    Some(_) => continue,
                    None => return,
                }
            }
            let why = match tokio::time::timeout(ANSWER, TcpStream::connect((c.host.as_str(), c.port))).await {
                Ok(Ok(s)) => {
                    let _ = s.set_nodelay(true);
                    match self.session(&c, BufReader::new(s), &mut rx).await {
                        Ok(()) => continue,
                        Err(e) => e,
                    }
                }
                Ok(Err(e)) => format!("couldn't connect to rotctld at {}:{}: {e}", c.host, c.port),
                Err(_) => format!("rotctld at {}:{} didn't answer", c.host, c.port),
            };
            tracing::info!("rotator: {why}");
            self.state.send_replace(Self::idle(&c, &why));
            // (a while, or the settings changed: commands meanwhile are dropped, the page was told it's not connected)
            let wait = tokio::time::sleep(RETRY);
            tokio::pin!(wait);
            loop {
                tokio::select! {
                    _ = &mut wait => break,
                    m = rx.recv() => match m {
                        None => return,
                        Some(None) => break,
                        Some(Some(_)) => {}
                    },
                }
            }
        }
    }

    /// Connected: the range asked, the heading read each second, commands sent. Ok: the settings changed.
    pub async fn session<S>(&self, c: &Config, mut r: BufReader<S>, rx: &mut mpsc::UnboundedReceiver<Option<Cmd>>) -> Result<(), String>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        let (min, max) = match ask(&mut r, "+\\dump_caps").await? {
            (l, true) => parse_caps(&l),
            _ => (0.0, 360.0),
        };
        let mut st = pb::RotatorState { enabled: true, connected: true, address: format!("{}:{}", c.host, c.port), min_az: min, max_az: max, ..Default::default() };
        let mut tick = tokio::time::interval(POLL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    let (l, ok) = ask(&mut r, "+p").await?;
                    match parse_pos(&l).filter(|_| ok) {
                        Some((az, el)) => {
                            st.moving = st.has_position && (az - st.azimuth).abs() > 0.5;
                            st.has_position = true;
                            st.azimuth = az;
                            st.elevation = el;
                            st.error.clear();
                        }
                        None => st.error = "the rotator didn't say where it points".into(),
                    }
                    self.state.send_if_modified(|s| {
                        let ch = *s != st;
                        if ch { *s = st.clone(); }
                        ch
                    });
                }
                m = rx.recv() => match m {
                    None | Some(None) => return Ok(()),
                    Some(Some(cmd)) => {
                        let (line, t) = match cmd {
                            Cmd::Point(b) => {
                                let t = target(b, min, max, st.has_position.then_some(st.azimuth));
                                (format!("+P {t:.1} {:.1}", st.elevation.max(0.0)), Some(t))
                            }
                            Cmd::Stop => ("+S".to_string(), None),
                            Cmd::Park => ("+K".to_string(), None),
                        };
                        let (_, ok) = ask(&mut r, &line).await?;
                        st.target_az = t;
                        st.error = if ok { String::new() } else { format!("the rotator refused {}", &line[1..]) };
                        self.state.send_replace(st.clone());
                    }
                },
            }
        }
    }
}

fn may(app: &App, peer: std::net::SocketAddr, h: &HeaderMap) -> Result<(), Response> {
    if app.access.level(peer, h) < Level::Full || !access::same_origin(h) {
        return Err((StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "sign in to use the rotator" }))).into_response());
    }
    Ok(())
}

/// GET /api/rotator: its settings.
pub async fn get(State(app): State<Arc<App>>) -> Response {
    Json(app.rotator.config()).into_response()
}

/// PUT /api/rotator: new settings (signed in).
pub async fn put(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>, h: HeaderMap, Json(c): Json<Config>) -> Response {
    if let Err(r) = may(&app, peer, &h) {
        return r;
    }
    match c.clean() {
        Ok(c) => {
            app.rotator.set_config(c.clone());
            Json(c).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
pub struct Move {
    /// "point" (with `az`), "stop" or "park".
    pub what: String,
    #[serde(default)]
    pub az: Option<f64>,
}

/// POST /api/rotator/move: point, stop or park (signed in).
pub async fn move_(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>, h: HeaderMap, Json(m): Json<Move>) -> Response {
    if let Err(r) = may(&app, peer, &h) {
        return r;
    }
    let c = match (m.what.as_str(), m.az) {
        ("point", Some(a)) if a.is_finite() => Cmd::Point(a),
        ("stop", _) => Cmd::Stop,
        ("park", _) => Cmd::Park,
        _ => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "point (with a heading), stop or park" }))).into_response(),
    };
    match app.rotator.command(c) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    fn l(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn answers_read() {
        assert_eq!(parse_pos(&l(&["get_pos:", "Azimuth: 123.500000", "Elevation: 4.000000"])), Some((123.5, 4.0)));
        assert_eq!(parse_pos(&l(&["270.000000", "0.000000"])), Some((270.0, 0.0)));
        assert_eq!(parse_pos(&l(&["get_pos:"])), None);
        assert_eq!(parse_caps(&l(&["dump_caps:", "Model name:\tDummy", "Min Azimuth:\t\t-180.00", "Max Azimuth:\t\t180.00"])), (-180.0, 180.0));
        assert_eq!(parse_caps(&l(&["nothing"])), (0.0, 360.0));
        assert_eq!(Config { host: " rot.local ".into(), ..Default::default() }.clean().unwrap().host, "rot.local");
        assert!(Config { host: "a b".into(), ..Default::default() }.clean().is_err());
        assert!(Config { port: 0, ..Default::default() }.clean().is_err());
    }

    #[test]
    fn bearings_in_the_rotator_s_range() {
        assert_eq!(target(370.0, 0.0, 360.0, None), 10.0);
        assert_eq!(target(-10.0, 0.0, 360.0, None), 350.0);
        // −180..180: west as negative.
        assert_eq!(target(270.0, -180.0, 180.0, None), -90.0);
        assert_eq!(target(90.0, -180.0, 180.0, None), 90.0);
        // An overlap rotator (0..450) at 400: 20° is reached the short way, as 380.
        assert_eq!(target(20.0, 0.0, 450.0, Some(400.0)), 380.0);
        assert_eq!(target(20.0, 0.0, 450.0, Some(100.0)), 20.0);
        // A rotator that turns only part way: the nearest end.
        assert_eq!(target(200.0, 0.0, 180.0, None), 180.0);
    }

    /// A rotctld stand-in: answers dump_caps, p, P, S and K as the real one does (extended answers), records what it
    /// was sent; RPRT -1 for anything else.
    async fn fake(sock: tokio::io::DuplexStream, log: Arc<Mutex<Vec<String>>>) {
        let mut r = BufReader::new(sock);
        let mut az = 10.0f64;
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim().to_string();
            log.lock().push(line.clone());
            let out = if line == "+\\dump_caps" {
                "dump_caps:\nMin Azimuth:\t-180.00\nMax Azimuth:\t180.00\nRPRT 0\n".to_string()
            } else if line == "+p" {
                format!("get_pos:\nAzimuth: {az:.6}\nElevation: 0.000000\nRPRT 0\n")
            } else if let Some(a) = line.strip_prefix("+P ") {
                az = a.split(' ').next().unwrap().parse().unwrap();
                format!("set_pos: {a}\nRPRT 0\n")
            } else if line == "+S" || line == "+K" {
                "RPRT 0\n".to_string()
            } else {
                "RPRT -1\n".to_string()
            };
            r.get_mut().write_all(out.as_bytes()).await.unwrap();
        }
    }

    #[tokio::test]
    async fn reads_the_heading_and_points() {
        let db = Arc::new(station::Db::memory());
        let (state, mut seen) = watch::channel(pb::RotatorState::default());
        let (cmd, mut rx) = mpsc::unbounded_channel();
        let rot = Rotator { db, cfg: Mutex::new(Config { enabled: true, ..Default::default() }), state, cmd: cmd.clone() };
        let (a, b) = tokio::io::duplex(4096);
        let log = Arc::new(Mutex::new(Vec::new()));
        tokio::spawn(fake(b, log.clone()));
        let c = rot.config();
        let s = tokio::spawn(async move {
            let r = rot.session(&c, BufReader::new(a), &mut rx).await;
            (r, rot)
        });
        // The heading, its range.
        seen.changed().await.unwrap();
        let st = seen.borrow_and_update().clone();
        assert!(st.connected && st.has_position);
        assert_eq!((st.azimuth, st.min_az, st.max_az), (10.0, -180.0, 180.0));
        // Pointed west: −90 in a −180..180 rotator; stop; park.
        cmd.send(Some(Cmd::Point(270.0))).unwrap();
        loop {
            seen.changed().await.unwrap();
            if seen.borrow().target_az.is_some() {
                break;
            }
        }
        assert_eq!(seen.borrow().target_az, Some(-90.0));
        cmd.send(Some(Cmd::Stop)).unwrap();
        cmd.send(Some(Cmd::Park)).unwrap();
        // The settings changed: the session ends.
        cmd.send(None).unwrap();
        let (r, _rot) = s.await.unwrap();
        assert_eq!(r, Ok(()));
        let sent = log.lock().clone();
        assert_eq!(sent[0], "+\\dump_caps");
        assert!(sent.contains(&"+P -90.0 0.0".to_string()) && sent.contains(&"+S".to_string()) && sent.contains(&"+K".to_string()));
    }

    #[tokio::test]
    async fn a_silent_or_closed_rotctld_ends_the_session() {
        let db = Arc::new(station::Db::memory());
        let (state, _seen) = watch::channel(pb::RotatorState::default());
        let (cmd, mut rx) = mpsc::unbounded_channel();
        let rot = Rotator { db, cfg: Mutex::new(Config::default()), state, cmd };
        let (a, mut b) = tokio::io::duplex(1024);
        // (reads the first command, then hangs up)
        tokio::spawn(async move {
            let mut buf = [0u8; 64];
            let _ = b.read(&mut buf).await;
        });
        let r = rot.session(&Config::default(), BufReader::new(a), &mut rx).await;
        assert!(r.is_err());
    }

    #[tokio::test]
    async fn commands_refused_while_not_connected_and_settings_kept() {
        let dir = std::env::temp_dir().join(format!("rot-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(station::Db::open(Some(dir.join("t.db"))));
        let rot = Rotator::start(db.clone());
        assert_eq!(rot.command(Cmd::Stop), Err("the rotator isn't set up".into()));
        // Set up, at a port nobody listens on: not connected, said why.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        rot.set_config(Config { enabled: true, host: "127.0.0.1".into(), port });
        let mut w = rot.subscribe();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if !w.borrow_and_update().error.is_empty() {
                    break;
                }
                w.changed().await.unwrap();
            }
        })
        .await
        .unwrap();
        assert!(rot.command(Cmd::Point(10.0)).unwrap_err().contains("couldn't connect"));
        assert_eq!(serde_json::from_str::<Config>(&db.setting(SETTING).unwrap()).unwrap().port, port);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
