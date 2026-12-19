//! EiBi's shortwave broadcast schedule (eibispace.de): fetched by the server, kept beside the database and fetched
//! again once it is 7 days old (asking only whether it changed), nothing about the station sent. Pages ask for the
//! broadcasts on the air now, in the ranges they show, as spots: the station, its frequency, and what it is (when,
//! which days, from where, in what language, to where, from which site), the codes as names.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde::Serialize;

use crate::App;
use crate::access::{self, Level};

pub const URL: &str = "http://www.eibispace.de/dx/eibi.txt";
/// Fetched again once this old.
pub const MAX_AGE: Duration = Duration::from_secs(7 * 86_400);
const MAX_BYTES: u64 = 5 << 20;
/// Broadcasts answered at most (the ranges a page shows hold far fewer).
const MAX_ANSWER: usize = 1500;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub khz: f64,
    /// Minutes of the UTC day; an end before the start runs past midnight.
    pub start: u32,
    pub end: u32,
    pub days: String,
    pub itu: String,
    pub station: String,
    pub lang: String,
    pub target: String,
    pub remarks: String,
}

/// A character column slice, safe past the end (the file is Latin-1, read as such: a char a byte).
fn col(chars: &[char], from: usize, len: usize) -> String {
    chars.iter().skip(from).take(len).collect::<String>().trim().to_string()
}

/// The schedule's lines after its "kHz" header's "===" rule; None when it has none.
pub fn parse(text: &str) -> Option<Vec<Entry>> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut data = false;
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if !data {
            if line.starts_with("===") && i > 0 && lines[i - 1].starts_with("kHz") {
                data = true;
            }
            continue;
        }
        let c: Vec<char> = line.trim_end_matches('\r').chars().collect();
        if c.len() < 35 {
            continue;
        }
        let Ok(khz) = col(&c, 0, 14).parse::<f64>() else { continue };
        if khz <= 0.0 {
            continue;
        }
        let t = col(&c, 14, 10);
        let b = t.as_bytes();
        if b.len() != 9 || b[4] != b'-' || !t[..4].bytes().chain(t[5..].bytes()).all(|x| x.is_ascii_digit()) {
            continue;
        }
        let n = |s: &str| s.parse::<u32>().unwrap_or(0);
        out.push(Entry {
            khz,
            start: n(&t[0..2]) * 60 + n(&t[2..4]),
            end: n(&t[5..7]) * 60 + n(&t[7..9]),
            days: col(&c, 24, 6),
            itu: col(&c, 30, 4),
            station: col(&c, 34, 23),
            lang: col(&c, 57, 6),
            target: col(&c, 63, 9),
            remarks: c.iter().skip(72).collect::<String>().trim().to_string(),
        });
    }
    (!out.is_empty()).then_some(out)
}

/// On the air on this day (1 Monday .. 7 Sunday): every day when none said; digits name the days; the usual
/// abbreviations; anything else (irregular, alternative, ...) taken as on.
pub fn day_on(days: &str, dow: u32) -> bool {
    if days.is_empty() {
        return true;
    }
    if days.chars().any(|c| c.is_ascii_digit()) {
        return days.chars().filter_map(|c| c.to_digit(10)).any(|d| d == dow);
    }
    match days {
        "Mo-Fr" => (1..=5).contains(&dow),
        "Mo-Sa" => (1..=6).contains(&dow),
        "SaSu" => dow >= 6,
        "Mo" => dow == 1,
        "Tu" => dow == 2,
        "We" => dow == 3,
        "Th" => dow == 4,
        "Fr" => dow == 5,
        "Sa" => dow == 6,
        "Su" => dow == 7,
        "We-Mo" => dow != 2,
        _ => true,
    }
}

/// On the air at this minute of the UTC day (the end minute included) on this day.
pub fn on_air(e: &Entry, dow: u32, mins: u32) -> bool {
    day_on(&e.days, dow)
        && if e.start <= e.end { mins >= e.start && mins <= e.end } else { mins >= e.start || mins <= e.end }
}

struct Codes {
    country: HashMap<&'static str, &'static str>,
    lang: HashMap<&'static str, &'static str>,
    site: HashMap<&'static str, &'static str>,
}

