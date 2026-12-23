//! SO2R, the two-window kind: the operator opens two sessions, one radio each, and the server joins them. Radio 1 and
//! radio 2 are chosen by radio in the settings (kept in the database). TX focus says which one may transmit: the
//! engines' interlock (`engine::so2r`) refuses every keying path of the other, and either while the other transmits;
//! the focus moves only while neither is transmitting, and nothing keys by itself. RX focus says what's heard: one
//! radio in both ears and the other muted, or one per ear; each window is told how to play its own radio (muted, or
//! where in the stereo image), which its mix does, so both windows in one headset make the pair. Both are set from the
//! SO2R panel (signed-in pages) or by a contest program over OTRSP (`otrsp`), a TCP port on every interface as CAT's
//! are, listening while SO2R is on.

pub mod otrsp;
#[cfg(test)]
mod tests;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Notify, watch};
use wire::pb;

use crate::App;
use crate::access::{self, Level};
pub use otrsp::{Place, RxFocus};

const SETTING: &str = "so2r";
/// The pair looked at this often (radios taken and let go, the transmitter).
const LOOK: Duration = Duration::from_millis(100);
/// OTRSP connections at once, at most.
const MAX_CLIENTS: u32 = 8;
const RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    /// Radio 1 and radio 2, by MAC ("" not chosen).
    pub radio1: String,
    pub radio2: String,
    /// OTRSP listening while SO2R is on.
    pub otrsp: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { enabled: false, radio1: String::new(), radio2: String::new(), otrsp: true }
    }
}

impl Config {
    /// Made sane: MACs as the station writes them; on only with two different radios.
    pub fn clean(mut self) -> Result<Self, String> {
        let mac = |s: &str| -> Result<String, String> {
            let s = s.trim();
            if s.is_empty() {
                return Ok(String::new());
            }
            station::parse_mac(s).map(|m| station::mac_string(&m)).ok_or_else(|| format!("\"{s}\" isn't a radio's MAC"))
        };
        self.radio1 = mac(&self.radio1)?;
        self.radio2 = mac(&self.radio2)?;
        if self.enabled && (self.radio1.is_empty() || self.radio2.is_empty()) {
            return Err("choose radio 1 and radio 2 first".into());
        }
        if self.enabled && self.radio1 == self.radio2 {
            return Err("radio 1 and radio 2 must be two radios".into());
        }
        Ok(self)
    }

    /// In use: on, with two radios.
    pub fn on(&self) -> bool {
        self.enabled && !self.radio1.is_empty() && !self.radio2.is_empty() && self.radio1 != self.radio2
    }

    /// Which radio of the pair this MAC is (0: not one, or SO2R off).
    pub fn seat(&self, mac: &str) -> u8 {
        match () {
            _ if !self.on() => 0,
            _ if mac == self.radio1 => 1,
            _ if mac == self.radio2 => 2,
            _ => 0,
        }
    }
}

/// One of the pair as the pages see it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Radio {
    pub name: String,
    pub id: Option<u32>,
    pub held: bool,
}

/// Where SO2R stands, for every page (each told its own radio's part: `to_pb`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub cfg: Config,
    pub radios: [Radio; 2],
    pub tx_focus: u8,
    pub rx: RxFocus,
    pub transmitting: u8,
    pub otrsp: bool,
    pub otrsp_port: u16,
    pub clients: u32,
    pub otrsp_error: String,
}

impl View {
    /// For a page with radio `mine` (its id) taken, or none.
    pub fn to_pb(&self, mine: Option<u32>) -> pb::So2rState {
        let me = match mine {
            Some(id) if self.cfg.on() && self.radios[0].id == Some(id) => 1,
            Some(id) if self.cfg.on() && self.radios[1].id == Some(id) => 2,
            _ => 0,
        };
        let (mute, pan) = match (me, self.rx.place(me.max(1))) {
            (0, _) => (false, 0.0),
            (_, Place::Muted) => (true, 0.0),
            (_, Place::Pan(p)) => (false, p),
        };
        pb::So2rState {
            enabled: self.cfg.on(),
            me: me as u32,
            radio1: self.radios[0].name.clone(),
            radio2: self.radios[1].name.clone(),
            radio1_held: self.radios[0].held,
            radio2_held: self.radios[1].held,
            tx_focus: self.tx_focus as u32,
            rx: self.rx.name().into(),
            transmitting: self.transmitting as u32,
            mute,
            pan,
            otrsp: self.otrsp,
            otrsp_port: self.otrsp_port as u32,
            otrsp_clients: self.clients,
            otrsp_error: self.otrsp_error.clone(),
            radio1_mac: self.cfg.radio1.clone(),
            radio2_mac: self.cfg.radio2.clone(),
            otrsp_on: self.cfg.otrsp,
        }
    }
}

pub struct So2r {
    db: Arc<station::Db>,
    cfg: Mutex<Config>,
    rx: Mutex<RxFocus>,
    board: Arc<engine::so2r::Shared>,
    radios: Mutex<[Radio; 2]>,
    state: watch::Sender<View>,
    /// OTRSP's address (None: off on the command line), whether it listens, its connections, why it can't.
    otrsp_addr: Option<SocketAddr>,
    listening: std::sync::atomic::AtomicBool,
    clients: AtomicU32,
    otrsp_error: Mutex<String>,
    /// Bumped when the settings change: OTRSP's listener and connections end if it's no longer to listen.
    generation: AtomicU64,
    changed: Notify,
}

