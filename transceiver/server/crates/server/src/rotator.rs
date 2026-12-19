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
/// The heading is read about once a second: each wait drawn afresh from this range, so that another client of the
/// same rotctld polling each second never stays in step with us (rotctld serves each client on its own thread with no
/// lock on the rotator's serial line, and two questions at once garble both answers: RPRT -8).
const POLL_MS: (u64, u64) = (850, 1150);
/// A question refused or answered with nothing usable is asked once more after a wait drawn from this range (out of
/// step with the other client by then); only a second failure is shown.
const AGAIN_MS: (u64, u64) = (100, 400);
const ANSWER: Duration = Duration::from_secs(3);
/// The wait after a failed attempt: doubling from the first to the most, never giving up (back to the first once
/// it connects).
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(20);

/// The wait after `tries` failures in a row (1: the first).
pub fn backoff(tries: u32) -> Duration {
    RETRY_FIRST.saturating_mul(1u32 << tries.saturating_sub(1).min(16)).min(RETRY_MAX)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    /// The antenna's beamwidth, degrees (10–180): the beam the pages draw, and what's in it.
    pub beam_deg: f64,
    /// Where Park turns it, degrees; None: the rotator's own park position (rotctld's park).
    pub park_deg: Option<f64>,
}

pub const DEFAULT_BEAM: f64 = 60.0;

impl Default for Config {
    fn default() -> Self {
        Config { enabled: false, host: "127.0.0.1".into(), port: DEFAULT_PORT, beam_deg: DEFAULT_BEAM, park_deg: None }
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
        self.beam_deg = if self.beam_deg.is_finite() { self.beam_deg.clamp(10.0, 180.0).round() } else { DEFAULT_BEAM };
        self.park_deg = self.park_deg.filter(|p| p.is_finite()).map(|p| p.rem_euclid(360.0));
        Ok(self)
    }

