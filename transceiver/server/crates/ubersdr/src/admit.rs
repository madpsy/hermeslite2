use crate::describe::{count, strings, text};
use crate::{Error, HumanChallenge, http};
use serde_json::Value;

/// The server's answer to `/connection`: the place it has given this session and on what terms.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Admission {
    pub allowed: bool,
    pub reason: String,
    /// The password (or the user's address) lifts the limits: no time limits, every IQ mode.
    pub bypassed: bool,
    /// The longest the session may last, in seconds; 0 unlimited.
    pub max_session_time_s: u32,
    /// How long the session may sit idle, in seconds; 0 no limit.
    pub session_timeout_s: u32,
    /// The wide IQ modes this user may open (iq48, iq96, iq192, iq384).
    pub allowed_iq_modes: Vec<String>,
    /// Seconds left of the daily allowance; None when there is no daily limit.
    pub daily_remaining_s: Option<i64>,
    /// Spectra this session may hold at once (`/ws/user-spectrum` vfo 0..n-1); 1 from a server that doesn't say.
    pub spectrum_vfos: u32,
}

/// The server's reason for a wrong password, word for word.
const BAD_PASSWORD: &str = "Invalid bypass password";

/// A fresh session ID: a lowercase version 4 UUID, the form the server accepts.
pub fn new_session_id() -> String {
    let mut b = [0u8; 16];
    // no randomness means no session; there is nothing better to fall back to
    getrandom::fill(&mut b).expect("the system's random source failed");
    uuid_v4(b)
}

fn uuid_v4(mut b: [u8; 16]) -> String {
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// POST `{base}/connection`: asks for a place for `session_id`, which every audio socket then names (the server
/// keeps the User-Agent sent here and refuses a socket whose session it has not seen). Refusals come back as
/// `Error::Refused` with the server's reason; a wrong password as `Error::BadPassword`. The server allows ten of
/// these a minute from one address.
pub fn admit(base: &str, session_id: &str, password: Option<&str>) -> Result<Admission, Error> {
    admit_with_pass(base, session_id, password, None)
}

/// The same with the pass from a human check done before, for a receiver that wants one (without: `Error::HumanCheck`).
pub fn admit_with_pass(
    base: &str,
    session_id: &str,
    password: Option<&str>,
    pass: Option<&str>,
) -> Result<Admission, Error> {
    let (status, body) =
        http::post_json(&format!("{base}/connection"), &admit_request(session_id, password, pass), http::TIMEOUT)?;
    admission_from_response(status, &body)
}

/// The request body: the session and, when there are any, the password and the human check's pass.
pub(crate) fn admit_request(session_id: &str, password: Option<&str>, pass: Option<&str>) -> String {
    let mut o = serde_json::Map::new();
    o.insert("user_session_id".into(), session_id.into());
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        o.insert("password".into(), p.into());
    }
    if let Some(p) = pass.filter(|p| !p.is_empty()) {
        o.insert("human_pass".into(), p.into());
    }
    Value::Object(o).to_string()
}

/// `/connection`'s reply to an admission or an error. The server answers 403, 429, 410, 503 or 400 with
/// `allowed: false` and its reason; a body that is not its JSON is a refusal by whatever is in front of it.
pub fn admission_from_response(status: u16, body: &str) -> Result<Admission, Error> {
    let v: Value = match serde_json::from_str::<Value>(body) {
        Ok(v) if v.is_object() => v,
        _ => {
            return Err(match status {
                200 => Error::Protocol("the admission reply was not JSON".into()),
                404 => Error::NotUberSdr("no admission check".into()),
                s => Error::Refused { status: s, reason: first_line(body) },
            });
        }
    };
    let reason = text(&v["reason"]);
    if reason == BAD_PASSWORD {
        return Err(Error::BadPassword);
    }
    if let Some(c) = HumanChallenge::in_refusal(&v) {
        return Err(Error::HumanCheck(c));
    }
    let allowed = v["allowed"].as_bool().unwrap_or(false);
    if status != 200 || !allowed {
        return Err(Error::Refused { status, reason });
    }
    Ok(Admission {
        allowed,
        reason,
        bypassed: v["bypassed"].as_bool().unwrap_or(false),
        max_session_time_s: count(&v["max_session_time"]),
        session_timeout_s: count(&v["session_timeout"]),
        allowed_iq_modes: strings(&v["allowed_iq_modes"]),
        // -1 is the server's "unlimited"
        daily_remaining_s: v["daily_time_remaining_secs"].as_i64().filter(|s| *s >= 0),
        spectrum_vfos: v["spectrum_vfos"].as_u64().filter(|n| *n > 0).map_or(1, |n| n.min(64) as u32),
    })
}

