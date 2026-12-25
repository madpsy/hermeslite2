//! Saved sessions over HTTP: the list a page shows when it loads, a session's state (everything the page remembers),
//! its changes as the page makes them, and its blobs (voice keyer messages, recordings, SSTV pictures). The browser keeps nothing.
//!
//! A session is also who the page is: its name is the user that takes a radio, so a page that picks the session
//! another browser is using joins that radio.
//!
//! - `GET /api/sessions`: the list (with the radio each one holds, if any).
//! - `POST /api/sessions` `{name, data?, copy?}`: a new one (`data`: its state to start with; `copy`: another's).
//! - `GET /api/sessions/{id}`: `{id, name, data}`. `PATCH` `{set, del}`: changes. `DELETE`: removed.
//! - `PUT /api/sessions/{id}/name` `{name}`: renamed. `PUT …/station` `{call, locator}`: its station changed.
//! - `GET|PUT /api/sessions/{id}/wsjtx-udp` `{on, host, port, id, accept, transmit}`: its WSJT-X UDP messages (`PUT`: only a page
//!   that may transmit; the id no other session's).
//!
//! Every session is a station: its callsign and locator (`station` in the list) are kept in its state under
//! `STATION_KEY`, as the page writes them; a new one needs both.
//! - `GET /api/sessions/{id}/blobs/{store}`: `[{key, meta, bytes}]`; `GET|PUT|DELETE …/{store}/{key}` (`PUT`: the
//!   bytes, with `?meta=` the page's description of them).

use crate::App;
use crate::access::{self, Level};
use axum::Json;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::Arc;

fn allowed(app: &App, peer: SocketAddr, h: &HeaderMap) -> bool {
    app.access.level(peer, h) >= Level::Listen && access::same_origin(h)
}

fn refused() -> Response {
    (StatusCode::FORBIDDEN, "sign in to use this server").into_response()
}

fn bad(status: StatusCode, e: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": e.into() }))).into_response()
}

/// The session state's key for the station (the page's `engine/station.ts`): `{"call", "locator"}`.
const STATION_KEY: &str = "hl2trx.station";

/// A session's station: (call, locator), "" where unset; the locator the one its WSJT-X UDP program gave it, if it
/// did (a station on the move).
pub(crate) fn station_of(app: &App, id: &str) -> (String, String) {
    let (call, own) = station_kept(app, id);
    let locator = app.reporting.udp.locator(id, &own).unwrap_or(own);
    (call, locator)
}

/// A session's station as kept.
fn station_kept(app: &App, id: &str) -> (String, String) {
    let v: serde_json::Value =
        app.station.db().session_value(id, STATION_KEY).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    let get = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    (get("call"), get("locator"))
}

/// How the session's reporting is going (its station's PSK Reporter spots, WSPRnet's uploads).
pub async fn reporting(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    if app.station.db().session(&id).is_none() {
        return bad(StatusCode::NOT_FOUND, "no such session");
    }
    let (call, locator) = station_of(&app, &id);
    Json(app.reporting.status(&call, &locator)).into_response()
}

