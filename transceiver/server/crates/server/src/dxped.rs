//! Announced DX operations: which DXpeditions are on the air now and which are coming, on what bands and in what
//! modes, from NG3K's ADXO feed (https://www.ng3k.com/adxo.xml, Bill Feidt's announcement list, RSS 2.0). Fetched
//! here (ng3k.com sends no CORS header: a page can't read it) two minutes after start and every six hours, held in
//! memory only; a failed fetch keeps what was loaded. Where each operation is, how far and on what beam, and whether
//! this station can work its bands, the page works out (its country table, the station's locator, its transverters).
//!
//! `GET /api/dxpeditions` (?active=1 on the air now, ?days=N starting within N days and not over, ?limit=N): the
//! list, soonest first, and the fetch's own state (so an empty list and one nobody could fetch aren't the same).
//!
//! Each `<item>`'s description is six positional lines, the first five ending " --":
//!
//! ```text
//! Aug 25-Oct 10, 2026 --            the announced run
//! Namibia --                        DXCC entity
//! V51WH --                          callsign, OR a bare prefix
//! QSL: DK2WH --                     QSL route
//! Source: MM0NDX (Jul 5, 2026) --   who announced it, and when
//! By DK2WH fm nr Omaruru; 160-6m, incl 60m; QRV as V55Y in CQWW RTTY Contest
//! ```
//!
//! The last line is typed by a person: bands, modes, a grid, an IOTA reference and other callsigns are read from it
//! as well as can be, and the line itself always goes with them (`info`), to show what was really said. About a third
//! name a bare prefix ("TF", "J3"), the operation announced before its call was issued; most say a line later what
//! the call will be ("By K5SL as PJ2/K5SL"), and that is then the call. One that never says stays `prefixOnly`, and
//! must never be matched against calls heard (a bare "FO" would match every FO station).
//!
//! The feed has no dates or ids per item, but sends ETag and Last-Modified: each refresh is a conditional GET.

use std::collections::{BTreeSet, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use regex::Regex;
use serde::Serialize;

use crate::App;

pub const URL: &str = "https://www.ng3k.com/adxo.xml";
/// The announcements change as fast as someone types them up; the fetch is conditional, so an unchanged feed costs a
/// 304 and no body.
const REFRESH: Duration = Duration::from_secs(6 * 3600);
const TIMEOUT: Duration = Duration::from_secs(30);
/// The feed is ~20 KB.
const MAX_BYTES: u64 = 2 << 20;
/// After start: a server restarting over and over mustn't hammer someone else's site.
const START_DELAY: Duration = Duration::from_secs(120);
/// Retries of the transfer after the first try (waiting 2 s, 4 s, 8 s). A parse failure isn't retried: the format
/// changed, and it would fail the same way.
const RETRIES: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_secs(2);
/// A refresh that failed with nothing loaded comes back sooner (a server up before its network was).
const EMPTY_RETRY: Duration = Duration::from_secs(30 * 60);
/// Past this without reaching the feed, what's loaded is said to be old (announcements are weeks ahead: still right).
const STALE_AFTER_MS: i64 = 48 * 3600 * 1000;

/// One announced operation.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dxped {
    /// The call to listen for: the announcement's, or the one its text says when that was only a prefix.
    pub call: String,
    /// The announcement's own call field, when it isn't `call` (a prefix, the call found in the text).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub announced_as: String,
    /// `call` is still a bare prefix: nothing said what the call will be. Never matched against calls heard.
    pub prefix_only: bool,
    /// The DXCC entity, as the announcement names it ("Namibia").
    pub entity: String,
    /// 00:00:00 UTC on the first day and 23:59:59 on the last (both days in): on the air while start ≤ now ≤ end.
    pub start_unix: i64,
    pub end_unix: i64,
    /// The run as announced ("Aug 25-Oct 10, 2026").
    pub dates: String,
    /// On the air now (when asked).
    pub active: bool,
    /// Read from `info`; none: not said (or not in a form read), never "none".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modes: Vec<String>,
    /// A 6-character locator in the text, and an IOTA reference ("OC-008").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub grid: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub iota: String,
    /// The calls the text says will be on the air, when the call field was a prefix (the first is `call`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub operating_calls: Vec<String>,
    /// Other calls the text mentions that aren't this operation's own ("QRV as V55Y in CQWW RTTY Contest").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also_calls: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub qsl: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// The announcement's free text, as written.
    pub info: String,
    /// The operation's own page (http or https only; none when the feed linked only to its own list).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub website: String,
}

