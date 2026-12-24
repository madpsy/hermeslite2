//! Confirmations: what a service says the other station has confirmed, downloaded and put on the QSOs logged here.
//! LoTW first: its report (lotwreport.adi, the QSOs confirmed since a date) is read, each confirmation matched to
//! one logged QSO, and that QSO given LoTW's received status and date and what the other station's certificate
//! says of them (state, county, zones, IOTA, locator).
//!
//! The matching is meant to be exact and is tested case by case:
//! - A confirmation's call, band, mode and station callsign must be the logged QSO's, and its time (to the minute)
//!   within 15 minutes of the logged start.
//! - Modes are compared as LoTW files them: a logged MFSK/FT4 is FT4 there, and JS8 is DATA. A confirmation
//!   in DATA matches any logged QSO LoTW files as DATA.
//! - Of several logged QSOs that fit, the nearest in time is taken (then the oldest).
//! - A county-line pair (two QSOs, one minute, two counties) stays apart: a confirmation naming a county goes to
//!   the QSO with that county, or to one with none yet; with two counties already there, to neither.
//! - Each QSO takes one confirmation from a report at most.
//!
//! What a match changes: LOTW_QSL_RCVD, LOTW_QSLRDATE and LOTW_QSL_SENT (it is on LoTW, so it was sent), and
//! STATE, IOTA, CQZ and ITUZ where the confirmation has them. A county is only filled in where the QSO has none (a
//! county-line partner's is never overwritten), and a locator only where the QSO has none or LoTW's is the same
//! square, more precisely. A QSO already confirmed is left alone, apart from a county it lacks.
//!
//! The change goes through the same path as an edit (`upload::on_update`): a QSO already sent to a service that
//! takes a replacement (QRZ.com, Club Log) is sent again, with the confirmation's details.

use crate::adif::{self, Fields};
use crate::db::{Db, now_ms};
use crate::upload;
use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

// ---------------------------------------------------------------------------------------------------------------
// Modes

/// ADIF's submodes, each with its mode (ADIF 3.1.6, with FT2 and JTTY).
const ADIF_SUBMODES: &[(&str, &str)] = &[
    ("CHIP", "CHIP128"),
    ("CHIP", "CHIP64"),
    ("CW", "PCW"),
    ("DOMINO", "DOMINOEX"),
    ("DOMINO", "DOMINOF"),
    ("HELL", "FMHELL"),
    ("HELL", "FSKHELL"),
    ("HELL", "HELL80"),
    ("HELL", "HFSK"),
    ("HELL", "PSKHELL"),
    ("ISCAT", "ISCAT-A"),
    ("ISCAT", "ISCAT-B"),
    ("JT4", "JT4A"),
    ("JT4", "JT4B"),
    ("JT4", "JT4C"),
    ("JT4", "JT4D"),
    ("JT4", "JT4E"),
    ("JT4", "JT4F"),
    ("JT4", "JT4G"),
    ("JT65", "JT65A"),
    ("JT65", "JT65B"),
    ("JT65", "JT65B2"),
    ("JT65", "JT65C"),
    ("JT65", "JT65C2"),
    ("JT9", "JT9-1"),
    ("JT9", "JT9-10"),
    ("JT9", "JT9-2"),
    ("JT9", "JT9-30"),
    ("JT9", "JT9-5"),
    ("JT9", "JT9A"),
    ("JT9", "JT9B"),
    ("JT9", "JT9C"),
    ("JT9", "JT9D"),
    ("JT9", "JT9E"),
    ("JT9", "JT9E FAST"),
    ("JT9", "JT9F"),
    ("JT9", "JT9F FAST"),
    ("JT9", "JT9G"),
    ("JT9", "JT9G FAST"),
    ("JT9", "JT9H"),
    ("JT9", "JT9H FAST"),
    ("MFSK", "FSQCALL"),
    ("MFSK", "FT4"),
    ("MFSK", "JS8"),
    ("MFSK", "MFSK11"),
    ("MFSK", "MFSK128"),
    ("MFSK", "MFSK16"),
    ("MFSK", "MFSK22"),
    ("MFSK", "MFSK31"),
    ("MFSK", "MFSK32"),
    ("MFSK", "MFSK4"),
    ("MFSK", "MFSK64"),
    ("MFSK", "MFSK8"),
    ("OLIVIA", "OLIVIA 16/1000"),
    ("OLIVIA", "OLIVIA 16/500"),
    ("OLIVIA", "OLIVIA 32/1000"),
    ("OLIVIA", "OLIVIA 4/125"),
    ("OLIVIA", "OLIVIA 4/250"),
    ("OLIVIA", "OLIVIA 8/250"),
    ("OLIVIA", "OLIVIA 8/500"),
    ("OPERA", "OPERA-BEACON"),
    ("OPERA", "OPERA-QSO"),
    ("PAC", "PAC2"),
    ("PAC", "PAC3"),
    ("PAC", "PAC4"),
    ("PAX", "PAX2"),
    ("PSK", "FSK31"),
    ("PSK", "PSK10"),
    ("PSK", "PSK1000"),
    ("PSK", "PSK125"),
    ("PSK", "PSK250"),
    ("PSK", "PSK31"),
    ("PSK", "PSK500"),
    ("PSK", "PSK63"),
    ("PSK", "PSK63F"),
    ("PSK", "PSKAM10"),
    ("PSK", "PSKAM31"),
    ("PSK", "PSKAM50"),
    ("PSK", "PSKFEC31"),
    ("PSK", "QPSK125"),
    ("PSK", "QPSK250"),
    ("PSK", "QPSK31"),
    ("PSK", "QPSK500"),
    ("PSK", "QPSK63"),
    ("PSK", "SIM31"),
    ("QRA64", "QRA64A"),
    ("QRA64", "QRA64B"),
    ("QRA64", "QRA64C"),
    ("QRA64", "QRA64D"),
    ("QRA64", "QRA64E"),
    ("ROS", "ROS-EME"),
    ("ROS", "ROS-HF"),
    ("ROS", "ROS-MF"),
    ("RTTY", "ASCI"),
    ("SSB", "LSB"),
    ("SSB", "USB"),
    ("THRB", "THRBX"),
    ("TOR", "AMTORFEC"),
    ("TOR", "GTOR"),
    ("DIGITALVOICE", "C4FM"),
    ("DIGITALVOICE", "DMR"),
    ("DIGITALVOICE", "DSTAR"),
    ("DYNAMIC", "VARA HF"),
    ("DYNAMIC", "VARA SATELLITE"),
    ("DYNAMIC", "VARA FM 1200"),
    ("DYNAMIC", "VARA FM 9600"),
    ("DOMINO", "DOM-M"),
    ("DOMINO", "DOM4"),
    ("DOMINO", "DOM5"),
    ("DOMINO", "DOM8"),
    ("DOMINO", "DOM11"),
    ("DOMINO", "DOM22"),
    ("DOMINO", "DOM44"),
    ("DOMINO", "DOM88"),
    ("HELL", "HELLX5"),
    ("HELL", "HELLX9"),
    ("HELL", "SLOWHELL"),
    ("MFSK", "FST4"),
    ("MFSK", "FST4W"),
    ("MFSK", "JTMS"),
    ("MFSK", "Q65"),
    ("PSK", "8PSK125"),
    ("PSK", "8PSK125F"),
    ("PSK", "8PSK125FL"),
    ("PSK", "8PSK250"),
    ("PSK", "8PSK250F"),
    ("PSK", "8PSK250FL"),
    ("PSK", "8PSK500"),
    ("PSK", "8PSK500F"),
    ("PSK", "8PSK1000"),
    ("PSK", "8PSK1000F"),
    ("PSK", "8PSK1200F"),
    ("PSK", "PSK63F"),
    ("PSK", "PSK63RC4"),
    ("PSK", "PSK63RC5"),
    ("PSK", "PSK63RC10"),
    ("PSK", "PSK63RC20"),
    ("PSK", "PSK63RC32"),
    ("PSK", "PSK125C12"),
    ("PSK", "PSK125R"),
    ("PSK", "PSK125RC10"),
    ("PSK", "PSK125RC12"),
    ("PSK", "PSK125RC16"),
    ("PSK", "PSK125RC4"),
    ("PSK", "PSK125RC5"),
    ("PSK", "PSK250C6"),
    ("PSK", "PSK250R"),
    ("PSK", "PSK250RC2"),
    ("PSK", "PSK250RC3"),
    ("PSK", "PSK250RC5"),
    ("PSK", "PSK250RC6"),
    ("PSK", "PSK250RC7"),
    ("PSK", "PSK500C2"),
    ("PSK", "PSK500C4"),
    ("PSK", "PSK500R"),
    ("PSK", "PSK500RC2"),
    ("PSK", "PSK500RC3"),
    ("PSK", "PSK500RC4"),
    ("PSK", "PSK800C2"),
    ("PSK", "PSK800RC2"),
    ("PSK", "PSK1000C2"),
    ("PSK", "PSK1000R"),
    ("PSK", "PSK1000RC2"),
    ("THOR", "THOR-M"),
    ("THOR", "THOR4"),
    ("THOR", "THOR5"),
    ("THOR", "THOR8"),
    ("THOR", "THOR11"),
    ("THOR", "THOR16"),
    ("THOR", "THOR22"),
    ("THOR", "THOR25X4"),
    ("THOR", "THOR50X1"),
    ("THOR", "THOR50X2"),
    ("THOR", "THOR100"),
    ("THRB", "THRBX1"),
    ("THRB", "THRBX2"),
    ("THRB", "THRBX4"),
    ("THRB", "THROB1"),
    ("THRB", "THROB2"),
    ("THRB", "THROB4"),
    ("TOR", "NAVTEX"),
    ("TOR", "SITORB"),
    ("DIGITALVOICE", "FREEDV"),
    ("DIGITALVOICE", "M17"),
    ("FSK", "SCAMP_FAST"),
    ("FSK", "SCAMP_SLOW"),
    ("FSK", "SCAMP_VSLOW"),
    ("MTONE", "SCAMP_OO"),
    ("MTONE", "SCAMP_OO_SLW"),
    ("MFSK", "FT2"),
    ("MFSK", "JTTY"),
];

/// A submode's ADIF mode ("FT4" → "MFSK"), or None for a name that isn't a submode.
pub fn mode_of_submode(name: &str) -> Option<&'static str> {
    let n = name.trim().to_ascii_uppercase();
    ADIF_SUBMODES.iter().rev().find(|(_, s)| *s == n).map(|(m, _)| *m)
}

