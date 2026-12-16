//! Confirmations downloaded from the services the logbooks upload to, and put on the logged QSOs
//! (`station::confirm`):
//! - LoTW: its report of the QSOs confirmed since a date, with an account's website login; every hour.
//! - eQSL: the account's inbox (its callsign and QTH nickname), confirmed eQSLs received since a date; every 6 hours.
//! - Club Log: the account's matches (QSOs both stations uploaded) for its callsign; every day.
//! - QRZ.com: the account's logbook, each QSO's confirmation; when asked (it's the whole logbook each time).
//!
//! LoTW's report says which station callsign each QSO was made as, so it's matched against every logbook; the
//! others against the logbooks that use the account. One download per login or account at a time. Where each
//! starts: LoTW's, when it made the last report less an hour, or the newest LoTW date on the login's callsigns'
//! QSOs, whichever is later; eQSL's and Club Log's, the newest date they gave the account's logbooks; one asked for
//! from a date starts there. A login a service refuses is stopped until its password (key) is changed or a download
//! is asked for by hand, and a Club Log account's uploads stop too, as Club Log blocks an address that keeps
//! failing.
//!
//! `/api/log/confirm` (GET: each one's state), `/api/log/confirm/{service}` (POST ?account=[&since=YYYY-MM-DD]: a
//! download now).

use super::services;
use crate::App;
use serde_json::{Map, Value, json};
use station::confirm::{self, ClublogError, EqslInbox, ReportCheck};
use std::sync::Arc;
use std::time::Duration;

const LOTW_REPORT: &str = "https://lotw.arrl.org/lotwuser/lotwreport.adi";
/// Where the services are (tests: a stand-in).
#[derive(Debug, Clone)]
pub struct Sites {
    /// eQSL's site: its inbox page and the files it builds are under it.
    pub eqsl: String,
    pub clublog_matches: String,
    pub qrz_api: String,
}

impl Sites {
    pub fn live() -> Sites {
        Sites {
            eqsl: "https://www.eqsl.cc/".into(),
            clublog_matches: "https://clublog.org/getmatches.php".into(),
            qrz_api: "https://logbook.qrz.com/api".into(),
        }
    }
}
/// A report, at most (a long history is tens of MB).
const MAX_REPORT: u64 = 512 << 20;

pub const SERVICES: &[&str] = &["lotw", "eqsl", "clublog", "qrz"];

/// How often a service is asked by itself (None: only when a page asks).
pub fn every_ms(service: &str) -> Option<i64> {
    match service {
        "lotw" => Some(3_600_000),
        "eqsl" => Some(6 * 3_600_000),
        "clublog" => Some(24 * 3_600_000),
        _ => None,
    }
}

/// One download: a service's login (LoTW's website login, which several accounts may share) or account.
#[derive(Debug, Clone)]
pub struct Source {
    pub service: &'static str,
    /// What its state is kept under: LoTW's login (lower case), else "#" and the account's id.
    pub key: String,
    pub accounts: Vec<i64>,
    pub calls: Vec<String>,
    /// The account's settings (the first's, for a shared LoTW login): its credentials.
    pub config: Map<String, Value>,
    /// The logbooks using the account (LoTW: every logbook).
    pub books: Vec<i64>,
}

impl Source {
    fn text(&self, k: &str) -> String {
        self.config
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    }

    /// What a stop is kept against: the credentials (changed, it's tried again). Not the credentials themselves.
    fn fingerprint(&self) -> String {
        let keys: &[&str] = match self.service {
            "lotw" => &["web_user", "web_password"],
            "eqsl" => &["user", "password", "qth_nickname"],
            "clublog" => &["email", "password", "app_key"],
            _ => &["api_key"],
        };
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for k in keys {
            for b in self.text(k).bytes().chain([0]) {
                h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
            }
        }
        format!("{h:016x}")
    }

    fn secrets(&self) -> Vec<String> {
        [
            "web_user",
            "web_password",
            "password",
            "api_key",
            "app_key",
            "email",
            "user",
        ]
        .iter()
        .map(|k| self.text(k))
        .filter(|s| s.len() >= 3)
        .collect()
    }
}

/// Every download the accounts allow: each LoTW website login (a login and password given) once; each eQSL account
/// with a user and password, Club Log account with its email, password and key, and QRZ.com account with its key.
pub fn sources(app: &App) -> Vec<Source> {
    let db = &app.log.db;
    let mut out: Vec<Source> = Vec::new();
    for a in db.log_accounts() {
        let get = |k: &str| a.config.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let service: &'static str = match a.service.as_str() {
            "lotw" if !get("web_user").is_empty() && !get("web_password").is_empty() => "lotw",
            "eqsl" if !get("user").is_empty() && !get("password").is_empty() => "eqsl",
            "clublog" if !get("email").is_empty() && !get("password").is_empty() && !get("app_key").is_empty() => {
                "clublog"
            }
            "qrz" if !get("api_key").is_empty() => "qrz",
            _ => continue,
        };
        if service == "lotw" {
            let key = get("web_user").to_ascii_lowercase();
            if let Some(s) = out.iter_mut().find(|s| s.service == "lotw" && s.key == key) {
                s.accounts.push(a.id);
                s.calls.push(a.callsign.clone());
                continue;
            }
            out.push(Source {
                service,
                key,
                accounts: vec![a.id],
                calls: vec![a.callsign.clone()],
                config: a.config.clone(),
                books: Vec::new(),
            });
        } else {
            out.push(Source {
                service,
                key: format!("#{}", a.id),
                accounts: vec![a.id],
                calls: vec![a.callsign.clone()],
                config: a.config.clone(),
                books: db.log_account_books(a.id),
            });
        }
    }
    out
}

