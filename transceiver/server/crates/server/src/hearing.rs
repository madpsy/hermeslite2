//! Who hears me: PSK Reporter's spots of a page's own call, live. Each page with its FT QSO window open has one of
//! these (its WebSocket, /ws/hearing?call=...): an MQTT connection of its own to mqtt.pskreporter.info (Tom Fanning
//! M0LTE's live feed of Philip Gladstone's PSK Reporter) for that call's spots on every band (the page picks the band:
//! no new subscription when it changes), and the receivers' own records (rig, antenna, decoder) as the page asks for
//! them. And first, so the map doesn't start empty, the last hours from PSK Reporter's query API (at most every five
//! minutes a call, as it asks: an answer kept that long is given again).
//!
//! To the page, one JSON message each (`k`): "state" (connecting, live, retrying: `in` s, `error`), "spot" (`s`: the
//! feed's message as it came: sq, f, md, rp, t, t_tx, sc, sl, rc, rl, sa, ra, b), "rx" (`call`, `info`: the receiver's
//! record, null when it's gone), "back" (`spots`: the query API's, in the feed's fields; `error`). From the page:
//! `{"rx":["CALL",...]}`, receivers to have records of.
//!
//! MQTT 3.1.1, only what a subscriber needs: CONNECT, SUBSCRIBE (QoS 0), PUBLISH in (a PUBACK for any at QoS 1),
//! PINGREQ; reconnecting for as long as the page wants it, never giving up, gently (5 s, doubling to 60 s at most, a
//! little random below that), as the feed asks.

use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::App;

pub const BROKER: (&str, u16) = ("mqtt.pskreporter.info", 1883);
const KEEPALIVE_S: u16 = 60;
/// A PINGREQ this often; nothing heard for SILENT: the connection's gone.
const PING: Duration = Duration::from_secs(30);
const SILENT: Duration = Duration::from_secs(95);
/// The largest packet taken (a spot is ~250 bytes).
const MAX_PACKET: usize = 64 << 10;
/// Receivers' records asked for at most (a station heard by more is heard well).
const MAX_RX: usize = 3000;
/// The query API: how far back, how often for a call.
const BACK_S: u32 = 6 * 3600;
const BACK_EVERY: Duration = Duration::from_secs(300);
/// Reconnecting: the first wait, and the longest (jitter included).
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(60);

/// The wait after the one given: doubled, to [`RETRY_MAX`] at most.
pub fn next_wait(wait: Duration) -> Duration {
    (wait * 2).min(RETRY_MAX)
}

/// The pause before trying again: the wait and up to a quarter more (`r`, random, spreading out pages that lost the
/// feed together), never past [`RETRY_MAX`].
pub fn pause_for(wait: Duration, r: u32) -> Duration {
    let jitter = Duration::from_millis(u64::from(r % 1000) * wait.as_millis() as u64 / 4000);
    (wait + jitter).min(RETRY_MAX)
}

// ---------------------------------------------------------------------------------------------------------------
// MQTT, the subscriber's part.

pub mod mqtt {
    /// A Remaining Length (1–4 bytes, 7 bits each, least first).
    pub fn length(mut n: usize, out: &mut Vec<u8>) {
        loop {
            let mut b = (n % 128) as u8;
            n /= 128;
            if n > 0 {
                b |= 0x80;
            }
            out.push(b);
            if n == 0 {
                return;
            }
        }
    }

    fn string(s: &str, out: &mut Vec<u8>) {
        out.extend_from_slice(&(s.len() as u16).to_be_bytes());
        out.extend_from_slice(s.as_bytes());
    }

    fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        length(body.len(), &mut out);
        out.extend_from_slice(body);
        out
    }

    /// CONNECT: MQTT 3.1.1, a clean session, no will, no user name.
    pub fn connect(client_id: &str, keepalive_s: u16) -> Vec<u8> {
        let mut b = Vec::new();
        string("MQTT", &mut b);
        b.push(4);
        b.push(0x02);
        b.extend_from_slice(&keepalive_s.to_be_bytes());
        string(client_id, &mut b);
        packet(0x10, &b)
    }

    /// SUBSCRIBE, every topic at QoS 0.
    pub fn subscribe(id: u16, topics: &[String]) -> Vec<u8> {
        let mut b = id.to_be_bytes().to_vec();
        for t in topics {
            string(t, &mut b);
            b.push(0);
        }
        packet(0x82, &b)
    }

    pub const PINGREQ: [u8; 2] = [0xC0, 0];
    pub const DISCONNECT: [u8; 2] = [0xE0, 0];

    pub fn puback(id: u16) -> Vec<u8> {
        packet(0x40, &id.to_be_bytes())
    }

    #[derive(Debug, PartialEq)]
    pub enum Packet {
        /// The return code (0: accepted).
        ConnAck(u8),
        /// The codes, one a topic (0x80: refused).
        SubAck(u16, Vec<u8>),
        Publish {
            topic: String,
            payload: Vec<u8>,
            retain: bool,
            id: Option<u16>,
        },
        PingResp,
        Other(u8),
    }

    /// The first whole packet in `buf` and its length; None until it's all there.
    pub fn parse(buf: &[u8], max: usize) -> Result<Option<(Packet, usize)>, &'static str> {
        if buf.is_empty() {
            return Ok(None);
        }
        let (mut n, mut mult, mut i) = (0usize, 1usize, 1usize);
        loop {
            let Some(&b) = buf.get(i) else { return Ok(None) };
            n += (b & 0x7F) as usize * mult;
            i += 1;
            if b & 0x80 == 0 {
                break;
            }
            mult *= 128;
            if i > 4 {
                return Err("a packet length that isn't one");
            }
        }
        if n > max {
            return Err("a packet too large");
        }
        if buf.len() < i + n {
            return Ok(None);
        }
        let head = buf[0];
        let body = &buf[i..i + n];
        let p = match head >> 4 {
            2 if n >= 2 => Packet::ConnAck(body[1]),
            9 if n >= 2 => Packet::SubAck(u16::from_be_bytes([body[0], body[1]]), body[2..].to_vec()),
            3 => {
                let qos = (head >> 1) & 3;
                if body.len() < 2 {
                    return Err("a PUBLISH without a topic");
                }
                let tl = u16::from_be_bytes([body[0], body[1]]) as usize;
                let rest = body.get(2 + tl..).ok_or("a PUBLISH cut short")?;
                let topic = String::from_utf8_lossy(&body[2..2 + tl]).into_owned();
                let (id, payload) = if qos > 0 {
                    if rest.len() < 2 {
                        return Err("a PUBLISH cut short");
                    }
                    (Some(u16::from_be_bytes([rest[0], rest[1]])), &rest[2..])
                } else {
                    (None, rest)
                };
                Packet::Publish {
                    topic,
                    payload: payload.to_vec(),
                    retain: head & 1 == 1,
                    id,
                }
            }
            13 => Packet::PingResp,
            k => Packet::Other(k),
        };
        Ok(Some((p, i + n)))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Topics.

/// A call as the feed's topics have it: capitals, "/" as ".".
pub fn topic_call(call: &str) -> String {
    call.trim().to_ascii_uppercase().replace('/', ".")
}

/// Every spot of `call` sent, on any band, in any mode.
pub fn spots_topic(call: &str) -> String {
    format!("pskr/filter/v2/+/+/{}/#", topic_call(call))
}

pub fn rx_topic(call: &str) -> String {
    format!("pskr/rxinfo/{}", topic_call(call))
}

/// A call fit to go in a topic: letters, digits, "/" (no wildcards, no levels of its own).
pub fn ok_call(c: &str) -> bool {
    (3..=15).contains(&c.len())
        && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/')
        && c.bytes().any(|b| b.is_ascii_digit())
}

