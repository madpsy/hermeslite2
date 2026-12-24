//! The uploader: sends each logbook's QSOs to the services it is set to (QRZ.com's logbook, Club Log, eQSL, LoTW)
//! and to the operator's other loggers (`loggers`), from the work `station::upload` keeps in the database (queued there with each QSO logged, edited or deleted).
//! One task, every few seconds (and at once when the settings change): what's due, service by service; a failure
//! tried again later and later and then given up, a service whose account is refused stopped (`services`).
//!
//! The settings are a logbook's (its callsign's accounts): each page sees them, never the secrets in them (keys,
//! passwords), which the server keeps and doesn't give back, only whether each is set; a secret left empty when the
//! settings are saved is kept as it was.
//!
//! `/api/log/uploads?book=` (GET: every service's settings, counts and failures; PUT ?service=: one's settings),
//! `/api/log/uploads/test` (POST ?book=&service=, the settings as typed: tried without saving), `/retry`
//! (?book=&service=[&job=]), `/queue` (?book=&service=: what hasn't been sent, sent), `/drop` (?book=&service=&job=),
//! `/mark` and `/seen` (?qso=&service=: a QSO marked sent by hand; its "changed" mark cleared).

pub mod confirm;
pub mod loggers;
pub mod lotw;
pub mod services;

use crate::App;
use serde_json::{Map, Value, json};
use station::upload::{self, Job, Service};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How a try went.
#[derive(Debug)]
pub enum Outcome {
    /// Done: what the service has of it now (its id there, ...).
    Sent(Map<String, Value>),
    /// Not now (the service busy, down, unreachable): later.
    Retry(String),
    /// The service refused this QSO: given up until it's retried by hand.
    Reject(String),
    /// The service refused the account (or the settings are wrong for every QSO): nothing more sent to it until
    /// the settings are saved, or it's retried.
    Hold(String),
    /// It may have arrived, or not, and nothing will say which: given up, and never sent again by itself.
    Unsure(String),
}

#[derive(Default)]
pub struct Uploads {
    wake: tokio::sync::Notify,
    /// When each (logbook, service) was last tested: tests a few seconds apart at most.
    tested: Mutex<HashMap<(i64, String), Instant>>,
    /// The earliest the next Club Log request may go, per account (its email).
    clublog_next: Mutex<HashMap<String, Instant>>,
    /// The confirmation downloads running (their logins).
    downloads: Mutex<std::collections::HashSet<String>>,
}

impl Uploads {
    /// A login's download begun: false if one is running already.
    pub fn download_begin(&self, login: &str) -> bool {
        self.downloads.lock().unwrap_or_else(|e| e.into_inner()).insert(login.to_string())
    }

    pub fn download_end(&self, login: &str) {
        self.downloads.lock().unwrap_or_else(|e| e.into_inner()).remove(login);
    }

    pub fn downloading(&self, login: &str) -> bool {
        self.downloads.lock().unwrap_or_else(|e| e.into_inner()).contains(login)
    }

    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Whether a Club Log request may go now for this account; if so, the next not for `CLUBLOG_GAP`.
    fn clublog_turn(&self, email: &str) -> bool {
        let mut m = self.clublog_next.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let key = email.trim().to_ascii_lowercase();
        if m.get(&key).is_some_and(|t| *t > now) {
            return false;
        }
        m.insert(key, now + services::CLUBLOG_GAP);
        true
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Settings: a logbook's (on or off, the account it uses, how long QSOs wait) and an account's (its credentials)

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    Secs,
    /// Text, short ("" not kept).
    Text,
}

/// A logbook's settings for a service (besides the account it uses).
fn book_spec(service: &str) -> &'static [(&'static str, Kind)] {
    use Kind::*;
    if upload::follows_changes(service) {
        &[("enabled", Bool), ("delay_s", Secs), ("delete_remote", Bool)]
    } else if service == "lotw" {
        // (where its station is: lotw::BOOK_FIELDS)
        &[
            ("enabled", Bool),
            ("delay_s", Secs),
            ("dxcc", Text),
            ("cq", Text),
            ("itu", Text),
            ("state", Text),
            ("cnty", Text),
            ("iota", Text),
        ]
    } else {
        &[("enabled", Bool), ("delay_s", Secs)]
    }
}

/// An account's settings that a page may see, and its secrets (kept here, never sent back).
fn account_spec(service: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match service {
        "qrz" => (&[], &["api_key"]),
        "clublog" => (&["email"], &["password", "app_key"]),
        "eqsl" => (&["user", "qth_nickname"], &["password"]),
        // (its callsign certificates kept apart: lotw_certs)
        "lotw" => (&["web_user"], &["web_password"]),
        "cloudlog" | "wavelog" => (&["url", "station_id"], &["api_key"]),
        "hrdlog" => (&[], &["code"]),
        "n1mm" | "n3fjp" | "dxkeeper" => (&["host", "port"], &[]),
        "adif" => (&["host", "port", "proto"], &[]),
        _ => (&[], &[]),
    }
}

