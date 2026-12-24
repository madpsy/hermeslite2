//! QRZ.com lookups through its XML data service (https://xmldata.qrz.com/xml/current/): one account for the server,
//! set in the Radios window (the password is kept here and never sent back to a page). A session key is got by
//! logging in, kept and used for lookups; QRZ ending it ("Session Timeout", "Invalid session key") means a new login
//! and the lookup again. A record comes with its picture (fetched here, from QRZ's own hosts only), and both are kept
//! in the database a week (a call not found, a day), so the same call asked again, from any window or after a
//! restart, costs QRZ nothing. The pages get everything from here: they never ask QRZ themselves.
//!
//! Every request carries the password or the session key in its query, so no error that reaches a page or the log
//! may carry the URL: errors are made here from what went wrong, and the secrets are taken out of them besides.

use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const API: &str = "https://xmldata.qrz.com/xml/current/";
const SETTING: &str = "qrz.account";
const AGENT: &str = concat!("hl2trx-", env!("CARGO_PKG_VERSION"));
const SESSION_LIFE: Duration = Duration::from_secs(20 * 3600);
/// The cache's source name in the database.
const CACHE: &str = "qrz";
const DAY_MS: i64 = 86_400_000;
/// A record kept this long; a call not found, `NOT_FOUND_MS`.
pub const CACHE_MS: i64 = 7 * DAY_MS;
pub const NOT_FOUND_MS: i64 = DAY_MS;
/// A picture this big at most.
const IMAGE_MAX: u64 = 2 << 20;

/// One request to QRZ: the query's parameters in, the reply's body out (or what went wrong, without the URL).
pub type Fetch = Arc<dyn Fn(&[(&str, &str)]) -> Result<String, String> + Send + Sync>;
/// A picture fetched: its bytes and type ("image/jpeg").
pub type FetchImage = Arc<dyn Fn(&str) -> Result<(Vec<u8>, String), String> + Send + Sync>;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Debug)]
pub struct Account {
    pub user: String,
    pub password: String,
}

/// A record: QRZ's fields as it names them ("call", "fname", "grid", "lat"…), only those it gave.
pub type Record = BTreeMap<String, String>;

#[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Found {
    pub record: Record,
    /// Where it's from (`lookup::SOURCES`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// What QRZ said besides (a free account gets part of a record: "A subscription is required…").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The picture's type, if one is kept with it ("image/jpeg"): the page gets it from /api/qrz/image.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image: String,
    /// When QRZ was asked (ms since 1970): the cache's age.
    #[serde(default)]
    pub at_ms: i64,
}

#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Login {
    /// The XML subscription's end ("non-subscriber" for a free account).
    pub sub_exp: String,
    /// Lookups made today on the account.
    pub count: String,
}

pub struct Qrz {
    db: Arc<station::Db>,
    account: Mutex<Option<Account>>,
    session: Mutex<Option<(String, Instant)>>,
    /// Held while signing in: lookups arriving together share one login.
    signing_in: Mutex<()>,
    /// The calls being fetched, each with its gate: a second ask for one waits for the first, then takes its answer
    /// from the cache (QRZ asked once).
    fetching: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    fetch: Fetch,
    fetch_image: FetchImage,
}

impl Qrz {
    pub fn new(db: Arc<station::Db>) -> Qrz {
        Qrz::with(db, http(), http_image())
    }

    pub fn with(db: Arc<station::Db>, fetch: Fetch, fetch_image: FetchImage) -> Qrz {
        let account =
            db.setting(SETTING).and_then(|j| serde_json::from_str::<Account>(&j).ok()).filter(|a| !a.user.is_empty());
        Qrz {
            db,
            account: Mutex::new(account),
            session: Mutex::new(None),
            signing_in: Mutex::new(()),
            fetching: Mutex::new(HashMap::new()),
            fetch,
            fetch_image,
        }
    }

    /// The account's user name, and whether a password is kept (the password itself never leaves).
    pub fn account(&self) -> (String, bool) {
        self.account.lock().as_ref().map(|a| (a.user.clone(), !a.password.is_empty())).unwrap_or_default()
    }