/// The mode LoTW files a QSO under, from its ADIF mode and submode (both in capitals): what TQSL sends.
pub fn lotw_mode(mode: &str, submode: &str) -> String {
    let m = match mode {
        "PKT" => "PACKET",
        "MFSK" => match submode {
            "FT4" | "FST4" | "MFSK16" | "MFSK8" | "Q65" => submode,
            _ => "DATA",
        },
        "PSK" => match submode {
            "PSK31" | "BPSK31" | "QPSK31" => "PSK31",
            "PSK63" | "BPSK63" | "QPSK63" => "PSK63",
            "PSK125" | "BPSK125" | "QPSK125" => "PSK125",
            "FSK31" | "PSK10" | "PSK63F" | "PSKFEC31" | "PSK2K" => submode,
            "PSKAM10" | "PSKAM31" | "PSKAM50" => "PSKAM",
            _ => "DATA",
        },
        "JT65" => "JT65",
        "JT4" => "JT4",
        // (JT9G is its own: as TQSL's table has it)
        "JT9" => {
            if submode == "JT9G" {
                "JT9G"
            } else {
                "JT9"
            }
        }
        "QRA64" => "QRA64",
        "ISCAT" => "ISCAT",
        "OLIVIA" => "OLIVIA",
        "OPERA" => "OPERA",
        "ROS" => "ROS",
        "HELL" => {
            if submode == "HFSK" {
                "HFSK"
            } else {
                "HELL"
            }
        }
        "DOMINO" => "DOMINO",
        "CHIP" => "CHIP",
        "PAC" => "PACTOR",
        "PAX" => "PAX",
        "TOR" => {
            if submode == "GTOR" {
                "GTOR"
            } else {
                "AMTOR"
            }
        }
        "THRB" => "THROB",
        "SSB" => "SSB",
        "RTTY" => "RTTY",
        "CW" => "CW",
        "CLO" => "CLOVER",
        "V4" => "DATA",
        other => other,
    };
    m.to_string()
}

/// The modes a confirmation's mode is looked for under (LoTW has said FT4 as MODE, and as MFSK).
fn lookup_modes(mode: &str) -> Vec<String> {
    let mut v = vec![mode.to_string()];
    match mode {
        "MFSK" => v.push("FT4".into()),
        "FT4" => v.push("MFSK".into()),
        _ => {}
    }
    v
}

/// The modes a logged QSO is found under: its own, LoTW's for it, and FT4's other name.
fn logged_mode_keys(mode: &str, submode: &str) -> Vec<String> {
    let mut v = vec![mode.to_string()];
    let lotw = lotw_mode(mode, submode);
    if !lotw.is_empty() && lotw != mode {
        v.push(lotw);
    }
    if mode == "MFSK" && submode == "FT4" {
        v.push("FT4".into());
    } else if mode == "FT4" {
        v.push("MFSK".into());
    }
    let mut seen = HashSet::new();
    v.retain(|m| seen.insert(m.clone()));
    v
}

// ---------------------------------------------------------------------------------------------------------------
// Counties (county-line QSOs: one minute, two counties, two QSOs)

pub mod county {
    /// A county as compared: capitals, letters and digits only, "STATE,NAME" (a trailing COUNTY, PARISH, BOROUGH,
    /// MUNICIPALITY or CENSUS AREA dropped from the name); "" for none.
    pub fn key(value: &str) -> String {
        let v = value.trim().to_ascii_uppercase();
        if v.is_empty() || v == "," {
            return String::new();
        }
        let alnum = |s: &str| s.chars().filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit()).collect::<String>();
        let (state, name) = match v.find(',') {
            Some(i) => (alnum(&v[..i]), &v[i + 1..]),
            None => (String::new(), v.as_str()),
        };
        let mut name = alnum(name);
        for suffix in ["CENSUSAREA", "MUNICIPALITY", "BOROUGH", "PARISH", "COUNTY"] {
            if name.ends_with(suffix) {
                name.truncate(name.len() - suffix.len());
                break;
            }
        }
        if name.is_empty() {
            return String::new();
        }
        if state.is_empty() { name } else { format!("{state},{name}") }
    }

    /// Two counties that are both named and aren't the same (a blank one differs from none).
    pub fn differs(a: &str, b: &str) -> bool {
        let (a, b) = (key(a), key(b));
        if a.is_empty() || b.is_empty() || a == b {
            return false;
        }
        let (sa, sb) = (a.contains(','), b.contains(','));
        if sa != sb {
            let name = |k: &str| k.find(',').map_or(k.to_string(), |i| k[i + 1..].to_string());
            if name(&a) == name(&b) {
                return false;
            }
        }
        true
    }

    /// Of the QSOs a confirmation fits (`rows`: id and county, in order), the one it is for: with no county
    /// given, the first; else the first with that county, else the first with none, else the only one; None
    /// when several already have other counties (a county-line partner left alone).
    pub fn pick_match(rows: &[(i64, String)], cnty: &str) -> Option<i64> {
        let first = rows.first()?;
        if key(cnty).is_empty() {
            return Some(first.0);
        }
        let mut blank = None;
        for (id, have) in rows {
            if !key(have).is_empty() && !differs(have, cnty) {
                return Some(*id);
            }
            if blank.is_none() && key(have).is_empty() {
                blank = Some(*id);
            }
        }
        if blank.is_some() {
            return blank;
        }
        if rows.len() == 1 { Some(first.0) } else { None }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Regions: LoTW's location fields as a state

/// A confirmation's state: its STATE, else one of LoTW's region fields for its DXCC entity (Australia's state,
/// Åland's kunta, Russia's oblast, Canada's province, the USA's state), as logs write them.
pub fn lotw_state(r: &Fields) -> String {
    let g = |k: &str| r.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
    let state = g("STATE");
    if !state.is_empty() {
        return state;
    }
    let dxcc = r.get("DXCC").cloned().unwrap_or_default();
    match dxcc.as_str() {
        "150" if !g("AU_STATE").is_empty() => g("AU_STATE").to_ascii_uppercase(),
        "5" if !g("FI_KUNTA").is_empty() => {
            let k = g("FI_KUNTA");
            if k.bytes().all(|b| b.is_ascii_digit()) { format!("{k:0>3}") } else { k }
        }
        "15" | "54" if !g("RU_OBLAST").is_empty() => {
            let o = g("RU_OBLAST").to_ascii_uppercase();
            // (TQSL's oblast codes that logs, and the RDA award, write otherwise)
            let map: &[(&str, &str)] =
                if dxcc == "15" { &[("EV", "EW"), ("YN", "JN"), ("KY", "KJ")] } else { &[("CN", "CC"), ("YR", "JA")] };
            map.iter().find(|(_, lotw)| *lotw == o).map_or(o.clone(), |(ours, _)| ours.to_string())
        }
        "1" if !g("CA_PROVINCE").is_empty() => match g("CA_PROVINCE").to_ascii_uppercase().as_str() {
            "PQ" => "QC".into(),
            "NF" => "NL".into(),
            p => p.to_string(),
        },
        "291" | "6" | "110" if !g("US_STATE").is_empty() => g("US_STATE").to_ascii_uppercase(),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Locators

/// A locator's middle (latitude, longitude): 4, 6, 8 or 10 characters (a shorter one's middle subsquare taken);
/// two locators (a VUCC line: "FN31,FN32") their middle, four (a corner) theirs. None: not a locator.
pub fn locator_latlon(s: &str) -> Option<(f64, f64)> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let commas = s.matches(',').count();
    // (a part that isn't a locator counts as 0°, 0°)
    let part = |g: &str| locator_latlon(g).unwrap_or((0.0, 0.0));
    let round1 = |x: f64| (x * 10.0).round() / 10.0;
    if commas == 3 {
        let g: Vec<&str> = s.split(',').collect();
        if g.iter().any(|x| x.len() != g[0].len()) {
            return None;
        }
        let (mut lat, mut lon) = (0.0, 0.0);
        for x in &g {
            let p = part(x);
            lat += p.0;
            lon += p.1;
        }
        return Some(((lat / 4.0).round(), (lon / 4.0).round()));
    }
    if commas == 1 {
        let g: Vec<&str> = s.split(',').collect();
        if g[0].len() != g[1].len() {
            return None;
        }
        let (a, b) = (part(g[0]), part(g[1]));
        let lat = if a.0 != b.0 { round1((a.0 + b.0) / 2.0) } else { round1(a.0) };
        let lon = if a.1 != b.1 { ((a.1 + b.1) / 2.0).round() } else { a.1.round() };
        return Some((lat, lon));
    }
    if commas > 0 {
        return None;
    }
    if !s.len().is_multiple_of(2) || s.len() > 10 {
        // (as the original: an odd or long one is 0°, 0°)
        return Some((0.0, 0.0));
    }
    // (padded to 10 with the middle of each pair after it: "IO86" is IO86LL55LL)
    let mut q = s.to_ascii_uppercase();
    if q.len() == 4 {
        q.push_str("LL");
    }
    if q.len() == 6 {
        q.push_str("55");
    }
    if q.len() == 8 {
        q.push_str("LL");
    }
    let b = q.as_bytes();
    if b.len() != 10 {
        return None;
    }
    let ok = |i: usize, lo: u8, hi: u8| b[i] >= lo && b[i] <= hi;
    if !(ok(0, b'A', b'R')
        && ok(1, b'A', b'R')
        && ok(2, b'0', b'9')
        && ok(3, b'0', b'9')
        && ok(4, b'A', b'X')
        && ok(5, b'A', b'X'))
        || !(ok(6, b'0', b'9') && ok(7, b'0', b'9') && ok(8, b'A', b'X') && ok(9, b'A', b'X'))
    {
        return None;
    }
    let v = |i: usize, base: u8| (b[i] - base) as f64;
    let lon =
        v(0, b'A') * 20.0 + v(2, b'0') * 2.0 + v(4, b'A') / 12.0 + v(6, b'0') / 120.0 + v(8, b'A') / 2880.0 - 180.0;
    let lat = v(1, b'A') * 10.0 + v(3, b'0') + v(5, b'A') / 24.0 + v(7, b'0') / 240.0 + v(9, b'A') / 5760.0 - 90.0;
    Some((lat, lon))
}

/// The distance between two locators' middles, km to 0.1 (ADIF's DISTANCE); None if either isn't a locator.
pub fn distance_km(a: &str, b: &str) -> Option<f64> {
    let (p, q) = (locator_latlon(a)?, locator_latlon(b)?);
    let theta = p.1 - q.1;
    let d = p.0.to_radians().sin() * q.0.to_radians().sin()
        + p.0.to_radians().cos() * q.0.to_radians().cos() * theta.to_radians().cos();
    // (a hair over 1 for one place twice: 0 km, not NaN)
    let d = d.clamp(-1.0, 1.0).acos().to_degrees() * 60.0 * 1.1515 * 1.609344;
    Some((d * 10.0).round() / 10.0)
}

/// A distance as ADIF's DISTANCE is written: "1234.5", "1234".
fn distance_text(km: f64) -> String {
    if km.fract() == 0.0 { format!("{}", km as i64) } else { format!("{km:.1}") }
}

/// Whether LoTW's locator goes on a QSO logged with `logged`: when there's none, or LoTW's is the same square
/// more precisely ("IO86" logged, "IO86ha" confirmed).
pub fn grid_applies(logged: &str, incoming: &str) -> bool {
    let (l, i) = (logged.trim().to_ascii_uppercase(), incoming.trim().to_ascii_uppercase());
    if i.is_empty() {
        return false;
    }
    if l.is_empty() {
        return true;
    }
    i.len() > l.len() && i.starts_with(&l)
}

// ---------------------------------------------------------------------------------------------------------------
// A LoTW report

/// LoTW's report begins with this; anything else (a login page, an error) isn't one.
pub const LOTW_REPORT_HEAD: &str = "ARRL Logbook of the World Status Report";

/// What LoTW answered: a report, or why not. `Auth`: the login was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum ReportCheck {
    Ok,
    Auth,
    Other(String),
}

/// A downloaded answer checked: a report, a refused login, or something else (what it says, briefly).
pub fn lotw_report_check(body: &str) -> ReportCheck {
    if body.starts_with(LOTW_REPORT_HEAD) {
        return ReportCheck::Ok;
    }
    if lotw_auth_failure(body) {
        return ReportCheck::Auth;
    }
    let hint = lotw_failure_hint(body);
    ReportCheck::Other(if hint.is_empty() {
        "the service may be down, or the username and password are wrong".into()
    } else {
        hint
    })
}

/// Whether an answer is LoTW refusing the login.
pub fn lotw_auth_failure(body: &str) -> bool {
    let head = head_bytes(body, 512).to_ascii_lowercase();
    head.contains("username/password incorrect")
        || head.contains("password incorrect")
        || head.contains("invalid login")
}

/// What an answer that isn't a report says, as one short line ("" for a report, or nothing).
pub fn lotw_failure_hint(body: &str) -> String {
    let raw = head_bytes(body, 512);
    if raw.is_empty() || raw.starts_with(LOTW_REPORT_HEAD) {
        return String::new();
    }
    let mut text = String::new();
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text: String =
        text.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| (' '..='~').contains(c)).collect();
    if text.len() > 160 { format!("{}...", &text[..157]) } else { text }
}

