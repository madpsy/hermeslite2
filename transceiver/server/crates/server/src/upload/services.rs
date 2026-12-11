//! The four services, each: a QSO sent, one deleted (those that can), and a test of the settings; and how each
//! service's answer is read, which is what decides whether a QSO is sent, tried again later, given up (that QSO:
//! the service refused it), or the service stopped (its credentials refused: never tried again by itself, so an
//! account isn't locked, nor this address blocked, by a program trying a wrong password over and over).
//!
//! Where each service's API comes from:
//! - QRZ.com's logbook: <https://logbook.qrz.com/api>, a form POST of KEY and ACTION (INSERT with ADIF and
//!   OPTION=REPLACE, DELETE with LOGIDS, STATUS); its answer `RESULT=OK&LOGID=...`, `RESULT=FAIL&REASON=...`,
//!   `RESULT=AUTH`; a QSO it has already: `REASON=Unable to add QSO to database: duplicate`.
//! - Club Log: realtime.php (one QSO), putlogs.php (a file), delete.php, getmatches.php (the test), each with the
//!   account's email, password and callsign and the program's API key; "OK", "Dupe", "Updated QSO"; "Login
//!   rejected", "Upload denied", "Invalid callsign" and HTTP 403 are the account's: stopped at once (Club Log
//!   blocks an address that keeps failing), and no more than one request in `CLUBLOG_GAP`.
//! - eQSL: ImportADIF.cfm (eqsl.cc/qslcard/ImportADIF.txt): a file with the account in its header; "Result: x out
//!   of y records added", "Warning: ... Bad record: Duplicate", "Error: No match on eQSL_User/eQSL_Pswd"; the test
//!   DisplayLastUploadDate.cfm.
//! - LoTW: signed and sent by TQSL, the ARRL's program, run in batch mode (lotw.arrl.org/lotw-help/cmdline): its
//!   exit status says how it went; the test also asks lotwreport.adi with the website login, if given (a refused
//!   login answers a page without ADIF's <EOH>).

use super::Outcome;
use serde_json::{Map, Value, json};
use station::adif::{self, Fields};
use station::upload::{Job, Service};
use std::time::Duration;

const QRZ_URL: &str = "https://logbook.qrz.com/api";
const CLUBLOG: &str = "https://clublog.org";
const EQSL: &str = "https://www.eqsl.cc/qslcard";
const LOTW_REPORT: &str = "https://lotw.arrl.org/lotwuser/lotwreport.adi";

/// Club Log: no closer together than this (it answers 403, and then blocks, a program that's quicker).
pub const CLUBLOG_GAP: Duration = Duration::from_secs(11);

// ---------------------------------------------------------------------------------------------------------------
// HTTP

/// A request's answer: its status and body (what an error status says is read too: the services explain in it).
pub struct Answer {
    pub status: u16,
    pub body: String,
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(secs)))
        .http_status_as_error(false)
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// A failure to reach it, said without the URL (a GET's carries the password).
fn net(who: &str, e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => format!("{who} didn't answer in time"),
        ureq::Error::HostNotFound => format!("{who} not found (no DNS?)"),
        ureq::Error::ConnectionFailed => format!("couldn't connect to {who}"),
        ureq::Error::Io(io) => format!("couldn't reach {who} ({})", io.kind()),
        _ => format!("couldn't reach {who}"),
    }
}