    /// The account set: an empty password keeps the one kept (for the same user); an empty user removes it.
    pub fn set_account(&self, user: &str, password: &str) {
        let mut a = self.account.lock();
        let next = next_account(a.as_ref(), user, password);
        self.db.set_setting(SETTING, next.as_ref().and_then(|a| serde_json::to_string(a).ok()).as_deref());
        let changed = a.as_ref() != next.as_ref();
        *a = next;
        // (another account: its own session, and its own view of QRZ: a free account sees less)
        if changed {
            *self.session.lock() = None;
            self.db.clear_cached(CACHE);
        }
    }

    /// A login with `user` and `password` (either empty: the kept one's), touching nothing kept: for the Test button.
    pub fn test(&self, user: &str, password: &str) -> Result<Login, String> {
        let kept = self.account.lock().clone().unwrap_or_default();
        let user = if user.trim().is_empty() { kept.user.clone() } else { user.trim().to_string() };
        let password = if !password.is_empty() {
            password.to_string()
        } else if user.eq_ignore_ascii_case(&kept.user) {
            kept.password.clone()
        } else {
            String::new()
        };
        if user.is_empty() || password.is_empty() {
            return Err("no user name and password to try".into());
        }
        self.login(&Account { user, password }).map(|(_, l)| l)
    }

    fn login(&self, a: &Account) -> Result<(String, Login), String> {
        let body = (self.fetch)(&[("username", &a.user), ("password", &a.password), ("agent", AGENT)])
            .map_err(|e| redact(&e, &[&a.password]))?;
        let s = section(&body, "Session").unwrap_or_default();
        if let Some(e) = s.get("Error") {
            return Err(redact(e, &[&a.password]));
        }
        let key = s.get("Key").cloned().filter(|k| !k.is_empty()).ok_or("QRZ gave no session")?;
        let login = Login {
            sub_exp: s.get("SubExp").cloned().unwrap_or_default(),
            count: s.get("Count").cloned().unwrap_or_default(),
        };
        Ok((key, login))
    }

    /// The session key: the one kept, or a new login (one at a time). `stale`: a key QRZ refused: a new login unless
    /// another has already replaced it.
    fn session(&self, stale: Option<&str>) -> Result<String, String> {
        let kept = || match &*self.session.lock() {
            Some((k, at)) if at.elapsed() < SESSION_LIFE && Some(k.as_str()) != stale => Some(k.clone()),
            _ => None,
        };
        if let Some(k) = kept() {
            return Ok(k);
        }
        let _one = self.signing_in.lock();
        // (signed in by another while this waited)
        if let Some(k) = kept() {
            return Ok(k);
        }
        let a = self.account.lock().clone().ok_or("no QRZ.com account: set one in Radios")?;
        if a.password.is_empty() {
            return Err("no QRZ.com password: set one in Radios".into());
        }
        let (key, l) = self.login(&a)?;
        tracing::info!(
            "QRZ.com: signed in as {} (subscription {})",
            a.user,
            if l.sub_exp.is_empty() { "?" } else { &l.sub_exp }
        );
        *self.session.lock() = Some((key.clone(), Instant::now()));
        Ok(key)
    }