fn text_ok(k: &str, v: &Value) -> Result<String, String> {
    let s = v.as_str().ok_or(format!("{k}: text"))?.trim();
    if s.len() > 512 || s.chars().any(char::is_control) {
        return Err(format!("{k}: too long, or not text"));
    }
    Ok(s.to_string())
}

/// A logbook's settings as a page sent them, onto those kept: only its own (anything else ignored), each checked.
/// (The account is checked by the caller.)
pub fn merge_book(
    service: &str,
    kept: &Map<String, Value>,
    given: &Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    if !upload::SERVICES.contains(&service) {
        return Err("no such service".into());
    }
    let mut out = Map::new();
    for (k, kind) in book_spec(service) {
        let Some(v) = given.get(*k).or_else(|| kept.get(*k)).filter(|v| !v.is_null()) else { continue };
        let v = match kind {
            Kind::Bool => Value::Bool(v.as_bool().ok_or(format!("{k}: true or false"))?),
            Kind::Secs => {
                json!(v.as_i64().filter(|n| (0..=86_400).contains(n)).ok_or(format!("{k}: seconds, 0 to 86400"))?)
            }
            Kind::Text => {
                let t = text_ok(k, v)?;
                if t.is_empty() || t.len() > 64 {
                    continue;
                }
                // (an entity and zones by their numbers, as LoTW's certificates have them: 223, not England)
                if ["dxcc", "cq", "itu"].contains(k) && !(t.len() <= 3 && t.bytes().all(|b| b.is_ascii_digit())) {
                    return Err(format!(
                        "{k}: its number ({})",
                        if *k == "dxcc" { "223 for England, 291 for the USA" } else { "1 to 90" }
                    ));
                }
                let t = if ["dxcc", "cq", "itu"].contains(k) { t.trim_start_matches('0').to_string() } else { t };
                if t.is_empty() {
                    continue;
                }
                Value::String(t)
            }
        };
        out.insert(k.to_string(), v);
    }
    match given.get("account").or_else(|| kept.get("account")) {
        Some(Value::Number(n)) => {
            out.insert("account".into(), json!(n.as_i64().ok_or("account: which?")?));
        }
        None | Some(Value::Null) => {}
        _ => return Err("account: which?".into()),
    }
    Ok(out)
}

/// An account's settings as a page sent them, onto those kept: only the service's own, each checked; a secret
/// empty or left out kept, one named in "clear" removed.
pub fn merge_account(
    service: &str,
    kept: &Map<String, Value>,
    given: &Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    if !upload::SERVICES.contains(&service) {
        return Err("no such service".into());
    }
    let (public, secrets) = account_spec(service);
    let mut out = Map::new();
    for k in public {
        if let Some(v) = given.get(*k).or_else(|| kept.get(*k)).filter(|v| !v.is_null()) {
            out.insert(k.to_string(), Value::String(loggers::check(service, k, &text_ok(k, v)?)?));
        }
    }
    let clear: Vec<&str> = given
        .get("clear")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    for k in secrets {
        let typed = given.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        if let Some(t) = typed {
            out.insert(k.to_string(), Value::String(text_ok(k, &json!(t))?));
        } else if !clear.contains(k)
            && let Some(v) = kept.get(*k)
        {
            out.insert(k.to_string(), v.clone());
        }
    }
    Ok(out)
}

/// A callsign as an account takes it: letters, digits and '/', 3 to 16.
fn callsign_ok(c: &str) -> Result<String, String> {
    let c = c.trim().to_ascii_uppercase();
    if !(3..=16).contains(&c.len())
        || !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '/')
        || !c.chars().any(|ch| ch.is_ascii_digit())
    {
        return Err("the account's callsign, as it's on the air (G4ABC, M9PSY/P)".into());
    }
    Ok(c)
}

/// What a service needs before it can be switched on (None: it has it).
fn missing(service: &str, s: &Service) -> Option<&'static str> {
    if s.account.is_none() {
        return Some(if loggers::is(service) { "set it up first" } else { "choose an account for it (or make one)" });
    }
    let has = |k: &str| !s.text(k).is_empty();
    match service {
        "qrz" if !has("api_key") => Some("the QRZ.com account needs its logbook's API key"),
        "clublog" if !has("email") || !has("password") => Some("the Club Log account needs its email and password"),
        "clublog" if !has("app_key") => {
            Some("the Club Log account needs an API key (Club Log gives one to each program: ask its helpdesk)")
        }
        "eqsl" if !has("user") || !has("password") => Some("the eQSL account needs its user and password"),
        _ => loggers::missing(service, s),
    }
}

/// A logbook's settings as a page may see them, defaults filled in.
fn book_view(service: &str, s: &Service) -> Map<String, Value> {
    let mut c = Map::new();
    for (k, _) in book_spec(service) {
        if let Some(v) = s.config.get(*k) {
            c.insert(k.to_string(), v.clone());
        }
    }
    c.entry("enabled").or_insert(json!(false));
    c.entry("delay_s").or_insert(json!(upload::default_delay_s(service)));
    if upload::follows_changes(service) {
        c.entry("delete_remote").or_insert(json!(true));
    }
    c.insert("account".into(), s.account.as_ref().map(|a| json!(a.id)).unwrap_or(Value::Null));
    c
}