fn read(who: &str, r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Answer, String> {
    let mut r = r.map_err(|e| net(who, e))?;
    let status = r.status().as_u16();
    let body = r.body_mut().with_config().limit(2 << 20).read_to_string().map_err(|_| format!("{who}'s answer couldn't be read"))?;
    Ok(Answer { status, body })
}

fn post_form(who: &str, url: &str, form: &[(&str, &str)]) -> Result<Answer, String> {
    read(who, agent(30).post(url).send_form(form.iter().copied()))
}

fn get(who: &str, url: &str, query: &[(&str, &str)]) -> Result<Answer, String> {
    let mut req = agent(30).get(url);
    for (k, v) in query {
        req = req.query(*k, *v);
    }
    read(who, req.call())
}

/// A form POST with a file (multipart/form-data).
fn post_file(who: &str, url: &str, form: &[(&str, &str)], file_field: &str, file_name: &str, file: &[u8]) -> Result<Answer, String> {
    let mut rnd = [0u8; 12];
    let _ = getrandom::fill(&mut rnd);
    let boundary = format!("----hl2trx{}", rnd.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let mut body = Vec::new();
    for (k, v) in form {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"{file_name}\"\r\nContent-Type: text/plain\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(file);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    read(who, agent(120).post(url).header("Content-Type", format!("multipart/form-data; boundary={boundary}")).send(&body[..]))
}

/// A QSO's fields as they go to a service: not the operator's own notes (NOTES: private), nor this program's or
/// another's (APP_...), nor fields of the operator's own making, nor the upload fields.
pub fn upload_fields(f: &Fields) -> Fields {
    f.iter()
        .filter(|(k, v)| {
            !v.is_empty()
                && !k.starts_with("NOTES")
                && !k.starts_with("APP_")
                && !station::upload::owned(k)
                && adif::KNOWN.contains(&k.as_str())
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// A message with the settings' secrets taken out (a service may say back what it was sent).
pub fn redact(msg: &str, secrets: &[String]) -> String {
    let mut m = msg.to_string();
    for s in secrets.iter().filter(|s| s.len() >= 3) {
        m = m.replace(s.as_str(), "***");
    }
    m
}

/// A service's answer cut to its first lines, its markup taken out: for a message.
fn brief(body: &str) -> String {
    let t = strip_tags(body);
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > 300 { format!("{}…", t.chars().take(300).collect::<String>()) } else { t }
}

/// HTML's text: <br> as line breaks, the rest of the markup (and comments, scripts, styles) dropped.
pub fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tag = &rest[i..];
        let lower = tag.get(..10).unwrap_or(tag).to_ascii_lowercase();
        let (end, skip_to) = if lower.starts_with("<!--") {
            ("-->", None)
        } else if lower.starts_with("<script") {
            (">", Some("</script>"))
        } else if lower.starts_with("<style") {
            (">", Some("</style>"))
        } else {
            (">", None)
        };
        if lower.starts_with("<br") || lower.starts_with("<p") || lower.starts_with("</p") || lower.starts_with("<li") || lower.starts_with("<div") {
            out.push('\n');
        }
        let Some(j) = tag.find(end) else { break };
        rest = &tag[j + end.len()..];
        if let Some(close) = skip_to {
            let l = rest.to_ascii_lowercase();
            rest = match l.find(close) {
                Some(k) => &rest[k + close.len()..],
                None => "",
            };
        }
    }
    out.push_str(rest);
    out.replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------------------------------------------------------
// QRZ.com's logbook

/// QRZ.com's answer, `KEY=value&KEY=value` (a REASON may hold anything but '&').
pub fn qrz_pairs(body: &str) -> Map<String, Value> {
    let mut m = Map::new();
    for part in body.trim().split('&') {
        if let Some((k, v)) = part.split_once('=') {
            let k = k.trim().to_ascii_uppercase();
            if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                m.insert(k, Value::String(v.trim().to_string()));
            }
        }
    }
    m
}

fn qrz_text<'a>(m: &'a Map<String, Value>, k: &str) -> &'a str {
    m.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The account refused (the key wrong, or not one for a logbook): stop.
fn qrz_auth(a: &Answer, m: &Map<String, Value>) -> Option<String> {
    let reason = qrz_text(m, "REASON").to_ascii_lowercase();
    if a.status == 401 || a.status == 403 || qrz_text(m, "RESULT") == "AUTH" || qrz_text(m, "STATUS") == "AUTH" || reason.contains("invalid api key") || reason.contains("api key") && reason.contains("invalid") {
        let r = qrz_text(m, "REASON");
        return Some(format!("QRZ.com refused the API key{}: stopped until it's put right", if r.is_empty() { String::new() } else { format!(" ({r})") }));
    }
    None
}

/// An INSERT's answer.
pub fn qrz_insert_answer(a: &Answer) -> Outcome {
    if a.status >= 500 {
        return Outcome::Retry(format!("QRZ.com answered HTTP {}", a.status));
    }
    let m = qrz_pairs(&a.body);
    if let Some(e) = qrz_auth(a, &m) {
        return Outcome::Hold(e);
    }
    let result = qrz_text(&m, "RESULT");
    let reason = qrz_text(&m, "REASON");
    let lower = reason.to_ascii_lowercase();
    match result {
        "OK" | "REPLACE" => {
            let mut e = Map::new();
            if let Some(id) = m.get("LOGID").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                e.insert("logid".into(), json!(id));
            }
            Outcome::Sent(e)
        }
        _ if lower.contains("duplicate") => Outcome::Sent(Map::new()),
        // (every QSO would be refused the same: the logbook is another call's)
        _ if lower.contains("wrong station_callsign") => Outcome::Hold(format!("QRZ.com: {reason} (this API key's logbook is another callsign's): stopped")),
        "FAIL" | "PARTIAL" => Outcome::Reject(format!("QRZ.com refused it: {}", if reason.is_empty() { "no reason given" } else { reason })),
        _ => Outcome::Retry(format!("QRZ.com's answer wasn't its API's (HTTP {}): {}", a.status, brief(&a.body))),
    }
}

/// A DELETE's answer: gone, or not there (gone already): done.
pub fn qrz_delete_answer(a: &Answer) -> Outcome {
    if a.status >= 500 {
        return Outcome::Retry(format!("QRZ.com answered HTTP {}", a.status));
    }
    let m = qrz_pairs(&a.body);
    if let Some(e) = qrz_auth(a, &m) {
        return Outcome::Hold(e);
    }
    let reason = qrz_text(&m, "REASON");
    match qrz_text(&m, "RESULT") {
        "OK" => Outcome::Sent(Map::new()),
        _ if reason.to_ascii_lowercase().contains("not found") => Outcome::Sent(Map::new()),
        "FAIL" | "PARTIAL" => Outcome::Reject(format!("QRZ.com didn't delete it: {}", if reason.is_empty() { "no reason given" } else { reason })),
        _ => Outcome::Retry(format!("QRZ.com's answer wasn't its API's (HTTP {}): {}", a.status, brief(&a.body))),
    }
}

/// STATUS's answer: what it says of the logbook (its fields at the top level, or in DATA).
pub fn qrz_status_answer(a: &Answer, station_call: &str) -> Result<String, String> {
    let m = qrz_pairs(&a.body);
    if let Some(e) = qrz_auth(a, &m) {
        return Err(e.replace(": stopped until it's put right", ""));
    }
    if qrz_text(&m, "RESULT") != "OK" {
        let r = qrz_text(&m, "REASON");
        return Err(if r.is_empty() { format!("QRZ.com's answer wasn't its API's (HTTP {}): {}", a.status, brief(&a.body)) } else { format!("QRZ.com: {r}") });
    }
    let mut info = m.clone();
    if let Some(d) = m.get("DATA").and_then(Value::as_str) {
        for (k, v) in qrz_pairs(&percent_decode(d)) {
            info.insert(k, v);
        }
    }
    let call = qrz_text(&info, "CALLSIGN").to_string();
    let mut msg = String::from("QRZ.com took the API key");
    let book = qrz_text(&info, "BOOK_NAME");
    if !book.is_empty() {
        msg.push_str(&format!(": logbook \"{book}\""));
    }
    if !call.is_empty() {
        msg.push_str(&format!(" for {call}"));
    }
    let count = qrz_text(&info, "COUNT");
    if !count.is_empty() {
        msg.push_str(&format!(", {count} QSOs in it"));
    }
    if !call.is_empty() && !station_call.is_empty() && !call.eq_ignore_ascii_case(station_call) {
        msg.push_str(&format!(". Note: this logbook's station call is {station_call}: QRZ.com refuses QSOs of another call"));
    }
    Ok(msg)
}

pub fn qrz_send(s: &Service, job: &Job, f: &Fields) -> Outcome {
    let key = s.text("api_key");
    if key.is_empty() {
        return Outcome::Hold("no QRZ.com API key".into());
    }
    let sent = job.sent.as_object();
    let logid = sent.and_then(|e| e.get("logid")).and_then(Value::as_str).unwrap_or("").to_string();
    let was = sent.and_then(|e| e.get("key")).and_then(Value::as_str).unwrap_or("");
    let mut replace = sent.is_some();
    // (the call, time, band or mode changed since it went: another QSO to QRZ.com; its old one deleted first)
    if replace && !was.is_empty() && was != station::upload::key(f) {
        if logid.is_empty() {
            return Outcome::Reject("its call, time, band or mode changed since QRZ.com had it, and QRZ.com gave no log ID to delete the old one by: put it right on QRZ.com".into());
        }
        match post_form("QRZ.com", QRZ_URL, &[("KEY", &key), ("ACTION", "DELETE"), ("LOGIDS", &logid)]) {
            Ok(a) => match qrz_delete_answer(&a) {
                Outcome::Sent(_) => replace = false,
                other => return other,
            },
            Err(e) => return Outcome::Retry(e),
        }
    }
    let rec = adif::write_record(&upload_fields(f));
    let mut form = vec![("KEY", key.as_str()), ("ACTION", "INSERT"), ("ADIF", rec.as_str())];
    if replace {
        form.push(("OPTION", "REPLACE"));
    }
    match post_form("QRZ.com", QRZ_URL, &form) {
        Ok(a) => qrz_insert_answer(&a),
        Err(e) => Outcome::Retry(e),
    }
}

pub fn qrz_delete(s: &Service, job: &Job) -> Outcome {
    let logid = job.data.pointer("/sent/logid").and_then(Value::as_str).unwrap_or("");
    if logid.is_empty() {
        return Outcome::Reject("QRZ.com gave no log ID when it took this QSO (it had it already): delete it on QRZ.com".into());
    }
    match post_form("QRZ.com", QRZ_URL, &[("KEY", &s.text("api_key")), ("ACTION", "DELETE"), ("LOGIDS", logid)]) {
        Ok(a) => qrz_delete_answer(&a),
        Err(e) => Outcome::Retry(e),
    }
}

pub fn qrz_test(s: &Service, station_call: &str) -> Result<String, String> {
    let key = s.text("api_key");
    if key.is_empty() {
        return Err("no API key: QRZ.com's logbook settings give one per logbook".into());
    }
    let a = post_form("QRZ.com", QRZ_URL, &[("KEY", &key), ("ACTION", "STATUS")])?;
    qrz_status_answer(&a, station_call)
}

// ---------------------------------------------------------------------------------------------------------------
// Club Log

fn has_word(body: &str, w: &str) -> bool {
    body.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x == w)
}

/// The account's refusals: stop at once (Club Log blocks an address that keeps trying).
fn clublog_refused(a: &Answer) -> Option<String> {
    let b = a.body.trim();
    let lower = b.to_ascii_lowercase();
    if lower.starts_with("login rejected") || lower.contains("login rejected") {
        return Some("Club Log rejected the email or password (an application password, if the account has them): stopped until it's put right".into());
    }
    if lower.starts_with("upload denied") || lower.contains("invalid callsign") {
        return Some(format!("Club Log: {} (is the callsign one of this account's?): stopped", brief(b)));
    }
    if lower.contains("api key") || lower.contains("invalid api") {
        return Some(format!("Club Log refused the API key: {}: stopped", brief(b)));
    }
    if a.status == 403 {
        return Some("Club Log refused access (HTTP 403): stopped, so it doesn't block this address. Wait a while before trying again".into());
    }
    None
}

pub fn clublog_answer(a: &Answer) -> Outcome {
    if let Some(e) = clublog_refused(a) {
        return Outcome::Hold(e);
    }
    let b = a.body.trim();
    if a.status == 200 && (has_word(b, "OK") || has_word(b, "Dupe") || b.contains("Updated QSO")) {
        return Outcome::Sent(Map::new());
    }
    if b.to_ascii_lowercase().contains("too many uploads already queued") || a.status >= 500 || a.status == 429 {
        return Outcome::Retry(format!("Club Log is busy (HTTP {}): {}", a.status, brief(b)));
    }
    Outcome::Reject(format!("Club Log refused it (HTTP {}): {}", a.status, brief(b)))
}

/// A file's (putlogs.php) answer: taken (it's processed later, at Club Log's pace).
pub fn clublog_file_answer(a: &Answer) -> Outcome {
    if let Some(e) = clublog_refused(a) {
        return Outcome::Hold(e);
    }
    let lower = a.body.to_ascii_lowercase();
    if lower.contains("too many uploads already queued") || a.status >= 500 {
        return Outcome::Retry(format!("Club Log is busy (HTTP {}): {}", a.status, brief(&a.body)));
    }
    if a.status == 200 || lower.contains("accepted") || lower.contains("no qsos to upload") || lower.contains("checksum duplicate") {
        return Outcome::Sent(Map::new());
    }
    Outcome::Reject(format!("Club Log refused the file (HTTP {}): {}", a.status, brief(&a.body)))
}

pub fn clublog_test_answer(a: &Answer, call: &str) -> Result<String, String> {
    if let Some(e) = clublog_refused(a) {
        return Err(e.replace(": stopped until it's put right", "").replace(": stopped", ""));
    }
    if a.status == 200 {
        return Ok(format!("Club Log took the login, the API key and the callsign {call}"));
    }
    Err(format!("Club Log answered HTTP {}: {}", a.status, brief(&a.body)))
}

/// The callsign a QSO goes to Club Log under: the settings', else the QSO's station.
fn clublog_call(s: &Service, f: &Fields) -> String {
    let c = s.callsign();
    if !c.is_empty() { c } else { f.get("STATION_CALLSIGN").cloned().unwrap_or_default() }
}

fn clublog_creds(s: &Service) -> Result<(String, String, String), String> {
    let (e, p, k) = (s.text("email"), s.text("password"), s.text("app_key"));
    if e.is_empty() || p.is_empty() {
        return Err("no Club Log email or password".into());
    }
    if k.is_empty() {
        return Err("no Club Log API key (Club Log gives one to each program: ask its helpdesk for one)".into());
    }
    Ok((e, p, k))
}

/// Club Log's band id for a delete: a band's metres ("20m": 20). None for bands it isn't named so for.
pub fn clublog_band_id(band: &str) -> Option<String> {
    let b = band.trim().to_ascii_lowercase();
    let m = b.strip_suffix('m')?;
    (!m.is_empty() && m.chars().all(|c| c.is_ascii_digit())).then(|| m.to_string())
}

/// "YYYYMMDD" and "HHMM[SS]" as Club Log's "YYYY-MM-DD HH:MM:SS".
pub fn clublog_datetime(date: &str, time: &str) -> Option<String> {
    let (d, t) = (date.trim(), time.trim());
    if d.len() != 8 || !(t.len() == 4 || t.len() == 6) || !d.chars().chain(t.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let s = if t.len() == 6 { &t[4..6] } else { "00" };
    Some(format!("{}-{}-{} {}:{}:{s}", &d[..4], &d[4..6], &d[6..8], &t[..2], &t[2..4]))
}

fn clublog_delete_one(s: &Service, call: &str, dx: &str, date: &str, time: &str, band: &str) -> Outcome {
    let (e, p, k) = match clublog_creds(s) {
        Ok(c) => c,
        Err(m) => return Outcome::Hold(m),
    };
    let Some(bandid) = clublog_band_id(band) else {
        return Outcome::Reject(format!("Club Log can't be told to delete a {band} QSO from here: delete it on clublog.org"));
    };
    let Some(dt) = clublog_datetime(date, time) else { return Outcome::Reject("its date or time isn't readable to tell Club Log".into()) };
    match post_form("Club Log", &format!("{CLUBLOG}/delete.php"), &[("email", &e), ("password", &p), ("callsign", call), ("dxcall", dx), ("datetime", &dt), ("bandid", &bandid), ("api", &k)]) {
        Ok(a) => {
            if let Some(m) = clublog_refused(&a) {
                Outcome::Hold(m)
            } else if a.status >= 500 {
                Outcome::Retry(format!("Club Log answered HTTP {}", a.status))
            } else if a.status == 200 {
                Outcome::Sent(Map::new())
            } else {
                Outcome::Reject(format!("Club Log didn't delete it (HTTP {}): {}", a.status, brief(&a.body)))
            }
        }
        Err(m) => Outcome::Retry(m),
    }
}

pub fn clublog_send(s: &Service, job: &Job, f: &Fields) -> Outcome {
    let (e, p, k) = match clublog_creds(s) {
        Ok(c) => c,
        Err(m) => return Outcome::Hold(m),
    };
    let call = clublog_call(s, f);
    if call.is_empty() {
        return Outcome::Reject("no callsign to send it to Club Log under: give the logbook a station call, or Club Log's settings one".into());
    }
    // (sent before as another call, time or band: Club Log's old one deleted first, as it was sent)
    if let Some(was) = job.sent.as_object() {
        let g = |k: &str| was.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        if !g("key").is_empty() && g("key") != station::upload::key(f) && !g("call").is_empty() {
            let was_call = if g("station_call").is_empty() { call.clone() } else { g("station_call") };
            match clublog_delete_one(s, &was_call, &g("call"), &g("qso_date"), &g("time_on"), &g("band")) {
                Outcome::Sent(_) | Outcome::Reject(_) => {}
                other => return other,
            }
            std::thread::sleep(CLUBLOG_GAP);
        }
    }
    let sent = upload_fields(f);
    let rec = adif::write_record(&sent);
    match post_form("Club Log", &format!("{CLUBLOG}/realtime.php"), &[("email", &e), ("password", &p), ("callsign", &call), ("adif", &rec), ("api", &k)]) {
        Ok(a) => with_sent_as(clublog_answer(&a), &sent, &call),
        Err(m) => Outcome::Retry(m),
    }
}

/// What a QSO was sent to Club Log as, kept to delete it by later.
fn with_sent_as(o: Outcome, f: &Fields, call: &str) -> Outcome {
    match o {
        Outcome::Sent(mut e) => {
            for (k, n) in [("CALL", "call"), ("QSO_DATE", "qso_date"), ("TIME_ON", "time_on"), ("BAND", "band")] {
                e.insert(n.into(), json!(f.get(k).cloned().unwrap_or_default()));
            }
            e.insert("station_call".into(), json!(call));
            Outcome::Sent(e)
        }
        other => other,
    }
}

/// Many QSOs at once (a backlog): as a file, which Club Log takes to process at its own pace. All of one callsign.
pub fn clublog_send_file(s: &Service, call: &str, records: &[Fields]) -> Outcome {
    let (e, p, k) = match clublog_creds(s) {
        Ok(c) => c,
        Err(m) => return Outcome::Hold(m),
    };
    let recs: Vec<Fields> = records.iter().map(upload_fields).collect();
    let file = adif::write_adi(&recs, station::now_ms(), env!("CARGO_PKG_VERSION"));
    match post_file("Club Log", &format!("{CLUBLOG}/putlogs.php"), &[("email", &e), ("password", &p), ("callsign", call), ("api", &k)], "file", "hl2trx.adi", file.as_bytes()) {
        Ok(a) => clublog_file_answer(&a),
        Err(m) => Outcome::Retry(m),
    }
}

pub fn clublog_delete(s: &Service, job: &Job) -> Outcome {
    let d = &job.data;
    let g = |p: &str, alt: &str| d.pointer(p).and_then(Value::as_str).filter(|v| !v.is_empty()).or_else(|| d.get(alt).and_then(Value::as_str)).unwrap_or("").to_string();
    let call = {
        let c = g("/sent/station_call", "station_call");
        if c.is_empty() { s.callsign() } else { c }
    };
    clublog_delete_one(s, &call, &g("/sent/call", "call"), &g("/sent/qso_date", "qso_date"), &g("/sent/time_on", "time_on"), &g("/sent/band", "band"))
}

pub fn clublog_test(s: &Service, station_call: &str) -> Result<String, String> {
    let (e, p, k) = clublog_creds(s)?;
    let call = {
        let c = s.callsign();
        if c.is_empty() { station_call.to_string() } else { c }
    };
    if call.is_empty() {
        return Err("no callsign: the account needs the callsign it's for".into());
    }
    let (d, _) = adif::date_time(station::now_ms());
    let a = get(
        "Club Log",
        &format!("{CLUBLOG}/getmatches.php"),
        &[("api", &k), ("email", &e), ("password", &p), ("callsign", &call), ("startyear", &d[..4]), ("startmonth", &d[4..6]), ("startday", &d[6..8])],
    )?;
    clublog_test_answer(&a, &call)
}

// ---------------------------------------------------------------------------------------------------------------
// eQSL

pub fn eqsl_answer(a: &Answer) -> Outcome {
    if a.status >= 500 {
        return Outcome::Retry(format!("eQSL answered HTTP {} (down for maintenance?)", a.status));
    }
    let text = strip_tags(&a.body);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let find = |p: &str| lines.iter().find(|l| l.to_ascii_lowercase().starts_with(p)).map(|l| l.to_string());
    if let Some(e) = find("error:") {
        let lower = e.to_ascii_lowercase();
        if lower.contains("eqsl_user") || lower.contains("eqsl_pswd") || lower.contains("multiple accounts match") {
            return Outcome::Hold(format!("eQSL refused the account: {e}: stopped until it's put right"));
        }
        return Outcome::Retry(format!("eQSL: {e}"));
    }
    if lines.iter().any(|l| l.to_ascii_lowercase().contains("bad record: duplicate")) {
        return Outcome::Sent(Map::new());
    }
    if let Some(r) = find("result:") {
        // "Result: x out of y records added"
        let nums: Vec<u64> = r.split_whitespace().filter_map(|w| w.parse().ok()).collect();
        if let [x, y, ..] = nums[..]
            && x == y
            && y > 0
        {
            return Outcome::Sent(Map::new());
        }
    }
    if let Some(w) = find("warning:") {
        return Outcome::Reject(format!("eQSL refused it: {w}"));
    }
    if a.status != 200 {
        return Outcome::Retry(format!("eQSL answered HTTP {}", a.status));
    }
    Outcome::Retry(format!("eQSL's answer wasn't understood: {}", brief(&a.body)))
}

fn adif_header_field(name: &str, v: &str) -> String {
    format!("<{name}:{}>{v} ", v.len())
}

pub fn eqsl_send(s: &Service, f: &Fields) -> Outcome {
    let (user, pass) = (s.text("user"), s.text("password"));
    if user.is_empty() || pass.is_empty() {
        return Outcome::Hold("no eQSL user or password".into());
    }
    let mut rec = upload_fields(f);
    let nick = s.text("qth_nickname");
    if !nick.is_empty() {
        rec.insert("APP_EQSL_QTH_NICKNAME".into(), nick);
    }
    let file = format!(
        "hl2trx upload\n{}{}{}{}<EOH>\n{}\n",
        adif_header_field("ADIF_VER", adif::ADIF_VER),
        adif_header_field("PROGRAMID", "hl2trx"),
        adif_header_field("EQSL_USER", &user),
        adif_header_field("EQSL_PSWD", &pass),
        adif::write_record(&rec)
    );
    match post_file("eQSL", &format!("{EQSL}/ImportADIF.cfm"), &[], "Filename", "hl2trx.adi", file.as_bytes()) {
        Ok(a) => eqsl_answer(&a),
        Err(m) => Outcome::Retry(m),
    }
}

pub fn eqsl_test(s: &Service) -> Result<String, String> {
    let (user, pass) = (s.text("user"), s.text("password"));
    if user.is_empty() || pass.is_empty() {
        return Err("no user or password".into());
    }
    let nick = s.text("qth_nickname");
    let mut q = vec![("UserName", user.as_str()), ("Password", pass.as_str())];
    if !nick.is_empty() {
        q.push(("QTHNickname", nick.as_str()));
    }
    let a = get("eQSL", &format!("{EQSL}/DisplayLastUploadDate.cfm"), &q)?;
    let t = brief(&a.body);
    if a.status != 200 {
        return Err(format!("eQSL answered HTTP {}: {t}", a.status));
    }
    if t.to_ascii_lowercase().contains("error") {
        return Err(format!("eQSL: {t}"));
    }
    Ok(format!("eQSL took the login: {t}"))
}

// ---------------------------------------------------------------------------------------------------------------
// LoTW (TQSL)

/// Where TQSL is: the settings' path, else where its installers put it, else on the PATH.
pub fn tqsl_path(s: &Service) -> Option<std::path::PathBuf> {
    let given = s.text("tqsl");
    if !given.is_empty() {
        let p = std::path::PathBuf::from(&given);
        // (a macOS app bundle given: the program inside it)
        let inner = p.join("Contents/MacOS/tqsl");
        return if inner.is_file() { Some(inner) } else { p.is_file().then_some(p) };
    }
    let mut c: Vec<std::path::PathBuf> = [
        "/Applications/TrustedQSL/tqsl.app/Contents/MacOS/tqsl",
        "/Applications/tqsl.app/Contents/MacOS/tqsl",
        "/usr/bin/tqsl",
        "/usr/local/bin/tqsl",
        "/opt/homebrew/bin/tqsl",
        "C:\\Program Files (x86)\\TrustedQSL\\tqsl.exe",
        "C:\\Program Files\\TrustedQSL\\tqsl.exe",
    ]
    .iter()
    .map(std::path::PathBuf::from)
    .collect();
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            c.push(d.join(if cfg!(windows) { "tqsl.exe" } else { "tqsl" }));
        }
    }
    c.into_iter().find(|p| p.is_file())
}