/// EiBi's code tables (its README's: countries, languages, transmitter sites).
fn codes() -> &'static Codes {
    static C: OnceLock<Codes> = OnceLock::new();
    C.get_or_init(|| {
        let mut c = Codes { country: HashMap::new(), lang: HashMap::new(), site: HashMap::new() };
        for l in include_str!("eibi_codes.tsv").lines() {
            let mut f = l.splitn(3, '\t');
            let (Some(t), Some(k), Some(v)) = (f.next(), f.next(), f.next()) else { continue };
            match t {
                "C" => c.country.insert(k, v),
                "L" => c.lang.insert(k, v),
                _ => c.site.insert(k, v),
            };
        }
        c
    })
}

pub fn country(code: &str) -> String {
    codes().country.get(code).map_or(code, |v| v).to_string()
}

pub fn language(code: &str) -> String {
    codes().lang.get(code).map_or(code, |v| v).to_string()
}

pub fn target(code: &str) -> String {
    const T: [(&str, &str); 41] = [
        ("Af", "Africa"),
        ("Am", "Americas"),
        ("As", "Asia"),
        ("Car", "Caribbean"),
        ("Cau", "Caucasus"),
        ("CIS", "Commonwealth of Independent States"),
        ("CNA", "Central North America"),
        ("ENA", "Eastern North America"),
        ("WNA", "Western North America"),
        ("Eu", "Europe"),
        ("EEu", "Eastern Europe"),
        ("WEu", "Western Europe"),
        ("SEu", "Southern Europe"),
        ("NEu", "Northern Europe"),
        ("CEu", "Central Europe"),
        ("FE", "Far East"),
        ("Glo", "Global"),
        ("In", "Indian Subcontinent"),
        ("LAm", "Latin America"),
        ("NAm", "North America"),
        ("SAm", "South America"),
        ("CAm", "Central America"),
        ("ME", "Middle East"),
        ("NAO", "North Atlantic Ocean"),
        ("SAO", "South Atlantic Ocean"),
        ("WIO", "Western Indian Ocean"),
        ("Oc", "Oceania / Pacific"),
        ("Pac", "Pacific Ocean"),
        ("SAs", "South Asia"),
        ("CAs", "Central Asia"),
        ("EAs", "East Asia"),
        ("SEAs", "Southeast Asia"),
        ("SEA", "Southeast Asia"),
        ("SEE", "Southeast Europe"),
        ("Sib", "Siberia"),
        ("Tib", "Tibet"),
        ("NAf", "North Africa"),
        ("SAf", "South Africa"),
        ("WAf", "West Africa"),
        ("EAf", "East Africa"),
        ("CAf", "Central Africa"),
    ];
    if code.is_empty() {
        return String::new();
    }
    T.iter().find(|(k, _)| *k == code).map(|(_, v)| v.to_string()).unwrap_or_else(|| country(code))
}

/// The transmitter site: the country's site code, or "/ITU" or "/ITU-site" for a relay abroad.
pub fn site(itu: &str, code: &str) -> String {
    if code.is_empty() {
        return String::new();
    }
    let s = &codes().site;
    if let Some(r) = code.strip_prefix('/') {
        let (host, at) = r.split_once('-').map_or((r, ""), |(h, a)| (h, a));
        let ok = (1..=4).contains(&host.len())
            && host.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && at.len() <= 5
            && at.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if ok {
            let name = country(host);
            if at.is_empty() {
                return format!("Relay: {name}");
            }
            let place = s.get(format!("{host}:{at}").as_str()).map_or(at, |v| v);
            return format!("Relay: {name} ({place})");
        }
    }
    s.get(format!("{itu}:{code}").as_str()).map_or(code, |v| v).to_string()
}

