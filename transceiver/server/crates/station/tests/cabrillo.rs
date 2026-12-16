//! Cabrillo logs against a reference implementation's (tests/data/cabrillo_golden.json): 3,000 QSO lines of every
//! band edge, mode, serial number and exchange shape, and 200 headers.
//!
//! One difference, on purpose: a QSO at 241-250 GHz is "241G" here; the reference, comparing its band's name with
//! the next band's numbers, makes it "24G".

use serde_json::Value;
use station::adif::Fields;
use station::cabrillo::{self, Header};

fn golden() -> Value {
    serde_json::from_str(include_str!("data/cabrillo_golden.json")).expect("the golden file")
}

#[test]
fn qso_lines() {
    let g = golden();
    let mut n = 0;
    for c in g["qso"].as_array().unwrap() {
        let q = &c[0];
        let s = |k: &str| q[k].as_str().map(str::to_string);
        let mut f = Fields::new();
        let mut put = |k: &str, v: Option<String>| {
            if let Some(v) = v.filter(|v| !v.is_empty()) {
                f.insert(k.into(), v);
            }
        };
        let hz: Option<u64> = s("COL_FREQ").map(|h| h.parse().unwrap());
        put("FREQ", hz.map(|h| format!("{}.{:06}", h / 1_000_000, h % 1_000_000)));
        put("MODE", s("COL_MODE"));
        let t = s("COL_TIME_ON").unwrap();
        put("QSO_DATE", Some(t[..10].replace('-', "")));
        put("TIME_ON", Some(t[11..].replace(':', "")));
        put("RST_SENT", s("COL_RST_SENT"));
        put("RST_RCVD", s("COL_RST_RCVD"));
        put("STX", s("COL_STX"));
        put("SRX", s("COL_SRX"));
        put("STX_STRING", s("COL_STX_STRING"));
        put("SRX_STRING", s("COL_SRX_STRING"));
        put("CALL", s("COL_CALL"));
        let mut want = c[1].as_str().unwrap().to_string();
        if hz.is_some_and(|h| (241_000_000_000..=250_000_000_999).contains(&h)) {
            assert!(want.starts_with("QSO:    24G "), "{want}");
            want = want.replacen("QSO:    24G ", "QSO:   241G ", 1);
        }
        assert_eq!(cabrillo::qso_line(&f, &s("station_callsign").unwrap()), want, "{q}");
        n += 1;
    }
    assert_eq!(n, 3000);
}

#[test]
fn headers() {
    for c in golden()["header"].as_array().unwrap() {
        let a: Vec<String> = c[0]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let h = Header {
            contest: a[0].clone(),
            callsign: a[1].clone(),
            claimed_score: a[2].clone(),
            operators: a[3].clone(),
            club: a[4].clone(),
            name: a[5].clone(),
            address: a[6].clone(),
            address_city: a[7].clone(),
            address_state_province: a[8].clone(),
            address_postalcode: a[9].clone(),
            address_country: a[10].clone(),
            soapbox: a[11].clone(),
            grid_locator: a[12].clone(),
            category_overlay: a[13].clone(),
            category_transmitter: a[14].clone(),
            category_station: a[15].clone(),
            category_power: a[16].clone(),
            category_mode: a[17].clone(),
            category_band: a[18].clone(),
            category_assisted: a[19].clone(),
            category_operator: a[20].clone(),
            email: a[21].clone(),
            location: a[22].clone(),
            category_time: a[23].clone(),
            created_by: "logger".into(),
        };
        assert_eq!(cabrillo::header(&h), c[1].as_str().unwrap(), "{a:?}");
    }
}
