//! A contest's QSOs as a Cabrillo 3.0 log (https://wwrof.org/cabrillo/), for sending to the contest's sponsor: its
//! header (the station's call, the categories and the operator's details as given), a QSO line for each of the
//! contest's QSOs between two dates, oldest first, and the end.
//!
//! A QSO's frequency is given in kHz below 30 MHz, else as the band's Cabrillo name (50, 70, 144 ... 241G, LIGHT);
//! its mode as one of CW, PH, FM, RY or DG (every digital mode), PSK's as another code where the contest's sponsor asks
//! for one (the RSGB's: PS, PK or PM). The exchange is the RST, then the serial number
//! (STX/SRX, three digits at least) and the rest of the exchange (STX_STRING/SRX_STRING) as logged, each side's
//! placeholder given when the other side has one, so the columns line up.

use crate::adif::Fields;
use crate::db::Db;

/// The header's details: those left empty are left out (the categories are always given).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Header {
    pub contest: String,
    pub callsign: String,
    pub claimed_score: String,
    pub operators: String,
    pub club: String,
    pub name: String,
    pub address: String,
    pub address_city: String,
    pub address_state_province: String,
    pub address_postalcode: String,
    pub address_country: String,
    pub soapbox: String,
    pub grid_locator: String,
    pub category_overlay: String,
    pub category_transmitter: String,
    pub category_station: String,
    pub category_power: String,
    pub category_mode: String,
    pub category_band: String,
    pub category_assisted: String,
    pub category_operator: String,
    pub email: String,
    pub location: String,
    pub category_time: String,
    /// The program that made it (CREATED-BY).
    pub created_by: String,
}

/// The log's start: its header lines.
pub fn header(h: &Header) -> String {
    let mut out = String::new();
    let opt = |out: &mut String, k: &str, v: &str| {
        if !php_empty(v) {
            out.push_str(&format!("{k}: {v}\r\n"));
        }
    };
    let all = |out: &mut String, k: &str, v: &str| out.push_str(&format!("{k}: {v}\r\n"));
    all(&mut out, "START-OF-LOG", "3.0");
    all(&mut out, "CONTEST", &h.contest);
    all(&mut out, "CALLSIGN", &h.callsign);
    opt(&mut out, "CLAIMED-SCORE", &h.claimed_score);
    opt(&mut out, "OPERATORS", &h.operators);
    opt(&mut out, "CLUB", &h.club);
    all(&mut out, "CATEGORY-OPERATOR", &h.category_operator);
    all(&mut out, "CATEGORY-BAND", &h.category_band);
    all(&mut out, "CATEGORY-ASSISTED", &h.category_assisted);
    all(&mut out, "CATEGORY-MODE", &h.category_mode);
    all(&mut out, "CATEGORY-POWER", &h.category_power);
    all(&mut out, "CATEGORY-STATION", &h.category_station);
    all(&mut out, "CATEGORY-TRANSMITTER", &h.category_transmitter);
    opt(&mut out, "CATEGORY-OVERLAY", &h.category_overlay);
    opt(&mut out, "CATEGORY-TIME", &h.category_time);
    opt(&mut out, "LOCATION", &h.location);
    opt(&mut out, "NAME", &h.name);
    opt(&mut out, "ADDRESS", &h.address);
    opt(&mut out, "ADDRESS-CITY", &h.address_city);
    opt(&mut out, "ADDRESS-STATE-PROVINCE", &h.address_state_province);
    opt(&mut out, "ADDRESS-POSTALCODE", &h.address_postalcode);
    opt(&mut out, "ADDRESS-COUNTRY", &h.address_country);
    opt(&mut out, "EMAIL", &h.email);
    opt(&mut out, "SOAPBOX", &h.soapbox);
    opt(&mut out, "GRID-LOCATOR", &h.grid_locator);
    all(&mut out, "CREATED-BY", &h.created_by);
    out
}

/// The log's end.
pub const FOOTER: &str = "END-OF-LOG:";

/// What counts as nothing in a header's field: empty, or "0".
fn php_empty(v: &str) -> bool {
    v.is_empty() || v == "0"
}

