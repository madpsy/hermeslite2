//! A contest logbook's Cabrillo log (`station::cabrillo`): the contests a logbook has, and a contest's log to
//! download, with the categories and details the page gives.
//!
//! `/api/log/cabrillo/contests?book=` (GET: each contest logged, with the days it has QSOs on), `/api/log/cabrillo
//! ?book=&contest=[&from=YYYYMMDD][&to=YYYYMMDD][&category_mode=...]` (GET: the .cbr file).

use crate::App;
use crate::logbook::api::{err, may};
use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use station::cabrillo::{self, Header};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

/// A file name's part: letters, digits, dashes.
fn file_part(s: &str) -> String {
    let p: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    p.trim_matches('_').to_string()
}

/// A day as YYYYMMDD (YYYY-MM-DD taken too): None if it isn't one.
fn day(s: &str) -> Option<String> {
    let d: String = s.trim().replace('-', "");
    (d.len() == 8 && station::adif::when(&d, "0000").is_some()).then_some(d)
}

pub async fn contests(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, false) {
        return r;
    }
    let Some(book) = q
        .get("book")
        .and_then(|v| v.parse::<i64>().ok())
        .and_then(|id| app.log.db.logbook(id))
    else {
        return err(StatusCode::NOT_FOUND, "no such logbook");
    };
    let db = app.log.db.clone();
    let list = tokio::task::spawn_blocking(move || cabrillo::contests(&db, book.id))
        .await
        .unwrap_or_default();
    Json(json!({ "contests": list.into_iter().map(|(c, days)| json!({ "contest": c, "days": days })).collect::<Vec<_>>() })).into_response()
}

pub async fn export(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = may(&app, peer, &h, false) {
        return r;
    }
    let Some(book) = q
        .get("book")
        .and_then(|v| v.parse::<i64>().ok())
        .and_then(|id| app.log.db.logbook(id))
    else {
        return err(StatusCode::NOT_FOUND, "no such logbook");
    };
    let contest = q.get("contest").map(|c| c.trim().to_string()).unwrap_or_default();
    if contest.is_empty() {
        return err(StatusCode::BAD_REQUEST, "which contest?");
    }
    let mut range = [None, None];
    for (i, k) in ["from", "to"].iter().enumerate() {
        if let Some(v) = q.get(*k).filter(|v| !v.trim().is_empty()) {
            match day(v) {
                Some(d) => range[i] = Some(d),
                None => return err(StatusCode::BAD_REQUEST, "a day, YYYY-MM-DD"),
            }
        }
    }
    // (the header's details as given: each field of `Header` by its name)
    let given: Map<String, Value> = q
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "book" | "from" | "to" | "created_by"))
        .map(|(k, v)| (k.clone(), Value::String(v.trim().to_string())))
        .collect();
    let mut head: Header = serde_json::from_value(Value::Object(given)).unwrap_or_default();
    let db = app.log.db.clone();
    let [from, to] = range;
    let (qsos, book) = tokio::task::spawn_blocking(move || {
        (
            cabrillo::contest_qsos(&db, book.id, &contest, from.as_deref(), to.as_deref()),
            book,
        )
    })
    .await
    .unwrap_or_default();
    // (the logbook's callsign; one for any callsign: the callsign its QSOs were made as)
    let station = Some(book.station_call.trim().to_ascii_uppercase())
        .filter(|c| !c.is_empty())
        .or_else(|| {
            qsos.iter()
                .find_map(|f| f.get("STATION_CALLSIGN").map(|c| c.trim().to_ascii_uppercase()))
        })
        .unwrap_or_default();
    head.callsign = station.clone();
    // (the logbook's locator; one without: the locator its QSOs were made from)
    if head.grid_locator.is_empty() {
        head.grid_locator = Some(book.my_grid.trim().to_string())
            .filter(|g| !g.is_empty())
            .or_else(|| {
                qsos.iter().find_map(|f| {
                    f.get("MY_GRIDSQUARE")
                        .map(|g| g.trim().to_string())
                        .filter(|g| !g.is_empty())
                })
            })
            .unwrap_or_default();
    }
    head.created_by = format!("hl2trx {}", env!("CARGO_PKG_VERSION"));
    let body = cabrillo::log(&head, &qsos, &station);
    let now = station::now_ms();
    let (d, t) = station::adif::date_time(now);
    let name = format!(
        "{}-{}-{d}-{}.cbr",
        file_part(&station),
        file_part(&head.contest),
        &t[..4]
    );
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
        ],
        body,
    )
        .into_response()
}