/// Why a download didn't come.
#[derive(Debug, PartialEq)]
pub enum Fetch {
    /// LoTW refused the login.
    Auth,
    Failed(String),
}

/// How hard a download tries: routine (3 tries, 2 s apart and doubling to 16) or patient (a history asked for: 8
/// tries, 30 s doubling to 5 minutes, as LoTW answers 503 for minutes while it's busy).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tries {
    pub max: u32,
    pub first_s: u64,
    pub most_s: u64,
    pub timeout_s: u64,
}

pub const ROUTINE: Tries = Tries {
    max: 3,
    first_s: 2,
    most_s: 16,
    timeout_s: 300,
};
pub const PATIENT: Tries = Tries {
    max: 8,
    first_s: 30,
    most_s: 300,
    // (the reference waits as long as a history takes; capped, so an answer that stalls can't hold downloads for
    // ever)
    timeout_s: 3 * 3600,
};

/// Whether a failed try is worth another: no answer, or LoTW busy or failing.
pub fn retryable(status: Option<u16>) -> bool {
    match status {
        None => true,
        Some(s) => matches!(s, 429 | 500 | 502 | 503 | 504),
    }
}

/// The wait before the next try: the current gap, or as long as the service asked (Retry-After, seconds) up to the
/// longest.
pub fn wait_s(gap_s: u64, retry_after: Option<&str>, t: Tries) -> u64 {
    match retry_after
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u64>().ok())
    {
        Some(ra) => gap_s.max(ra.min(t.most_s)),
        None => gap_s,
    }
}

/// LoTW's report of the QSOs confirmed since `since` (YYYY-MM-DD, or with a time), with its details.
pub fn fetch_lotw(app: &App, login: &str, password: &str, since: &str, t: Tries) -> Result<String, Fetch> {
    fetch_report(LOTW_REPORT, &|| *app.stopping.borrow(), login, password, since, t)
}

/// The same from `url` (a test's server); `stop`: the server is stopping (a wait between tries cut short).
pub fn fetch_report(
    url: &str,
    stop: &dyn Fn() -> bool,
    login: &str,
    password: &str,
    since: &str,
    t: Tries,
) -> Result<String, Fetch> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(t.timeout_s)))
        .timeout_connect(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let secrets = [login.to_string(), password.to_string()];
    let mut gap = t.first_s;
    let mut last = String::new();
    for attempt in 1..=t.max {
        if attempt > 1 {
            tracing::info!("confirmations: LoTW try {attempt} of {}", t.max);
        }
        let r = agent
            .get(url)
            .query("login", login)
            .query("password", password)
            .query("qso_query", "1")
            .query("qso_qsl", "'yes'")
            .query("qso_qsldetail", "'yes'")
            .query("qso_mydetail", "'yes'")
            .query("qso_qslsince", since)
            .call();
        let (status, retry_after, body) = match r {
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                let ra = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                match resp.body_mut().with_config().limit(MAX_REPORT).read_to_string() {
                    Ok(b) => (Some(status), ra, b),
                    Err(e) => {
                        last = services::redact(&format!("LoTW's answer couldn't be read: {e}"), &secrets);
                        (None, ra, String::new())
                    }
                }
            }
            Err(e) => {
                last = format!("couldn't reach LoTW ({})", services::redact(&e.to_string(), &secrets));
                (None, None, String::new())
            }
        };
        if status == Some(200) {
            return match confirm::lotw_report_check(&body) {
                ReportCheck::Ok => Ok(body),
                ReportCheck::Auth => Err(Fetch::Auth),
                ReportCheck::Other(m) => Err(Fetch::Failed(services::redact(
                    &format!("LoTW download failed. {m}"),
                    &secrets,
                ))),
            };
        }
        if confirm::lotw_auth_failure(&body) {
            return Err(Fetch::Auth);
        }
        if let Some(s) = status {
            let hint = confirm::lotw_failure_hint(&body);
            last = if hint.is_empty() {
                format!("HTTP {s}")
            } else {
                format!("HTTP {s}: {}", services::redact(&hint, &secrets))
            };
        }
        if !retryable(status) || attempt >= t.max {
            break;
        }
        let w = wait_s(gap, retry_after.as_deref(), t);
        tracing::warn!("confirmations: LoTW answered {last}; again in {w} s");
        for _ in 0..w {
            if stop() {
                return Err(Fetch::Failed("stopped".into()));
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        gap = (gap * 2).min(t.most_s);
    }
    Err(Fetch::Failed(format!("LoTW download failed: {last}")))
}

/// How a download was asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The scheduled one.
    Scheduled,
    /// From a page: from a date (YYYY-MM-DD), else from where the last left off.
    Now(Option<String>),
}