/// A frequency (ADIF's FREQ, MHz) in whole Hz, as a logbook keeps it: None if it isn't a number.
pub fn freq_hz(mhz: &str) -> Option<u64> {
    let t = mhz.trim();
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if (whole.is_empty() && frac.is_empty())
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let w: u64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    // (to the Hz: the seventh decimal and on rounded)
    let mut f: String = frac.chars().take(6).collect();
    while f.len() < 6 {
        f.push('0');
    }
    let mut hz = w.checked_mul(1_000_000)?.checked_add(f.parse::<u64>().ok()?)?;
    if frac.as_bytes().get(6).is_some_and(|&d| d >= b'5') {
        hz += 1;
    }
    Some(hz)
}

/// A QSO's frequency as Cabrillo gives it: kHz (whole) to 30 MHz, a band's name above ("50", "144", "1.2G",
/// "LIGHT"), the kHz above where no band is; "" when not known.
pub fn freq_text(hz: Option<u64>) -> String {
    let Some(hz) = hz else { return String::new() };
    let digits = hz.to_string();
    if digits.len() <= 3 {
        return String::new();
    }
    let khz = hz / 1000;
    if khz <= 30_000 {
        return khz.to_string();
    }
    const BANDS: &[(u64, u64, &str)] = &[
        (241_000_000, 250_000_000, "241G"),
        (134_000_000, 141_000_000, "134G"),
        (122_250_000, 123_000_000, "122G"),
        (75_500_000, 81_500_000, "75G"),
        (47_000_000, 47_200_000, "47G"),
        (24_000_000, 24_250_000, "24G"),
        (10_000_000, 10_500_000, "10G"),
        (5_650_000, 5_850_000, "5.7G"),
        (3_400_000, 3_475_000, "3.4G"),
        (2_320_000, 2_450_000, "2.3G"),
        (1_240_000, 1_300_000, "1.2G"),
        (902_000, 928_000, "902"),
        (430_000, 440_000, "432"),
        (222_000, 225_000, "222"),
        (144_000, 146_000, "144"),
        (70_150, 70_210, "70"),
        (50_000, 52_000, "50"),
    ];
    if khz > 250_000_000 {
        return "LIGHT".into();
    }
    BANDS.iter().find(|(lo, hi, _)| (*lo..=*hi).contains(&khz)).map_or_else(|| khz.to_string(), |b| b.2.to_string())
}

/// PSK's code as asked for: PS, PK or PM, else Cabrillo 3.0's for every digital mode.
pub fn psk_code(asked: &str) -> &'static str {
    ["PS", "PK", "PM"].into_iter().find(|c| c.eq_ignore_ascii_case(asked.trim())).unwrap_or("DG")
}

/// ADIF's mode as one of Cabrillo's five: CW, PH (phone), FM, RY (RTTY), DG (the rest: the digital modes); PSK (of any
/// speed) as `psk`.
pub fn mode_text(mode: &str, psk: &'static str) -> &'static str {
    match mode {
        "CW" => "CW",
        "SSB" | "AM" | "LSB" | "USB" | "PH" => "PH",
        "FM" => "FM",
        "RTTY" | "RY" => "RY",
        m if m.contains("PSK") => psk,
        _ => "DG",
    }
}

/// A serial number's text as a whole number (its leading number: "12" 12, "12a" 12, "x" 0, " -3" -3, "1e3" 1000).
pub fn leading_int(s: &str) -> i64 {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\u{b}', '\u{c}']);
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let digits_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut int_end = i;
    let mut float = false;
    if i < b.len() && b[i] == b'.' {
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > i + 1 || i > digits_start {
            float = j > i + 1;
            i = j;
            int_end = i;
        }
    }
    if int_end == digits_start {
        return 0;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let e0 = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > e0 {
            float = true;
            int_end = j;
        }
    }
    let num = &t[..int_end];
    if float {
        let v: f64 = num.parse().unwrap_or(0.0);
        if v.is_finite() && v.abs() < 9.2e18 { v.trunc() as i64 } else { 0 }
    } else {
        num.parse::<i64>().unwrap_or(if num.starts_with('-') { i64::MIN } else { i64::MAX })
    }
}

/// A field as given: None when not logged or empty (as a log keeps an empty field: not at all).
fn given<'a>(f: &'a Fields, k: &str) -> Option<&'a str> {
    f.get(k).map(String::as_str).filter(|v| !v.is_empty())
}

