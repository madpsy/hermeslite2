use crate::describe::{count, num, position, strings, text};
use crate::{Error, http};
use serde_json::Value;
use std::time::Duration;

/// The public list of UberSDR receivers.
pub const REGISTRY: &str = "https://instances.ubersdr.org/api/instances";

/// One receiver from the public list, with what a picker sorts and filters on. Fields the list leaves out take
/// None, false, 0 or empty.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PublicInstance {
    pub id: String,
    pub name: String,
    pub callsign: String,
    pub location: String,
    pub country: String,
    /// ISO 3166 alpha-2, upper case ("GB").
    pub country_code: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub maidenhead: String,
    pub timezone: String,
    /// The base URL to connect to: its public_url, or one built from host, port and TLS.
    pub url: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub max_clients: u32,
    pub available_clients: u32,
    /// The most users it has had at once.
    pub peak_users: u32,
    /// The longest a session may last, in seconds; 0 unlimited.
    pub max_session_time_s: u32,
    /// "iq" (always open) and the wide IQ modes open without a password.
    pub public_iq_modes: Vec<String>,
    /// Dynamic range across 0–30 MHz and 1.8–30 MHz, in dB; None when not measured.
    pub snr_db: Option<f32>,
    pub snr_1_8_30_db: Option<f32>,
    /// FT8 SNR heard per band (dB), in band order, when the list carries conditions; see `band_quality`.
    pub band_conditions: Vec<(String, f32)>,
    /// The mean of `band_conditions` over the HF bands, as the list ranks by.
    pub avg_band_snr_db: Option<f32>,
    /// When the band conditions were measured (Unix ms); the list counts them (and that mean) only while they're
    /// under 30 minutes old: `conditions_fresh`.
    pub conditions_updated_ms: Option<i64>,
    /// The tuning range, when the list gives it.
    pub min_hz: Option<f64>,
    pub max_hz: Option<f64>,
    /// From the list's estimate of where the caller is (it locates the address the request comes from; no
    /// position is sent).
    pub distance_km: Option<f64>,
    pub bearing_deg: Option<f64>,
    pub online: bool,
    /// Seconds since the receiver last reported to the list.
    pub last_report_age_s: Option<u64>,
    pub is_daylight: bool,
    pub version: String,
    /// Only users with the password may listen, when the list says.
    pub password_only: bool,
    pub gps: bool,
    pub gpsdo: bool,
    /// The receiver's measured frequency error in Hz, when it has a frequency reference.
    pub freq_ref_offset_hz: Option<f64>,
    pub cw_skimmer: bool,
    pub digital_decodes: bool,
    pub dsp_enabled: bool,
    /// Its front end sees a signal level that says an antenna is connected.
    pub antenna_connected: bool,
}

/// The bands in the list's own order (its knownBandOrder).
const BAND_ORDER: [&str; 13] = [
    "2200m", "630m", "160m", "80m", "60m", "40m", "30m", "20m", "17m", "15m", "12m", "10m", "6m",
];

/// The public list, online receivers only, with band conditions. No position is sent: the list's distances are
/// from its own estimate of where the request came from.
pub fn public_instances() -> Result<Vec<PublicInstance>, Error> {
    let url = format!("{REGISTRY}?online_only=true&conditions=true");
    let (status, body) = http::get(&url, Duration::from_secs(15))?;
    if status != 200 {
        return Err(Error::Http(format!("the public receiver list answered HTTP {status}")));
    }
    parse_public(&body)
}

/// The list's JSON: `{"count": n, "instances": [..]}` or a bare array. Entries with no address to connect to are
/// left out.
pub fn parse_public(json: &str) -> Result<Vec<PublicInstance>, Error> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| Error::Protocol(format!("the public receiver list is not JSON ({e})")))?;
    let list = match &v {
        Value::Array(a) => a,
        Value::Object(o) => match o.get("instances") {
            Some(Value::Array(a)) => a,
            // Go writes an empty slice as null
            Some(Value::Null) => return Ok(Vec::new()),
            _ => return Err(Error::Protocol("the public receiver list has no instances".into())),
        },
        _ => return Err(Error::Protocol("the public receiver list has no instances".into())),
    };
    Ok(list.iter().filter(|i| i.is_object()).filter_map(instance).collect())
}