/// How one went: its result line and the QSOs it changed, or why not (`Fetch::Auth`: the login refused).
type Outcome = Result<(String, Vec<i64>, Option<String>), Fetch>;

fn agent(secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .timeout_connect(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

fn body(
    who: &str,
    r: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    secrets: &[String],
) -> Result<(u16, String), Fetch> {
    let mut r = r.map_err(|e| Fetch::Failed(services::redact(&format!("couldn't reach {who} ({e})"), secrets)))?;
    let status = r.status().as_u16();
    let b = r
        .body_mut()
        .with_config()
        .limit(MAX_REPORT)
        .read_to_string()
        .map_err(|e| Fetch::Failed(format!("{who}'s answer couldn't be read: {e}")))?;
    Ok((status, b))
}

fn lotw(app: &App, s: &Source, ask: &Ask, st: &station::confirm::DownloadState) -> Outcome {
    let db = &app.log.db;
    let mut since = db.lotw_last_qsl_date(&s.calls);
    // (asked now without a date: as the reference's Sync, the same as the hourly run)
    let tries = match ask {
        Ask::Scheduled | Ask::Now(None) => {
            if !st.since.is_empty() && st.since.as_str() > since.as_str() {
                since = st.since.clone();
            }
            ROUTINE
        }
        Ask::Now(Some(d)) => {
            since = d.clone();
            PATIENT
        }
    };
    tracing::info!(
        "confirmations: LoTW for {} ({}) since {since}",
        s.key,
        s.calls.join(", ")
    );
    let report = fetch_lotw(app, &s.text("web_user"), &s.text("web_password"), &since, tries)?;
    let next = confirm::lotw_next_since(&report).filter(|_| matches!(ask, Ask::Scheduled | Ask::Now(None)));
    let (_, records) = station::adif::read(&report);
    drop(report);
    let sum = db
        .lotw_confirm(&records)
        .map_err(|e| Fetch::Failed(format!("the report couldn't be put on the log: {e}")))?;
    Ok((sum.line(), sum.changed, next))
}

fn eqsl(s: &Source, ask: &Ask, db: &station::Db, at: &Sites) -> Outcome {
    if s.books.is_empty() {
        return Err(Fetch::Failed(
            "no logbook uses this account: choose it in a logbook's Uploads (switched on or not) to match its QSOs"
                .into(),
        ));
    }
    let since = match ask {
        Ask::Now(Some(d)) => d.replace('-', ""),
        _ => db.eqsl_last_qsl_date(&s.books),
    };
    let user = s.text("user");
    let pass = s.text("password");
    let nick = s.text("qth_nickname");
    let secrets = s.secrets();
    tracing::info!(
        "confirmations: eQSL for {user}{} since {since}",
        if nick.is_empty() {
            String::new()
        } else {
            format!(" ({nick})")
        }
    );
    let a = agent(300);
    let (status, page) = body(
        "eQSL",
        a.post(&format!("{}qslcard/DownloadInBox.cfm", at.eqsl)).send_form([
            ("UserName", user.as_str()),
            ("Password", pass.as_str()),
            ("RcvdSince", since.as_str()),
            ("QTHNickname", nick.as_str()),
            ("ConfirmedOnly", "1"),
        ]),
        &secrets,
    )?;
    match confirm::eqsl_inbox(status, &page) {
        EqslInbox::Empty => Ok((
            "There are no QSLs waiting for download at eQSL.cc.".into(),
            Vec::new(),
            None,
        )),
        EqslInbox::Auth => Err(Fetch::Auth),
        EqslInbox::Other(m) => Err(Fetch::Failed(m)),
        EqslInbox::File(url) => {
            let url = match url.strip_prefix("https://www.eqsl.cc/") {
                Some(path) => format!("{}{path}", at.eqsl),
                None => url,
            };
            let (status, file) = body("eQSL", a.get(&url).call(), &secrets)?;
            if status != 200 {
                return Err(Fetch::Failed(format!(
                    "eQSL's file couldn't be fetched (HTTP {status})"
                )));
            }
            let (_, records) = station::adif::read(&file);
            let t = db
                .eqsl_confirm(&records, &s.books, &s.calls[0])
                .map_err(|e| Fetch::Failed(format!("eQSL's file couldn't be put on the log: {e}")))?;
            Ok((t.line, t.changed, None))
        }
    }
}

fn qrz(s: &Source, db: &station::Db, at: &Sites) -> Outcome {
    if s.books.is_empty() {
        return Err(Fetch::Failed(
            "no logbook uses this account: choose it in a logbook's Uploads (switched on or not) to match its QSOs"
                .into(),
        ));
    }
    let key = s.text("api_key");
    let secrets = s.secrets();
    tracing::info!("confirmations: QRZ.com logbook for {}", s.calls[0]);
    let (status, answer) = body(
        "QRZ.com",
        agent(300)
            .post(&at.qrz_api)
            .send_form([("KEY", key.as_str()), ("ACTION", "FETCH"), ("OPTION", "TYPE:ADIF")]),
        &secrets,
    )?;
    if status != 200 {
        return Err(Fetch::Failed(format!("QRZ.com answered HTTP {status}")));
    }
    if answer.trim().is_empty() {
        return Err(Fetch::Failed("QRZ.com sent nothing".into()));
    }
    if answer.contains("RESULT=AUTH") || answer.contains("STATUS=AUTH") {
        return Err(Fetch::Auth);
    }
    let adif = confirm::qrz_fetch_adif(&answer)
        .map_err(|r| Fetch::Failed(services::redact(&format!("QRZ.com: {r}"), &secrets)))?;
    let (_, records) = station::adif::read(&adif);
    let t = db
        .qrz_confirm(&records, &s.books)
        .map_err(|e| Fetch::Failed(format!("QRZ.com's logbook couldn't be put on the log: {e}")))?;
    Ok((t.line, t.changed, None))
}

fn clublog(app: &App, s: &Source, ask: &Ask) -> Outcome {
    let db = &app.log.db;
    if s.books.is_empty() {
        return Err(Fetch::Failed(
            "no logbook uses this account: choose it in a logbook's Uploads (switched on or not) to match its QSOs"
                .into(),
        ));
    }
    let email = s.text("email");
    let mut lines = Vec::new();
    let mut changed = Vec::new();
    // (as the reference: one ask per station callsign, its matches put on only its logbooks' QSOs, each from its
    // own newest match; 11 s apart, as Club Log answers 403, and then blocks, a program that asks too often)
    for (n, (call, books)) in station_calls(db, s).into_iter().enumerate() {
        if n > 0 {
            std::thread::sleep(Duration::from_secs(11));
        }
        let since = match ask {
            Ask::Now(Some(d)) => Some(d.clone()),
            _ => db.clublog_last_match_date(&books),
        };
        // (never without its turn: none in a minute, this run is given up and the next tries)
        if !(0..60).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_secs(1));
            }
            app.uploads.clublog_turn(&email)
        }) {
            return Err(Fetch::Failed(
                "Club Log is being asked for this account's uploads: later".into(),
            ));
        }
        let one = Source { books, ..s.clone() };
        let (line, c, _) = clublog_get(&one, &call, since.as_deref(), db, &Sites::live())?;
        lines.push((call, line));
        changed.extend(c);
    }
    let line = match lines.len() {
        1 => lines.remove(0).1,
        _ => lines
            .into_iter()
            .map(|(c, l)| format!("{c}: {l}"))
            .collect::<Vec<_>>()
            .join("; "),
    };
    Ok((line, changed, None))
}

