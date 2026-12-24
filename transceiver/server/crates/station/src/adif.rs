//! ADIF (https://adif.org, 3.1.5): QSO records as fields, read and written in both of its formats, ADI (the tagged
//! text every logger reads) and ADX (XML). A record here is every field it came with, by its name in capitals, so a
//! file read and written again keeps what this program doesn't know (another program's APP_ fields, user-defined
//! ones): nothing is lost on the way through.
//!
//! The parts this program reads (the call, the times, the frequency, the band and mode) come out of the fields with
//! `Qso`; the rest stay fields.

use std::collections::BTreeMap;

/// A record: field name (capitals) → value.
pub type Fields = BTreeMap<String, String>;

pub const ADIF_VER: &str = "3.1.5";

/// The ADIF bands: name, lowest and highest frequency (MHz).
pub const BANDS: &[(&str, f64, f64)] = &[
    ("2190m", 0.1357, 0.1378),
    ("630m", 0.472, 0.479),
    ("560m", 0.501, 0.504),
    ("160m", 1.8, 2.0),
    ("80m", 3.5, 4.0),
    ("60m", 5.06, 5.45),
    ("40m", 7.0, 7.3),
    ("30m", 10.1, 10.15),
    ("20m", 14.0, 14.35),
    ("17m", 18.068, 18.168),
    ("15m", 21.0, 21.45),
    ("12m", 24.89, 24.99),
    ("10m", 28.0, 29.7),
    ("8m", 40.0, 45.0),
    ("6m", 50.0, 54.0),
    ("5m", 54.000001, 69.9),
    ("4m", 70.0, 71.0),
    ("2m", 144.0, 148.0),
    ("1.25m", 222.0, 225.0),
    ("70cm", 420.0, 450.0),
    ("33cm", 902.0, 928.0),
    ("23cm", 1240.0, 1300.0),
    ("13cm", 2300.0, 2450.0),
    ("9cm", 3300.0, 3500.0),
    ("6cm", 5650.0, 5925.0),
    ("3cm", 10000.0, 10500.0),
    ("1.25cm", 24000.0, 24250.0),
    ("6mm", 47000.0, 47200.0),
    ("4mm", 75500.0, 81000.0),
    ("2.5mm", 119980.0, 123000.0),
    ("2mm", 134000.0, 149000.0),
    ("1mm", 241000.0, 250000.0),
    ("submm", 300000.0, 7500000.0),
];

/// The ADIF band of a frequency (Hz), or "".
pub fn band_of(hz: f64) -> &'static str {
    let mhz = hz / 1e6;
    BANDS.iter().find(|b| mhz >= b.1 && mhz <= b.2).map_or("", |b| b.0)
}

/// Submodes ADIF files under a mode: a name a page gives ("FT4", "USB") as ADIF's MODE and SUBMODE.
const SUBMODES: &[(&str, &str)] = &[
    ("USB", "SSB"),
    ("LSB", "SSB"),
    ("FT4", "MFSK"),
    ("FT2", "MFSK"),
    ("FST4", "MFSK"),
    ("FST4W", "MFSK"),
    ("JS8", "MFSK"),
    ("Q65", "MFSK"),
    ("FSQCALL", "MFSK"),
    ("JTMS", "MFSK"),
    ("MFSK8", "MFSK"),
    ("MFSK16", "MFSK"),
    ("MFSK32", "MFSK"),
    ("PSK31", "PSK"),
    ("PSK63", "PSK"),
    ("PSK125", "PSK"),
    ("QPSK31", "PSK"),
    ("PCW", "CW"),
    ("OLIVIA 8/250", "OLIVIA"),
    ("OLIVIA 8/500", "OLIVIA"),
    ("OLIVIA 16/500", "OLIVIA"),
    ("OLIVIA 16/1000", "OLIVIA"),
    ("OLIVIA 32/1000", "OLIVIA"),
    ("ASCI", "RTTY"),
    ("CHIP64", "CHIP"),
    ("CHIP128", "CHIP"),
    ("DOMINOEX", "DOMINO"),
    ("FMHELL", "HELL"),
    ("FSKHELL", "HELL"),
    ("HELL80", "HELL"),
    ("PAX2", "PAX"),
    ("ROS-EME", "ROS"),
    ("ROS-HF", "ROS"),
    ("THRBX", "THRB"),
    ("C4FM", "DIGITALVOICE"),
    ("DMR", "DIGITALVOICE"),
    ("DSTAR", "DIGITALVOICE"),
    ("FREEDV", "DIGITALVOICE"),
    ("M17", "DIGITALVOICE"),
];

