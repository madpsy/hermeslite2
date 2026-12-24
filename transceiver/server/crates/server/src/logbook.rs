//! The logbooks over HTTP, for every page and session alike (they're the station's: `station::logbook`), and their
//! version, which moves at every change: each page's receive connection is sent it (rx.rs: LogVersion), so a QSO one
//! operator logs shows on every other page at once (on the connection it has already: no other held open).
//!
//! `/api/log/books` (GET, POST), `/api/log/books/{id}` (PUT, DELETE ?confirm=its name), `/api/log/qsos` (GET
//! ?book=&q=&limit=&before=&before_id=, POST {book, fields}), `/api/log/qsos/{id}` (PUT {book?, fields}, DELETE),
//! `/api/log/index` (every QSO briefly), `/api/log/export?book=&format=adi|adx`, `/api/log/import?book=` (the file
//! as the body). Many QSOs at once (`station::logedit`): `/api/log/batch` (POST {of, act, stamp?, dry}),
//! `/api/log/export` (POST {of, format}), `/api/log/duplicates?book=&minutes=`; what was changed and deleted:
//! `/api/log/history`, `/api/log/undo` (POST {batch}), `/api/log/deleted?q=`, `/api/log/restore` (POST {ids, into?});
//! `/api/log/unmatched` (confirmations that fit no QSO). All for those who may operate; changes only from this server's
//! own page.

use station::Db;
use std::sync::Arc;
use tokio::sync::watch;

pub struct Log {
    pub db: Arc<Db>,
    version: watch::Sender<u64>,
    /// Its ADIF copies.
    pub copies: crate::adifcopy::Copies,
}

impl Log {
    /// The logbooks, with one to start in ("Main") if there are none.
    pub fn new(db: Arc<Db>) -> Self {
        if db.logbooks().is_empty()
            && let Err(e) = db.logbook_create(&station::logbook::Logbook { name: "Main".into(), ..Default::default() })
        {
            tracing::error!("logbook: making the first: {e}");
        }
        Log { db, version: watch::channel(station::now_ms() as u64).0, copies: Default::default() }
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

    /// Whether any page is connected.
    pub fn watched(&self) -> bool {
        self.version.receiver_count() > 0
    }
}

/// What was changed or deleted over a month ago forgotten: at the start, and every few hours.
pub fn start(app: Arc<crate::App>) {
    tokio::spawn(async move {
        let mut t = tokio::time::interval(std::time::Duration::from_secs(4 * 3600));
        while !*app.stopping.borrow() {
            t.tick().await;
            let a = app.clone();
            let _ = tokio::task::spawn_blocking(move || a.log.db.log_forget_old(station::now_ms())).await;
        }
    });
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
    use station::logedit::{self, Action, Select};
    use station::logfilter::Filter;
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
        Json(serde_json::json!({ "books": app.log.db.logbooks(), "version": app.log.version(), "scp": crate::scp::info(&app.log.db), "uploads": app.log.db.log_upload_problems(), "copies_error": app.log.copies.error().map(|e| e.0) })).into_response()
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
                crate::contests::forget(&app.log.db, id);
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
        // (f: a filter by field, as JSON)
        let filter: Filter = match q.get("f").filter(|f| !f.is_empty()).map(|f| serde_json::from_str(f)) {
            None => Filter::default(),
            Some(Ok(f)) => f,
            Some(Err(_)) => return err(StatusCode::BAD_REQUEST, "the filter can't be read"),
        };
        let search = q.get("q").cloned().unwrap_or_default();
        let db = app.log.db.clone();
        work(move || {
            let rows = db.qsos_where(book, &search, &filter, limit, before)?;
            // (how many match, with the first page)
            let total = match before {
                None if rows.len() < limit => Some(rows.len() as i64),
                None => Some(db.qsos_count(book, &search, &filter)?),
                Some(_) => None,
            };
            Ok(serde_json::json!({ "qsos": rows, "total": total }))
        })
        .await
    }