// ---------------------------------------------------------------------------------------------------------------
// The feed

/// An `<item>`'s fields.
#[derive(Debug, Default, PartialEq)]
pub struct Item {
    pub title: String,
    pub description: String,
    pub link: String,
}

/// XML's escapes and a CDATA section undone.
fn text_of(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(c) = raw.strip_prefix("<![CDATA[").and_then(|r| r.strip_suffix("]]>")) {
        return c.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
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

/// The text of `<tag>` in `block` ('' when it has none).
fn element(block: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let Some(s) = block.find(&open) else {
        return String::new();
    };
    let body = &block[s + open.len()..];
    body.find(&close).map(|e| text_of(&body[..e])).unwrap_or_default()
}

/// The feed's items; an error when it isn't an RSS feed.
pub fn items(xml: &str) -> Result<Vec<Item>, String> {
    if !xml.contains("<rss") || !xml.contains("<channel") {
        return Err("not an RSS feed".into());
    }
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(s) = rest.find("<item>") {
        let body = &rest[s + "<item>".len()..];
        let Some(e) = body.find("</item>") else {
            return Err("an item never closes".into());
        };
        let b = &body[..e];
        out.push(Item {
            title: element(b, "title"),
            description: element(b, "description"),
            link: element(b, "link"),
        });
        rest = &body[e..];
    }
    Ok(out)
}

/// The operations in the feed. None that read is an error (the format changed: what was loaded stays).
pub fn parse(xml: &str) -> Result<Vec<Dxped>, String> {
    let items = items(xml)?;
    if items.is_empty() {
        return Err("the feed carried no items".into());
    }
    let out: Vec<Dxped> = items.iter().filter_map(from_item).collect();
    if out.is_empty() {
        return Err(format!("the feed had {} items but none could be read", items.len()));
    }
    if out.len() < items.len() {
        tracing::info!(
            "DXpeditions: {} of {} items could not be read",
            items.len() - out.len(),
            items.len()
        );
    }
    Ok(out)
}

/// A description's lines, trimmed, each line's " --" taken off, blank lines dropped.
pub fn lines(desc: &str) -> Vec<String> {
    desc.replace("\r\n", "\n")
        .split('\n')
        .map(|l| l.trim().trim_end_matches("--").trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("a pattern")
}

/// A real callsign's shape: up to three characters, a digit, a letter or more (V51WH, 3W9C, S9R; not 9N, TF, HK0).
static CALL: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Z0-9]{1,3}[0-9][A-Z]+"));
/// "160-6m": a run of bands.
static BAND_RANGE: LazyLock<Regex> = LazyLock::new(|| re(r"([0-9]{1,4})\s*-\s*([0-9]{1,4})\s*m\b"));
/// "20m", "40 15 10m": one band, or several sharing an "m".
static BAND_LIST: LazyLock<Regex> = LazyLock::new(|| re(r"((?:[0-9]{1,4}[\s,]+)*[0-9]{1,4})\s*m\b"));
/// A 6-character locator, its last pair in lower case (so a call in capitals isn't one).
static GRID: LazyLock<Regex> = LazyLock::new(|| re(r"\b[A-R]{2}[0-9]{2}[a-x]{2}\b"));
static IOTA: LazyLock<Regex> = LazyLock::new(|| re(r"\b(?:AF|AN|AS|EU|NA|OC|SA)-[0-9]{3}\b"));
/// "QRV as V55Y": a lower-case "as" and a word in capitals ("FT8 FT4 as needed" isn't a call).
static ALSO: LazyLock<Regex> = LazyLock::new(|| re(r"\bas ([A-Z0-9]+(?:/[A-Z0-9]+)*)"));
/// Every call-shaped word in the text.
static TOKEN: LazyLock<Regex> = LazyLock::new(|| re(r"\b[A-Z0-9]+(?:/[A-Z0-9]+)*\b"));
static DIGITAL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:digital|digi|data)\b"));
/// Matched in capitals only: every announcement says "By <call> fm <place>" ("from"), which isn't FM.
const MODES: [&str; 20] = [
    "CW", "SSB", "USB", "LSB", "FM", "AM", "RTTY", "FT8", "FT4", "JS8", "PSK31", "PSK", "SSTV", "JT65", "MSK144",
    "Q65", "FST4W", "FST4", "WSPR", "EME",
];
static MODE_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| MODES.iter().map(|m| re(&format!(r"\b{m}\b"))).collect());