/// A mode as a page names it ("FT4", "SSB", "CW") as ADIF's MODE and SUBMODE ("MFSK" and "FT4").
pub fn mode_fields(name: &str) -> (String, String) {
    let n = name.trim().to_ascii_uppercase();
    match SUBMODES.iter().find(|(s, _)| *s == n) {
        Some((s, m)) => (m.to_string(), s.to_string()),
        None => (n, String::new()),
    }
}

/// A record's mode as shown: its SUBMODE if it has one ("FT4"), else its MODE ("FT8").
pub fn mode_shown(f: &Fields) -> String {
    let sub = f.get("SUBMODE").map(|s| s.trim()).unwrap_or("");
    if !sub.is_empty() {
        sub.to_ascii_uppercase()
    } else {
        f.get("MODE").map(|s| s.trim().to_ascii_uppercase()).unwrap_or_default()
    }
}

/// UTC ms from ADIF's date (YYYYMMDD) and time (HHMM or HHMMSS).
pub fn when(date: &str, time: &str) -> Option<i64> {
    let d = date.trim();
    let t = time.trim();
    if d.len() != 8
        || !d.bytes().all(|b| b.is_ascii_digit())
        || !(t.len() == 4 || t.len() == 6)
        || !t.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let (y, m, dd): (i64, i64, i64) = (d[..4].parse().ok()?, d[4..6].parse().ok()?, d[6..].parse().ok()?);
    let (hh, mm, ss): (i64, i64, i64) =
        (t[..2].parse().ok()?, t[2..4].parse().ok()?, if t.len() == 6 { t[4..].parse().ok()? } else { 0 });
    if !(1930..=2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&dd) || hh > 23 || mm > 59 || ss > 59
    {
        return None;
    }
    Some(((days_from_civil(y, m, dd) * 86_400) + hh * 3600 + mm * 60 + ss) * 1000)
}

/// ADIF's date and time (YYYYMMDD, HHMMSS) for UTC ms.
pub fn date_time(ms: i64) -> (String, String) {
    let s = ms.div_euclid(1000);
    let (days, rem) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    (format!("{y:04}{m:02}{d:02}"), format!("{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60))
}

// (Howard Hinnant's civil calendar algorithms.)
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

/// What this program reads from a record: its call, start and end (UTC ms), frequency (Hz; 0 none), band and mode.
#[derive(Debug, Clone, PartialEq)]
pub struct Qso {
    pub call: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub freq_hz: f64,
    pub band: String,
    pub mode: String,
}

/// A record read: the parts above, or why it can't be a QSO (no call, no date and time).
pub fn qso(f: &Fields) -> Result<Qso, String> {
    let call = f.get("CALL").map(|c| c.trim().to_ascii_uppercase()).unwrap_or_default();
    if call.is_empty() {
        return Err("no CALL".into());
    }
    let date = f.get("QSO_DATE").map(String::as_str).unwrap_or("");
    let start_ms = when(date, f.get("TIME_ON").map(String::as_str).unwrap_or("")).ok_or("no QSO_DATE and TIME_ON")?;
    let date_off = f.get("QSO_DATE_OFF").map(String::as_str).filter(|d| !d.trim().is_empty()).unwrap_or(date);
    let end_ms = match f.get("TIME_OFF").and_then(|t| when(date_off, t)) {
        // (a TIME_OFF before TIME_ON with no QSO_DATE_OFF: past midnight)
        Some(e) if e < start_ms && !f.contains_key("QSO_DATE_OFF") => e + 86_400_000,
        Some(e) => e,
        None => start_ms,
    };
    let freq_hz = f
        .get("FREQ")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .map_or(0.0, |mhz| (mhz * 1e6).round());
    let band = f
        .get("BAND")
        .map(|b| b.trim().to_ascii_lowercase())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| band_of(freq_hz).to_string());
    Ok(Qso { call, start_ms, end_ms, freq_hz, band, mode: mode_shown(f) })
}

// ---------------------------------------------------------------------------------------------------------------
// ADI

/// An ADI file read: its header's fields and its records. Field lengths are taken as UTF-8 bytes, or characters where
/// that's what fits (files differ), names in any case; a file without a header (starting with a field) is allowed.
pub fn read_adi(text: &str) -> (Fields, Vec<Fields>) {
    let text = text.trim_start_matches('\u{feff}');
    let mut header = Fields::new();
    let mut records = Vec::new();
    let mut cur = Fields::new();
    let mut in_header = !text.trim_start().starts_with('<');
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(j) = rest.find('>') else { break };
        let spec = &rest[..j];
        rest = &rest[j + 1..];
        let mut parts = spec.split(':');
        let name = parts.next().unwrap_or("").trim().to_ascii_uppercase();
        let len: Option<usize> = parts.next().and_then(|l| l.trim().parse().ok());
        match (name.as_str(), len) {
            ("EOH", _) => {
                in_header = false;
                cur.clear();
            }
            ("EOR", _) => {
                if !cur.is_empty() {
                    records.push(std::mem::take(&mut cur));
                }
            }
            (_, Some(n)) if !name.is_empty() => {
                let (value, after) = take_value(rest, n);
                rest = after;
                let target = if in_header { &mut header } else { &mut cur };
                target.insert(name, value.to_string());
            }
            _ => {}
        }
    }
    (header, records)
}