pub fn format_days(d: &str) -> String {
    const NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    if d.is_empty() {
        return "Daily".into();
    }
    if d.chars().all(|c| c.is_ascii_digit()) {
        let n: Vec<&str> = d
            .chars()
            .filter_map(|c| c.to_digit(10))
            .filter(|v| (1..=7).contains(v))
            .map(|v| NAMES[v as usize - 1])
            .collect();
        if !n.is_empty() {
            return n.join(", ");
        }
    }
    match d {
        "Mo-Fr" => "Mon - Fri",
        "Mo-Sa" => "Mon - Sat",
        "SaSu" => "Sat & Sun",
        "Mo" => "Mondays",
        "Tu" => "Tuesdays",
        "We" => "Wednesdays",
        "Th" => "Thursdays",
        "Fr" => "Fridays",
        "Sa" => "Saturdays",
        "Su" => "Sundays",
        "We-Mo" => "Wed - Mon",
        "1.Sa" => "1st Saturday of month",
        "1.Su" => "1st Sunday of month",
        "Last7" => "Last Sunday of month",
        "irr" => "Irregular schedule",
        "alt" => "Alternative frequency",
        "test" => "Test transmission",
        "Ram" => "Ramadan special schedule",
        "Haj" => "Hajj special broadcast",
        "LSB" => "Lower Sideband (LSB)",
        "USB" => "Upper Sideband (USB)",
        o => o,
    }
    .to_string()
}

pub fn format_time(start: u32, end: u32) -> String {
    if start == 0 && end == 1440 {
        return "24 Hours (00:00 - 24:00 UTC)".into();
    }
    let t = format!("{:02}:{:02} - {:02}:{:02} UTC", start / 60, start % 60, end / 60, end % 60);
    if start > end { format!("{t} (Overnight)") } else { t }
}

/// What a broadcast is, in words, as a spot's comment.
pub fn comment(e: &Entry) -> String {
    let mut p = vec![format!("Schedule: {}", format_time(e.start, e.end)), format!("Days: {}", format_days(&e.days))];
    for (label, v) in [
        ("Origin", country(&e.itu)),
        ("Lang", language(&e.lang)),
        ("Target", target(&e.target)),
        ("Site", site(&e.itu, &e.remarks)),
    ] {
        if !v.is_empty() {
            p.push(format!("{label}: {v}"));
        }
    }
    p.join(" | ")
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Broadcast {
    pub hz: f64,
    pub station: String,
    /// The mode to tune it in: SSB when the schedule says so, else AM.
    pub mode: String,
    pub comment: String,
}

/// The broadcasts on the air at `now` (Unix s) within the ranges (Hz; none: all), lowest frequency first, at most
/// MAX_ANSWER.
pub fn active(entries: &[Entry], now: i64, ranges: &[(f64, f64)]) -> Vec<Broadcast> {
    let t = time::OffsetDateTime::from_unix_timestamp(now).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    let dow = t.weekday().number_from_monday() as u32;
    let mins = t.hour() as u32 * 60 + t.minute() as u32;
    let mut out: Vec<Broadcast> = entries
        .iter()
        .filter(|e| {
            let hz = e.khz * 1000.0;
            (ranges.is_empty() || ranges.iter().any(|&(a, b)| hz >= a && hz <= b)) && on_air(e, dow, mins)
        })
        .take(MAX_ANSWER)
        .map(|e| Broadcast {
            hz: (e.khz * 1000.0).round(),
            station: e.station.clone(),
            mode: match e.days.as_str() {
                "USB" => "USB",
                "LSB" => "LSB",
                _ => "AM",
            }
            .into(),
            comment: comment(e),
        })
        .collect();
    out.sort_by(|a, b| a.hz.total_cmp(&b.hz));
    out
}

/// An HTTP date (IMF-fixdate) for If-Modified-Since.
pub fn http_date(t: SystemTime) -> String {
    let s = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let d = time::OffsetDateTime::from_unix_timestamp(s).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} GMT",
        DAYS[d.weekday().number_days_from_monday() as usize],
        d.day(),
        MONTHS[d.month() as usize - 1],
        d.year(),
        d.hour(),
        d.minute(),
        d.second()
    )
}

#[derive(Default)]
struct State_ {
    entries: Arc<Vec<Entry>>,
    /// When the file was last fetched or confirmed unchanged (its modification time).
    fetched: Option<SystemTime>,
    loaded: bool,
    fetching: bool,
    error: String,
}

#[derive(Default)]
pub struct Cache {
    st: Mutex<State_>,
}

/// What a fetch did: new text, unchanged, or why not.
pub enum Got {
    New(Vec<u8>),
    Unchanged,
    Failed(String),
}

