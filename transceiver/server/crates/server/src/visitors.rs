//! Who uses the pages: an access log (a row a visit: a page with a session open, a sign-in that opened none, wrong
//! passwords; not every request), who is connected now, and the addresses kept out.
//!
//! An address is blocked from the log until it's unblocked: nothing is served to it, its connections are closed at once
//! (a transmission ends with its connection) and the sign-ins it used end. One that sends wrong passwords is blocked by
//! itself for a while, but only from signing in: others who share it (a home, a phone network) stay as they are.
//! This computer and private networks are never blocked, so the operator can't be shut out.
//!
//! An IPv6 address stands for its /64 network: a home has all of one, and its devices change address within it.

use crate::App;
use crate::access::{self, Access, Level};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use station::db::now_ms;
use station::visits::{Block, REFUSED, SESSION, SIGN_IN, Visit};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::watch;

/// Wrong passwords before an address waits, how long it waits, and how long they count against it.
pub const TRIES: u32 = 5;
pub const WAIT: Duration = Duration::from_secs(5 * 60);
const FORGET: Duration = Duration::from_secs(15 * 60);
/// A page that comes back within this goes on with its row.
const SAME_VISIT: Duration = Duration::from_secs(10 * 60);
/// How long the log goes back, and how many of each kind it keeps.
const KEEP: Duration = Duration::from_secs(90 * 24 * 3600);
const KEEP_ROWS: usize = 2000;
/// The WebSocket close code of a page that's blocked, or signed out by a new password (loaded again, it shows the
/// page that says it's blocked, or the sign-in).
pub const CLOSED_BLOCKED: u16 = 4403;

/// Why the server closed a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Off {
    /// Its address was blocked.
    Blocked,
    /// The password changed: it signs in again.
    SignedOut,
    /// Its sign-in was ended.
    Ended,
}

/// Put on a request by the port that only the tunnel uses: its `access::TUNNEL` header is the server's own.
#[derive(Clone, Copy)]
pub struct ByTunnel;

/// Who a request is from.
#[derive(Clone, Debug, PartialEq)]
pub struct Visitor {
    /// 0.0.0.0: not known (a proxy here that doesn't say).
    pub ip: IpAddr,
    pub tunnel: bool,
    pub country: String,
    pub agent: String,
}

impl Visitor {
    /// The address the connection is from; behind the tunnel or a proxy on this computer, the one they give. (Only
    /// from this computer is a header believed: anyone can write one. A proxy adds the address it saw last.)
    pub fn of(peer: SocketAddr, h: &HeaderMap) -> Visitor {
        let text = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::trim);
        let tunnel = peer.ip().to_canonical().is_loopback() && access::through_tunnel(h);
        let ip = client_ip(peer, h);
        let country = text("cf-ipcountry")
            .filter(|c| tunnel && c.len() == 2 && *c != "XX" && c.bytes().all(|b| b.is_ascii_alphanumeric()));
        let agent: String = h
            .get(header::USER_AGENT)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).chars().filter(|c| !c.is_control()).take(300).collect())
            .unwrap_or_default();
        Visitor { ip, tunnel, country: country.unwrap_or("").to_string(), agent }
    }
}

/// Who a request is from: the peer; or, from this computer, whom a proxy here (or the tunnel) says it forwards
/// (unknown, 0.0.0.0, when it doesn't say in a way this reads). Only a loopback peer's headers are read: nobody else's
/// say who they are.
pub fn client_ip(peer: SocketAddr, h: &HeaderMap) -> IpAddr {
    let text = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::trim);
    let peer = peer.ip().to_canonical();
    let unknown = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
    let given = |a: Option<&str>| a.and_then(|a| a.parse::<IpAddr>().ok()).map_or(unknown, |a| a.to_canonical());
    if !peer.is_loopback() {
        peer
    } else if access::through_tunnel(h) {
        given(text("cf-connecting-ip"))
    } else if let Some(v) = h.get_all("x-forwarded-for").iter().next_back() {
        given(v.to_str().ok().and_then(|v| v.rsplit(',').next()).map(str::trim))
    } else if h.contains_key("x-real-ip") {
        given(text("x-real-ip"))
    } else if h.contains_key("forwarded") {
        unknown
    } else {
        peer
    }
}

/// This computer, or a private network's (RFC 1918 and link-local; IPv6's unique local and link-local): never blocked.
pub fn private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => a.is_loopback() || a.segments()[0] & 0xfe00 == 0xfc00 || a.segments()[0] & 0xffc0 == 0xfe80,
    }
}

/// What an address is blocked by: itself, or an IPv6 one's network.
pub fn net(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(a) => Ipv6Addr::from_bits(a.to_bits() >> 64 << 64).into(),
        a => a,
    }
}

