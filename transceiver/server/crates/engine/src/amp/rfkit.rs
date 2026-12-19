//! RF-KIT (RF2K-S) on the network: its REST API, as the vendor's published API document (0.9.0) has it. Plain HTTP
//! with JSON bodies, no login; each request on a connection of its own, one at a time (`net::HttpPort`: what's written
//! here are whole requests, what's read whole responses, one for each, in order, a 599 for one that got none).
//!
//! `GET /info` finds it (an answer that isn't one of its documents doesn't count); then `/power` and `/data` every
//! quarter second with one of `/operate-mode`, `/antennas`, `/tuner`, `/operational-interface` in turn. Commands:
//! operate or standby, an internal antenna (1–4), and clearing its error (`POST /error/reset`), each read back. A
//! non-empty status text in `/data` is its error, as its display shows it. Its band comes from the radio (its CAT, UDP
//! or TCI interface, or its own counter): nothing here sets it. Three requests in a row with no response and it's gone.
//! It has no network keying, no switching on or off, and no tune command (only on a modified server): none used.

use super::{Atu, Caps, Command, Driver, HF_6M, Link, PowerOn, Reading, State, Status, band_of, net};
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const CAPS: Caps = Caps {
    kind: super::Kind::Rfkit,
    maker: "RF-KIT",
    family: "RF2K-S",
    bauds: &[],
    default_baud: 0,
    baud_auto: false,
    power_on: PowerOn::None,
    power_off: false,
    tx_reported: false,
    standby: true,
    band_set: false,
    guard: false,
    bands: HF_6M,
    readings: &[
        Reading::Fwd,
        Reading::Rev,
        Reading::Swr,
        Reading::Temp,
        Reading::SupplyV,
        Reading::DrainA,
        Reading::MeasuredKhz,
    ],
    fault_clear: true,
    atu_modes: false,
    atu_manual: false,
    antennas: 4,
    antenna_next_only: false,
    levels: false,
    inputs: 0,
    serial_ptt: false,
    fresh: Duration::from_millis(1000),
    drive_full_w: 0.0,
    drive_max_w: 0.0,
    transport: super::Transport::Http(8080),
    note: "On the network: its address, and :port if not 8080 (its REST API, plain HTTP, no login). Its band comes from the radio through its own interface (CAT, UDP, TCI or its counter), not from here. Clear faults resets its error state: deal with the cause first. The radio's PTT output keys it.",
};

/// Polled this often (`/power`, `/data` and one more).
const POLL: Duration = Duration::from_millis(250);
/// Asked what it is this often while it isn't found.
const HELLO_EVERY: Duration = Duration::from_secs(2);
/// This many requests in a row with no response: it's gone.
const MAX_FAILS: u32 = 3;
/// A request with nothing back this long (the port gives up well before): the link is started again.
const STUCK: Duration = Duration::from_secs(30);
/// Output power that means it's transmitting (W), in operate.
const TX_W: f32 = 1.0;
/// Its internal antennas.
const ANTENNAS: u8 = 4;

const SLOW: &[&str] = &["/operate-mode", "/antennas", "/tuner", "/operational-interface"];

#[derive(Clone, Debug, PartialEq)]
struct Req {
    method: &'static str,
    path: &'static str,
    body: String,
}

impl Req {
    fn get(path: &'static str) -> Req {
        Req { method: "GET", path, body: String::new() }
    }

    fn frame(&self) -> Vec<u8> {
        if self.method == "GET" {
            format!("GET {} HTTP/1.1\r\nAccept: application/json\r\n\r\n", self.path).into_bytes()
        } else {
            format!("{} {} HTTP/1.1\r\nAccept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", self.method, self.path, self.body.len(), self.body).into_bytes()
        }
    }
}

