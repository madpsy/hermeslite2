//! WSPR spots as the skimmer reads and reports them (its wspr.cpp, ported): a decode from wsprd's
//! ALL_WSPR.TXT line, one a call for wsprnet, one a call and mode for PSK Reporter, only calls cty.dat knows, and
//! the line wsprnet's MEPT upload takes. The page's wsprd (the skimmer's own, built to WebAssembly) gives each
//! decode's ALL_WSPR.TXT line, as the skimmer's in-process wsprd does; the server reads it as the skimmer does.

use super::cty::CtyDat;

/// A WSPR spot. (WSPR-2's, or FST4W's: `super::fst4w`.)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    /// YYMMDD and HHMM (UTC), the period's start.
    pub date: String,
    pub time: String,
    pub sync: f64,
    pub snr: i32,
    pub dt: f64,
    pub freq_mhz: f64,
    pub call: String,
    pub grid: String,
    pub dbm: i32,
    /// An FST4W type 3's may have none (always known in WSPR's lines).
    pub dbm_known: bool,
    pub message: String,
    pub drift: i32,
    /// SNR to 0.1 dB where the decoder gives it (WSPR's: the whole dB).
    pub snr_db: f64,
    pub hard_errors: i32,
    /// Its mode's code at wsprnet, if not WSPR-2's.
    pub wsprnet_mode: Option<i32>,
}

/// WSPR-2's code in a MEPT line's last field (WSJT-X's encode_mode()).
pub const WSPRNET_MODE_W2: i32 = 2;

/// The whitespace-separated words of a line (C's isspace).
pub(super) fn words(s: &str) -> Vec<&str> {
    s.split([' ', '\t', '\n', '\x0b', '\x0c', '\r']).filter(|w| !w.is_empty()).collect()
}

/// strtod, the whole string a number.
fn number(s: &str) -> Option<f64> {
    s.parse::<f64>().ok()
}

fn integer(s: &str) -> Option<i32> {
    let d = number(s)?;
    if d != d.floor() {
        return None;
    }
    Some(d as i32)
}

/// A call as the decoders print it: a resolved hash's brackets off; nothing for an unresolved one.
pub(super) fn call_of(w: &str) -> Option<String> {
    if w.contains("<...>") {
        return None;
    }
    let mut c = w;
    if c.len() > 2 && c.starts_with('<') && c.ends_with('>') {
        c = &c[1..c.len() - 1];
    }
    (!c.is_empty()).then(|| c.to_string())
}

/// A WSPR decode from its ALL_WSPR.TXT line:
///   261010 1200 -18 -0.02  14.0970040  K1ABC FN42 37           0  0.56  1  1    0  0   0     1 33931
/// (date, time, snr, dt, MHz, the message's two or three words, drift, sync, then wsprd's own fields; the 7th
/// after the message its hard errors).
pub fn parse_all_wspr(line: &str) -> Option<Spot> {
    let w = words(line);
    if w.len() != 16 && w.len() != 17 {
        return None;
    }
    let nmsg = w.len() - 14;
    let mut s = Spot { dbm_known: true, ..Default::default() };
    if w[0].len() != 6 || w[1].len() != 4 {
        return None;
    }
    s.date = w[0].into();
    s.time = w[1].into();
    s.snr = integer(w[2])?;
    s.dt = number(w[3])?;
    s.freq_mhz = number(w[4])?;
    s.call = call_of(w[5])?;
    if nmsg == 3 {
        s.grid = w[6].into();
        s.dbm = integer(w[7])?;
    } else {
        s.dbm = integer(w[6])?;
    }
    s.message = w[5..5 + nmsg].join(" ");
    let at = 5 + nmsg;
    s.drift = integer(w[at])?;
    s.sync = number(w[at + 1])?;
    s.snr_db = s.snr as f64;
    s.hard_errors = integer(w[at + 6]).unwrap_or(-1);
    Some(s)
}