/// TQSL's station locations (their names), from its station_data file where it keeps them: None if it can't be read.
pub fn tqsl_locations() -> Option<Vec<String>> {
    let home = dirs::home_dir()?;
    let mut files = vec![home.join("Library/Application Support/TrustedQSL/station_data"), home.join(".tqsl/station_data")];
    if let Some(a) = std::env::var_os("APPDATA") {
        files.push(std::path::PathBuf::from(a).join("TrustedQSL/station_data"));
    }
    let text = files.iter().find_map(|f| std::fs::read_to_string(f).ok())?;
    Some(station_names(&text))
}

/// The names in a station_data file: `<StationData name="...">`.
pub fn station_names(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<StationData") {
        rest = &rest[i + 12..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        if let Some(n) = tag.find("name=\"") {
            let v = &tag[n + 6..];
            if let Some(q) = v.find('"') {
                out.push(v[..q].replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&apos;", "'").replace("&amp;", "&"));
            }
        }
    }
    out
}

/// TQSL's status, by its exit code (or the "Final Status: ... (N)" it ends with), as an outcome for the batch.
pub fn tqsl_outcome(code: Option<i32>, stderr: &str) -> Outcome {
    let tail: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let said = tail.iter().rev().take(3).rev().cloned().collect::<Vec<_>>().join(" / ");
    let final_code = tail.iter().rev().find_map(|l| {
        let i = l.find("Final Status:")?;
        let s = &l[i..];
        let open = s.rfind('(')?;
        s[open + 1..].trim_end_matches(')').trim().parse::<i32>().ok()
    });
    let code = final_code.or(code);
    let why = |m: &str| if said.is_empty() { m.to_string() } else { format!("{m}: {said}") };
    match code {
        Some(0) => Outcome::Sent(Map::new()),
        Some(9) => {
            let mut e = Map::new();
            e.insert("note".into(), json!(why("TQSL signed some and skipped others as duplicates or outside the certificate's dates")));
            Outcome::Sent(e)
        }
        Some(8) => Outcome::Reject(why("TQSL signed none: already signed on this computer (a duplicate), or outside the certificate's or the location's dates")),
        Some(2) => Outcome::Reject(why("LoTW rejected it")),
        Some(3) | Some(11) => Outcome::Retry(why("couldn't reach LoTW")),
        Some(6) | Some(7) => Outcome::Retry(why("TQSL couldn't read or write its file")),
        Some(1) => Outcome::Hold(why("TQSL was cancelled (it wanted something answered in a window?): stopped")),
        Some(4) | Some(5) => Outcome::Hold(why("TQSL failed (the station location, the certificate or its password?): stopped until it's put right")),
        Some(10) => Outcome::Hold(why("TQSL didn't understand how it was run: stopped")),
        Some(n) => Outcome::Hold(why(&format!("TQSL ended with status {n}: stopped"))),
        None => Outcome::Hold(why("TQSL was stopped: stopped")),
    }
}

/// TQSL run, its output read; given up (killed) after `secs`. Its exit code and what it wrote to stderr.
fn run_tqsl(exe: &std::path::Path, args: &[&str], secs: u64) -> Result<(Option<i32>, String, String), String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("couldn't start TQSL ({}): {e}", exe.display()))?;
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let o = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = out.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        s
    });
    let e = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = err.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        s
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if start.elapsed() > Duration::from_secs(secs) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(format!("TQSL: {e}")),
        }
    };
    let (so, se) = (o.join().unwrap_or_default(), e.join().unwrap_or_default());
    match status {
        Some(st) => Ok((st.code(), so, se)),
        None => Err(format!("TQSL didn't finish in {secs} s (waiting for a password, or for a window it can't show?)")),
    }
}