/// An account as a page may see it: no secret, only whether each is set.
fn account_view(a: &upload::Account, books: Vec<i64>) -> Value {
    let (public, secrets) = account_spec(&a.service);
    let get = |k: &str| a.config.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let config: Map<String, Value> = public.iter().map(|k| (k.to_string(), json!(get(k)))).collect();
    let set: Map<String, Value> = secrets.iter().map(|k| (k.to_string(), json!(!get(k).trim().is_empty()))).collect();
    json!({
        "id": a.id, "service": a.service, "callsign": a.callsign, "label": a.label, "config": config, "secrets": set,
        "held": a.held, "last_ok_ms": a.last_ok_ms, "last_error": a.last_error, "books": books,
    })
}

fn secrets_of(s: &Service) -> Vec<String> {
    let (_, secrets) = account_spec(&s.service);
    let mut v: Vec<String> = secrets.iter().map(|k| s.text(k)).filter(|x| !x.is_empty()).collect();
    // (and the account's names: a service's message has no need to repeat them either)
    for k in ["email", "user", "web_user"] {
        let t = s.text(k);
        if t.len() >= 3 {
            v.push(t);
        }
    }
    v
}

// ---------------------------------------------------------------------------------------------------------------
// The worker

pub fn start(app: Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                _ = app.uploads.wake.notified() => {}
                r = stopping.changed() => if r.is_err() || *stopping.borrow() { break },
            }
            let a = app.clone();
            match tokio::task::spawn_blocking(move || pass(&a)).await {
                Ok(true) => app.log.changed(),
                Ok(false) => {}
                Err(e) => tracing::error!("uploads: {e}"),
            }
        }
    });
}

fn stopping(app: &App) -> bool {
    *app.stopping.borrow()
}

/// One pass over what's due: true if anything changed.
fn pass(app: &App) -> bool {
    let db = &app.log.db;
    let jobs = db.log_jobs_due(station::now_ms(), 1000);
    if jobs.is_empty() {
        return false;
    }
    let mut groups: Vec<((i64, String), Vec<Job>)> = Vec::new();
    for j in jobs {
        match groups.iter_mut().find(|(k, _)| k.0 == j.book && k.1 == j.service) {
            Some((_, v)) => v.push(j),
            None => groups.push(((j.book, j.service.clone()), vec![j])),
        }
    }
    let mut changed = false;
    for ((book, service), jobs) in groups {
        if stopping(app) {
            break;
        }
        let Some(s) = db.log_service(book, &service) else { continue };
        if !s.enabled() || !s.held().is_empty() || s.account.is_none() {
            continue;
        }
        changed |= match service.as_str() {
            "lotw" => lotw::pass(app, &s, &jobs),
            "clublog" => clublog_pass(app, &s, &jobs),
            l if loggers::is(l) => loggers::pass(db, &s, &jobs, &|| stopping(app)),
            _ => {
                for j in jobs.iter().take(30) {
                    if stopping(app) {
                        break;
                    }
                    let o = match (service.as_str(), j.kind.as_str()) {
                        ("qrz", "send") => services::qrz_send(&s, j, &j.fields),
                        ("qrz", "delete") => services::qrz_delete(&s, j),
                        ("eqsl", "send") => services::eqsl_send(&s, &j.fields),
                        _ => Outcome::Reject(format!("{service} can't be asked to {}", j.kind)),
                    };
                    if apply(app, &s, j, o) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(if service == "eqsl" { 2000 } else { 500 }));
                }
                true
            }
        };
    }
    changed
}

/// Club Log: one request per `CLUBLOG_GAP` per account; a backlog of new QSOs (more than 10 of one callsign) as
/// one file.
fn clublog_pass(app: &App, s: &Service, jobs: &[Job]) -> bool {
    let email = s.text("email");
    if !app.uploads.clublog_turn(&email) {
        return false;
    }
    let call_of = |j: &Job| {
        let c = s.callsign();
        if c.is_empty() { j.fields.get("STATION_CALLSIGN").cloned().unwrap_or_default() } else { c }
    };
    let fresh: Vec<&Job> = jobs.iter().filter(|j| j.kind == "send" && j.sent.is_null()).collect();
    if fresh.len() > 10 {
        let call = call_of(fresh[0]);
        let batch: Vec<&Job> =
            fresh.into_iter().filter(|j| !call.is_empty() && call_of(j) == call).take(1000).collect();
        if batch.len() > 10 {
            tracing::info!("uploads: {} QSOs of logbook {} to Club Log as a file", batch.len(), s.book);
            let recs: Vec<_> = batch.iter().map(|j| j.fields.clone()).collect();
            let o = services::clublog_send_file(s, &call, &recs);
            for j in &batch {
                let o = match clone_outcome(&o) {
                    Outcome::Sent(mut e) => {
                        for (k, n) in
                            [("CALL", "call"), ("QSO_DATE", "qso_date"), ("TIME_ON", "time_on"), ("BAND", "band")]
                        {
                            e.insert(n.into(), json!(j.fields.get(k).cloned().unwrap_or_default()));
                        }
                        e.insert("station_call".into(), json!(call));
                        Outcome::Sent(e)
                    }
                    other => other,
                };
                if apply(app, s, j, o) {
                    break;
                }
            }
            return true;
        }
    }
    let j = &jobs[0];
    let o = if j.kind == "delete" { services::clublog_delete(s, j) } else { services::clublog_send(s, j, &j.fields) };
    apply(app, s, j, o);
    true
}

