//! An activation's log for its programme: a logbook's QSOs made at one park (POTA), summit (SOTA) or nature area
//! (WWFF) on one UTC day, each with the fields that programme's upload reads.

use crate::adif::Fields;

/// Programme, its fields for this station's reference and theirs.
const PROGS: [(&str, &str, &str); 3] =
    [("POTA", "MY_POTA_REF", "POTA_REF"), ("SOTA", "MY_SOTA_REF", "SOTA_REF"), ("WWFF", "MY_WWFF_REF", "WWFF_REF")];

fn refs(f: &Fields, k: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in f.get(k).map(String::as_str).unwrap_or("").split(',') {
        let r = r.trim().to_ascii_uppercase();
        if !r.is_empty() && !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// The QSOs of `recs` made at `reference` on `day` (YYYYMMDD), for `prog` ("pota", "sota", "wwff"; None: not one).
/// Each names that reference alone (a station at several parks sends each park its own file), and theirs if they were
/// at one too; a station at several parks is a QSO with each. The operator's private notes stay out.
pub fn records(recs: Vec<Fields>, prog: &str, reference: &str, day: &str) -> Option<Vec<Fields>> {
    let (name, my, their) = *PROGS.iter().find(|p| p.0.eq_ignore_ascii_case(prog))?;
    let reference = reference.trim().to_ascii_uppercase();
    let mut out = Vec::new();
    for mut f in recs {
        if f.get("QSO_DATE").map(String::as_str) != Some(day) || !refs(&f, my).contains(&reference) {
            continue;
        }
        let theirs = refs(&f, their);
        for k in ["NOTES", "SIG", "SIG_INFO"] {
            f.remove(k);
        }
        f.insert("MY_SIG".into(), name.into());
        f.insert("MY_SIG_INFO".into(), reference.clone());
        f.insert(my.into(), reference.clone());
        if theirs.is_empty() {
            out.push(f);
            continue;
        }
        for t in theirs {
            let mut g = f.clone();
            g.insert("SIG".into(), name.into());
            g.insert("SIG_INFO".into(), t.clone());
            g.insert(their.into(), t);
            out.push(g);
        }
    }
    Some(out)
}

/// A file's name as the programmes want it: `M0ABC@GB-0001-20261224.adi`, WWFF's `M0ABC@GFF-000120261224.adi`.
pub fn file_name(prog: &str, call: &str, reference: &str, day: &str) -> String {
    let part = |s: &str| -> String {
        s.trim()
            .to_ascii_uppercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
            .collect()
    };
    let dash = if prog.eq_ignore_ascii_case("wwff") { "" } else { "-" };
    format!("{}@{}{dash}{day}.adi", part(call), part(reference))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(v: &[(&str, &str)]) -> Fields {
        v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
    fn log() -> Vec<Fields> {
        vec![
            q(&[
                ("CALL", "K1ABC"),
                ("QSO_DATE", "20261224"),
                ("MY_POTA_REF", "GB-0001,GB-0002"),
                ("MY_SIG", "POTA"),
                ("MY_SIG_INFO", "GB-0001,GB-0002"),
                ("NOTES", "mine"),
            ]),
            q(&[
                ("CALL", "W2XYZ"),
                ("QSO_DATE", "20261224"),
                ("MY_POTA_REF", "gb-0001"),
                ("POTA_REF", "US-0001,US-0002"),
            ]),
            q(&[("CALL", "N3AAA"), ("QSO_DATE", "20261225"), ("MY_POTA_REF", "GB-0001")]),
            q(&[("CALL", "G4ABC"), ("QSO_DATE", "20261224"), ("MY_SOTA_REF", "G/LD-001"), ("SOTA_REF", "GW/NW-001")]),
            q(&[("CALL", "DL1AA"), ("QSO_DATE", "20261224"), ("MY_WWFF_REF", "GFF-0001"), ("SIG", "Castles")]),
            q(&[("CALL", "F5AAA"), ("QSO_DATE", "20261224")]),
        ]
    }

    #[test]
    fn a_park_its_day_and_a_qso_for_each_of_their_parks() {
        let r = records(log(), "pota", " gb-0001", "20261224").unwrap();
        assert_eq!(r.len(), 3);
        assert_eq!(
            r[0],
            q(&[
                ("CALL", "K1ABC"),
                ("QSO_DATE", "20261224"),
                ("MY_POTA_REF", "GB-0001"),
                ("MY_SIG", "POTA"),
                ("MY_SIG_INFO", "GB-0001")
            ])
        );
        for (f, park) in r[1..].iter().zip(["US-0001", "US-0002"]) {
            assert_eq!((f["CALL"].as_str(), f["SIG"].as_str()), ("W2XYZ", "POTA"));
            assert_eq!((f["SIG_INFO"].as_str(), f["POTA_REF"].as_str()), (park, park));
        }
        assert_eq!(records(log(), "pota", "GB-0002", "20261224").unwrap().len(), 1);
        assert_eq!(records(log(), "POTA", "GB-0001", "20261225").unwrap()[0]["CALL"], "N3AAA");
    }

    #[test]
    fn a_summit_and_an_area() {
        let s = records(log(), "sota", "G/LD-001", "20261224").unwrap();
        assert_eq!((s.len(), s[0]["MY_SIG_INFO"].as_str(), s[0]["SIG_INFO"].as_str()), (1, "G/LD-001", "GW/NW-001"));
        // (another programme's name for theirs isn't this one's)
        let w = records(log(), "wwff", "GFF-0001", "20261224").unwrap();
        assert_eq!((w.len(), w[0]["MY_SIG"].as_str(), w[0].contains_key("SIG")), (1, "WWFF", false));
    }

    #[test]
    fn none_there_and_no_such_programme() {
        assert_eq!(records(log(), "pota", "GB-0003", "20261224"), Some(vec![]));
        assert_eq!(records(log(), "pota", "", "20261224"), Some(vec![]));
        assert_eq!(records(vec![], "pota", "GB-0001", "20261224"), Some(vec![]));
        assert_eq!(records(log(), "iota", "EU-005", "20261224"), None);
    }

    #[test]
    fn names() {
        assert_eq!(file_name("pota", "m0abc", "GB-0001", "20261224"), "M0ABC@GB-0001-20261224.adi");
        assert_eq!(file_name("wwff", "M0ABC/P", "GFF-0001", "20261224"), "M0ABC-P@GFF-000120261224.adi");
        assert_eq!(file_name("sota", "M0ABC", "G/LD-001", "20261224"), "M0ABC@G-LD-001-20261224.adi");
        assert_eq!(file_name("pota", "a\"b\r\n", "../x", "20261224"), "A-B@---X-20261224.adi");
    }
}