fn head_bytes(s: &str, n: usize) -> &str {
    let mut k = n.min(s.len());
    while !s.is_char_boundary(k) {
        k -= 1;
    }
    &s[..k]
}

/// Where the next download starts: when LoTW made this report (its "Generated at" line, UTC) less an hour, for
/// confirmations it was still saving then ("YYYY-MM-DD HH:MM:SS"); None if it doesn't say.
pub fn lotw_next_since(body: &str) -> Option<String> {
    let head = head_bytes(body, 200);
    let line = head.lines().find_map(|l| l.trim_end().strip_prefix("Generated at "))?;
    let line = line.trim();
    let b = line.as_bytes();
    if b.len() != 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b' ' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let date = format!("{}{}{}", &line[..4], &line[5..7], &line[8..10]);
    let time = format!("{}{}{}", &line[11..13], &line[14..16], &line[17..19]);
    let ms = adif::when(&date, &time)? - 3_600_000;
    Some(since_text(ms))
}

/// UTC ms as LoTW's qso_qslsince takes it: "YYYY-MM-DD HH:MM:SS".
pub fn since_text(ms: i64) -> String {
    let (d, t) = adif::date_time(ms);
    format!("{}-{}-{} {}:{}:{}", &d[..4], &d[4..6], &d[6..], &t[..2], &t[2..4], &t[4..])
}

/// A confirmation from a report, as matched.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Confirmation {
    pub call: String,
    pub band: String,
    pub mode: String,
    pub station: String,
    /// The QSO's start, to the minute (UTC s).
    pub time_s: i64,
    /// LoTW's date for it (ADIF's YYYYMMDD, as LoTW gave it).
    pub qsl_date: String,
    /// "Y" for a confirmation.
    pub qsl_rcvd: String,
    pub state: String,
    pub gridsquare: String,
    pub vucc_grids: String,
    pub iota: String,
    pub cnty: String,
    pub cqz: String,
    pub ituz: String,
}

/// A report's records as confirmations: those with a call, date and time; the rest skipped (None, in place, so
/// a confirmation keeps its record's number).
pub fn lotw_confirmations(records: &[Fields]) -> Vec<Option<Confirmation>> {
    records
        .iter()
        .map(|r| {
            let g = |k: &str| r.get(k).cloned().unwrap_or_default();
            let (call, date, time) = (g("CALL"), g("QSO_DATE"), g("TIME_ON"));
            if call.is_empty() || date.is_empty() || time.is_empty() {
                return None;
            }
            let t = time.trim();
            let time_s = adif::when(date.trim(), t.get(..4).unwrap_or(t)).map(|ms| ms / 1000)?;
            let qsl_rcvd = if r.get("QSL_RCVD").is_some_and(|v| v == "Y") { "Y".to_string() } else { g("QSL_RCVD") };
            let raw_mode = g("MODE").trim().to_ascii_uppercase();
            let mode = mode_of_submode(&raw_mode).map_or(raw_mode, str::to_string);
            Some(Confirmation {
                call: call.trim().to_ascii_uppercase(),
                band: g("BAND").trim().to_ascii_lowercase(),
                mode,
                station: g("STATION_CALLSIGN").trim().to_ascii_uppercase(),
                time_s,
                qsl_date: g("QSLRDATE").trim().to_string(),
                qsl_rcvd,
                state: lotw_state(r),
                gridsquare: g("GRIDSQUARE"),
                vucc_grids: g("VUCC_GRIDS"),
                iota: g("IOTA"),
                cnty: g("CNTY"),
                cqz: g("CQZ"),
                ituz: g("ITUZ"),
            })
        })
        .collect()
}

/// A logged QSO as the matching sees it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Logged {
    pub id: i64,
    pub call: String,
    /// Lower case.
    pub band: String,
    /// ADIF's MODE and SUBMODE, in capitals.
    pub mode: String,
    pub submode: String,
    /// Its STATION_CALLSIGN (else its logbook's), in capitals.
    pub station: String,
    /// Its start (UTC s).
    pub time_s: i64,
    pub cnty: String,
}

impl Logged {
    pub fn of(id: i64, start_ms: i64, band: &str, f: &Fields, book_call: &str) -> Logged {
        let g = |k: &str| f.get(k).map(|v| v.trim().to_ascii_uppercase()).unwrap_or_default();
        let station = Some(g("STATION_CALLSIGN"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| book_call.trim().to_ascii_uppercase());
        Logged {
            id,
            call: g("CALL"),
            band: band.trim().to_ascii_lowercase(),
            mode: g("MODE"),
            submode: g("SUBMODE"),
            station,
            time_s: start_ms.div_euclid(1000),
            cnty: f.get("CNTY").cloned().unwrap_or_default(),
        }
    }
}

/// Each confirmation's logged QSO (its index → the QSO's id), for those that have one.
pub fn match_lotw(confirmations: &[Option<Confirmation>], logged: &[Logged]) -> HashMap<usize, i64> {
    let mut buckets: HashMap<String, Vec<&Logged>> = HashMap::new();
    let mut data: HashMap<String, Vec<&Logged>> = HashMap::new();
    for q in logged {
        for m in logged_mode_keys(&q.mode, &q.submode) {
            buckets.entry(format!("{}|{}|{m}|{}", q.call, q.band, q.station)).or_default().push(q);
        }
        if lotw_mode(&q.mode, &q.submode) == "DATA" {
            data.entry(format!("{}|{}|{}", q.call, q.band, q.station)).or_default().push(q);
        }
    }
    let mut claimed: HashSet<i64> = HashSet::new();
    let mut out = HashMap::new();
    for (i, c) in confirmations.iter().enumerate() {
        let Some(c) = c else { continue };
        if c.call.is_empty() || c.band.is_empty() || c.mode.is_empty() || c.station.is_empty() {
            continue;
        }
        let data_key = format!("{}|{}|{}", c.call, c.band, c.station);
        let mut lists: Vec<&Vec<&Logged>> = Vec::new();
        match data.get(&data_key) {
            Some(l) if c.mode == "DATA" => lists.push(l),
            _ => {
                for m in lookup_modes(&c.mode) {
                    if let Some(l) = buckets.get(&format!("{}|{}|{m}|{}", c.call, c.band, c.station)) {
                        lists.push(l);
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        let mut cands: Vec<&Logged> = Vec::new();
        for l in lists {
            for q in l {
                if claimed.contains(&q.id) || seen.contains(&q.id) {
                    continue;
                }
                if q.time_s < c.time_s - 900 || q.time_s > c.time_s + 900 {
                    continue;
                }
                seen.insert(q.id);
                cands.push(q);
            }
        }
        cands.sort_by_key(|q| ((q.time_s - c.time_s).abs(), q.id));
        let rows: Vec<(i64, String)> = cands.iter().map(|q| (q.id, q.cnty.clone())).collect();
        if let Some(id) = county::pick_match(&rows, &c.cnty) {
            claimed.insert(id);
            out.insert(i, id);
        }
    }
    out
}

/// What a confirmation did to a QSO.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Applied {
    /// Anything written.
    pub updated: bool,
    pub grid: bool,
    pub county: bool,
}

/// A confirmation put on a QSO's fields (`station_grid`: the station's locator, for the distance).
pub fn apply_lotw(f: &mut Fields, c: &Confirmation, station_grid: &str) -> Applied {
    let get = |f: &Fields, k: &str| f.get(k).cloned().unwrap_or_default();
    let incoming_cnty = c.cnty.trim().to_string();
    let write_cnty = !incoming_cnty.is_empty() && county::key(&get(f, "CNTY")).is_empty();
    let already = get(f, "LOTW_QSL_RCVD") == c.qsl_rcvd;
    let mut a = Applied::default();
    if already && !write_cnty {
        return a;
    }
    let set = |f: &mut Fields, k: &str, v: &str| {
        f.insert(k.to_string(), v.to_string());
    };
    if !already {
        set(f, "LOTW_QSLRDATE", &c.qsl_date);
        set(f, "LOTW_QSL_RCVD", &c.qsl_rcvd);
        set(f, "LOTW_QSL_SENT", "Y");
        // (the zones as numbers, as the reference's integer columns keep them: "05" is 5)
        let zone = |z: &str| z.trim().parse::<u32>().map(|n| n.to_string()).unwrap_or_else(|_| z.to_string());
        for (k, v) in
            [("STATE", c.state.clone()), ("IOTA", c.iota.clone()), ("CQZ", zone(&c.cqz)), ("ITUZ", zone(&c.ituz))]
        {
            if !v.is_empty() {
                set(f, k, &v);
            }
        }
    }
    if write_cnty {
        set(f, "CNTY", &incoming_cnty);
        a.county = true;
        if already && !c.state.is_empty() && get(f, "STATE").trim().is_empty() {
            set(f, "STATE", &c.state);
        }
    }
    a.updated = true;
    if !already && (!c.gridsquare.is_empty() || !c.vucc_grids.is_empty()) {
        if !c.gridsquare.is_empty() {
            if grid_applies(&get(f, "GRIDSQUARE"), &c.gridsquare) {
                set(f, "GRIDSQUARE", &c.gridsquare);
                // (a locator of either end not one: 0, as the reference writes)
                set(f, "DISTANCE", &distance_text(distance_km(station_grid, &c.gridsquare).unwrap_or(0.0)));
                a.grid = true;
            }
        } else {
            set(f, "VUCC_GRIDS", &c.vucc_grids);
            set(f, "DISTANCE", &distance_text(distance_km(station_grid, &c.vucc_grids).unwrap_or(0.0)));
            a.grid = true;
        }
    }
    a
}

/// A report read and put on the log: how it went.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Summary {
    /// Confirmations in the report (with a call, date and time).
    pub confirmations: usize,
    pub found: usize,
    pub updated: usize,
    pub grids: usize,
    pub counties: usize,
    pub not_matched: usize,
    /// QSOs changed (for the pages to read again).
    #[serde(skip)]
    pub changed: Vec<i64>,
}

impl Summary {
    /// As one line: "Found: 12 QSOs, Updated: 3 QSOs, ...".
    pub fn line(&self) -> String {
        if self.found > 0 {
            format!(
                "Found: {} QSOs, Updated: {} QSOs, Already confirmed: {} QSOs, Gridsquares updated: {}, Counties updated: {}, Not matched: {}",
                self.found,
                self.updated,
                self.found.saturating_sub(self.updated),
                self.grids,
                self.counties,
                self.not_matched
            )
        } else if self.confirmations > 0 {
            format!("Found: 0 QSOs, Not matched: {}", self.not_matched)
        } else {
            "No updates".into()
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// In the database

/// A service's downloads for one login (LoTW's website login): where the next starts and how the last went.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct DownloadState {
    pub service: String,
    pub login: String,
    /// Where the next scheduled download starts (UTC "YYYY-MM-DD HH:MM:SS"; "" from the log's newest).
    pub since: String,
    pub last_run_ms: i64,
    pub last_ok_ms: i64,
    /// The last one's result ("Found: ...").
    pub result: String,
    pub error: String,
    /// Why it's stopped (the login refused): until the password is changed, or a download is asked for.
    pub held: String,
    #[serde(skip)]
    pub held_for: String,
}

impl Db {
    pub(crate) fn confirm_schema(c: &rusqlite::Connection) -> rusqlite::Result<()> {
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS log_downloads (
                 service TEXT NOT NULL, login TEXT NOT NULL, since TEXT NOT NULL DEFAULT '',
                 last_run_ms INTEGER NOT NULL DEFAULT 0, last_ok_ms INTEGER NOT NULL DEFAULT 0,
                 result TEXT NOT NULL DEFAULT '', error TEXT NOT NULL DEFAULT '',
                 held TEXT NOT NULL DEFAULT '', held_for TEXT NOT NULL DEFAULT '',
                 PRIMARY KEY (service, login));",
        )?;
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS log_unmatched (
                 service TEXT NOT NULL, call TEXT NOT NULL, station TEXT NOT NULL, band TEXT NOT NULL, mode TEXT NOT NULL,
                 time_s INTEGER NOT NULL, seen_ms INTEGER NOT NULL,
                 PRIMARY KEY (service, call, station, band, mode, time_s)) WITHOUT ROWID;",
        )?;
        Self::lotw_schema(c)?;
        Self::refdir_schema(c)
    }

    /// The confirmations that came for a call in the log and fitted none of its QSOs, latest first: what a QSO that
    /// isn't confirmed is held against, to say what differs.
    pub fn log_unmatched(&self) -> Vec<Unmatched> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(
                "SELECT service, call, station, band, mode, time_s FROM log_unmatched ORDER BY time_s DESC LIMIT 20000",
            )?;
            s.query_map([], |r| {
                Ok(Unmatched {
                    service: r.get(0)?,
                    call: r.get(1)?,
                    station: r.get(2)?,
                    band: r.get(3)?,
                    mode: r.get(4)?,
                    time_s: r.get(5)?,
                })
            })?
            .collect()
        })();
        Self::report("reading the unmatched confirmations", r).unwrap_or_default()
    }

