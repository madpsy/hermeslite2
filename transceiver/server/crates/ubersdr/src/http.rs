use crate::{Error, USER_AGENT};
use std::time::Duration;

/// How long a receiver has to answer a request.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(6);

/// The largest reply read (the public list is about 700 kB).
const MAX_BODY: u64 = 16 << 20;

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        // refusals carry their reason in the body, so a status is not an error here
        .http_status_as_error(false)
        .build()
        .into()
}

/// GET `url`: the status and the body.
pub(crate) fn get(url: &str, timeout: Duration) -> Result<(u16, String), Error> {
    let resp = agent(timeout)
        .get(url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| unreachable(url, e))?;
    read(url, resp)
}

/// POST `json` to `url`: the status and the body.
pub(crate) fn post_json(url: &str, json: &str, timeout: Duration) -> Result<(u16, String), Error> {
    let resp = agent(timeout)
        .post(url)
        .header("User-Agent", USER_AGENT)
        .header("Content-Type", "application/json")
        .send(json)
        .map_err(|e| unreachable(url, e))?;
    read(url, resp)
}

fn read(url: &str, mut resp: ureq::http::Response<ureq::Body>) -> Result<(u16, String), Error> {
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_string()
        .map_err(|e| unreachable(url, e))?;
    Ok((status, body))
}

/// A transport failure in words.
fn unreachable(url: &str, e: ureq::Error) -> Error {
    Error::Http(match e {
        ureq::Error::Timeout(_) => format!("no answer from {url} (timed out)"),
        ureq::Error::HostNotFound => format!("{} was not found", host_of(url)),
        ureq::Error::ConnectionFailed => format!("could not connect to {url}"),
        ureq::Error::Tls(m) => format!("no secure connection to {url} ({m})"),
        ureq::Error::Rustls(m) => format!("no secure connection to {url} ({m})"),
        e => format!("could not reach {url} ({e})"),
    })
}

/// The host part of a URL, for messages.
pub(crate) fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?']).next().unwrap_or(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_for_messages() {
        assert_eq!(host_of("https://sdr.example.org/api/description"), "sdr.example.org");
        assert_eq!(host_of("http://10.0.0.5:8080"), "10.0.0.5:8080");
        assert_eq!(host_of("plain"), "plain");
    }

    #[test]
    fn transport_errors_in_words() {
        let words = |e| unreachable("http://h:1/x", e).to_string();
        assert_eq!(words(ureq::Error::HostNotFound), "h:1 was not found");
        assert_eq!(
            words(ureq::Error::ConnectionFailed),
            "could not connect to http://h:1/x"
        );
        assert_eq!(
            words(ureq::Error::Timeout(ureq::Timeout::Global)),
            "no answer from http://h:1/x (timed out)"
        );
    }
}
