//! The LoTW confirmation download's logic against a reference implementation's answers (tests/data/
//! lotw_confirm_golden.json: generated cases, each with the answer the logic it was ported from gave): counties,
//! LoTW's modes, regions, locators and distances, and whole reports (which logged QSO each confirmation goes to,
//! and what it changes there).

use serde_json::Value;
use station::adif::Fields;
use station::confirm::{self, Confirmation, Logged, county};
use std::collections::HashMap;

fn golden() -> Value {
    serde_json::from_str(include_str!("data/lotw_confirm_golden.json")).expect("the golden file")
}

fn s(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn fields(v: &Value) -> Fields {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.to_ascii_uppercase(), s(v)))
        .collect()
}

#[test]
fn counties() {
    let g = golden();
    for c in g["county"].as_array().unwrap() {
        let (a, b) = (s(&c[0]), s(&c[1]));
        assert_eq!(county::key(&a), s(&c[2]), "key({a:?})");
        assert_eq!(
            county::differs(&a, &b),
            c[3].as_bool().unwrap(),
            "differs({a:?}, {b:?})"
        );
    }
    for c in g["pick"].as_array().unwrap() {
        let rows: Vec<(i64, String)> = c[0]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r[0].as_i64().unwrap(), s(&r[1])))
            .collect();
        assert_eq!(
            county::pick_match(&rows, &s(&c[1])),
            c[2].as_i64(),
            "pick_match({rows:?}, {:?})",
            c[1]
        );
    }
}

#[test]
fn modes() {
    for c in golden()["modes"].as_array().unwrap() {
        let (m, sub) = (s(&c[0]), s(&c[1]));
        assert_eq!(confirm::lotw_mode(&m, &sub), s(&c[2]), "lotw_mode({m:?}, {sub:?})");
    }
}

#[test]
fn states() {
    for c in golden()["state"].as_array().unwrap() {
        let r = fields(&c[0]);
        assert_eq!(confirm::lotw_state(&r), s(&c[1]), "{r:?}");
    }
}

#[test]
fn locators() {
    let g = golden();
    for c in g["qra"].as_array().unwrap() {
        let got = confirm::locator_latlon(&s(&c[0]));
        match &c[1] {
            Value::Bool(false) => assert_eq!(got, None, "{:?}", c[0]),
            v => {
                let (lat, lon) = got.unwrap_or_else(|| panic!("{:?}: none, wanted {v}", c[0]));
                assert!(
                    (lat - v[0].as_f64().unwrap()).abs() < 1e-9 && (lon - v[1].as_f64().unwrap()).abs() < 1e-9,
                    "{:?}: {lat},{lon} vs {v}",
                    c[0]
                );
            }
        }
    }
    for c in g["dist"].as_array().unwrap() {
        let (a, b, want) = (s(&c[0]), s(&c[1]), c[2].as_f64().unwrap());
        // (where it can't say, the original says 0 km)
        let got = confirm::distance_km(&a, &b).unwrap_or(0.0);
        assert!(
            (got - want).abs() < 1e-6,
            "distance({a:?}, {b:?}) = {got}, wanted {want}"
        );
    }
    for c in g["gridapply"].as_array().unwrap() {
        assert_eq!(
            confirm::grid_applies(&s(&c[0]), &s(&c[1])),
            c[2].as_bool().unwrap(),
            "{c}"
        );
    }
}

/// A logged QSO's fields as the reference had it in its database.
fn logged_fields(l: &Value) -> Fields {
    let mut f = Fields::new();
    for (k, n) in [
        ("CALL", "call"),
        ("BAND", "band"),
        ("MODE", "mode"),
        ("SUBMODE", "submode"),
        ("STATION_CALLSIGN", "station"),
        ("CNTY", "cnty"),
        ("LOTW_QSL_RCVD", "lotw_rcvd"),
        ("STATE", "state"),
        ("GRIDSQUARE", "gridsquare"),
    ] {
        let v = s(&l[n]);
        if !v.is_empty() {
            f.insert(k.into(), v);
        }
    }
    f
}