impl So2r {
    pub fn new(db: Arc<station::Db>, board: Arc<engine::so2r::Shared>, otrsp_addr: Option<SocketAddr>) -> Arc<Self> {
        let cfg = db.setting(SETTING).and_then(|j| serde_json::from_str::<Config>(&j).ok()).unwrap_or_default();
        let (state, _) = watch::channel(View::default());
        board.set_on(cfg.on());
        let me = Arc::new(So2r {
            db,
            cfg: Mutex::new(cfg),
            rx: Mutex::new(RxFocus::default()),
            board,
            radios: Default::default(),
            state,
            otrsp_addr,
            listening: Default::default(),
            clients: AtomicU32::new(0),
            otrsp_error: Mutex::default(),
            generation: AtomicU64::new(0),
            changed: Notify::new(),
        });
        me.publish();
        me
    }

    /// Looking after the pair (and OTRSP) from now on.
    pub fn start(self: &Arc<Self>, station: Arc<station::Station>) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut t = tokio::time::interval(LOOK);
            loop {
                t.tick().await;
                me.look(&station);
            }
        });
        tokio::spawn(self.clone().listen());
    }

    pub fn subscribe(&self) -> watch::Receiver<View> {
        self.state.subscribe()
    }

    pub fn config(&self) -> Config {
        self.cfg.lock().clone()
    }

    pub fn set_config(&self, c: Config) {
        self.db.set_setting(SETTING, Some(&serde_json::to_string(&c).unwrap_or_default()));
        self.board.set_on(c.on());
        tracing::info!(
            "SO2R: {}",
            if c.on() {
                format!("on, radio 1 {}, radio 2 {}, OTRSP {}", c.radio1, c.radio2, if c.otrsp { "on" } else { "off" })
            } else {
                "off".into()
            }
        );
        *self.cfg.lock() = c;
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.changed.notify_waiters();
        self.publish();
    }

    /// A radio's MAC address changed: its place in the pair kept.
    pub fn mac_moved(&self, from: &str, to: &str) {
        let mut c = self.config();
        let mut any = false;
        for r in [&mut c.radio1, &mut c.radio2] {
            if r == from {
                *r = to.to_string();
                any = true;
            }
        }
        if any {
            self.set_config(c);
        }
    }

    /// The radios taken now: each engine told which of the pair it is (or none), the names and the transmitter
    /// read; the pages told of any change.
    pub fn look(&self, station: &station::Station) {
        let cfg = self.config();
        let held = station.held();
        for h in &held {
            h.engine.tx.so2r.set(cfg.seat(&h.mac));
        }
        let all = station.radios();
        let radio = |mac: &str| -> Radio {
            if mac.is_empty() {
                return Radio::default();
            }
            let e = all.iter().find(|r| station::mac_string(&r.mac) == mac);
            Radio {
                name: e.map_or_else(|| mac.to_string(), |r| r.name.clone()),
                id: e.map(|r| r.id),
                held: held.iter().any(|h| h.mac == mac),
            }
        };
        *self.radios.lock() = [radio(&cfg.radio1), radio(&cfg.radio2)];
        self.board.set_on(cfg.on());
        self.publish();
    }

    /// The pages told where it stands (if that changed).
    fn publish(&self) {
        let b = self.board.get();
        let cfg = self.config();
        let v = View {
            radios: self.radios.lock().clone(),
            tx_focus: b.focus,
            rx: *self.rx.lock(),
            transmitting: if cfg.on() { b.claim } else { 0 },
            otrsp: self.listening.load(Ordering::SeqCst),
            otrsp_port: self.otrsp_addr.map_or(0, |a| a.port()),
            clients: self.clients.load(Ordering::SeqCst),
            otrsp_error: self.otrsp_error.lock().clone(),
            cfg,
        };
        self.state.send_if_modified(|s| {
            let changed = *s != v;
            if changed {
                *s = v;
            }
            changed
        });
    }

    fn need_on(&self) -> Result<(), String> {
        if self.config().on() { Ok(()) } else { Err("SO2R isn't on (choose its two radios in the SO2R panel)".into()) }
    }

    /// TX focus to radio `n`: refused while the other transmits. Never keys.
    pub fn set_tx(&self, n: u8) -> Result<(), String> {
        self.need_on()?;
        let r = self.board.set_focus(n);
        if r.is_ok() {
            tracing::info!("SO2R: TX focus radio {n}");
        }
        self.publish();
        r
    }

    pub fn set_rx(&self, r: RxFocus) -> Result<(), String> {
        self.need_on()?;
        *self.rx.lock() = r;
        self.publish();
        Ok(())
    }

    fn should_listen(&self) -> bool {
        let c = self.config();
        self.otrsp_addr.is_some() && c.on() && c.otrsp
    }

    /// OTRSP: listening while SO2R is on with it switched on; closed (its connections too) when it's turned off.
    async fn listen(self: Arc<Self>) {
        loop {
            // (a change told, or looked at each second: a notice can come between the look and the wait)
            while !self.should_listen() {
                tokio::select! {
                    _ = self.changed.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }
            let Some(addr) = self.otrsp_addr else { return };
            let gen_ = self.generation.load(Ordering::SeqCst);
            let l = match tokio::net::TcpListener::bind(addr).await {
                Ok(l) => l,
                Err(e) => {
                    tracing::warn!("OTRSP: can't listen on {addr}: {e}");
                    *self.otrsp_error.lock() = format!("can't listen on {addr}: {e}");
                    self.publish();
                    tokio::select! {
                        _ = tokio::time::sleep(RETRY) => {}
                        _ = self.changed.notified() => {}
                    }
                    continue;
                }
            };
            tracing::info!("OTRSP: listening on {addr}");
            self.otrsp_error.lock().clear();
            self.listening.store(true, Ordering::SeqCst);
            self.publish();
            loop {
                tokio::select! {
                    a = l.accept() => {
                        let Ok((sock, peer)) = a else { continue };
                        if self.clients.load(Ordering::SeqCst) >= MAX_CLIENTS {
                            tracing::info!("OTRSP: {peer} refused ({MAX_CLIENTS} connected already)");
                            continue;
                        }
                        tokio::spawn(self.clone().serve(sock, peer, gen_));
                    }
                    _ = self.changed.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
                if !self.should_listen() || self.generation.load(Ordering::SeqCst) != gen_ {
                    break;
                }
            }
            drop(l);
            tracing::info!("OTRSP: stopped listening");
            self.listening.store(false, Ordering::SeqCst);
            self.publish();
        }
    }

    /// One contest program's connection, until it closes, floods, or the settings change.
    pub async fn serve<S>(self: Arc<Self>, mut sock: S, peer: SocketAddr, gen_: u64)
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        self.clients.fetch_add(1, Ordering::SeqCst);
        self.publish();
        tracing::info!("OTRSP: {peer} connected");
        let mut conn = otrsp::Conn::default();
        let mut buf = [0u8; 512];
        loop {
            let n = tokio::select! {
                r = sock.read(&mut buf) => match r { Ok(0) | Err(_) => break, Ok(n) => n },
                _ = self.changed.notified() => {
                    if self.generation.load(Ordering::SeqCst) != gen_ { break; }
                    continue;
                }
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    if self.generation.load(Ordering::SeqCst) != gen_ { break; }
                    continue;
                }
            };
            let (out, close) = conn.feed(&buf[..n], &*self);
            if !out.is_empty() && sock.write_all(&out).await.is_err() {
                break;
            }
            if close {
                break;
            }
        }
        tracing::info!("OTRSP: {peer} gone");
        self.clients.fetch_sub(1, Ordering::SeqCst);
        self.publish();
    }
}