/// The same, as it's shown.
fn net_text(net: IpAddr) -> String {
    if net.is_ipv6() { format!("{net}/64") } else { net.to_string() }
}

/// A password tried.
#[derive(Debug, PartialEq)]
pub enum Tried {
    Right,
    Wrong,
    /// Not looked at (or the last one allowed was wrong): the address waits this many seconds.
    Wait(u64),
}

struct Live {
    who: Visitor,
    /// The saved session of a page that receives, since when, and its row in the log.
    session: Option<(String, i64)>,
    row: i64,
    full: bool,
    /// From this computer (the operator, who changes the password: not signed out by it).
    local: bool,
    /// What it's signed in by (`Access::sign_ins`), if by a cookie.
    by: Vec<String>,
    off: watch::Sender<Option<Off>>,
}

/// Someone connected to a session now.
pub struct Connected {
    /// The connection's.
    pub id: u64,
    /// From this computer; else what it's signed in by, if it is.
    pub local: bool,
    pub by: Vec<String>,
    pub session_id: String,
    pub who: Visitor,
    pub since_ms: i64,
}

pub struct Visitors {
    db: Arc<station::Db>,
    live: Mutex<HashMap<u64, Live>>,
    blocks: Mutex<HashMap<IpAddr, Block>>,
    /// Wrong passwords by address, and when the last was (ms).
    tries: Mutex<HashMap<IpAddr, (u32, i64)>>,
    next: AtomicU64,
    /// Counts the password's changes (each signs out everyone but this computer).
    signed_out: AtomicU64,
}

impl Visitors {
    pub fn new(db: Arc<station::Db>) -> Arc<Visitors> {
        let blocks = db.blocks().into_iter().filter_map(|b| Some((b.net.parse().ok()?, b))).collect();
        Arc::new(Visitors {
            db,
            live: Mutex::default(),
            blocks: Mutex::new(blocks),
            tries: Mutex::default(),
            next: AtomicU64::new(1),
            signed_out: AtomicU64::new(0),
        })
    }

    /// Blocked by the operator.
    pub fn blocked(&self, ip: IpAddr) -> bool {
        self.blocks.lock().get(&net(ip)).is_some_and(|b| b.until_ms == 0)
    }

    /// How long an address waits after wrong passwords, s.
    fn waits(&self, ip: IpAddr, now: i64) -> Option<u64> {
        self.blocks
            .lock()
            .get(&net(ip))
            .filter(|b| b.until_ms > now)
            .map(|b| ((b.until_ms - now) as u64).div_ceil(1000))
    }

    /// Try a password: not while its address waits; after enough wrong ones, it does.
    pub fn attempt(&self, who: &Visitor, now: i64, right: impl FnOnce() -> bool) -> Tried {
        // (held throughout: any number at once are still counted one by one)
        let mut t = self.tries.lock();
        if let Some(s) = self.waits(who.ip, now) {
            return Tried::Wait(s);
        }
        t.retain(|_, (_, at)| now - *at < FORGET.as_millis() as i64);
        let key = net(who.ip);
        if right() {
            t.remove(&key);
            return Tried::Right;
        }
        let e = t.entry(key).or_insert((0, now));
        *e = (e.0 + 1, now);
        let n = e.0;
        let was =
            self.db.visit_recent(REFUSED, &who.ip.to_string(), &who.agent, "", now - FORGET.as_millis() as i64, &[]);
        match was {
            Some(v) => self.db.visit_update(&Visit { end_ms: now, count: v.count + 1, ..v }),
            None => {
                self.db.visit_add(&Visit { kind: REFUSED.into(), start_ms: now, end_ms: now, count: 1, ..row(who) });
            }
        }
        if n < TRIES || private(who.ip) {
            return Tried::Wrong;
        }
        let b = Block { net: key.to_string(), at_ms: now, until_ms: now + WAIT.as_millis() as i64 };
        self.db.block_put(&b);
        self.blocks.lock().insert(key, b);
        tracing::warn!(
            "access: {}: {n} wrong passwords: no sign-in from it for {} minutes",
            net_text(key),
            WAIT.as_secs() / 60
        );
        Tried::Wait(WAIT.as_secs())
    }

    /// Signed in with the password (a row of its own only until it opens a session).
    pub fn signed_in(&self, who: &Visitor) {
        let now = now_ms();
        tracing::info!("access: {} signed in{}", who.ip, if who.tunnel { " (internet link)" } else { "" });
        match self.db.visit_recent(
            SIGN_IN,
            &who.ip.to_string(),
            &who.agent,
            "",
            now - SAME_VISIT.as_millis() as i64,
            &[],
        ) {
            Some(v) => self.db.visit_update(&Visit { end_ms: now, count: v.count + 1, ..v }),
            None => {
                self.db.visit_add(&Visit {
                    kind: SIGN_IN.into(),
                    full: true,
                    start_ms: now,
                    end_ms: now,
                    count: 1,
                    ..row(who)
                });
            }
        }
    }