    pub fn download_state(&self, service: &str, login: &str) -> DownloadState {
        let login = login.trim().to_ascii_lowercase();
        let c = self.c.lock();
        let r = c
            .query_row(
                "SELECT since, last_run_ms, last_ok_ms, result, error, held, held_for FROM log_downloads WHERE service = ?1 AND login = ?2",
                params![service, login],
                |r| {
                    Ok(DownloadState {
                        service: service.into(),
                        login: login.clone(),
                        since: r.get(0)?,
                        last_run_ms: r.get(1)?,
                        last_ok_ms: r.get(2)?,
                        result: r.get(3)?,
                        error: r.get(4)?,
                        held: r.get(5)?,
                        held_for: r.get(6)?,
                    })
                },
            )
            .optional();
        Self::report("reading a download's state", r).flatten().unwrap_or(DownloadState {
            service: service.into(),
            login,
            ..Default::default()
        })
    }

    pub fn download_state_save(&self, s: &DownloadState) {
        let c = self.c.lock();
        let r = c.execute(
            "INSERT INTO log_downloads (service, login, since, last_run_ms, last_ok_ms, result, error, held, held_for)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (service, login) DO UPDATE SET since = excluded.since, last_run_ms = excluded.last_run_ms,
               last_ok_ms = excluded.last_ok_ms, result = excluded.result, error = excluded.error, held = excluded.held,
               held_for = excluded.held_for",
            params![
                s.service,
                s.login.trim().to_ascii_lowercase(),
                s.since,
                s.last_run_ms,
                s.last_ok_ms,
                s.result,
                s.error,
                s.held,
                s.held_for
            ],
        );
        Self::report("saving a download's state", r);
    }

    /// The newest LoTW confirmation date on the QSOs of these station callsigns ("YYYY-MM-DD"; "1970-01-01" for
    /// none): where a download starts that has no later place saved.
    pub fn lotw_last_qsl_date(&self, calls: &[String]) -> String {
        let calls: HashSet<String> = calls.iter().map(|c| c.trim().to_ascii_uppercase()).collect();
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(
                "SELECT UPPER(TRIM(COALESCE(NULLIF(TRIM(json_extract(q.fields, '$.STATION_CALLSIGN')), ''), b.station_call))),
                        json_extract(q.fields, '$.LOTW_QSLRDATE')
                 FROM qso_log q JOIN logbooks b ON b.id = q.book WHERE json_extract(q.fields, '$.LOTW_QSLRDATE') IS NOT NULL",
            )?;
            s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, rusqlite::types::Value>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })();
        let mut best = String::new();
        for (call, d) in Self::report("reading LoTW dates", r).unwrap_or_default() {
            let d = match d {
                rusqlite::types::Value::Text(t) => t,
                rusqlite::types::Value::Integer(i) => i.to_string(),
                _ => continue,
            };
            let d: String = d.chars().filter(char::is_ascii_digit).take(8).collect();
            if d.len() == 8 && calls.contains(&call) && d > best {
                best = d;
            }
        }
        if best.is_empty() { "1970-01-01".into() } else { format!("{}-{}-{}", &best[..4], &best[4..6], &best[6..]) }
    }

    /// A LoTW report's records put on the logged QSOs (every logbook's): matched, and each QSO it confirms
    /// changed, in one transaction.
    pub fn lotw_confirm(&self, records: &[Fields]) -> Result<Summary, String> {
        let confs = lotw_confirmations(records);
        let mut sum = Summary { confirmations: confs.iter().flatten().count(), ..Default::default() };
        let calls: Vec<String> =
            confs.iter().flatten().map(|c| c.call.clone()).collect::<HashSet<_>>().into_iter().collect();
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        // (the QSOs with those calls, each with its fields, sync and its logbook's callsign and locator)
        let mut rows: HashMap<i64, (i64, Fields, String, i64, String)> = HashMap::new();
        let mut logged = Vec::new();
        for chunk in calls.chunks(400) {
            let marks = (1..=chunk.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
            let mut s = t
                .prepare(&format!(
                    "SELECT q.id, q.book, q.start_ms, q.band, q.fields, q.sync, q.updated_ms, b.station_call, b.my_grid
                     FROM qso_log q JOIN logbooks b ON b.id = q.book WHERE q.call IN ({marks})"
                ))
                .map_err(|e| e.to_string())?;
            let found = s
                .query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, String>(8)?,
                    ))
                })
                .map_err(|e| e.to_string())?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|e| e.to_string())?;
            for (id, book, start, band, fj, sync, updated, call, grid) in found {
                let f: Fields = serde_json::from_str(&fj).unwrap_or_default();
                logged.push(Logged::of(id, start, &band, &f, &call));
                // (the distance from the station's locator: the logbook's, as the reference measures from its
                // station location's; one without, the QSO's own MY_GRIDSQUARE, which is then the station's)
                let my = Some(grid)
                    .filter(|g| !g.trim().is_empty())
                    .unwrap_or_else(|| f.get("MY_GRIDSQUARE").cloned().unwrap_or_default());
                rows.insert(id, (book, f, sync, updated, my));
            }
        }
        logged.sort_by_key(|q| q.id);
        let matches = match_lotw(&confs, &logged);
        sum.found = matches.len();
        sum.not_matched = sum.confirmations - sum.found;
        let all: Vec<(Unmatched, bool)> = confs
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let c = c.as_ref().filter(|c| c.qsl_rcvd == "Y")?;
                let u = Unmatched {
                    service: "lotw".into(),
                    call: c.call.clone(),
                    station: c.station.clone(),
                    band: c.band.clone(),
                    mode: c.mode.clone(),
                    time_s: c.time_s,
                };
                Some((u, matches.contains_key(&i)))
            })
            .collect();
        keep_unmatched(&t, &all, &logged).map_err(|e| e.to_string())?;
        let now = now_ms();
        let mut order: Vec<(&usize, &i64)> = matches.iter().collect();
        order.sort();
        for (i, id) in order {
            let Some(conf) = confs[*i].as_ref() else { continue };
            let Some((book, old, sync, updated, my_grid)) = rows.get(id) else {
                continue;
            };
            let mut f = old.clone();
            let a = apply_lotw(&mut f, conf, my_grid);
            if !a.updated {
                continue;
            }
            sum.updated += 1;
            sum.grids += a.grid as usize;
            sum.counties += a.county as usize;
            let mut sync: Map<String, Value> = serde_json::from_str(sync).unwrap_or_default();
            let when = now.max(updated + 1);
            let services = upload::services_in(&t, *book).map_err(|e| e.to_string())?;
            upload::on_update(&t, &services, *id, old, &mut f, &mut sync, when, false).map_err(|e| e.to_string())?;
            t.execute(
                "UPDATE qso_log SET fields = ?2, sync = ?3, updated_ms = ?4 WHERE id = ?1",
                params![id, serde_json::to_string(&f).unwrap_or_default(), Value::Object(sync).to_string(), when],
            )
            .map_err(|e| e.to_string())?;
            sum.changed.push(*id);
        }
        t.commit().map_err(|e| e.to_string())?;
        Ok(sum)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The other services: eQSL's inbox, QRZ.com's logbook, Club Log's matches. Each is matched against the QSOs of the