fn from_item(item: &Item) -> Option<Dxped> {
    let l = lines(&item.description);
    if l.len() < 6 {
        return None;
    }
    let (start, end) = dates(&l[0])?;
    let entity = l[1].clone();
    let call = l[2].split_whitespace().next()?.to_ascii_uppercase();
    if entity.is_empty() {
        return None;
    }
    let info = l[5].clone();
    let announced = call.clone();
    let mut call = call;
    let mut prefix_only = prefix_only(&announced);
    let mut announced_as = String::new();
    let mut operating = Vec::new();
    if prefix_only {
        operating = operating_calls(&info, &announced);
        if let Some(first) = operating.first() {
            // (the call it will be: matched and looked up as any call)
            call = first.clone();
            announced_as = announced.clone();
            prefix_only = false;
        }
    }
    Some(Dxped {
        also_calls: also_calls(&info, &announced, &operating),
        call,
        announced_as,
        prefix_only,
        entity,
        start_unix: start,
        end_unix: end,
        dates: l[0].clone(),
        active: false,
        bands: bands(&info),
        modes: modes(&info),
        grid: GRID.find(&info).map(|m| m.as_str().to_string()).unwrap_or_default(),
        iota: IOTA.find(&info).map(|m| m.as_str().to_string()).unwrap_or_default(),
        operating_calls: operating,
        qsl: l[3].strip_prefix("QSL:").unwrap_or(&l[3]).trim().to_string(),
        source: l[4].strip_prefix("Source:").unwrap_or(&l[4]).trim().to_string(),
        info,
        website: website(&item.link),
    })
}

/// The operation's own page, or '' (none, the feed's own list, or not http(s): third parties' links never reach a
/// page as javascript: or file:).
pub fn website(link: &str) -> String {
    let link = link.trim();
    if link.is_empty() || link.contains([' ', '\t', '\n']) {
        return String::new();
    }
    let lower = link.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return String::new();
    }
    if lower.contains("ng3k.com/misc/adxo") {
        return String::new();
    }
    link.to_string()
}