#[test]
fn reports() {
    let g = golden();
    let (mut matched, mut changed) = (0, 0);
    for (n, r) in g["reports"].as_array().unwrap().iter().enumerate() {
        let records: Vec<Fields> = r["records"].as_array().unwrap().iter().map(fields).collect();
        let logged: Vec<(Logged, Fields)> = r["logged"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                let f = logged_fields(l);
                (
                    Logged::of(
                        l["id"].as_i64().unwrap(),
                        l["time"].as_i64().unwrap() * 1000,
                        &s(&l["band"]),
                        &f,
                        "",
                    ),
                    f,
                )
            })
            .collect();
        let confs = confirm::lotw_confirmations(&records);
        let want: HashMap<usize, i64> = r["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m[0].as_u64().unwrap() as usize, m[1].as_i64().unwrap()))
            .collect();
        let only: Vec<Logged> = logged.iter().map(|(l, _)| l.clone()).collect();
        let got = confirm::match_lotw(&confs, &only);
        assert_eq!(got, want, "report {n}: matches\n{r}");
        let counts: Vec<i64> = r["counts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        assert_eq!(
            confs.iter().flatten().count() as i64,
            counts[0],
            "report {n}: confirmations"
        );
        matched += got.len();

        // What each match changes
        let updates = r["updates"].as_object().unwrap();
        let (mut updated, mut grids, mut counties) = (0, 0, 0);
        let mut order: Vec<_> = got.iter().collect();
        order.sort();
        for (i, id) in order {
            let c: &Confirmation = confs[*i].as_ref().unwrap();
            let before = logged.iter().find(|(l, _)| l.id == *id).unwrap().1.clone();
            let mut after = before.clone();
            let a = confirm::apply_lotw(&mut after, c, "IO86HA");
            updated += a.updated as i64;
            grids += a.grid as i64;
            counties += a.county as i64;
            let want = updates.get(&id.to_string());
            if !a.updated {
                assert!(
                    want.is_none(),
                    "report {n}: QSO {id} left alone, the reference changed it: {want:?}"
                );
                continue;
            }
            changed += 1;
            let want = want
                .unwrap_or_else(|| panic!("report {n}: QSO {id} changed, the reference left it"))
                .as_object()
                .unwrap();
            let mut keys: Vec<String> = Vec::new();
            for (col, v) in want {
                let k = col.trim_start_matches("COL_");
                if k == "QRZCOM_QSO_UPLOAD_STATUS" || k == "CLUBLOG_QSO_UPLOAD_STATUS" {
                    // (ours: the edit path queues those services again)
                    continue;
                }
                keys.push(k.to_string());
                let ours = after.get(k).cloned().unwrap_or_default();
                match k {
                    "LOTW_QSLRDATE" => assert_eq!(
                        ours,
                        s(v).get(..10).unwrap_or("").replace('-', ""),
                        "report {n}: QSO {id}: {k}"
                    ),
                    "DISTANCE" => assert!(
                        (ours.parse::<f64>().unwrap() - v.as_f64().unwrap()).abs() < 1e-6,
                        "report {n}: QSO {id}: {k} {ours} vs {v}"
                    ),
                    _ => assert_eq!(ours, s(v), "report {n}: QSO {id}: {k}"),
                }
            }
            for (k, v) in &after {
                if before.get(k) != Some(v) {
                    assert!(
                        keys.contains(k),
                        "report {n}: QSO {id}: {k} = {v:?} changed, not by the reference ({want:?})"
                    );
                }
            }
        }
        assert_eq!(
            [updated, grids, counties],
            [counts[2], counts[3], counts[4]],
            "report {n}: updated, locators, counties"
        );
    }
    assert!(
        matched > 1000 && changed > 800,
        "the golden file exercises matching ({matched}) and changes ({changed})"
    );
}
