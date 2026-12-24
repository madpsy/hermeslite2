//! The country file (cty.dat, AD1C's, from country-files.com): the one built in, or a newer one fetched since. It's
//! fetched when asked for, and each week unless that's switched off; read through before it takes the other's place
//! (whole, every line of the form, no fewer countries than there are, the calls that must come out right doing so),
//! and used at once by the reporters and every page. The built-in one is always there to go back to, and is used
//! again by itself when a new version of this program brings one newer than was fetched.
//!
//! `/api/cty` (GET: which one is used, its version; PUT {weekly}; DELETE: back to the built-in one), `/api/cty/fetch`
//! (POST: now), `/api/cty/file` (GET: the file).

use crate::App;
use crate::report::cty::CtyDat;
use parking_lot::RwLock;
use station::Db;
use std::sync::Arc;
use std::time::Duration;

pub const URL: &str = "https://www.country-files.com/cty/cty.dat";
const TEXT: &str = "cty.text";
const INFO: &str = "cty.info";
const WEEK_MS: i64 = 7 * 86_400_000;
const DAY_MS: i64 = 86_400_000;
/// (it's about 110 KB)
const MAX: u64 = 2 << 20;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Info {
    pub weekly: bool,
    /// When country-files.com was last asked, and answered (0: never).
    pub checked_ms: i64,
    /// When it was last tried.
    pub tried_ms: i64,
    /// Why the last try came to nothing ("": it didn't).
    pub error: String,
}

impl Default for Info {
    fn default() -> Info {
        Info { weekly: true, checked_ms: 0, tried_ms: 0, error: String::new() }
    }
}

/// A file read through: its text as it's used, its version (YYYYMMDD), its countries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub text: Arc<str>,
    pub version: String,
    pub countries: usize,
}

/// A file's version: the call "VERyyyymmdd" it lists among its calls for that.
pub fn version(text: &str) -> String {
    text.match_indices("=VER")
        .map(|(i, _)| text[i + 4..].chars().take_while(char::is_ascii_digit).collect::<String>())
        .find(|v| v.len() == 8)
        .unwrap_or_default()
}

/// One country's line: its name, or what's wrong with it.
fn head(line: &str) -> Result<&str, String> {
    let bad = |what: &str| Err(format!("“{}” has {what}", line.chars().take(40).collect::<String>().trim()));
    let f: Vec<&str> = line.split(':').map(str::trim).collect();
    if f.len() != 9 || !f[8].is_empty() {
        return bad("not a country's eight fields");
    }
    if f[0].is_empty() || f[0].len() > 40 || !f[0].chars().all(|c| c.is_ascii_alphanumeric() || " .&'-/(),".contains(c))
    {
        return bad("no name that can be one");
    }
    let n = |s: &str, lo: f64, hi: f64| s.parse::<f64>().is_ok_and(|v| (lo..=hi).contains(&v));
    if !n(f[1], 1.0, 40.0) || !n(f[2], 1.0, 90.0) {
        return bad("zones there aren't");
    }
    if !["AF", "AN", "AS", "EU", "NA", "OC", "SA"].contains(&f[3]) {
        return bad("no continent");
    }
    if !n(f[4], -90.0, 90.0) || !n(f[5], -180.0, 180.0) || !n(f[6], -14.0, 14.0) {
        return bad("a place or time there isn't");
    }
    let p = f[7].strip_prefix('*').unwrap_or(f[7]);
    if p.is_empty() || p.len() > 10 || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/') {
        return bad("no prefix");
    }
    Ok(f[0])
}