/// A plain-text reason, kept short.
pub(crate) fn first_line(body: &str) -> String {
    let line = body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    line.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_ids_match_the_servers_pattern() {
        let ok = |s: &str| {
            let parts: Vec<&str> = s.split('-').collect();
            let lens: Vec<usize> = parts.iter().map(|p| p.len()).collect();
            lens == [8, 4, 4, 4, 12]
                && s.chars().all(|c| c == '-' || c.is_ascii_digit() || ('a'..='f').contains(&c))
                && parts[2].starts_with(['1', '2', '3', '4', '5'])
                && parts[3].starts_with(['8', '9', 'a', 'b'])
        };
        for _ in 0..100 {
            let id = new_session_id();
            assert!(ok(&id), "{id}");
            assert!(id.as_bytes()[14] == b'4');
        }
        assert_ne!(new_session_id(), new_session_id());
        assert_eq!(uuid_v4([0xff; 16]), "ffffffff-ffff-4fff-bfff-ffffffffffff");
        assert_eq!(uuid_v4([0; 16]), "00000000-0000-4000-8000-000000000000");
    }

    #[test]
    fn request_bodies() {
        let id = "0e8d6e2a-3c39-4f43-9d3e-2b0f1c7e9a11";
        assert_eq!(admit_request(id, None, None), format!(r#"{{"user_session_id":"{id}"}}"#));
        assert_eq!(admit_request(id, Some(""), None), format!(r#"{{"user_session_id":"{id}"}}"#));
        assert_eq!(
            admit_request(id, Some("s\"cret"), None),
            format!(r#"{{"password":"s\"cret","user_session_id":"{id}"}}"#)
        );
        assert_eq!(
            admit_request(id, None, Some("p4ss")),
            format!(r#"{{"human_pass":"p4ss","user_session_id":"{id}"}}"#)
        );
    }

    #[test]
    fn allowed() {
        let body = r#"{"client_ip":"192.0.2.7","allowed":true,"session_timeout":600,"max_session_time":3600,
            "bypassed":false,"allowed_iq_modes":["iq48"],"daily_time_used_secs":120,"daily_time_remaining_secs":3480,
            "vfos":2,"spectrum_vfos":2}"#;
        assert_eq!(
            admission_from_response(200, body).unwrap(),
            Admission {
                allowed: true,
                reason: String::new(),
                bypassed: false,
                max_session_time_s: 3600,
                session_timeout_s: 600,
                allowed_iq_modes: vec!["iq48".into()],
                daily_remaining_s: Some(3480),
                spectrum_vfos: 2,
            }
        );
        let bypassed = r#"{"client_ip":"192.0.2.7","allowed":true,"session_timeout":0,"max_session_time":0,
            "bypassed":true,"allowed_iq_modes":["iq48","iq96","iq192","iq384"],"daily_time_used_secs":0,
            "daily_time_remaining_secs":-1}"#;
        let a = admission_from_response(200, bypassed).unwrap();
        assert!(a.bypassed);
        assert_eq!(a.daily_remaining_s, None);
        assert_eq!(a.allowed_iq_modes.len(), 4);
        // (no spectrum_vfos: the one spectrum every server gives)
        assert_eq!(a.spectrum_vfos, 1);
        // an older server: no daily fields, null modes
        let old =
            r#"{"allowed":true,"session_timeout":300,"max_session_time":0,"bypassed":false,"allowed_iq_modes":null}"#;
        let a = admission_from_response(200, old).unwrap();
        assert_eq!((a.session_timeout_s, a.daily_remaining_s, a.allowed_iq_modes.len()), (300, None, 0));
    }

    fn refusal(status: u16, reason: &str) -> Error {
        let body = format!(
            r#"{{"client_ip":"","allowed":false,"reason":{},"session_timeout":0,"max_session_time":0,"bypassed":false,
            "allowed_iq_modes":null,"daily_time_used_secs":0,"daily_time_remaining_secs":0,"vfos":0,"spectrum_vfos":0}}"#,
            serde_json::to_string(reason).unwrap()
        );
        admission_from_response(status, &body).unwrap_err()
    }

    #[test]
    fn refusals() {
        assert!(matches!(refusal(403, "Invalid bypass password"), Error::BadPassword));
        for (status, reason) in [
            (403, "This receiver requires a password to access"),
            (429, "Rate limit exceeded. Please wait before trying again."),
            (403, "Your IP address has been banned"),
            (403, "Your browser or client has been banned"),
            (400, "Invalid or missing user_session_id"),
            (410, "Your session has been terminated. Please refresh the page."),
            (503, "Maximum unique users reached (20 of 20)"),
            (503, "Maximum unique users per IP reached (2)"),
            (429, "Daily time limit reached (60 minutes per 24 hours). Please try again later."),
            (405, "Method not allowed, use POST"),
            (400, "Invalid request body"),
        ] {
            match refusal(status, reason) {
                Error::Refused { status: s, reason: r } => assert_eq!((s, r.as_str()), (status, reason)),
                e => panic!("{status} {reason}: {e:?}"),
            }
        }
        // allowed false with 200 is still a refusal
        assert!(matches!(refusal(200, "odd"), Error::Refused { status: 200, .. }));
        assert_eq!(
            refusal(503, "Maximum unique users reached (20 of 20)").to_string(),
            "the receiver is full (20 of 20 users)"
        );
    }

    #[test]
    fn replies_that_are_not_the_servers() {
        assert!(matches!(admission_from_response(200, "<html>"), Err(Error::Protocol(_))));
        assert!(matches!(admission_from_response(404, "404 page not found"), Err(Error::NotUberSdr(_))));
        match admission_from_response(502, "\n  Bad Gateway  \n<hr>") {
            Err(Error::Refused { status: 502, reason }) => assert_eq!(reason, "Bad Gateway"),
            e => panic!("{e:?}"),
        }
        assert!(matches!(admission_from_response(200, "[]"), Err(Error::Protocol(_))));
    }
}
