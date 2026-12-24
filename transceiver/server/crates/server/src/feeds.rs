//! The activators' spot lists (POTA's, SOTA's, WWFF's): asked here while pages show them, never by a page, and one
//! answer serves every page. They're handed on as they come: the page reads them. And an operator's own spot, sent on
//! to POTA.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

/// What SOTA's servers are told is asking: a plain Firefox.
pub const SOTA_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";
const AGENT: &str = concat!("hl2trx/", env!("CARGO_PKG_VERSION"));

/// The most of an answer that's read (a day of WWFF's is some hundred kB).
const MAX_BYTES: u64 = 8 << 20;
/// Asked again this soon after a failure, at the earliest.
const RETRY: Duration = Duration::from_secs(60);

struct Feed {
    source: &'static str,
    name: &'static str,
    list: &'static str,
    /// Its word for whether the list has changed, asked first: the list only when it's another.
    epoch: Option<&'static str>,
    agent: &'static str,
    /// Asked no more often than this (a little under how often a page asks here, so that no page's turn is missed).
    every: Duration,
}

const FEEDS: [Feed; 3] = [
    Feed {
        source: "pota",
        name: "POTA",
        list: "https://api.pota.app/spot/activator",
        epoch: None,
        agent: AGENT,
        every: Duration::from_secs(110),
    },
    Feed {
        source: "sota",
        name: "SOTA",
        list: "https://api-db2.sota.org.uk/api/spots/-1/all/all",
        epoch: Some("https://api-db2.sota.org.uk/api/spots/epoch"),
        agent: SOTA_AGENT,
        every: Duration::from_secs(170),
    },
    Feed {
        source: "wwff",
        name: "WWFF",
        list: "https://spots.wwff.co/static/spots.json",
        epoch: None,
        agent: AGENT,
        every: Duration::from_secs(110),
    },
];

/// A list as last asked for.
#[derive(Default)]
struct Kept {
    asked: Option<Instant>,
    epoch: String,
    body: String,
    /// Why the last asking failed ("" it didn't).
    error: String,
}

impl Kept {
    fn due(&self, every: Duration) -> bool {
        let wait = if self.error.is_empty() { every } else { RETRY };
        self.asked.is_none_or(|t| t.elapsed() >= wait)
    }

    /// Asked now. One that fails keeps what there was, and says why.
    fn ask(&mut self, f: &Feed) {
        self.asked = Some(Instant::now());
        self.error = self.read(f).err().unwrap_or_default();
    }

    fn read(&mut self, f: &Feed) -> Result<(), String> {
        let epoch = match f.epoch {
            Some(url) => get(f, url)?.trim().to_string(),
            None => String::new(),
        };
        if !epoch.is_empty() && epoch == self.epoch {
            return Ok(());
        }
        let body = get(f, f.list)?;
        if !matches!(serde_json::from_str(&body), Ok(serde_json::Value::Array(_))) {
            return Err(format!("{} sent something that isn't a list of spots", f.name));
        }
        self.body = body;
        self.epoch = epoch;
        Ok(())
    }
}

fn get(f: &Feed, url: &str) -> Result<String, String> {
    let name = f.name;
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).user_agent(f.agent).build().into();
    let mut r = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(c) => format!("{name} answered HTTP {c}"),
        ureq::Error::Timeout(_) => format!("{name} didn't answer in time"),
        ureq::Error::HostNotFound => format!("{name} wasn't found: has the server internet?"),
        _ => format!("couldn't reach {name}"),
    })?;
    r.body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_string()
        .map_err(|_| format!("{name}'s answer couldn't be read"))
}

#[derive(Default)]
pub struct Feeds([Arc<tokio::sync::Mutex<Kept>>; FEEDS.len()]);

/// `?source=`: its list, asked for first if it's due.
pub async fn activators(feeds: &Feeds, q: &HashMap<String, String>) -> Response {
    let Some(i) = FEEDS.iter().position(|f| Some(f.source) == q.get("source").map(String::as_str)) else {
        return (StatusCode::BAD_REQUEST, "no such list").into_response();
    };
    // (pages asking together wait for the one asking)
    let mut kept = feeds.0[i].clone().lock_owned().await;
    let done = tokio::task::spawn_blocking(move || {
        if kept.due(FEEDS[i].every) {
            kept.ask(&FEEDS[i]);
            if !kept.error.is_empty() {
                tracing::info!("{}", kept.error);
            }
        }
        if kept.error.is_empty() { Ok(kept.body.clone()) } else { Err(kept.error.clone()) }
    })
    .await;
    match done.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, e).into_response(),
    }
}