/// A file's countries, by name, if every line of it is as the format has it.
fn names(text: &str) -> Result<Vec<&str>, String> {
    let mut out = Vec::new();
    let mut calls = 0;
    // (in a country's list of prefixes, which ends with a ';')
    let mut open = false;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if !line.starts_with([' ', '\t']) {
            if open {
                return Err("a country's prefixes are cut short".into());
            }
            out.push(head(line)?);
            open = true;
            continue;
        }
        let l = line.trim();
        if !open {
            return Err("prefixes of no country".into());
        }
        let ends = l.ends_with(';');
        if !ends && !l.ends_with(',') {
            return Err("it's cut short".into());
        }
        for a in l[..l.len() - 1].split(',') {
            let ok = !a.is_empty()
                && a.len() <= 60
                && a.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"=/()[]<>{}~.-".contains(&b));
            if !ok {
                return Err(format!("“{}” is no prefix", a.chars().take(20).collect::<String>()));
            }
            calls += 1;
        }
        open = !ends;
    }
    if open {
        return Err("it's cut short".into());
    }
    if calls < out.len() {
        return Err("it has hardly a prefix".into());
    }
    Ok(out)
}

/// A file read through, against `now`, the one it would take the place of: used only if it's whole, and still says
/// of the world what doesn't change.
pub fn check(bytes: &[u8], now: &File) -> Result<File, String> {
    let no = |why: String| format!("what came isn't a country file that can be used ({why}): the one here stays");
    let text = std::str::from_utf8(bytes).map_err(|_| no("not text".into()))?.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with('<') {
        return Err(no("a web page".into()));
    }
    let n = names(text).map_err(no)?;
    let had = names(&now.text).unwrap_or_default();
    // (countries come and go one at a time)
    let gone = had.iter().filter(|h| !n.contains(h)).count();
    if n.len() < 300 || n.len() > 600 || gone > 10 {
        return Err(no(format!("{} countries, where there were {}", n.len(), had.len())));
    }
    // (cut short between two countries, nothing else shows it)
    if had.last().is_some_and(|l| !n.contains(l)) {
        return Err(no("it's cut short".into()));
    }
    let t = CtyDat::parse(text);
    for (call, name) in [
        ("K1ABC", "United States"),
        ("G4ABC", "England"),
        ("JA1ABC", "Japan"),
        ("VK3ABC", "Australia"),
        ("PY2ABC", "Brazil"),
        ("ZS6ABC", "South Africa"),
    ] {
        if t.lookup(call).and_then(|i| n.get(i)) != Some(&name) {
            return Err(no(format!("{call} isn't in {name}")));
        }
    }
    let version = version(text);
    if version.is_empty() {
        return Err(no("no version".into()));
    }
    Ok(File { text: text.into(), version, countries: n.len() })
}

pub struct Country {
    db: Arc<Db>,
    /// The one built in.
    shipped: File,
    /// The one used.
    used: RwLock<File>,
}

/// What a fetch came to.
#[derive(Debug, PartialEq)]
pub enum Got {
    /// Another file, used now.
    New,
    /// The one here is the newest.
    Same,
}

impl Country {
    pub fn new(db: Arc<Db>, shipped: Option<&str>) -> Country {
        let text = shipped.unwrap_or("");
        let shipped = File { text: text.into(), version: version(text), countries: names(text).map_or(0, |n| n.len()) };
        // (kept from a fetch: read through again, since a database can be restored from anywhere)
        let kept = db.setting(TEXT).and_then(|t| match check(t.as_bytes(), &shipped) {
            Ok(f) if f.version > shipped.version => Some(f),
            Ok(_) => None,
            Err(e) => {
                tracing::warn!("country file: the one kept: {e}");
                None
            }
        });
        Country { db, used: RwLock::new(kept.unwrap_or_else(|| shipped.clone())), shipped }
    }

    pub fn used(&self) -> File {
        self.used.read().clone()
    }

    pub fn info(&self) -> Info {
        self.db.setting(INFO).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
    }

    fn put(&self, i: &Info) {
        self.db.set_setting(INFO, serde_json::to_string(i).ok().as_deref());
    }

    pub fn set_weekly(&self, on: bool) {
        self.put(&Info { weekly: on, ..self.info() });
    }

    /// Back to the one built in (and not off again by itself: the weekly fetch is off, until it's put on).
    pub fn built_in(&self) {
        self.db.set_setting(TEXT, None);
        self.set_weekly(false);
        *self.used.write() = self.shipped.clone();
    }