fn instance(i: &Value) -> Option<PublicInstance> {
    let host = text(&i["host"]);
    let port = num(&i["port"])
        .filter(|p| *p >= 1.0 && *p <= 65535.0)
        .map_or(0, |p| p as u16);
    let tls = i["tls"].as_bool().unwrap_or(false);
    let url = instance_url(&text(&i["public_url"]), &host, port, tls)?;
    let (lat, lon) = position(
        num(&i["latitude"]).or_else(|| num(&i["lat"])),
        num(&i["longitude"]).or_else(|| num(&i["lon"])),
    );
    let mut iq = vec!["iq".to_string()];
    iq.extend(strings(&i["public_iq_modes"]).into_iter().filter(|m| m != "iq"));
    let range = &i["tuning_range"];
    let hz = |v: &Value| num(v).filter(|f| *f > 0.0);
    Some(PublicInstance {
        id: text(&i["id"]),
        name: text(&i["name"]),
        callsign: text(&i["callsign"]),
        location: text(&i["location"]),
        country: text(&i["country_name"]),
        country_code: text(&i["country_code"]).to_ascii_uppercase(),
        lat,
        lon,
        maidenhead: text(&i["maidenhead"]),
        timezone: text(&i["timezone"]),
        url,
        host,
        port,
        tls,
        max_clients: count(&i["max_clients"]),
        available_clients: count(&i["available_clients"]),
        peak_users: count(&i["peak_users"]),
        max_session_time_s: count(&i["max_session_time"]),
        public_iq_modes: iq,
        snr_db: snr(&i["snr_0_30_mhz"]),
        snr_1_8_30_db: snr(&i["snr_1_8_30_mhz"]),
        band_conditions: conditions(&i["band_conditions"]),
        avg_band_snr_db: num(&i["avg_band_snr"]).map(|f| f as f32),
        conditions_updated_ms: i["conditions_updated_at"].as_str().and_then(rfc3339_ms),
        min_hz: hz(&range["min_frequency"]),
        max_hz: hz(&range["max_frequency"]),
        distance_km: num(&i["distance"]),
        bearing_deg: num(&i["bearing_degrees"]),
        // the list is asked for online receivers only, and older lists do not say
        online: i["is_online"].as_bool().unwrap_or(true),
        last_report_age_s: num(&i["last_report_age_seconds"])
            .filter(|s| *s >= 0.0)
            .map(|s| s as u64),
        is_daylight: i["is_daylight"].as_bool().unwrap_or(false),
        version: text(&i["version"]),
        password_only: i["bypassed_users_only"]
            .as_bool()
            .or_else(|| i["password_only"].as_bool())
            .unwrap_or(false),
        gps: i["gps_enabled"].as_bool().unwrap_or(false),
        gpsdo: i["gpsdo_enabled"].as_bool().unwrap_or(false),
        freq_ref_offset_hz: num(&i["freq_ref_offset"]),
        cw_skimmer: i["cw_skimmer"].as_bool().unwrap_or(false),
        digital_decodes: i["digital_decodes"].as_bool().unwrap_or(false),
        dsp_enabled: i["dsp_enabled"].as_bool().unwrap_or(false),
        antenna_connected: i["antenna_connected"].as_bool().unwrap_or(false),
    })
}