/// A decoder's cycle from a page on session `id` (its radio's antenna given), reported for the session's station as
/// its settings say. The station's own calls never go anywhere: its call, and every session's station call on this
/// server (they're all this operator's).
pub(crate) fn report_cycle(app: &App, id: &str, antenna: String, d: wire::pb::DigiSpots) {
    let (call, locator) = station_of(app, id);
    // (the session's settings, then the decoder's own choice)
    let (psk, wsprnet) =
        crate::report::settings(app.station.db().session_value(id, crate::report::SETTINGS_KEY).as_deref());
    let (psk, wsprnet) = (psk && !d.no_psk, wsprnet && !d.no_wsprnet);
    let receiver = d.receiver_id;
    let c = crate::report::Cycle {
        mode: d.mode,
        dial_hz: d.dial_hz,
        period_ms: d.period_ms,
        ft: d
            .ft
            .into_iter()
            .map(|h| crate::report::FtHeard {
                snr: h.snr,
                dt: h.dt,
                freq: h.freq,
                message: h.message,
                low_confidence: h.low_confidence,
                ap: h.ap.min(9) as u8,
            })
            .collect(),
        wspr: d.wspr,
    };
    // (every decode to the session's WSJT-X UDP listener, if it has one: no station needed)
    // (but not the skimmer's, on bands the radio isn't on)
    // (nor JTTY's: WSJT-X sends JTTY's messages to no UDP listener; nor JS8's, which it has none of)
    if !d.skimmer && c.mode != "JTTY" && c.mode != "JS8" {
        app.reporting.udp.cycle(id, receiver, &c, &call, &locator);
    }
    // (and to the session's ALL.TXT, if it keeps one)
    if !d.skimmer {
        crate::ftfiles::cycle(app, id, &c, &call);
    }
    // (and to MQTT, if it publishes decodes)
    if crate::mqtt::published(&c.mode, d.no_psk) {
        app.mqtt.decodes(&c, d.skimmer);
    }
    if call.is_empty() || !(psk || wsprnet) {
        return;
    }
    let others: Vec<String> = app.station.db().sessions().iter().map(|s| station_of(app, &s.id).0).collect();
    let mut own: Vec<&str> = vec![call.as_str()];
    own.extend(others.iter().map(String::as_str));
    let st =
        crate::report::Station { own: crate::report::calls::OwnCalls::new(&own), call, locator, antenna, psk, wsprnet };
    app.reporting.submit(&st, &c);
}

// ---- WSJT-X UDP: a session's setting, written only here (its id checked against every other session's) ----

use crate::report::wsjtx;

/// Ids checked and written one at a time (two pages saving at once can't both take one).
static UDP_IDS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn udp_config(app: &App, id: &str) -> wsjtx::Config {
    wsjtx::Config::parse(app.station.db().session_value(id, wsjtx::SETTINGS_KEY).as_deref())
}

/// Every session's WSJT-X UDP setting (the broadcasters follow them).
pub(crate) fn udp_configs(app: &App) -> Vec<(String, wsjtx::Config)> {
    app.station.db().sessions().into_iter().map(|s| (s.id.clone(), udp_config(app, &s.id))).collect()
}

/// The ids the other sessions have (`but`: this one's own left out), with their sessions' names.
fn udp_ids_but(app: &App, but: &str) -> Vec<(String, String)> {
    app.station
        .db()
        .sessions()
        .into_iter()
        .filter(|s| s.id != but)
        .map(|s| (udp_config(app, &s.id).id, s.name))
        .filter(|(i, _)| !i.is_empty())
        .collect()
}

#[derive(Deserialize)]
pub struct UdpSet {
    on: bool,
    host: String,
    port: u32,
    /// "": one made from the session's name.
    #[serde(default)]
    id: String,
    /// Requests taken from that program; and they may transmit.
    #[serde(default)]
    accept: bool,
    #[serde(default)]
    transmit: bool,
}

/// What the WSJT-X UDP requests need of the server: a session's over cut (the radio its user holds), its own locator.
pub(crate) fn hook_udp(app: &Arc<App>) {
    let (a, b) = (Arc::downgrade(app), Arc::downgrade(app));
    app.reporting.udp.hook(wsjtx::Hooks {
        halt: Box::new(move |id, now| {
            let Some(app) = a.upgrade() else { return };
            let Some(s) = app.station.db().session(id) else { return };
            for h in app.station.held().into_iter().filter(|h| h.user == s.name) {
                let _ = h.engine.tx.cmd.send(engine::tx::TxCmd::DataCancel { id: 0, now });
            }
        }),
        locator: Box::new(move |id| b.upgrade().map(|app| station_kept(&app, id).1).unwrap_or_default()),
    });
}

/// `GET /api/sessions/{id}/wsjtx-udp`: `{config: {on, host, port, id, accept, transmit}, status: {to, sent,
/// errors, last_error, hears, taken, refused, last_refused} | null}`.
pub async fn get_udp(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    if app.station.db().session(&id).is_none() {
        return bad(StatusCode::NOT_FOUND, "no such session");
    }
    Json(serde_json::json!({ "config": udp_config(&app, &id).json(), "status": app.reporting.udp.status(&id) }))
        .into_response()
}