    /// A call looked up (from the cache unless `fresh`): Ok(None) when QRZ hasn't it. Asked while the same call is
    /// being fetched, it waits for that and takes its answer.
    pub fn lookup(&self, raw: &str, fresh: bool) -> Result<Option<Found>, String> {
        let call = normalise(raw);
        if call.is_empty() || call.len() > 16 || !call.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err("not a call".into());
        }
        let started = station::now_ms();
        if !fresh && let Some(r) = self.from_cache(&call, 0) {
            return Ok(r);
        }
        let gate = self.fetching.lock().entry(call.clone()).or_default().clone();
        let r = {
            let _one = gate.lock();
            // (fetched by another while this waited: that answer, fresh enough even for a refresh)
            match self.from_cache(&call, started) {
                Some(r) => Ok(r),
                None => self.fetch_and_keep(&call),
            }
        };
        let mut f = self.fetching.lock();
        if Arc::strong_count(&gate) == 2 {
            f.remove(&call);
        }
        r
    }

    /// The cached answer for a call, kept after `since` (ms); None: none (or a "not found" a day old).
    fn from_cache(&self, call: &str, since: i64) -> Option<Option<Found>> {
        let (json, at) = self.db.cached(CACHE, call, CACHE_MS)?;
        if at <= since {
            return None;
        }
        match serde_json::from_str::<Option<Found>>(&json) {
            Ok(Some(f)) => Some(Some(f)),
            Ok(None) if station::now_ms() - at < NOT_FOUND_MS => Some(None),
            _ => None,
        }
    }

    /// QRZ asked, the picture fetched, both kept.
    fn fetch_and_keep(&self, call: &str) -> Result<Option<Found>, String> {
        let found = self.ask(call)?;
        // The picture with it, from QRZ's own hosts.
        let (found, data) = match found {
            Some(mut f) => {
                let mut data = Vec::new();
                if let Some(url) = f.record.get("image").filter(|u| qrz_host(u)) {
                    match (self.fetch_image)(url) {
                        Ok((d, t)) => (data, f.image) = (d, t),
                        Err(e) => tracing::info!("QRZ.com: {call}'s picture: {e}"),
                    }
                }
                (Some(f), data)
            }
            None => (None, Vec::new()),
        };
        if let Ok(j) = serde_json::to_string(&found) {
            self.db.put_cached(CACHE, call, &j, &data, CACHE_MS);
        }
        Ok(found)
    }

    /// A call's picture, as kept with its record: bytes and type.
    pub fn image(&self, raw: &str) -> Option<(Vec<u8>, String)> {
        let call = normalise(raw);
        let (json, _) = self.db.cached(CACHE, &call, CACHE_MS)?;
        let f = serde_json::from_str::<Option<Found>>(&json).ok()??;
        if f.image.is_empty() {
            return None;
        }
        Some((self.db.cached_data(CACHE, &call)?, f.image))
    }

    /// QRZ asked for a call (signing in, or again, as needed).
    fn ask(&self, call: &str) -> Result<Option<Found>, String> {
        let mut key = self.session(None)?;
        let mut again = true;
        loop {
            let body = (self.fetch)(&[("s", &key), ("callsign", call)]).map_err(|e| redact(&e, &[&key]))?;
            let s = section(&body, "Session").unwrap_or_default();
            let err = s.get("Error").cloned().unwrap_or_default();
            let lower = err.to_ascii_lowercase();
            if lower.contains("session timeout") || lower.contains("invalid session") {
                if !again {
                    return Err(format!("QRZ.com: {err}"));
                }
                again = false;
                key = self.session(Some(&key))?;
                continue;
            }
            if let Some(k) = s.get("Key").filter(|k| !k.is_empty() && **k != key) {
                *self.session.lock() = Some((k.clone(), Instant::now()));
            }
            return match section(&body, "Callsign") {
                Some(record) => Ok(Some(Found { record, note: err, at_ms: station::now_ms(), ..Default::default() })),
                None if lower.starts_with("not found") => Ok(None),
                None if !err.is_empty() => Err(format!("QRZ.com: {}", redact(&err, &[&key]))),
                None => Err("QRZ.com gave no record".into()),
            };
        }
    }
}

/// An account as typed over the one kept: an empty password keeps its own (for the same user), an empty user is none.
pub fn next_account(kept: Option<&Account>, user: &str, password: &str) -> Option<Account> {
    let user = user.trim();
    let same = kept.filter(|o| o.user.eq_ignore_ascii_case(user)).map(|o| o.password.clone()).unwrap_or_default();
    let password = if password.is_empty() { same } else { password.to_string() };
    (!user.is_empty()).then(|| Account { user: user.to_string(), password })
}

/// A picture's address on QRZ's own hosts (https, qrz.com or under it): the only ones fetched.
pub fn qrz_host(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    !rest.contains('@') && (host == "qrz.com" || host.ends_with(".qrz.com"))
}