/// One spot per key, the best SNR, in the order first heard.
fn best_by<K: Ord>(spots: &[Spot], key: impl Fn(&Spot) -> K) -> Vec<Spot> {
    let mut out: Vec<Spot> = Vec::new();
    let mut at: std::collections::BTreeMap<K, usize> = Default::default();
    for s in spots {
        match at.get(&key(s)) {
            None => {
                at.insert(key(s), out.len());
                out.push(s.clone());
            }
            Some(&i) => {
                if s.snr_db > out[i].snr_db {
                    out[i] = s.clone();
                }
            }
        }
    }
    out
}

/// One spot per call, the best SNR; in the order first heard.
pub fn best_per_call(spots: &[Spot]) -> Vec<Spot> {
    best_by(spots, |s| s.call.clone())
}

/// One spot per call and mode, the best SNR, in the order first heard (the pages' WSPR is one mode).
pub fn best_per_call_and_mode(spots: &[Spot]) -> Vec<Spot> {
    best_by(spots, |s| (s.call.clone(), WSPRNET_MODE_W2))
}

/// What the skimmer reports: only senders whose call is an entity cty.dat knows (None: none known, so none).
pub fn reportable(s: &Spot, cty: Option<&CtyDat>) -> bool {
    cty.is_some_and(|c| c.lookup(&s.call).is_some())
}

/// wsprnet: one spot a call (best_per_call()), with a power.
pub fn for_wsprnet(spots: &[Spot], cty: Option<&CtyDat>) -> Vec<Spot> {
    best_per_call(spots).into_iter().filter(|s| s.dbm_known && reportable(s, cty)).collect()
}

/// PSK Reporter: a spot with a locator.
pub fn for_pskreporter(s: &Spot, cty: Option<&CtyDat>) -> bool {
    !s.grid.is_empty() && reportable(s, cty)
}

/// The line wsprnet.org's MEPT upload takes: "%6s %4s %5.2f %3d %5.2f %12.7f %-14s %-6s %2d %2d %4d" (date time
/// sync snr dt freq call grid dbm drift mode).
pub fn mept_line(s: &Spot) -> String {
    let mode = s.wsprnet_mode.unwrap_or(WSPRNET_MODE_W2);
    format!(
        "{:>6} {:>4} {:5.2} {:3} {:5.2} {:12.7} {:<14} {:<6} {:2} {:2} {:4}",
        s.date, s.time, s.sync, s.snr, s.dt, s.freq_mhz, s.call, s.grid, s.dbm, s.drift, mode
    )
}

/// A period's name, "YYMMDD_HHMM" (UTC), from its start (ms since 1970).
pub fn period_name(start_ms: i64) -> String {
    let t = start_ms.div_euclid(1000);
    let days = t.div_euclid(86400);
    let secs = t.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!("{:02}{:02}{:02}_{:02}{:02}", y.rem_euclid(100), m, d, secs / 3600, secs % 3600 / 60)
}