/// A QSO's line: `station` is the callsign it was made as (the log's), `psk` PSK's mode code (`psk_code`).
pub fn qso_line(f: &Fields, station: &str, psk: &'static str) -> String {
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let freq = freq_text(given(f, "FREQ").and_then(freq_hz));
    let date = get("QSO_DATE");
    let date =
        if date.len() == 8 { format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..]) } else { date.to_string() };
    let time: String = get("TIME_ON").chars().take(4).collect();
    let mut s =
        format!("QSO: {freq:>6} {} {date} {time} {station:<13} {:>3} ", mode_text(get("MODE"), psk), get("RST_SENT"));
    let stx = given(f, "STX");
    let stx_string = after_serial(get("STX_STRING"), stx);
    if let Some(n) = stx {
        s.push_str(&format!("{:<6} ", format!("{:03}", leading_int(n))));
    }
    if !stx_string.is_empty() {
        s.push_str(stx_string);
        s.push(' ');
    }
    s.push_str(&format!("{:<13} {:>3} ", get("CALL"), get("RST_RCVD")));
    if let Some(n) = given(f, "SRX") {
        s.push_str(&format!("{:<6} ", format!("{:03}", leading_int(n))));
    } else if stx.is_some() {
        // (a serial-number exchange, none received logged: its place kept)
        s.push_str(&format!("{:<6} ", "000"));
    }
    let srx_string = after_serial(get("SRX_STRING"), given(f, "SRX"));
    if !srx_string.is_empty() {
        s.push_str(srx_string);
        s.push(' ');
    } else if !stx_string.is_empty() {
        s.push_str(&format!("{:<6} ", "?"));
    }
    s.push_str("0\n");
    s
}

/// The rest of an exchange as logged here, after the serial number that's also its STX/SRX: this logger keeps the
/// whole exchange ("5NN 005 IO86") with the serial as a number too, where the reference's logs keep only the rest
/// ("IO86"); the serial isn't then written twice. An exchange that doesn't start with that serial (after a
/// report, if it has one) is as logged.
pub fn after_serial<'a>(exch: &'a str, serial: Option<&str>) -> &'a str {
    let Some(n) = serial.map(leading_int) else { return exch };
    let t = exch.trim_start();
    // (a report first, 59, 599 or 5NN, when a number follows it)
    let (first, after) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
    let after = after.trim_start();
    let is_rst = (2..=3).contains(&first.len())
        && first.starts_with('5')
        && first[1..].chars().all(|c| c.is_ascii_digit() || c.eq_ignore_ascii_case(&'N'));
    let rest = if is_rst && after.starts_with(|c: char| c.is_ascii_digit()) { after } else { t };
    let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    if digits == 0 || rest[..digits].parse::<i64>().ok() != Some(n) {
        return exch;
    }
    rest[digits..].trim()
}

/// The QSOs of a contest (its CONTEST_ID) in a logbook, from a day to a day (YYYYMMDD; inclusive; None: from the
/// first, to the last), oldest first.
pub fn contest_qsos(db: &Db, book: i64, contest: &str, from: Option<&str>, to: Option<&str>) -> Vec<Fields> {
    let want = contest.trim();
    db.qsos_all(book)
        .into_iter()
        .filter(|f| f.get("CONTEST_ID").is_some_and(|c| c.trim().eq_ignore_ascii_case(want)))
        .filter(|f| {
            let d = f.get("QSO_DATE").map(String::as_str).unwrap_or("");
            from.is_none_or(|from| d >= from) && to.is_none_or(|to| d <= to)
        })
        .collect()
}

/// The whole log.
pub fn log(h: &Header, qsos: &[Fields], station: &str, psk: &'static str) -> String {
    let mut s = header(h);
    for q in qsos {
        s.push_str(&qso_line(q, station, psk));
    }
    s.push_str(FOOTER);
    s
}