/// The account's logbooks by their station callsign (the logbook's, else the account's), as the reference asks per
/// station location's callsign.
fn station_calls(db: &station::Db, s: &Source) -> Vec<(String, Vec<i64>)> {
    let own = s
        .calls
        .first()
        .map(|c| c.trim().to_ascii_uppercase())
        .unwrap_or_default();
    let mut out: Vec<(String, Vec<i64>)> = Vec::new();
    for &b in &s.books {
        let call = db
            .logbook(b)
            .map(|l| l.station_call.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| own.clone());
        if call.is_empty() {
            continue;
        }
        match out.iter_mut().find(|(c, _)| *c == call) {
            Some((_, v)) => v.push(b),
            None => out.push((call, vec![b])),
        }
    }
    out
}

/// Club Log's matches for the account's callsign, since a date (YYYY-MM-DD), put on the log.
fn clublog_get(s: &Source, call: &str, since: Option<&str>, db: &station::Db, at: &Sites) -> Outcome {
    let email = s.text("email");
    tracing::info!(
        "confirmations: Club Log matches for {call} since {}",
        since.unwrap_or("the start")
    );
    let (pw, key) = (s.text("password"), s.text("app_key"));
    let mut req = agent(120)
        .get(&at.clublog_matches)
        .query("api", &key)
        .query("email", &email)
        .query("password", &pw)
        .query("callsign", call);
    if let Some(d) = since.filter(|d| d.len() >= 10) {
        req = req
            .query("startyear", &d[..4])
            .query("startmonth", &d[5..7])
            .query("startday", &d[8..10]);
    }
    let (status, answer) = body("Club Log", req.call(), &s.secrets())?;
    let matches = match confirm::clublog_matches(&answer) {
        Err(ClublogError::Login) => return Err(Fetch::Auth),
        _ if status == 403 => return Err(Fetch::Auth),
        Err(ClublogError::Callsign) => {
            return Err(Fetch::Failed(format!("Club Log has no log for {call} on this account")));
        }
        Err(_) => {
            return Err(Fetch::Failed(format!(
                "Club Log sent an unexpected reply (HTTP {status})"
            )));
        }
        Ok(m) => m,
    };
    let t = db
        .clublog_confirm(&matches, &s.books)
        .map_err(|e| Fetch::Failed(format!("Club Log's matches couldn't be put on the log: {e}")))?;
    Ok((t.line, t.changed, None))
}