/// The call field is a bare prefix, not an issued call.
pub fn prefix_only(call: &str) -> bool {
    !CALL.is_match(call)
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// Half of a run: "Sep 1", "Oct 10, 2026", "12, 2026" → (month 1-12 or 0, day, year or 0).
fn day_part(s: &str) -> Option<(u32, u32, i32)> {
    let s = s.replace(',', " ");
    let f: Vec<&str> = s.split_whitespace().collect();
    let mut i = 0;
    let mut mon = 0;
    if let Some(m) = f
        .first()
        .and_then(|w| MONTHS.iter().position(|m| *m == w.to_ascii_lowercase()))
    {
        mon = m as u32 + 1;
        i = 1;
    }
    let day: u32 = f.get(i)?.parse().ok().filter(|d| (1..=31).contains(d))?;
    let year = f
        .get(i + 1)
        .and_then(|y| y.parse::<i32>().ok())
        .filter(|y| (2000..2100).contains(y))
        .unwrap_or(0);
    Some((mon, day, year))
}

/// Days from 1970-01-01 to the 1st of `month` (1-12) of `year`, plus `day` - 1 (a day past the month's end runs on
/// into the next).
fn days(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 + i64::from(day) - 1
}

/// The announced run as Unix seconds: midnight UTC on the first day, and a second before midnight after the last.
/// Three shapes: "Sep 1-12, 2026", "Aug 25-Oct 10, 2026", "Dec 23, 2026-Jan 6, 2027" (split at the first '-').
pub fn dates(s: &str) -> Option<(i64, i64)> {
    let s = s.trim();
    let Some((left, right)) = s.split_once('-') else {
        // (one day: not in the feed today)
        let (m, d, y) = day_part(s)?;
        if m == 0 || y == 0 {
            return None;
        }
        let start = days(y, m, d) * 86_400;
        return Some((start, start + 86_400 - 1));
    };
    let (sm, sd, mut sy) = day_part(left)?;
    let (mut em, ed, ey) = day_part(right)?;
    if sm == 0 || ey == 0 {
        return None;
    }
    if em == 0 {
        em = sm;
    }
    if sy == 0 {
        sy = ey;
        // ("Dec 28-Jan 8, 2027": December of the year before)
        if sm > em {
            sy = ey - 1;
        }
    }
    let start = days(sy, sm, sd) * 86_400;
    let end = (days(ey, em, ed) + 1) * 86_400 - 1;
    (end >= start).then_some((start, end))
}

/// The bands, low to high, with the wavelengths the announcements write them as.
pub const LADDER: [(&str, u32); 15] = [
    ("2200m", 2200),
    ("630m", 630),
    ("160m", 160),
    ("80m", 80),
    ("60m", 60),
    ("40m", 40),
    ("30m", 30),
    ("20m", 20),
    ("17m", 17),
    ("15m", 15),
    ("12m", 12),
    ("10m", 10),
    ("6m", 6),
    ("4m", 4),
    ("2m", 2),
];

fn ladder_index(m: u32) -> Option<usize> {
    LADDER.iter().position(|b| b.1 == m)
}

/// The bands the text announces, low to high: runs ("160-6m": every band between, by the ladder's order) first and
/// taken out, so "160-6m" isn't also read as "6m"; then single bands and lists; "HF" is the nine HF bands.
pub fn bands(info: &str) -> Vec<String> {
    let mut seen: HashSet<u32> = HashSet::new();
    if info.to_uppercase().contains("HF") {
        seen.extend([160, 80, 40, 30, 20, 17, 15, 12, 10]);
    }
    let rest = BAND_RANGE.replace_all(info, |c: &regex::Captures| {
        if let (Ok(a), Ok(b)) = (c[1].parse::<u32>(), c[2].parse::<u32>())
            && let (Some(ia), Some(ib)) = (ladder_index(a), ladder_index(b))
        {
            for b in &LADDER[ia.min(ib)..=ia.max(ib)] {
                seen.insert(b.1);
            }
        }
        " "
    });
    for c in BAND_LIST.captures_iter(&rest) {
        for tok in c[1].split([' ', ',', '\t']).filter(|t| !t.is_empty()) {
            if let Ok(m) = tok.parse::<u32>()
                && ladder_index(m).is_some()
            {
                seen.insert(m);
            }
        }
    }
    LADDER
        .iter()
        .filter(|b| seen.contains(&b.1))
        .map(|b| b.0.to_string())
        .collect()
}

/// The modes the text announces, in `MODES`' order; "digital" (a category, any case) last as DIGITAL.
pub fn modes(info: &str) -> Vec<String> {
    let mut out: Vec<String> = MODE_RES
        .iter()
        .zip(MODES)
        .filter(|(r, _)| r.is_match(info))
        .map(|(_, m)| m.to_string())
        .collect();
    if DIGITAL.is_match(info) {
        out.push("DIGITAL".into());
    }
    out
}

/// `token` is this operation's own call, for an announcement that could only name `prefix`: PJ2/K5SL (the prefix,
/// then the operator's call), W9HT/VP9 (the other way round), or J38LD (a call issued in the prefix; call-shaped, so
/// "FT8" isn't one for FT). The bare prefix never is.
pub fn call_for_prefix(token: &str, prefix: &str) -> bool {
    if token == prefix || token.is_empty() || prefix.is_empty() {
        return false;
    }
    if token.starts_with(&format!("{prefix}/")) || token.ends_with(&format!("/{prefix}")) {
        return true;
    }
    !token.contains('/') && token.starts_with(prefix) && CALL.is_match(token)
}

/// The calls the text says will be on the air for an announcement whose call is a prefix ("By MM8IJU as J38LD and
/// GM5RDX as J38DX": both).
pub fn operating_calls(info: &str, prefix: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in TOKEN.find_iter(info).map(|m| m.as_str()) {
        if call_for_prefix(t, prefix) && !out.iter().any(|o| o == t) {
            out.push(t.to_string());
        }
    }
    out
}

/// The other calls the text mentions ("as V55Y"): with a digit and 3 characters or more, not the announced call nor
/// one already among the operation's own.
pub fn also_calls(info: &str, announced: &str, operating: &[String]) -> Vec<String> {
    let mut seen: BTreeSet<String> = operating.iter().cloned().collect();
    seen.insert(announced.to_string());
    let mut out = Vec::new();
    for c in ALSO.captures_iter(info) {
        let call = &c[1];
        if call.len() < 3 || !call.bytes().any(|b| b.is_ascii_digit()) || !seen.insert(call.to_string()) {
            continue;
        }
        out.push(call.to_string());
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Kept fresh

#[derive(Default)]
pub struct Calendar {
    entries: Vec<Dxped>,
    loaded_ms: i64,
    attempt_ms: i64,
    error: String,
    /// Failed refreshes in a row (0 after a success).
    failures: u32,
    /// The last good transfer's validators (sent back: an unchanged feed answers 304).
    etag: String,
    modified: String,
}

pub static CALENDAR: LazyLock<Mutex<Calendar>> = LazyLock::new(Mutex::default);

pub enum Got {
    Unchanged,
    Feed {
        body: String,
        etag: String,
        modified: String,
    },
}

/// One try at the transfer, with the last good one's validators.
pub fn fetch_once(url: &str, etag: &str, modified: &str) -> Result<Got, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION"), " (DXpedition calendar)"))
        .build()
        .into();
    let mut req = agent.get(url);
    if !etag.is_empty() {
        req = req.header("If-None-Match", etag);
    }
    if !modified.is_empty() {
        req = req.header("If-Modified-Since", modified);
    }
    let mut r = req.call().map_err(|e| match e {
        ureq::Error::Timeout(_) => "ng3k.com didn't answer in time".to_string(),
        ureq::Error::HostNotFound => "ng3k.com not found (no DNS?)".into(),
        _ => "couldn't reach ng3k.com".into(),
    })?;
    match r.status().as_u16() {
        // (a 304 needn't repeat the validators: the ones sent are kept)
        304 => return Ok(Got::Unchanged),
        200 => {}
        c => return Err(format!("ng3k.com answered HTTP {c}")),
    }
    let h = |n: &str| {
        r.headers()
            .get(n)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    let (etag, modified) = (h("etag"), h("last-modified"));
    let body = r
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_string()
        .map_err(|_| format!("the feed couldn't be read (over {} bytes?)", MAX_BYTES))?;
    Ok(Got::Feed { body, etag, modified })
}

/// A transfer's outcome taken in (a failure noted, what's loaded kept). Its error, for the log.
pub fn take(cal: &mut Calendar, got: Result<Got, String>, now_ms: i64) -> Result<usize, String> {
    let fail = |cal: &mut Calendar, e: String| {
        cal.attempt_ms = now_ms;
        cal.error = e.clone();
        cal.failures += 1;
        Err(e)
    };
    let (body, etag, modified) = match got {
        Err(e) => return fail(cal, e),
        Ok(Got::Unchanged) => {
            // (the data's time stays: it's the same data; the attempt's is what says it was checked)
            cal.attempt_ms = now_ms;
            cal.error.clear();
            cal.failures = 0;
            return Ok(cal.entries.len());
        }
        Ok(Got::Feed { body, etag, modified }) => (body, etag, modified),
    };
    let mut entries = match parse(&body) {
        Ok(e) => e,
        Err(e) => return fail(cal, e),
    };
    entries.sort_by(|a, b| a.start_unix.cmp(&b.start_unix).then_with(|| a.call.cmp(&b.call)));
    *cal = Calendar {
        entries,
        loaded_ms: now_ms,
        attempt_ms: now_ms,
        error: String::new(),
        failures: 0,
        etag,
        modified,
    };
    Ok(cal.entries.len())
}

/// A refresh: the transfer tried up to 4 times (2 s, 4 s, 8 s between, given up at a stop), then taken in.
pub async fn refresh(
    url: &str,
    first_wait: Duration,
    stopping: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<usize, String> {
    let (etag, modified) = {
        let c = CALENDAR.lock().unwrap();
        (c.etag.clone(), c.modified.clone())
    };
    let mut wait = first_wait;
    let mut got = Err(String::new());
    for attempt in 1..=RETRIES + 1 {
        let (u, e, m) = (url.to_string(), etag.clone(), modified.clone());
        got = tokio::task::spawn_blocking(move || fetch_once(&u, &e, &m))
            .await
            .unwrap_or_else(|_| Err("the fetch failed".into()));
        let Err(e) = &got else { break };
        if attempt == RETRIES + 1 {
            got = Err(format!("{} attempts failed, the last: {e}", RETRIES + 1));
            break;
        }
        tracing::info!(
            "DXpeditions: attempt {attempt}/{} failed ({e}): again in {} ms",
            RETRIES + 1,
            wait.as_millis()
        );
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = stopping.wait_for(|s| *s) => return Err("stopping".into()),
        }
        wait *= 2;
    }
    take(&mut CALENDAR.lock().unwrap(), got, station::now_ms())
}

/// Fetched two minutes after start, then every six hours (or 30 minutes while nothing is loaded). Until the server
/// stops.
pub fn start(app: std::sync::Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        let mut delay = START_DELAY;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = stopping.wait_for(|s| *s) => return,
            }
            let had = CALENDAR.lock().unwrap().entries.len();
            delay = match refresh(URL, RETRY_DELAY, &mut stopping).await {
                Ok(n) => {
                    tracing::info!("DXpeditions: {n} announced operations (had {had})");
                    REFRESH
                }
                Err(e) if had == 0 => {
                    tracing::warn!("DXpeditions: {e}: none loaded, again in 30 minutes");
                    EMPTY_RETRY
                }
                Err(e) => {
                    tracing::warn!("DXpeditions: {e}: the {had} loaded kept");
                    REFRESH
                }
            };
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------
// GET /api/dxpeditions

#[derive(serde::Deserialize, Default)]
pub struct Ask {
    active: Option<String>,
    days: Option<String>,
    limit: Option<String>,
}

/// It's been too long since the feed was reached (an attempt answered 304 counts: what's loaded is current).
fn stale(c: &Calendar, now_ms: i64) -> bool {
    !c.entries.is_empty() && now_ms - if c.attempt_ms > 0 { c.attempt_ms } else { c.loaded_ms } > STALE_AFTER_MS
}

/// The answer to `ask` at `now_ms`, or the problem with it.
pub fn answer(c: &Calendar, ask: &Ask, now_ms: i64) -> Result<serde_json::Value, String> {
    let num = |v: &Option<String>, what: &str| -> Result<Option<i64>, String> {
        match v {
            None => Ok(None),
            Some(s) => s
                .parse::<i64>()
                .ok()
                .filter(|n| *n >= 0)
                .map(Some)
                .ok_or(format!("{what} must be a whole number, 0 or more")),
        }
    };
    let days = num(&ask.days, "days")?;
    let limit = num(&ask.limit, "limit")?.unwrap_or(0) as usize;
    let active_only = ask.active.as_deref() == Some("1");
    let now = now_ms.div_euclid(1000);
    // (a window from now, not from midnight; one already over is in none)
    let horizon = days.map(|d| now + d * 86_400);
    let mut rows = Vec::new();
    for e in &c.entries {
        let mut e = e.clone();
        e.active = e.start_unix <= now && now <= e.end_unix;
        if active_only && !e.active {
            continue;
        }
        if let Some(h) = horizon
            && (e.end_unix < now || e.start_unix > h)
        {
            continue;
        }
        rows.push(e);
        if limit > 0 && rows.len() >= limit {
            break;
        }
    }
    let mut v = serde_json::json!({
        "nowMs": now_ms,
        "count": rows.len(),
        "entries": rows,
        "loaded": !c.entries.is_empty(),
        "loadedMs": c.loaded_ms,
        "source": URL,
        "stale": stale(c, now_ms),
    });
    if !c.error.is_empty() {
        v["lastError"] = c.error.clone().into();
        v["failures"] = c.failures.into();
    }
    if c.attempt_ms > 0 {
        v["lastAttemptMs"] = c.attempt_ms.into();
    }
    Ok(v)
}

pub async fn list(State(_app): State<std::sync::Arc<App>>, Query(ask): Query<Ask>) -> Response {
    let r = answer(&CALENDAR.lock().unwrap(), &ask, station::now_ms());
    match r {
        Ok(v) => (
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "public, max-age=300"),
            ],
            v.to_string(),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[cfg(test)]
mod tests;