/// `PUT /api/sessions/{id}/wsjtx-udp` `{on, host, port, id, accept, transmit}`: the session's WSJT-X UDP messages (only a page that
/// may transmit: it has the server send to any address). Its id must be no other session's (case aside); none given,
/// one is made. Answers with the setting as kept.
pub async fn set_udp(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(u): Json<UdpSet>,
) -> Response {
    if app.access.level(peer, &h) < Level::Full || !access::same_origin(&h) {
        return (StatusCode::FORBIDDEN, "only a page that may transmit can change this").into_response();
    }
    let Some(sess) = app.station.db().session(&id) else { return bad(StatusCode::NOT_FOUND, "no such session") };
    let host = u.host.trim().to_string();
    if let Err(e) = wsjtx::check_host(&host) {
        return bad(StatusCode::BAD_REQUEST, e);
    }
    let Some(port) = u16::try_from(u.port).ok().filter(|p| *p > 0) else {
        return bad(StatusCode::BAD_REQUEST, "the port is 1 to 65535");
    };
    let cfg = {
        let _one = UDP_IDS.lock().unwrap();
        let others = udp_ids_but(&app, &id);
        let want = u.id.trim();
        let uid = if want.is_empty() {
            wsjtx::make_id(&sess.name, &others.iter().map(|(i, _)| i.clone()).collect::<Vec<_>>())
        } else {
            if let Err(e) = wsjtx::check_id(want) {
                return bad(StatusCode::BAD_REQUEST, e);
            }
            if let Some((_, name)) = others.iter().find(|(i, _)| wsjtx::same_id(i, want)) {
                return bad(
                    StatusCode::CONFLICT,
                    format!("the id {want} is session {name}'s: each session needs its own"),
                );
            }
            want.to_string()
        };
        let cfg = wsjtx::Config { on: u.on, host, port, id: uid, accept: u.accept, transmit: u.accept && u.transmit };
        let set = BTreeMap::from([(wsjtx::SETTINGS_KEY.to_string(), cfg.json().to_string())]);
        match app.station.db().patch_session(&id, &set, &[]) {
            Ok(()) => cfg,
            Err(e) => return bad(StatusCode::BAD_REQUEST, e),
        }
    };
    app.reporting.udp.reconcile(&udp_configs(&app));
    Json(serde_json::json!({ "config": cfg.json(), "status": app.reporting.udp.status(&id) })).into_response()
}

/// A callsign as the page keeps one (letters, digits, '/', 3–16) and a Maidenhead locator (4, 6 or 8).
fn valid_station(call: &str, locator: &str) -> Result<(), &'static str> {
    let call_ok = (3..=16).contains(&call.len())
        && call.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '/');
    if !call_ok {
        return Err("a callsign is needed (letters, digits and /)");
    }
    let l = locator.as_bytes();
    let pair = |i: usize, lo: u8, hi: u8| {
        l.len() > i + 1
            && (lo..=hi).contains(&l[i].to_ascii_uppercase())
            && (lo..=hi).contains(&l[i + 1].to_ascii_uppercase())
    };
    let digits = |i: usize| l.len() > i + 1 && l[i].is_ascii_digit() && l[i + 1].is_ascii_digit();
    let loc_ok = matches!(l.len(), 4 | 6 | 8)
        && pair(0, b'A', b'R')
        && digits(2)
        && (l.len() < 6 || pair(4, b'A', b'X'))
        && (l.len() < 8 || digits(6));
    if !loc_ok {
        return Err("a locator is needed: 4, 6 or 8 characters (IO91, IO91wm)");
    }
    Ok(())
}

fn station_json(call: &str, locator: &str) -> String {
    serde_json::json!({ "call": call, "locator": locator }).to_string()
}