/// The real picture fetch: an image, 2 MB at most.
pub fn http_image() -> FetchImage {
    Arc::new(|url: &str| {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .max_redirects(0)
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut r = agent.get(url).call().map_err(|e| match e {
            ureq::Error::StatusCode(c) => format!("HTTP {c}"),
            _ => "couldn't fetch it".into(),
        })?;
        let t = r
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if !matches!(t.as_str(), "image/jpeg" | "image/png" | "image/gif" | "image/webp") {
            return Err(format!("not a picture ({t})"));
        }
        let d = r
            .body_mut()
            .with_config()
            .limit(IMAGE_MAX)
            .read_to_vec()
            .map_err(|_| "too big, or cut short".to_string())?;
        Ok((d, t))
    })
}

/// The real QRZ: a GET to `API` with the parameters, 10 s at most.
fn http() -> Fetch {
    Arc::new(|params: &[(&str, &str)]| {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut req = agent.get(API);
        for (k, v) in params {
            req = req.query(*k, *v);
        }
        // (the error's kind only: its text may carry the URL, and so the password or session key)
        let mut r = req.call().map_err(|e| match e {
            ureq::Error::StatusCode(c) => format!("QRZ.com answered HTTP {c}"),
            ureq::Error::Timeout(_) => "QRZ.com didn't answer in time".into(),
            ureq::Error::HostNotFound => "QRZ.com not found (no DNS?)".into(),
            ureq::Error::ConnectionFailed => "couldn't connect to QRZ.com".into(),
            ureq::Error::Io(io) => format!("couldn't reach QRZ.com ({})", io.kind()),
            _ => "couldn't reach QRZ.com".into(),
        })?;
        r.body_mut()
            .with_config()
            .limit(256 << 10)
            .read_to_string()
            .map_err(|_| "QRZ.com's answer couldn't be read".into())
    })
}

/// Secrets out of a message.
fn redact(msg: &str, secrets: &[&str]) -> String {
    let mut m = msg.to_string();
    for s in secrets.iter().filter(|s| s.len() >= 3) {
        m = m.replace(*s, "***");
    }
    m
}

/// A call as QRZ files it: "MM3NDH/P", "G/MM3NDH", "W1AW/QRP" are MM3NDH, MM3NDH, W1AW (a suffix or a prefix taken
/// off; of two parts otherwise, the longer, or the second if as long).
pub fn normalise(call: &str) -> String {
    let call = call.trim().to_ascii_uppercase();
    let Some((left, right)) = call.split_once('/') else { return call };
    let right = right.split('/').next().unwrap_or("");
    const SUFFIXES: [&str; 10] = ["PORTABLE", "MOBILE", "QRP", "MM", "AM", "PM", "P", "M", "A", "B"];
    if SUFFIXES.contains(&right) || right.chars().all(|c| c.is_ascii_digit()) {
        return left.to_string();
    }
    if !left.is_empty() && left.len() <= 3 && left.chars().all(|c| c.is_ascii_alphabetic()) {
        return right.to_string();
    }
    // (as long as each other: the call, prefix/call being the usual form)
    if right.len() >= left.len() { right.to_string() } else { left.to_string() }
}

