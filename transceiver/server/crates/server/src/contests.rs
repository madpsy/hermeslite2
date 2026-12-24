//! What contests need besides the logbook.
//!
//! The calendar of the contests on now and in the week ahead: the RSS feed of the WA7BNM Contest Calendar
//! (https://www.contestcalendar.com/, Bruce Horn's), fetched here (a page can't read it) only when somebody opens the
//! calendar and what's kept is half a day old. Its terms ask that a display of the feed be labelled "WA7BNM Contest
//! Calendar" with links to the site's pages (the page does both), and allow no other automated reading of the site:
//! nothing but the feed is ever asked for. A failed fetch keeps what there was, and isn't tried again for a while.
//!
//! A contest logbook's call history: a file of the calls and what they have sent before (N1MM Logger+'s text format;
//! the page reads it), kept as it came, one for a logbook, gone with it.
//!
//! `GET /api/contests` `{items: [{name, when, link}], at_ms, error}`; `GET`, `PUT` (the file) and
//! `DELETE /api/log/books/{id}/history`.

use station::Db;
use std::time::Duration;

pub const URL: &str = "https://www.contestcalendar.com/calendar.rss";
const KEY: &str = "contests.calendar";
/// Its age when it's fetched again (it lists eight days, and is made once a day), and the wait after a failure.
const FRESH_MS: i64 = 12 * 3_600_000;
const RETRY_MS: i64 = 10 * 60_000;
const MAX_FEED: u64 = 1 << 20;
/// A call history file at most.
pub const MAX_HISTORY: usize = 8 << 20;

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Item {
    pub name: String,
    /// When, as the feed writes it, UTC ("1500Z, Dec 26 to 1500Z, Dec 27").
    pub when: String,
    /// Its page on the site.
    pub link: String,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Calendar {
    pub items: Vec<Item>,
    /// When it was fetched, ms (0: never).
    pub at_ms: i64,
    /// The last fetch's failure, if it failed, and when.
    pub error: String,
    pub tried_ms: i64,
}

pub fn kept(db: &Db) -> Calendar {
    db.setting(KEY).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

/// The feed's contests: those with a name, a time and a page of the calendar's own site. An error if it isn't the feed,
/// or none can be read.
pub fn parse(xml: &str) -> Result<Vec<Item>, String> {
    let items: Vec<Item> = crate::dxped::items(xml)?
        .into_iter()
        .map(|i| Item { name: i.title, when: i.description, link: i.link })
        .filter(|i| {
            !i.name.is_empty()
                && i.when.contains('Z')
                && (i.link.starts_with("https://www.contestcalendar.com/")
                    || i.link.starts_with("http://www.contestcalendar.com/"))
        })
        .collect();
    if items.is_empty() { Err("no contests could be read in it".into()) } else { Ok(items) }
}

pub fn due(c: &Calendar, now_ms: i64) -> bool {
    now_ms - c.at_ms >= FRESH_MS && now_ms - c.tried_ms >= RETRY_MS
}

fn download(url: &str) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut r = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(c) => format!("contestcalendar.com answered HTTP {c}"),
        ureq::Error::Timeout(_) => "contestcalendar.com didn't answer in time".into(),
        ureq::Error::HostNotFound => "contestcalendar.com not found (no internet?)".into(),
        _ => "couldn't reach contestcalendar.com".into(),
    })?;
    r.body_mut().with_config().limit(MAX_FEED).read_to_string().map_err(|_| "the calendar couldn't be read".into())
}

/// The calendar, fetched first if it's time to.
pub fn fresh(db: &Db, url: &str, now_ms: i64) -> Calendar {
    let mut c = kept(db);
    if !due(&c, now_ms) {
        return c;
    }
    c.tried_ms = now_ms;
    match download(url).and_then(|t| parse(&t)) {
        Ok(items) => c = Calendar { items, at_ms: now_ms, error: String::new(), tried_ms: now_ms },
        Err(e) => {
            tracing::warn!("contest calendar: {e}");
            c.error = e;
        }
    }
    db.set_setting(KEY, Some(&serde_json::to_string(&c).unwrap_or_default()));
    c
}

fn history_key(book: i64) -> String {
    format!("log.history.{book}")
}

/// A logbook gone, its history with it.
pub fn forget(db: &Db, book: i64) {
    db.set_setting(&history_key(book), None);
}