fn info_json(app: &App, s: &station::db::SessionInfo) -> serde_json::Value {
    let (call, locator) = station_of(app, &s.id);
    let kept = app.station.db().session_value(&s.id, crate::report::SETTINGS_KEY);
    let (psk, wsprnet) = crate::report::settings(kept.as_deref());
    let freedv = crate::report::freedv::on(kept.as_deref());
    let radio = app.station.radios().into_iter().find(|r| r.holder.as_ref().is_some_and(|h| h.user == s.name));
    serde_json::json!({
        "id": s.id,
        "name": s.name,
        "created_ms": s.created_ms,
        "used_ms": s.used_ms,
        "bytes": s.bytes,
        // The radio it holds now, and how many pages are using it.
        "radio": radio.as_ref().map(|r| r.name.clone()),
        "clients": radio.as_ref().and_then(|r| r.holder.as_ref()).map(|h| h.clients).unwrap_or(0),
        "station": { "call": call, "locator": locator },
        "reporting": { "psk": psk, "wsprnet": wsprnet, "freedv": freedv },
        "wsjtx_udp": udp_config(app, &s.id).json(),
    })
}

pub async fn list(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    let db = app.station.db().clone();
    // (who's on each, to those with full access)
    let here = if app.access.level(peer, &h) == Level::Full { app.visitors.connected() } else { vec![] };
    let (local, own) = (crate::access::is_local(peer, &h), app.access.sign_ins(&h));
    let trusted = app.access.trusted(peer, &h);
    let list: Vec<_> = db
        .sessions()
        .iter()
        .map(|s| {
            let mut v = info_json(&app, s);
            v["connected"] = here
                .iter()
                .filter(|c| c.session_id == s.id)
                .map(|c| serde_json::json!({ "ip": c.who.ip.to_string(), "country": c.who.country, "agent": c.who.agent, "tunnel": c.who.tunnel, "since_ms": c.since_ms,
                    "id": c.id,
                    "local": c.local,
                    // (the one asking; whether they came by a one-time link; whether they can be signed out)
                    "you": if c.local { local } else { c.by.iter().any(|k| own.contains(k)) },
                    "link": c.by.iter().any(|k| app.access.by_link(k)),
                    "can_kick": trusted && !c.local && !c.by.is_empty() && !c.by.iter().any(|k| own.contains(k)),
                }))
                .collect();
            v
        })
        .collect();
    Json(serde_json::json!({ "sessions": list })).into_response()
}

#[derive(Deserialize)]
pub struct Create {
    name: String,
    /// The station: required for a new session (a copy takes the one it copies, unless given).
    #[serde(default)]
    call: String,
    #[serde(default)]
    locator: String,
    #[serde(default)]
    data: BTreeMap<String, String>,
    #[serde(default)]
    copy: Option<String>,
}

pub async fn create(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(c): Json<Create>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    let db = app.station.db().clone();
    let mut data = c.data;
    if let Some(from) = &c.copy {
        match db.session_data(from) {
            Some(d) => data.extend(d),
            None => return bad(StatusCode::NOT_FOUND, "no such session to copy"),
        }
    }
    if c.copy.is_none() || !c.call.is_empty() {
        let call = c.call.trim().to_ascii_uppercase();
        let locator = c.locator.trim();
        if let Err(e) = valid_station(&call, locator) {
            return bad(StatusCode::BAD_REQUEST, e);
        }
        data.insert(STATION_KEY.into(), station_json(&call, &format_locator(locator)));
    }
    // (a copy's WSJT-X UDP setting, or one given: an id of its own, made from the new name)
    let _one = UDP_IDS.lock().unwrap();
    if data.contains_key(wsjtx::SETTINGS_KEY) {
        let mut u = wsjtx::Config::parse(data.get(wsjtx::SETTINGS_KEY).map(String::as_str));
        let taken: Vec<String> = udp_ids_but(&app, "").into_iter().map(|(i, _)| i).collect();
        u.id = wsjtx::make_id(c.name.trim(), &taken);
        // (requests, and their transmitting, allowed anew: not by copying)
        (u.accept, u.transmit) = (false, false);
        data.insert(wsjtx::SETTINGS_KEY.into(), u.json().to_string());
    }
    let made = db.create_session(&c.name, &data);
    drop(_one);
    match made {
        Ok(s) => {
            if let Some(from) = &c.copy {
                for store in STORES {
                    for b in db.blobs(from, store) {
                        if let Some(bytes) = db.blob(from, store, &b.key) {
                            let _ = db.put_blob(&s.id, store, &b.key, &b.meta, &bytes);
                        }
                    }
                }
            }
            tracing::info!("session {} made{}", s.name, if c.copy.is_some() { " (a copy)" } else { "" });
            Json(info_json(&app, &s)).into_response()
        }
        Err(e) => bad(StatusCode::CONFLICT, e),
    }
}

