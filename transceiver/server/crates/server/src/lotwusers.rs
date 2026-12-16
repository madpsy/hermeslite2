//! LoTW's users: every callsign that has uploaded to Logbook of the World, with its last upload (LoTW's own public
//! list, lotw-user-activity.csv, 6 MB). Kept in the database, fetched again weekly when LoTW says it has changed
//! (If-Modified-Since), so a station's "LoTW" mark beside a call says how likely a confirmation is: its colour by
//! how long ago its last upload was (over a week, a month, a year).
//!
//! `POST /api/lotw-users` {calls}: those of them that are users, each with its last upload (ms); and the list's
//! state. `POST /api/lotw-users/fetch`: fetched now.

use crate::App;
use station::Db;
use std::sync::Arc;
use std::time::Duration;

pub const URL: &str = "https://lotw.arrl.org/lotw-user-activity.csv";
/// Fewer from a fetch: not LoTW's list (an error page, a cut download), and the one kept stays.
pub const MIN_USERS: usize = 10_000;
const WEEK_MS: i64 = 7 * 86_400_000;
const KEY_INFO: &str = "lotw.users_info";

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Info {
    pub count: usize,
    /// When it was last fetched, or found unchanged.
    pub at_ms: i64,
    /// LoTW's Last-Modified for the list kept (sent back as If-Modified-Since).
    pub modified: String,
    /// The last fetch's failure, if it failed.
    pub error: String,
}

pub fn info(db: &Db) -> Info {
    db.setting(KEY_INFO)
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default()
}

fn put_info(db: &Db, i: &Info) {
    db.set_setting(KEY_INFO, Some(&serde_json::to_string(i).unwrap_or_default()));
}

/// The list's users: "CALL,YYYY-MM-DD,HH:MM:SS" lines, each callsign in capitals (letters, digits and '/'), its
/// latest upload kept when it's listed twice. A line that isn't one (a heading) is passed over.
pub fn parse(text: &str) -> Vec<(String, i64)> {
    let mut best: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for line in text.lines() {
        let mut p = line.trim().split(',');
        let (Some(call), Some(date), Some(time)) = (p.next(), p.next(), p.next()) else {
            continue;
        };
        let call = call.trim().to_ascii_uppercase();
        if call.is_empty() || !call.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/') {
            continue;
        }
        let Some(ms) = station::adif::when(&date.trim().replace('-', ""), &time.trim().replace(':', "")) else {
            continue;
        };
        let e = best.entry(call).or_insert(ms);
        *e = (*e).max(ms);
    }
    let mut out: Vec<_> = best.into_iter().collect();
    out.sort();
    out
}

/// Whether it's time to fetch: none yet, or a week since.
pub fn due(i: &Info, now_ms: i64) -> bool {
    i.count == 0 || now_ms - i.at_ms >= WEEK_MS
}

enum Got {
    Unchanged,
    List(String, String),
}

fn download(modified: &str) -> Result<Got, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut req = agent.get(URL);
    if !modified.is_empty() {
        req = req.header("If-Modified-Since", modified);
    }
    let mut r = req.call().map_err(|e| match e {
        ureq::Error::Timeout(_) => "LoTW didn't answer in time".to_string(),
        ureq::Error::HostNotFound => "lotw.arrl.org not found (no DNS?)".into(),
        _ => "couldn't reach LoTW".into(),
    })?;
    match r.status().as_u16() {
        304 => return Ok(Got::Unchanged),
        200 => {}
        c => return Err(format!("LoTW answered HTTP {c}")),
    }
    let m = r
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let text = r
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_string()
        .map_err(|_| "the download couldn't be read".to_string())?;
    Ok(Got::List(text, m))
}

/// A downloaded list kept (refused with fewer than `min` users: the one kept before stays).
pub fn keep(db: &Db, text: &str, modified: &str, min: usize, now_ms: i64) -> Result<Info, String> {
    let users = parse(text);
    if users.len() < min {
        return Err(format!("it lists {} users: not LoTW's list", users.len()));
    }
    db.lotw_users_replace(&users)?;
    let i = Info {
        count: users.len(),
        at_ms: now_ms,
        modified: modified.into(),
        error: String::new(),
    };
    put_info(db, &i);
    Ok(i)
}