/// Where POTA takes a spot (as its own page sends one).
const POTA_SPOT: &str = "https://api.pota.app/spot/";

/// An operator's spot of themselves, as the page showed it to them.
#[derive(serde::Deserialize, serde::Serialize)]
pub struct SelfSpot {
    activator: String,
    spotter: String,
    /// kHz.
    frequency: String,
    reference: String,
    mode: String,
    comments: String,
}

impl SelfSpot {
    /// Only ever a station's spot of itself, of an ordinary size.
    fn ok(&self) -> bool {
        let short = |s: &str, max: usize| !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control);
        self.activator == self.spotter
            && short(&self.activator, 20)
            && short(&self.reference, 20)
            && short(&self.mode, 20)
            && self.frequency.parse::<f64>().is_ok_and(|f| f > 0.0 && f < 1e9)
            && self.comments.chars().count() <= 200
    }
}

/// Sent to POTA, once: never tried again (it may have arrived).
pub async fn spot_me(s: SelfSpot) -> Response {
    if !s.ok() {
        return (StatusCode::BAD_REQUEST, "That isn't a spot of yourself").into_response();
    }
    match tokio::task::spawn_blocking(move || post(POTA_SPOT, &s)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e)) => (StatusCode::BAD_GATEWAY, e).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "The spot failed").into_response(),
    }
}