    pub fn view(&self) -> serde_json::Value {
        let (f, i) = (self.used(), self.info());
        serde_json::json!({
            "version": f.version, "countries": f.countries, "built_in": f.version == self.shipped.version,
            "shipped": self.shipped.version, "weekly": i.weekly, "checked_ms": i.checked_ms, "error": i.error,
        })
    }

    /// Whether the weekly fetch is due: a week after the last that was answered; a day after one that wasn't.
    pub fn due(&self, now: i64) -> bool {
        let i = self.info();
        i.weekly && now - i.checked_ms >= WEEK_MS && now - i.tried_ms >= DAY_MS
    }

    /// Fetched with `get`, read through, and used if it's newer.
    pub fn fetch(&self, get: impl Fn() -> Result<Vec<u8>, String>, now: i64) -> Result<Got, String> {
        let r = get().and_then(|b| check(&b, &self.used())).and_then(|f| {
            let used = self.used();
            if f.version < used.version {
                return Err(format!("country-files.com gave an older one ({}): the one here stays", f.version));
            }
            // (put right without a new version, too)
            if f.text == used.text {
                return Ok(Got::Same);
            }
            self.db.set_setting(TEXT, Some(&f.text));
            *self.used.write() = f;
            Ok(Got::New)
        });
        let mut i = self.info();
        i.tried_ms = now;
        i.error = r.as_ref().err().cloned().unwrap_or_default();
        if r.is_ok() {
            i.checked_ms = now;
        }
        self.put(&i);
        r
    }
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut r = agent.get(url).call().map_err(|e| match e {
        ureq::Error::Timeout(_) => "country-files.com didn't answer in time".to_string(),
        ureq::Error::HostNotFound => "country-files.com not found (no internet?)".into(),
        _ => "couldn't reach country-files.com".into(),
    })?;
    if r.status() != 200 {
        return Err(format!("country-files.com answered HTTP {}", r.status().as_u16()));
    }
    let whole = r.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok());
    let b = r
        .body_mut()
        .with_config()
        .limit(MAX)
        .read_to_vec()
        .map_err(|_| "the download was cut short, or far too big".to_string())?;
    if whole.is_some_and(|n| n != b.len()) {
        return Err("the download was cut short".into());
    }
    Ok(b)
}

/// Fetched now, and used everywhere if it's another.
fn fetch_now(app: &App) -> Result<Got, String> {
    let r = app.country.fetch(|| download(URL), station::now_ms());
    match &r {
        Ok(Got::New) => {
            tracing::info!("country file: now {}", app.country.used().version);
            tell(app);
        }
        Ok(Got::Same) => {}
        Err(e) => tracing::warn!("country file: {e}"),
    }
    r
}

/// The reporters and the pages given the file now used.
fn tell(app: &App) {
    let text = app.country.used().text;
    app.reporting.set_cty(&text);
    app.station.db().set_countries(station::cty::Countries::parse(&text));
    app.log.changed();
}

/// The weekly fetch: looked at a moment after start, and hourly.
pub fn start(app: Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        let mut wait = Duration::from_secs(90);
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = stopping.wait_for(|s| *s) => return,
            }
            wait = Duration::from_secs(3600);
            if app.country.due(station::now_ms()) {
                let a = app.clone();
                let _ = tokio::task::spawn_blocking(move || fetch_now(&a)).await;
            }
        }
    });
}

