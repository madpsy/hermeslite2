//! Spots for the panadapter from sources a browser can't reach itself: a DX cluster (telnet, followed for a session
//! while its page asks) and PSKReporter (its query API has no cross-origin access: fetched here, at most every five
//! minutes a band, as it asks). POTA's API is open to pages, so the browser asks it directly.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use wire::pb;
use wire::pb::server_message::Msg as S;

use crate::App;

// ---------------------------------------------------------------------------------------------------------------
// The DX cluster.

/// A cluster's spot line, "DX de SPOTTER:  14025.0  CALL  comment  1234Z".
pub fn parse_dx(line: &str, now_ms: i64) -> Option<pb::Spot> {
    let rest = line.trim_start().strip_prefix("DX de ")?;
    let (spotter, rest) = rest.split_once(':')?;
    let mut words = rest.split_whitespace();
    let khz: f64 = words.next()?.parse().ok()?;
    let call = words.next()?.to_ascii_uppercase();
    if !(1.0..=500_000_000.0).contains(&khz) || !valid_call(&call) {
        return None;
    }
    let tail: Vec<&str> = words.collect();
    // (the time, HHMMZ, ends the line; a locator may follow it)
    let (comment, _) = match tail.iter().rposition(|w| w.len() == 5 && w.ends_with('Z') && w[..4].bytes().all(|b| b.is_ascii_digit())) {
        Some(i) => (tail[..i].join(" "), Some(tail[i])),
        None => (tail.join(" "), None),
    };
    Some(pb::Spot {
        source: "cluster".into(),
        call,
        hz: (khz * 1000.0).round() as u64,
        mode: mode_in(&comment).unwrap_or_default().into(),
        comment,
        spotter: spotter.trim().trim_end_matches("-#").to_ascii_uppercase(),
        time_ms: now_ms,
        argb: 0,
        remove: false,
    })
}

/// A mode a spot's comment names.
fn mode_in(comment: &str) -> Option<&'static str> {
    const MODES: [&str; 14] = ["CW", "SSB", "USB", "LSB", "AM", "FM", "FT8", "FT4", "RTTY", "PSK31", "PSK", "JS8", "SSTV", "OLIVIA"];
    comment.split(|c: char| !c.is_ascii_alphanumeric()).find_map(|w| MODES.iter().find(|m| w.eq_ignore_ascii_case(m)).copied())
}

fn valid_call(c: &str) -> bool {
    (3..=15).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/') && c.bytes().any(|b| b.is_ascii_digit())
}

/// A cluster's settings, checked: host, port, login.
pub fn check(c: &pb::ClusterConfig) -> Result<(String, u16, String), &'static str> {
    let host = c.host.trim();
    if host.is_empty() || host.len() > 253 || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':') {
        return Err("the cluster's host name isn't one");
    }
    let port = u16::try_from(c.port).ok().filter(|&p| p > 0).ok_or("the cluster's port isn't one")?;
    let call = c.call.trim().to_ascii_uppercase();
    if !valid_call(&call) {
        return Err("the cluster needs your callsign to log in (set it under Station)");
    }
    Ok((host.to_string(), port, call))
}