/// A JSON object (None: too long, not JSON, or not an object).
fn obj(body: &[u8]) -> Option<Map<String, Value>> {
    if body.is_empty() || body.len() > net::MAX_BODY {
        return None;
    }
    match serde_json::from_slice::<Value>(body).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// One of its measurements, `{value, unit}`: the value and the unit.
fn measure(v: Option<&Value>) -> Option<(f64, String)> {
    let o = v?.as_object()?;
    let x = o.get("value")?.as_f64().filter(|x| x.is_finite() && x.abs() < 1e9)?;
    Some((x, o.get("unit").and_then(Value::as_str).unwrap_or("").trim().to_string()))
}

/// A frequency in kHz from its unit (None: a unit not known).
fn khz(v: f64, unit: &str) -> Option<f64> {
    match unit.to_ascii_lowercase().as_str() {
        "hz" => Some(v / 1e3),
        "khz" | "" => Some(v),
        "mhz" => Some(v * 1e3),
        _ => None,
    }
}

/// Its error, from `/data`'s status text ("" none).
fn set_fault(st: &mut Status, text: &str) {
    let t = text.trim();
    (st.fault, st.fault_code) =
        if t.is_empty() { (String::new(), String::new()) } else { (t.to_string(), t.to_string()) };
}

/// A band by its metres (160, 80, … 6): its `HAM` index.
fn band_by_metres(m: i64) -> Option<usize> {
    super::HAM.iter().position(|b| b.name.trim_end_matches(" m").parse::<i64>().ok() == Some(m))
}

pub struct Rfkit {
    st: Status,
    buf: Vec<u8>,
    /// Requests sent, oldest first, awaiting their responses (the port answers each, in order).
    inflight: VecDeque<(Req, Instant)>,
    /// Read-backs after commands, ahead of the polls; the polls of this round.
    cmds: VecDeque<Req>,
    polls: VecDeque<Req>,
    slow_i: usize,
    round_at: Option<Instant>,
    detected: bool,
    fails: u32,
    hello_at: Option<Instant>,
    op: Option<bool>,
    tuning: bool,
    /// Its tuner in line with nothing stored for the frequency, and its interface's error ("" none).
    not_tuned: bool,
    iface_err: String,
    /// The internal antennas it lists as usable.
    usable: Vec<u8>,
}

impl Rfkit {
    pub fn new(port: &str, _now: Instant) -> Rfkit {
        Rfkit {
            st: Status { kind: super::Kind::Rfkit, port: port.to_string(), link: Link::NoAnswer, ..Default::default() },
            buf: Vec::new(),
            inflight: VecDeque::new(),
            cmds: VecDeque::new(),
            polls: VecDeque::new(),
            slow_i: 0,
            round_at: None,
            detected: false,
            fails: 0,
            hello_at: None,
            op: None,
            tuning: false,
            not_tuned: false,
            iface_err: String::new(),
            usable: Vec::new(),
        }
    }

    fn send(&mut self, r: Req, now: Instant) -> Vec<Vec<u8>> {
        let f = r.frame();
        self.inflight.push_back((r, now));
        vec![f]
    }

    fn update_state(&mut self) {
        self.st.state = if self.tuning {
            State::Tuning
        } else {
            match self.op {
                Some(true) if self.st.fwd_w >= TX_W => State::Transmitting,
                Some(true) => State::Operate,
                Some(false) => State::Standby,
                None => State::Unknown,
            }
        };
        let w: Vec<&str> = [
            if self.not_tuned { "no stored tuning for this frequency (it won't transmit until tuned)" } else { "" },
            &self.iface_err,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
        self.st.warning = w.join("; ");
        self.st.warning_code = if self.st.warning.is_empty() { String::new() } else { "!".into() };
    }

    fn lost(&mut self) {
        self.detected = false;
        self.fails = 0;
        self.op = None;
        self.tuning = false;
        self.not_tuned = false;
        self.iface_err.clear();
        self.usable.clear();
        self.cmds.clear();
        self.polls.clear();
        self.round_at = None;
        let keep = Status {
            kind: self.st.kind,
            port: std::mem::take(&mut self.st.port),
            follow: self.st.follow,
            link: Link::NoAnswer,
            frames: self.st.frames,
            ..Default::default()
        };
        self.st = keep;
    }

    /// A response to `r`.
    fn answer(&mut self, r: &Req, code: u16, body: &[u8], now: Instant) {
        if code == net::NO_RESPONSE {
            self.fails += 1;
            tracing::debug!("RF-KIT at {}: {} {}: {}", self.st.port, r.method, r.path, String::from_utf8_lossy(body));
            if r.path == "/data" {
                // (its last status is stale: a fault that may have cleared isn't kept)
                set_fault(&mut self.st, "");
            }
            if self.detected && self.fails >= MAX_FAILS {
                self.lost();
            }
            return;
        }
        // (an HTTP status of any kind is it answering)
        self.fails = 0;
        self.st.frames += 1;
        if !(200..300).contains(&code) {
            let o = obj(body);
            let why =
                o.as_ref().and_then(|o| o.get("reason").or(o.get("status"))).and_then(Value::as_str).unwrap_or("");
            tracing::info!(
                "RF-KIT at {}: {} {}: refused ({code}{}{why})",
                self.st.port,
                r.method,
                r.path,
                if why.is_empty() { "" } else { ": " }
            );
            if r.path == "/data" {
                set_fault(&mut self.st, "");
            }
            return;
        }
        if r.method != "GET" {
            return;
        }
        let Some(o) = obj(body) else {
            if r.path == "/data" {
                set_fault(&mut self.st, "");
            }
            return;
        };
        let st = &mut self.st;
        match r.path {
            "/info" => {
                let Some(dev) = o.get("device").and_then(Value::as_str) else { return };
                st.model = if dev.trim().is_empty() { "RF-KIT".into() } else { dev.trim().to_string() };
                let sw = o.get("software_version").and_then(Value::as_object);
                let ver = |k: &str| sw.and_then(|s| s.get(k)).and_then(Value::as_i64).unwrap_or(0);
                st.firmware = match (ver("GUI"), ver("controller")) {
                    (0, 0) => String::new(),
                    (g, c) => format!("GUI {g}, controller {c}"),
                };
                (st.rated_w, st.max_w, st.rev_rated_w, st.rev_max_w) = (1500.0, 1600.0, 150.0, 200.0);
                if !self.detected {
                    self.detected = true;
                    st.link = Link::Up;
                    for p in ["/power", "/data", "/operate-mode", "/antennas", "/tuner", "/operational-interface"] {
                        self.cmds.push_back(Req::get(p));
                    }
                    self.round_at = Some(now);
                }
            }
            "/power" => {
                let m = |k: &str| measure(o.get(k));
                let (Some(t), Some(v), Some(a), Some(f), Some(rf), Some(s)) =
                    (m("temperature"), m("voltage"), m("current"), m("forward"), m("reflected"), m("swr"))
                else {
                    return;
                };
                st.temp_c = if t.1.to_ascii_uppercase().ends_with('F') {
                    ((t.0 - 32.0) * 5.0 / 9.0) as f32
                } else {
                    t.0 as f32
                };
                (st.supply_v, st.drain_a) = (v.0 as f32, a.0 as f32);
                (st.fwd_w, st.rev_w, st.swr) = (f.0.max(0.0) as f32, rf.0.max(0.0) as f32, s.0.max(0.0) as f32);
            }
            "/data" => {
                let (Some(b), Some(f)) = (measure(o.get("band")), measure(o.get("frequency"))) else {
                    set_fault(st, "");
                    return;
                };
                let k = khz(f.0, &f.1);
                st.carrier_khz = k.filter(|&k| k > 0.0).map_or(0, |k| k.round() as u32);
                // (its band from its frequency; else the band as metres)
                let by_freq = k.and_then(|k| band_of(k * 1e3));
                let by_m = if b.1.is_empty() || b.1.eq_ignore_ascii_case("m") {
                    band_by_metres(b.0.round() as i64)
                } else {
                    None
                };
                st.band = by_freq.or(by_m).map_or(0, |i| 1 << i);
                set_fault(st, o.get("status").and_then(Value::as_str).unwrap_or(""));
            }
            "/tuner" => {
                let mode = match o.get("mode") {
                    Some(Value::Bool(false)) => "OFF".to_string(),
                    Some(Value::String(s)) => s.clone(),
                    Some(_) => String::new(),
                    None => return,
                };
                let setup = o.get("setup").and_then(Value::as_str).unwrap_or("");
                self.tuning = mode.starts_with("AUTO_TUNING");
                st.atu = match mode.as_str() {
                    "AUTO" => Atu::Auto,
                    "MANUAL" => Atu::Manual,
                    "BYPASS" => Atu::Bypass,
                    _ => Atu::Fitted,
                };
                self.not_tuned = matches!(mode.as_str(), "AUTO" | "MANUAL") && setup == "NOT TUNED";
            }
            "/operate-mode" => {
                self.op = match o.get("operate_mode").and_then(Value::as_str) {
                    Some("OPERATE") => Some(true),
                    Some("STANDBY") => Some(false),
                    // (a mode it doesn't document: not guessed)
                    _ => self.op,
                };
            }
            "/operational-interface" => {
                if matches!(
                    o.get("operational_interface").and_then(Value::as_str),
                    Some("UNIV" | "CAT" | "UDP" | "TCI")
                ) {
                    self.iface_err = o.get("error").and_then(Value::as_str).unwrap_or("").trim().to_string();
                }
            }
            "/antennas" => {
                let list = o.get("antennas").and_then(Value::as_array).cloned().unwrap_or_default();
                let (mut usable, mut active, mut top) = (vec![], 0u8, 0u8);
                for a in list.iter().filter_map(Value::as_object) {
                    if a.get("type").and_then(Value::as_str) != Some("INTERNAL") {
                        continue;
                    }
                    let Some(n) = a.get("number").and_then(Value::as_u64).filter(|n| (1..=ANTENNAS as u64).contains(n))
                    else {
                        continue;
                    };
                    let n = n as u8;
                    top = top.max(n);
                    match a.get("state").and_then(Value::as_str) {
                        Some("ACTIVE") => {
                            active = n;
                            usable.push(n);
                        }
                        Some("AVAILABLE") => usable.push(n),
                        _ => {}
                    }
                }
                (st.antennas, st.antenna) = (top, active);
                self.usable = usable;
            }
            _ => {}
        }
    }
}

/// `/antennas` as a bare array or `{"antennas": [...]}` (as an RF2K-S sends it): the latter.
fn antennas_doc(body: &[u8]) -> Vec<u8> {
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Array(a)) => serde_json::to_vec(&serde_json::json!({ "antennas": a })).unwrap_or_default(),
        _ => body.to_vec(),
    }
}

