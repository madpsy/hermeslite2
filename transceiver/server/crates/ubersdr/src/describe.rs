use crate::{Error, address, http};
use serde_json::Value;

/// What `/api/description` says about a receiver: who runs it, where, what it covers and how full it is.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Description {
    pub name: String,
    pub callsign: String,
    pub location: String,
    pub antenna: String,
    /// The station's position; None when the operator has not set one.
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub maidenhead: String,
    /// A GPS is fitted (its time stamps the audio).
    pub gps: bool,
    /// The tuning range; 10 kHz to 30 MHz when the server does not say (its compatibility rule).
    pub min_hz: f64,
    pub max_hz: f64,
    pub max_clients: u32,
    pub available_clients: u32,
    /// Only users with the password may listen (`bypassed_users_only`).
    pub password_only: bool,
    /// The longest a session may last, in seconds; 0 unlimited.
    pub max_session_time_s: u32,
    pub default_frequency_hz: f64,
    pub default_mode: String,
    pub version: String,
    /// The IQ modes open to anyone: "iq" (12 kHz, always) and the wide ones the operator has made public.
    pub public_iq_modes: Vec<String>,
    /// A person has to do a check in their browser first (`HumanChallenge`).
    pub human_check: bool,
}

/// The tuning range a server that does not report one covers.
const DEFAULT_MIN_HZ: f64 = 10e3;
const DEFAULT_MAX_HZ: f64 = 30e6;

/// GET `{base}/api/description`.
pub fn describe(base: &str) -> Result<Description, Error> {
    let url = format!("{base}/api/description");
    let (status, body) = http::get(&url, http::TIMEOUT)?;
    if status != 200 {
        return Err(Error::NotUberSdr(format!("{} answered HTTP {status}", http::host_of(base))));
    }
    parse_description(&body).map_err(|e| match e {
        Error::NotUberSdr(_) => Error::NotUberSdr(format!("{} gave no receiver description", http::host_of(base))),
        e => e,
    })
}

/// Tries each of `candidates(input)` in turn: the first that answers as UberSDR (a description), with its base
/// URL. When none does, a "not UberSDR" answer is reported ahead of an unreachable address.
pub fn probe(input: &str) -> Result<(String, Description), Error> {
    let mut first: Option<Error> = None;
    let mut not_uber: Option<Error> = None;
    for base in address::candidates(input)? {
        match describe(&base) {
            Ok(d) => return Ok((base, d)),
            Err(e @ Error::NotUberSdr(_)) => {
                not_uber.get_or_insert(e);
            }
            Err(e) => {
                first.get_or_insert(e);
            }
        }
    }
    Err(not_uber.or(first).unwrap_or_else(|| Error::Http("no address to try".into())))
}

/// The description from `/api/description`'s JSON. Missing fields take their defaults, as the server's own
/// clients read them; a reply that is not a description at all is `Error::NotUberSdr`.
pub fn parse_description(json: &str) -> Result<Description, Error> {
    let v: Value = serde_json::from_str(json).map_err(|_| Error::NotUberSdr(String::new()))?;
    let Some(o) = v.as_object() else {
        return Err(Error::NotUberSdr(String::new()));
    };
    // every UberSDR description has its station block and its user count
    let receiver = o.get("receiver").filter(|r| r.is_object());
    if receiver.is_none() && !o.get("max_clients").is_some_and(Value::is_number) {
        return Err(Error::NotUberSdr(String::new()));
    }
    let receiver = &v["receiver"];
    let gps = &receiver["gps"];
    let range = &v["tuning_range"];
    let (lat, lon) = position(num(&gps["lat"]), num(&gps["lon"]));

    let mut iq = vec!["iq".to_string()];
    iq.extend(strings(&v["public_iq_modes"]).into_iter().filter(|m| m != "iq"));

    Ok(Description {
        name: text(&receiver["name"]),
        callsign: text(&receiver["callsign"]),
        location: text(&receiver["location"]),
        antenna: text(&receiver["antenna"]),
        lat,
        lon,
        maidenhead: text(&gps["maidenhead"]),
        gps: gps["gps_enabled"].as_bool().unwrap_or(false),
        // absent or zero, field by field: the server's contract with older clients
        min_hz: num(&range["min_frequency"]).filter(|f| *f > 0.0).unwrap_or(DEFAULT_MIN_HZ),
        max_hz: num(&range["max_frequency"]).filter(|f| *f > 0.0).unwrap_or(DEFAULT_MAX_HZ),
        max_clients: count(&v["max_clients"]),
        available_clients: count(&v["available_clients"]),
        password_only: v["bypassed_users_only"].as_bool().unwrap_or(false),
        max_session_time_s: count(&v["max_session_time"]),
        default_frequency_hz: num(&v["default_frequency"]).unwrap_or(0.0),
        default_mode: text(&v["default_mode"]),
        version: text(&v["version"]),
        public_iq_modes: iq,
        human_check: v["human_check"].as_bool().unwrap_or(false),
    })
}