    /// What [`open`](Self::open) is given: taken before the request's sign-in is looked at.
    pub fn generation(&self) -> u64 {
        self.signed_out.load(Ordering::SeqCst)
    }

    /// A connection opened: until what's returned is dropped. `generation`: [`generation`](Self::generation) before
    /// its sign-in was looked at (a password changed since then signs it out).
    /// `by`: the sign-ins it came with, and where they're looked up (still holding?).
    pub fn open(
        self: &Arc<Self>,
        who: Visitor,
        full: bool,
        local: bool,
        generation: u64,
        by: Option<(Vec<String>, &Access)>,
    ) -> Here {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let ip = who.ip;
        let (off, rx) = watch::channel(None);
        {
            let mut live = self.live.lock();
            let key = by.as_ref().map(|(k, _)| k.clone()).unwrap_or_default();
            live.insert(id, Live { who, session: None, row: 0, full, local, by: key, off: off.clone() });
            // (a password changed between its request and now: signed in with the old one, or none)
            if !local && self.signed_out.load(Ordering::SeqCst) != generation {
                let _ = off.send(Some(Off::SignedOut));
            }
        }
        // (its sign-in ended between: here first, then look, as below)
        if by.is_some_and(|(k, a)| !k.is_empty() && !k.iter().any(|k| a.holds(k))) && !local {
            let _ = off.send(Some(Off::Ended));
        }
        // (blocked between its request and now: a block closes what's here, so here first, then look)
        if self.blocked(ip) {
            let _ = off.send(Some(Off::Blocked));
        }
        Here { v: self.clone(), id, off: rx }
    }

    /// The password changed: every connection but this computer's own closes, and its page signs in again. How many.
    pub fn sign_out(&self) -> usize {
        let live = self.live.lock();
        self.signed_out.fetch_add(1, Ordering::SeqCst);
        let n = live.values().filter(|l| !l.local).map(|l| l.off.send(Some(Off::SignedOut))).count();
        tracing::info!("access: the password changed: {n} connection(s) from elsewhere closed, to sign in again");
        n
    }

    /// What the connection `id` is signed in by; nothing: it has gone, is this computer's, or hasn't signed in.
    fn signed_by(&self, id: u64) -> Vec<String> {
        self.live.lock().get(&id).filter(|l| !l.local).map(|l| l.by.clone()).unwrap_or_default()
    }

    /// A browser signed in again: what's open by its old sign-ins is by the new one from now.
    pub fn renewed(&self, old: &[String], new: Vec<String>) {
        for l in self.live.lock().values_mut().filter(|l| l.by.iter().any(|k| old.contains(k))) {
            l.by = new.clone();
        }
    }

    /// A sign-in ended (`Access::end`): its connections close. How many.
    pub fn end(&self, by: &str) -> usize {
        let live = self.live.lock();
        live.values().filter(|l| !l.local && l.by.iter().any(|k| k == by)).map(|l| l.off.send(Some(Off::Ended))).count()
    }

    /// The page on connection `id` runs this session: its row in the log.
    fn runs(&self, id: u64, session_id: &str, name: &str) {
        let now = now_ms();
        let mut live = self.live.lock();
        let taken: Vec<i64> = live.values().map(|l| l.row).collect();
        let Some(l) = live.get_mut(&id) else { return };
        let (ip, since) = (l.who.ip.to_string(), now - SAME_VISIT.as_millis() as i64);
        // The same page back again, or the sign-in before it; else a new one.
        let signed = self.db.visit_recent(SIGN_IN, &ip, &l.who.agent, "", since, &taken);
        let was = match self.db.visit_recent(SESSION, &ip, &l.who.agent, session_id, since, &taken) {
            Some(v) => {
                if let Some(s) = signed {
                    self.db.visit_remove(s.id);
                }
                Some(Visit { count: v.count + 1, ..v })
            }
            None => signed.map(|v| Visit { count: 1, ..v }),
        };
        l.row = match was {
            Some(v) => {
                self.db.visit_update(&Visit {
                    kind: SESSION.into(),
                    full: l.full,
                    session_id: session_id.into(),
                    session: name.into(),
                    end_ms: now,
                    ..v
                });
                v.id
            }
            None => self.db.visit_add(&Visit {
                kind: SESSION.into(),
                full: l.full,
                session_id: session_id.into(),
                session: name.into(),
                start_ms: now,
                end_ms: now,
                count: 1,
                ..row(&l.who)
            }),
        };
        l.session = Some((session_id.into(), now));
    }