/// A field's value of length `n`: n bytes if that ends where the next field (or the end) begins, else n characters
/// if that does, else n bytes cut to a character.
fn take_value(rest: &str, n: usize) -> (&str, &str) {
    let fits = |k: usize| rest.is_char_boundary(k) && rest[k..].trim_start().is_empty_or_tag();
    if n <= rest.len() && fits(n) {
        return rest.split_at(n);
    }
    let by_chars = rest.char_indices().nth(n).map_or(rest.len(), |(i, _)| i);
    if fits(by_chars) {
        return rest.split_at(by_chars);
    }
    let mut k = n.min(rest.len());
    while !rest.is_char_boundary(k) {
        k -= 1;
    }
    rest.split_at(k)
}

trait TagStart {
    fn is_empty_or_tag(&self) -> bool;
}
impl TagStart for str {
    fn is_empty_or_tag(&self) -> bool {
        self.is_empty() || self.starts_with('<')
    }
}

/// Fields ADIF keeps out of ADI (international characters are ADX's alone).
fn adi_allowed(name: &str) -> bool {
    !name.ends_with("_INTL")
}

/// The order fields are written in: the QSO's essentials first, the rest by name.
fn ordered(f: &Fields) -> Vec<(&String, &String)> {
    const FIRST: &[&str] = &[
        "CALL",
        "QSO_DATE",
        "TIME_ON",
        "QSO_DATE_OFF",
        "TIME_OFF",
        "BAND",
        "FREQ",
        "MODE",
        "SUBMODE",
        "RST_SENT",
        "RST_RCVD",
    ];
    let mut v: Vec<(&String, &String)> = FIRST.iter().filter_map(|k| f.get_key_value(*k)).collect();
    v.extend(f.iter().filter(|(k, _)| !FIRST.contains(&k.as_str())));
    v
}

fn adi_field(out: &mut String, name: &str, value: &str) {
    out.push('<');
    out.push_str(name);
    out.push(':');
    out.push_str(&value.len().to_string());
    out.push('>');
    out.push_str(value);
    out.push(' ');
}