fn download(since: Option<SystemTime>) -> Got {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut req = agent.get(URL);
    if let Some(t) = since {
        req = req.header("If-Modified-Since", http_date(t));
    }
    match req.call() {
        Ok(mut r) if r.status() == 304 => {
            let _ = r.body_mut().read_to_vec();
            Got::Unchanged
        }
        Ok(mut r) if r.status() == 200 => match r.body_mut().with_config().limit(MAX_BYTES).read_to_vec() {
            Ok(b) => Got::New(b),
            Err(e) => Got::Failed(format!("eibispace.de: {e}")),
        },
        Ok(r) => Got::Failed(format!("eibispace.de answered HTTP {}", r.status().as_u16())),
        Err(e) => Got::Failed(format!("eibispace.de: {e}")),
    }
}

/// Latin-1 to text (a char a byte).
fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

impl Cache {
    /// The file read once (as kept), and fetched when it's missing, 7 days old or `force`d (in the background; the
    /// answer meanwhile is what's held). `get`: the fetch, a function so tests stand in for the network.
    pub fn ensure(self: &Arc<Self>, path: PathBuf, force: bool, get: fn(Option<SystemTime>) -> Got) {
        let mut st = self.st.lock();
        if !st.loaded {
            st.loaded = true;
            if let Ok(b) = std::fs::read(&path)
                && let Some(e) = parse(&latin1(&b))
            {
                st.entries = Arc::new(e);
                st.fetched = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            }
        }
        let stale = st.fetched.is_none_or(|t| t.elapsed().unwrap_or_default() >= MAX_AGE);
        if st.fetching || !(stale || force) {
            return;
        }
        st.fetching = true;
        let since = if force || st.entries.is_empty() { None } else { st.fetched };
        drop(st);
        let me = self.clone();
        std::thread::spawn(move || {
            let got = get(since);
            me.fetched(&path, got);
        });
    }

    fn fetched(&self, path: &PathBuf, got: Got) {
        let mut st = self.st.lock();
        st.fetching = false;
        match got {
            Got::Unchanged => {
                // (unchanged: the file's age starts again, so it's asked about in 7 days)
                let now = SystemTime::now();
                let _ = std::fs::File::options().append(true).open(path).and_then(|f| f.set_modified(now));
                st.fetched = Some(now);
                st.error.clear();
            }
            Got::New(b) => match parse(&latin1(&b)) {
                Some(e) => {
                    let tmp = path.with_extension("txt.new");
                    if std::fs::write(&tmp, &b).and_then(|_| std::fs::rename(&tmp, path)).is_err() {
                        tracing::warn!("EiBi: couldn't keep the schedule in {}", path.display());
                    }
                    tracing::info!("EiBi: the schedule fetched, {} broadcasts", e.len());
                    st.entries = Arc::new(e);
                    st.fetched = Some(SystemTime::now());
                    st.error.clear();
                }
                None => st.error = "eibispace.de's file isn't a schedule".into(),
            },
            Got::Failed(e) => {
                tracing::warn!("EiBi: {e}");
                st.error = e;
            }
        }
    }