    /// Every page with a session open now, the longest there first.
    pub fn connected(&self) -> Vec<Connected> {
        let live = self.live.lock();
        let mut v: Vec<_> = live
            .iter()
            .filter_map(|(n, l)| {
                l.session.as_ref().map(|(id, since)| Connected {
                    id: *n,
                    local: l.local,
                    by: l.by.clone(),
                    session_id: id.clone(),
                    who: l.who.clone(),
                    since_ms: *since,
                })
            })
            .collect();
        v.sort_by_key(|c| c.since_ms);
        v
    }

    fn rows_live(&self) -> Vec<i64> {
        self.live.lock().values().map(|l| l.row).filter(|r| *r != 0).collect()
    }

    /// Each minute: those here are still here (the log is right to a minute, however the server ends), and blocks
    /// that have run out go.
    pub fn tick(&self) {
        let now = now_ms();
        self.db.visits_seen(&self.rows_live(), now);
        self.blocks.lock().retain(|n, b| {
            let stays = b.until_ms == 0 || b.until_ms > now;
            if !stays {
                self.db.block_remove(&n.to_string());
            }
            stays
        });
    }

    pub fn trim(&self) {
        self.db.visits_trim(now_ms() - KEEP.as_millis() as i64, KEEP_ROWS);
    }

    /// Keep an address out, closing its connections: how many there were.
    pub fn block(&self, ip: IpAddr) -> Result<usize, &'static str> {
        if private(ip) {
            return Err("this computer and private networks can’t be blocked");
        }
        if ip.is_unspecified() {
            return Err("that address isn’t known");
        }
        let key = net(ip);
        let b = Block { net: key.to_string(), at_ms: now_ms(), until_ms: 0 };
        if !self.db.block_put(&b) {
            return Err("the block couldn’t be saved");
        }
        self.blocks.lock().insert(key, b);
        let n =
            self.live.lock().values().filter(|l| net(l.who.ip) == key).map(|l| l.off.send(Some(Off::Blocked))).count();
        tracing::warn!("access: {} blocked ({n} connection(s) closed)", net_text(key));
        Ok(n)
    }

    pub fn unblock(&self, ip: IpAddr) {
        let key = net(ip);
        self.tries.lock().remove(&key);
        self.blocks.lock().remove(&key);
        self.db.block_remove(&key.to_string());
        tracing::info!("access: {} unblocked", net_text(key));
    }
}

fn row(who: &Visitor) -> Visit {
    Visit {
        ip: who.ip.to_string(),
        country: who.country.clone(),
        agent: who.agent.clone(),
        tunnel: who.tunnel,
        ..Default::default()
    }
}

/// A connection, while it's open.
pub struct Here {
    v: Arc<Visitors>,
    id: u64,
    off: watch::Receiver<Option<Off>>,
}

impl Here {
    pub fn runs(&self, session_id: &str, name: &str) {
        self.v.runs(self.id, session_id, name);
    }

    /// Closed by the server: blocked, or signed out.
    pub fn is_shut(&self) -> bool {
        self.off.borrow().is_some()
    }

