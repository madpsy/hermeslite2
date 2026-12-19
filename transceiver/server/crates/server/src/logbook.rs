//! The logbooks over HTTP, for every page and session alike (they're the station's: `station::logbook`), and their
//! version, which moves at every change: each page's receive connection is sent it (rx.rs: LogVersion), so a QSO one
//! operator logs shows on every other page at once (on the connection it has already: no other held open).
//!
//! `/api/log/books` (GET, POST), `/api/log/books/{id}` (PUT, DELETE ?confirm=its name), `/api/log/qsos` (GET
//! ?book=&q=&limit=&before=&before_id=, POST {book, fields}), `/api/log/qsos/{id}` (PUT {book?, fields}, DELETE),
//! `/api/log/index` (every QSO briefly), `/api/log/export?book=&format=adi|adx`, `/api/log/import?book=` (the file
//! as the body). All for those who may operate; changes only from this
//! server's own page.

use station::Db;
use std::sync::Arc;
use tokio::sync::watch;

pub struct Log {
    pub db: Arc<Db>,
    version: watch::Sender<u64>,
}

impl Log {
    /// The logbooks, with one to start in ("Main") if there are none.
    pub fn new(db: Arc<Db>) -> Self {
        if db.logbooks().is_empty()
            && let Err(e) = db.logbook_create(&station::logbook::Logbook { name: "Main".into(), ..Default::default() })
        {
            tracing::error!("logbook: making the first: {e}");
        }
        Log { db, version: watch::channel(station::now_ms() as u64).0 }
    }

    pub fn changed(&self) {
        self.version.send_modify(|v| *v += 1);
    }

    pub fn version(&self) -> u64 {
        *self.version.borrow()
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.version.subscribe()
    }
}

pub mod api {
    use crate::App;
    use crate::access::{self, Level};
    use axum::Json;
    use axum::extract::{ConnectInfo, Path, Query, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use station::adif::{self, Fields};
    use station::logbook::Logbook;
    use std::collections::HashMap;
    use std::net::SocketAddr;
    use std::sync::Arc;

    type Q = Query<HashMap<String, String>>;

    pub(crate) fn may(app: &App, peer: SocketAddr, h: &HeaderMap, change: bool) -> Result<(), Response> {
        if app.access.level(peer, h) < Level::Full {
            return Err(err(StatusCode::FORBIDDEN, "sign in to use the logbook"));
        }
        if change && !access::same_origin(h) {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        Ok(())
    }

    pub(crate) fn err(status: StatusCode, e: impl Into<String>) -> Response {
        (status, Json(serde_json::json!({ "error": e.into() }))).into_response()
    }

    fn bad(e: String) -> Response {
        err(if e.starts_with("no such") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST }, e)
    }

    macro_rules! guard {
        ($app:expr, $peer:expr, $h:expr, $change:expr) => {
            if let Err(r) = may(&$app, $peer, &$h, $change) {
                return r;
            }
        };
    }

    pub async fn books(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        guard!(app, peer, h, false);
        Json(serde_json::json!({ "books": app.log.db.logbooks(), "version": app.log.version(), "scp": crate::scp::info(&app.log.db), "uploads": app.log.db.log_upload_problems() })).into_response()
    }

    pub async fn book_create(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(b): Json<Logbook>,
    ) -> Response {
        guard!(app, peer, h, true);
        match app.log.db.logbook_create(&b) {
            Ok(id) => {
                app.log.changed();
                Json(serde_json::json!({ "id": id })).into_response()
            }
            Err(e) => bad(e),
        }
    }

    pub async fn book_update(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
        Json(b): Json<Logbook>,
    ) -> Response {
        guard!(app, peer, h, true);
        match app.log.db.logbook_update(id, &b) {
            Ok(()) => {
                app.log.changed();
                Json(serde_json::json!({ "ok": true })).into_response()
            }
            Err(e) => bad(e),
        }
    }

    pub async fn book_delete(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, true);
        if app.log.db.logbooks().len() <= 1 {
            return err(StatusCode::BAD_REQUEST, "the last logbook can't be deleted: make another first");
        }
        match app.log.db.logbook_delete(id, q.get("confirm").map(String::as_str).unwrap_or("")) {
            Ok(n) => {
                tracing::info!("logbook {id} deleted with its {n} QSOs");
                app.log.changed();
                Json(serde_json::json!({ "deleted": n })).into_response()
            }
            Err(e) => bad(e),
        }
    }