/// Fetched now (unless LoTW says it hasn't changed since the one kept): kept, or the failure noted.
pub fn fetch(db: &Db) -> Result<Info, String> {
    let mut i = info(db);
    // (none kept, whatever the state says: asked for whole)
    let since = if db.lotw_users_count() > 0 {
        i.modified.clone()
    } else {
        String::new()
    };
    let now = station::now_ms();
    let r = download(&since).and_then(|g| match g {
        Got::Unchanged => {
            i.at_ms = now;
            i.error.clear();
            i.count = db.lotw_users_count() as usize;
            put_info(db, &i);
            Ok(i.clone())
        }
        Got::List(text, m) => keep(db, &text, &m, MIN_USERS, now),
    });
    if let Err(e) = &r {
        let mut i = info(db);
        i.error = e.clone();
        // (tried: again in a day, not at each hour's check)
        if i.count > 0 || i.at_ms == 0 {
            i.at_ms = now - WEEK_MS + 86_400_000;
        }
        put_info(db, &i);
    }
    r
}

/// Kept fresh: checked at start and hourly; fetched when due. Until the server stops.
pub fn start(app: Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        // (a moment after start: the radio first)
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            _ = stopping.wait_for(|s| *s) => return,
        }
        loop {
            // (or none kept: a restored backup holds none)
            if due(&info(&app.log.db), station::now_ms()) || app.log.db.lotw_users_count() == 0 {
                let db = app.log.db.clone();
                match tokio::task::spawn_blocking(move || fetch(&db)).await {
                    Ok(Ok(i)) => tracing::info!("LoTW users: {} calls", i.count),
                    Ok(Err(e)) => tracing::warn!("LoTW users: {e}"),
                    Err(_) => {}
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(3600)) => {}
                _ = stopping.wait_for(|s| *s) => return,
            }
        }
    });
}

pub mod api {
    use crate::App;
    use crate::logbook::api::may;
    use axum::Json;
    use axum::extract::{ConnectInfo, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;
    use std::sync::Arc;

    #[derive(serde::Deserialize)]
    pub struct Ask {
        calls: Vec<String>,
    }

    pub async fn of(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(a): Json<Ask>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        let calls: Vec<String> = a
            .calls
            .iter()
            .take(5000)
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty() && c.len() <= 20)
            .collect();
        let db = app.log.db.clone();
        let users = tokio::task::spawn_blocking(move || db.lotw_users_of(&calls))
            .await
            .unwrap_or_default();
        let users: serde_json::Map<String, serde_json::Value> =
            users.into_iter().map(|(c, ms)| (c, ms.into())).collect();
        Json(serde_json::json!({ "users": users, "info": super::info(&app.log.db) })).into_response()
    }

    pub async fn fetch(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        let db = app.log.db.clone();
        match tokio::task::spawn_blocking(move || super::fetch(&db))
            .await
            .unwrap_or_else(|_| Err("the fetch failed".into()))
        {
            Ok(i) => Json(i).into_response(),
            Err(e) => (StatusCode::BAD_GATEWAY, Json(serde_json::json!({ "error": e }))).into_response(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_read_its_latest_upload_kept() {
        let t = "1A0C,2026-07-27,15:21:03\r\nk1abc,2020-01-01,00:00:00\nK1ABC,2024-05-06,07:08:09\n<html>,x,y\nBAD-CALL,2026-01-01,00:00:00\nG4ABC,2026-13-01,00:00:00\nDL1XYZ/P,2025-02-03,04:05:06\n";
        let u = parse(t);
        let at = |d: &str, t: &str| station::adif::when(d, t).unwrap();
        assert_eq!(
            u,
            [
                ("1A0C".to_string(), at("20260727", "152103")),
                ("DL1XYZ/P".into(), at("20250203", "040506")),
                ("K1ABC".into(), at("20240506", "070809"))
            ]
        );
    }

    #[test]
    fn kept_asked_for_and_when_fetched_again() {
        let dir = std::env::temp_dir().join(format!("hl2trx-lu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(Some(dir.join("hl2trx.db")));
        let now = 1_797_000_000_000;
        assert!(due(&info(&db), now));
        assert!(
            keep(&db, "K1ABC,2024-05-06,07:08:09\n", "x", MIN_USERS, now)
                .unwrap_err()
                .contains("1 users")
        );
        assert_eq!(db.lotw_users_count(), 0, "nothing kept from a short download");
        keep(
            &db,
            "K1ABC,2024-05-06,07:08:09\nG4ABC,2026-12-01,00:00:00\n",
            "Mon, 14 Dec 2026 01:10:38 GMT",
            1,
            now,
        )
        .unwrap();
        let got = db.lotw_users_of(&["G4ABC".into(), "M9PSY".into(), "K1ABC".into()]);
        assert_eq!(
            got.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(),
            ["G4ABC", "K1ABC"]
        );
        assert_eq!(info(&db).modified, "Mon, 14 Dec 2026 01:10:38 GMT");
        assert!(!due(&info(&db), now + WEEK_MS - 1));
        assert!(due(&info(&db), now + WEEK_MS));
        // replaced whole
        keep(&db, "M9PSY,2026-12-16,10:00:00\n", "", 1, now).unwrap();
        assert_eq!(db.lotw_users_count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