fn clone_outcome(o: &Outcome) -> Outcome {
    match o {
        Outcome::Sent(e) => Outcome::Sent(e.clone()),
        Outcome::Retry(m) => Outcome::Retry(m.clone()),
        Outcome::Reject(m) => Outcome::Reject(m.clone()),
        Outcome::Hold(m) => Outcome::Hold(m.clone()),
        Outcome::Unsure(m) => Outcome::Unsure(m.clone()),
    }
}

fn what(j: &Job) -> String {
    let call =
        j.fields.get("CALL").map(String::as_str).or_else(|| j.data.get("call").and_then(Value::as_str)).unwrap_or("?");
    format!("{} {call} (logbook {})", if j.kind == "delete" { "deleting" } else { "sending" }, j.book)
}

/// A try's outcome kept: true if the service was stopped.
fn apply(app: &App, s: &Service, j: &Job, o: Outcome) -> bool {
    settle(&app.log.db, s, j, o)
}

fn settle(db: &station::Db, s: &Service, j: &Job, o: Outcome) -> bool {
    let secrets = secrets_of(s);
    let r = |m: &str| services::redact(m, &secrets);
    match o {
        Outcome::Sent(mut e) => {
            let note = e.remove("note").and_then(|v| v.as_str().map(str::to_string));
            db.log_job_done(j, &j.fields, e);
            tracing::info!("uploads: {}: {} done", s.service, what(j));
            if let (Some(n), Some(a)) = (note, s.account_id()) {
                db.log_account_status(a, None, None, Some(&r(&n)));
            }
            false
        }
        Outcome::Retry(m) => {
            let tries = j.tries + 1;
            // (LoTW's kept trying however long it's down, as the reference tries at every run: an hour apart; and so
            // is a program on the operator's own computer, which may not be started for days)
            let give_up = tries >= upload::GIVE_UP && s.service != "lotw" && !upload::one_way(&s.service);
            tracing::warn!(
                "uploads: {}: {}: {}{}",
                s.service,
                what(j),
                r(&m),
                if give_up { " (given up)" } else { "" }
            );
            db.log_job_failed(j, &r(&m), give_up, station::now_ms() + loggers::again_ms(&s.service, tries));
            false
        }
        Outcome::Reject(m) => {
            tracing::warn!("uploads: {}: {}: {}", s.service, what(j), r(&m));
            db.log_job_failed(j, &r(&m), true, 0);
            false
        }
        Outcome::Unsure(m) => {
            tracing::warn!("uploads: {}: {}: {}", s.service, what(j), r(&m));
            db.log_job_unsure(j, &r(&m));
            false
        }
        Outcome::Hold(m) => {
            if upload::one_way(&s.service) {
                // (begun, but known not to have arrived: it waits, to go when the logger's put right)
                db.log_job_failed(j, &r(&m), false, station::now_ms());
            }
            tracing::warn!(
                "uploads: {} account {} ({}) stopped: {}",
                s.service,
                s.account_id().unwrap_or(0),
                s.callsign(),
                r(&m)
            );
            if let Some(a) = s.account_id() {
                db.log_account_status(a, Some(&r(&m)), None, Some(&r(&m)));
            }
            true
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// HTTP

pub mod api {
    use super::*;
    use crate::logbook::api::{err, may};
    use axum::Json;
    use axum::extract::{ConnectInfo, Path, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;

    type Q = Query<HashMap<String, String>>;

    macro_rules! guard {
        ($app:expr, $peer:expr, $h:expr, $change:expr) => {
            if let Err(r) = may(&$app, $peer, &$h, $change) {
                return r;
            }
        };
    }

    macro_rules! tri {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(r) => return r,
            }
        };
    }

    fn num(q: &HashMap<String, String>, k: &str) -> Option<i64> {
        q.get(k).and_then(|v| v.parse().ok())
    }

    /// The logbook and service asked for (both real).
    fn which(app: &App, q: &HashMap<String, String>) -> Result<(station::logbook::Logbook, String), Response> {
        let book = num(q, "book")
            .and_then(|b| app.log.db.logbook(b))
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "no such logbook"))?;
        let service = q.get("service").map(String::as_str).unwrap_or("");
        if !upload::SERVICES.contains(&service) {
            return Err(err(StatusCode::BAD_REQUEST, "no such service"));
        }
        Ok((book, service.to_string()))
    }

    fn service_or_default(app: &App, book: i64, service: &str) -> Service {
        app.log.db.log_service(book, service).unwrap_or(Service { book, service: service.into(), ..Default::default() })
    }

    /// Whether an account (its callsign) may serve a logbook (its station call): the same, or either none.
    fn fits(account_call: &str, book_call: &str) -> bool {
        account_call.is_empty() || book_call.trim().is_empty() || account_call.eq_ignore_ascii_case(book_call.trim())
    }

    fn view(app: &App, book: i64, service: &str) -> Value {
        let s = service_or_default(app, book, service);
        json!({
            "config": book_view(service, &s),
            "counts": app.log.db.log_counts(book, service),
            "failed": app.log.db.log_failed(book, service),
        })
    }

    fn accounts(app: &App) -> Vec<Value> {
        app.log.db.log_accounts().iter().map(|a| account_json(app, a, app.log.db.log_account_books(a.id))).collect()
    }

    /// An account as a page may see it, with a LoTW account's certificates (not their keys).
    fn account_json(app: &App, a: &upload::Account, books: Vec<i64>) -> Value {
        let mut v = account_view(a, books);
        if a.service == "lotw" {
            v["certs"] = Value::Array(app.log.db.lotw_certs(a.id).iter().map(lotw::cert_view).collect());
        }
        v
    }

    /// A logbook's uploads: each service's settings, counts and failures; every account (each with the logbooks
    /// using it).
    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, false);
        let Some(book) = num(&q, "book").filter(|b| app.log.db.logbook(*b).is_some()) else {
            return err(StatusCode::NOT_FOUND, "no such logbook");
        };
        let services: Map<String, Value> =
            upload::SERVICES.iter().map(|s| (s.to_string(), view(&app, book, s))).collect();
        // (where the page is: likely where the operator's other loggers run)
        let from = crate::visitors::client_ip(peer, &h);
        let here = if crate::visitors::private(from) { from.to_string() } else { String::new() };
        Json(json!({ "services": services, "accounts": accounts(&app), "here": here })).into_response()
    }

    /// A logbook's settings for a service: on or off, the account (none given while switching on: the one of the
    /// logbook's callsign, if there's one), how long QSOs wait.
    pub async fn put(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
        Json(given): Json<Map<String, Value>>,
    ) -> Response {
        guard!(app, peer, h, true);
        let (book, service) = tri!(which(&app, &q));
        let kept = service_or_default(&app, book.id, &service);
        let mut config = tri!(merge_book(&service, &kept.config, &given).map_err(|e| err(StatusCode::BAD_REQUEST, e)));
        let on = config.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        if on && !config.contains_key("account") {
            let mine: Vec<_> = app
                .log
                .db
                .log_accounts()
                .into_iter()
                .filter(|a| {
                    a.service == service
                        && !book.station_call.is_empty()
                        && a.callsign.eq_ignore_ascii_case(&book.station_call)
                })
                .collect();
            if mine.len() == 1 {
                config.insert("account".into(), json!(mine[0].id));
            }
        }
        let account = match config.get("account").and_then(Value::as_i64) {
            Some(id) => {
                let Some(a) = app.log.db.log_account(id).filter(|a| a.service == service) else {
                    return err(StatusCode::BAD_REQUEST, "no such account");
                };
                if !fits(&a.callsign, &book.station_call) {
                    return err(
                        StatusCode::BAD_REQUEST,
                        format!(
                            "that account is {}'s, and {} is {}'s logbook",
                            a.callsign, book.name, book.station_call
                        ),
                    );
                }
                Some(a)
            }
            None => None,
        };
        let next = Service { book: book.id, service: service.clone(), config: config.clone(), account };
        if on && let Some(m) = missing(&service, &next) {
            return err(StatusCode::BAD_REQUEST, m);
        }
        if on && service == "lotw" && next.account_id().is_some_and(|a| app.log.db.lotw_certs(a).is_empty()) {
            return err(
                StatusCode::BAD_REQUEST,
                "the LoTW account needs its callsign certificate: add the .p12 TQSL saves",
            );
        }
        if let Err(e) = app.log.db.log_service_save(book.id, &service, &config) {
            return err(StatusCode::BAD_REQUEST, e);
        }
        tracing::info!(
            "uploads: {service} for logbook {} {} (account {:?})",
            book.id,
            if on { "on" } else { "off" },
            next.account_id()
        );
        app.uploads.wake();
        app.log.changed();
        Json(view(&app, book.id, &service)).into_response()
    }

    /// An account from what a page sent: its service, callsign, label, settings (secrets left empty: kept).
    fn account_from(
        kept: Option<&upload::Account>,
        given: &Map<String, Value>,
    ) -> Result<(String, String, String, Map<String, Value>), String> {
        let service = kept
            .map(|a| a.service.clone())
            .or_else(|| given.get("service").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        let call = given
            .get("callsign")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| kept.map(|a| a.callsign.clone()))
            .unwrap_or_default();
        let label = match given.get("label") {
            Some(v) => text_ok("label", v)?,
            None => kept.map(|a| a.label.clone()).unwrap_or_default(),
        };
        let empty = Map::new();
        let config = merge_account(&service, kept.map(|a| &a.config).unwrap_or(&empty), given)?;
        // (a logger's the operator's own, for whatever callsign the logbook is: only HRDLog.net has users)
        let call = if call.trim().is_empty() && loggers::is(&service) && service != "hrdlog" {
            String::new()
        } else {
            callsign_ok(&call)?
        };
        Ok((service, call, label, config))
    }

    pub async fn account_create(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(given): Json<Map<String, Value>>,
    ) -> Response {
        guard!(app, peer, h, true);
        let (service, call, label, config) =
            tri!(account_from(None, &given).map_err(|e| err(StatusCode::BAD_REQUEST, e)));
        match app.log.db.log_account_create(&service, &call, &label, &config) {
            Ok(id) => {
                tracing::info!("uploads: {service} account {id} for {call} made");
                app.log.changed();
                Json(account_json(&app, &app.log.db.log_account(id).unwrap_or_default(), vec![])).into_response()
            }
            Err(e) => err(StatusCode::BAD_REQUEST, e),
        }
    }

    pub async fn account_update(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
        Json(given): Json<Map<String, Value>>,
    ) -> Response {
        guard!(app, peer, h, true);
        let Some(kept) = app.log.db.log_account(id) else { return err(StatusCode::NOT_FOUND, "no such account") };
        let (_, call, label, config) =
            tri!(account_from(Some(&kept), &given).map_err(|e| err(StatusCode::BAD_REQUEST, e)));
        // (its callsign changed: still the callsign of every logbook using it)
        let books = app.log.db.log_account_books(id);
        for b in books.iter().filter_map(|b| app.log.db.logbook(*b)) {
            if !fits(&call, &b.station_call) {
                return err(
                    StatusCode::BAD_REQUEST,
                    format!("{} ({}'s logbook) uses this account: it can't be {call}'s", b.name, b.station_call),
                );
            }
        }
        if let Err(e) = app.log.db.log_account_update(id, &call, &label, &config) {
            return err(StatusCode::BAD_REQUEST, e);
        }
        tracing::info!("uploads: {} account {id} ({call}) saved", kept.service);
        app.uploads.wake();
        app.log.changed();
        Json(account_json(&app, &app.log.db.log_account(id).unwrap_or_default(), books)).into_response()
    }

    pub async fn account_delete(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
    ) -> Response {
        guard!(app, peer, h, true);
        match app.log.db.log_account_delete(id) {
            Ok(n) => {
                tracing::info!("uploads: account {id} deleted ({n} logbook(s) no longer upload with it)");
                app.log.changed();
                Json(json!({ "unlinked": n })).into_response()
            }
            Err(e) => err(StatusCode::NOT_FOUND, e),
        }
    }

    /// An account's settings as typed tried (not saved): what the service says. `?id=` an account kept (its
    /// secrets used where none are typed); else a new one (the body names its service).
    pub async fn account_test(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
        Json(given): Json<Map<String, Value>>,
    ) -> Response {
        guard!(app, peer, h, true);
        let kept = match num(&q, "id") {
            Some(id) => match app.log.db.log_account(id) {
                Some(a) => Some(a),
                None => return err(StatusCode::NOT_FOUND, "no such account"),
            },
            None => None,
        };
        let (service, call, label, config) =
            tri!(account_from(kept.as_ref(), &given).map_err(|e| err(StatusCode::BAD_REQUEST, e)));
        {
            let gap = Duration::from_secs(match service.as_str() {
                "clublog" => 15,
                // (a logger of the operator's own: tried again as soon as its port is put right)
                l if upload::one_way(l) => 1,
                _ => 5,
            });
            let mut t = app.uploads.tested.lock().unwrap_or_else(|e| e.into_inner());
            let k = (kept.as_ref().map(|a| a.id).unwrap_or(0), service.clone());
            if t.get(&k).is_some_and(|at| at.elapsed() < gap) {
                return err(
                    StatusCode::TOO_MANY_REQUESTS,
                    format!("tested a moment ago: again in {} s", gap.as_secs()),
                );
            }
            t.insert(k, Instant::now());
        }
        let unchanged = kept.as_ref().is_some_and(|a| a.config == config && a.callsign == call);
        let account = upload::Account {
            id: kept.as_ref().map(|a| a.id).unwrap_or(0),
            service: service.clone(),
            callsign: call.clone(),
            label,
            config,
            ..Default::default()
        };
        let s = Service { book: 0, service: service.clone(), config: Map::new(), account: Some(account) };
        if service == "clublog" && !app.uploads.clublog_turn(&s.text("email")) {
            return err(StatusCode::TOO_MANY_REQUESTS, "Club Log was asked a moment ago: again in a few seconds");
        }
        let secrets = secrets_of(&s);
        let s2 = s.clone();
        let certs = kept.as_ref().map(|a| app.log.db.lotw_certs(a.id)).unwrap_or_default();
        let (r, locations) = tokio::task::spawn_blocking(move || match s2.service.as_str() {
            "qrz" => (services::qrz_test(&s2, &call), vec![]),
            "clublog" => (services::clublog_test(&s2, &call), vec![]),
            "eqsl" => (services::eqsl_test(&s2), vec![]),
            "lotw" => (services::lotw_test(&s2, &certs), vec![]),
            _ => loggers::test(&s2, &call),
        })
        .await
        .unwrap_or_else(|_| (Err("the test failed".into()), vec![]));
        // (the account as kept, working: if it was stopped, it starts again)
        if r.is_ok()
            && unchanged
            && let Some(a) = kept.as_ref().filter(|a| !a.held.is_empty())
        {
            app.log.db.log_account_status(a.id, Some(""), None, Some(""));
            app.uploads.wake();
            app.log.changed();
        }
        let (ok, message) = match r {
            Ok(m) => (true, services::redact(&m, &secrets)),
            Err(m) => (false, services::redact(&m, &secrets)),
        };
        tracing::info!(
            "uploads: {service} account {:?} tested: {}",
            kept.as_ref().map(|a| a.id),
            if ok { "ok" } else { "failed" }
        );
        Json(json!({ "ok": ok, "message": message, "locations": locations })).into_response()
    }

    /// A callsign certificate added to a LoTW account: the .p12 (base64, as `data`) read with its password, if it
    /// has one, and kept here with its key (in place of one of the same callsign and DXCC entity); the account's
    /// uploads that waited for one tried again.
    pub async fn cert_add(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
        Json(given): Json<Map<String, Value>>,
    ) -> Response {
        use base64::Engine as _;
        guard!(app, peer, h, true);
        let Some(a) = app.log.db.log_account(id).filter(|a| a.service == "lotw") else {
            return err(StatusCode::NOT_FOUND, "no such LoTW account");
        };
        let name = given.get("file_name").and_then(Value::as_str).unwrap_or("");
        let password = given.get("password").and_then(Value::as_str).unwrap_or("");
        let Some(bytes) = given
            .get("data")
            .and_then(Value::as_str)
            .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d.trim()).ok())
        else {
            return err(StatusCode::BAD_REQUEST, "no file");
        };
        if bytes.len() > 256 << 10 {
            return err(StatusCode::BAD_REQUEST, "that's too big for a callsign certificate (.p12)");
        }
        if let Some(why) = lotw::not_a_certificate(name, &bytes) {
            return err(StatusCode::BAD_REQUEST, why);
        }
        let password = password.to_string();
        let read = tokio::task::spawn_blocking(move || lotw::read_p12(&bytes, &password))
            .await
            .unwrap_or_else(|_| Err("it couldn't be read".into()));
        let c = match read {
            Ok(c) => c,
            Err(e) => return err(StatusCode::BAD_REQUEST, e),
        };
        let cert = station::lotw::LotwCert {
            account: id,
            callsign: c.callsign.clone(),
            dxcc: c.dxcc.clone(),
            name: c.name,
            valid_from_ms: c.valid_from_ms,
            valid_to_ms: c.valid_to_ms,
            qso_first: c.qso_first,
            qso_end: c.qso_end,
            cert_pem: c.cert_pem,
            key_der: c.key_der,
            ..Default::default()
        };
        let (cid, replaced) = match app.log.db.lotw_cert_store(&cert) {
            Ok(r) => r,
            Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
        tracing::info!(
            "uploads: LoTW account {id}: {} certificate for {} (DXCC {})",
            if replaced { "a new" } else { "a" },
            c.callsign,
            c.dxcc
        );
        for b in app.log.db.log_account_books(id) {
            app.log.db.log_retry(b, "lotw", None);
        }
        app.uploads.wake();
        app.log.changed();
        let kept = app.log.db.lotw_certs(id).into_iter().find(|c| c.id == cid).unwrap_or_default();
        Json(json!({ "cert": lotw::cert_view(&kept), "replaced": replaced, "account": account_json(&app, &a, app.log.db.log_account_books(id)) })).into_response()
    }

    pub async fn cert_delete(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path((id, cert)): Path<(i64, i64)>,
    ) -> Response {
        guard!(app, peer, h, true);
        if !app.log.db.lotw_cert_delete(id, cert) {
            return err(StatusCode::NOT_FOUND, "no such certificate");
        }
        tracing::info!("uploads: LoTW account {id}: certificate {cert} removed");
        app.log.changed();
        let a = app.log.db.log_account(id).unwrap_or_default();
        Json(json!({ "account": account_json(&app, &a, app.log.db.log_account_books(id)) })).into_response()
    }

    pub async fn retry(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, true);
        let (book, service) = tri!(which(&app, &q));
        let n = app.log.db.log_retry(book.id, &service, num(&q, "job"));
        app.uploads.wake();
        app.log.changed();
        Json(json!({ "retried": n })).into_response()
    }

    pub async fn queue(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, true);
        let (book, service) = tri!(which(&app, &q));
        if !service_or_default(&app, book.id, &service).enabled() {
            return err(StatusCode::BAD_REQUEST, "switch it on first");
        }
        match app.log.db.log_queue_unsent(book.id, &service) {
            Ok(n) => {
                tracing::info!("uploads: {n} QSO(s) of logbook {} queued for {service}", book.id);
                app.uploads.wake();
                app.log.changed();
                Json(json!({ "queued": n })).into_response()
            }
            Err(e) => err(StatusCode::BAD_REQUEST, e),
        }
    }

    pub async fn drop(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, true);
        let (book, service) = tri!(which(&app, &q));
        let Some(job) = num(&q, "job") else { return err(StatusCode::BAD_REQUEST, "which?") };
        if !app.log.db.log_job_drop(book.id, &service, job) {
            return err(StatusCode::NOT_FOUND, "not there (done or dropped already?)");
        }
        app.log.changed();
        Json(json!({ "ok": true })).into_response()
    }

    fn qso_service(q: &HashMap<String, String>) -> Result<(i64, String), Response> {
        let qso = num(q, "qso").ok_or_else(|| err(StatusCode::BAD_REQUEST, "which QSO?"))?;
        let service = q.get("service").cloned().unwrap_or_default();
        if !upload::SERVICES.contains(&service.as_str()) {
            return Err(err(StatusCode::BAD_REQUEST, "no such service"));
        }
        Ok((qso, service))
    }

    pub async fn mark(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, true);
        let (qso, service) = tri!(qso_service(&q));
        match app.log.db.log_mark_sent(qso, &service) {
            Ok(()) => {
                app.log.changed();
                Json(json!({ "ok": true })).into_response()
            }
            Err(e) => err(StatusCode::NOT_FOUND, e),
        }
    }

    pub async fn seen(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Q,
    ) -> Response {
        guard!(app, peer, h, true);
        let (qso, service) = tri!(qso_service(&q));
        app.log.db.log_clear_changed(qso, &service);
        app.log.changed();
        Json(json!({ "ok": true })).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn secrets_are_kept_when_left_empty_and_never_shown() {
        let kept = m(json!({ "email": "a@b.c", "password": "hunter22", "app_key": "KEY123" }));
        // saved with the password box empty: kept; the key typed anew: replaced; anything else ignored
        let next = merge_account(
            "clublog",
            &kept,
            &m(json!({ "password": "", "app_key": " NEWKEY ", "evil": "x", "enabled": true })),
        )
        .unwrap();
        assert_eq!(next.get("password"), Some(&json!("hunter22")));
        assert_eq!(next.get("app_key"), Some(&json!("NEWKEY")));
        assert!(!next.contains_key("evil") && !next.contains_key("enabled"));
        let cleared = merge_account("clublog", &next, &m(json!({ "clear": ["password"] }))).unwrap();
        assert!(!cleared.contains_key("password"));
        // what a page sees: no secret anywhere in it
        let a = upload::Account {
            id: 1,
            service: "clublog".into(),
            callsign: "MM3NDH".into(),
            config: next,
            ..Default::default()
        };
        let shown = account_view(&a, vec![1]).to_string();
        assert!(!shown.contains("hunter22") && !shown.contains("NEWKEY"), "{shown}");
        assert!(
            shown.contains("\"password\":true") && shown.contains("\"app_key\":true") && shown.contains("a@b.c"),
            "{shown}"
        );
        // a logbook's settings: its own only, checked
        let b = merge_book("qrz", &Map::new(), &m(json!({ "enabled": true, "account": 3, "api_key": "x" }))).unwrap();
        assert_eq!(b, m(json!({ "enabled": true, "account": 3 })));
        assert!(merge_book("qrz", &Map::new(), &m(json!({ "delay_s": -5 }))).is_err());
        assert!(merge_book("qrz", &Map::new(), &m(json!({ "enabled": "yes" }))).is_err());
        assert!(
            merge_book("eqsl", &Map::new(), &m(json!({ "delete_remote": true }))).unwrap().is_empty(),
            "eQSL can't delete"
        );
        // switched on without an account, or one without what it needs: refused
        let bare = Service { book: 1, service: "qrz".into(), config: m(json!({ "enabled": true })), account: None };
        assert!(missing("qrz", &bare).is_some());
        let keyless =
            Service { account: Some(upload::Account { service: "qrz".into(), ..Default::default() }), ..bare.clone() };
        assert!(missing("qrz", &keyless).is_some());
        let keyed = Service {
            account: Some(upload::Account {
                service: "qrz".into(),
                config: m(json!({ "api_key": "K" })),
                ..Default::default()
            }),
            ..bare
        };
        assert!(missing("qrz", &keyed).is_none());
        assert_eq!(callsign_ok(" mm3ndh/p ").unwrap(), "MM3NDH/P");
        assert!(callsign_ok("hello").is_err());
    }
}