impl otrsp::Focus for So2r {
    fn rx(&self) -> Option<RxFocus> {
        self.config().on().then(|| *self.rx.lock())
    }

    fn tx(&self) -> Option<u8> {
        self.config().on().then(|| self.board.get().focus)
    }

    fn set_rx(&self, r: RxFocus) -> Result<(), String> {
        So2r::set_rx(self, r)
    }

    fn set_tx(&self, n: u8) -> Result<(), String> {
        So2r::set_tx(self, n)
    }
}

fn may(app: &App, peer: SocketAddr, h: &HeaderMap) -> Result<(), Response> {
    if app.access.level(peer, h) < Level::Full || !access::same_origin(h) {
        return Err(
            (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "sign in to change SO2R" }))).into_response()
        );
    }
    Ok(())
}

/// GET /api/so2r: its settings.
pub async fn get(State(app): State<Arc<App>>) -> Response {
    Json(app.so2r.config()).into_response()
}

/// PUT /api/so2r: new settings (signed in).
pub async fn put(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(c): Json<Config>,
) -> Response {
    if let Err(r) = may(&app, peer, &h) {
        return r;
    }
    match c.clean() {
        Ok(c) => {
            app.so2r.set_config(c.clone());
            app.so2r.look(&app.station);
            Json(c).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
pub struct FocusReq {
    #[serde(default)]
    pub tx: Option<u8>,
    #[serde(default)]
    pub rx: Option<String>,
}

/// POST /api/so2r/focus {tx: 1|2} or {rx: "RX1S"}: as OTRSP's TX1 or RX1S (signed in). TX never keys.
pub async fn focus(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(f): Json<FocusReq>,
) -> Response {
    if let Err(r) = may(&app, peer, &h) {
        return r;
    }
    let r = match (f.tx, f.rx.as_deref()) {
        (Some(n), None) => app.so2r.set_tx(n),
        (None, Some(r)) => match RxFocus::from_name(r) {
            Some(r) => app.so2r.set_rx(r),
            None => Err(format!("\"{r}\" isn't one of RX1, RX2, RX1S, RX2S, RX1R, RX2R")),
        },
        _ => Err("tx (1 or 2) or rx, one of them".into()),
    };
    match r {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}