fn status(state: &str, text: impl Into<String>) -> S {
    S::ClusterStatus(pb::ClusterStatus { state: state.into(), text: text.into() })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Follow a cluster, its spots and its state to `out`, again after a drop (a minute later) until the page stops
/// asking (the task is ended).
pub async fn cluster(host: String, port: u16, call: String, out: mpsc::UnboundedSender<S>) {
    loop {
        let _ = out.send(status("connecting", format!("{host}:{port}")));
        let why = match follow(&host, port, &call, &out).await {
            Ok(()) => "the cluster closed the connection".to_string(),
            Err(e) => e,
        };
        tracing::info!("DX cluster {host}:{port}: {why}");
        if out.send(status("closed", format!("{why}; again in a minute"))).is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

async fn follow(host: &str, port: u16, call: &str, out: &mpsc::UnboundedSender<S>) -> Result<(), String> {
    let mut s = tokio::time::timeout(Duration::from_secs(15), tokio::net::TcpStream::connect((host, port)))
        .await
        .map_err(|_| "no answer".to_string())?
        .map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 4096];
    let mut line: Vec<u8> = Vec::new();
    let mut logged_in = false;
    let mut connected = false;
    // (a cluster that never prompts: log in anyway after a moment)
    let prompt_wait = tokio::time::sleep(Duration::from_secs(3));
    tokio::pin!(prompt_wait);
    loop {
        tokio::select! {
            n = s.read(&mut buf) => {
                let n = n.map_err(|e| e.to_string())?;
                if n == 0 { return Ok(()); }
                let mut i = 0;
                while i < n {
                    let b = buf[i];
                    // Telnet's negotiation (IAC ...): refused by silence, skipped.
                    if b == 0xFF {
                        i += if buf.get(i + 1).is_some_and(|c| (0xFB..=0xFE).contains(c)) { 3 } else { 2 };
                        continue;
                    }
                    i += 1;
                    if b == b'\n' {
                        let l = String::from_utf8_lossy(&line).trim_end_matches('\r').to_string();
                        line.clear();
                        if let Some(sp) = parse_dx(&l, now_ms()) {
                            if !connected {
                                connected = true;
                                let _ = out.send(status("connected", ""));
                            }
                            if out.send(S::Spot(sp)).is_err() { return Ok(()); }
                        }
                    } else if line.len() < 512 {
                        line.push(b);
                    }
                }
                // A prompt (no newline): "login:", "Please enter your call:".
                let partial = String::from_utf8_lossy(&line).to_ascii_lowercase();
                if !logged_in && (partial.contains("login") || partial.contains("call")) && partial.trim_end().ends_with(':') {
                    s.write_all(format!("{call}\r\n").as_bytes()).await.map_err(|e| e.to_string())?;
                    logged_in = true;
                    line.clear();
                    connected = true;
                    let _ = out.send(status("connected", ""));
                }
            }
            _ = &mut prompt_wait, if !logged_in => {
                s.write_all(format!("{call}\r\n").as_bytes()).await.map_err(|e| e.to_string())?;
                logged_in = true;
                connected = true;
                let _ = out.send(status("connected", ""));
            }
        }
    }
}

/// A task ended when this goes (the session's cluster).
pub struct Task(pub tokio::task::JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// ---------------------------------------------------------------------------------------------------------------
// PSKReporter: who was heard on a band in the last ten minutes, by anyone (the senders, each once).

/// The bands it is asked about, and their edges (Hz).
const BANDS: [(&str, u64, u64); 12] = [
    ("160m", 1_800_000, 2_000_000),
    ("80m", 3_500_000, 4_000_000),
    ("60m", 5_250_000, 5_450_000),
    ("40m", 7_000_000, 7_300_000),
    ("30m", 10_100_000, 10_150_000),
    ("20m", 14_000_000, 14_350_000),
    ("17m", 18_068_000, 18_168_000),
    ("15m", 21_000_000, 21_450_000),
    ("12m", 24_890_000, 24_990_000),
    ("10m", 28_000_000, 29_700_000),
    ("6m", 50_000_000, 54_000_000),
    ("2200m", 135_700, 137_800),
];
const EVERY: Duration = Duration::from_secs(300);
const MAX_SPOTS: usize = 400;

#[derive(Default)]
pub struct Psk {
    cache: tokio::sync::Mutex<HashMap<&'static str, (Instant, Arc<String>)>>,
}

pub async fn pskreporter(State(app): State<Arc<App>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let Some(&(band, lo, hi)) = BANDS.iter().find(|b| Some(b.0) == q.get("band").map(String::as_str)) else {
        return (StatusCode::BAD_REQUEST, "no such band").into_response();
    };
    let mut cache = app.psk.cache.lock().await;
    if let Some((at, body)) = cache.get(band)
        && at.elapsed() < EVERY
    {
        return json(body.as_str().to_owned());
    }
    let url = format!("https://retrieve.pskreporter.info/query?flowStartSeconds=-600&rronly=1&noactive=1&nolocator=1&frange={lo}-{hi}");
    let got = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut r = agent.get(&url).call().map_err(|e| e.to_string())?;
        r.body_mut().with_config().limit(8 << 20).read_to_string().map_err(|e| e.to_string())
    })
    .await;
    match got.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(xml) => {
            let body = Arc::new(serde_json::to_string(&reports(&xml)).unwrap_or_else(|_| "[]".into()));
            cache.insert(band, (Instant::now(), body.clone()));
            json(body.as_str().to_owned())
        }
        Err(e) => {
            tracing::info!("PSKReporter: {e}");
            // (asked again too soon, or down: the last answer, if any, rather than nothing)
            match cache.get(band) {
                Some((_, body)) => json(body.as_str().to_owned()),
                None => (StatusCode::BAD_GATEWAY, format!("PSKReporter: {e}")).into_response(),
            }
        }
    }
}