    /// When its address is blocked, or the password changes (never, else).
    pub fn shut(&self) -> impl Future<Output = ()> + Send + use<> {
        let mut off = self.off.clone();
        async move {
            if off.wait_for(Option::is_some).await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    /// The same a little later: for one that doesn't go by itself (a page that takes nothing more holds it up).
    pub fn shut_for(&self, d: Duration) -> impl Future<Output = ()> + Send + use<> {
        let b = self.shut();
        async move {
            b.await;
            tokio::time::sleep(d).await;
        }
    }

    /// How it's closed, once shut.
    pub fn closed(&self) -> axum::extract::ws::Message {
        let reason = match *self.off.borrow() {
            Some(Off::SignedOut) => "the password changed: sign in again",
            Some(Off::Ended) => "signed out: sign in again",
            _ => "this address is blocked",
        };
        axum::extract::ws::Message::Close(Some(axum::extract::ws::CloseFrame {
            code: CLOSED_BLOCKED,
            reason: reason.into(),
        }))
    }
}

impl Drop for Here {
    fn drop(&mut self) {
        let l = self.v.live.lock().remove(&self.id);
        if let Some(row) = l.map(|l| l.row).filter(|r| *r != 0) {
            self.v.db.visits_seen(&[row], now_ms());
        }
    }
}

const BLOCKED_PAGE: &str = "<!DOCTYPE html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><meta name=\"color-scheme\" content=\"dark\"><title>Blocked</title>\
<body style=\"margin:0;min-height:100vh;display:grid;place-content:center;text-align:center;background:#0b0d0f;color:#c8ced3;font:15px/22px system-ui,sans-serif\">\
<h1 style=\"font-size:20px;color:#fff\">This address is blocked</h1><p>The operator of this server has blocked it.</p></body></html>";

/// What a visitor from the internet may ask for before signing in: the page itself, and what it signs in with.
fn open_to_all(path: &str) -> bool {
    matches!(path, "/api/info" | "/api/login" | "/api/logout") || !(path.starts_with("/api") || path.starts_with("/ws"))
}

/// Before every request, on every port: nothing for a blocked address; a password sent with it (`Authorization`) is
/// tried as one typed is; and through the tunnel, nothing but the page before signing in (before any of it is read).
pub async fn guard(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut r: Request,
    next: Next,
) -> Response {
    let tunnel = r.extensions().get::<ByTunnel>().is_some();
    if !tunnel {
        r.headers_mut().remove(access::TUNNEL);
    }
    let who = Visitor::of(peer, r.headers());
    if app.visitors.blocked(who.ip) {
        let page = [(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")];
        return (StatusCode::FORBIDDEN, page, BLOCKED_PAGE).into_response();
    }
    if app.access.has_token() && access::bearer(r.headers()).is_some() && !access::is_local(peer, r.headers()) {
        let h = r.headers().clone();
        match attempt(&app, &who, || app.access.bearer_right(&h)).await {
            Tried::Right => {}
            Tried::Wrong => return (StatusCode::UNAUTHORIZED, "that isn't this server's password").into_response(),
            Tried::Wait(s) => return wait(s),
        }
    }
    if tunnel && !open_to_all(r.uri().path()) && app.access.level(peer, r.headers()) < Level::Full {
        return (StatusCode::FORBIDDEN, "sign in to use this server").into_response();
    }
    next.run(r).await
}

/// A password tried from anywhere: from outside, one at a time, and a wrong one holds up the next.
pub async fn attempt(app: &App, who: &Visitor, right: impl FnOnce() -> bool) -> Tried {
    let _one = if private(who.ip) { None } else { Some(app.trying.lock().await) };
    let t = app.visitors.attempt(who, now_ms(), right);
    if t == Tried::Wrong {
        tokio::time::sleep(Duration::from_millis(750)).await;
    }
    t
}

pub fn wait(s: u64) -> Response {
    (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, s.to_string())], "too many wrong passwords").into_response()
}

/// To a sign-in by a one-time link (`Access::trusted`).
pub const UNTRUSTED: &str = "only the server’s own computer, or a device signed in with the password, can do that";

pub mod api {
    use super::*;
    use axum::Json;
    use serde_json::json;

    fn refused() -> Response {
        (StatusCode::FORBIDDEN, Json(json!({ "error": "sign in to see who uses this server" }))).into_response()
    }

    fn untrusted() -> Response {
        (StatusCode::FORBIDDEN, Json(json!({ "error": super::UNTRUSTED }))).into_response()
    }

    fn answer(app: &App, you: IpAddr) -> Response {
        let v = &app.visitors;
        let live = v.rows_live();
        let parsed = |ip: &str| ip.parse::<IpAddr>().unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        let visits: Vec<_> = app
            .station
            .db()
            .visits(500)
            .into_iter()
            .map(|r| {
                let ip = parsed(&r.ip);
                json!({
                    "id": r.id, "kind": r.kind, "ip": r.ip, "country": r.country, "agent": r.agent, "tunnel": r.tunnel,
                    "full": r.full, "session": r.session, "start_ms": r.start_ms, "end_ms": r.end_ms, "count": r.count,
                    "live": live.contains(&r.id),
                    "you": net(ip) == net(you),
                    "blocked": v.blocked(ip),
                    "can_block": !private(ip) && !ip.is_unspecified() && net(ip) != net(you),
                })
            })
            .collect();
        let now = now_ms();
        let mut blocks: Vec<_> = v
            .blocks
            .lock()
            .iter()
            .filter(|(_, b)| b.until_ms == 0 || b.until_ms > now)
            .map(|(n, b)| (*n, b.clone()))
            .collect();
        blocks.sort_by_key(|(_, b)| -b.at_ms);
        let blocks: Vec<_> = blocks
            .into_iter()
            .map(|(n, b)| json!({ "ip": b.net, "net": net_text(n), "at_ms": b.at_ms, "until_ms": b.until_ms }))
            .collect();
        ([(header::CACHE_CONTROL, "no-store")], Json(json!({ "now_ms": now, "visits": visits, "blocks": blocks })))
            .into_response()
    }

    /// `GET /api/access`: the visits, newest first, and the addresses blocked (full access only).
    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if app.access.level(peer, &h) < Level::Full {
            return refused();
        }
        answer(&app, Visitor::of(peer, &h).ip)
    }

    /// `DELETE /api/connected/{id}`: who has that connection (`sessions::list`) signed out, on every page of theirs at
    /// once; they come back only by signing in again (the password, or a new one-time link).
    pub async fn kick(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        axum::extract::Path(id): axum::extract::Path<u64>,
    ) -> Response {
        if !app.access.trusted(peer, &h) {
            return untrusted();
        }
        let conflict = |e: &str| (StatusCode::CONFLICT, Json(json!({ "error": e }))).into_response();
        let by = app.visitors.signed_by(id);
        if by.is_empty() {
            return conflict("they’ve gone, or never signed in");
        }
        if app.access.sign_ins(&h).iter().any(|k| by.contains(k)) {
            return conflict("that’s you: sign out instead");
        }
        by.iter().for_each(|k| app.access.end(k));
        let n: usize = by.iter().map(|k| app.visitors.end(k)).sum();
        tracing::info!("access: a visitor signed out by the operator ({n} connection(s) closed)");
        StatusCode::NO_CONTENT.into_response()
    }

    #[derive(serde::Deserialize)]
    pub struct Put {
        ip: IpAddr,
        blocked: bool,
    }

    /// `PUT /api/access {ip, blocked}`: keep an address out, or let it in again. Answers as `GET` does.
    pub async fn put(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(p): Json<Put>,
    ) -> Response {
        if !app.access.trusted(peer, &h) {
            return untrusted();
        }
        let you = Visitor::of(peer, &h).ip;
        if !p.blocked {
            app.visitors.unblock(p.ip);
            return answer(&app, you);
        }
        if net(p.ip) == net(you) && !private(you) {
            return (StatusCode::CONFLICT, Json(json!({ "error": "that’s the address you’re connected from" })))
                .into_response();
        }
        match app.visitors.block(p.ip) {
            Ok(_) => {
                // (what it signed in with goes too, though it may come back from another address)
                app.access.forget(net(p.ip), &h);
                answer(&app, you)
            }
            Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn hm(kv: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in kv {
            h.append(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }
    fn who(ip: &str) -> Visitor {
        Visitor { ip: ip.parse().unwrap(), tunnel: false, country: String::new(), agent: "B".into() }
    }
    fn new() -> Arc<Visitors> {
        Visitors::new(Arc::new(station::Db::memory()))
    }

    #[test]
    fn whose_address_it_is() {
        let of = |peer: &str, kv: &[(&'static str, &str)]| Visitor::of(peer.parse().unwrap(), &hm(kv)).ip.to_string();
        assert_eq!(of("192.168.9.20:5", &[]), "192.168.9.20");
        assert_eq!(of("[::ffff:203.0.113.9]:5", &[]), "203.0.113.9");
        assert_eq!(of("127.0.0.1:5", &[]), "127.0.0.1");
        let tunnel = [
            (access::TUNNEL, "1"),
            ("cf-connecting-ip", "203.0.113.9"),
            ("cf-ipcountry", "GB"),
            ("x-forwarded-for", "10.0.0.1"),
            ("user-agent", "B"),
        ];
        assert_eq!(of("127.0.0.1:5", &tunnel), "203.0.113.9");
        let v = Visitor::of("127.0.0.1:5".parse().unwrap(), &hm(&tunnel));
        assert!(v.tunnel && v.country == "GB");
        // Nobody elsewhere is believed about it; a proxy here is, about the last it added.
        assert_eq!(of("198.51.100.7:5", &tunnel), "198.51.100.7");
        assert!(!Visitor::of("198.51.100.7:5".parse().unwrap(), &hm(&tunnel)).tunnel);
        assert_eq!(of("127.0.0.1:5", &[("x-forwarded-for", "127.0.0.1, 203.0.113.9")]), "203.0.113.9");
        assert_eq!(
            of("127.0.0.1:5", &[("x-forwarded-for", "127.0.0.1"), ("x-forwarded-for", "203.0.113.8")]),
            "203.0.113.8"
        );
        assert_eq!(of("127.0.0.1:5", &[("x-real-ip", "203.0.113.9")]), "203.0.113.9");
        // Not said: not this computer.
        for kv in [[("forwarded", "for=x")], [("x-forwarded-for", "junk")], [(access::TUNNEL, "1")]] {
            assert_eq!(of("127.0.0.1:5", &kv), "0.0.0.0");
        }
    }

    #[test]
    fn this_computer_and_private_networks_are_never_blocked() {
        let v = new();
        for ip in [
            "127.0.0.1",
            "127.9.9.9",
            "::1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.1",
            "192.168.9.20",
            "169.254.1.1",
            "fd00::1",
            "fc00::1",
            "fe80::1",
            "febf::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(v.block(ip.parse().unwrap()).is_err(), "{ip}");
            for i in 0..20 {
                assert_eq!(v.attempt(&who(ip), i, || false), Tried::Wrong, "{ip}");
            }
        }
        assert!(v.block("0.0.0.0".parse().unwrap()).is_err());
        for ip in ["8.8.8.8", "172.32.0.1", "172.15.0.1", "192.169.0.1", "2001:db8::1", "fec0::1"] {
            assert!(v.block(ip.parse().unwrap()).is_ok(), "{ip}");
        }
    }

    #[test]
    fn wrong_passwords_block_signing_in_for_five_minutes() {
        let v = new();
        let a = who("203.0.113.9");
        let five = WAIT.as_millis() as i64;
        for i in 0..4 {
            assert_eq!(v.attempt(&a, i, || false), Tried::Wrong);
        }
        assert_eq!(v.attempt(&a, 4, || false), Tried::Wait(300));
        // Not even the right one, meanwhile, and it isn't looked at; nobody else waits.
        assert_eq!(v.attempt(&a, 1004, || panic!("looked at")), Tried::Wait(299));
        assert_eq!(v.attempt(&who("203.0.113.10"), 1004, || true), Tried::Right);
        // Only signing in is: its pages stay.
        assert!(!v.blocked(a.ip));
        // After it, one more wrong one is enough; a right one clears it all.
        assert_eq!(v.attempt(&a, 4 + five, || false), Tried::Wait(300));
        assert_eq!(v.attempt(&a, 5 + 2 * five, || true), Tried::Right);
        assert_eq!(v.attempt(&a, 6 + 2 * five, || false), Tried::Wrong);
        // One row in the log, with how many.
        let rows = v.db.visits(10);
        assert_eq!((rows.len(), rows[0].kind.as_str(), rows[0].count), (1, REFUSED, 7));
    }

    #[test]
    fn unblocked_at_once_and_an_ipv6_home_is_one() {
        let v = new();
        for i in 0..5u32 {
            let t = v.attempt(&who(&format!("2001:db8:1:2::{i}")), 0, || false);
            assert_eq!(t == Tried::Wait(300), i == 4);
        }
        v.unblock("2001:db8:1:2::77".parse().unwrap());
        assert_eq!(v.attempt(&who("2001:db8:1:2::9"), 1, || false), Tried::Wrong);
        v.block("2001:db8:1:2::9".parse().unwrap()).unwrap();
        assert!(v.blocked("2001:db8:1:2:aaaa::1".parse().unwrap()) && !v.blocked("2001:db8:1:3::9".parse().unwrap()));
    }

    #[tokio::test]
    async fn a_new_password_closes_every_connection_but_this_computers() {
        let v = new();
        let g = v.generation();
        let (net, inet, here) = (
            v.open(who("192.168.9.20"), true, false, g, None),
            v.open(who("203.0.113.9"), true, false, g, None),
            v.open(who("127.0.0.1"), true, true, g, None),
        );
        let (a, b, c) = (net.shut(), inet.shut(), here.shut());
        // One whose sign-in was looked at before the change, opened after it.
        let late = g;
        assert_eq!(v.sign_out(), 2);
        let t = Duration::from_secs(1);
        tokio::time::timeout(t, a).await.expect("closed");
        tokio::time::timeout(t, b).await.expect("closed");
        assert!(tokio::time::timeout(Duration::from_millis(50), c).await.is_err(), "this computer's stays");
        let reason = |h: &Here| match h.closed() {
            axum::extract::ws::Message::Close(Some(f)) => (f.code, f.reason.to_string()),
            m => panic!("{m:?}"),
        };
        assert_eq!(reason(&net), (CLOSED_BLOCKED, "the password changed: sign in again".into()));
        assert!(v.open(who("192.168.9.21"), true, false, late, None).is_shut());
        assert!(!v.open(who("127.0.0.1"), true, true, late, None).is_shut());
        // Signed in since: it stays.
        assert!(!v.open(who("192.168.9.21"), true, false, v.generation(), None).is_shut());
        // Its sign-in ended: every connection by it, and one that was on its way in; no other's.
        let a = Access::new(Some("s3cret".into()), false);
        let cookie = |id: &str| hm(&[("cookie", &format!("{}={id}", access::COOKIE))]);
        let [one, two] = [0, 1].map(|_| a.sign_ins(&cookie(&a.login("s3cret").unwrap())).remove(0));
        let open =
            |k: &String, local| v.open(who("192.168.9.21"), true, local, v.generation(), Some((vec![k.clone()], &a)));
        let (rx, tx, other, here) = (open(&one, false), open(&one, false), open(&two, false), open(&one, true));
        assert!([&rx, &tx, &other, &here].iter().all(|h| !h.is_shut()));
        assert_eq!((v.signed_by(rx.id), v.signed_by(here.id)), (vec![one.clone()], vec![]));
        a.end(&one);
        assert_eq!(v.end(&one), 2);
        assert_eq!([&rx, &tx, &other, &here].map(|h| h.is_shut()), [true, true, false, false]);
        assert_eq!(reason(&tx), (CLOSED_BLOCKED, "signed out: sign in again".into()));
        assert!(open(&one, false).is_shut() && !open(&two, false).is_shut());
        // Signed in again meanwhile: what's open is by the new one, and goes with it.
        let three = a.sign_ins(&cookie(&a.login("s3cret").unwrap())).remove(0);
        v.renewed(std::slice::from_ref(&two), vec![three.clone()]);
        assert_eq!((v.end(&two), other.is_shut()), (0, false));
        assert_eq!((v.end(&three), other.is_shut()), (1, true));
        // A block says so.
        let d = v.open(who("203.0.113.10"), true, false, v.generation(), None);
        v.block("203.0.113.10".parse().unwrap()).unwrap();
        assert_eq!(reason(&d), (CLOSED_BLOCKED, "this address is blocked".into()));
    }

    #[tokio::test]
    async fn a_block_closes_what_is_open_and_lasts() {
        let v = new();
        let (a, b) =
            (v.open(who("203.0.113.9"), true, false, 0, None), v.open(who("192.168.9.20"), true, false, 0, None));
        let (cut, stays) = (a.shut(), b.shut());
        assert_eq!(v.block("203.0.113.9".parse().unwrap()), Ok(1));
        tokio::time::timeout(Duration::from_secs(1), cut).await.expect("closed");
        assert!(tokio::time::timeout(Duration::from_millis(50), stays).await.is_err());
        // One that was on its way in meanwhile.
        tokio::time::timeout(Duration::from_secs(1), v.open(who("203.0.113.9"), true, false, 0, None).shut())
            .await
            .expect("closed");
        // The server started again.
        let w = Visitors::new(v.db.clone());
        assert!(w.blocked("203.0.113.9".parse().unwrap()));
        w.tick();
        assert!(w.blocked("203.0.113.9".parse().unwrap()));
        w.unblock("203.0.113.9".parse().unwrap());
        assert!(!w.blocked("203.0.113.9".parse().unwrap()) && Visitors::new(v.db.clone()).blocks.lock().is_empty());
    }

    #[test]
    fn a_visit_is_one_row() {
        let v = new();
        let rows = || v.db.visits(10).into_iter().map(|r| (r.kind, r.session, r.count)).collect::<Vec<_>>();
        let row = |k: &str, s: &str, n| (k.to_string(), s.to_string(), n);
        v.signed_in(&who("203.0.113.9"));
        assert_eq!(rows(), [row(SIGN_IN, "", 1)]);
        // The session it opens is the same visit, and so is coming back to it.
        let a = v.open(who("203.0.113.9"), true, false, 0, None);
        assert!(v.connected().is_empty());
        a.runs("s1", "Home");
        assert_eq!(rows(), [row(SESSION, "Home", 1)]);
        drop(a);
        let a = v.open(who("203.0.113.9"), true, false, 0, None);
        a.runs("s1", "Home");
        assert_eq!(rows(), [row(SESSION, "Home", 2)]);
        // (having signed in again on the way, too)
        drop(a);
        v.signed_in(&who("203.0.113.9"));
        let a = v.open(who("203.0.113.9"), true, false, 0, None);
        a.runs("s1", "Home");
        assert_eq!(rows(), [row(SESSION, "Home", 3)]);
        // A second page beside it is another.
        let b = v.open(who("203.0.113.9"), true, false, 0, None);
        b.runs("s1", "Home");
        assert_eq!(rows().len(), 2);
        assert_eq!(v.connected().iter().map(|c| c.session_id.as_str()).collect::<Vec<_>>(), ["s1", "s1"]);
        drop((a, b));
        assert!(v.connected().is_empty() && v.rows_live().is_empty());
    }

    #[test]
    fn before_signing_in_only_the_page() {
        for p in ["/", "/assets/index-x.js", "/api/info", "/api/login", "/api/logout"] {
            assert!(open_to_all(p), "{p}");
        }
        for p in [
            "/api/sessions",
            "/api/info/",
            "/api/infox",
            "/api",
            "/api/log/import",
            "/ws/rx",
            "/ws/tx",
            "/api/tunnel",
            "/api/access",
        ] {
            assert!(!open_to_all(p), "{p}");
        }
    }
}