pub async fn get(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    let db = app.station.db().clone();
    match (db.session(&id), db.session_data(&id)) {
        (Some(s), Some(data)) => {
            db.touch_session(&id);
            Json(serde_json::json!({ "id": s.id, "name": s.name, "data": data })).into_response()
        }
        _ => bad(StatusCode::NOT_FOUND, "no such session"),
    }
}

#[derive(Deserialize)]
pub struct Patch {
    #[serde(default)]
    set: BTreeMap<String, String>,
    #[serde(default)]
    del: Vec<String>,
}

pub async fn patch(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(p): Json<Patch>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    // (the WSJT-X UDP setting is written only through its own call, where its id is checked)
    let mut p = p;
    p.set.remove(wsjtx::SETTINGS_KEY);
    p.del.retain(|k| k != wsjtx::SETTINGS_KEY);
    match app.station.db().patch_session(&id, &p.set, &p.del) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) if e == "no such session" => bad(StatusCode::NOT_FOUND, e),
        Err(e) => bad(StatusCode::PAYLOAD_TOO_LARGE, e),
    }
}

#[derive(Deserialize)]
pub struct Rename {
    name: String,
}

pub async fn rename(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(r): Json<Rename>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    let db = app.station.db().clone();
    let Some(s) = db.session(&id) else { return bad(StatusCode::NOT_FOUND, "no such session") };
    // (its name is the user holding a radio: not while it holds one)
    if app.station.radios().iter().any(|r| r.holder.as_ref().is_some_and(|h| h.user == s.name)) {
        return bad(StatusCode::CONFLICT, "it's using a radio: rename it once that's released");
    }
    match db.rename_session(&id, &r.name) {
        Ok(s) => Json(info_json(&app, &s)).into_response(),
        Err(e) => bad(StatusCode::CONFLICT, e),
    }
}

pub async fn delete(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    let db = app.station.db().clone();
    let Some(s) = db.session(&id) else { return bad(StatusCode::NOT_FOUND, "no such session") };
    if app.station.radios().iter().any(|r| r.holder.as_ref().is_some_and(|h| h.user == s.name)) {
        return bad(StatusCode::CONFLICT, "it's using a radio: release it first");
    }
    match db.delete_session(&id) {
        Ok(()) => {
            tracing::info!("session {} removed", s.name);
            app.ftfiles.forget(crate::ftfiles::Who { id: &id, name: &s.name });
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => bad(StatusCode::NOT_FOUND, e),
    }
}

/// Stores a page may keep blobs in: voice keyer messages, recordings, SSTV pictures (received and sent).
/// The page's stores: voice keyer messages, recordings, SSTV pictures kept, SSTV templates and their background pictures.
const STORES: [&str; 5] = ["voice", "recordings", "sstv", "sstvtpl", "sstvbg"];

fn store_ok(store: &str) -> bool {
    STORES.contains(&store)
}

pub async fn blobs(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path((id, store)): Path<(String, String)>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    if !store_ok(&store) {
        return bad(StatusCode::NOT_FOUND, "no such store");
    }
    let list: Vec<_> = app
        .station
        .db()
        .blobs(&id, &store)
        .into_iter()
        .map(|b| serde_json::json!({ "key": b.key, "meta": serde_json::from_str::<serde_json::Value>(&b.meta).unwrap_or_default(), "bytes": b.bytes }))
        .collect();
    Json(list).into_response()
}

pub async fn blob_get(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path((id, store, key)): Path<(String, String, String)>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    match app.station.db().blob(&id, &store, &key) {
        Some(b) => ([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], b)
            .into_response(),
        None => bad(StatusCode::NOT_FOUND, "no such blob"),
    }
}

pub async fn blob_put(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path((id, store, key)): Path<(String, String, String)>,
    Query(q): Query<HashMap<String, String>>,
    body: axum::body::Bytes,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    if !store_ok(&store) || key.is_empty() || key.len() > 64 {
        return bad(
            StatusCode::BAD_REQUEST,
            "a store (voice, recordings, sstv, sstvtpl, sstvbg) and a key (up to 64 characters)",
        );
    }
    let meta = q.get("meta").cloned().unwrap_or_else(|| "{}".into());
    if serde_json::from_str::<serde_json::Value>(&meta).is_err() || meta.len() > 64 << 10 {
        return bad(StatusCode::BAD_REQUEST, "meta: JSON, up to 64 kB");
    }
    let db = app.station.db().clone();
    match tokio::task::spawn_blocking(move || db.put_blob(&id, &store, &key, &meta, &body)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e)) => bad(StatusCode::BAD_REQUEST, e),
        Err(e) => bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub async fn blob_delete(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path((id, store, key)): Path<(String, String, String)>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    if app.station.db().delete_blob(&id, &store, &key) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        bad(StatusCode::NOT_FOUND, "no such blob")
    }
}