    /// Work on the database that may take a while, off the network's threads: its answer, or its refusal.
    async fn work(f: impl FnOnce() -> Result<serde_json::Value, String> + Send + 'static) -> Response {
        match tokio::task::spawn_blocking(f).await {
            Ok(Ok(v)) => Json(v).into_response(),
            Ok(Err(e)) if e == logedit::MOVED_ON => err(StatusCode::CONFLICT, e),
            Ok(Err(e)) => bad(e),
            Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "that failed"),
        }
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
        /// (a new QSO) the session logging it: its WSJT-X UDP listener is told.
        #[serde(default)]
        session: String,
        /// (an edit) made by the page itself (a name looked up): not among the changes to undo.
        #[serde(default)]
        auto: bool,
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
        // (the sun's figures of its time, unless it has its own)
        let mut fields = q.fields;
        let started = adif::qso(&fields).map(|x| x.start_ms).unwrap_or(0);
        for (k, v) in app.solar.figures(started).into_iter().flatten() {
            fields.entry(k.into()).or_insert(v);
        }
        match app.log.db.qso_add_from(book, &fields, &q.uploads_off) {
            Ok(r) => {
                tracing::info!("logged {} in logbook {book}", r.fields.get("CALL").map(String::as_str).unwrap_or(""));
                app.log.changed();
                if !q.session.is_empty() {
                    app.reporting.udp.logged(&q.session, &r.fields);
                }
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
        match app.log.db.qso_update_kept(id, q.book, &q.fields, q.if_updated, !q.auto) {
            Ok((r, batch)) => {
                app.log.changed();
                Json(serde_json::json!({ "qso": r, "warning": serial_warning(&app, &r), "batch": batch }))
                    .into_response()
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
            Ok(batch) => {
                app.log.changed();
                Json(serde_json::json!({ "ok": true, "batch": batch })).into_response()
            }
            Err(e) => bad(e),
        }
    }

    #[derive(serde::Deserialize)]
    pub struct BatchIn {
        of: Select,
        act: Action,
        /// The stamp it was tried with.
        stamp: Option<String>,
        /// Only tried: what it would do.
        #[serde(default)]
        dry: bool,
    }

    /// The most QSOs one batch takes.
    const MANY: usize = 200_000;

    pub async fn batch(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(b): Json<BatchIn>,
    ) -> Response {
        guard!(app, peer, h, true);
        if !b.dry && b.stamp.is_none() {
            return err(StatusCode::BAD_REQUEST, "look at what it will do first");
        }
        if matches!(&b.of, Select::Ids { ids } if ids.len() > MANY) {
            return err(StatusCode::BAD_REQUEST, "too many QSOs at once");
        }
        work(move || {
            let r = app.log.db.log_batch(&b.of, &b.act, b.stamp.as_deref(), b.dry)?;
            if r.batch.is_some() {
                tracing::info!("logbook: {}", r.what);
                app.log.changed();
                app.uploads.wake();
            }
            serde_json::to_value(r).map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn history(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        guard!(app, peer, h, false);
        Json(serde_json::json!({ "changes": app.log.db.log_history(200) })).into_response()
    }

    #[derive(serde::Deserialize)]
    pub struct UndoIn {
        batch: i64,
    }

    pub async fn undo(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(u): Json<UndoIn>,
    ) -> Response {
        guard!(app, peer, h, true);
        work(move || {
            let r = app.log.db.log_undo(u.batch)?;
            app.log.changed();
            serde_json::to_value(r).map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn deleted(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, false);
        let (rows, n) = app.log.db.log_trash(q.get("q").map(String::as_str).unwrap_or(""), 500);
        Json(serde_json::json!({ "qsos": rows, "total": n, "kept_ms": logedit::KEEP_MS })).into_response()
    }

    #[derive(serde::Deserialize)]
    pub struct RestoreIn {
        ids: Vec<i64>,
        into: Option<i64>,
    }

    pub async fn restore(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(r): Json<RestoreIn>,
    ) -> Response {
        guard!(app, peer, h, true);
        work(move || {
            let r = app.log.db.log_restore(&r.ids, r.into)?;
            app.log.changed();
            serde_json::to_value(r).map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn duplicates(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, false);
        let num = |k: &str| q.get(k).and_then(|v| v.parse::<i64>().ok());
        let Some(book) = num("book") else { return err(StatusCode::BAD_REQUEST, "which logbook?") };
        let minutes = num("minutes").unwrap_or(5);
        work(move || {
            let (groups, n) = app.log.db.log_duplicates(book, minutes, 200)?;
            Ok(serde_json::json!({ "groups": groups, "total": n }))
        })
        .await
    }

    /// The confirmations that came for a call in the log and fitted none of its QSOs.
    pub async fn unmatched(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        guard!(app, peer, h, false);
        Json(serde_json::json!({ "unmatched": app.log.db.log_unmatched() })).into_response()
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
            "state": rows.iter().map(|r| r.state.as_str()).collect::<Vec<_>>(),
            "cqz": rows.iter().map(|r| r.cqz).collect::<Vec<_>>(),
            "exch": rows.iter().map(|r| r.exch.as_str()).collect::<Vec<_>>(),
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
        let adx = q.get("format").is_some_and(|f| f.eq_ignore_ascii_case("adx"));
        file(&app.log.db.qsos_all(book.id), &file_part(&book.name), adx)
    }

    #[derive(serde::Deserialize)]
    pub struct ExportIn {
        of: Select,
        #[serde(default)]
        format: String,
    }

    /// The QSOs chosen, as a file.
    pub async fn export_chosen(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(x): Json<ExportIn>,
    ) -> Response {
        guard!(app, peer, h, true);
        let adx = x.format.eq_ignore_ascii_case("adx");
        match tokio::task::spawn_blocking(move || {
            app.log.db.log_chosen(&x.of).map(|recs| file(&recs, &format!("{}-QSOs", recs.len()), adx))
        })
        .await
        {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => bad(e),
            Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "the export failed"),
        }
    }

    /// QSOs as a file to save.
    fn file(recs: &[Fields], name: &str, adx: bool) -> Response {
        let now = station::now_ms();
        let version = env!("CARGO_PKG_VERSION");
        let body = if adx { adif::write_adx(recs, now, version) } else { adif::write_adi(recs, now, version) };
        let (d, _) = adif::date_time(now);
        let name = format!("{name}-{d}.{}", if adx { "adx" } else { "adi" });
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