/// ADIF 3.1.5's QSO fields (those in use and those kept for old files): any other in a record, not an application's
/// (APP_), is a user-defined one, declared in an export's header.
pub const KNOWN: &[&str] = &[
    "ADDRESS",
    "ADDRESS_INTL",
    "AGE",
    "ALTITUDE",
    "ANT_AZ",
    "ANT_EL",
    "ANT_PATH",
    "ARRL_SECT",
    "AWARD_GRANTED",
    "AWARD_SUBMITTED",
    "A_INDEX",
    "BAND",
    "BAND_RX",
    "CALL",
    "CHECK",
    "CLASS",
    "CLUBLOG_QSO_UPLOAD_DATE",
    "CLUBLOG_QSO_UPLOAD_STATUS",
    "CNTY",
    "COMMENT",
    "COMMENT_INTL",
    "CONT",
    "CONTACTED_OP",
    "CONTEST_ID",
    "COUNTRY",
    "COUNTRY_INTL",
    "CQZ",
    "CREDIT_GRANTED",
    "CREDIT_SUBMITTED",
    "DARC_DOK",
    "DCL_QSLRDATE",
    "DCL_QSLSDATE",
    "DCL_QSL_RCVD",
    "DCL_QSL_SENT",
    "DISTANCE",
    "DXCC",
    "EMAIL",
    "EQ_CALL",
    "EQSL_AG",
    "EQSL_QSLRDATE",
    "EQSL_QSLSDATE",
    "EQSL_QSL_RCVD",
    "EQSL_QSL_SENT",
    "FISTS",
    "FISTS_CC",
    "FORCE_INIT",
    "FREQ",
    "FREQ_RX",
    "GRIDSQUARE",
    "GRIDSQUARE_EXT",
    "GUEST_OP",
    "HAMLOGEU_QSO_UPLOAD_DATE",
    "HAMLOGEU_QSO_UPLOAD_STATUS",
    "HAMQTH_QSO_UPLOAD_DATE",
    "HAMQTH_QSO_UPLOAD_STATUS",
    "HRDLOG_QSO_UPLOAD_DATE",
    "HRDLOG_QSO_UPLOAD_STATUS",
    "IOTA",
    "IOTA_ISLAND_ID",
    "ITUZ",
    "K_INDEX",
    "LAT",
    "LON",
    "LOTW_QSLRDATE",
    "LOTW_QSLSDATE",
    "LOTW_QSL_RCVD",
    "LOTW_QSL_SENT",
    "MAX_BURSTS",
    "MODE",
    "MORSE_KEY_INFO",
    "MORSE_KEY_TYPE",
    "MS_SHOWER",
    "MY_ALTITUDE",
    "MY_ANTENNA",
    "MY_ANTENNA_INTL",
    "MY_ARRL_SECT",
    "MY_CITY",
    "MY_CITY_INTL",
    "MY_CNTY",
    "MY_COUNTRY",
    "MY_COUNTRY_INTL",
    "MY_CQ_ZONE",
    "MY_DXCC",
    "MY_FISTS",
    "MY_GRIDSQUARE",
    "MY_GRIDSQUARE_EXT",
    "MY_IOTA",
    "MY_IOTA_ISLAND_ID",
    "MY_ITU_ZONE",
    "MY_LAT",
    "MY_LON",
    "MY_MORSE_KEY_INFO",
    "MY_MORSE_KEY_TYPE",
    "MY_NAME",
    "MY_NAME_INTL",
    "MY_POSTAL_CODE",
    "MY_POSTAL_CODE_INTL",
    "MY_POTA_REF",
    "MY_RIG",
    "MY_RIG_INTL",
    "MY_SIG",
    "MY_SIG_INFO",
    "MY_SIG_INFO_INTL",
    "MY_SIG_INTL",
    "MY_SOTA_REF",
    "MY_STATE",
    "MY_STREET",
    "MY_STREET_INTL",
    "MY_USACA_COUNTIES",
    "MY_VUCC_GRIDS",
    "MY_WWFF_REF",
    "NAME",
    "NAME_INTL",
    "NOTES",
    "NOTES_INTL",
    "NR_BURSTS",
    "NR_PINGS",
    "OPERATOR",
    "OWNER_CALLSIGN",
    "PFX",
    "POTA_REF",
    "PRECEDENCE",
    "PROP_MODE",
    "PUBLIC_KEY",
    "QRZCOM_QSO_DOWNLOAD_DATE",
    "QRZCOM_QSO_DOWNLOAD_STATUS",
    "QRZCOM_QSO_UPLOAD_DATE",
    "QRZCOM_QSO_UPLOAD_STATUS",
    "QSLMSG",
    "QSLMSG_INTL",
    "QSLMSG_RCVD",
    "QSLRDATE",
    "QSLSDATE",
    "QSL_RCVD",
    "QSL_RCVD_VIA",
    "QSL_SENT",
    "QSL_SENT_VIA",
    "QSL_VIA",
    "QSO_COMPLETE",
    "QSO_DATE",
    "QSO_DATE_OFF",
    "QSO_RANDOM",
    "QTH",
    "QTH_INTL",
    "REGION",
    "RIG",
    "RIG_INTL",
    "RST_RCVD",
    "RST_SENT",
    "RX_PWR",
    "SAT_MODE",
    "SAT_NAME",
    "SFI",
    "SIG",
    "SIG_INFO",
    "SIG_INFO_INTL",
    "SIG_INTL",
    "SILENT_KEY",
    "SKCC",
    "SOTA_REF",
    "SRX",
    "SRX_STRING",
    "STATE",
    "STATION_CALLSIGN",
    "STX",
    "STX_STRING",
    "SUBMODE",
    "SWL",
    "TEN_TEN",
    "TIME_OFF",
    "TIME_ON",
    "TX_PWR",
    "UKSMG",
    "USACA_COUNTIES",
    "VE_PROV",
    "VUCC_GRIDS",
    "WEB",
    "WWFF_REF",
];