/// A logbook's contests: each CONTEST_ID logged (as first logged), with the days it has QSOs on (YYYYMMDD,
/// oldest first).
pub fn contests(db: &Db, book: i64) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for f in db.qsos_all(book) {
        let Some(c) = f.get("CONTEST_ID").map(|c| c.trim()).filter(|c| !c.is_empty()) else {
            continue;
        };
        let d = f.get("QSO_DATE").cloned().unwrap_or_default();
        let i = match out.iter().position(|(k, _)| k.eq_ignore_ascii_case(c)) {
            Some(i) => i,
            None => {
                out.push((c.to_string(), Vec::new()));
                out.len() - 1
            }
        };
        if !d.is_empty() && !out[i].1.contains(&d) {
            out[i].1.push(d);
        }
    }
    for (_, days) in &mut out {
        days.sort();
    }
    out.sort_by_key(|a| a.0.to_ascii_uppercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_serial_not_written_twice() {
        assert_eq!(after_serial("005 IO86", Some("5")), "IO86");
        assert_eq!(after_serial("5NN 005 IO86", Some("5")), "IO86");
        assert_eq!(after_serial("599 12", Some("12")), "");
        assert_eq!(after_serial("59", Some("59")), "");
        assert_eq!(after_serial("IO86", Some("5")), "IO86");
        assert_eq!(after_serial("006 IO86", Some("5")), "006 IO86");
        assert_eq!(after_serial("005 IO86", None), "005 IO86");
        let f: Fields = [
            ("CALL", "G4ABC"),
            ("FREQ", "14.012"),
            ("MODE", "CW"),
            ("QSO_DATE", "20261216"),
            ("TIME_ON", "1200"),
            ("RST_SENT", "599"),
            ("RST_RCVD", "599"),
            ("STX", "5"),
            ("STX_STRING", "005"),
            ("SRX", "17"),
            ("SRX_STRING", "017"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        assert_eq!(
            qso_line(&f, "M9PSY", "DG"),
            "QSO:  14012 CW 2026-12-16 1200 M9PSY         599 005    G4ABC         599 017    0\n"
        );
    }

    fn f(kv: &[(&str, &str)]) -> Fields {
        kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn frequencies() {
        assert_eq!(freq_hz("14.074"), Some(14_074_000));
        assert_eq!(freq_hz("7.0255"), Some(7_025_500));
        assert_eq!(freq_hz("144.30000049"), Some(144_300_000));
        assert_eq!(freq_hz("144.3000005"), Some(144_300_001));
        assert_eq!(freq_hz(".5"), Some(500_000));
        assert_eq!(freq_hz("x"), None);
        assert_eq!(freq_text(Some(14_074_999)), "14074");
        assert_eq!(freq_text(Some(30_000_999)), "30000");
        assert_eq!(freq_text(Some(50_313_000)), "50");
        assert_eq!(freq_text(Some(70_200_000)), "70");
        assert_eq!(freq_text(Some(70_300_000)), "70300");
        assert_eq!(freq_text(Some(432_100_000)), "432");
        assert_eq!(freq_text(Some(1_296_000_000)), "1.2G");
        assert_eq!(freq_text(Some(241_000_000_000)), "241G", "241 GHz is its own band");
        assert_eq!(freq_text(Some(300_000_000_000)), "LIGHT");
        assert_eq!(freq_text(Some(999)), "");
        assert_eq!(freq_text(None), "");
    }

    #[test]
    fn psk_as_the_sponsor_asks() {
        assert_eq!(["PS", "pk", " PM ", "DG", "", "XX"].map(psk_code), ["PS", "PK", "PM", "DG", "DG", "DG"]);
        // (ADIF's PSK63 is PSK with a submode; other logs' may be the mode itself)
        for (mode, dg, ps) in [
            ("PSK", "DG", "PS"),
            ("PSK63", "DG", "PS"),
            ("QPSK31", "DG", "PS"),
            ("RTTY", "RY", "RY"),
            ("FT8", "DG", "DG"),
        ] {
            assert_eq!((mode_text(mode, "DG"), mode_text(mode, "PS")), (dg, ps), "{mode}");
        }
        let q = f(&[
            ("CALL", "G4ODV"),
            ("QSO_DATE", "20150211"),
            ("TIME_ON", "2057"),
            ("FREQ", "3.581"),
            ("MODE", "PSK"),
            ("SUBMODE", "PSK63"),
            ("RST_SENT", "599"),
            ("RST_RCVD", "599"),
            ("STX", "6"),
            ("SRX", "34"),
        ]);
        assert!(
            log(&Header::default(), &[q], "M6QRV", "PS")
                .contains("\r\nQSO:   3581 PS 2015-02-11 2057 M6QRV         599 006    G4ODV         599 034    0\n")
        );
    }

    #[test]
    fn serial_numbers() {
        for (s, n) in [
            ("12", 12),
            ("012", 12),
            ("12a", 12),
            ("x", 0),
            (" -3", -3),
            ("1e3", 1000),
            ("1.9", 1),
            (".5", 0),
            ("+7", 7),
            ("", 0),
            ("-", 0),
        ] {
            assert_eq!(leading_int(s), n, "{s:?}");
        }
    }

    #[test]
    fn lines() {
        let q = f(&[
            ("CALL", "G4ABC"),
            ("QSO_DATE", "20261210"),
            ("TIME_ON", "101559"),
            ("FREQ", "14.0255"),
            ("MODE", "CW"),
            ("RST_SENT", "599"),
            ("RST_RCVD", "579"),
            ("STX", "5"),
            ("SRX", "123"),
        ]);
        assert_eq!(
            qso_line(&q, "M9PSY", "DG"),
            "QSO:  14025 CW 2026-12-10 1015 M9PSY         599 005    G4ABC         579 123    0\n"
        );
        let q = f(&[
            ("CALL", "K1ABC"),
            ("QSO_DATE", "20261210"),
            ("TIME_ON", "1200"),
            ("FREQ", "7.2"),
            ("MODE", "SSB"),
            ("STX_STRING", "IO86"),
        ]);
        assert_eq!(
            qso_line(&q, "M9PSY", "DG"),
            "QSO:   7200 PH 2026-12-10 1200 M9PSY             IO86 K1ABC             ?      0\n"
        );
        let h = Header {
            contest: "CQ-WW-CW".into(),
            callsign: "M9PSY".into(),
            created_by: "hl2trx".into(),
            ..Default::default()
        };
        let l = log(&h, &[q], "M9PSY", "DG");
        assert!(
            l.starts_with("START-OF-LOG: 3.0\r\nCONTEST: CQ-WW-CW\r\nCALLSIGN: M9PSY\r\nCATEGORY-OPERATOR: \r\n"),
            "{l}"
        );
        assert!(l.ends_with("0\nEND-OF-LOG:"), "{l}");
    }

    #[test]
    fn a_contests_qsos() {
        let d = Db::memory();
        let b = d
            .logbook_create(&crate::logbook::Logbook {
                name: "Contest".into(),
                station_call: "M9PSY".into(),
                ..Default::default()
            })
            .unwrap();
        let add = |c: &str, date: &str, time: &str, call: &str| {
            d.qso_add(
                b,
                &f(&[
                    ("CALL", call),
                    ("QSO_DATE", date),
                    ("TIME_ON", time),
                    ("CONTEST_ID", c),
                    ("MODE", "CW"),
                    ("FREQ", "14.025"),
                ]),
            )
            .unwrap();
        };
        add("CQ-WW-CW", "20261129", "0001", "K1ABC");
        add("CQ-WW-CW", "20261128", "2359", "G4ABC");
        add("cq-ww-cw ", "20261130", "0000", "DL1XYZ");
        add("ARRL-10", "20261212", "0000", "W1AW");
        add("", "20261128", "1200", "F5AAA");
        let c = contests(&d, b);
        assert_eq!(
            c,
            vec![
                ("ARRL-10".to_string(), vec!["20261212".to_string()]),
                ("CQ-WW-CW".to_string(), vec!["20261128".into(), "20261129".into(), "20261130".into()])
            ]
        );
        let calls = |q: Vec<Fields>| q.iter().map(|f| f["CALL"].clone()).collect::<Vec<_>>();
        assert_eq!(
            calls(contest_qsos(&d, b, "CQ-WW-CW", None, None)),
            ["G4ABC", "K1ABC", "DL1XYZ"],
            "oldest first, its id in any case"
        );
        assert_eq!(calls(contest_qsos(&d, b, "cq-ww-cw", Some("20261129"), Some("20261129"))), ["K1ABC"]);
    }
}