    /// Whether `o` reaches the rotator differently (on or off, the host, the port): a reconnection.
    fn link_differs(&self, o: &Config) -> bool {
        (self.enabled, &self.host, self.port) != (o.enabled, &o.host, o.port)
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

/// The model from `+\dump_caps` ("Model name:	Dummy"), or ''.
pub fn parse_model(lines: &[String]) -> String {
    lines.iter().find_map(|l| l.trim().strip_prefix("Model name:").map(|v| v.trim().to_string())).unwrap_or_default()
}

/// The azimuth range from `+\dump_caps` ("Min Azimuth:  -180.00"); 0–360 when it doesn't say.
pub fn parse_caps(lines: &[String]) -> (f64, f64) {
    let field =
        |k: &str| lines.iter().find_map(|l| l.trim().strip_prefix(k).and_then(|v| v.trim().parse::<f64>().ok()));
    match (field("Min Azimuth:"), field("Max Azimuth:")) {
        (Some(a), Some(b)) if b > a => (a, b),
        _ => (0.0, 360.0),
    }
}

/// A bearing (any degrees) as the rotator takes it: 0–360, or the same direction within its range (−180–180, or
/// past 360 on an overlap rotator: the nearer way from where it points).
pub fn target(bearing: f64, min: f64, max: f64, now: Option<f64>) -> f64 {
    let b = bearing.rem_euclid(360.0);
    let mut c: Vec<f64> =
        [b - 360.0, b, b + 360.0].into_iter().filter(|x| *x >= min - 1e-9 && *x <= max + 1e-9).collect();
    if c.is_empty() {
        return b.clamp(min, max);
    }
    let from = now.unwrap_or(b);
    c.sort_by(|x, y| (x - from).abs().total_cmp(&(y - from).abs()));
    c[0]
}

/// A random wait in [lo, hi] ms (the middle if there are no random numbers).
fn jitter((lo, hi): (u64, u64)) -> Duration {
    let mut b = [0u8; 4];
    let x = match getrandom::fill(&mut b) {
        Ok(()) => u32::from_le_bytes(b) as u64 % (hi - lo + 1),
        Err(_) => (hi - lo) / 2,
    };
    Duration::from_millis(lo + x)
}

/// `ask`, and if the answer isn't `good`, once more after a random wait (AGAIN_MS). Every command it's used for is
/// harmless to repeat (read the heading, turn to a heading, stop, park).
async fn ask_twice<S>(
    r: &mut BufReader<S>,
    line: &str,
    good: impl Fn(&[String], bool) -> bool,
) -> Result<(Vec<String>, bool), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (l, ok) = ask(r, line).await?;
    if good(&l, ok) {
        return Ok((l, ok));
    }
    tokio::time::sleep(jitter(AGAIN_MS)).await;
    ask(r, line).await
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
        pb::RotatorState {
            enabled: c.enabled,
            address: format!("{}:{}", c.host, c.port),
            min_az: 0.0,
            max_az: 360.0,
            error: error.into(),
            beam_deg: c.beam_deg,
            park_deg: c.park_deg,
            ..Default::default()
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<pb::RotatorState> {
        self.state.subscribe()
    }

    pub fn config(&self) -> Config {
        self.cfg.lock().clone()
    }

    pub fn set_config(&self, c: Config) {
        self.db.set_setting(SETTING, Some(&serde_json::to_string(&c).unwrap_or_default()));
        let relink = self.cfg.lock().link_differs(&c);
        let (beam, park) = (c.beam_deg, c.park_deg);
        *self.cfg.lock() = c;
        if relink {
            // (None: the settings changed, connect again)
            let _ = self.cmd.send(None);
        } else {
            // (only the beamwidth or the park heading: told the pages, the connection kept)
            self.state.send_if_modified(|s| {
                let ch = s.beam_deg != beam || s.park_deg != park;
                (s.beam_deg, s.park_deg) = (beam, park);
                ch
            });
        }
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
        let mut tries = 0u32;
        loop {
            let c = self.config();
            if !c.enabled {
                tries = 0;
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
                        Ok(()) => {
                            tries = 0;
                            continue;
                        }
                        Err(e) => {
                            // (it was connected, and the link went: tried again soon, as a first failure)
                            if self.state.borrow().connected {
                                tries = 0;
                            }
                            e
                        }
                    }
                }
                Ok(Err(e)) => format!("couldn't connect to rotctld at {}:{}: {e}", c.host, c.port),
                Err(_) => format!("rotctld at {}:{} didn't answer", c.host, c.port),
            };
            tries = tries.saturating_add(1);
            let wait_for = backoff(tries);
            // (logged at the first failure and then now and then, not every attempt)
            if tries.is_power_of_two() {
                tracing::info!("rotator: {why} (attempt {tries}; again in {} s)", wait_for.as_secs());
            }
            let next =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default() + wait_for;
            self.state.send_replace(pb::RotatorState {
                next_try_ms: next.as_millis() as f64,
                tries,
                ..Self::idle(&c, &why)
            });
            // (a while, or the settings changed: commands meanwhile are dropped, the page was told it's not connected)
            let wait = tokio::time::sleep(wait_for);
            tokio::pin!(wait);
            loop {
                tokio::select! {
                    _ = &mut wait => break,
                    m = rx.recv() => match m {
                        None => return,
                        Some(None) => {
                            // (the settings changed: tried at once, from the first wait)
                            tries = 0;
                            break;
                        }
                        Some(Some(_)) => {}
                    },
                }
            }
        }
    }

    /// Connected: the range asked, the heading read each second, commands sent. Ok: the settings changed.
    pub async fn session<S>(
        &self,
        c: &Config,
        mut r: BufReader<S>,
        rx: &mut mpsc::UnboundedReceiver<Option<Cmd>>,
    ) -> Result<(), String>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        let (min, max) = match ask(&mut r, "+\\dump_caps").await? {
            (l, true) => parse_caps(&l),
            _ => (0.0, 360.0),
        };
        let mut st = pb::RotatorState {
            enabled: true,
            connected: true,
            address: format!("{}:{}", c.host, c.port),
            min_az: min,
            max_az: max,
            beam_deg: c.beam_deg,
            park_deg: c.park_deg,
            ..Default::default()
        };
        let mut next = tokio::time::Instant::now();
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(next) => {
                    // (the beamwidth and park heading as they are now: they change without a reconnection)
                    (st.beam_deg, st.park_deg) = { let c = self.config(); (c.beam_deg, c.park_deg) };
                    let (l, ok) = ask_twice(&mut r, "+p", |l, ok| ok && parse_pos(l).is_some()).await?;
                    next = tokio::time::Instant::now() + jitter(POLL_MS);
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
                            // (a park heading set: turned there, as a point is)
                            Cmd::Park => match self.config().park_deg {
                                Some(p) => {
                                    let t = target(p, min, max, st.has_position.then_some(st.azimuth));
                                    (format!("+P {t:.1} {:.1}", st.elevation.max(0.0)), Some(t))
                                }
                                None => ("+K".to_string(), None),
                            },
                        };
                        let (_, ok) = ask_twice(&mut r, &line, |_, ok| ok).await?;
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
        return Err(
            (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "sign in to use the rotator" }))).into_response()
        );
    }
    Ok(())
}