/// A message from the feed, for the page; None for one that isn't ours to pass on.
pub fn to_page(topic: &str, payload: &[u8]) -> Option<String> {
    if topic.starts_with("pskr/filter/") {
        let v: serde_json::Value = serde_json::from_slice(payload).ok()?;
        if !v.is_object() {
            return None;
        }
        return Some(serde_json::json!({ "k": "spot", "s": v }).to_string());
    }
    if let Some(call) = topic.strip_prefix("pskr/rxinfo/") {
        // (an empty retained message: the receiver's gone)
        let info = if payload.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(payload)
                .ok()
                .filter(|v: &serde_json::Value| v.is_object())?
        };
        return Some(serde_json::json!({ "k": "rx", "call": call.replace('.', "/"), "info": info }).to_string());
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------
// The query API: the hours before.

fn attr<'a>(el: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let i = el.find(&key)? + key.len();
    let j = el[i..].find('"')?;
    Some(&el[i..i + j])
}

/// The query API's reception reports, in the feed's fields (no sq; no country numbers: it has names).
pub fn back_spots(xml: &str) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for el in xml.split("<receptionReport ").skip(1) {
        let el = format!(" {}", el.split("/>").next().unwrap_or(""));
        let (Some(rc), Some(sc), Some(f), Some(t)) = (
            attr(&el, "receiverCallsign"),
            attr(&el, "senderCallsign"),
            attr(&el, "frequency").and_then(|v| v.parse::<u64>().ok()),
            attr(&el, "flowStartSeconds").and_then(|v| v.parse::<i64>().ok()),
        ) else {
            continue;
        };
        let mut v = serde_json::json!({ "f": f, "t": t, "md": attr(&el, "mode").unwrap_or(""), "sc": sc, "sl": attr(&el, "senderLocator").unwrap_or(""), "rc": rc, "rl": attr(&el, "receiverLocator").unwrap_or("") });
        if let Some(rp) = attr(&el, "sNR").and_then(|v| v.parse::<i32>().ok()) {
            v["rp"] = rp.into();
        }
        out.push(v);
    }
    out
}

/// Each call's last "back" message, and when it was asked.
type BackCache = Mutex<HashMap<String, (Instant, Arc<String>)>>;

fn back_cache() -> &'static BackCache {
    static C: OnceLock<BackCache> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// The "back" message for `call`: asked of the query API, or as last asked within BACK_EVERY.