pub mod api {
    use super::{history_key, kept};
    use crate::App;
    use crate::logbook::api::{err, may};
    use axum::Json;
    use axum::extract::{ConnectInfo, Path, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;
    use std::sync::Arc;

    /// (one at a time: a second page asking waits for the first's fetch, and has its answer)
    static FETCHING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    pub async fn calendar(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        let _one = FETCHING.lock().await;
        let db = app.log.db.clone();
        let c = tokio::task::spawn_blocking(move || super::fresh(&db, super::URL, station::now_ms()))
            .await
            .unwrap_or_else(|_| kept(&app.log.db));
        Json(c).into_response()
    }

    pub async fn history(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        match app.log.db.setting(&history_key(id)) {
            Some(t) => ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], t).into_response(),
            None => err(StatusCode::NOT_FOUND, "this logbook has no call history"),
        }
    }

    pub async fn history_put(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
        body: axum::body::Bytes,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        if !app.log.db.logbooks().iter().any(|b| b.id == id) {
            return err(StatusCode::NOT_FOUND, "no such logbook");
        }
        if body.is_empty() || body.contains(&0) {
            return err(StatusCode::BAD_REQUEST, "not a text file");
        }
        app.log.db.set_setting(&history_key(id), Some(&String::from_utf8_lossy(&body)));
        StatusCode::NO_CONTENT.into_response()
    }

    pub async fn history_delete(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        super::forget(&app.log.db, id);
        StatusCode::NO_CONTENT.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// A calendar feed as the site writes one.
    fn feed(items: &[(&str, &str, &str)]) -> String {
        let mut s = String::from(
            "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\n<rss version=\"2.0\">\n<channel>\n<title>Calendar</title>\n",
        );
        for (t, d, l) in items {
            s += &format!("<item>\n<title>{t}</title>\n<link>{l}</link>\n<description>{d}</description>\n</item>\n");
        }
        s + "</channel>\n</rss>\n"
    }
    const PAGE: &str = "https://www.contestcalendar.com/weeklycontdetails.php?ref=1";

    /// A site that gives each of these in turn, and counts what it's asked.
    fn site(answers: Vec<(u16, String)>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/calendar.rss", l.local_addr().unwrap());
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let a = asked.clone();
        std::thread::spawn(move || {
            for (code, body) in answers {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap();
                a.lock().unwrap().push(String::from_utf8_lossy(&buf[..n]).to_string());
                let _ =
                    write!(s, "HTTP/1.1 {code} x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            }
        });
        (url, asked)
    }

    #[test]
    fn the_feed_read() {
        let ok = feed(&[
            ("Stew &amp; Co Test", "1500Z, Dec 26 to 1500Z, Dec 27", PAGE),
            ("", "0000Z-0100Z, Dec 28", PAGE),
            ("No time", "soon", PAGE),
            ("Elsewhere", "0000Z-0100Z, Dec 28", "javascript:alert(1)"),
        ]);
        assert_eq!(
            parse(&ok).unwrap(),
            [Item { name: "Stew & Co Test".into(), when: "1500Z, Dec 26 to 1500Z, Dec 27".into(), link: PAGE.into() }]
        );
        assert!(parse("<html>Not found</html>").is_err());
        assert!(parse(&feed(&[])).is_err());
        assert!(parse(&feed(&[("x", "0000Z, Dec 1", PAGE)])[..160]).is_err(), "cut short");
    }

    #[test]
    fn fetched_when_old_and_kept_through_failures() {
        let db = Db::memory();
        let one = feed(&[("A", "0000Z-0100Z, Dec 28", PAGE)]);
        let two = feed(&[("B", "0000Z-0100Z, Dec 29", PAGE)]);
        let (url, asked) = site(vec![(200, one), (503, "busy".into()), (200, "<html>".into()), (200, two)]);
        let n = || asked.lock().unwrap().len();
        let now = 1_798_000_000_000;
        let c = fresh(&db, &url, now);
        assert_eq!((c.items.len(), c.at_ms, c.error.as_str()), (1, now, ""));
        assert!(asked.lock().unwrap()[0].to_lowercase().contains("user-agent: hl2trx/"));
        // half a day: from what's kept
        assert_eq!(fresh(&db, &url, now + FRESH_MS - 1), c);
        assert_eq!(n(), 1);
        // the site busy, then giving something else: what there was stays, the failure said; not asked again at once
        let t = now + FRESH_MS;
        let f = fresh(&db, &url, t);
        assert_eq!(
            (f.items[0].name.as_str(), f.at_ms, f.error.as_str()),
            ("A", now, "contestcalendar.com answered HTTP 503")
        );
        assert_eq!(fresh(&db, &url, t + RETRY_MS - 1), f);
        assert_eq!(n(), 2);
        assert!(fresh(&db, &url, t + RETRY_MS).error.contains("not an RSS feed"));
        let g = fresh(&db, &url, t + 2 * RETRY_MS);
        assert_eq!((g.items[0].name.as_str(), g.error.as_str(), n()), ("B", "", 4));
        // nobody there at all, nothing kept
        let db = Db::memory();
        let c = fresh(&db, "http://127.0.0.1:1/", now);
        assert_eq!((c.items.len(), c.at_ms, c.error.as_str()), (0, 0, "couldn't reach contestcalendar.com"));
    }

    #[test]
    fn a_history_goes_with_its_logbook() {
        let db = Db::memory();
        db.set_setting(&history_key(3), Some("K1ABC,Bob"));
        db.set_setting(&history_key(33), Some("W1AW"));
        forget(&db, 3);
        assert_eq!((db.setting(&history_key(3)), db.setting(&history_key(33)).as_deref()), (None, Some("W1AW")));
    }
}