pub mod api {
    use super::*;
    use crate::logbook::api::may;
    use axum::Json;
    use axum::extract::{ConnectInfo, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;

    /// The file (as the pages' own files are: to anyone who has the page).
    pub async fn file(State(app): State<Arc<App>>) -> Response {
        let f = app.country.used();
        if f.text.is_empty() {
            return StatusCode::NOT_FOUND.into_response();
        }
        ([(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")], f.text.to_string())
            .into_response()
    }

    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        Json(app.country.view()).into_response()
    }

    #[derive(serde::Deserialize)]
    pub struct Put {
        weekly: bool,
    }

    pub async fn put(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(p): Json<Put>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        app.country.set_weekly(p.weekly);
        Json(app.country.view()).into_response()
    }

    pub async fn delete(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        app.country.built_in();
        tell(&app);
        Json(app.country.view()).into_response()
    }

    pub async fn fetch(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        let a = app.clone();
        let r =
            tokio::task::spawn_blocking(move || fetch_now(&a)).await.unwrap_or_else(|_| Err("the fetch failed".into()));
        let mut v = app.country.view();
        match r {
            Ok(g) => v["new"] = (g == Got::New).into(),
            Err(e) => v["error"] = e.into(),
        }
        Json(v).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped() -> String {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../web/public/cty/cty.dat")).unwrap()
    }

    fn newer(day: &str) -> String {
        shipped().replace(&format!("=VER{}", version(&shipped())), &format!("=VER{day}"))
    }

    fn country() -> (Country, Arc<Db>) {
        let db = Arc::new(Db::memory());
        (Country::new(db.clone(), Some(&shipped())), db)
    }

    #[test]
    fn the_file_shipped_is_one_that_can_be_used() {
        let f = check(shipped().as_bytes(), &File::default()).unwrap();
        assert!(f.countries > 340 && f.version.starts_with("20"), "{} {}", f.countries, f.version);
        assert_eq!(f.countries, CtyDat::parse(&f.text).entities());
        // with the line ends it comes with from the site, and a mark at its start
        let dos = format!("\u{feff}{}", shipped().replace("\r\n", "\n").replace('\n', "\r\n"));
        assert_eq!(check(dos.as_bytes(), &f).unwrap().countries, f.countries);
    }

    #[test]
    fn a_newer_one_is_used_at_once_kept_and_gone_back_from() {
        let (c, db) = country();
        let was = c.used().version;
        assert_eq!(c.view()["built_in"], true);
        assert_eq!(c.fetch(|| Ok(newer("20991231").into_bytes()), 1000), Ok(Got::New));
        assert_eq!(c.used().version, "20991231");
        let v = c.view();
        assert_eq!((&v["built_in"], &v["checked_ms"], &v["error"]), (&false.into(), &1000.into(), &"".into()));
        assert_eq!(c.fetch(|| Ok(newer("20991231").into_bytes()), 2000), Ok(Got::Same));
        // an older one: not a step back
        assert!(c.fetch(|| Ok(shipped().into_bytes()), 3000).unwrap_err().contains("older"));
        assert_eq!(c.used().version, "20991231");
        // over a restart; and a program that brings a newer one uses its own
        assert_eq!(Country::new(db.clone(), Some(&shipped())).used().version, "20991231");
        assert_eq!(Country::new(db.clone(), Some(&newer("21000101"))).used().version, "21000101");
        c.built_in();
        assert_eq!((c.used().version, c.info().weekly), (was.clone(), false));
        assert_eq!(Country::new(db, Some(&shipped())).used().version, was);
    }

    /// Whatever comes, the one here stays and goes on working.
    #[test]
    fn nothing_but_a_whole_country_file_takes_its_place() {
        let (c, db) = country();
        let good = newer("20991231");
        let mut bad: Vec<(String, Vec<u8>)> = vec![
            ("empty".into(), vec![]),
            ("blank".into(), b" \r\n\r\n".to_vec()),
            ("a web page".into(), b"<!doctype html><title>Not found</title>".to_vec()),
            ("not text".into(), vec![0xff, 0xfe, 0, 1, 2]),
            ("zeros".into(), vec![0; 100_000]),
            ("no version".into(), good.replace("=VER20991231,", "").replace(",=VER20991231", "").into_bytes()),
            ("half its countries".into(), {
                let i = good[..good.len() / 2].rfind(";").unwrap();
                good.as_bytes()[..=i].to_vec()
            }),
            ("a script for a name".into(), good.replace("England:", "<script>alert(1)</script>:").into_bytes()),
            ("a script for a prefix".into(), good.replace("=VER20991231", "=VER20991231,<img src=x>").into_bytes()),
            ("England moved".into(), good.replace("2E,G,M;", "2E,QQ9,M;").into_bytes()),
            ("a place off the world".into(), good.replacen("41.90", "941.90", 1).into_bytes()),
            ("one endless line".into(), "A".repeat(1 << 20).into_bytes()),
            ("endless colons".into(), ":".repeat(1 << 20).into_bytes()),
            (
                "ten thousand countries".into(),
                good.lines().take(2).collect::<Vec<_>>().join("\n").repeat(10_000).into_bytes(),
            ),
        ];
        // (cut short anywhere at all)
        let mut i = 1;
        while i < good.trim_end().len() {
            let mut end = good.trim_end().len() - i;
            while !good.is_char_boundary(end) {
                end -= 1;
            }
            bad.push((format!("cut to {end}"), good.as_bytes()[..end].to_vec()));
            i += if i < 200 { 1 } else { 997 };
        }
        let was = c.used();
        for (what, b) in bad {
            assert!(c.fetch(|| Ok(b.clone()), 1000).is_err(), "{what}");
            assert_eq!(c.used(), was, "{what}");
        }
        assert!(db.setting(TEXT).is_none());
        assert!(!c.info().error.is_empty() && c.info().checked_ms == 0);
        // and one spoilt in the database (a backup from elsewhere) isn't used
        db.set_setting(TEXT, Some("<html>"));
        assert_eq!(Country::new(db, Some(&shipped())).used(), was);
    }

    /// Spoilt at random, it's refused or still answers: never a panic.
    #[test]
    fn a_file_with_bytes_changed_never_breaks_it() {
        let good = newer("20991231").into_bytes();
        let now = File { text: shipped().into(), ..Default::default() };
        let mut seed = 88172645463325252u64;
        for _ in 0..150 {
            let mut b = good.clone();
            for _ in 0..3 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let i = seed as usize % b.len();
                b[i] = (seed >> 32) as u8;
            }
            if let Ok(f) = check(&b, &now) {
                assert!(CtyDat::parse(&f.text).lookup("G4ABC").is_some());
            }
        }
    }

    #[test]
    fn asked_weekly_or_a_day_after_a_failure_or_never() {
        let (c, _) = country();
        let t = 1_797_000_000_000;
        assert!(c.due(t), "never asked");
        assert!(c.fetch(|| Err("couldn't reach country-files.com".into()), t).is_err());
        assert_eq!(c.view()["error"], "couldn't reach country-files.com");
        assert!(!c.due(t + DAY_MS - 1) && c.due(t + DAY_MS));
        c.fetch(|| Ok(newer("20991231").into_bytes()), t + DAY_MS).unwrap();
        assert!(!c.due(t + DAY_MS + WEEK_MS - 1) && c.due(t + DAY_MS + WEEK_MS));
        c.set_weekly(false);
        assert!(!c.due(t + 100 * WEEK_MS));
        assert_eq!(c.used().version, "20991231");
    }

    #[test]
    fn a_download_cut_short_or_refused() {
        use std::io::{Read, Write};
        let serve = |head: &'static str, body: Vec<u8>| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/cty.dat", l.local_addr().unwrap());
            std::thread::spawn(move || {
                let (mut s, _) = l.accept().unwrap();
                let _ = s.read(&mut [0u8; 4096]);
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&body);
            });
            url
        };
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n";
        assert_eq!(download(&serve(ok, b"hello".to_vec())).unwrap(), b"hello");
        assert!(download(&serve(ok, b"hel".to_vec())).is_err());
        assert!(
            download(&serve("HTTP/1.1 500 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", vec![]))
                .unwrap_err()
                .contains("500")
        );
        let big = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
        assert!(download(&serve(big, vec![b'x'; MAX as usize + 10])).unwrap_err().contains("too big"));
        assert!(download("http://127.0.0.1:1/cty.dat").is_err());
    }
}