/// The base URL: public_url when it is a real one (the list checks it matches host, port and TLS), otherwise
/// built from those by the same rule (the scheme's default port left out). None with neither.
fn instance_url(public_url: &str, host: &str, port: u16, tls: bool) -> Option<String> {
    let lower = public_url.to_ascii_lowercase();
    let real = (lower.starts_with("https://") || lower.starts_with("http://"))
        && lower.trim_end_matches('/') != "https://example.com"
        && public_url
            .split_once("://")
            .is_some_and(|(_, rest)| !rest.trim_matches('/').is_empty());
    if real {
        return Some(public_url.trim_end_matches('/').to_string());
    }
    if host.is_empty() {
        return None;
    }
    let (scheme, default) = if tls { ("https", 443) } else { ("http", 80) };
    let mut h = host.to_ascii_lowercase();
    if h.contains(':') && !h.starts_with('[') {
        h = format!("[{h}]");
    }
    Some(match port {
        0 => format!("{scheme}://{h}"),
        p if p == default => format!("{scheme}://{h}"),
        p => format!("{scheme}://{h}:{p}"),
    })
}

/// A dynamic range: -1 (and an omitted 0) is the receiver's "not measured".
fn snr(v: &Value) -> Option<f32> {
    num(v).filter(|f| *f > 0.0).map(|f| f as f32)
}

/// Band to SNR, in band order, any band the list adds after them.
fn conditions(v: &Value) -> Vec<(String, f32)> {
    let Some(o) = v.as_object() else { return Vec::new() };
    let mut out: Vec<(String, f32)> = o
        .iter()
        .filter_map(|(band, snr)| num(snr).map(|s| (band.clone(), s as f32)))
        .collect();
    let rank = |b: &str| BAND_ORDER.iter().position(|x| *x == b).unwrap_or(BAND_ORDER.len());
    out.sort_by(|a, b| rank(&a.0).cmp(&rank(&b.0)).then_with(|| a.0.cmp(&b.0)));
    out
}

/// The list's word for a band's FT8 SNR: "excellent" from 30 dB, "good" from 20, "fair" from 6, "poor" from 0
/// (its band filters' thresholds); None below 0.
/// How long the list counts band conditions (and their mean, its SNR) after they were measured.
pub const CONDITIONS_FRESH_MS: i64 = 30 * 60 * 1000;

impl PublicInstance {
    /// Whether its band conditions are recent enough to count, at `now_ms` (as the list's own page has it: none
    /// measured, or measured over 30 minutes ago, aren't).
    pub fn conditions_fresh(&self, now_ms: i64) -> bool {
        self.conditions_updated_ms.is_some_and(|t| now_ms - t <= CONDITIONS_FRESH_MS)
    }
}

/// An RFC 3339 time ("2026-12-17T11:50:00Z", with fractions of a second or an offset) as Unix ms.
fn rfc3339_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let mut i = 19;
    let mut ms = 0i64;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let frac = &s[start..i];
        ms = format!("{:0<3}", &frac[..frac.len().min(3)]).parse().ok()?;
    }
    let off = match b.get(i)? {
        b'Z' | b'z' if i + 1 == b.len() => 0,
        b'+' | b'-' if i + 6 == b.len() && b[i + 3] == b':' => {
            let m = n(i + 1..i + 3)? * 60 + n(i + 4..i + 6)?;
            if b[i] == b'+' { m } else { -m }
        }
        _ => return None,
    };
    // (days from the civil date: Howard Hinnant's algorithm)
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi - off) * 60_000 + se * 1000 + ms)
}

pub fn band_quality(snr_db: f32) -> Option<&'static str> {
    match snr_db {
        s if s >= 30.0 => Some("excellent"),
        s if s >= 20.0 => Some("good"),
        s if s >= 6.0 => Some("fair"),
        s if s >= 0.0 => Some("poor"),
        _ => None,
    }
}