pub(crate) fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_string()
}

pub(crate) fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|f| f.is_finite())
}

/// A non-negative whole number; anything else 0.
pub(crate) fn count(v: &Value) -> u32 {
    num(v).filter(|f| *f > 0.0).map_or(0, |f| f.min(u32::MAX as f64) as u32)
}

pub(crate) fn strings(v: &Value) -> Vec<String> {
    v.as_array().map_or_else(Vec::new, |a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
}

/// Go writes an unset position as 0, 0, which is not a station anyone runs (it is in the Gulf of Guinea).
pub(crate) fn position(lat: Option<f64>, lon: Option<f64>) -> (Option<f64>, Option<f64>) {
    match (lat, lon) {
        (Some(la), Some(lo)) if (la != 0.0 || lo != 0.0) && la.abs() <= 90.0 && lo.abs() <= 180.0 => {
            (Some(la), Some(lo))
        }
        _ => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The shape buildDescription writes (main.go), with the values of a real receiver.
    const FULL: &str = r#"{
        "description": "Welcome! This SDR is running <a href=\"https://ubersdr.org\">UberSDR</a>",
        "default_frequency": 7100000,
        "default_mode": "lsb",
        "tuning_range": {"min_frequency": 10000, "max_frequency": 36000000, "spectrum_span_hz": 36000000,
            "spectrum_center_hz": 18000000, "input_samprate": 76800000, "samprate_source": "radiod-conf"},
        "receiver": {
            "name": "Hermes-Lite 2 with Active Loop", "callsign": "M9PSY-1",
            "public_url": "https://m9psy-1.instance.ubersdr.org/",
            "gps": {"lat": 56.036568, "lon": -3.351259, "maidenhead": "IO86ha", "gps_enabled": true,
                "tdoa_enabled": false, "country": "United Kingdom", "country_code": "GB",
                "continent": "Europe", "continent_code": "EU"},
            "asl": 30, "location": "Dalgety Bay, Scotland, UK", "timezone_offset": 0, "timezone": "Europe/London",
            "antenna": "Multi-band HF antenna", "snr_0_30_mhz": 20, "snr_1_8_30_mhz": 19
        },
        "max_clients": 20, "available_clients": 17, "bypassed_users_only": false, "max_session_time": 10800,
        "version": "0.1.70", "space_weather": true, "noise_floor": true, "digital_modes": ["FT8", "WSPR"],
        "chat_enabled": true, "chat_users": 0, "public_iq_modes": ["iq48", "iq96"], "spectrum_poll_period": 100,
        "public_uuid": "", "cors_enabled": false,
        "rotator": {"enabled": false, "connected": false, "azimuth": -1},
        "frequency_reference": {"enabled": false}, "server_time": "2026-12-17T11:52:08.641595419Z"
    }"#;

    // An older server: no tuning_range, no position, no public IQ modes, a password needed.
    const OLD: &str = r#"{
        "description": "", "default_frequency": 14175000, "default_mode": "usb",
        "receiver": {"name": "Old one", "callsign": "G0XXX", "gps": {"lat": 0, "lon": 0, "maidenhead": "JJ00aa",
            "gps_enabled": false}, "location": "", "antenna": ""},
        "max_clients": 4, "available_clients": 0, "bypassed_users_only": true, "max_session_time": 0,
        "version": "0.1.20", "public_iq_modes": []
    }"#;

    #[test]
    fn full_description() {
        let d = parse_description(FULL).unwrap();
        assert_eq!(
            d,
            Description {
                name: "Hermes-Lite 2 with Active Loop".into(),
                callsign: "M9PSY-1".into(),
                location: "Dalgety Bay, Scotland, UK".into(),
                antenna: "Multi-band HF antenna".into(),
                lat: Some(56.036568),
                lon: Some(-3.351259),
                maidenhead: "IO86ha".into(),
                gps: true,
                min_hz: 10e3,
                max_hz: 36e6,
                max_clients: 20,
                available_clients: 17,
                password_only: false,
                max_session_time_s: 10800,
                default_frequency_hz: 7.1e6,
                default_mode: "lsb".into(),
                version: "0.1.70".into(),
                public_iq_modes: vec!["iq".into(), "iq48".into(), "iq96".into()],
                human_check: false,
            }
        );
        let d = parse_description(
            r#"{"receiver":{"name":"X"},"default_frequency":7100000,"default_mode":"lsb","human_check":true}"#,
        )
        .unwrap();
        assert!(d.human_check);
    }

    #[test]
    fn old_description() {
        let d = parse_description(OLD).unwrap();
        assert_eq!((d.min_hz, d.max_hz), (10e3, 30e6));
        assert_eq!((d.lat, d.lon), (None, None));
        assert_eq!(d.maidenhead, "JJ00aa");
        assert!(d.password_only);
        assert_eq!((d.max_clients, d.available_clients, d.max_session_time_s), (4, 0, 0));
        assert_eq!(d.public_iq_modes, ["iq"]);
        assert_eq!(d.default_frequency_hz, 14.175e6);
    }

    #[test]
    fn zero_range_fields_take_defaults() {
        let d =
            parse_description(r#"{"max_clients": 1, "tuning_range": {"min_frequency": 0, "max_frequency": 60000000}}"#)
                .unwrap();
        assert_eq!((d.min_hz, d.max_hz), (10e3, 60e6));
        assert_eq!(d.name, "");
    }

    #[test]
    fn not_descriptions() {
        for s in ["<html>hello</html>", "[]", "{}", r#"{"status": "ok"}"#, r#"{"receiver": "x"}"#, ""] {
            assert!(matches!(parse_description(s), Err(Error::NotUberSdr(_))), "{s:?}");
        }
    }

    #[test]
    fn stored_json_round_trips_and_old_json_loads() {
        let d = parse_description(FULL).unwrap();
        let back: Description = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
        let old: Description = serde_json::from_str(r#"{"name": "Kept", "max_clients": 3}"#).unwrap();
        assert_eq!((old.name.as_str(), old.max_clients, old.lat, old.public_iq_modes.len()), ("Kept", 3, None, 0));
    }

    #[test]
    fn positions() {
        assert_eq!(position(Some(0.0), Some(0.0)), (None, None));
        assert_eq!(position(Some(0.0), Some(1.0)), (Some(0.0), Some(1.0)));
        assert_eq!(position(Some(91.0), Some(1.0)), (None, None));
        assert_eq!(position(None, Some(1.0)), (None, None));
    }

    #[test]
    fn counts() {
        assert_eq!(count(&serde_json::json!(-1)), 0);
        assert_eq!(count(&serde_json::json!(20)), 20);
        assert_eq!(count(&serde_json::json!("20")), 0);
        assert_eq!(count(&Value::Null), 0);
    }
}