async fn back(call: &str) -> String {
    let key = topic_call(call);
    if let Some((at, body)) = back_cache().lock().unwrap().get(&key)
        && at.elapsed() < BACK_EVERY
    {
        return body.as_str().to_owned();
    }
    let url = format!(
        "https://retrieve.pskreporter.info/query?senderCallsign={}&flowStartSeconds=-{BACK_S}&rronly=1&noactive=1",
        call.trim().to_ascii_uppercase().replace('/', "%2F")
    );
    let got = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut r = agent.get(&url).call().map_err(|e| e.to_string())?;
        r.body_mut()
            .with_config()
            .limit(32 << 20)
            .read_to_string()
            .map_err(|e| e.to_string())
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    match got {
        Ok(xml) => {
            let body = Arc::new(serde_json::json!({ "k": "back", "spots": back_spots(&xml) }).to_string());
            back_cache().lock().unwrap().insert(key, (Instant::now(), body.clone()));
            body.as_str().to_owned()
        }
        Err(e) => {
            tracing::info!("PSK Reporter query for {call}: {e}");
            match back_cache().lock().unwrap().get(&key) {
                Some((_, body)) => body.as_str().to_owned(),
                None => {
                    serde_json::json!({ "k": "back", "spots": [], "error": format!("PSK Reporter: {e}") }).to_string()
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The page's socket.

pub async fn upgrade(
    ws: WebSocketUpgrade,
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if app.access.level(peer, &h) < crate::access::Level::Listen {
        return (StatusCode::FORBIDDEN, "sign in to use this server").into_response();
    }
    let call = q.get("call").map(|c| c.trim().to_ascii_uppercase()).unwrap_or_default();
    if !ok_call(&call) {
        return (StatusCode::BAD_REQUEST, "no call to follow").into_response();
    }
    let stopping = app.stopping.clone();
    ws.on_upgrade(move |s| session(s, call, stopping))
}

/// What ended a connection to the feed.
enum Ended {
    Page,
    Feed(String),
}

fn state(s: &str, wait: Option<Duration>, error: Option<&str>) -> String {
    let mut v = serde_json::json!({ "k": "state", "state": s });
    if let Some(w) = wait {
        v["in"] = w.as_secs().into();
    }
    if let Some(e) = error {
        v["error"] = e.into();
    }
    v.to_string()
}

/// The receivers asked for from a page's message: calls fit for a topic, not already had, up to MAX_RX in all.
fn wanted(text: &str, have: &BTreeSet<String>) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return vec![];
    };
    let mut out: Vec<String> = Vec::new();
    for c in v
        .get("rx")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str())
    {
        let c = c.trim().to_ascii_uppercase();
        if have.len() + out.len() >= MAX_RX {
            break;
        }
        if ok_call(&c) && !have.contains(&c) && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

async fn session(mut ws: WebSocket, call: String, mut stopping: tokio::sync::watch::Receiver<bool>) {
    tracing::info!("hearing {call}: a page follows its spots");
    let (btx, mut brx) = tokio::sync::mpsc::channel::<String>(1);
    {
        let call = call.clone();
        tokio::spawn(async move {
            let _ = btx.send(back(&call).await).await;
        });
    }
    let mut rx_calls: BTreeSet<String> = BTreeSet::new();
    let mut wait = RETRY_FIRST;
    // (never given up: only the page going, or the server stopping, ends it)
    loop {
        if ws
            .send(Message::Text(state("connecting", None, None).into()))
            .await
            .is_err()
        {
            return;
        }
        let started = Instant::now();
        let why = feed(&mut ws, &call, &mut rx_calls, &mut brx, &mut stopping).await;
        let e = match why {
            Ended::Page => return,
            Ended::Feed(e) => e,
        };
        if *stopping.borrow() {
            return;
        }
        // (a connection that lasted: the next try soon again)
        if started.elapsed() > RETRY_MAX {
            wait = RETRY_FIRST;
        }
        let pause = pause_for(wait, rand_u32());
        tracing::info!("hearing {call}: {e}; again in {} s", pause.as_secs());
        if ws
            .send(Message::Text(state("retrying", Some(pause), Some(&e)).into()))
            .await
            .is_err()
        {
            return;
        }
        let until = tokio::time::Instant::now() + pause;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(until) => break,
                m = ws.recv() => match m {
                    Some(Ok(Message::Text(t))) => {
                        // (kept for when it's back)
                        let more = wanted(&t, &rx_calls);
                        rx_calls.extend(more);
                    }
                    Some(Ok(_)) => {}
                    _ => return,
                },
                Some(b) = brx.recv() => if ws.send(Message::Text(b.into())).await.is_err() { return },
                _ = stopping.changed() => return,
            }
        }
        wait = next_wait(wait);
    }
}

fn rand_u32() -> u32 {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    u32::from_le_bytes(b)
}

/// One connection to the feed, until it or the page ends.
async fn feed(
    ws: &mut WebSocket,
    call: &str,
    rx_calls: &mut BTreeSet<String>,
    brx: &mut tokio::sync::mpsc::Receiver<String>,
    stopping: &mut tokio::sync::watch::Receiver<bool>,
) -> Ended {
    let mut conn = match tokio::time::timeout(Duration::from_secs(15), TcpStream::connect(BROKER)).await {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => return Ended::Feed(format!("can't reach {}: {e}", BROKER.0)),
        Err(_) => return Ended::Feed(format!("no answer from {}", BROKER.0)),
    };
    let _ = conn.set_nodelay(true);
    let id = format!("hl2trx-{}-{:08x}", topic_call(call), rand_u32());
    if let Err(e) = conn.write_all(&mqtt::connect(&id, KEEPALIVE_S)).await {
        return Ended::Feed(e.to_string());
    }
    let mut next_id: u16 = 1;
    let mut buf: Vec<u8> = Vec::with_capacity(16 << 10);
    let mut chunk = vec![0u8; 16 << 10];
    let mut live = false;
    let mut heard = Instant::now();
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + PING, PING);
    let first_wait = tokio::time::sleep(Duration::from_secs(15));
    tokio::pin!(first_wait);
    let sub = |topics: &[String], next_id: &mut u16| -> Vec<Vec<u8>> {
        // (a SUBSCRIBE of 50 topics at most)
        topics
            .chunks(50)
            .map(|c| {
                let p = mqtt::subscribe(*next_id, c);
                *next_id = next_id.wrapping_add(1).max(1);
                p
            })
            .collect()
    };
    loop {
        tokio::select! {
            r = conn.read(&mut chunk) => {
                let n = match r {
                    Ok(0) => return Ended::Feed("the feed closed the connection".into()),
                    Ok(n) => n,
                    Err(e) => return Ended::Feed(e.to_string()),
                };
                heard = Instant::now();
                buf.extend_from_slice(&chunk[..n]);
                loop {
                    let (p, used) = match mqtt::parse(&buf, MAX_PACKET) {
                        Ok(Some(x)) => x,
                        Ok(None) => break,
                        Err(e) => return Ended::Feed(e.into()),
                    };
                    buf.drain(..used);
                    match p {
                        mqtt::Packet::ConnAck(0) => {
                            live = true;
                            let mut topics = vec![spots_topic(call)];
                            topics.extend(rx_calls.iter().map(|c| rx_topic(c)));
                            for p in sub(&topics, &mut next_id) {
                                if let Err(e) = conn.write_all(&p).await {
                                    return Ended::Feed(e.to_string());
                                }
                            }
                            if ws.send(Message::Text(state("live", None, None).into())).await.is_err() {
                                let _ = conn.write_all(&mqtt::DISCONNECT).await;
                                return Ended::Page;
                            }
                        }
                        mqtt::Packet::ConnAck(c) => return Ended::Feed(format!("the feed refused the connection (code {c})")),
                        mqtt::Packet::SubAck(_, codes) => {
                            if codes.contains(&0x80) {
                                tracing::info!("hearing {call}: a subscription refused");
                            }
                        }
                        mqtt::Packet::Publish { topic, payload, id, .. } => {
                            if let Some(id) = id {
                                let _ = conn.write_all(&mqtt::puback(id)).await;
                            }
                            if let Some(m) = to_page(&topic, &payload)
                                && ws.send(Message::Text(m.into())).await.is_err()
                            {
                                let _ = conn.write_all(&mqtt::DISCONNECT).await;
                                return Ended::Page;
                            }
                        }
                        _ => {}
                    }
                }
            }
            m = ws.recv() => match m {
                Some(Ok(Message::Text(t))) => {
                    let more = wanted(&t, rx_calls);
                    rx_calls.extend(more.iter().cloned());
                    if live && !more.is_empty() {
                        let topics: Vec<String> = more.iter().map(|c| rx_topic(c)).collect();
                        for p in sub(&topics, &mut next_id) {
                            if let Err(e) = conn.write_all(&p).await {
                                return Ended::Feed(e.to_string());
                            }
                        }
                    }
                }
                Some(Ok(_)) => {}
                _ => {
                    let _ = conn.write_all(&mqtt::DISCONNECT).await;
                    return Ended::Page;
                }
            },
            Some(b) = brx.recv() => if ws.send(Message::Text(b.into())).await.is_err() {
                let _ = conn.write_all(&mqtt::DISCONNECT).await;
                return Ended::Page;
            },
            _ = ping.tick() => {
                if heard.elapsed() > SILENT {
                    return Ended::Feed("the feed went silent".into());
                }
                if let Err(e) = conn.write_all(&mqtt::PINGREQ).await {
                    return Ended::Feed(e.to_string());
                }
            }
            _ = &mut first_wait, if !live => return Ended::Feed("the feed didn't accept the connection".into()),
            _ = stopping.changed() => {
                let _ = conn.write_all(&mqtt::DISCONNECT).await;
                return Ended::Page;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mqtt::Packet;

    #[test]
    fn lengths() {
        let enc = |n| {
            let mut v = Vec::new();
            mqtt::length(n, &mut v);
            v
        };
        assert_eq!(enc(0), [0]);
        assert_eq!(enc(127), [0x7F]);
        assert_eq!(enc(128), [0x80, 0x01]);
        assert_eq!(enc(16_383), [0xFF, 0x7F]);
        assert_eq!(enc(16_384), [0x80, 0x80, 0x01]);
    }

    #[test]
    fn connect_and_subscribe_bytes() {
        let c = mqtt::connect("ab", 60);
        assert_eq!(
            c,
            [0x10, 14, 0, 4, b'M', b'Q', b'T', b'T', 4, 2, 0, 60, 0, 2, b'a', b'b']
        );
        let s = mqtt::subscribe(7, &["a/b".into(), "c".into()]);
        assert_eq!(s, [0x82, 12, 0, 7, 0, 3, b'a', b'/', b'b', 0, 0, 1, b'c', 0]);
        assert_eq!(mqtt::puback(0x0102), [0x40, 2, 1, 2]);
    }

    #[test]
    fn packets_parsed_whole_or_not_yet() {
        assert_eq!(
            mqtt::parse(&[0x20, 2, 0, 0], 100).unwrap(),
            Some((Packet::ConnAck(0), 4))
        );
        assert_eq!(mqtt::parse(&[0x20, 2, 0], 100).unwrap(), None);
        assert_eq!(
            mqtt::parse(&[0x90, 4, 0, 1, 0, 0x80], 100).unwrap(),
            Some((Packet::SubAck(1, vec![0, 0x80]), 6))
        );
        // a retained PUBLISH at QoS 0, then a PINGRESP after it
        let mut b = vec![0x31, 7, 0, 3, b'x', b'/', b'y', b'h', b'i', 0xD0, 0];
        let (p, n) = mqtt::parse(&b, 100).unwrap().unwrap();
        assert_eq!(
            p,
            Packet::Publish {
                topic: "x/y".into(),
                payload: b"hi".to_vec(),
                retain: true,
                id: None
            }
        );
        b.drain(..n);
        assert_eq!(mqtt::parse(&b, 100).unwrap(), Some((Packet::PingResp, 2)));
        // QoS 1: a packet id before the payload
        assert_eq!(
            mqtt::parse(&[0x32, 7, 0, 1, b't', 0, 9, b'o', b'k'], 100).unwrap(),
            Some((
                Packet::Publish {
                    topic: "t".into(),
                    payload: b"ok".to_vec(),
                    retain: false,
                    id: Some(9)
                },
                9
            ))
        );
        assert!(mqtt::parse(&[0x30, 0x80, 0x80, 0x80, 0x80, 1], 1 << 30).is_err());
        assert!(mqtt::parse(&[0x30, 0xFF, 0x7F], 100).is_err());
    }

    #[test]
    fn topics_and_calls() {
        assert_eq!(spots_topic("m9psy"), "pskr/filter/v2/+/+/M9PSY/#");
        assert_eq!(spots_topic("F/M0LTE/P"), "pskr/filter/v2/+/+/F.M0LTE.P/#");
        assert_eq!(rx_topic("EA8/DL1ABC"), "pskr/rxinfo/EA8.DL1ABC");
        assert!(ok_call("M9PSY") && ok_call("F/M0LTE/P"));
        assert!(!ok_call("M9PSY/#") && !ok_call("A+1") && !ok_call("NODIGIT") && !ok_call(""));
    }

    // (as the feed sent them, 2026-12-15)
    const SPOT: &str = r#"{"sq":75975408696,"f":7074322,"md":"FT8","rp":3,"t":1797353910,"t_tx":1797353910,"sc":"M9PSY","sl":"IO86ha","rc":"ES5PC","rl":"KO38hj","sa":223,"ra":52,"b":"40m"}"#;
    const RXINFO: &str = r#"{"call":"N7QXB","antenna":"160 Meter Dipole","rig":"Elecraft K4","decoder":"UberSDR 0.1.70","grid":"DN40cq50","time_start":1,"ts":1797322874}"#;

    #[test]
    fn feed_messages_for_the_page() {
        let s: serde_json::Value = serde_json::from_str(
            &to_page("pskr/filter/v2/40m/FT8/M9PSY/ES5PC/IO86/KO38/223/52", SPOT.as_bytes()).unwrap(),
        )
        .unwrap();
        assert_eq!(s["k"], "spot");
        assert_eq!(s["s"]["rc"], "ES5PC");
        assert_eq!(s["s"]["rp"], 3);
        let r: serde_json::Value =
            serde_json::from_str(&to_page("pskr/rxinfo/N7QXB", RXINFO.as_bytes()).unwrap()).unwrap();
        assert_eq!(
            (r["k"].as_str(), r["call"].as_str(), r["info"]["rig"].as_str()),
            (Some("rx"), Some("N7QXB"), Some("Elecraft K4"))
        );
        let gone: serde_json::Value = serde_json::from_str(&to_page("pskr/rxinfo/EA8.DL1ABC", b"").unwrap()).unwrap();
        assert_eq!(gone["call"], "EA8/DL1ABC");
        assert!(gone["info"].is_null());
        assert!(to_page("pskr/filter/v2/x", b"not json").is_none());
        assert!(to_page("pskr/filter/v2/x", b"[1]").is_none());
        assert!(to_page("elsewhere", SPOT.as_bytes()).is_none());
    }

    #[test]
    fn query_api_reports_in_the_feed_fields() {
        // (as the query API sent them, 2026-12-15)
        let xml = r#"<?xml version="1.0"?>
<receptionReports >
  <lastSequenceNumber value="75975428397"/>
  <receptionReport receiverCallsign="SA6FOL" receiverLocator="JO67QS" senderCallsign="M9PSY" senderLocator="IO86ha" frequency="7076370" flowStartSeconds="1797354375" mode="FT8" isSender="1" receiverRegion="Ulricehamns Kommun, V&#228;stra G&#246;taland" receiverDXCC="Sweden" receiverDXCCCode="SM" sNR="-3" />
  <receptionReport receiverCallsign="CT1EYQ" senderCallsign="M9PSY" frequency="7076436" flowStartSeconds="1797354225" mode="FT8" />
  <receptionReport receiverCallsign="X" senderCallsign="M9PSY" mode="FT8" />
</receptionReports>"#;
        let v = back_spots(xml);
        assert_eq!(v.len(), 2);
        assert_eq!(
            v[0],
            serde_json::json!({ "f": 7076370, "t": 1797354375i64, "md": "FT8", "sc": "M9PSY", "sl": "IO86ha", "rc": "SA6FOL", "rl": "JO67QS", "rp": -3 })
        );
        assert!(v[1].get("rp").is_none());
        assert_eq!(v[1]["rl"], "");
    }

    #[test]
    /// Reconnecting: 5, 10, 20, 40, then 60 s for ever; the jitter never takes a pause past 60 s, nor below the wait.
    #[test]
    fn reconnects_back_off_to_a_minute() {
        let mut w = RETRY_FIRST;
        let mut seen = vec![];
        for _ in 0..50 {
            seen.push(w.as_secs());
            w = next_wait(w);
        }
        assert_eq!(&seen[..6], &[5, 10, 20, 40, 60, 60]);
        assert!(seen.iter().all(|s| *s <= 60) && *seen.last().unwrap() == 60);
        for wait in [5, 10, 20, 40, 60].map(Duration::from_secs) {
            for r in [0, 1, 499, 999, 1000, u32::MAX] {
                let p = pause_for(wait, r);
                assert!(p >= wait && p <= RETRY_MAX, "{wait:?} {r} {p:?}");
            }
        }
        assert_eq!(pause_for(Duration::from_secs(40), 999), Duration::from_millis(49_990));
        assert_eq!(pause_for(Duration::from_secs(60), 999), RETRY_MAX);
    }

    #[test]
    fn receivers_wanted() {
        let have: BTreeSet<String> = ["ES5PC".to_string()].into();
        assert_eq!(
            wanted(r#"{"rx":["es5pc","sa6fol","SA6FOL","bad/#","OK1AB"]}"#, &have),
            ["SA6FOL", "OK1AB"]
        );
        assert!(wanted("nonsense", &have).is_empty());
    }
}