/// Great-circle distance (km, haversine on a 6371 km sphere) and initial bearing (degrees, 0–360 from north) from
/// point 1 to point 2, as the public list works them out.
pub fn distance_bearing(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> (f64, f64) {
    const R: f64 = 6371.0;
    let lat1_rad = lat1 * std::f64::consts::PI / 180.0;
    let lat2_rad = lat2 * std::f64::consts::PI / 180.0;
    let d_lat = (lat2 - lat1) * std::f64::consts::PI / 180.0;
    let d_lon = (lon2 - lon1) * std::f64::consts::PI / 180.0;

    let a = (d_lat / 2.0).sin() * (d_lat / 2.0).sin()
        + lat1_rad.cos() * lat2_rad.cos() * (d_lon / 2.0).sin() * (d_lon / 2.0).sin();
    let c = 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
    let distance = R * c;

    let y = d_lon.sin() * lat2_rad.cos();
    let x = lat1_rad.cos() * lat2_rad.sin() - lat1_rad.sin() * lat2_rad.cos() * d_lon.cos();
    let bearing_deg = y.atan2(x) * 180.0 / std::f64::consts::PI;
    // Go's math.Mod keeps the dividend's sign, as % does
    let bearing = (bearing_deg + 360.0) % 360.0;
    (distance, bearing)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The collector's Instance struct as it writes it (fields trimmed of the bulky predictions), two receivers:
    // one full, with conditions and a distance; one sparse, from an older report.
    const LIST: &str = r#"{
      "count": 3,
      "instances": [
        {
          "id": "3cb30a0d-7b95-440e-abed-3dd798d9f692", "callsign": "EA1FJG", "name": "SDR with Active Loop",
          "location": "CAMBRE", "latitude": 43.297186, "longitude": -8.317401, "altitude": 80, "maidenhead": "IN53uh",
          "country_code": "es", "country_name": "España", "timezone": "Europe/Madrid", "timezone_offset": 60,
          "distance": 1459.998, "bearing_degrees": 196.1, "is_daylight": true,
          "public_url": "https://ea1fjg.tunnel.ubersdr.org/", "version": "0.1.70",
          "cpu_model": "Intel(R) Core(TM) i7-4770TE CPU @ 2.30GHz", "cpu_cores": 8, "load_status": "ok",
          "uptime": 352487, "host": "ea1fjg.tunnel.ubersdr.org", "port": 443, "tls": true,
          "cw_skimmer": true, "digital_decodes": false, "noise_floor": true, "chat_enabled": true, "chat_users": 0,
          "max_clients": 20, "available_clients": 18, "peak_users": 3, "max_session_time": 3600,
          "public_iq_modes": ["iq48"], "cors_enabled": false, "successful_callbacks": 21868,
          "snr_0_30_mhz": 30, "snr_1_8_30_mhz": 22,
          "band_conditions": {"20m": 32.1, "160m": 12.5, "40m": 25.7, "6m": -3.5, "80m": 18.3},
          "conditions_updated_at": "2026-12-17T11:50:00Z", "avg_band_snr": 22.15,
          "rotator_azimuth": 0, "dsp_enabled": true, "freq_ref_enabled": true, "freq_ref_offset": 1.06,
          "gps_enabled": true, "tdoa_enabled": false, "gpsdo_enabled": true, "addons": ["navtex", "sstv"],
          "enabled_widgets": [], "ssb_predictions": null, "frontend": {"if_power": -18.9, "input_power_dbm": -30.3},
          "antenna_connected": true,
          "tuning_range": {"min_frequency": 10000, "max_frequency": 30000000, "spectrum_span_hz": 30000000,
            "spectrum_center_hz": 15000000, "input_samprate": 64800000, "samprate_source": "radiod-conf",
            "reported": true},
          "first_seen": "2026-11-16T09:45:16.212092704Z", "last_seen": "2026-12-17T11:52:08.641595419Z",
          "last_report_age_seconds": 12, "is_online": true
        },
        {
          "id": "b0c1", "callsign": "K1ABC", "name": "", "location": "", "latitude": 0, "longitude": 0,
          "public_url": "https://example.com", "host": "2001:db8::7", "port": 8080,
          "max_clients": 4, "available_clients": 0, "public_iq_modes": null, "snr_0_30_mhz": -1,
          "is_daylight": false, "is_online": false, "tuning_range": {"min_frequency": 10000,
            "max_frequency": 60000000, "reported": false}
        },
        {"id": "no-address", "callsign": "N0NE", "public_url": "", "host": ""}
      ]
    }"#;

    #[test]
    fn collector_list() {
        let l = parse_public(LIST).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(
            l[0],
            PublicInstance {
                id: "3cb30a0d-7b95-440e-abed-3dd798d9f692".into(),
                name: "SDR with Active Loop".into(),
                callsign: "EA1FJG".into(),
                location: "CAMBRE".into(),
                country: "España".into(),
                country_code: "ES".into(),
                lat: Some(43.297186),
                lon: Some(-8.317401),
                maidenhead: "IN53uh".into(),
                timezone: "Europe/Madrid".into(),
                url: "https://ea1fjg.tunnel.ubersdr.org".into(),
                host: "ea1fjg.tunnel.ubersdr.org".into(),
                port: 443,
                tls: true,
                max_clients: 20,
                available_clients: 18,
                peak_users: 3,
                max_session_time_s: 3600,
                public_iq_modes: vec!["iq".into(), "iq48".into()],
                snr_db: Some(30.0),
                snr_1_8_30_db: Some(22.0),
                band_conditions: vec![
                    ("160m".into(), 12.5),
                    ("80m".into(), 18.3),
                    ("40m".into(), 25.7),
                    ("20m".into(), 32.1),
                    ("6m".into(), -3.5)
                ],
                avg_band_snr_db: Some(22.15),
                min_hz: Some(10e3),
                max_hz: Some(30e6),
                distance_km: Some(1459.998),
                bearing_deg: Some(196.1),
                online: true,
                last_report_age_s: Some(12),
                conditions_updated_ms: Some(1_797_508_200_000),
                is_daylight: true,
                version: "0.1.70".into(),
                password_only: false,
                gps: true,
                gpsdo: true,
                freq_ref_offset_hz: Some(1.06),
                cw_skimmer: true,
                digital_decodes: false,
                dsp_enabled: true,
                antenna_connected: true,
            }
        );
        let s = &l[1];
        assert_eq!(s.url, "http://[2001:db8::7]:8080");
        assert_eq!(
            (s.lat, s.lon, s.snr_db, s.distance_km, s.last_report_age_s),
            (None, None, None, None, None)
        );
        assert_eq!(s.public_iq_modes, ["iq"]);
        assert_eq!(s.conditions_updated_ms, None);
        assert!(!s.conditions_fresh(i64::MAX));
        assert_eq!((s.min_hz, s.max_hz), (Some(10e3), Some(60e6)));
        assert!(!s.online && !s.tls && !s.gps && s.band_conditions.is_empty());
        assert_eq!((s.max_clients, s.available_clients), (4, 0));
    }

    #[test]
    fn bare_array_and_empty_lists() {
        let l =
            parse_public(r#"[{"host": "sdr.example.org", "port": 8073, "name": "A", "bypassed_users_only": true}]"#)
                .unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].url, "http://sdr.example.org:8073");
        assert!(l[0].online && l[0].password_only);
        assert_eq!((l[0].min_hz, l[0].max_hz), (None, None));
        assert!(parse_public(r#"{"count": 0, "instances": null}"#).unwrap().is_empty());
        assert!(parse_public(r#"{"count": 0, "instances": []}"#).unwrap().is_empty());
        assert!(parse_public("[]").unwrap().is_empty());
        assert!(parse_public(r#"[1, "x", null]"#).unwrap().is_empty());
        for bad in ["", "<html>", r#"{"error": "rate limited"}"#, "42"] {
            assert!(matches!(parse_public(bad), Err(Error::Protocol(_))), "{bad:?}");
        }
    }

    #[test]
    fn stored_json_round_trips() {
        let l = parse_public(LIST).unwrap();
        let back: Vec<PublicInstance> = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        let old: PublicInstance = serde_json::from_str(r#"{"url": "https://a.example"}"#).unwrap();
        assert_eq!(
            (old.url.as_str(), old.band_conditions.len(), old.online),
            ("https://a.example", 0, false)
        );
    }

    #[test]
    fn urls() {
        assert_eq!(
            instance_url("https://a.example/", "x", 1, false).unwrap(),
            "https://a.example"
        );
        assert_eq!(
            instance_url("http://1.2.3.4:8080/", "", 0, false).unwrap(),
            "http://1.2.3.4:8080"
        );
        assert_eq!(
            instance_url("https://example.com", "h.example", 443, true).unwrap(),
            "https://h.example"
        );
        assert_eq!(
            instance_url("https://example.com/", "H.example", 80, false).unwrap(),
            "http://h.example"
        );
        assert_eq!(
            instance_url("", "h.example", 8443, true).unwrap(),
            "https://h.example:8443"
        );
        assert_eq!(
            instance_url("h.example", "h.example", 0, true).unwrap(),
            "https://h.example"
        );
        assert_eq!(instance_url("https://", "", 0, false), None);
        assert_eq!(instance_url("", "", 0, false), None);
    }

    #[test]
    fn qualities() {
        assert_eq!(band_quality(35.0), Some("excellent"));
        assert_eq!(band_quality(30.0), Some("excellent"));
        assert_eq!(band_quality(29.9), Some("good"));
        assert_eq!(band_quality(20.0), Some("good"));
        assert_eq!(band_quality(6.0), Some("fair"));
        assert_eq!(band_quality(0.0), Some("poor"));
        assert_eq!(band_quality(-0.1), None);
    }

    #[test]
    #[allow(clippy::excessive_precision)] // the digits Go printed
    fn distances_match_the_collector() {
        // printed by the collector's calculateDistance and calculateBearing
        for (q, km, deg) in [
            (
                [56.036568, -3.351259, 43.297186, -8.317401],
                1459.9982997225886,
                196.10223938825524,
            ),
            ([51.5, -0.1, 41.7145, -72.7279], 5419.3832710017368, 288.60369774342274),
            ([0.0, 0.0, 0.0, 90.0], 10007.543398010286, 90.0),
            ([-33.9, 151.2, 40.7, -74.0], 15991.374131711947, 65.664230859584109),
            ([10.0, 10.0, 10.0, 10.0], 0.0, 0.0),
        ] {
            let (d, b) = distance_bearing(q[0], q[1], q[2], q[3]);
            assert!((d - km).abs() < 1e-9, "{q:?}: {d} km");
            assert!((b - deg).abs() < 1e-9, "{q:?}: {b} deg");
        }
    }
}

#[cfg(test)]
mod time_tests {
    use super::*;

    #[test]
    fn rfc3339_times() {
        assert_eq!(rfc3339_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339_ms("2026-12-17T11:50:00Z"), Some(1_797_508_200_000));
        assert_eq!(rfc3339_ms("2026-12-17T11:50:00.25Z"), Some(1_797_508_200_250));
        assert_eq!(rfc3339_ms("2026-12-17T11:50:00.123456789Z"), Some(1_797_508_200_123));
        assert_eq!(rfc3339_ms("2026-12-17T12:50:00+01:00"), Some(1_797_508_200_000));
        assert_eq!(rfc3339_ms("2026-12-17T10:20:00-01:30"), Some(1_797_508_200_000));
        assert_eq!(rfc3339_ms("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        for bad in ["", "2026-12-17", "2026-13-01T00:00:00Z", "2026-12-17T11:50:00", "2026-12-17T11:50:00Zx", "yesterday"] {
            assert_eq!(rfc3339_ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn conditions_count_for_30_minutes() {
        let p = PublicInstance { conditions_updated_ms: Some(1_000_000), ..Default::default() };
        assert!(p.conditions_fresh(1_000_000 + CONDITIONS_FRESH_MS));
        assert!(!p.conditions_fresh(1_000_001 + CONDITIONS_FRESH_MS));
    }
}