/// The user-defined fields in records (not ADIF's, not an application's): each once, in order.
pub fn user_fields(records: &[Fields]) -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    for r in records {
        for k in r.keys() {
            if !k.starts_with("APP_") && !KNOWN.contains(&k.as_str()) {
                out.insert(k.clone());
            }
        }
    }
    out.into_iter().collect()
}

/// An ADI file's header: the version, when made, by what, the user-defined fields its records have.
pub fn adi_header(user: &[String], now_ms: i64, program_version: &str) -> String {
    let (d, t) = date_time(now_ms);
    let mut out = format!("Exported by hl2trx {program_version}\n");
    adi_field(&mut out, "ADIF_VER", ADIF_VER);
    adi_field(&mut out, "CREATED_TIMESTAMP", &format!("{d} {t}"));
    adi_field(&mut out, "PROGRAMID", "hl2trx");
    adi_field(&mut out, "PROGRAMVERSION", program_version);
    for (i, n) in user.iter().enumerate() {
        out.push_str(&format!("<USERDEF{}:{}:S>{n} ", i + 1, n.len()));
    }
    out.push_str("<EOH>\n");
    out
}

/// Records as an ADI file: a header, then each record on its line.
pub fn write_adi(records: &[Fields], now_ms: i64, program_version: &str) -> String {
    let mut out = adi_header(&user_fields(records), now_ms, program_version);
    for r in records {
        out.push_str(&write_record(r));
        out.push('\n');
    }
    out
}

/// One record as ADI, no header: `<CALL:5>G4ABC ... <EOR>` (what the logbook services' APIs take a QSO as).
pub fn write_record(f: &Fields) -> String {
    let mut out = String::new();
    for (k, v) in ordered(f) {
        if adi_allowed(k) && !v.is_empty() {
            adi_field(&mut out, k, v);
        }
    }
    out.push_str("<EOR>");
    out
}

// ---------------------------------------------------------------------------------------------------------------
// ADX

/// Whether a file is ADX (XML) rather than ADI.
pub fn is_adx(text: &str) -> bool {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    t.starts_with("<?xml") || t.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("<ADX"))
}

/// An ADX file read: its header's fields and its records. An application's field (`<APP PROGRAMID="X"
/// FIELDNAME="Y">`) is kept as APP_X_Y, a user-defined one (`<USERDEF FIELDNAME="Y">`) by its name, as ADI has them.
pub fn read_adx(text: &str) -> (Fields, Vec<Fields>) {
    let section = |name: &str| -> Option<&str> {
        let up = text.to_ascii_uppercase();
        let i = up.find(&format!("<{name}>"))? + name.len() + 2;
        let j = up[i..].find(&format!("</{name}>"))? + i;
        Some(&text[i..j])
    };
    let header = section("HEADER").map(xml_fields).unwrap_or_default();
    let mut records = Vec::new();
    if let Some(body) = section("RECORDS") {
        let up = body.to_ascii_uppercase();
        let mut at = 0;
        while let Some(i) = up[at..].find("<RECORD>") {
            let s = at + i + 8;
            let Some(j) = up[s..].find("</RECORD>") else { break };
            let f = xml_fields(&body[s..s + j]);
            if !f.is_empty() {
                records.push(f);
            }
            at = s + j + 9;
        }
    }
    (header, records)
}

/// The fields of an ADX element's body: `<NAME>value</NAME>`, APP and USERDEF as above. (USERDEF in a header, a
/// definition, is kept as USERDEFn.)
fn xml_fields(body: &str) -> Fields {
    let mut out = Fields::new();
    let mut rest = body;
    let mut userdefs = 0;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(j) = rest.find('>') else { break };
        let tag = &rest[..j];
        rest = &rest[j + 1..];
        if tag.starts_with('/') || tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let self_closing = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let mut words = tag.splitn(2, char::is_whitespace);
        let el = words.next().unwrap_or("").to_string();
        let attrs = words.next().unwrap_or("");
        let value = if self_closing {
            String::new()
        } else {
            let up = rest.to_ascii_uppercase();
            let close = format!("</{}>", el.to_ascii_uppercase());
            let Some(c) = up.find(&close) else { continue };
            let v = xml_unescape(&rest[..c]);
            rest = &rest[c + close.len()..];
            v
        };
        let name = match el.to_ascii_uppercase().as_str() {
            "APP" => format!(
                "APP_{}_{}",
                attr(attrs, "PROGRAMID").unwrap_or_default(),
                attr(attrs, "FIELDNAME").unwrap_or_default()
            )
            .to_ascii_uppercase(),
            "USERDEF" => match attr(attrs, "FIELDNAME") {
                // (a record's user-defined field: its value under its name)
                Some(n) if attr(attrs, "FIELDID").is_none() => n.to_ascii_uppercase(),
                // (a header's definition: as ADI's USERDEFn, with its type, and enumeration or range)
                n => {
                    userdefs += 1;
                    let id = attr(attrs, "FIELDID").and_then(|v| v.parse::<u32>().ok()).unwrap_or(userdefs);
                    let ty = attr(attrs, "TYPE").map(|t| format!(":{t}")).unwrap_or_default();
                    let extra = attr(attrs, "ENUM").or_else(|| attr(attrs, "RANGE")).unwrap_or_default();
                    out.insert(format!("USERDEF{id}{ty}"), format!("{}{}", n.unwrap_or(value.clone()), extra));
                    continue;
                }
            },
            other => other.to_string(),
        };
        if !name.is_empty() {
            out.insert(name, value);
        }
    }
    out
}