    pub async fn qsos(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, false);
        let num = |k: &str| q.get(k).and_then(|v| v.parse::<i64>().ok());
        let Some(book) = num("book") else { return err(StatusCode::BAD_REQUEST, "which logbook?") };
        let before = num("before").map(|t| (t, num("before_id").unwrap_or(i64::MAX)));
        let limit = num("limit").unwrap_or(200).clamp(1, 5000) as usize;
        let rows = app.log.db.qsos(book, q.get("q").map(String::as_str).unwrap_or(""), limit, before);
        Json(serde_json::json!({ "qsos": rows })).into_response()
    }

    #[derive(serde::Deserialize)]
    pub struct QsoIn {
        book: Option<i64>,
        fields: Fields,
        /// (an edit) its updated_ms as the page read it: refused if it has changed since.
        if_updated: Option<i64>,
        /// (a new QSO) the services the session logging it doesn't upload its QSOs to.
        #[serde(default)]
        uploads_off: Vec<String>,
    }

    /// A serial sent to another QSO in the book too: a warning to show (it went out already: logged all the same).
    fn serial_warning(app: &App, r: &station::logbook::QsoRow) -> Option<String> {
        let stx = r.fields.get("STX")?;
        let others = app.log.db.serial_clash(r.book, r.id, stx);
        (!others.is_empty()).then(|| format!("serial {stx} was sent to {} too", others.join(", ")))
    }

    pub async fn qso_add(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(q): Json<QsoIn>,
    ) -> Response {
        guard!(app, peer, h, true);
        let Some(book) = q.book else { return err(StatusCode::BAD_REQUEST, "which logbook?") };
        match app.log.db.qso_add_from(book, &q.fields, &q.uploads_off) {
            Ok(r) => {
                tracing::info!("logged {} in logbook {book}", r.fields.get("CALL").map(String::as_str).unwrap_or(""));
                app.log.changed();
                Json(serde_json::json!({ "qso": r, "warning": serial_warning(&app, &r) })).into_response()
            }
            Err(e) => bad(e),
        }
    }

    pub async fn qso_update(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
        Json(q): Json<QsoIn>,
    ) -> Response {
        guard!(app, peer, h, true);
        match app.log.db.qso_update(id, q.book, &q.fields, q.if_updated) {
            Ok(r) => {
                app.log.changed();
                Json(serde_json::json!({ "qso": r, "warning": serial_warning(&app, &r) })).into_response()
            }
            Err(e) if e == station::logbook::CONFLICT => err(StatusCode::CONFLICT, e),
            Err(e) => bad(e),
        }
    }

    pub async fn qso_delete(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
    ) -> Response {
        guard!(app, peer, h, true);
        match app.log.db.qso_delete(id) {
            Ok(()) => {
                app.log.changed();
                Json(serde_json::json!({ "ok": true })).into_response()
            }
            Err(e) => bad(e),
        }
    }

    /// Every QSO in every book, column by column (smaller than a list of objects): what the pages look calls up in.
    pub async fn index(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        guard!(app, peer, h, false);
        let version = app.log.version();
        let rows = app.log.db.qso_index();
        Json(serde_json::json!({
            "version": version,
            "id": rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            "book": rows.iter().map(|r| r.book).collect::<Vec<_>>(),
            "call": rows.iter().map(|r| r.call.as_str()).collect::<Vec<_>>(),
            "at": rows.iter().map(|r| r.start_ms).collect::<Vec<_>>(),
            "band": rows.iter().map(|r| r.band.as_str()).collect::<Vec<_>>(),
            "mode": rows.iter().map(|r| r.mode.as_str()).collect::<Vec<_>>(),
            "grid": rows.iter().map(|r| r.grid.as_str()).collect::<Vec<_>>(),
            "conf": rows.iter().map(|r| u8::from(r.confirmed)).collect::<Vec<_>>(),
        }))
        .into_response()
    }

    /// A file name's part from a logbook's name: letters, digits, dashes.
    fn file_part(s: &str) -> String {
        let p: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
        p.trim_matches('_').to_string()
    }

    pub async fn export(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, false);
        let Some(book) = q.get("book").and_then(|v| v.parse::<i64>().ok()).and_then(|id| app.log.db.logbook(id)) else {
            return err(StatusCode::NOT_FOUND, "no such logbook");
        };
        let recs = app.log.db.qsos_all(book.id);
        let now = station::now_ms();
        let version = env!("CARGO_PKG_VERSION");
        let adx = q.get("format").is_some_and(|f| f.eq_ignore_ascii_case("adx"));
        let body = if adx { adif::write_adx(&recs, now, version) } else { adif::write_adi(&recs, now, version) };
        let (d, _) = adif::date_time(now);
        let name = format!("{}-{d}.{}", file_part(&book.name), if adx { "adx" } else { "adi" });
        (
            [
                (
                    header::CONTENT_TYPE,
                    if adx {
                        "application/xml; charset=utf-8".to_string()
                    } else {
                        "text/plain; charset=utf-8".to_string()
                    },
                ),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
            ],
            body,
        )
            .into_response()
    }

    pub async fn import(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
        body: axum::body::Bytes,
    ) -> Response {
        guard!(app, peer, h, true);
        let Some(book) = q.get("book").and_then(|v| v.parse::<i64>().ok()) else {
            return err(StatusCode::BAD_REQUEST, "which logbook?");
        };
        // (ADIF is ASCII, or UTF-8; a file in another encoding: its bytes as Latin-1, as old loggers wrote it)
        let text = match String::from_utf8(body.to_vec()) {
            Ok(t) => t,
            Err(_) => body.iter().map(|&b| b as char).collect(),
        };
        let db = app.log.db.clone();
        let r = tokio::task::spawn_blocking(move || {
            let (_, recs) = adif::read(&text);
            (recs.len(), db.qso_import(book, &recs))
        })
        .await;
        match r {
            Ok((n, Ok(r))) => {
                tracing::info!(
                    "logbook {book}: imported {} of {n} records ({} already there, {} not QSOs)",
                    r.added,
                    r.duplicates,
                    r.invalid.len()
                );
                if r.added > 0 {
                    app.log.changed();
                }
                Json(serde_json::json!({ "records": n, "added": r.added, "duplicates": r.duplicates, "invalid": r.invalid })).into_response()
            }
            Ok((_, Err(e))) => bad(e),
            Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "the import failed"),
        }
    }
}
