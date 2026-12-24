//! FST4W's spots: a decode from the page as a WSPR spot, for WSPRnet under FST4W's code for its period.

use super::wspr::{Spot, call_of, period_name};
use super::{Cycle, FtHeard};

/// A cycle's period, s, if it's FST4W's ("FST4W-120").
pub fn period(mode: &str) -> Option<u32> {
    mode.strip_prefix("FST4W-")?.parse().ok().filter(|p| [120, 300, 900, 1_800].contains(p))
}

/// WSPRnet's code for it (WSJT-X's encode_mode()): its minutes, but 3 for two minutes, 2 being WSPR's.
fn code(period_s: u32) -> i32 {
    if period_s == 120 { 3 } else { period_s as i32 / 60 }
}

/// The cycle's decodes as spots: "K1ABC FN42 37", "PJ4/K1ABC 37" or "<PJ4/K1ABC> FK52UD" (which has no power).
pub fn spots(c: &Cycle, period_s: u32) -> Vec<Spot> {
    let name = period_name(c.period_ms);
    let (date, time) = name.split_once('_').unwrap_or_default();
    let spot = |h: &FtHeard| {
        let w: Vec<&str> = h.message.split_whitespace().collect();
        let (call, rest) = w.split_first()?;
        let (grid, dbm) = match rest {
            [g, p] => (*g, Some(p.parse().ok()?)),
            [x] => x.parse().map_or((*x, None), |p| ("", Some(p))),
            _ => return None,
        };
        Some(Spot {
            date: date.into(),
            time: time.into(),
            snr: h.snr,
            snr_db: h.snr as f64,
            dt: h.dt as f64,
            freq_mhz: (c.dial_hz + h.freq as f64) / 1e6,
            call: call_of(call)?,
            grid: grid.into(),
            dbm: dbm.unwrap_or(0),
            dbm_known: dbm.is_some(),
            message: w.join(" "),
            wsprnet_mode: Some(code(period_s)),
            ..Default::default()
        })
    };
    c.ft.iter().filter_map(spot).collect()
}

#[cfg(test)]
mod tests {
    use super::super::wspr::mept_line;
    use super::*;

    fn cycle(mode: &str, messages: &[&str]) -> Cycle {
        Cycle {
            mode: mode.into(),
            dial_hz: 474_200.0,
            period_ms: 1_791_460_800_000,
            ft: messages
                .iter()
                .map(|m| FtHeard {
                    snr: -31,
                    dt: 0.12,
                    freq: 1_512.4,
                    message: m.to_string(),
                    low_confidence: false,
                    ap: 0,
                })
                .collect(),
            wspr: vec![],
        }
    }

    #[test]
    fn each_period_has_its_code() {
        for (mode, code) in [("FST4W-120", 3), ("FST4W-300", 5), ("FST4W-900", 15), ("FST4W-1800", 30)] {
            let p = period(mode).unwrap();
            let s = spots(&cycle(mode, &["K1ABC FN42 37"]), p);
            assert_eq!(
                mept_line(&s[0]),
                format!("261008 1200  0.00 -31  0.12    0.4757124 K1ABC          FN42   37  0 {code:4}")
            );
        }
        for m in ["FST4W", "FST4W-60", "FST4-120", "WSPR", "FST4W-x"] {
            assert_eq!(period(m), None, "{m}");
        }
    }

    #[test]
    fn every_kind_of_message() {
        let c = cycle(
            "FST4W-120",
            &["K1ABC FN42 37", "PJ4/K1ABC 37", "<PJ4/K1ABC> FK52UD", "<...> FK52UD", "K1ABC", "", "A B C D"],
        );
        let s = spots(&c, 120);
        let got: Vec<_> = s.iter().map(|s| (s.call.as_str(), s.grid.as_str(), s.dbm, s.dbm_known)).collect();
        assert_eq!(got, [("K1ABC", "FN42", 37, true), ("PJ4/K1ABC", "", 37, true), ("PJ4/K1ABC", "FK52UD", 0, false)]);
    }
}
