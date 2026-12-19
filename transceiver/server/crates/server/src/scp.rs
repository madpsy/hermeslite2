//! Super Check Partial (MASTER.SCP): the calls known to be active in contests, which the logbook's check partial
//! and N+1 offer besides the logs' own calls, as a contest logger's do. One copy for the station, kept in the
//! database: fetched from supercheckpartial.com at start when the one kept is a day old, and daily (as the skimmer
//! does), unless a file of one's own was given (then that is kept until a fetch is asked for), or none is wanted.
//!
//! `GET /api/log/scp` the calls (text, one a line), `PUT /api/log/scp` a file of one's own (the body),
//! `POST /api/log/scp/fetch` fetched now, `DELETE /api/log/scp` none (and none fetched). Its state (how many, its
//! release, when, from where) is in `/api/log/books`'s answer; a change moves the logbooks' version.

use crate::App;
use station::Db;
use std::sync::Arc;
use std::time::Duration;

pub const URL: &str = "https://www.supercheckpartial.com/MASTER.SCP";
/// Fewer from a fetch: not MASTER.SCP (an error page, a cut download).
pub const MIN_FETCHED: usize = 10_000;
const DAY_MS: i64 = 86_400_000;
const KEY_CALLS: &str = "log.scp";
const KEY_INFO: &str = "log.scp_info";

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Info {
    pub count: usize,
    /// Its "# Release" line ("2026-12-10"), if it has one.
    pub release: String,
    pub at_ms: i64,
    /// "fetched" (from supercheckpartial.com, fetched again daily), "file" (one's own: kept), "off" (none wanted),
    /// "" (none yet: fetched).
    pub from: String,
    /// The last fetch's failure, if it failed.
    pub error: String,
}

/// A list's calls (capitals, each once, sorted; '#' and '!' lines skipped) and its release.
pub fn parse(text: &str) -> (Vec<String>, String) {
    let mut release = String::new();
    let mut calls = std::collections::BTreeSet::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('!') {
            continue;
        }
        if let Some(c) = l.strip_prefix('#') {
            if release.is_empty()
                && let Some(r) = c.trim().strip_prefix("Release ")
            {
                release = r.trim().to_string();
            }
            continue;
        }
        let c = l.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
        if (3..=15).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/') {
            calls.insert(c);
        }
    }
    (calls.into_iter().collect(), release)
}

pub fn info(db: &Db) -> Info {
    db.setting(KEY_INFO).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

fn put_info(db: &Db, i: &Info) {
    db.set_setting(KEY_INFO, Some(&serde_json::to_string(i).unwrap_or_default()));
}

pub fn calls(db: &Db) -> String {
    db.setting(KEY_CALLS).unwrap_or_default()
}

/// A list kept (from a fetch or a file): refused with fewer than `min` calls.
pub fn keep(db: &Db, text: &str, from: &str, min: usize, now_ms: i64) -> Result<Info, String> {
    let (calls, release) = parse(text);
    if calls.len() < min {
        return Err(format!("it holds {} calls: not a Super Check Partial list", calls.len()));
    }
    db.set_setting(KEY_CALLS, Some(&calls.join("\n")));
    let i = Info { count: calls.len(), release, at_ms: now_ms, from: from.into(), error: String::new() };
    put_info(db, &i);
    Ok(i)
}

/// None kept, and none fetched until asked.
pub fn clear(db: &Db) -> Info {
    db.set_setting(KEY_CALLS, None);
    let i = Info { from: "off".into(), ..Default::default() };
    put_info(db, &i);
    i
}

/// Whether it's time to fetch: none yet, or the one fetched is a day old (not one's own file, not "none").
pub fn due(i: &Info, now_ms: i64) -> bool {
    match i.from.as_str() {
        "file" | "off" => false,
        "fetched" => now_ms - i.at_ms >= DAY_MS,
        _ => true,
    }
}

/// MASTER.SCP from supercheckpartial.com (8 MB at most, 30 s).
fn download() -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut r = agent.get(URL).call().map_err(|e| match e {
        ureq::Error::StatusCode(c) => format!("supercheckpartial.com answered HTTP {c}"),
        ureq::Error::Timeout(_) => "supercheckpartial.com didn't answer in time".into(),
        ureq::Error::HostNotFound => "supercheckpartial.com not found (no DNS?)".into(),
        _ => "couldn't reach supercheckpartial.com".into(),
    })?;
    r.body_mut().with_config().limit(8 << 20).read_to_string().map_err(|_| "the download couldn't be read".into())
}