/// The fields of the first `<name>…</name>` in a QRZ reply (a flat element of simple fields), unescaped.
pub fn section(xml: &str, name: &str) -> Option<Record> {
    let open = format!("<{name}>");
    let i = xml.find(&open)? + open.len();
    let j = xml[i..].find(&format!("</{name}>"))? + i;
    let mut out = Record::new();
    let mut rest = &xml[i..j];
    while let Some(a) = rest.find('<') {
        rest = &rest[a + 1..];
        let Some(b) = rest.find('>') else { break };
        let tag = &rest[..b];
        rest = &rest[b + 1..];
        if tag.starts_with('/') || tag.starts_with('?') || tag.starts_with('!') || tag.ends_with('/') {
            continue;
        }
        let tag = tag.split_whitespace().next().unwrap_or("");
        let close = format!("</{tag}>");
        let Some(c) = rest.find(&close) else { continue };
        let v = unescape(rest[..c].trim());
        rest = &rest[c + close.len()..];
        if !tag.is_empty() && !v.is_empty() {
            out.insert(tag.to_string(), v);
        }
    }
    Some(out)
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(j) = rest.find(';').filter(|j| *j <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..j];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[j + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The pages' part, of every source (`lookup`): `/api/qrz` (GET: the sources in their order, each with its account;
/// PUT[?source=]: an account), `/api/qrz/order` (PUT: the order, and which are asked), `/api/qrz/test[?source=]` (POST:
/// try a login), `/api/qrz/lookup?call=X[&fresh=1]`, `/api/qrz/image?call=X[&from=]`. All for those who may operate (this machine, or
/// signed in): lookups spend the account's; changes only from this server's own page.
pub mod api {
    use crate::App;
    use crate::access::{self, Level};
    use crate::lookup::{self, Answer};
    use axum::Json;
    use axum::extract::{ConnectInfo, Query, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use std::collections::HashMap;
    use std::net::SocketAddr;
    use std::sync::Arc;

    fn may(app: &App, peer: SocketAddr, h: &HeaderMap, change: bool) -> Result<(), Response> {
        if app.access.level(peer, h) < Level::Full {
            return Err((StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "sign in to look calls up" })))
                .into_response());
        }
        if change && !access::same_origin(h) {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        Ok(())
    }

    fn err(status: StatusCode, e: impl Into<String>) -> Response {
        (status, Json(serde_json::json!({ "error": e.into() }))).into_response()
    }

    #[derive(serde::Deserialize, Default)]
    pub struct AccountIn {
        #[serde(default)]
        user: String,
        #[serde(default)]
        password: String,
    }

    fn accounts(app: &App) -> Response {
        let (user, password_set) = app.lookup.qrz.account();
        Json(serde_json::json!({ "user": user, "password_set": password_set, "sources": app.lookup.sources() }))
            .into_response()
    }

    /// The source meant: QRZ.com unless it says.
    fn source(q: &HashMap<String, String>) -> Result<String, Response> {
        let s = q.get("source").map_or("qrz", String::as_str);
        if lookup::SOURCES.contains(&s) { Ok(s.into()) } else { Err(err(StatusCode::BAD_REQUEST, "no such source")) }
    }

    pub async fn order(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(o): Json<Vec<lookup::Place>>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        app.lookup.set_order(o);
        accounts(&app)
    }

    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        accounts(&app)
    }

    pub async fn put(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Query<HashMap<String, String>>,
        Json(a): Json<AccountIn>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        let source = match source(&q) {
            Ok(s) => s,
            Err(r) => return r,
        };
        if a.user.len() > 64 || a.password.len() > 128 {
            return err(StatusCode::BAD_REQUEST, "too long");
        }
        app.lookup.set_account(&source, &a.user, &a.password);
        accounts(&app)
    }

    pub async fn test(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Query<HashMap<String, String>>,
        Json(a): Json<AccountIn>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        let source = match source(&q) {
            Ok(s) => s,
            Err(r) => return r,
        };
        if source != "qrz" {
            let l = app.lookup.clone();
            return match tokio::task::spawn_blocking(move || l.test(&source, &a.user, &a.password)).await {
                Ok(Ok(_)) => Json(serde_json::json!({ "ok": true })).into_response(),
                Ok(Err(e)) => Json(serde_json::json!({ "ok": false, "error": e })).into_response(),
                Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "the test failed"),
            };
        }
        let q = app.lookup.qrz.clone();
        match tokio::task::spawn_blocking(move || q.test(&a.user, &a.password)).await {
            Ok(Ok(l)) => {
                Json(serde_json::json!({ "ok": true, "sub_exp": l.sub_exp, "count": l.count })).into_response()
            }
            Ok(Err(e)) => Json(serde_json::json!({ "ok": false, "error": e })).into_response(),
            Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "the test failed"),
        }
    }

    pub async fn lookup(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Query<HashMap<String, String>>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        let call = q.get("call").cloned().unwrap_or_default();
        let fresh = q.get("fresh").is_some_and(|v| v == "1");
        let z = app.lookup.clone();
        match tokio::task::spawn_blocking(move || z.lookup(&call, fresh)).await {
            Ok(Ok(Answer::Found(f))) => Json(serde_json::json!({ "found": true, "result": f })).into_response(),
            Ok(Ok(Answer::None(asked))) => Json(serde_json::json!({ "found": false, "asked": asked })).into_response(),
            Ok(Err(e)) => err(StatusCode::BAD_GATEWAY, e),
            Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "the lookup failed"),
        }
    }

    pub async fn image(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Query<HashMap<String, String>>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        let get = |k: &str| q.get(k).map_or("", String::as_str);
        match app.lookup.image(get("from"), get("call")) {
            Some((d, t)) => ([(header::CONTENT_TYPE, t), (header::CACHE_CONTROL, "private, max-age=86400".into())], d)
                .into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const LOGIN_OK: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<QRZDatabase version="1.34" xmlns="http://xmldata.qrz.com">
  <Session><Key>KEY1</Key><Count>12</Count><SubExp>Wed Jan 1 12:34:03 2027</SubExp><GMTime>Sun Aug 16 03:51:47 2026</GMTime></Session>
</QRZDatabase>"#;

    fn record(call: &str, extra: &str) -> String {
        let img = if call == "G4ABC" {
            "<image>https://cdn-xml.qrz.com/x/g4abc.jpg</image>"
        } else {
            "<image>https://evil.example/k1free.jpg</image>"
        };
        format!(
            r#"<?xml version="1.0" ?><QRZDatabase version="1.34" xmlns="http://xmldata.qrz.com">
<Callsign><call>{call}</call><fname>Joe &amp; Ann</fname><name>Bloggs</name><addr2>Glasgow</addr2><country>Scotland</country><grid>IO75tv</grid><lat>55.86</lat><lon>-4.25</lon><cqzone>14</cqzone><email>x@example.com</email>{img}</Callsign>
<Session><Key>KEY1</Key>{extra}</Session></QRZDatabase>"#
        )
    }

    /// A fake QRZ: account "m9psy"/"secret"; G4ABC known; the first lookup's session may be timed out.
    struct Fake {
        calls: AtomicUsize,
        logins: AtomicUsize,
        timeout_first: bool,
    }
    fn fake(timeout_first: bool) -> (Arc<Fake>, Fetch) {
        let f = Arc::new(Fake { calls: AtomicUsize::new(0), logins: AtomicUsize::new(0), timeout_first });
        let g = f.clone();
        let fetch: Fetch = Arc::new(move |p: &[(&str, &str)]| {
            let get = |k: &str| p.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string());
            g.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(u) = get("username") {
                g.logins.fetch_add(1, Ordering::SeqCst);
                assert_eq!(get("agent").as_deref(), Some(AGENT));
                return Ok(if u.eq_ignore_ascii_case("m9psy") && get("password").as_deref() == Some("secret") {
                    LOGIN_OK.to_string()
                } else {
                    "<QRZDatabase><Session><Error>Username/password incorrect</Error></Session></QRZDatabase>".into()
                });
            }
            assert_eq!(get("s").as_deref(), Some("KEY1"));
            if g.timeout_first && g.logins.load(Ordering::SeqCst) == 1 {
                return Ok("<QRZDatabase><Session><Error>Session Timeout</Error></Session></QRZDatabase>".into());
            }
            match get("callsign").as_deref() {
                Some("G4ABC") => Ok(record("G4ABC", "")),
                Some("K1FREE") => {
                    Ok(record("K1FREE", "<Error>A subscription is required to access the complete record.</Error>"))
                }
                Some(c) => Ok(format!(
                    "<QRZDatabase><Session><Key>KEY1</Key><Error>Not found: {c}</Error></Session></QRZDatabase>"
                )),
                None => Err("no call".into()),
            }
        });
        (f, fetch)
    }
    fn acct(p: &str) -> Option<Account> {
        Some(Account { user: "m9psy".into(), password: p.into() })
    }

    /// A Qrz on a fresh database with `account`; pictures fetched counted (QRZ's host gives one, others fail).
    fn make(account: Option<Account>, fetch: Fetch) -> (Qrz, Arc<AtomicUsize>) {
        let db = Arc::new(station::Db::memory());
        if let Some(a) = account {
            db.set_setting(SETTING, Some(&serde_json::to_string(&a).unwrap()));
        }
        let pics = Arc::new(AtomicUsize::new(0));
        let p = pics.clone();
        let img: FetchImage = Arc::new(move |url: &str| {
            p.fetch_add(1, Ordering::SeqCst);
            assert!(qrz_host(url), "{url}");
            Ok((b"JPEGDATA".to_vec(), "image/jpeg".into()))
        });
        (Qrz::with(db, fetch, img), pics)
    }

    #[test]
    fn a_lookup_signs_in_once_and_is_cached_with_its_picture() {
        let (f, fetch) = fake(false);
        let (q, pics) = make(acct("secret"), fetch);
        let r = q.lookup("g4abc/p", false).unwrap().unwrap();
        assert_eq!(r.record["call"], "G4ABC");
        assert_eq!(r.record["fname"], "Joe & Ann");
        assert_eq!(r.record["grid"], "IO75tv");
        assert_eq!(r.note, "");
        assert_eq!(q.lookup("G4ABC", false).unwrap().unwrap().record["name"], "Bloggs");
        // one login, one lookup, one picture: the second came from the cache (the database)
        assert_eq!(
            (f.logins.load(Ordering::SeqCst), f.calls.load(Ordering::SeqCst), pics.load(Ordering::SeqCst)),
            (1, 2, 1)
        );
        assert_eq!(q.image("G4ABC/P"), Some((b"JPEGDATA".to_vec(), "image/jpeg".into())));
        assert_eq!(q.lookup("G4ABC", false).unwrap().unwrap().image, "image/jpeg");
        // a refresh asks QRZ again
        q.lookup("G4ABC", true).unwrap();
        assert_eq!((f.calls.load(Ordering::SeqCst), pics.load(Ordering::SeqCst)), (3, 2));
        // not found: None, and cached too
        assert_eq!(q.lookup("ZZ9ZZZ", false).unwrap(), None);
        assert_eq!(q.lookup("ZZ9ZZZ", false).unwrap(), None);
        assert_eq!(f.calls.load(Ordering::SeqCst), 4);
        assert_eq!(q.image("ZZ9ZZZ"), None);
        assert!(q.lookup("NOT A CALL", false).is_err());
    }

    #[test]
    fn a_timed_out_session_signs_in_again() {
        let (f, fetch) = fake(true);
        let q = make(acct("secret"), fetch).0;
        assert_eq!(q.lookup("G4ABC", false).unwrap().unwrap().record["call"], "G4ABC");
        assert_eq!(f.logins.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_free_account_gets_part_of_a_record_and_says_why() {
        let (_, fetch) = fake(false);
        let q = make(acct("secret"), fetch).0;
        let r = q.lookup("K1FREE", false).unwrap().unwrap();
        assert!(r.note.contains("subscription"));
        assert_eq!(r.record["call"], "K1FREE");
        // (its picture isn't on QRZ's hosts: not fetched)
        assert_eq!(r.image, "");
        assert_eq!(q.image("K1FREE"), None);
    }

    #[test]
    fn the_account_test_and_its_errors() {
        let (_, fetch) = fake(false);
        let q = make(acct("secret"), fetch).0;
        assert_eq!(q.test("", "").unwrap(), Login { sub_exp: "Wed Jan 1 12:34:03 2027".into(), count: "12".into() });
        // a typed password tried, not kept
        assert_eq!(q.test("m9psy", "wrong").unwrap_err(), "Username/password incorrect");
        assert!(q.test("", "").is_ok());
        // another user: the kept password isn't theirs to try
        assert!(q.test("g4abc", "").is_err());
        // no account: says so, asks nothing
        let (f, fetch) = fake(false);
        let none = make(None, fetch).0;
        assert!(none.lookup("G4ABC", false).unwrap_err().contains("Radios"));
        assert_eq!(f.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_password_is_kept_but_never_given_out() {
        let (_, fetch) = fake(false);
        let q = make(None, fetch).0;
        q.set_account("m9psy", "secret");
        assert_eq!(q.account(), ("m9psy".into(), true));
        // the user name again with no password: the password kept
        q.set_account("M9PSY", "");
        assert_eq!(q.account.lock().as_ref().unwrap().password, "secret");
        assert!(q.lookup("G4ABC", false).unwrap().is_some());
        // another user with none: none
        q.set_account("g4abc", "");
        assert_eq!(q.account(), ("g4abc".into(), false));
        q.set_account("", "");
        assert_eq!(q.account(), (String::new(), false));
    }

    #[test]
    fn secrets_never_reach_an_error() {
        let fetch: Fetch = Arc::new(|p: &[(&str, &str)]| {
            Err(format!("failed: {}?{}", API, p.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")))
        });
        let q = make(acct("hunter22"), fetch).0;
        let e = q.lookup("G4ABC", false).unwrap_err();
        assert!(!e.contains("hunter22"), "{e}");
        let e = q.test("", "").unwrap_err();
        assert!(!e.contains("hunter22"), "{e}");
    }

    /// A slow QRZ (each request 150 ms), counting logins and lookups by call.
    fn slow() -> (Arc<Mutex<Vec<String>>>, Fetch) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        let fetch: Fetch = Arc::new(move |p: &[(&str, &str)]| {
            let get = |k: &str| p.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string());
            std::thread::sleep(Duration::from_millis(150));
            if get("username").is_some() {
                l.lock().push("login".into());
                return Ok(LOGIN_OK.into());
            }
            let c = get("callsign").unwrap();
            l.lock().push(c.clone());
            Ok(record(&c, ""))
        });
        (log, fetch)
    }

    #[test]
    fn the_same_call_asked_at_once_is_fetched_once() {
        let (log, fetch) = slow();
        let q = Arc::new(make(acct("secret"), fetch).0);
        // five windows ask for G4ABC together (one of them a refresh), and two ask for others: one login, each call
        // fetched once
        let mut ts = Vec::new();
        for (i, c) in ["G4ABC", "g4abc", "G4ABC/P", "G4ABC", "G4ABC", "DL1XYZ", "K1ABC"].into_iter().enumerate() {
            let q = q.clone();
            ts.push(std::thread::spawn(move || q.lookup(c, i == 3).unwrap().unwrap().record["call"].clone()));
        }
        let got: Vec<String> = ts.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(got, ["G4ABC", "G4ABC", "G4ABC", "G4ABC", "G4ABC", "DL1XYZ", "K1ABC"]);
        let mut l = log.lock().clone();
        l.sort();
        assert_eq!(l, ["DL1XYZ", "G4ABC", "K1ABC", "login"]);
        // nothing left waiting
        assert!(q.fetching.lock().is_empty());
        // a refresh asked later does ask again
        q.lookup("G4ABC", true).unwrap();
        assert_eq!(log.lock().iter().filter(|c| *c == "G4ABC").count(), 2);
    }

    #[test]
    fn pictures_only_from_qrz() {
        for (u, ok) in [
            ("https://cdn-xml.qrz.com/x/a.jpg", true),
            ("https://qrz.com/a.jpg", true),
            ("http://cdn-xml.qrz.com/a.jpg", false),
            ("https://evilqrz.com/a.jpg", false),
            ("https://qrz.com.evil.example/a.jpg", false),
            ("https://cdn-xml.qrz.com@evil.example/a.jpg", false),
            ("https://evil.example/?x=.qrz.com", false),
        ] {
            assert_eq!(qrz_host(u), ok, "{u}");
        }
    }

    #[test]
    fn calls_as_qrz_files_them() {
        for (a, b) in [
            ("mm3ndh/p", "MM3NDH"),
            ("G/MM3NDH", "MM3NDH"),
            ("W1AW/QRP", "W1AW"),
            ("W1AW/KH6", "W1AW"),
            ("VP2E/W1AW", "W1AW"),
            ("K1ABC/4", "K1ABC"),
            (" g4abc ", "G4ABC"),
        ] {
            assert_eq!(normalise(a), b, "{a}");
        }
    }

    #[test]
    fn replies_read() {
        let r = section("<a><Callsign><call>X1</call><bio>0</bio><empty></empty><x attr=\"1\">y &lt;z&gt; &#233; &#x41;</x></Callsign></a>", "Callsign").unwrap();
        assert_eq!(r.get("call").unwrap(), "X1");
        assert_eq!(r.get("x").unwrap(), "y <z> é A");
        assert!(!r.contains_key("empty"));
        assert!(section("<a></a>", "Callsign").is_none());
        assert_eq!(unescape("a & b &bogus; c"), "a & b &bogus; c");
    }
}