fn attr(attrs: &str, name: &str) -> Option<String> {
    let up = attrs.to_ascii_uppercase();
    let key = format!("{name}=");
    let mut from = 0;
    while let Some(i) = up[from..].find(&key) {
        let at = from + i;
        // (a whole attribute name)
        if at == 0 || up.as_bytes()[at - 1].is_ascii_whitespace() {
            let v = &attrs[at + key.len()..];
            let q = v.chars().next()?;
            if q == '"' || q == '\'' {
                let end = v[1..].find(q)?;
                return Some(xml_unescape(&v[1..1 + end]));
            }
            return Some(v.split_whitespace().next().unwrap_or("").to_string());
        }
        from = at + key.len();
    }
    None
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Records as an ADX file. An APP_X_Y field is written as `<APP PROGRAMID="X" FIELDNAME="Y">`; a user-defined one
/// (not ADIF's: `user_fields`, defined in the header) as `<USERDEF FIELDNAME="…">`.
pub fn write_adx(records: &[Fields], now_ms: i64, program_version: &str) -> String {
    let user = user_fields(records);
    let (d, t) = date_time(now_ms);
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ADX>\n  <HEADER>\n");
    out.push_str(&format!("    <ADIF_VER>{ADIF_VER}</ADIF_VER>\n    <CREATED_TIMESTAMP>{d} {t}</CREATED_TIMESTAMP>\n    <PROGRAMID>hl2trx</PROGRAMID>\n    <PROGRAMVERSION>{}</PROGRAMVERSION>\n", xml_escape(program_version)));
    for (i, n) in user.iter().enumerate() {
        out.push_str(&format!("    <USERDEF FIELDID=\"{}\" TYPE=\"S\">{}</USERDEF>\n", i + 1, xml_escape(n)));
    }
    out.push_str("  </HEADER>\n  <RECORDS>\n");
    for r in records {
        out.push_str("    <RECORD>\n");
        for (k, v) in ordered(r) {
            if v.is_empty() {
                continue;
            }
            let v = xml_escape(v);
            if let Some(app) = k.strip_prefix("APP_")
                && let Some((prog, field)) = app.split_once('_')
            {
                out.push_str(&format!(
                    "      <APP PROGRAMID=\"{}\" FIELDNAME=\"{}\" TYPE=\"S\">{v}</APP>\n",
                    xml_escape(prog),
                    xml_escape(field)
                ));
            } else if user.iter().any(|u| u.eq_ignore_ascii_case(k)) {
                out.push_str(&format!("      <USERDEF FIELDNAME=\"{}\">{v}</USERDEF>\n", xml_escape(k)));
            } else {
                out.push_str(&format!("      <{k}>{v}</{k}>\n"));
            }
        }
        out.push_str("    </RECORD>\n");
    }
    out.push_str("  </RECORDS>\n</ADX>\n");
    out
}

/// A file read, whichever format: its header and records.
pub fn read(text: &str) -> (Fields, Vec<Fields>) {
    if is_adx(text) { read_adx(text) } else { read_adi(text) }
}

/// The user-defined field names a header declares (USERDEFn's value up to any `,{` or `{` enumeration or range).
pub fn userdef_names(header: &Fields) -> Vec<String> {
    header
        .iter()
        .filter(|(k, _)| k.starts_with("USERDEF"))
        .map(|(_, v)| v.split(['{', ',']).next().unwrap_or("").trim().to_ascii_uppercase())
        .filter(|n| !n.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(p: &[(&str, &str)]) -> Fields {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn dates_and_times() {
        assert_eq!(when("20261211", "1345"), Some(1_796_996_700_000));
        assert_eq!(when("20261211", "134502"), Some(1_796_996_702_000));
        assert_eq!(date_time(1_796_996_702_000), ("20261211".into(), "134502".into()));
        assert_eq!(date_time(when("20000229", "000000").unwrap()), ("20000229".into(), "000000".into()));
        for bad in
            [("2026121", "1345"), ("20261311", "1345"), ("20261211", "2460"), ("20261211", "13"), ("abcdefgh", "1345")]
        {
            assert_eq!(when(bad.0, bad.1), None, "{bad:?}");
        }
    }

    #[test]
    fn bands_and_modes() {
        assert_eq!(
            [band_of(14_074_000.0), band_of(7_030_000.0), band_of(144_300_000.0), band_of(13_000_000.0)],
            ["20m", "40m", "2m", ""]
        );
        assert_eq!(mode_fields("FT4"), ("MFSK".into(), "FT4".into()));
        assert_eq!(mode_fields("FT2"), ("MFSK".into(), "FT2".into()));
        assert_eq!(mode_shown(&f(&[("MODE", "MFSK"), ("SUBMODE", "FT2")])), "FT2");
        assert_eq!(mode_fields("ft8"), ("FT8".into(), String::new()));
        assert_eq!(mode_fields("USB"), ("SSB".into(), "USB".into()));
        assert_eq!(mode_fields("CW"), ("CW".into(), String::new()));
        assert_eq!(mode_shown(&f(&[("MODE", "MFSK"), ("SUBMODE", "FT4")])), "FT4");
        assert_eq!(mode_shown(&f(&[("MODE", "rtty")])), "RTTY");
    }

    #[test]
    fn a_record_read() {
        let q = qso(&f(&[
            ("CALL", "g4abc"),
            ("QSO_DATE", "20261211"),
            ("TIME_ON", "235900"),
            ("TIME_OFF", "000130"),
            ("FREQ", "14.074150"),
            ("MODE", "FT8"),
        ]))
        .unwrap();
        assert_eq!(q.call, "G4ABC");
        assert_eq!(q.freq_hz, 14_074_150.0);
        assert_eq!(q.band, "20m");
        assert_eq!(q.mode, "FT8");
        // (ended after midnight)
        assert_eq!(q.end_ms - q.start_ms, 150_000);
        assert!(qso(&f(&[("QSO_DATE", "20261211"), ("TIME_ON", "1200")])).is_err());
        assert!(qso(&f(&[("CALL", "X1X")])).is_err());
        // a band without a frequency
        assert_eq!(
            qso(&f(&[("CALL", "K1ABC"), ("QSO_DATE", "20261211"), ("TIME_ON", "1200"), ("BAND", "40M")])).unwrap().band,
            "40m"
        );
    }

    #[test]
    fn adi_read_header_case_types_and_lengths() {
        let text = "Made by something\n<adif_ver:5>3.1.4 <USERDEF1:8:N>EPC_ZONE <programid:4>TEST <eoh>\n\
            <call:5>G4ABC<qso_date:8:d>20261211<time_on:4>1345 <freq:9>14.025000 <mode:2>CW <name:4>José <APP_N1MM_POINTS:1>1 <EPC_ZONE:2>14\n<eor>\n\
            <CALL:6>DL1XYZ <QSO_DATE:8>20261211 <TIME_ON:6>134700 <BAND:3>20m <MODE:4>MFSK <SUBMODE:3>FT4 <EOR>";
        let (h, r) = read_adi(text);
        assert_eq!(h.get("ADIF_VER").unwrap(), "3.1.4");
        assert_eq!(userdef_names(&h), ["EPC_ZONE"]);
        assert_eq!(r.len(), 2);
        // "José": 4 characters, 5 bytes: read whole either way
        assert_eq!(r[0].get("NAME").unwrap(), "José");
        assert_eq!(r[0].get("APP_N1MM_POINTS").unwrap(), "1");
        assert_eq!(r[0].get("EPC_ZONE").unwrap(), "14");
        assert_eq!(qso(&r[1]).unwrap().mode, "FT4");
        // byte-counted too
        let (_, r) = read_adi("<CALL:5>G4ABC <NAME:5>José <EOR>");
        assert_eq!(r[0].get("NAME").unwrap(), "José");
        // no header at all, with a byte-order mark too
        for t in [
            "<CALL:5>G4ABC <QSO_DATE:8>20261211 <TIME_ON:4>1345 <EOR>",
            "\u{feff}<CALL:5>G4ABC <QSO_DATE:8>20261211 <TIME_ON:4>1345 <EOR>",
        ] {
            let (h, r) = read_adi(t);
            assert!(h.is_empty());
            assert_eq!(r[0].get("CALL").unwrap(), "G4ABC");
        }
    }

    #[test]
    fn adi_round_trip_keeps_every_field() {
        let rec = f(&[
            ("CALL", "G4ABC"),
            ("QSO_DATE", "20261211"),
            ("TIME_ON", "134500"),
            ("FREQ", "14.025000"),
            ("BAND", "20m"),
            ("MODE", "CW"),
            ("RST_SENT", "599"),
            ("RST_RCVD", "579"),
            ("STX_STRING", "001"),
            ("SRX_STRING", "123"),
            ("COMMENT", "<tags> & \"quotes\""),
            ("NOTES", "line one\nline two"),
            ("APP_HL2TRX_X", "1"),
            ("MY_SIG_INFO", "G-0001"),
            ("NAME_INTL", "Ünïcode"),
        ]);
        let mut rec = rec;
        rec.insert("EPC_ZONE".into(), "14".into());
        let text = write_adi(std::slice::from_ref(&rec), 1_796_996_700_000, "0.4.2");
        assert!(text.contains("<ADIF_VER:5>3.1.5"));
        assert!(text.contains("<USERDEF1:8:S>EPC_ZONE "), "{text}");
        assert_eq!(userdef_names(&read_adi(&text).0), ["EPC_ZONE"]);
        assert!(text.contains("<PROGRAMID:6>hl2trx"));
        assert!(!text.contains("NAME_INTL"), "ADI has no _INTL fields");
        let (_, back) = read_adi(&text);
        let mut want = rec.clone();
        want.remove("NAME_INTL");
        assert_eq!(back, vec![want]);
    }

    #[test]
    fn adx_round_trip_with_app_and_user_fields() {
        let rec = f(&[
            ("CALL", "G4ABC"),
            ("QSO_DATE", "20261211"),
            ("TIME_ON", "134500"),
            ("MODE", "CW"),
            ("COMMENT", "<tags> & \"quotes\""),
            ("NAME_INTL", "Ünïcode"),
            ("APP_N1MM_POINTS", "3"),
            ("EPC_ZONE", "14"),
        ]);
        let text = write_adx(std::slice::from_ref(&rec), 1_796_996_700_000, "0.4.2");
        assert!(is_adx(&text));
        assert!(text.contains("<APP PROGRAMID=\"N1MM\" FIELDNAME=\"POINTS\""));
        assert!(text.contains("<USERDEF FIELDNAME=\"EPC_ZONE\">14</USERDEF>"));
        let (h, back) = read(&text);
        assert_eq!(userdef_names(&h), ["EPC_ZONE"]);
        assert_eq!(back, vec![rec]);
    }

    #[test]
    fn adx_as_others_write_it() {
        let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<ADX><HEADER><ADIF_VER>3.1.5</ADIF_VER><USERDEF FIELDID="1" TYPE="E" ENUM="{S,M,L}">SWEATERSIZE</USERDEF></HEADER>
<RECORDS><RECORD><QSO_DATE>19900620</QSO_DATE><TIME_ON>1523</TIME_ON><CALL>VK9NS</CALL><BAND>20M</BAND><MODE>RTTY</MODE>
<USERDEF FIELDNAME="SWEATERSIZE">M</USERDEF><APP PROGRAMID="MONOLOG" FIELDNAME="Compression" TYPE="S">off</APP></RECORD>
<RECORD><QSO_DATE>20101022</QSO_DATE><TIME_ON>0111</TIME_ON><CALL>ON4UN</CALL><BAND>40M</BAND><MODE>PSK</MODE><SUBMODE>PSK63</SUBMODE><FREQ>7.0378</FREQ></RECORD>
</RECORDS></ADX>"#;
        let (h, r) = read(text);
        assert_eq!(h.get("USERDEF1:E").unwrap(), "SWEATERSIZE{S,M,L}");
        assert_eq!(userdef_names(&h), ["SWEATERSIZE"]);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].get("SWEATERSIZE").unwrap(), "M");
        assert_eq!(r[0].get("APP_MONOLOG_COMPRESSION").unwrap(), "off");
        let q = qso(&r[1]).unwrap();
        assert_eq!(
            (q.call.as_str(), q.band.as_str(), q.mode.as_str(), q.freq_hz),
            ("ON4UN", "40m", "PSK63", 7_037_800.0)
        );
    }
}