    fn snapshot(&self) -> (Arc<Vec<Entry>>, Option<SystemTime>, bool, String) {
        let st = self.st.lock();
        (st.entries.clone(), st.fetched, st.fetching, st.error.clone())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    broadcasts: Vec<Broadcast>,
    /// Every broadcast in the schedule, and when it was fetched and will be again (Unix ms; 0: not yet).
    total: usize,
    fetched_ms: i64,
    next_ms: i64,
    fetching: bool,
    error: String,
}

fn ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn path(app: &App) -> PathBuf {
    app.station.db().dir().unwrap_or_else(std::env::temp_dir).join("eibi.txt")
}

/// "lo-hi,lo-hi" (Hz) as ranges, at most 16.
pub fn ranges(q: &str) -> Vec<(f64, f64)> {
    q.split(',')
        .filter_map(|r| {
            let (a, b) = r.split_once('-')?;
            let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
            (a.is_finite() && b.is_finite() && b >= a).then_some((a, b))
        })
        .take(16)
        .collect()
}

/// GET /api/eibi?ranges=lo-hi,...: the broadcasts on the air now there (a fetch started when the schedule is due).
pub async fn get(State(app): State<Arc<App>>, Query(q): Query<HashMap<String, String>>) -> Response {
    app.eibi.ensure(path(&app), false, download);
    let (entries, fetched, fetching, error) = app.eibi.snapshot();
    let r = ranges(q.get("ranges").map_or("", |s| s));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let broadcasts = tokio::task::spawn_blocking(move || active(&entries, now, &r)).await.unwrap_or_default();
    let total = app.eibi.snapshot().0.len();
    Json(Answer {
        broadcasts,
        total,
        fetched_ms: fetched.map_or(0, ms),
        next_ms: fetched.map_or(0, |t| ms(t + MAX_AGE)),
        fetching,
        error,
    })
    .into_response()
}

/// POST /api/eibi/refresh: fetched again now (signed-in pages).
pub async fn refresh(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
) -> Response {
    if app.access.level(peer, &h) < Level::Full || !access::same_origin(&h) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "sign in to fetch the schedule" })))
            .into_response();
    }
    app.eibi.ensure(path(&app), true, download);
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A schedule line in EiBi's columns.
    #[allow(clippy::too_many_arguments)]
    fn row(khz: &str, time: &str, days: &str, itu: &str, stn: &str, lang: &str, tgt: &str, rem: &str) -> String {
        format!("{khz:<14}{time:<10}{days:<6}{itu:<4}{stn:<23}{lang:<6}{tgt:<9}{rem}")
    }

    fn sample() -> String {
        [
            "EiBi schedule".to_string(),
            "kHz  Time(UTC) Days  ITU Station                Lng   Target   Remarks".into(),
            "=".repeat(84),
            row("  5975", "2100-2200", "", "G", "BBC", "E", "WAf", "/ASC"),
            row("  6005", "0000-2400", "Mo-Fr", "D", "Shortwave Radio", "G", "Eu", "k"),
            row("  9420", "2200-0100", "1357", "GRC", "ERA Voice of Greece", "Gr", "Eu", "a"),
            "  short line".into(),
            row("  abc", "2100-2200", "", "G", "Bad freq", "E", "Eu", ""),
            row("  7000", "21:00-22", "", "G", "Bad time", "E", "Eu", ""),
        ]
        .join("\r\n")
    }

    #[test]
    fn the_schedule_s_columns() {
        let e = parse(&sample()).unwrap();
        assert_eq!(e.len(), 3);
        assert_eq!(
            e[0],
            Entry {
                khz: 5975.0,
                start: 1260,
                end: 1320,
                days: String::new(),
                itu: "G".into(),
                station: "BBC".into(),
                lang: "E".into(),
                target: "WAf".into(),
                remarks: "/ASC".into()
            }
        );
        assert_eq!((e[1].start, e[1].end, e[1].days.as_str()), (0, 1440, "Mo-Fr"));
        assert_eq!(
            (e[2].station.as_str(), e[2].start, e[2].end, e[2].days.as_str()),
            ("ERA Voice of Greece", 1320, 60, "1357")
        );
        assert!(
            parse("no header\n===\n  5975.0     2100-2200        G   BBC                    E     WAf\n").is_none()
        );
    }

    #[test]
    fn days_and_hours_on_the_air() {
        assert!(day_on("", 3) && day_on("1357", 7) && !day_on("1357", 2));
        assert!(day_on("Mo-Fr", 5) && !day_on("Mo-Fr", 6) && day_on("Mo-Sa", 6) && !day_on("Mo-Sa", 7));
        assert!(day_on("SaSu", 6) && day_on("SaSu", 7) && !day_on("SaSu", 1) && day_on("Su", 7) && !day_on("Su", 6));
        assert!(day_on("We-Mo", 1) && !day_on("We-Mo", 2) && day_on("irr", 2) && day_on("Tu", 2) && !day_on("Th", 2));
        let e = parse(&sample()).unwrap();
        assert!(on_air(&e[0], 1, 1260) && on_air(&e[0], 1, 1320) && !on_air(&e[0], 1, 1321));
        // Past midnight: 2200-0100.
        assert!(on_air(&e[2], 1, 1380) && on_air(&e[2], 3, 30) && !on_air(&e[2], 3, 61) && !on_air(&e[2], 2, 1380));
    }

    #[test]
    fn codes_as_names() {
        assert!(country("G").starts_with("United Kingdom"));
        assert_eq!(country("ZZZ"), "ZZZ");
        assert_eq!(language("E"), "English");
        assert_eq!(target("WAf"), "West Africa");
        assert_eq!(target("G"), country("G"));
        assert_eq!(site("G", ""), "");
        assert_eq!(site("ASC", "/G"), format!("Relay: {}", country("G")));
        assert!(site("G", "/ASC").starts_with("Relay: Ascension"));
        assert_eq!(site("G", "/ASC-zz"), "Relay: Ascension Island (zz)");
        assert_eq!(site("G", "qq"), "qq");
        assert_eq!(format_days(""), "Daily");
        assert_eq!(format_days("135"), "Mon, Wed, Fri");
        assert_eq!(format_days("SaSu"), "Sat & Sun");
        assert_eq!(format_days("xyz"), "xyz");
        assert_eq!(format_time(0, 1440), "24 Hours (00:00 - 24:00 UTC)");
        assert_eq!(format_time(1320, 60), "22:00 - 01:00 UTC (Overnight)");
        assert_eq!(format_time(1260, 1320), "21:00 - 22:00 UTC");
    }

    #[test]
    fn the_broadcasts_on_now_in_range() {
        let e = parse(&sample()).unwrap();
        // Wednesday 2024-01-03 21:30 UTC.
        let wed = 1_704_317_400;
        let all = active(&e, wed, &[]);
        assert_eq!(all.iter().map(|b| b.station.as_str()).collect::<Vec<_>>(), ["BBC", "Shortwave Radio"]);
        assert_eq!(
            all[0].comment,
            format!(
                "Schedule: 21:00 - 22:00 UTC | Days: Daily | Origin: {} | Lang: English | Target: West Africa | Site: {}",
                country("G"),
                site("G", "/ASC")
            )
        );
        assert_eq!((all[0].hz, all[0].mode.as_str()), (5_975_000.0, "AM"));
        assert_eq!(active(&e, wed, &[(6_000_000.0, 6_010_000.0)]).len(), 1);
        assert!(active(&e, wed, &[(1e6, 2e6)]).is_empty());
        // Wednesday 23:00: Greece (days 1357 includes Wednesday) and the 24-hour one.
        assert_eq!(
            active(&e, wed + 5400, &[]).iter().map(|b| b.station.as_str()).collect::<Vec<_>>(),
            ["Shortwave Radio", "ERA Voice of Greece"]
        );
        assert_eq!(ranges("1-2, 5-3,x,7000000-7300000"), vec![(1.0, 2.0), (7e6, 7.3e6)]);
        assert_eq!(http_date(UNIX_EPOCH + Duration::from_secs(784_111_777)), "Sun, 06 Nov 1994 08:49:37 GMT");
    }

    #[test]
    fn kept_fetched_when_due_and_unchanged_restarts_the_age() {
        let dir = std::env::temp_dir().join(format!("eibi-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("eibi.txt");
        let _ = std::fs::remove_file(&p);
        // Nothing kept: fetched (the test's stand-in), and kept.
        let c = Arc::new(Cache::default());
        c.ensure(p.clone(), false, |since| {
            assert!(since.is_none());
            Got::New(sample().into_bytes())
        });
        for _ in 0..200 {
            if !c.snapshot().2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(c.snapshot().0.len(), 3);
        assert!(p.exists());
        // A fresh file: read, not fetched again.
        let c2 = Arc::new(Cache::default());
        c2.ensure(p.clone(), false, |_| panic!("not due"));
        assert_eq!(c2.snapshot().0.len(), 3);
        // A week old: asked whether it changed (since its time); unchanged, its age starts again.
        let old = SystemTime::now() - MAX_AGE - Duration::from_secs(60);
        std::fs::File::options().append(true).open(&p).unwrap().set_modified(old).unwrap();
        let c3 = Arc::new(Cache::default());
        c3.ensure(p.clone(), false, |since| {
            assert!(since.is_some());
            Got::Unchanged
        });
        for _ in 0..200 {
            if !c3.snapshot().2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(c3.snapshot().1.unwrap().elapsed().unwrap() < Duration::from_secs(60));
        assert!(std::fs::metadata(&p).unwrap().modified().unwrap().elapsed().unwrap() < Duration::from_secs(60));
        // A failure is said and the schedule kept.
        c3.fetched(&p, Got::Failed("down".into()));
        assert_eq!((c3.snapshot().0.len(), c3.snapshot().3.as_str()), (3, "down"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
