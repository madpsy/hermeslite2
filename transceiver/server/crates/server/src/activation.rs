//! `/api/log/activation?book=&prog=pota|sota|wwff&ref=&day=YYYYMMDD` (GET): an activation's ADIF, one reference on
//! one UTC day, to upload to its programme (`station::activation`).

use crate::App;
use crate::cabrillo::day;
use crate::logbook::api::{err, may};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use station::{activation, adif};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

pub async fn export(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, false) {
        return r;
    }
    let Some(book) = q.get("book").and_then(|v| v.parse::<i64>().ok()).and_then(|id| app.log.db.logbook(id)) else {
        return err(StatusCode::NOT_FOUND, "no such logbook");
    };
    let Some(day) = q.get("day").and_then(|d| day(d)) else {
        return err(StatusCode::BAD_REQUEST, "a day, YYYY-MM-DD");
    };
    let get = |k: &str| q.get(k).cloned().unwrap_or_default();
    let (prog, reference) = (get("prog"), get("ref"));
    let db = app.log.db.clone();
    let (p, r, d) = (prog.clone(), reference.clone(), day.clone());
    let id = book.id;
    let recs = tokio::task::spawn_blocking(move || activation::records(db.qsos_all(id), &p, &r, &d)).await;
    let Ok(Some(recs)) = recs else {
        return err(StatusCode::BAD_REQUEST, "pota, sota or wwff");
    };
    if recs.is_empty() {
        return err(StatusCode::NOT_FOUND, "no QSOs there on that day");
    }
    // (the callsign they were made as)
    let call = recs
        .iter()
        .find_map(|f| f.get("STATION_CALLSIGN").filter(|c| !c.trim().is_empty()).cloned())
        .unwrap_or(book.station_call);
    let name = activation::file_name(&prog, &call, &reference, &day);
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
        ],
        adif::write_adi(&recs, station::now_ms(), env!("CARGO_PKG_VERSION")),
    )
        .into_response()
}