impl Driver for Rfkit {
    fn st(&self) -> &Status {
        &self.st
    }

    fn st_mut(&mut self) -> &mut Status {
        &mut self.st
    }

    fn start(&mut self, now: Instant) -> Vec<Vec<u8>> {
        self.hello_at = Some(now);
        self.send(Req::get("/info"), now)
    }

    fn on_bytes(&mut self, data: &[u8], now: Instant) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(data);
        while let Some((head, body, total)) = net::message(&self.buf) {
            self.buf.drain(..total);
            let code = head.split(' ').nth(1).and_then(|c| c.parse::<u16>().ok()).unwrap_or(net::NO_RESPONSE);
            let Some((r, _)) = self.inflight.pop_front() else { continue };
            let body = if r.path == "/antennas" { antennas_doc(&body) } else { body };
            self.answer(&r, code, &body, now);
            self.update_state();
        }
        if self.buf.len() > 2 * net::MAX_BODY {
            self.buf.clear();
        }
        vec![]
    }

    fn tick(&mut self, now: Instant, _tx: super::TxView) -> Vec<Vec<u8>> {
        if let Some((_, t)) = self.inflight.front() {
            if now.duration_since(*t) >= STUCK {
                self.inflight.clear();
                self.buf.clear();
                self.lost();
            }
            return vec![];
        }
        if !self.detected {
            if self.hello_at.is_none_or(|t| now.duration_since(t) >= HELLO_EVERY) {
                self.hello_at = Some(now);
                return self.send(Req::get("/info"), now);
            }
            return vec![];
        }
        if let Some(r) = self.cmds.pop_front() {
            return self.send(r, now);
        }
        if self.polls.is_empty() && self.round_at.is_none_or(|t| now.duration_since(t) >= POLL) {
            self.round_at = Some(now);
            self.polls.extend([Req::get("/power"), Req::get("/data"), Req::get(SLOW[self.slow_i])]);
            self.slow_i = (self.slow_i + 1) % SLOW.len();
        }
        match self.polls.pop_front() {
            Some(r) => self.send(r, now),
            None => vec![],
        }
    }

    fn command(&mut self, c: Command, now: Instant) -> Result<Vec<Vec<u8>>, String> {
        let put = |path: &'static str, body: Value| Req { method: "PUT", path, body: body.to_string() };
        let (r, back): (Req, &[&'static str]) = match c {
            Command::Operate => {
                (put("/operate-mode", serde_json::json!({ "operate_mode": "OPERATE" })), &["/operate-mode"])
            }
            Command::Standby => {
                (put("/operate-mode", serde_json::json!({ "operate_mode": "STANDBY" })), &["/operate-mode"])
            }
            Command::ClearFaults => (
                Req { method: "POST", path: "/error/reset", body: String::new() },
                &["/data", "/operational-interface"],
            ),
            Command::Antenna(n) => {
                let n = if n == 0 {
                    // (the next it lists as usable)
                    let cur = self.st.antenna;
                    self.usable
                        .iter()
                        .copied()
                        .filter(|&a| a > cur)
                        .min()
                        .or_else(|| self.usable.iter().copied().min())
                        .filter(|&a| a != cur)
                        .ok_or("no other antenna it can use")?
                } else {
                    n
                };
                if !(1..=ANTENNAS).contains(&n) {
                    return Err("the RF-KIT's antennas are 1 to 4".into());
                }
                (put("/antennas/active", serde_json::json!({ "type": "INTERNAL", "number": n })), &["/antennas"])
            }
            c => return Err(format!("the RF-KIT can't {} over its link", c.name())),
        };
        self.cmds.extend(back.iter().map(|p| Req::get(p)));
        Ok(self.send(r, now))
    }

    fn band_to(&mut self, _b: usize, _hz: f64, _now: Instant) -> Vec<Vec<u8>> {
        vec![]
    }

    fn identified(&self) -> bool {
        self.detected && !self.st.model.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::super::TxView;
    use super::*;

    fn ok(body: &str) -> Vec<u8> {
        net::response(200, body.as_bytes())
    }

    fn sent(f: &[Vec<u8>]) -> Vec<String> {
        f.iter().map(|b| String::from_utf8_lossy(b).lines().next().unwrap_or("").to_string()).collect()
    }

    const INFO: &str =
        r#"{"device":"RF2K-S","custom_device_name":"M0ABC","software_version":{"GUI":267,"controller":200}}"#;
    const POWER: &str = r#"{"temperature":{"value":31.5,"unit":"°C"},"voltage":{"value":50.1,"unit":"V"},"current":{"value":0.4,"unit":"A"},"forward":{"value":0,"unit":"W","max_value":1500},"reflected":{"value":0,"unit":"W","max_value":200},"swr":{"value":1.0,"unit":"","max_value":3.0}}"#;

    fn up(t0: Instant) -> Rfkit {
        let mut d = Rfkit::new("rf2k:8080", t0);
        assert_eq!(sent(&d.start(t0)), ["GET /info HTTP/1.1"]);
        d.on_bytes(&ok(INFO), t0);
        assert_eq!(
            (d.st.link, d.st.model.as_str(), d.st.firmware.as_str()),
            (Link::Up, "RF2K-S", "GUI 267, controller 200")
        );
        d
    }

    /// Answers each request the driver sends with `answer(path)` until it asks for nothing more.
    fn serve(d: &mut Rfkit, t: Instant, answer: impl Fn(&str) -> Vec<u8>) -> Vec<String> {
        let mut asked = vec![];
        for _ in 0..20 {
            let f = d.tick(t, TxView::default());
            if f.is_empty() {
                break;
            }
            let line = sent(&f).remove(0);
            let path = line.split(' ').nth(1).unwrap_or("").to_string();
            asked.push(line);
            d.on_bytes(&answer(&path), t);
        }
        asked
    }

    #[test]
    fn it_is_found_by_its_info_then_read_whole_then_polled() {
        let t0 = Instant::now();
        let mut d = Rfkit::new("rf2k", t0);
        d.start(t0);
        // a web server that isn't one: not found (but it answered)
        d.on_bytes(&net::response(200, b"<html>router</html>"), t0);
        assert_eq!((d.st.link, d.st.frames), (Link::NoAnswer, 1));
        assert!(d.tick(t0 + Duration::from_millis(500), TxView::default()).is_empty(), "asked again after a while");
        let t1 = t0 + HELLO_EVERY;
        assert_eq!(sent(&d.tick(t1, TxView::default())), ["GET /info HTTP/1.1"]);
        assert!(d.tick(t1, TxView::default()).is_empty(), "one at a time");
        d.on_bytes(&ok(INFO), t1);
        assert!(d.identified());
        let asked = serve(&mut d, t1, |p| {
            ok(match p {
                "/power" => POWER,
                "/data" => r#"{"band":{"value":20,"unit":"m"},"frequency":{"value":14074,"unit":"kHz"},"status":""}"#,
                "/operate-mode" => r#"{"operate_mode":"STANDBY"}"#,
                "/antennas" => {
                    r#"{"antennas":[{"type":"INTERNAL","number":1,"state":"ACTIVE"},{"type":"INTERNAL","number":2,"state":"AVAILABLE"},{"type":"INTERNAL","number":3,"state":"DISABLED"},{"type":"EXTERNAL","state":"AVAILABLE"}]}"#
                }
                "/tuner" => {
                    r#"{"mode":"AUTO","setup":"LC","L":{"value":120,"unit":"nH"},"C":{"value":30,"unit":"pF"}}"#
                }
                _ => r#"{"operational_interface":"CAT","error":""}"#,
            })
        });
        assert_eq!(
            asked,
            [
                "GET /power HTTP/1.1",
                "GET /data HTTP/1.1",
                "GET /operate-mode HTTP/1.1",
                "GET /antennas HTTP/1.1",
                "GET /tuner HTTP/1.1",
                "GET /operational-interface HTTP/1.1"
            ],
            "the whole of it first"
        );
        let st = &d.st;
        assert_eq!(
            (st.state, st.band, st.carrier_khz, st.temp_c, st.supply_v, st.drain_a),
            (State::Standby, 1 << 5, 14074, 31.5, 50.1, 0.4)
        );
        assert_eq!(
            (st.antennas, st.antenna, st.atu, st.fault.as_str(), st.warning.as_str()),
            (3, 1, Atu::Auto, "", "")
        );
        // then each quarter second: power, data and one of the rest in turn
        let t2 = t1 + POLL;
        let asked = serve(&mut d, t2, |p| ok(if p == "/power" { POWER } else { "{}" }));
        assert_eq!(asked, ["GET /power HTTP/1.1", "GET /data HTTP/1.1", "GET /operate-mode HTTP/1.1"]);
        assert!(serve(&mut d, t2 + Duration::from_millis(100), |_| ok("{}")).is_empty(), "not before the next round");
        assert_eq!(serve(&mut d, t2 + POLL, |_| ok("{}"))[2], "GET /antennas HTTP/1.1");
    }

    #[test]
    fn its_documents_are_read_as_the_api_has_them() {
        let t0 = Instant::now();
        let mut d = up(t0);
        fn r(d: &mut Rfkit, path: &'static str, body: &str) {
            let t0 = Instant::now();
            d.inflight.push_back((Req::get(path), t0));
            d.on_bytes(&ok(body), t0);
        }
        r(&mut d, "/operate-mode", r#"{"operate_mode":"OPERATE"}"#);
        r(
            &mut d,
            "/power",
            r#"{"temperature":{"value":95,"unit":"°F"},"voltage":{"value":49.8,"unit":"V"},"current":{"value":28.5,"unit":"A"},"forward":{"value":1200,"unit":"W"},"reflected":{"value":30,"unit":"W"},"swr":{"value":1.4,"unit":""}}"#,
        );
        assert_eq!(
            (d.st.state, d.st.fwd_w, d.st.rev_w, d.st.swr, d.st.temp_c),
            (State::Transmitting, 1200.0, 30.0, 1.4, 35.0)
        );
        // a power document missing a field: not half read
        r(&mut d, "/power", r#"{"forward":{"value":5,"unit":"W"}}"#);
        assert_eq!(d.st.fwd_w, 1200.0);
        // its frequency in Hz; a band in metres where the frequency's unit isn't known
        r(&mut d, "/data", r#"{"band":{"value":40,"unit":"m"},"frequency":{"value":7074000,"unit":"Hz"},"status":""}"#);
        assert_eq!((d.st.band, d.st.carrier_khz), (1 << 3, 7074));
        r(
            &mut d,
            "/data",
            r#"{"band":{"value":15,"unit":"m"},"frequency":{"value":21,"unit":"furlongs"},"status":"High SWR"}"#,
        );
        assert_eq!((d.st.band, d.st.carrier_khz, d.st.fault.as_str()), (1 << 7, 0, "High SWR"));
        // an unreadable status is no status (a stale fault isn't kept)
        r(&mut d, "/data", "not json");
        assert_eq!(d.st.fault, "");
        // its tuner: tuning; in line with nothing stored; off (false, as its document's enum has it)
        r(&mut d, "/tuner", r#"{"mode":"AUTO_TUNING_1","setup":"LC"}"#);
        assert_eq!(d.st.state, State::Tuning);
        r(&mut d, "/tuner", r#"{"mode":"MANUAL","setup":"NOT TUNED"}"#);
        assert_eq!((d.st.state, d.st.atu), (State::Transmitting, Atu::Manual));
        assert!(d.st.warning.contains("no stored tuning"), "{}", d.st.warning);
        r(&mut d, "/tuner", r#"{"mode":false}"#);
        assert_eq!((d.st.atu, d.st.warning.as_str()), (Atu::Fitted, ""));
        // its interface's error, as a warning; one it doesn't document: not taken
        r(&mut d, "/operational-interface", r#"{"operational_interface":"TCI","error":"No TCI connection"}"#);
        assert_eq!(d.st.warning, "No TCI connection");
        r(&mut d, "/operational-interface", r#"{"operational_interface":"SERIAL","error":"x"}"#);
        assert_eq!(d.st.warning, "No TCI connection");
        // an operate mode it doesn't document: not guessed
        r(&mut d, "/operate-mode", r#"{"operate_mode":"SLEEP"}"#);
        assert_eq!(d.st.state, State::Transmitting);
        // antennas as a bare array
        r(
            &mut d,
            "/antennas",
            r#"[{"type":"INTERNAL","number":4,"state":"ACTIVE"},{"type":"INTERNAL","number":9,"state":"AVAILABLE"}]"#,
        );
        assert_eq!((d.st.antennas, d.st.antenna), (4, 4));
    }

    #[test]
    fn commands_are_its_documented_requests_each_read_back() {
        let t0 = Instant::now();
        let mut d = up(t0);
        d.cmds.clear();
        let f = d.command(Command::Operate, t0).unwrap();
        let req = String::from_utf8(f[0].clone()).unwrap();
        assert!(
            req.starts_with("PUT /operate-mode HTTP/1.1\r\n")
                && req.ends_with("Content-Length: 26\r\n\r\n{\"operate_mode\":\"OPERATE\"}"),
            "{req}"
        );
        assert!(req.contains("Content-Type: application/json"));
        let f = d.command(Command::ClearFaults, t0).unwrap();
        assert!(
            String::from_utf8_lossy(&f[0]).starts_with("POST /error/reset HTTP/1.1\r\n")
                && String::from_utf8_lossy(&f[0]).ends_with("Content-Length: 0\r\n\r\n")
        );
        let f = d.command(Command::Antenna(2), t0).unwrap();
        assert!(
            String::from_utf8_lossy(&f[0]).ends_with("{\"number\":2,\"type\":\"INTERNAL\"}")
                || String::from_utf8_lossy(&f[0]).ends_with("{\"type\":\"INTERNAL\",\"number\":2}"),
            "{}",
            String::from_utf8_lossy(&f[0])
        );
        assert!(d.command(Command::Antenna(5), t0).is_err());
        assert!(d.command(Command::PowerOff, t0).is_err());
        assert!(d.command(Command::AtuMode(Atu::Bypass), t0).is_err());
        // the read-backs, in order, once the commands are answered (a refusal is its answer too)
        for code in [200, 200, 409] {
            d.on_bytes(&net::response(code, br#"{"status":"conflict","reason":"antenna disabled"}"#), t0);
        }
        assert!(d.inflight.is_empty());
        let back: Vec<_> = d.cmds.iter().map(|r| r.path).collect();
        assert_eq!(back, ["/operate-mode", "/data", "/operational-interface", "/antennas"]);
        // the next antenna: the next it lists as usable
        d.usable = vec![1, 2, 4];
        d.st.antenna = 2;
        assert!(String::from_utf8_lossy(&d.command(Command::Antenna(0), t0).unwrap()[0]).contains("\"number\":4"));
        d.st.antenna = 4;
        assert!(String::from_utf8_lossy(&d.command(Command::Antenna(0), t0).unwrap()[0]).contains("\"number\":1"));
        d.usable = vec![4];
        assert!(d.command(Command::Antenna(0), t0).is_err());
    }

    #[test]
    fn three_requests_without_a_response_and_it_is_gone() {
        let t0 = Instant::now();
        let mut d = up(t0);
        let gone = net::response(net::NO_RESPONSE, b"connection refused");
        for i in 0..2 {
            d.tick(t0, TxView::default());
            d.on_bytes(&gone, t0);
            assert_eq!(d.st.link, Link::Up, "{i}");
        }
        // (an answer in between starts the count again)
        d.tick(t0, TxView::default());
        d.on_bytes(&ok("{}"), t0);
        for _ in 0..3 {
            d.tick(t0, TxView::default());
            d.on_bytes(&gone, t0);
        }
        assert_eq!((d.st.link, d.st.model.as_str(), d.st.state), (Link::NoAnswer, "", State::Unknown));
        // asked what it is again
        assert_eq!(sent(&d.tick(t0 + HELLO_EVERY, TxView::default())), ["GET /info HTTP/1.1"]);
        // a request stuck past all the port's limits: started again
        let mut d = up(t0);
        d.tick(t0, TxView::default());
        assert!(d.tick(t0 + Duration::from_secs(5), TxView::default()).is_empty());
        d.tick(t0 + STUCK, TxView::default());
        assert_eq!(d.st.link, Link::NoAnswer);
    }
}