/// Days since 1970-01-01 to (year, month, day) (Howard Hinnant's civil_from_days).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_all_wspr_line_read_as_the_skimmer_reads_it() {
        // (the skimmer's tests/test_wsprd.cpp's line, as its wsprd and the pages' write it)
        let s = parse_all_wspr(
            "261010 1200 -18 -0.02  14.0970040  K1ABC FN42 37           0  0.56  1  1    0  0   0     1 33931\n",
        )
        .unwrap();
        assert_eq!(
            (s.date.as_str(), s.time.as_str(), s.snr, s.dt, s.freq_mhz),
            ("261010", "1200", -18, -0.02, 14.097004)
        );
        assert_eq!(
            (s.call.as_str(), s.grid.as_str(), s.dbm, s.drift, s.sync, s.hard_errors),
            ("K1ABC", "FN42", 37, 0, 0.56, 0)
        );
        assert_eq!(s.message, "K1ABC FN42 37");
        assert!(s.dbm_known);
        assert_eq!(mept_line(&s), "261010 1200  0.56 -18 -0.02   14.0970040 K1ABC          FN42   37  0    2");
        // A type 2 (a compound call, no locator); a type 3 with its call resolved; one not resolved: none.
        let s = parse_all_wspr(
            "261008 1200 -12  1.50  14.0970770  K1ABC/P 23           2  0.52  1  1    0  0   0     1 33931",
        )
        .unwrap();
        assert_eq!((s.call.as_str(), s.grid.as_str(), s.dbm, s.drift), ("K1ABC/P", "", 23, 2));
        assert_eq!(mept_line(&s), "261008 1200  0.52 -12  1.50   14.0970770 K1ABC/P               23  2    2");
        let s = parse_all_wspr(
            "261008 1200 -18 -0.20  14.0970330  <PJ4/K1ABC> FK52UD 37  0  0.41  1  1    0  0   0     1 33931",
        )
        .unwrap();
        assert_eq!(
            (s.call.as_str(), s.grid.as_str(), s.message.as_str()),
            ("PJ4/K1ABC", "FK52UD", "<PJ4/K1ABC> FK52UD 37")
        );
        assert!(
            parse_all_wspr("261008 1200 -18 -0.20  14.0970330  <...> FK52UD 37  0  0.41  1  1    0  0   0     1 33931")
                .is_none()
        );
        // Not a decode line.
        assert!(parse_all_wspr("<DecodeFinished>   0   1        0").is_none());
        assert!(parse_all_wspr("").is_none());
    }

    #[test]
    fn mept_lines_as_printf_writes_them() {
        let s = Spot {
            date: "261008".into(),
            time: "1200".into(),
            sync: 0.5,
            snr: -20,
            dt: 0.1,
            freq_mhz: 14.0971,
            call: "K1ABC".into(),
            grid: "FN42".into(),
            dbm: 30,
            dbm_known: true,
            ..Default::default()
        };
        assert_eq!(mept_line(&s), "261008 1200  0.50 -20  0.10   14.0971000 K1ABC          FN42   30  0    2");
        // printf's rounding (the binary value's, half to even when exact) and widths running over.
        let s = Spot {
            sync: 0.125,
            dt: -0.005,
            snr: -100,
            freq_mhz: 144.4891235,
            dbm: 60,
            drift: -4,
            call: "PJ4/K1ABCDEFGHIJ".into(),
            ..s
        };
        assert_eq!(mept_line(&s), "261008 1200  0.12 -100 -0.01  144.4891235 PJ4/K1ABCDEFGHIJ FN42   60 -4    2");
    }

    #[test]
    fn one_a_call_the_best_in_the_order_first_heard() {
        let sp = |call: &str, snr: i32, dbm_known: bool| Spot {
            call: call.into(),
            snr,
            snr_db: snr as f64,
            dbm_known,
            grid: "FN42".into(),
            ..Default::default()
        };
        let all = vec![
            sp("B1B", -20, true),
            sp("A1A", -25, true),
            sp("B1B", -10, true),
            sp("A1A", -25, true),
            sp("C1C", -5, false),
        ];
        let best = best_per_call(&all);
        assert_eq!(
            best.iter().map(|s| (s.call.as_str(), s.snr)).collect::<Vec<_>>(),
            [("B1B", -10), ("A1A", -25), ("C1C", -5)]
        );
        // Only what cty.dat knows; wsprnet's with a power; none without cty.dat.
        let cty = CtyDat::parse("Fake:5:8:NA:40.00:75.00:5.0:K:\n    B,C;\n");
        assert_eq!(for_wsprnet(&all, Some(&cty)).iter().map(|s| s.call.as_str()).collect::<Vec<_>>(), ["B1B"]);
        assert!(for_wsprnet(&all, None).is_empty());
        assert!(for_pskreporter(&best[2], Some(&cty)));
        assert!(!for_pskreporter(&Spot { grid: String::new(), ..best[2].clone() }, Some(&cty)));
        assert!(!for_pskreporter(&best[1], Some(&cty)));
    }

    #[test]
    fn period_names() {
        assert_eq!(period_name(1791462600_000 - 30 * 60_000), "261008_1200");
        assert_eq!(period_name(0), "700101_0000");
        assert_eq!(period_name(951_782_400_000), "000229_0000");
        assert_eq!(period_name(4_102_444_740_000), "991231_2359");
        assert_eq!(period_name(4_107_542_340_000), "000228_2359");
    }
}