/// GET /api/rotator: its settings.
pub async fn get(State(app): State<Arc<App>>) -> Response {
    Json(app.rotator.config()).into_response()
}

/// PUT /api/rotator: new settings (signed in).
pub async fn put(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    h: HeaderMap,
    Json(c): Json<Config>,
) -> Response {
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
pub async fn move_(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    h: HeaderMap,
    Json(m): Json<Move>,
) -> Response {
    if let Err(r) = may(&app, peer, &h) {
        return r;
    }
    let c = match (m.what.as_str(), m.az) {
        ("point", Some(a)) if a.is_finite() => Cmd::Point(a),
        ("stop", _) => Cmd::Stop,
        ("park", _) => Cmd::Park,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": "point (with a heading), stop or park" })),
            )
                .into_response();
        }
    };
    match app.rotator.command(c) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
pub struct Probe {
    pub host: String,
    pub port: u16,
}

/// POST /api/rotator/test: try a rotctld at the address given (saved or not): its model, range and heading, or why
/// not (signed in).
pub async fn test(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    h: HeaderMap,
    Json(p): Json<Probe>,
) -> Response {
    if let Err(r) = may(&app, peer, &h) {
        return r;
    }
    match (Config { host: p.host, port: p.port, ..Default::default() }).clean() {
        Ok(c) => Json(probe(&c.host, c.port).await).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

/// A rotctld tried: connected, its capabilities and heading asked. `{ok, model, min, max, azimuth, elevation}` or
/// `{ok: false, error}`.
pub async fn probe(host: &str, port: u16) -> serde_json::Value {
    let s = match tokio::time::timeout(ANSWER, TcpStream::connect((host, port))).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            return serde_json::json!({ "ok": false, "error": format!("couldn't connect to {host}:{port}: {e}") });
        }
        Err(_) => return serde_json::json!({ "ok": false, "error": format!("{host}:{port} didn't answer") }),
    };
    let _ = s.set_nodelay(true);
    let mut r = BufReader::new(s);
    let (caps, ok) = match ask(&mut r, "+\\dump_caps").await {
        Ok(x) => x,
        Err(e) => {
            return serde_json::json!({ "ok": false, "error": format!("connected to {host}:{port}, but {e}: is it rotctld?") });
        }
    };
    let ((min, max), model) = if ok { (parse_caps(&caps), parse_model(&caps)) } else { ((0.0, 360.0), String::new()) };
    let pos = match ask_twice(&mut r, "+p", |l, ok| ok && parse_pos(l).is_some()).await {
        Ok((l, true)) => parse_pos(&l),
        _ => None,
    };
    serde_json::json!({ "ok": true, "model": model, "min": min, "max": max, "azimuth": pos.map(|p| p.0), "elevation": pos.map(|p| p.1) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    /// The rotator's settings from outside a session (`.lock()` as the field is).
    struct RotCfg(Arc<Rotator>);
    impl RotCfg {
        fn lock(&self) -> parking_lot::MutexGuard<'_, Config> {
            self.0.cfg.lock()
        }
    }

    fn l(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn answers_read() {
        assert_eq!(parse_pos(&l(&["get_pos:", "Azimuth: 123.500000", "Elevation: 4.000000"])), Some((123.5, 4.0)));
        assert_eq!(parse_pos(&l(&["270.000000", "0.000000"])), Some((270.0, 0.0)));
        assert_eq!(parse_pos(&l(&["get_pos:"])), None);
        assert_eq!(
            parse_caps(&l(&["dump_caps:", "Model name:\tDummy", "Min Azimuth:\t\t-180.00", "Max Azimuth:\t\t180.00"])),
            (-180.0, 180.0)
        );
        assert_eq!(parse_caps(&l(&["nothing"])), (0.0, 360.0));
        assert_eq!(Config { host: " rot.local ".into(), ..Default::default() }.clean().unwrap().host, "rot.local");
        assert!(Config { host: "a b".into(), ..Default::default() }.clean().is_err());
        assert!(Config { port: 0, ..Default::default() }.clean().is_err());
        // (the beamwidth kept to 10–180°, whole degrees; settings saved before it had one: the default)
        assert_eq!(Config { beam_deg: 2.0, ..Default::default() }.clean().unwrap().beam_deg, 10.0);
        assert_eq!(Config { beam_deg: 400.0, ..Default::default() }.clean().unwrap().beam_deg, 180.0);
        assert_eq!(Config { beam_deg: f64::NAN, ..Default::default() }.clean().unwrap().beam_deg, DEFAULT_BEAM);
        assert_eq!(Config { beam_deg: 44.6, ..Default::default() }.clean().unwrap().beam_deg, 45.0);
        // (the park heading 0–360, or none)
        assert_eq!(Config { park_deg: Some(-10.0), ..Default::default() }.clean().unwrap().park_deg, Some(350.0));
        assert_eq!(Config { park_deg: Some(f64::INFINITY), ..Default::default() }.clean().unwrap().park_deg, None);
        assert_eq!(
            serde_json::from_str::<Config>(r#"{"enabled":true,"host":"h","port":4533}"#).unwrap().beam_deg,
            DEFAULT_BEAM
        );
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
    /// was sent; RPRT -1 for anything else. `flaky`: p, P, S and K each refused (RPRT -8, as rotctld says when another
    /// client's question garbled the answer) the first time they're asked after an answer.
    async fn fake<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(sock: S, log: Arc<Mutex<Vec<String>>>) {
        fake_with(sock, log, false).await
    }
    async fn fake_with<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
        sock: S,
        log: Arc<Mutex<Vec<String>>>,
        flaky: bool,
    ) {
        let mut r = BufReader::new(sock);
        let mut az = 10.0f64;
        let mut garble = true;
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim().to_string();
            log.lock().push(line.clone());
            let out = if flaky && line != "+\\dump_caps" && {
                let g = garble;
                garble = !g;
                g
            } {
                "RPRT -8\n".to_string()
            } else if line == "+\\dump_caps" {
                "dump_caps:\nModel name:\tDummy\nMin Azimuth:\t-180.00\nMax Azimuth:\t180.00\nRPRT 0\n".to_string()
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
        let rot =
            Rotator { db, cfg: Mutex::new(Config { enabled: true, ..Default::default() }), state, cmd: cmd.clone() };
        let (a, b) = tokio::io::duplex(4096);
        let log = Arc::new(Mutex::new(Vec::new()));
        tokio::spawn(fake(b, log.clone()));
        let c = rot.config();
        let rot = Arc::new(rot);
        let rot_park = RotCfg(rot.clone());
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
        // (the rotator's own park sent before the heading's set: commands are taken in turn)
        tokio::time::timeout(Duration::from_secs(5), async {
            while !log.lock().contains(&"+K".to_string()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        // A park heading set: Park turns there (200°: −160 in this rotator's range)
        rot_park.lock().park_deg = Some(200.0);
        cmd.send(Some(Cmd::Park)).unwrap();
        loop {
            seen.changed().await.unwrap();
            if seen.borrow().target_az == Some(-160.0) {
                break;
            }
        }
        // The settings changed: the session ends.
        cmd.send(None).unwrap();
        let (r, _rot) = s.await.unwrap();
        assert_eq!(r, Ok(()));
        let sent = log.lock().clone();
        assert_eq!(sent[0], "+\\dump_caps");
        assert!(
            sent.contains(&"+P -90.0 0.0".to_string())
                && sent.contains(&"+S".to_string())
                && sent.contains(&"+K".to_string())
        );
        assert!(sent.contains(&"+P -160.0 0.0".to_string()), "{sent:?}");
    }

    /// Another client's questions garbling the first answer to each of ours (RPRT -8): each asked once more, a random
    /// 100–400 ms later, and nothing shown; the heading read about each second, never in step.
    #[tokio::test]
    async fn a_garbled_answer_is_asked_again() {
        let db = Arc::new(station::Db::memory());
        let (state, mut seen) = watch::channel(pb::RotatorState::default());
        let (cmd, mut rx) = mpsc::unbounded_channel();
        let rot = Arc::new(Rotator {
            db,
            cfg: Mutex::new(Config { enabled: true, ..Default::default() }),
            state,
            cmd: cmd.clone(),
        });
        let (a, b) = tokio::io::duplex(4096);
        let log = Arc::new(Mutex::new(Vec::new()));
        tokio::spawn(fake_with(b, log.clone(), true));
        let c = rot.config();
        let r2 = rot.clone();
        let s = tokio::spawn(async move { r2.session(&c, BufReader::new(a), &mut rx).await });
        let t0 = std::time::Instant::now();
        seen.changed().await.unwrap();
        let st = seen.borrow_and_update().clone();
        assert!(st.has_position && st.error.is_empty(), "{st:?}");
        let first = t0.elapsed();
        assert!(first >= Duration::from_millis(100) && first < Duration::from_millis(600), "{first:?}");
        cmd.send(Some(Cmd::Point(270.0))).unwrap();
        loop {
            seen.changed().await.unwrap();
            let st = seen.borrow_and_update().clone();
            assert!(st.error.is_empty(), "{st:?}");
            if st.target_az.is_some() {
                break;
            }
        }
        // two more readings: never an error, each pair of asks 850-1150 ms after the last
        let polls = || log.lock().iter().filter(|l| *l == "+p").count();
        let n = polls();
        tokio::time::timeout(Duration::from_secs(4), async {
            while polls() < n + 4 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(seen.borrow().error.is_empty() && seen.borrow().azimuth == -90.0, "{:?}", *seen.borrow());
        cmd.send(None).unwrap();
        assert_eq!(s.await.unwrap(), Ok(()));
        let sent = log.lock().clone();
        assert_eq!(sent.iter().filter(|l| *l == "+P -90.0 0.0").count(), 2, "{sent:?}");
        let w: Vec<u64> = (0..200).map(|_| jitter(AGAIN_MS).as_millis() as u64).collect();
        assert!(
            w.iter().all(|&x| (100..=400).contains(&x)) && w.iter().any(|&x| x < 200) && w.iter().any(|&x| x > 300)
        );
        assert!((0..200).map(|_| jitter(POLL_MS).as_millis() as u64).all(|x| (850..=1150).contains(&x)));
    }

    #[test]
    fn retries_back_off_to_twenty_seconds_and_go_on() {
        let w: Vec<u64> = (1..=8).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(w, [1, 2, 4, 8, 16, 20, 20, 20]);
        assert_eq!(backoff(u32::MAX).as_secs(), 20);
        assert_eq!(parse_model(&l(&["dump_caps:", "Model name:\tDummy", "Mfg name:\tHamlib"])), "Dummy");
        assert_eq!(parse_model(&l(&["nothing"])), "");
    }

    #[tokio::test]
    async fn the_test_button_tries_a_rotctld() {
        let ln = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = ln.local_addr().unwrap().port();
        let log = Arc::new(Mutex::new(Vec::new()));
        let l2 = log.clone();
        tokio::spawn(async move {
            let (s, _) = ln.accept().await.unwrap();
            fake(s, l2).await;
        });
        let v = probe("127.0.0.1", port).await;
        assert_eq!(
            v,
            serde_json::json!({ "ok": true, "model": "Dummy", "min": -180.0, "max": 180.0, "azimuth": 10.0, "elevation": 0.0 })
        );
        // (nothing listening: said why)
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let v = probe("127.0.0.1", free).await;
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().starts_with("couldn't connect to 127.0.0.1:"), "{v}");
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
        rot.set_config(Config { enabled: true, host: "127.0.0.1".into(), port, ..Default::default() });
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
        assert_eq!(w.borrow().beam_deg, DEFAULT_BEAM);
        // Only the beamwidth changed: the pages told at once, kept, and no reconnection (the error stays as it was,
        // not cleared by a new attempt)
        let err = w.borrow().error.clone();
        rot.set_config(Config { enabled: true, host: "127.0.0.1".into(), port, beam_deg: 35.0, park_deg: Some(90.0) });
        assert_eq!((w.borrow().beam_deg, w.borrow().park_deg), (35.0, Some(90.0)));
        assert_eq!(w.borrow().error, err);
        assert_eq!(serde_json::from_str::<Config>(&db.setting(SETTING).unwrap()).unwrap().beam_deg, 35.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