// logbooks that use the account (`books`), and written straight to them: a confirmation from one of these isn't a
// change the other services need to be sent.

/// A logged QSO of the given logbooks, with its fields, for the services below.
struct Row {
    id: i64,
    logged: Logged,
    fields: Fields,
    updated_ms: i64,
}

/// The QSOs of `books` worked with any of `calls` (all of them, if `calls` is None).
fn rows_of(t: &rusqlite::Transaction, books: &[i64], calls: Option<&[String]>) -> Result<Vec<Row>, String> {
    let mut out = Vec::new();
    if books.is_empty() {
        return Ok(out);
    }
    let blist = books.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let chunks: Vec<Vec<String>> = match calls {
        Some(c) => c.chunks(400).map(<[String]>::to_vec).collect(),
        None => vec![Vec::new()],
    };
    for chunk in chunks {
        if calls.is_some() && chunk.is_empty() {
            continue;
        }
        let filter = if calls.is_some() {
            format!(" AND q.call IN ({})", (1..=chunk.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(","))
        } else {
            String::new()
        };
        let mut s = t
            .prepare(&format!(
                "SELECT q.id, q.start_ms, q.band, q.fields, q.updated_ms, b.station_call FROM qso_log q JOIN logbooks b ON b.id = q.book
                 WHERE q.book IN ({blist}){filter} ORDER BY q.id"
            ))
            .map_err(|e| e.to_string())?;
        let found = s
            .query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        for (id, start, band, fj, updated_ms, call) in found {
            let fields: Fields = serde_json::from_str(&fj).unwrap_or_default();
            out.push(Row { id, logged: Logged::of(id, start, &band, &fields, &call), fields, updated_ms });
        }
    }
    out.sort_by_key(|r| r.id);
    Ok(out)
}

/// QSOs' fields written (each one's `updated_ms` moved on, for the pages).
fn write_rows(t: &rusqlite::Transaction, rows: &[(i64, &Fields, i64)]) -> Result<(), String> {
    let now = now_ms();
    for (id, f, updated) in rows {
        t.execute(
            "UPDATE qso_log SET fields = ?2, updated_ms = ?3 WHERE id = ?1",
            params![id, serde_json::to_string(f).unwrap_or_default(), now.max(updated + 1)],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Today (UTC) as ADIF's date.
fn today() -> String {
    adif::date_time(now_ms()).0
}

/// A record's start to the minute (UTC s), from QSO_DATE and TIME_ON's hours and minutes.
fn record_minute(r: &Fields) -> Option<i64> {
    let t = r.get("TIME_ON").map(|t| t.trim()).unwrap_or("");
    adif::when(r.get("QSO_DATE").map(|d| d.trim()).unwrap_or(""), t.get(..4).unwrap_or(t)).map(|ms| ms / 1000)
}

/// eQSL's inbox: a confirmation, as matched.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EqslConfirmation {
    pub call: String,
    pub band: String,
    /// The ADIF mode (a submode given: its mode).
    pub mode: String,
    pub time_s: i64,
}

/// eQSL's inbox records as confirmations: those that say they're one (EQSL_QSL_RCVD, or the QSL_SENT eQSL's
/// inbox marks the other station's card with), with a call, date and time.
pub fn eqsl_confirmations(records: &[Fields]) -> Vec<Option<EqslConfirmation>> {
    records
        .iter()
        .map(|r| {
            let g = |k: &str| r.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
            if g("EQSL_QSL_RCVD") != "Y" && g("QSL_SENT") != "Y" {
                return None;
            }
            let call = g("CALL").to_ascii_uppercase();
            if call.is_empty() {
                return None;
            }
            let raw = g("MODE").to_ascii_uppercase();
            Some(EqslConfirmation {
                call,
                band: g("BAND").to_ascii_lowercase(),
                mode: mode_of_submode(&raw).map_or(raw, str::to_string),
                time_s: record_minute(r)?,
            })
        })
        .collect()
}

/// The QSO an eQSL is for: the first logged (oldest id) with its call, band and mode, as `station`, within 15
/// minutes.
pub fn eqsl_match(c: &EqslConfirmation, logged: &[Logged], station: &str) -> Option<i64> {
    let station = station.trim().to_ascii_uppercase();
    logged
        .iter()
        .filter(|q| {
            q.call == c.call
                && q.station == station
                && q.band == c.band
                && q.mode == c.mode
                && (q.time_s - c.time_s).abs() <= 900
        })
        .map(|q| q.id)
        .min()
}

/// A confirmation that fitted no QSO of the log, though its call is in it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Unmatched {
    pub service: String,
    pub call: String,
    /// The callsign it was made with.
    pub station: String,
    pub band: String,
    pub mode: String,
    pub time_s: i64,
}

/// Those of a download kept (`matched`: whether each has its QSO, which takes it off the list): only ones for a call
/// worked within two days of them, as `station`.
fn keep_unmatched(t: &rusqlite::Transaction, all: &[(Unmatched, bool)], logged: &[Logged]) -> rusqlite::Result<()> {
    let now = now_ms();
    let mut worked: HashMap<&str, Vec<&Logged>> = HashMap::new();
    for q in logged {
        worked.entry(&q.call).or_default().push(q);
    }
    for (u, matched) in all {
        let near = worked
            .get(u.call.as_str())
            .is_some_and(|v| v.iter().any(|q| q.station == u.station && (q.time_s - u.time_s).abs() <= 2 * 86_400));
        if *matched {
            t.prepare_cached(
                "DELETE FROM log_unmatched WHERE service = ?1 AND call = ?2 AND station = ?3 AND band = ?4 AND mode = ?5 AND time_s = ?6",
            )?
            .execute(params![u.service, u.call, u.station, u.band, u.mode, u.time_s])?;
        } else if near {
            t.prepare_cached("INSERT OR REPLACE INTO log_unmatched VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?
                .execute(params![u.service, u.call, u.station, u.band, u.mode, u.time_s, now])?;
        }
    }
    Ok(())
}

/// How a download from one of the other services went.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Tally {
    pub records: usize,
    pub updated: usize,
    pub duplicates: usize,
    pub not_found: usize,
    pub line: String,
    #[serde(skip)]
    pub changed: Vec<i64>,
}

impl Db {
    /// The newest eQSL confirmation date on the QSOs of these logbooks (YYYYMMDD; 19700101 for none).
    pub fn eqsl_last_qsl_date(&self, books: &[i64]) -> String {
        self.newest_date(books, "EQSL_QSLRDATE", None).unwrap_or_else(|| "19700101".into())
    }

    /// The newest of a date field on the QSOs of these logbooks (YYYYMMDD), those with `only` (field, value).
    fn newest_date(&self, books: &[i64], field: &str, only: Option<(&str, &str)>) -> Option<String> {
        if books.is_empty() {
            return None;
        }
        let blist = books.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(&format!(
                "SELECT fields FROM qso_log WHERE book IN ({blist}) AND json_extract(fields, '$.{field}') IS NOT NULL"
            ))?;
            s.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()
        })();
        let mut best: Option<String> = None;
        for fj in Self::report("reading confirmation dates", r).unwrap_or_default() {
            let f: Fields = serde_json::from_str(&fj).unwrap_or_default();
            if let Some((k, v)) = only
                && f.get(k).map(String::as_str) != Some(v)
            {
                continue;
            }
            let d: String =
                f.get(field).map(|d| d.chars().filter(char::is_ascii_digit).take(8).collect()).unwrap_or_default();
            if d.len() == 8 && best.as_ref().is_none_or(|b| &d > b) {
                best = Some(d);
            }
        }
        best
    }

    /// eQSL's inbox put on the QSOs of these logbooks (made as `station`): each confirmation's QSO marked received
    /// today, unless it is already.
    pub fn eqsl_confirm(&self, records: &[Fields], books: &[i64], station: &str) -> Result<Tally, String> {
        let confs = eqsl_confirmations(records);
        let calls: Vec<String> =
            confs.iter().flatten().map(|c| c.call.clone()).collect::<HashSet<_>>().into_iter().collect();
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        let mut rows = rows_of(&t, books, Some(&calls))?;
        let logged: Vec<Logged> = rows.iter().map(|r| r.logged.clone()).collect();
        let mut tally = Tally { records: records.len(), ..Default::default() };
        // (whether each was confirmed already, as it was before this download)
        let was: HashMap<i64, bool> = rows
            .iter()
            .map(|r| {
                (
                    r.id,
                    r.fields.get("EQSL_QSL_RCVD").map(String::as_str) == Some("Y")
                        && r.fields.get("EQSL_QSLRDATE").is_some_and(|d| !d.is_empty()),
                )
            })
            .collect();
        let date = today();
        let mut touched = Vec::new();
        let mut all = Vec::new();
        for c in &confs {
            let Some(c) = c else {
                tally.not_found += 1;
                continue;
            };
            let found = eqsl_match(c, &logged, station);
            let u = Unmatched {
                service: "eqsl".into(),
                call: c.call.clone(),
                station: station.trim().to_ascii_uppercase(),
                band: c.band.clone(),
                mode: c.mode.clone(),
                time_s: c.time_s,
            };
            all.push((u, found.is_some()));
            let Some(id) = found else {
                tally.not_found += 1;
                continue;
            };
            if was.get(&id).copied().unwrap_or(false) {
                tally.duplicates += 1;
                continue;
            }
            let r = rows.iter_mut().find(|r| r.id == id).expect("a row matched");
            r.fields.insert("EQSL_QSLRDATE".into(), date.clone());
            r.fields.insert("EQSL_QSL_RCVD".into(), "Y".into());
            tally.updated += 1;
            if !touched.contains(&id) {
                touched.push(id);
            }
        }
        let writes: Vec<(i64, &Fields, i64)> =
            rows.iter().filter(|r| touched.contains(&r.id)).map(|r| (r.id, &r.fields, r.updated_ms)).collect();
        write_rows(&t, &writes)?;
        keep_unmatched(&t, &all, &logged).map_err(|e| e.to_string())?;
        t.commit().map_err(|e| e.to_string())?;
        tally.changed = touched;
        tally.line = format!(
            "{} QSO: {} updated / {} duplicates / {} not found",
            tally.records, tally.updated, tally.duplicates, tally.not_found
        );
        Ok(tally)
    }
}

