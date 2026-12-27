//! The human check a receiver's owner may ask for. `/connection` then refuses with a challenge; a person answers it on
//! the receiver's own page, in a web browser anywhere, while this asks the receiver whether they have. It then gives a
//! pass, good for a day unless the owner says otherwise, and `/connection` lets the pass's holder in.

use crate::{Error, http};
use serde_json::Value;
use std::fmt;

/// The code of a refusal that the check puts right.
pub(crate) const REQUIRED: &str = "human_check_required";

/// A check to be done. The secret stays here: the pass is given to whoever holds it.
#[derive(Clone, PartialEq)]
pub struct HumanChallenge {
    secret: String,
    challenge: String,
    /// How long it can be answered, in seconds.
    pub expires_in_s: u32,
}

impl fmt::Debug for HumanChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HumanChallenge({})", self.challenge)
    }
}

/// What the receiver says of a check being waited for.
#[derive(Clone, PartialEq)]
pub enum HumanAnswer {
    Pending,
    /// Done: the pass, and how long it's good for in seconds.
    Pass {
        pass: String,
        expires_in_s: u32,
    },
    /// It asks nobody any more: connect without one.
    NotNeeded,
    /// Not done in time: a new challenge is needed.
    Expired,
}

/// As the receiver writes its tokens: base64 for addresses, no padding.
fn token(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    let ok = (16..=256).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then(|| s.to_string())
}

impl HumanChallenge {
    /// The one in a `/connection` refusal, if that's what it is.
    pub(crate) fn in_refusal(v: &Value) -> Option<HumanChallenge> {
        if v["code"] != REQUIRED {
            return None;
        }
        let c = &v["human_challenge"];
        Some(HumanChallenge {
            secret: token(&c["secret"])?,
            challenge: token(&c["challenge"])?,
            expires_in_s: c["expires_in"].as_u64().filter(|s| *s > 0).unwrap_or(3600).min(86_400) as u32,
        })
    }

    /// Where a person does it: the receiver's own page.
    pub fn page_url(&self, base: &str) -> String {
        format!("{}/human?c={}", base.trim_end_matches('/'), self.challenge)
    }

    /// POST `{base}/api/human/verify`: whether it has been done.
    pub fn ask(&self, base: &str) -> Result<HumanAnswer, Error> {
        let url = format!("{}/api/human/verify", base.trim_end_matches('/'));
        let body = serde_json::json!({ "secret": self.secret }).to_string();
        let (status, reply) = http::post_json(&url, &body, http::TIMEOUT)?;
        answer_from_response(status, &reply)
    }
}

pub(crate) fn answer_from_response(status: u16, body: &str) -> Result<HumanAnswer, Error> {
    match status {
        200 => {
            let v: Value = serde_json::from_str(body)
                .map_err(|_| Error::Protocol("its answer about the human check was not JSON".into()))?;
            match token(&v["pass"]) {
                Some(pass) => Ok(HumanAnswer::Pass {
                    pass,
                    expires_in_s: v["expires_in"].as_u64().unwrap_or(0).min(u32::MAX as u64) as u32,
                }),
                None if v["not_needed"] == true => Ok(HumanAnswer::NotNeeded),
                None => Err(Error::Protocol("its answer about the human check had no pass".into())),
            }
        }
        202 => Ok(HumanAnswer::Pending),
        410 => Ok(HumanAnswer::Expired),
        400 | 403 | 404 => Err(Error::Refused { status, reason: "it did not accept the human check".into() }),
        // (busy, or whatever is in front of it: it may come back)
        s => Err(Error::Http(format!("no answer about the human check (HTTP {s})"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admission_from_response;

    const C: &str = "Yn1qkq4dU3J0m0m3cPzq0E5h0m9m2bq3t8V1xw-_aZ0";
    const S: &str = "c2VjcmV0c2VjcmV0c2VjcmV0c2VjcmV0c2VjcmV0c2VjcmV0c2Vj";

    fn refusal(secret: &str, challenge: &str) -> String {
        serde_json::json!({
            "client_ip": "192.0.2.7", "allowed": false, "reason": "Please use a web browser", "code": REQUIRED,
            "human_challenge": { "secret": secret, "challenge": challenge, "embed_url": "https://verify.example/embed",
                                 "origin": "https://verify.example", "expires_in": 3600 },
        })
        .to_string()
    }

    #[test]
    fn a_refusal_asks_for_the_check() {
        let Err(Error::HumanCheck(c)) = admission_from_response(403, &refusal(S, C)) else { panic!("no check") };
        assert_eq!(c.page_url("https://sdr.example.org/"), format!("https://sdr.example.org/human?c={C}"));
        assert_eq!(c.expires_in_s, 3600);
        assert!(!format!("{c:?}").contains(S), "the secret isn't for logs");
        assert!(!c.page_url("https://sdr.example.org").contains(S));
    }

    #[test]
    fn a_challenge_that_isnt_one_is_a_plain_refusal() {
        for (s, c) in
            [("", C), (S, ""), (S, "x"), (S, "aaaaaaaaaaaaaaaaaaaa&next=//evil"), (S, "aaaaaaaaaaaaaaaaaaaa\"><b>")]
        {
            assert!(
                matches!(admission_from_response(403, &refusal(s, c)), Err(Error::Refused { status: 403, .. })),
                "{c}"
            );
        }
    }

    #[test]
    fn answers_while_it_waits() {
        let of = |s, b: &str| answer_from_response(s, b);
        assert!(matches!(of(202, r#"{"pending":true}"#), Ok(HumanAnswer::Pending)));
        assert!(matches!(of(200, r#"{"not_needed":true}"#), Ok(HumanAnswer::NotNeeded)));
        assert!(matches!(of(410, r#"{"error":"expired"}"#), Ok(HumanAnswer::Expired)));
        let Ok(HumanAnswer::Pass { pass, expires_in_s }) = of(200, &format!(r#"{{"pass":"{S}","expires_in":86000}}"#))
        else {
            panic!("no pass")
        };
        assert_eq!((pass.as_str(), expires_in_s), (S, 86_000));
        for s in [400, 403, 404] {
            assert!(matches!(of(s, "{}"), Err(Error::Refused { .. })), "{s}: no use asking again");
        }
        for s in [429, 502, 503] {
            assert!(matches!(of(s, "busy"), Err(Error::Http(_))), "{s}: asked again");
        }
        assert!(matches!(of(200, "<html>"), Err(Error::Protocol(_))));
        assert!(matches!(of(200, "{}"), Err(Error::Protocol(_))));
    }
}