fn post(url: &str, s: &SelfSpot) -> Result<(), String> {
    let mut body = serde_json::to_value(s).map_err(|e| e.to_string())?;
    body["source"] = "hl2trx".into();
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).user_agent(AGENT).build().into();
    match agent.post(url).header("Content-Type", "application/json").send(body.to_string()) {
        Ok(_) => Ok(()),
        Err(ureq::Error::StatusCode(c)) => Err(format!("POTA didn't take it ({c})")),
        Err(ureq::Error::HostNotFound | ureq::Error::ConnectionFailed) => {
            Err("POTA can't be reached: has the server internet?".into())
        }
        Err(_) => {
            Err("No answer from POTA: it may have been posted, so look at pota.app before sending it again".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Mutex;

    type Seen = Arc<Mutex<Vec<(String, String)>>>;

    /// A stand-in for the service: `answers` in turn (status, body), and what asked for what.
    fn service(answers: Vec<(u16, &'static str)>) -> (&'static str, Seen) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base: &'static str = Box::leak(format!("http://{}", l.local_addr().unwrap()).into_boxed_str());
        let seen = Seen::default();
        let s = seen.clone();
        std::thread::spawn(move || {
            for (code, body) in answers {
                let (mut c, _) = l.accept().unwrap();
                let (mut path, mut agent) = (String::new(), String::new());
                for line in BufReader::new(c.try_clone().unwrap()).lines().map_while(Result::ok) {
                    if line.is_empty() {
                        break;
                    }
                    if path.is_empty() {
                        path = line.split(' ').nth(1).unwrap().to_string();
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("user-agent")
                    {
                        agent = v.trim().to_string();
                    }
                }
                s.lock().unwrap().push((path, agent));
                write!(c, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .unwrap();
            }
        });
        (base, seen)
    }

    fn feed(base: &str, epoch: bool) -> Feed {
        let at = |p: &str| -> &'static str { Box::leak(format!("{base}{p}").into_boxed_str()) };
        Feed {
            source: "sota",
            name: "SOTA",
            list: at("/list"),
            epoch: epoch.then(|| at("/epoch")),
            agent: SOTA_AGENT,
            every: Duration::from_secs(170),
        }
    }

    #[test]
    fn sota_is_asked_as_firefox_and_the_list_only_when_it_has_changed() {
        let (base, seen) = service(vec![(200, "\"a1\""), (200, "[1]"), (200, "\"a1\""), (200, "\"a2\""), (200, "[2]")]);
        let (f, mut k) = (feed(base, true), Kept::default());
        for want in ["[1]", "[1]", "[2]"] {
            k.ask(&f);
            assert_eq!((k.body.as_str(), k.error.as_str()), (want, ""));
        }
        let seen = seen.lock().unwrap();
        let paths: Vec<&str> = seen.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(paths, ["/epoch", "/list", "/epoch", "/epoch", "/list"]);
        for (_, agent) in seen.iter() {
            assert_eq!(agent, SOTA_AGENT);
            assert!(agent.contains("Firefox/") && !agent.contains("hl2trx"));
        }
        assert!(FEEDS.iter().all(|f| f.list.contains("sota.org.uk") == (f.agent == SOTA_AGENT)));
    }

    #[test]
    fn a_failure_is_said_and_the_list_asked_for_again() {
        let (base, _) = service(vec![
            (200, "a1"),
            (200, "[1]"),
            (200, "a2"),
            (503, "busy"),
            (200, "a2"),
            (200, "<html>"),
            (200, "a2"),
            (200, "[2]"),
        ]);
        let (f, mut k) = (feed(base, true), Kept::default());
        for want in [
            ("[1]", ""),
            ("[1]", "SOTA answered HTTP 503"),
            ("[1]", "SOTA sent something that isn't a list of spots"),
            ("[2]", ""),
        ] {
            k.ask(&f);
            assert_eq!((k.body.as_str(), k.error.as_str()), want);
        }
    }

    #[test]
    fn a_spot_of_oneself_goes_once_and_only_ones_own() {
        let s = |who: &str, by: &str| SelfSpot {
            activator: who.into(),
            spotter: by.into(),
            frequency: "14285".into(),
            reference: "GB-0001".into(),
            mode: "SSB".into(),
            comments: "hi".into(),
        };
        assert!(s("M0ABC", "M0ABC").ok());
        assert!(!s("K1ABC", "M0ABC").ok() && !s("", "").ok());
        assert!(!SelfSpot { frequency: "x".into(), ..s("M0ABC", "M0ABC") }.ok());
        assert!(!SelfSpot { comments: "x".repeat(201), ..s("M0ABC", "M0ABC") }.ok());
        let (base, seen) = service(vec![(200, "[]"), (400, "no")]);
        assert_eq!(post(base, &s("M0ABC", "M0ABC")), Ok(()));
        assert_eq!(post(base, &s("M0ABC", "M0ABC")), Err("POTA didn't take it (400)".into()));
        assert!(seen.lock().unwrap().iter().all(|x| x.1 == AGENT));
        // (nobody there any more)
        assert!(post("http://127.0.0.1:1", &s("M0ABC", "M0ABC")).is_err());
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn asked_no_more_often_than_it_may_be() {
        let ago = |s| Instant::now().checked_sub(Duration::from_secs(s));
        let every = Duration::from_secs(170);
        assert!(Kept::default().due(every));
        assert!(!Kept { asked: ago(165), ..Default::default() }.due(every));
        assert!(Kept { asked: ago(171), ..Default::default() }.due(every));
        assert!(!Kept { asked: ago(50), error: "x".into(), ..Default::default() }.due(every));
        assert!(Kept { asked: ago(61), error: "x".into(), ..Default::default() }.due(every));
    }

    #[tokio::test]
    async fn pages_share_one_answer() {
        let feeds = Feeds::default();
        *feeds.0[1].lock().await = Kept { asked: Some(Instant::now()), body: "[7]".into(), ..Default::default() };
        let q = |s: &str| HashMap::from([("source".to_string(), s.to_string())]);
        for _ in 0..2 {
            let r = activators(&feeds, &q("sota")).await;
            assert_eq!(r.status(), StatusCode::OK);
            assert_eq!(axum::body::to_bytes(r.into_body(), 99).await.unwrap(), "[7]");
        }
        assert_eq!(activators(&feeds, &q("http://x")).await.status(), StatusCode::BAD_REQUEST);
        feeds.0[1].lock().await.error = "SOTA answered HTTP 503".into();
        assert_eq!(activators(&feeds, &q("sota")).await.status(), StatusCode::BAD_GATEWAY);
    }
}