/// What eQSL's DownloadInBox answered.
#[derive(Debug, Clone, PartialEq)]
pub enum EqslInbox {
    /// The ADIF file is ready here (its address).
    File(String),
    /// Nothing new.
    Empty,
    /// The login was refused.
    Auth,
    Other(String),
}

/// eQSL's DownloadInBox page read: where the file it built is, or why there's none.
pub fn eqsl_inbox(status: u16, body: &str) -> EqslInbox {
    let low = body.to_ascii_lowercase();
    if status == 200 {
        if low.contains("you have no log entries") {
            return EqslInbox::Empty;
        }
        if low.contains("error: no such username/password found") {
            return EqslInbox::Auth;
        }
        if low.contains("your adif log file has been built") {
            // (the first link to a .adi file)
            let mut rest = body;
            while let Some(i) = rest.to_ascii_lowercase().find("<a") {
                rest = &rest[i + 2..];
                let Some(end) = rest.find('>') else { break };
                let tag = &rest[..end];
                if let Some(h) = tag.to_ascii_lowercase().find("href=") {
                    let v = tag[h + 5..].trim_start();
                    let href = match v.chars().next() {
                        Some('"') => v[1..].split('"').next().unwrap_or(""),
                        _ => v.split([' ', '>']).next().unwrap_or(""),
                    };
                    if href.ends_with(".adi") {
                        return EqslInbox::File(eqsl_file_url(href));
                    }
                }
            }
        }
    } else if status == 500 {
        return EqslInbox::Other("eQSL.cc is having problems: try again later".into());
    }
    EqslInbox::Other("eQSL's answer wasn't understood (has its site changed?)".into())
}

/// A link on eQSL's page as an address: relative to its /qslcard/ folder ("../downloadedfiles/x.adi").
pub fn eqsl_file_url(href: &str) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    let mut parts: Vec<&str> = vec!["qslcard"];
    if href.starts_with('/') {
        parts.clear();
    }
    for p in href.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("https://www.eqsl.cc/{}", parts.join("/"))
}

// QRZ.com

/// QRZ.com's FETCH answer as the ADIF in it, or why there's none (its REASON).
pub fn qrz_fetch_adif(body: &str) -> Result<String, String> {
    let failed = |b: &str| {
        b.contains("STATUS=FAIL") || b.contains("STATUS=AUTH") || b.contains("RESULT=FAIL") || b.contains("RESULT=AUTH")
    };
    let reason = |b: &str| {
        b.find("REASON=")
            .map(|i| {
                let r = &b[i + 7..];
                let r = r.split('&').next().unwrap_or(r);
                percent_decode(r)
            })
            .unwrap_or_else(|| b.chars().take(200).collect())
    };
    let mut content = match body.find("ADIF=") {
        Some(i) => body[i + 5..].to_string(),
        None => {
            if failed(body) {
                return Err(reason(body));
            }
            body.to_string()
        }
    };
    let cut = [content.find("&RESULT="), content.find("&COUNT=")].into_iter().flatten().min();
    if let Some(c) = cut {
        content.truncate(c);
    }
    if failed(&content) {
        return Err(reason(&content));
    }
    Ok(html_unescape(&content))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && hex(b[i + 1]).is_some() && hex(b[i + 2]).is_some() => {
                out.push(hex(b[i + 1]).unwrap_or(0) * 16 + hex(b[i + 2]).unwrap_or(0));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// HTML's entities in text (QRZ.com's FETCH escapes its ADIF): the named ones a log has, and numeric ones.
pub fn html_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(|c: char| c == ';' || c == '&' || c.is_whitespace()).map(|e| e + 1);
        let ent = end.filter(|&e| rest.as_bytes().get(e) == Some(&b';')).map(|e| &rest[1..e]);
        let ch = ent.and_then(|e| match e {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            n if n.starts_with("#x") || n.starts_with("#X") => {
                u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32)
            }
            n if n.starts_with('#') => n[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        });
        match (ch, ent) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A QRZ.com record with a confirmation date, as matched.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QrzConfirmation {
    pub call: String,
    pub band: String,
    pub time_s: i64,
    /// YYYYMMDD.
    pub qsl_date: String,
    /// "Y" confirmed (QRZ.com's status C), else "".
    pub qsl_rcvd: String,
}

/// QRZ.com's records that have a confirmation date (APP_QRZLOG_QSLDATE).
pub fn qrz_confirmations(records: &[Fields]) -> Vec<QrzConfirmation> {
    records
        .iter()
        .filter_map(|r| {
            let g = |k: &str| r.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
            if !r.contains_key("APP_QRZLOG_QSLDATE") || !r.contains_key("QSO_DATE") {
                return None;
            }
            let qsl_date: String = g("APP_QRZLOG_QSLDATE").chars().filter(char::is_ascii_digit).take(8).collect();
            Some(QrzConfirmation {
                call: g("CALL").replace('_', "/").to_ascii_uppercase(),
                band: g("BAND").to_ascii_lowercase(),
                // (no time: 00:00, as the reference reads one)
                time_s: if g("TIME_ON").is_empty() {
                    adif::when(&g("QSO_DATE"), "0000").map(|ms| ms / 1000)?
                } else {
                    record_minute(r)?
                },
                qsl_date,
                qsl_rcvd: if g("APP_QRZLOG_STATUS") == "C" { "Y".into() } else { String::new() },
            })
        })
        .collect()
}

impl Db {
    /// QRZ.com's logbook put on the QSOs of these logbooks: each record's QSO (its call, band and minute) given
    /// QRZ.com's confirmation status and date.
    pub fn qrz_confirm(&self, records: &[Fields], books: &[i64]) -> Result<Tally, String> {
        let confs = qrz_confirmations(records);
        let calls: Vec<String> = confs.iter().map(|c| c.call.clone()).collect::<HashSet<_>>().into_iter().collect();
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        let mut rows = rows_of(&t, books, Some(&calls))?;
        // (each call, minute and band's QSO: the last logged)
        let mut by_key: HashMap<(String, i64, String), usize> = HashMap::new();
        for (i, r) in rows.iter().enumerate() {
            by_key.insert((r.logged.call.clone(), r.logged.time_s.div_euclid(60), r.logged.band.clone()), i);
        }
        let mut tally = Tally { records: records.len(), ..Default::default() };
        let mut touched = Vec::new();
        for c in &confs {
            let Some(&i) = by_key.get(&(c.call.clone(), c.time_s.div_euclid(60), c.band.clone())) else {
                tally.not_found += 1;
                continue;
            };
            let r = &mut rows[i];
            let before = (
                r.fields.get("QRZCOM_QSO_DOWNLOAD_DATE").cloned(),
                r.fields.get("QRZCOM_QSO_DOWNLOAD_STATUS").cloned(),
            );
            r.fields.insert("QRZCOM_QSO_DOWNLOAD_DATE".into(), c.qsl_date.clone());
            r.fields.insert("QRZCOM_QSO_DOWNLOAD_STATUS".into(), c.qsl_rcvd.clone());
            if before == (Some(c.qsl_date.clone()), Some(c.qsl_rcvd.clone())) {
                tally.duplicates += 1;
                continue;
            }
            tally.updated += 1;
            if !touched.contains(&r.id) {
                touched.push(r.id);
            }
        }
        let writes: Vec<(i64, &Fields, i64)> =
            rows.iter().filter(|r| touched.contains(&r.id)).map(|r| (r.id, &r.fields, r.updated_ms)).collect();
        write_rows(&t, &writes)?;
        t.commit().map_err(|e| e.to_string())?;
        let confirmed = confs.iter().filter(|c| c.qsl_rcvd == "Y").count();
        tally.changed = touched;
        tally.line = format!(
            "{} QSOs from QRZ.com, {} with a confirmation date ({confirmed} confirmed): {} updated, {} as they were, {} not found",
            tally.records,
            confs.len(),
            tally.updated,
            tally.duplicates,
            tally.not_found
        );
        Ok(tally)
    }
}

// Club Log

/// Club Log's match fields (ADIF has none for it: this program's own).
pub const CLUBLOG_MATCH: &str = "APP_HL2TRX_CLUBLOG_MATCH";
pub const CLUBLOG_MATCHDATE: &str = "APP_HL2TRX_CLUBLOG_MATCHDATE";

/// A Club Log match: a QSO both stations uploaded.
#[derive(Debug, Clone, PartialEq)]
pub struct ClublogMatch {
    pub call: String,
    /// "YYYY-MM-DD HH:MM[:SS]", UTC.
    pub time: String,
    /// Its band as a number without the unit ("20", "70"), or "".
    pub band: String,
}

/// Why getmatches.php gave no matches.
#[derive(Debug, Clone, PartialEq)]
pub enum ClublogError {
    /// The login refused.
    Login,
    /// The callsign isn't on the account.
    Callsign,
    Html,
    Json,
}

/// getmatches.php's answer: [["G0LGJ/M","223","2005-07-16 08:00:00","20","CW"], ...] (call, DXCC, time, band, mode).
pub fn clublog_matches(body: &str) -> Result<Vec<ClublogMatch>, ClublogError> {
    let text = body.trim();
    let low = text.to_ascii_lowercase();
    if low.contains("login rejected") {
        return Err(ClublogError::Login);
    }
    if low.contains("invalid callsign") {
        return Err(ClublogError::Callsign);
    }
    if text.is_empty() {
        return Err(ClublogError::Json);
    }
    if text.starts_with('<') {
        return Err(ClublogError::Html);
    }
    let rows = match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(rows)) => rows,
        // (an object: no rows)
        Ok(Value::Object(_)) => Vec::new(),
        _ => return Err(ClublogError::Json),
    };
    let s = |v: &Value| match v {
        Value::String(s) => s.trim().to_string(),
        Value::Null | Value::Bool(false) => String::new(),
        Value::Bool(true) => "1".into(),
        other => other.to_string(),
    };
    let mut out = Vec::new();
    for row in rows {
        let Value::Array(r) = row else { continue };
        if r.len() < 4 {
            continue;
        }
        let call = s(&r[0]).to_ascii_uppercase();
        let time = s(&r[2]);
        let b = time.as_bytes();
        let shape = (b.len() == 16 || b.len() == 19)
            && b.iter().enumerate().all(|(i, c)| match i {
                4 | 7 => *c == b'-',
                10 => *c == b' ',
                13 | 16 => *c == b':',
                _ => c.is_ascii_digit(),
            });
        if call.is_empty() || !shape {
            continue;
        }
        out.push(ClublogMatch { call, time, band: s(&r[3]) });
    }
    Ok(out)
}

/// A band without its unit, as Club Log gives it: 20m is 20, 70cm is 70.
pub fn band_number(band: &str) -> String {
    let b = band.trim().to_ascii_lowercase();
    for unit in ["mm", "cm", "m"] {
        if let Some(n) = b.strip_suffix(unit) {
            return n.to_string();
        }
    }
    b
}