/// Fetched now: kept, or the failure noted (the list kept before stays).
pub fn fetch(db: &Db) -> Result<Info, String> {
    let r = download().and_then(|t| keep(db, &t, "fetched", MIN_FETCHED, station::now_ms()));
    if let Err(e) = &r {
        let mut i = info(db);
        i.error = e.clone();
        // (tried: not again for an hour's check unless asked)
        if i.from.is_empty() {
            i.from = "fetched".into();
            i.at_ms = station::now_ms() - DAY_MS + 3_600_000;
        }
        put_info(db, &i);
    }
    r
}

/// Kept fresh: checked at start and hourly; fetched when due. Until the server stops.
pub fn start(app: Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        loop {
            if due(&info(&app.log.db), station::now_ms()) {
                let db = app.log.db.clone();
                match tokio::task::spawn_blocking(move || fetch(&db)).await {
                    Ok(Ok(i)) => {
                        tracing::info!("MASTER.SCP: {} calls (release {})", i.count, i.release);
                        app.log.changed();
                    }
                    Ok(Err(e)) => tracing::warn!("MASTER.SCP: {e}"),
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
    use crate::access::{self, Level};
    use axum::Json;
    use axum::extract::{ConnectInfo, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;
    use std::sync::Arc;

    fn may(app: &App, peer: SocketAddr, h: &HeaderMap, change: bool) -> Result<(), Response> {
        if app.access.level(peer, h) < Level::Full {
            return Err((StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "sign in to use the logbook" })))
                .into_response());
        }
        if change && !access::same_origin(h) {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        Ok(())
    }

    fn answer(app: &App, r: Result<super::Info, String>) -> Response {
        match r {
            Ok(i) => {
                app.log.changed();
                Json(i).into_response()
            }
            Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
        }
    }

    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], super::calls(&app.log.db)).into_response()
    }

    pub async fn put(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        body: axum::body::Bytes,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        let text = String::from_utf8_lossy(&body).into_owned();
        let r = super::keep(&app.log.db, &text, "file", 1, station::now_ms());
        answer(&app, r)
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
        let r = tokio::task::spawn_blocking(move || super::fetch(&db))
            .await
            .unwrap_or_else(|_| Err("the fetch failed".into()));
        if r.is_err() {
            // (its failure noted: the pages see it)
            app.log.changed();
        }
        answer(&app, r)
    }

    pub async fn delete(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        let i = super::clear(&app.log.db);
        answer(&app, Ok(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Arc<Db> {
        let dir = std::env::temp_dir().join(format!("hl2trx-scp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Arc::new(Db::open(Some(dir.join("hl2trx.db"))))
    }

    #[test]
    fn a_list_read_kept_and_when_fetched() {
        let (list, release) = parse(
            "!!Order!!,Call\n# Comment\n# Release 2026-12-10\n\nk1abc\r\nG4ABC  \nG4ABC\nX\nBAD-CALL\nDL1XYZ/P\n",
        );
        assert_eq!(list, ["DL1XYZ/P", "G4ABC", "K1ABC"]);
        assert_eq!(release, "2026-12-10");
        let d = db();
        let now = 1_797_000_000_000;
        assert!(due(&info(&d), now), "none yet: fetched");
        assert!(keep(&d, "K1ABC\nG4ABC\n", "fetched", MIN_FETCHED, now).unwrap_err().contains("2 calls"));
        assert!(calls_of(&d).is_empty(), "nothing kept from a short download");
        let i = keep(&d, "K1ABC\nG4ABC\n", "fetched", 1, now).unwrap();
        assert_eq!((i.count, info(&d).from.as_str()), (2, "fetched"));
        assert_eq!(calls_of(&d), ["G4ABC", "K1ABC"]);
        assert!(!due(&info(&d), now + DAY_MS - 1));
        assert!(due(&info(&d), now + DAY_MS));
        // one's own file: kept, never fetched over
        keep(&d, "M9PSY\n", "file", 1, now).unwrap();
        assert!(!due(&info(&d), now + 10 * DAY_MS));
        // none wanted
        clear(&d);
        assert!(calls(&d).is_empty());
        assert!(!due(&info(&d), now + 10 * DAY_MS));
    }

    fn calls_of(d: &Db) -> Vec<String> {
        calls(d).lines().map(String::from).collect()
    }
}