/// One download, start to finish (blocking): its state kept, the pages told of changed QSOs.
pub fn run(app: &App, s: &Source, ask: Ask) {
    let db = &app.log.db;
    let mut st = db.download_state(s.service, &s.key);
    st.last_run_ms = station::now_ms();
    st.held.clear();
    st.held_for.clear();
    db.download_state_save(&st);
    let r = match s.service {
        "lotw" => lotw(app, s, &ask, &st),
        "eqsl" => eqsl(s, &ask, db, &Sites::live()),
        "clublog" => clublog(app, s, &ask),
        _ => qrz(s, db, &Sites::live()),
    };
    let name = services_name(s.service);
    match r {
        Ok((line, changed, next)) => {
            tracing::info!("confirmations: {name} for {}: {line}", s.calls.join(", "));
            st.result = line;
            st.error.clear();
            st.last_ok_ms = station::now_ms();
            if let Some(n) = next {
                st.since = n;
            }
            if !changed.is_empty() {
                app.log.changed();
                app.uploads.wake();
            }
        }
        Err(Fetch::Auth) => {
            tracing::warn!(
                "confirmations: {name} refused the login for {}: stopped until it's changed",
                s.calls.join(", ")
            );
            st.error = format!("{name} rejected the login");
            st.held = format!("{name} rejected the login: stopped until it's changed, or a download is asked for");
            st.held_for = s.fingerprint();
            if s.service == "clublog" {
                // (and the uploads: Club Log blocks an address that keeps failing)
                for a in &s.accounts {
                    db.log_account_status(
                        *a,
                        Some("Club Log refused the login (downloading matches): stopped"),
                        None,
                        Some("Club Log refused the login"),
                    );
                }
            }
        }
        Err(Fetch::Failed(m)) => {
            tracing::warn!("confirmations: {name} for {}: {m}", s.calls.join(", "));
            st.error = m;
        }
    }
    db.download_state_save(&st);
}

fn services_name(service: &str) -> &'static str {
    match service {
        "lotw" => "LoTW",
        "eqsl" => "eQSL",
        "clublog" => "Club Log",
        _ => "QRZ.com",
    }
}

/// The scheduled downloads: each whose time has come, not stopped (or stopped for credentials since changed).
pub fn start(app: Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                r = stopping.changed() => if r.is_err() || *stopping.borrow() { break },
            }
            for s in sources(&app) {
                let Some(every) = every_ms(s.service) else { continue };
                let st = app.log.db.download_state(s.service, &s.key);
                if !st.held.is_empty() && st.held_for == s.fingerprint() {
                    continue;
                }
                // (a Club Log account whose uploads are stopped isn't asked either)
                if s.service == "clublog"
                    && s.accounts
                        .iter()
                        .any(|a| app.log.db.log_account(*a).is_some_and(|a| !a.held.is_empty()))
                {
                    continue;
                }
                let key = format!("{}:{}", s.service, s.key);
                if station::now_ms() - st.last_run_ms < every || !app.uploads.download_begin(&key) {
                    continue;
                }
                let a = app.clone();
                let r = tokio::task::spawn_blocking(move || run(&a, &s, Ask::Scheduled)).await;
                app.uploads.download_end(&key);
                if let Err(e) = r {
                    tracing::error!("confirmations: {e}");
                }
                if *app.stopping.borrow() {
                    break;
                }
            }
        }
    });
}

pub mod api {
    use super::*;
    use crate::logbook::api::{err, may};
    use axum::Json;
    use axum::extract::{ConnectInfo, Path, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use std::collections::HashMap;
    use std::net::SocketAddr;

    /// Each download: its service, accounts and callsigns, where the next starts, how the last went, whether one
    /// is running now and when the next is due.
    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        let list: Vec<Value> = sources(&app)
            .iter()
            .map(|s| {
                let st = app.log.db.download_state(s.service, &s.key);
                let held = !st.held.is_empty() && st.held_for == s.fingerprint();
                let next = match every_ms(s.service) {
                    Some(e) if !held => st.last_run_ms + e,
                    _ => 0,
                };
                json!({
                    "service": s.service, "login": if s.service == "lotw" { s.key.clone() } else { String::new() },
                    "accounts": s.accounts, "calls": s.calls, "books": s.books,
                    "since": st.since, "last_run_ms": st.last_run_ms, "last_ok_ms": st.last_ok_ms,
                    "result": st.result, "error": st.error, "held": if held { st.held } else { String::new() },
                    "running": app.uploads.downloading(&format!("{}:{}", s.service, s.key)),
                    "next_ms": next,
                })
            })
            .collect();
        Json(json!({ "logins": list })).into_response()
    }

    /// A date as the services take it: YYYY-MM-DD.
    fn date_ok(d: &str) -> bool {
        let b = d.as_bytes();
        b.len() == 10 && b[4] == b'-' && b[7] == b'-' && station::adif::when(&d.replace('-', ""), "0000").is_some()
    }

