//! The transcripts kept, for the pages (station/transcripts.rs): for whoever may use the station, as the logbooks.

use crate::App;
use crate::logbook::api::{err, may};
use axum::Json;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use station::transcripts::Transcript;
use std::net::SocketAddr;
use std::sync::Arc;

/// One's body, at most.
pub const MAX_BYTES: usize = 8 << 20;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Find {
    search: String,
    offset: u32,
    limit: u32,
}

fn answer(r: Result<serde_json::Value, String>) -> Response {
    match r {
        Ok(v) => ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response(),
        Err(e) => err(if e.starts_with("no such") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST }, e),
    }
}

pub async fn list(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Query(q): Query<Find>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, false) {
        return r;
    }
    answer(
        app.station
            .db()
            .transcripts(&q.search.chars().take(100).collect::<String>(), q.offset, q.limit)
            .map(|p| serde_json::json!(p)),
    )
}

pub async fn create(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(t): Json<Transcript>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, true) {
        return r;
    }
    answer(app.station.db().transcript_put(None, &t).map(|id| serde_json::json!({ "id": id })))
}

pub async fn get(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, false) {
        return r;
    }
    answer(
        app.station
            .db()
            .transcript(id)
            .and_then(|t| t.map(|t| serde_json::json!(t)).ok_or_else(|| "no such transcript".into())),
    )
}

pub async fn update(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Json(t): Json<Transcript>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, true) {
        return r;
    }
    answer(app.station.db().transcript_put(Some(id), &t).map(|id| serde_json::json!({ "id": id })))
}

pub async fn delete(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, true) {
        return r;
    }
    answer(app.station.db().transcript_delete(id).map(|()| serde_json::json!({ "ok": true })))
}
