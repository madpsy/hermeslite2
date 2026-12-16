//! Club Log's matches and eQSL's inbox page against a reference implementation's answers (tests/data/
//! clublog_golden.json): getmatches.php's answers read, bands as numbers, the QSO each match is for, and the link
//! to the file on eQSL's page.

use serde_json::Value;
use station::confirm::{self, ClublogError, ClublogMatch, EqslInbox};

fn golden() -> Value {
    serde_json::from_str(include_str!("data/clublog_golden.json")).expect("the golden file")
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

#[test]
fn clublog_answers() {
    let g = golden();
    for c in g["parse"].as_array().unwrap() {
        let got = confirm::clublog_matches(&s(&c[0]));
        let want = &c[1];
        match want["error"].as_str() {
            Some(e) => {
                let e = match e {
                    "login" => ClublogError::Login,
                    "callsign" => ClublogError::Callsign,
                    "html" => ClublogError::Html,
                    _ => ClublogError::Json,
                };
                assert_eq!(got, Err(e), "{:?}", c[0]);
            }
            None => {
                let w: Vec<ClublogMatch> = want["matches"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| ClublogMatch {
                        call: s(&m["call"]),
                        time: s(&m["time"]),
                        band: s(&m["band"]),
                    })
                    .collect();
                assert_eq!(got, Ok(w), "{:?}", c[0]);
            }
        }
    }
    for c in g["band"].as_array().unwrap() {
        assert_eq!(confirm::band_number(&s(&c[0])), s(&c[1]), "{:?}", c[0]);
    }
    let mut picked = 0;
    for c in g["pick"].as_array().unwrap() {
        let m = ClublogMatch {
            call: s(&c[0]["call"]),
            time: s(&c[0]["time"]),
            band: s(&c[0]["band"]),
        };
        let cands: Vec<(i64, i64, String)> = c[1]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                let t = s(&x["time"]);
                let ms = station::adif::when(&t[..10].replace('-', ""), &t[11..].replace(':', "")).unwrap();
                (x["id"].as_i64().unwrap(), ms / 1000, s(&x["band"]))
            })
            .collect();
        assert_eq!(confirm::clublog_pick(&m, &cands), c[2].as_i64(), "{c}");
        picked += c[2].is_i64() as usize;
    }
    assert!(picked > 500, "{picked} picked");
}

#[test]
fn eqsl_links() {
    for c in golden()["eqsl_link"].as_array().unwrap() {
        let got = confirm::eqsl_inbox(200, &s(&c[0]));
        match c[1].as_str() {
            Some(h) => assert_eq!(got, EqslInbox::File(confirm::eqsl_file_url(h)), "{:?}", c[0]),
            None => assert!(matches!(got, EqslInbox::Other(_)), "{:?}: {got:?}", c[0]),
        }
    }
}