    /// A download now, for an account (?account=; LoTW: its login), from a date if given (?since=YYYY-MM-DD):
    /// started, its result in the state when it's done.
    pub async fn now(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(service): Path<String>,
        Query(q): Query<HashMap<String, String>>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        if !SERVICES.contains(&service.as_str()) {
            return err(StatusCode::NOT_FOUND, "no such service");
        }
        let Some(id) = q.get("account").and_then(|v| v.parse::<i64>().ok()) else {
            return err(StatusCode::BAD_REQUEST, "which account?");
        };
        let since = q.get("since").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(s) = &since
            && !date_ok(s)
        {
            return err(StatusCode::BAD_REQUEST, "a date, YYYY-MM-DD");
        }
        let Some(s) = sources(&app)
            .into_iter()
            .find(|s| s.service == service && s.accounts.contains(&id))
        else {
            return err(
                StatusCode::BAD_REQUEST,
                "that account hasn't what a download needs (a login and password, or a key)",
            );
        };
        let key = format!("{}:{}", s.service, s.key);
        if !app.uploads.download_begin(&key) {
            return err(StatusCode::CONFLICT, "a download for that account is running already");
        }
        let a = app.clone();
        tokio::spawn(async move {
            let b = a.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || run(&b, &s, Ask::Now(since))).await {
                tracing::error!("confirmations: {e}");
            }
            a.uploads.download_end(&key);
            a.log.changed();
        });
        app.log.changed();
        (StatusCode::ACCEPTED, Json(json!({ "started": true }))).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tries_as_the_service_wants() {
        assert!(retryable(None) && retryable(Some(503)) && retryable(Some(429)) && retryable(Some(504)));
        assert!(!retryable(Some(404)) && !retryable(Some(403)) && !retryable(Some(200)));
        assert_eq!(wait_s(2, None, ROUTINE), 2);
        assert_eq!(wait_s(2, Some("10"), ROUTINE), 10);
        assert_eq!(wait_s(2, Some("600"), ROUTINE), 16, "no longer than the longest");
        assert_eq!(wait_s(8, Some("3"), ROUTINE), 8, "no shorter than the gap");
        assert_eq!(
            wait_s(30, Some("Wed, 21 Oct 2026 07:28:00 GMT"), PATIENT),
            30,
            "a date isn't read"
        );
        assert_eq!(wait_s(30, Some("600"), PATIENT), 300);
    }