/// "YYYY-MM-DD HH:MM[:SS]" (UTC) as s.
fn clublog_time(t: &str) -> Option<i64> {
    let d = format!("{}{}{}", t.get(..4)?, t.get(5..7)?, t.get(8..10)?);
    let tm = format!("{}{}{}", t.get(11..13)?, t.get(14..16)?, t.get(17..19).unwrap_or("00"));
    adif::when(&d, &tm).map(|ms| ms / 1000)
}

/// The logged QSO a match is for, of `candidates` (id, start s, band) with its call: its band, within 15
/// minutes, the nearest (the first of equals).
pub fn clublog_pick(m: &ClublogMatch, candidates: &[(i64, i64, String)]) -> Option<i64> {
    let at = clublog_time(&m.time)?;
    let mut best: Option<(i64, i64)> = None;
    for (id, t, band) in candidates {
        if !m.band.is_empty() && band_number(band) != m.band {
            continue;
        }
        let gap = (t - at).abs();
        if gap > 900 {
            continue;
        }
        if best.is_none_or(|(_, g)| gap < g) {
            best = Some((*id, gap));
        }
    }
    best.map(|(id, _)| id)
}

impl Db {
    /// Where a Club Log download starts: the day of the newest match marked on these logbooks' QSOs, or None
    /// (from the start).
    pub fn clublog_last_match_date(&self, books: &[i64]) -> Option<String> {
        self.newest_date(books, CLUBLOG_MATCHDATE, Some((CLUBLOG_MATCH, "Y")))
            .map(|d| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]))
    }

    /// Club Log's matches put on the QSOs of these logbooks: each match's QSO marked matched today, unless it is.
    pub fn clublog_confirm(&self, matches: &[ClublogMatch], books: &[i64]) -> Result<Tally, String> {
        let calls: Vec<String> = matches.iter().map(|m| m.call.clone()).collect::<HashSet<_>>().into_iter().collect();
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        let mut rows = rows_of(&t, books, Some(&calls))?;
        let mut tally = Tally { records: matches.len(), ..Default::default() };
        let date = today();
        let mut touched = Vec::new();
        for m in matches {
            let Some(at) = clublog_time(&m.time) else {
                tally.not_found += 1;
                continue;
            };
            let cands: Vec<(i64, i64, String)> = rows
                .iter()
                .filter(|r| r.logged.call == m.call && (r.logged.time_s - at).abs() <= 900)
                .map(|r| {
                    (r.id, r.logged.time_s, r.fields.get("BAND").cloned().unwrap_or_else(|| r.logged.band.clone()))
                })
                .collect();
            let Some(id) = clublog_pick(m, &cands) else {
                tally.not_found += 1;
                continue;
            };
            let r = rows.iter_mut().find(|r| r.id == id).expect("a row picked");
            if r.fields.get(CLUBLOG_MATCH).map(String::as_str) == Some("Y") {
                tally.duplicates += 1;
                continue;
            }
            r.fields.insert(CLUBLOG_MATCH.into(), "Y".into());
            r.fields.insert(CLUBLOG_MATCHDATE.into(), date.clone());
            tally.updated += 1;
            touched.push(id);
        }
        let writes: Vec<(i64, &Fields, i64)> =
            rows.iter().filter(|r| touched.contains(&r.id)).map(|r| (r.id, &r.fields, r.updated_ms)).collect();
        write_rows(&t, &writes)?;
        t.commit().map_err(|e| e.to_string())?;
        tally.changed = touched;
        tally.line = format!("{} matches downloaded, {} newly confirmed", tally.records, tally.updated);
        Ok(tally)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logbook::Logbook;
    use serde_json::json;

    fn f(p: &[(&str, &str)]) -> Fields {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn book(d: &Db, name: &str, call: &str, grid: &str) -> i64 {
        d.logbook_create(&Logbook {
            name: name.into(),
            station_call: call.into(),
            my_grid: grid.into(),
            ..Default::default()
        })
        .unwrap()
    }

    fn report(recs: &[Fields]) -> String {
        let mut s = format!(
            "{LOTW_REPORT_HEAD}\nGenerated at 2026-12-16 14:05:09\nfor m9psy\n<PROGRAMID:4>LoTW\n<APP_LoTW_NUMREC:1>{}\n<eoh>\n",
            recs.len()
        );
        for r in recs {
            s.push_str(&adif::write_record(r));
            s.push('\n');
        }
        s
    }

    fn conf(call: &str, date: &str, time: &str, band: &str, mode: &str, station: &str) -> Fields {
        f(&[
            ("APP_LoTW_OWNCALL", station),
            ("STATION_CALLSIGN", station),
            ("CALL", call),
            ("BAND", band),
            ("MODE", mode),
            ("QSO_DATE", date),
            ("TIME_ON", time),
            ("QSL_RCVD", "Y"),
            ("QSLRDATE", "20261215"),
        ])
    }

    #[test]
    fn a_report_read_and_put_on_the_log() {
        let d = Db::memory();
        let main = book(&d, "Main", "M9PSY", "IO86ha");
        let other = book(&d, "Portable", "M9PSY/P", "");
        let q = |b: i64, call: &str, time: &str, band: &str, mode: &str, sub: &str| {
            let mut x =
                f(&[("CALL", call), ("QSO_DATE", "20261210"), ("TIME_ON", time), ("BAND", band), ("MODE", mode)]);
            if !sub.is_empty() {
                x.insert("SUBMODE".into(), sub.into());
            }
            d.qso_add(b, &x).unwrap().id
        };
        let ft4 = q(main, "G4ABC", "101500", "20m", "MFSK", "FT4");
        let js8 = q(main, "DL1XYZ", "110000", "40m", "MFSK", "JS8");
        let cw = q(main, "K1ABC", "120000", "20m", "CW", "");
        let port = q(other, "G4ABC", "101500", "20m", "MFSK", "FT4");
        let far = q(main, "JA1AA", "130000", "20m", "FT8", "");

        let mut g4 = conf("G4ABC", "20261210", "102000", "20M", "FT4", "M9PSY");
        g4.insert("GRIDSQUARE".into(), "IO91wm".into());
        g4.insert("CQZ".into(), "14".into());
        let text = report(&[
            g4,
            conf("DL1XYZ", "20261210", "110500", "40M", "DATA", "M9PSY"),
            conf("K1ABC", "20261210", "121600", "20M", "CW", "M9PSY"),
            conf("G4ABC", "20261210", "101500", "20M", "MFSK", "M9PSY/P"),
            conf("JA1AA", "20261210", "130000", "20M", "FT8", "M9PSY/X"),
            f(&[("CALL", "VK2XX"), ("QSO_DATE", "20261210")]),
        ]);
        assert_eq!(lotw_report_check(&text), ReportCheck::Ok);
        let (_, recs) = adif::read(&text);
        let sum = d.lotw_confirm(&recs).unwrap();
        assert_eq!((sum.confirmations, sum.found, sum.updated, sum.grids, sum.not_matched), (5, 3, 3, 1, 2), "{sum:?}");
        assert_eq!(
            sum.line(),
            "Found: 3 QSOs, Updated: 3 QSOs, Already confirmed: 0 QSOs, Gridsquares updated: 1, Counties updated: 0, Not matched: 2"
        );

        let r = d.qso(ft4).unwrap().fields;
        assert_eq!(
            (r["LOTW_QSL_RCVD"].as_str(), r["LOTW_QSLRDATE"].as_str(), r["LOTW_QSL_SENT"].as_str()),
            ("Y", "20261215", "Y")
        );
        assert_eq!((r["GRIDSQUARE"].as_str(), r["CQZ"].as_str()), ("IO91wm", "14"));
        assert_eq!(
            r["DISTANCE"],
            distance_text(distance_km("IO86ha", "IO91wm").unwrap()),
            "from the logbook's locator"
        );
        assert_eq!(d.qso(js8).unwrap().fields["LOTW_QSL_RCVD"], "Y", "JS8 is DATA at LoTW");
        assert!(!d.qso(cw).unwrap().fields.contains_key("LOTW_QSL_RCVD"), "16 minutes out");
        assert_eq!(d.qso(port).unwrap().fields["LOTW_QSL_RCVD"], "Y", "the other logbook's, by its callsign");
        assert!(!d.qso(far).unwrap().fields.contains_key("LOTW_QSL_RCVD"), "another station callsign");

        // Again: nothing more to do
        let again = d.lotw_confirm(&recs).unwrap();
        assert_eq!((again.found, again.updated), (3, 0));
        assert_eq!(
            again.line(),
            "Found: 3 QSOs, Updated: 0 QSOs, Already confirmed: 3 QSOs, Gridsquares updated: 0, Counties updated: 0, Not matched: 2"
        );

        // What fitted none is kept, for the QSOs of its call: once, and not one made as a callsign not logged here
        let un = d.log_unmatched();
        assert_eq!(
            un.iter()
                .map(|u| (u.service.as_str(), u.call.as_str(), u.band.as_str(), u.mode.as_str()))
                .collect::<Vec<_>>(),
            [("lotw", "K1ABC", "20m", "CW")]
        );
        assert_eq!((un[0].station.as_str(), un[0].time_s), ("M9PSY", adif::when("20261210", "121600").unwrap() / 1000));
        // ... until the QSO is put right and it comes again
        let mut right = d.qso(cw).unwrap().fields;
        right.insert("TIME_ON".into(), "121400".into());
        d.qso_update(cw, None, &right, None).unwrap();
        assert_eq!(d.lotw_confirm(&recs).unwrap().updated, 1);
        assert_eq!(d.log_unmatched(), []);

        // Where the next starts
        assert_eq!(d.lotw_last_qsl_date(&["M9PSY".into()]), "2026-12-15");
        assert_eq!(d.lotw_last_qsl_date(&["G0XXX".into()]), "1970-01-01");
        assert_eq!(lotw_next_since(&text).as_deref(), Some("2026-12-16 13:05:09"));
    }

    #[test]
    fn a_confirmed_qso_sent_to_qrz_goes_again_and_isnt_unsent_to_lotw() {
        let d = Db::memory();
        let b = book(&d, "Main", "M9PSY", "IO86");
        let acc = d.log_account_create("qrz", "M9PSY", "", &Map::new()).unwrap();
        let mut m = Map::new();
        m.insert("enabled".into(), json!(true));
        m.insert("account".into(), json!(acc));
        d.log_service_save(b, "qrz", &m).unwrap();
        let id = d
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
        // (sent to QRZ.com)
        let job = d.log_jobs_due(i64::MAX, 10).pop().unwrap();
        d.log_job_done(&job, &job.fields, Map::new());
        assert!(d.log_jobs_due(i64::MAX, 10).is_empty());
        assert_eq!(d.log_counts(b, "lotw").unsent, 1);
        let before = d.qso(id).unwrap().updated_ms;

        let sum = d.lotw_confirm(&[conf("G4ABC", "20261210", "101500", "20M", "FT8", "M9PSY")]).unwrap();
        assert_eq!(sum.changed, vec![id]);
        let r = d.qso(id).unwrap();
        assert!(r.updated_ms > before);
        assert_eq!(r.fields["QRZCOM_QSO_UPLOAD_STATUS"], "M", "changed since it was sent");
        assert_eq!(d.log_jobs_due(i64::MAX, 10).len(), 1, "queued for QRZ.com again");
        assert_eq!(d.log_counts(b, "lotw").unsent, 0, "it's on LoTW");
    }

    #[test]
    fn answers_that_arent_reports() {
        assert_eq!(lotw_report_check("<html><body>Username/password incorrect</body></html>"), ReportCheck::Auth);
        assert_eq!(
            lotw_report_check("<html><head><title>Oops</title></head><body>\n  Service   unavailable </body></html>"),
            ReportCheck::Other("Oops Service unavailable".into())
        );
        assert!(matches!(lotw_report_check(""), ReportCheck::Other(m) if m.contains("may be down")));
        assert_eq!(lotw_failure_hint(&"x".repeat(300)).len(), 160);
        assert_eq!(
            lotw_next_since("ARRL Logbook of the World Status Report\nGenerated at 2027-01-01 00:30:00\n"),
            Some("2026-12-31 23:30:00".into())
        );
        assert_eq!(lotw_next_since("ARRL Logbook of the World Status Report\n"), None);
    }

    #[test]
    fn a_distance_needs_the_stations_locator() {
        let c = Confirmation { qsl_rcvd: "Y".into(), gridsquare: "IO91".into(), ..Default::default() };
        let mut q = Fields::new();
        assert!(apply_lotw(&mut q, &c, "").grid);
        assert_eq!(q.get("GRIDSQUARE").map(String::as_str), Some("IO91"));
        assert_eq!(q.get("DISTANCE").map(String::as_str), Some("0"), "0, as the reference writes");
        let mut q = Fields::from([("DISTANCE".to_string(), "999".to_string())]);
        apply_lotw(&mut q, &Confirmation { cqz: "14".into(), ituz: "05".into(), ..c.clone() }, "IO86");
        assert_eq!((q.get("CQZ").map(String::as_str), q.get("ITUZ").map(String::as_str)), (Some("14"), Some("5")));
        assert_ne!(q.get("DISTANCE").map(String::as_str), Some("999"), "the old distance replaced");
        assert_eq!(distance_text(1234.0), "1234");
        assert_eq!(distance_text(12.5), "12.5");
    }

    #[test]
    fn download_state_kept_per_login() {
        let d = Db::memory();
        let mut s = d.download_state("lotw", " M9PSY ");
        assert_eq!((s.login.as_str(), s.since.as_str(), s.last_run_ms), ("m9psy", "", 0));
        s.since = "2026-12-16 13:05:09".into();
        s.result = "No updates".into();
        d.download_state_save(&s);
        assert_eq!(d.download_state("lotw", "m9psy"), s);
        assert_eq!(d.download_state("lotw", "other").since, "");
    }

    fn other_setup() -> (Db, i64, i64, i64) {
        let d = Db::memory();
        let b = book(&d, "Main", "M9PSY", "IO86");
        let other = book(&d, "Other", "M9PSY", "IO86");
        let q = |b: i64, call: &str, time: &str, band: &str, mode: &str, sub: &str| {
            let mut x =
                f(&[("CALL", call), ("QSO_DATE", "20261210"), ("TIME_ON", time), ("BAND", band), ("MODE", mode)]);
            if !sub.is_empty() {
                x.insert("SUBMODE".into(), sub.into());
            }
            d.qso_add(b, &x).unwrap().id
        };
        let a = q(b, "G4ABC", "101500", "20m", "MFSK", "FT4");
        let x = q(other, "G4ABC", "101500", "20m", "MFSK", "FT4");
        let _ = q(b, "K1ABC", "120000", "40m", "CW", "");
        (d, b, a, x)
    }

    #[test]
    fn eqsl_inbox_put_on_the_log() {
        let (d, b, a, other) = other_setup();
        let recs = vec![
            f(&[
                ("CALL", "G4ABC"),
                ("QSO_DATE", "20261210"),
                ("TIME_ON", "1020"),
                ("BAND", "20M"),
                ("MODE", "FT4"),
                ("QSL_SENT", "Y"),
            ]),
            f(&[
                ("CALL", "K1ABC"),
                ("QSO_DATE", "20261210"),
                ("TIME_ON", "1200"),
                ("BAND", "40M"),
                ("MODE", "SSB"),
                ("QSL_SENT", "Y"),
            ]),
            f(&[("CALL", "K1ABC"), ("QSO_DATE", "20261210"), ("TIME_ON", "1200"), ("BAND", "40M"), ("MODE", "CW")]),
        ];
        assert_eq!(d.eqsl_last_qsl_date(&[b]), "19700101");
        let t = d.eqsl_confirm(&recs, &[b], "m9psy").unwrap();
        assert_eq!((t.updated, t.duplicates, t.not_found), (1, 0, 2), "{t:?}");
        assert_eq!(t.line, "3 QSO: 1 updated / 0 duplicates / 2 not found");
        let r = d.qso(a).unwrap().fields;
        assert_eq!((r["EQSL_QSL_RCVD"].as_str(), r["EQSL_QSLRDATE"].as_str()), ("Y", today().as_str()));
        assert!(!d.qso(other).unwrap().fields.contains_key("EQSL_QSL_RCVD"), "another logbook's");
        assert_eq!(d.log_jobs_due(i64::MAX, 10).len(), 0, "nothing sent again");
        let un: Vec<_> = d.log_unmatched().into_iter().map(|u| (u.service, u.call, u.mode)).collect();
        assert_eq!(un, [("eqsl".to_string(), "K1ABC".to_string(), "SSB".to_string())]);
        let t = d.eqsl_confirm(&recs, &[b], "M9PSY").unwrap();
        assert_eq!((t.updated, t.duplicates), (0, 1));
        assert_eq!(d.eqsl_last_qsl_date(&[b]), today());
        assert_eq!(d.eqsl_confirm(&recs, &[b], "G0XXX").unwrap().updated, 0, "made as another callsign");
    }

    #[test]
    fn eqsl_pages() {
        assert_eq!(eqsl_inbox(200, "<b>You have no log entries</b>"), EqslInbox::Empty);
        assert_eq!(eqsl_inbox(200, "Error: No such Username/Password found"), EqslInbox::Auth);
        assert!(matches!(eqsl_inbox(500, ""), EqslInbox::Other(m) if m.contains("problems")));
        assert!(matches!(eqsl_inbox(200, "Your ADIF log file has been built"), EqslInbox::Other(_)));
        assert_eq!(eqsl_file_url("../downloadedfiles/x.adi"), "https://www.eqsl.cc/downloadedfiles/x.adi");
        assert_eq!(eqsl_file_url("/qslcard/x.adi"), "https://www.eqsl.cc/qslcard/x.adi");
        assert_eq!(eqsl_file_url("x.adi"), "https://www.eqsl.cc/qslcard/x.adi");
        assert_eq!(eqsl_file_url("https://eqsl.cc/a.adi"), "https://eqsl.cc/a.adi");
    }

    #[test]
    fn qrz_answers() {
        assert_eq!(
            qrz_fetch_adif("RESULT=OK&ADIF=<call:5>G4ABC&lt;x&gt;<eor>&RESULT=OK&COUNT=1"),
            Ok("<call:5>G4ABC<x><eor>".into())
        );
        assert_eq!(qrz_fetch_adif("RESULT=AUTH&REASON=invalid%20api+key&EXTENDED="), Err("invalid api key".into()));
        assert_eq!(qrz_fetch_adif("STATUS=FAIL&REASON=no%2"), Err("no%2".into()));
        assert_eq!(qrz_fetch_adif("ADIF=&COUNT=0"), Ok(String::new()));
        assert_eq!(html_unescape("a &amp; b &#65;&#x42; &nope; & c"), "a & b AB &nope; & c");
    }

    #[test]
    fn qrz_logbook_put_on_the_log() {
        let (d, b, a, other) = other_setup();
        let recs = vec![
            f(&[
                ("CALL", "G4ABC"),
                ("QSO_DATE", "20261210"),
                ("TIME_ON", "101559"),
                ("BAND", "20m"),
                ("APP_QRZLOG_QSLDATE", "20261212"),
                ("APP_QRZLOG_STATUS", "C"),
            ]),
            f(&[
                ("CALL", "G4ABC"),
                ("QSO_DATE", "20261210"),
                ("TIME_ON", "101600"),
                ("BAND", "20m"),
                ("APP_QRZLOG_QSLDATE", "20261212"),
                ("APP_QRZLOG_STATUS", "C"),
            ]),
            f(&[("CALL", "K1ABC"), ("QSO_DATE", "20261210"), ("TIME_ON", "120000"), ("BAND", "40m")]),
        ];
        let t = d.qrz_confirm(&recs, &[b]).unwrap();
        assert_eq!((t.records, t.updated, t.not_found), (3, 1, 1), "{t:?}");
        let r = d.qso(a).unwrap().fields;
        assert_eq!(
            (r["QRZCOM_QSO_DOWNLOAD_STATUS"].as_str(), r["QRZCOM_QSO_DOWNLOAD_DATE"].as_str()),
            ("Y", "20261212")
        );
        assert!(!d.qso(other).unwrap().fields.contains_key("QRZCOM_QSO_DOWNLOAD_STATUS"));
        assert_eq!(d.qrz_confirm(&recs, &[b]).unwrap().updated, 0, "as it was");
    }

    #[test]
    fn clublog_matches_put_on_the_log() {
        let (d, b, a, _) = other_setup();
        let m = clublog_matches(r#"[["g4abc","223","2026-12-10 10:20:00","20","FT4"],["G4ABC","223","2026-12-10 10:20:00","40","FT4"],["K1ABC","291","2026-12-10 12:30:00","40","CW"]]"#).unwrap();
        assert_eq!(d.clublog_last_match_date(&[b]), None);
        let t = d.clublog_confirm(&m, &[b]).unwrap();
        assert_eq!((t.records, t.updated, t.not_found), (3, 1, 2), "{t:?}");
        assert_eq!(t.line, "3 matches downloaded, 1 newly confirmed");
        assert_eq!(d.qso(a).unwrap().fields[CLUBLOG_MATCH], "Y");
        assert_eq!(d.clublog_last_match_date(&[b]).map(|s| s.replace('-', "")), Some(today()));
        assert_eq!(d.clublog_confirm(&m, &[b]).unwrap().duplicates, 1);
    }
}