/// QSOs signed with the station location's certificate and sent to LoTW, all in one run of TQSL.
pub fn lotw_send(s: &Service, records: &[Fields]) -> Outcome {
    let location = s.text("location");
    if location.is_empty() {
        return Outcome::Hold("no TQSL station location".into());
    }
    let Some(exe) = tqsl_path(s) else { return Outcome::Hold("TQSL not found: install TrustedQSL, or give its path".into()) };
    let recs: Vec<Fields> = records.iter().map(upload_fields).collect();
    let file = adif::write_adi(&recs, station::now_ms(), env!("CARGO_PKG_VERSION"));
    let mut rnd = [0u8; 8];
    let _ = getrandom::fill(&mut rnd);
    let dir = std::env::temp_dir().join(format!("hl2trx-lotw-{}", rnd.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return Outcome::Retry(format!("couldn't make a file for TQSL: {e}"));
    }
    let path = dir.join("hl2trx.adi");
    let r = (|| {
        std::fs::write(&path, file).map_err(|e| format!("couldn't write the file for TQSL: {e}"))?;
        let p = path.to_string_lossy().to_string();
        let pw = s.text("cert_password");
        let mut args = vec!["-x", "-d", "-u", "-a", "compliant", "-l", location.as_str()];
        if !pw.is_empty() {
            args.extend(["-p", pw.as_str()]);
        }
        args.push(&p);
        run_tqsl(&exe, &args, 300)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    match r {
        Ok((code, _, stderr)) => tqsl_outcome(code, &stderr),
        Err(e) if e.contains("didn't finish") => Outcome::Hold(format!("{e}: stopped")),
        Err(e) => Outcome::Hold(e),
    }
}

/// Whether a LoTW report answer is one (ADIF's end of header in it): a refused login answers a page instead.
pub fn lotw_report_ok(body: &str) -> bool {
    body.to_ascii_uppercase().contains("<EOH>")
}

pub fn lotw_test(s: &Service) -> Result<String, String> {
    let mut msg = Vec::new();
    let exe = tqsl_path(s).ok_or("TQSL not found: install TrustedQSL (the ARRL's program for LoTW), or give the path to it")?;
    let (code, out, err) = run_tqsl(&exe, &["-v"], 30).map_err(|e| format!("TQSL at {} didn't run: {e}", exe.display()))?;
    let ver = format!("{out} {err}").split_whitespace().collect::<Vec<_>>().join(" ");
    if code != Some(0) && ver.is_empty() {
        return Err(format!("TQSL at {} didn't run (status {code:?})", exe.display()));
    }
    msg.push(format!("{} at {}", if ver.is_empty() { "TQSL".to_string() } else { ver }, exe.display()));
    let location = s.text("location");
    if location.is_empty() {
        return Err(format!("{}; but no station location chosen", msg.join("; ")));
    }
    match tqsl_locations() {
        Some(names) if names.iter().any(|n| n == &location) => msg.push(format!("station location \"{location}\" is TQSL's")),
        Some(names) => {
            return Err(format!(
                "TQSL has no station location \"{location}\" (it has: {})",
                if names.is_empty() { "none".to_string() } else { names.join(", ") }
            ));
        }
        None => msg.push("TQSL's station locations couldn't be read here to check the one chosen".into()),
    }
    let (user, pass) = (s.text("web_user"), s.text("web_password"));
    if !user.is_empty() && !pass.is_empty() {
        let (d, _) = adif::date_time(station::now_ms());
        let since = format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..8]);
        let a = get("LoTW", LOTW_REPORT, &[("login", &user), ("password", &pass), ("qso_query", "1"), ("qso_qsl", "yes"), ("qso_qslsince", &since)])?;
        if !lotw_report_ok(&a.body) {
            return Err(format!("{}; but LoTW refused the website login: {}", msg.join("; "), brief(&a.body)));
        }
        msg.push("LoTW took the website login".into());
    }
    Ok(msg.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(status: u16, body: &str) -> Answer {
        Answer { status, body: body.into() }
    }

    fn kind(o: &Outcome) -> &'static str {
        match o {
            Outcome::Sent(_) => "sent",
            Outcome::Retry(_) => "retry",
            Outcome::Reject(_) => "reject",
            Outcome::Hold(_) => "hold",
        }
    }

    #[test]
    fn qrz_answers() {
        let o = qrz_insert_answer(&a(200, "RESULT=OK&LOGID=130877825&COUNT=1"));
        assert!(matches!(&o, Outcome::Sent(e) if e.get("logid") == Some(&json!("130877825"))));
        assert_eq!(kind(&qrz_insert_answer(&a(200, "RESULT=REPLACE&LOGID=1&COUNT=1"))), "sent");
        assert_eq!(kind(&qrz_insert_answer(&a(200, "STATUS=FAIL&RESULT=FAIL&REASON=Unable to add QSO to database: duplicate&EXTENDED="))), "sent");
        assert_eq!(kind(&qrz_insert_answer(&a(200, "STATUS=AUTH"))), "hold");
        assert_eq!(kind(&qrz_insert_answer(&a(200, "RESULT=AUTH&REASON=invalid api key"))), "hold");
        assert_eq!(kind(&qrz_insert_answer(&a(200, "RESULT=FAIL&REASON=wrong station_callsign"))), "hold");
        assert_eq!(kind(&qrz_insert_answer(&a(200, "RESULT=FAIL&REASON=add_qso: outside date range"))), "reject");
        assert_eq!(kind(&qrz_insert_answer(&a(503, ""))), "retry");
        assert_eq!(kind(&qrz_insert_answer(&a(200, "<html>maintenance</html>"))), "retry");
        assert_eq!(kind(&qrz_delete_answer(&a(200, "RESULT=OK&COUNT=1"))), "sent");
        assert_eq!(kind(&qrz_delete_answer(&a(200, "RESULT=FAIL&REASON=logid not found"))), "sent");
        let m = qrz_status_answer(&a(200, "RESULT=OK&DATA=CALLSIGN%3DM9PSY%26BOOK_NAME%3DMain%26COUNT%3D42"), "GM9PSY").unwrap();
        assert!(m.contains("\"Main\"") && m.contains("M9PSY") && m.contains("42 QSOs") && m.contains("GM9PSY"), "{m}");
        assert!(qrz_status_answer(&a(200, "RESULT=AUTH"), "").is_err());
    }

    #[test]
    fn clublog_answers() {
        assert_eq!(kind(&clublog_answer(&a(200, "OK"))), "sent");
        assert_eq!(kind(&clublog_answer(&a(200, "Dupe"))), "sent");
        assert_eq!(kind(&clublog_answer(&a(200, "Updated QSO"))), "sent");
        assert_eq!(kind(&clublog_answer(&a(403, "Login rejected"))), "hold");
        assert_eq!(kind(&clublog_answer(&a(403, "<html>forbidden</html>"))), "hold");
        assert_eq!(kind(&clublog_answer(&a(200, "Upload denied: callsign not in account"))), "hold");
        assert_eq!(kind(&clublog_answer(&a(400, "Rejected: no band"))), "reject");
        assert_eq!(kind(&clublog_answer(&a(500, ""))), "retry");
        assert_eq!(kind(&clublog_file_answer(&a(200, "accepted"))), "sent");
        assert_eq!(kind(&clublog_file_answer(&a(200, "too many uploads already queued"))), "retry");
        assert!(clublog_test_answer(&a(200, "Login rejected"), "M9PSY").is_err());
        assert!(clublog_test_answer(&a(200, "[]"), "M9PSY").is_ok());
        assert_eq!(clublog_band_id("20m").as_deref(), Some("20"));
        assert_eq!(clublog_band_id("160M").as_deref(), Some("160"));
        assert_eq!(clublog_band_id("70cm"), None);
        assert_eq!(clublog_datetime("20261211", "1203").as_deref(), Some("2026-12-11 12:03:00"));
        assert_eq!(clublog_datetime("20261211", "120345").as_deref(), Some("2026-12-11 12:03:45"));
        assert_eq!(clublog_datetime("2026121", "1203"), None);
    }

    #[test]
    fn eqsl_answers() {
        let page = |s: &str| format!("<HTML><BODY><!-- Reply form eQSL.cc ADIF Real-time Interface -->{s}</BODY></HTML>");
        assert_eq!(kind(&eqsl_answer(&a(200, &page("Information: Received 300 bytes<BR>Result: 1 out of 1 records added<BR>")))), "sent");
        assert_eq!(kind(&eqsl_answer(&a(200, &page("Warning: Y=2026 M=12 D=11 Bad record: Duplicate<BR>Result: 0 out of 1 records added<BR>")))), "sent");
        assert_eq!(kind(&eqsl_answer(&a(200, &page("Error: No match on eQSL_User/eQSL_Pswd<BR>")))), "hold");
        assert_eq!(kind(&eqsl_answer(&a(200, &page("Error: The system is down until 0300 UTC<BR>")))), "retry");
        assert_eq!(kind(&eqsl_answer(&a(200, &page("Warning: Y=2026 M=12 D=11 Bad Callsign: X<BR>Result: 0 out of 1 records added<BR>")))), "reject");
        assert_eq!(kind(&eqsl_answer(&a(503, ""))), "retry");
        assert_eq!(kind(&eqsl_answer(&a(200, "<html>who knows</html>"))), "retry");
    }

    #[test]
    fn tqsl_statuses_and_locations() {
        assert_eq!(kind(&tqsl_outcome(Some(0), "")), "sent");
        assert_eq!(kind(&tqsl_outcome(Some(9), "")), "sent");
        assert_eq!(kind(&tqsl_outcome(Some(8), "")), "reject");
        assert_eq!(kind(&tqsl_outcome(Some(11), "")), "retry");
        assert_eq!(kind(&tqsl_outcome(Some(4), "Station location not found")), "hold");
        assert_eq!(kind(&tqsl_outcome(None, "")), "hold");
        // the final status line decides over the exit code
        assert_eq!(kind(&tqsl_outcome(Some(1), "12:00:00 PM Final Status: Success (0)")), "sent");
        let xml = r#"<StationDataFile><StationData name="Home &amp; away"><CALL>M9PSY</CALL></StationData><StationData name="CQWW Portable"></StationData></StationDataFile>"#;
        assert_eq!(station_names(xml), ["Home & away", "CQWW Portable"]);
        assert!(lotw_report_ok("ARRL Logbook of the World Status Report\n<eoh>\n"));
        assert!(!lotw_report_ok("<html>Username/password incorrect</html>"));
    }

    #[test]
    fn what_goes_up_and_secrets_out_of_messages() {
        let f: Fields = [("CALL", "G4ABC"), ("NOTES", "owes me a beer"), ("APP_HL2TRX_X", "1"), ("QRZCOM_QSO_UPLOAD_STATUS", "Y"), ("MY_OWN_THING", "x"), ("NAME", "Bob")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let u = upload_fields(&f);
        assert_eq!(u.keys().map(String::as_str).collect::<Vec<_>>(), ["CALL", "NAME"]);
        assert_eq!(redact("bad password hunter2 for x", &["hunter2".into(), "".into()]), "bad password *** for x");
        assert_eq!(strip_tags("<p>a<br>b</p><script>x</script>c &amp; d"), "\na\nb\nc & d");
        assert_eq!(percent_decode("A%3DB%26C+D"), "A=B&C D");
    }
}