    /// A server answering each request in turn with one of `answers` (status, extra header, body); what it was
    /// asked (the request lines).
    fn mock(answers: Vec<(u16, &'static str, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/lotwuser/lotwreport.adi", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (status, header, body) in answers {
                let (mut s, _) = l.accept().unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                asked.push(line.trim().to_string());
                let mut length = 0;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        length = v.trim().parse().unwrap_or(0);
                    }
                }
                if length > 0 {
                    use std::io::Read;
                    let mut b = vec![0; length];
                    r.read_exact(&mut b).unwrap();
                    let last = asked.last_mut().unwrap();
                    *last = format!("{last} {}", String::from_utf8_lossy(&b));
                }
                let extra = if header.is_empty() {
                    String::new()
                } else {
                    format!("{header}\r\n")
                };
                write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            asked
        });
        (url, h)
    }

    const QUICK: Tries = Tries {
        max: 3,
        first_s: 0,
        most_s: 1,
        timeout_s: 10,
    };
    const REPORT: &str =
        "ARRL Logbook of the World Status Report\nGenerated at 2026-12-16 14:05:09\n<eoh>\n<CALL:5>G4ABC<eor>\n";

    #[test]
    fn a_report_after_lotw_was_busy() {
        let (url, h) = mock(vec![(503, "Retry-After: 1", "busy".into()), (200, "", REPORT.into())]);
        let t0 = std::time::Instant::now();
        let r = fetch_report(&url, &|| false, "m9psy", "pw&x", "2026-12-01", QUICK);
        assert_eq!(r, Ok(REPORT.to_string()));
        assert!(t0.elapsed() >= Duration::from_millis(900), "waited as asked");
        let asked = h.join().unwrap();
        assert_eq!(asked.len(), 2);
        assert!(
            asked[0].contains("login=m9psy")
                && asked[0].contains("password=pw%26x")
                && asked[0].contains("qso_qslsince=2026-12-01"),
            "{asked:?}"
        );
        assert!(
            asked[0].contains("qso_query=1")
                && asked[0].contains("qso_qsldetail=")
                && asked[0].contains("qso_mydetail="),
            "{asked:?}"
        );
    }

    #[test]
    fn a_refused_login_isnt_tried_again() {
        let (url, h) = mock(vec![(
            200,
            "",
            "<html><body>Username/password incorrect</body></html>".into(),
        )]);
        assert_eq!(
            fetch_report(&url, &|| false, "m9psy", "wrong", "2026-12-01", QUICK),
            Err(Fetch::Auth)
        );
        assert_eq!(h.join().unwrap().len(), 1);
    }

    #[test]
    fn failures_said_without_the_password() {
        let (url, h) = mock(vec![(
            404,
            "",
            "<p>no page for login m9psy, password sekrit</p>".into(),
        )]);
        match fetch_report(&url, &|| false, "m9psy", "sekrit", "2026-12-01", QUICK) {
            Err(Fetch::Failed(m)) => assert!(
                m.contains("HTTP 404") && !m.contains("sekrit") && !m.contains("m9psy"),
                "{m}"
            ),
            other => panic!("{other:?}"),
        }
        assert_eq!(h.join().unwrap().len(), 1, "a 404 isn't tried again");
        let (url, h) = mock(vec![
            (500, "", "x".into()),
            (502, "", "x".into()),
            (503, "", "x".into()),
        ]);
        assert!(
            matches!(fetch_report(&url, &|| false, "m9psy", "sekrit", "2026-12-01", QUICK), Err(Fetch::Failed(m)) if m.contains("HTTP 503"))
        );
        assert_eq!(h.join().unwrap().len(), 3, "three tries");
        let (url, h) = mock(vec![(200, "", "<html>Service unavailable</html>".into())]);
        assert!(
            matches!(fetch_report(&url, &|| false, "a", "b", "2026-12-01", QUICK), Err(Fetch::Failed(m)) if m.contains("Service unavailable"))
        );
        h.join().unwrap();
    }

    fn source(service: &'static str, cfg: &[(&str, &str)]) -> Source {
        Source {
            service,
            key: "m9psy".into(),
            accounts: vec![1],
            calls: vec!["M9PSY".into()],
            config: cfg.iter().map(|(k, v)| (k.to_string(), json!(v))).collect(),
            books: vec![1],
        }
    }

    #[test]
    fn a_stop_kept_against_the_credentials() {
        let l = source("lotw", &[("web_user", "m9psy"), ("web_password", "a")]);
        let m = source("lotw", &[("web_user", "m9psy"), ("web_password", "b")]);
        assert_eq!(l.fingerprint(), l.clone().fingerprint());
        assert_ne!(l.fingerprint(), m.fingerprint());
        let e = source(
            "eqsl",
            &[("user", "m9psy"), ("password", "a"), ("qth_nickname", "home")],
        );
        assert_ne!(
            e.fingerprint(),
            source(
                "eqsl",
                &[("user", "m9psy"), ("password", "a"), ("qth_nickname", "away")]
            )
            .fingerprint()
        );
        assert!(!l.fingerprint().contains("m9psy"));
    }

    #[test]
    fn how_often() {
        assert_eq!(every_ms("lotw"), Some(3_600_000));
        assert_eq!(every_ms("eqsl"), Some(21_600_000));
        assert_eq!(every_ms("clublog"), Some(86_400_000));
        assert_eq!(every_ms("qrz"), None, "only when asked: it's the whole logbook");
    }

    fn site(url: &str) -> String {
        // (the mock's address, without its path)
        let rest = url.trim_start_matches("http://");
        format!("http://{}/", rest.split('/').next().unwrap())
    }

    fn logged(db: &station::Db) -> (i64, i64) {
        let b = db
            .logbook_create(&station::logbook::Logbook {
                name: "Main".into(),
                station_call: "M9PSY".into(),
                my_grid: "IO86".into(),
                ..Default::default()
            })
            .unwrap();
        let f = |k: &[(&str, &str)]| {
            k.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<station::adif::Fields>()
        };
        let q = db
            .qso_add(
                b,
                &f(&[
                    ("CALL", "G4ABC"),
                    ("QSO_DATE", "20261210"),
                    ("TIME_ON", "101500"),
                    ("BAND", "20m"),
                    ("MODE", "FT8"),
                ]),
            )
            .unwrap()
            .id;
        (b, q)
    }

    #[test]
    fn eqsl_inbox_then_its_file() {
        let db = station::Db::memory();
        let (b, q) = logged(&db);
        let file =
            "<eoh><CALL:5>G4ABC<QSO_DATE:8>20261210<TIME_ON:4>1016<BAND:3>20M<MODE:3>FT8<QSL_SENT:1>Y<EOR>".to_string();
        let (url, h) = mock(vec![
            (
                200,
                "",
                "<p>Your ADIF log file has been built. <a href=\"../downloadedfiles/m9psy1.adi\">.ADI file</a></p>"
                    .into(),
            ),
            (200, "", file),
        ]);
        let mut s = source(
            "eqsl",
            &[("user", "m9psy"), ("password", "sekrit"), ("qth_nickname", "Home")],
        );
        s.books = vec![b];
        let at = Sites {
            eqsl: site(&url),
            ..Sites::live()
        };
        let (line, changed, _) = eqsl(&s, &Ask::Now(Some("2026-12-01".into())), &db, &at).unwrap();
        assert_eq!(
            (line.as_str(), changed),
            ("1 QSO: 1 updated / 0 duplicates / 0 not found", vec![q])
        );
        let asked = h.join().unwrap();
        assert!(asked[0].starts_with("POST /qslcard/DownloadInBox.cfm "), "{asked:?}");
        for part in [
            "UserName=m9psy",
            "RcvdSince=20261201",
            "QTHNickname=Home",
            "ConfirmedOnly=1",
        ] {
            assert!(asked[0].contains(part), "{part}: {asked:?}");
        }
        assert!(asked[1].starts_with("GET /downloadedfiles/m9psy1.adi "), "{asked:?}");
        assert_eq!(db.qso(q).unwrap().fields["EQSL_QSL_RCVD"], "Y");

        let (url, h) = mock(vec![(200, "", "Error: No such Username/Password found".into())]);
        let at = Sites {
            eqsl: site(&url),
            ..Sites::live()
        };
        assert_eq!(eqsl(&s, &Ask::Scheduled, &db, &at), Err(Fetch::Auth));
        assert!(h.join().unwrap()[0].contains(&format!("RcvdSince={}", db.eqsl_last_qsl_date(&[b]))));
        let (url, h) = mock(vec![(200, "", "<b>You have no log entries</b>".into())]);
        let at = Sites {
            eqsl: site(&url),
            ..Sites::live()
        };
        assert!(eqsl(&s, &Ask::Scheduled, &db, &at).unwrap().1.is_empty());
        h.join().unwrap();
    }

    #[test]
    fn qrz_logbook_fetched() {
        let db = station::Db::memory();
        let (b, q) = logged(&db);
        let answer = "RESULT=OK&ADIF=<call:5>G4ABC<qso_date:8>20261210<time_on:4>1015<band:3>20m<app_qrzlog_qsldate:8>20261211<app_qrzlog_status:1>C<eor>&COUNT=1".to_string();
        let (url, h) = mock(vec![(200, "", answer)]);
        let mut s = source("qrz", &[("api_key", "ABCD-1234")]);
        s.books = vec![b];
        let at = Sites {
            qrz_api: url,
            ..Sites::live()
        };
        let (_, changed, _) = qrz(&s, &db, &at).unwrap();
        assert_eq!(changed, vec![q]);
        let asked = h.join().unwrap();
        assert!(
            asked[0].contains("ACTION=FETCH") && asked[0].contains("KEY=ABCD-1234"),
            "{asked:?}"
        );
        assert_eq!(db.qso(q).unwrap().fields["QRZCOM_QSO_DOWNLOAD_STATUS"], "Y");
        let (url, h) = mock(vec![(200, "", "RESULT=AUTH&REASON=invalid api key ABCD-1234".into())]);
        assert_eq!(
            qrz(
                &s,
                &db,
                &Sites {
                    qrz_api: url,
                    ..Sites::live()
                }
            ),
            Err(Fetch::Auth)
        );
        h.join().unwrap();
        let (url, h) = mock(vec![(
            200,
            "",
            "RESULT=FAIL&REASON=no logbook for key ABCD-1234".into(),
        )]);
        match qrz(
            &s,
            &db,
            &Sites {
                qrz_api: url,
                ..Sites::live()
            },
        ) {
            Err(Fetch::Failed(m)) => assert!(m.contains("no logbook") && !m.contains("ABCD-1234"), "{m}"),
            other => panic!("{other:?}"),
        }
        h.join().unwrap();
    }

    #[test]
    fn clublog_matches_fetched() {
        let db = station::Db::memory();
        let (b, q) = logged(&db);
        let mut s = source(
            "clublog",
            &[("email", "a@b.c"), ("password", "sekrit"), ("app_key", "k3y")],
        );
        s.books = vec![b];
        let (url, h) = mock(vec![(
            200,
            "",
            r#"[["G4ABC","223","2026-12-10 10:16:00","20","FT8"]]"#.into(),
        )]);
        let at = Sites {
            clublog_matches: url,
            ..Sites::live()
        };
        let (line, changed, _) = clublog_get(&s, "M9PSY", Some("2026-12-01"), &db, &at).unwrap();
        assert_eq!(
            (line.as_str(), changed),
            ("1 matches downloaded, 1 newly confirmed", vec![q])
        );
        let asked = h.join().unwrap();
        for part in [
            "callsign=M9PSY",
            "startyear=2026",
            "startmonth=12",
            "startday=01",
            "api=k3y",
        ] {
            assert!(asked[0].contains(part), "{part}: {asked:?}");
        }
        for (status, answer) in [(200, "Login rejected"), (403, "Forbidden")] {
            let (url, h) = mock(vec![(status, "", answer.into())]);
            assert_eq!(
                clublog_get(
                    &s,
                    "M9PSY",
                    None,
                    &db,
                    &Sites {
                        clublog_matches: url,
                        ..Sites::live()
                    }
                ),
                Err(Fetch::Auth)
            );
            h.join().unwrap();
        }
        let (url, h) = mock(vec![(200, "", "Invalid callsign".into())]);
        assert!(
            matches!(clublog_get(&s, "M9PSY", None, &db, &Sites { clublog_matches: url, ..Sites::live() }), Err(Fetch::Failed(m)) if m.contains("no log for M9PSY"))
        );
        h.join().unwrap();
    }
}