fn json(body: String) -> Response {
    ([(axum::http::header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// An attribute of an XML element (the reports are flat, one element each).
fn attr<'a>(el: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let i = el.find(&key)? + key.len();
    let j = el[i..].find('"')?;
    Some(&el[i..i + j])
}

/// The reports as spots: each sender once (heard last), by frequency, at most `MAX_SPOTS`.
pub fn reports(xml: &str) -> Vec<serde_json::Value> {
    let mut by: HashMap<String, (u64, String, i64, i32, String)> = HashMap::new();
    for el in xml.split("<receptionReport ").skip(1) {
        let el = el.split("/>").next().unwrap_or("");
        let el = format!(" {el}");
        let (Some(call), Some(hz)) = (attr(&el, "senderCallsign"), attr(&el, "frequency").and_then(|f| f.parse::<u64>().ok())) else { continue };
        let call = call.to_ascii_uppercase();
        if !valid_call(&call) || hz == 0 {
            continue;
        }
        let t: i64 = attr(&el, "flowStartSeconds").and_then(|v| v.parse().ok()).unwrap_or(0);
        let snr: i32 = attr(&el, "sNR").and_then(|v| v.parse().ok()).unwrap_or(-99);
        let mode = attr(&el, "mode").unwrap_or("").to_string();
        let loc = attr(&el, "senderLocator").unwrap_or("").chars().take(6).collect::<String>();
        let e = by.entry(call).or_insert((hz, mode.clone(), t, snr, loc.clone()));
        if t > e.2 {
            *e = (hz, mode, t, snr.max(e.3), loc);
        } else {
            e.3 = e.3.max(snr);
        }
    }
    let mut v: Vec<_> = by.into_iter().collect();
    v.sort_by_key(|(_, (_, _, t, _, _))| std::cmp::Reverse(*t));
    v.truncate(MAX_SPOTS);
    v.sort_by_key(|(_, (hz, ..))| *hz);
    v.into_iter()
        .map(|(call, (hz, mode, t, snr, loc))| serde_json::json!({ "call": call, "hz": hz, "mode": mode, "timeMs": t * 1000, "snr": snr, "locator": loc }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_lines() {
        let s = parse_dx("DX de SP5XYZ:     14025.0  dl1abc       CW 599 tnx QSO                1234Z", 7).unwrap();
        assert_eq!((s.call.as_str(), s.hz, s.mode.as_str(), s.spotter.as_str()), ("DL1ABC", 14_025_000, "CW", "SP5XYZ"));
        assert_eq!(s.comment, "CW 599 tnx QSO");
        let s = parse_dx("DX de W3LPL-#:    7074.0  JA1XYZ       FT8 -12 dB                     0102Z JO91", 7).unwrap();
        assert_eq!((s.spotter.as_str(), s.mode.as_str(), s.hz), ("W3LPL", "FT8", 7_074_000));
        assert_eq!(parse_dx("DX de K1TTT:  3799.5  VE3XYZ  up 5", 0).unwrap().mode, "");
        for junk in ["", "WWV de W0MU <18>:   SFI=140, A=5", "DX de X: abc CALL1", "DX de X:  14025.0  ???", "hello"] {
            assert!(parse_dx(junk, 0).is_none(), "{junk}");
        }
    }

    #[test]
    fn cluster_settings_are_checked() {
        let c = |h: &str, p: u32, call: &str| check(&pb::ClusterConfig { host: h.into(), port: p, call: call.into() });
        assert_eq!(c("dxc.example.org", 7300, "n0call").unwrap(), ("dxc.example.org".into(), 7300, "N0CALL".into()));
        assert!(c("", 7300, "N0CALL").is_err());
        assert!(c("a b", 7300, "N0CALL").is_err());
        assert!(c("x.org", 0, "N0CALL").is_err());
        assert!(c("x.org", 70000, "N0CALL").is_err());
        assert!(c("x.org", 7300, "").is_err());
        assert!(c("x.org", 7300, "NOCALL").is_err());
    }

    #[test]
    fn reports_are_senders_once() {
        let xml = r#"<?xml version="1.0"?><receptionReports >
  <receptionReport receiverCallsign="A1AA" senderCallsign="K0GUT" senderLocator="FN20qo51" frequency="14075500" flowStartSeconds="100" mode="FT8" sNR="1" />
  <receptionReport receiverCallsign="B1BB" senderCallsign="K0GUT" senderLocator="FN20qo51" frequency="14075510" flowStartSeconds="160" mode="FT8" sNR="-5" />
  <receptionReport receiverCallsign="C1CC" senderCallsign="DL1ABC" frequency="14025000" flowStartSeconds="120" mode="CW" sNR="12" />
  <receptionReport receiverCallsign="C1CC" senderCallsign="bad call" frequency="14025000" flowStartSeconds="120" mode="CW" />
</receptionReports>"#;
        let r = reports(xml);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["call"], "DL1ABC");
        assert_eq!(r[1]["call"], "K0GUT");
        assert_eq!(r[1]["hz"], 14_075_510);
        assert_eq!(r[1]["snr"], 1);
        assert_eq!(r[1]["locator"], "FN20qo");
        assert_eq!(r[1]["timeMs"], 160_000);
    }
}