/// A locator as the page keeps it: the field and square upper case, the subsquare lower (IO91wm).
fn format_locator(l: &str) -> String {
    l.chars()
        .enumerate()
        .map(|(i, c)| if (4..6).contains(&i) { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() })
        .collect()
}

#[derive(Deserialize)]
pub struct StationSet {
    call: String,
    locator: String,
    /// Spots to PSK Reporter and WSPRnet (left as they are when not given).
    #[serde(default)]
    psk: Option<bool>,
    #[serde(default)]
    wsprnet: Option<bool>,
    /// FreeDV Reporter: this station on its list while it receives RADE.
    #[serde(default)]
    freedv: Option<bool>,
}

/// `PUT /api/sessions/{id}/station` `{call, locator, psk?, wsprnet?, freedv?}`: the session's station changed (from the session list; the page
/// changes it through its state).
pub async fn set_station(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(st): Json<StationSet>,
) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    let call = st.call.trim().to_ascii_uppercase();
    if let Err(e) = valid_station(&call, st.locator.trim()) {
        return bad(StatusCode::BAD_REQUEST, e);
    }
    let mut set = BTreeMap::from([(STATION_KEY.to_string(), station_json(&call, &format_locator(st.locator.trim())))]);
    if st.psk.is_some() || st.wsprnet.is_some() || st.freedv.is_some() {
        let kept = app.station.db().session_value(&id, crate::report::SETTINGS_KEY);
        let (psk, wsprnet) = crate::report::settings(kept.as_deref());
        let freedv = crate::report::freedv::on(kept.as_deref());
        let v = serde_json::json!({ "psk": st.psk.unwrap_or(psk), "wsprnet": st.wsprnet.unwrap_or(wsprnet), "freedv": st.freedv.unwrap_or(freedv) });
        set.insert(crate::report::SETTINGS_KEY.to_string(), v.to_string());
    }
    match app.station.db().patch_session(&id, &set, &[]) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) if e == "no such session" => bad(StatusCode::NOT_FOUND, e),
        Err(e) => bad(StatusCode::BAD_REQUEST, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_station_needs_a_call_and_a_locator() {
        assert!(valid_station("M0ABC", "IO91").is_ok());
        assert!(valid_station("PJ4/K1ABC", "FK52ud").is_ok());
        assert!(valid_station("G4XYZ", "IO91WM12").is_ok());
        assert!(valid_station("", "IO91").is_err());
        assert!(valid_station("M0ABC", "").is_err());
        assert!(valid_station("M0ABC", "IO9").is_err());
        assert!(valid_station("M0ABC", "ZZ91").is_err());
        assert!(valid_station("m0abc", "IO91").is_err(), "upper-cased before it's checked");
        assert_eq!(format_locator("io91WM"), "IO91wm");
    }
}
