//! Saved sessions over HTTP: the list a page shows when it loads, a session's state (everything the page remembers),
//! its changes as the page makes them, and its blobs (voice keyer messages, recordings). The browser keeps nothing.
//!
//! A session is also who the page is: its name is the user that takes a radio, so a page that picks the session
//! another browser is using joins that radio.
//!
//! - `GET /api/sessions`: the list (with the radio each one holds, if any).
//! - `POST /api/sessions` `{name, data?, copy?}`: a new one (`data`: its state to start with; `copy`: another's).
//! - `GET /api/sessions/{id}`: `{id, name, data}`. `PATCH` `{set, del}`: changes. `DELETE`: removed.
//! - `PUT /api/sessions/{id}/name` `{name}`: renamed.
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

fn info_json(app: &App, s: &station::db::SessionInfo) -> serde_json::Value {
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
    })
}

pub async fn list(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
    if !allowed(&app, peer, &h) {
        return refused();
    }
    let db = app.station.db().clone();
    let list: Vec<_> = db.sessions().iter().map(|s| info_json(&app, s)).collect();
    Json(serde_json::json!({ "sessions": list })).into_response()
}

#[derive(Deserialize)]
pub struct Create {
    name: String,
    #[serde(default)]
    data: BTreeMap<String, String>,
    #[serde(default)]
    copy: Option<String>,
}

pub async fn create(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Json(c): Json<Create>) -> Response {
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
    match db.create_session(&c.name, &data) {
        Ok(s) => {
            if let Some(from) = &c.copy {
                for store in ["voice", "recordings"] {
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

pub async fn get(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Path(id): Path<String>) -> Response {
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

pub async fn delete(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Path(id): Path<String>) -> Response {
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
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => bad(StatusCode::NOT_FOUND, e),
    }
}

/// Stores a page may keep blobs in.
fn store_ok(store: &str) -> bool {
    matches!(store, "voice" | "recordings")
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
        Some(b) => ([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], b).into_response(),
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
        return bad(StatusCode::BAD_REQUEST, "a store (voice, recordings) and a key (up to 64 characters)");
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
    if app.station.db().delete_blob(&id, &store, &key) { StatusCode::NO_CONTENT.into_response() } else { bad(StatusCode::NOT_FOUND, "no such blob") }
}
