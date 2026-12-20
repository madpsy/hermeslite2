//! What is at an address: a KiwiSDR (Offload) (kbridge answers its probe; kweb's page is titled "kweb"), a stock
//! KiwiSDR running kiwid (no kbridge; its web port answers `/status` with kiwid's key=value lines, `/VER` with
//! {"maj":..,"min":..}, or serves kiwid's page), or something else.

use crate::info::{Info, probe};
use crate::wire::DEFAULT_PORT;
use std::time::Duration;

/// The User-Agent requests carry: the program and its version, never anything about the user.
pub const USER_AGENT: &str = concat!("kiwioffload/", env!("CARGO_PKG_VERSION"));

/// What answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Identity {
    /// kiwi-offload: kbridge's description (`None`: kbridge did not answer, but the page is kweb's), and whether the
    /// web page is kweb's.
    KiwiOffload { info: Option<Box<Info>>, kweb: bool },
    /// A stock KiwiSDR (kiwid): its version ("1.812") and name when its status said them.
    KiwiSdr { version: Option<String>, name: Option<String> },
    /// Neither: what was seen, in words.
    Other(String),
}

/// What is at `host`: kbridge's probe on 9073, then the web port (`/status`, `/VER`, the page). Each step waits at
/// most `timeout`.
pub fn identify(host: &str, web_port: u16, timeout: Duration) -> Identity {
    identify_at(host, DEFAULT_PORT, web_port, timeout)
}

/// [`identify`] with kbridge on another port.
pub fn identify_at(host: &str, port: u16, web_port: u16, timeout: Duration) -> Identity {
    let base = base_url(host, web_port);
    if let Ok(info) = probe(host, port, timeout) {
        let kweb = get(&format!("{base}/"), timeout).is_ok_and(|(_, b)| page_kind(&b) == Some(Page::Kweb));
        return Identity::KiwiOffload { info: Some(Box::new(info)), kweb };
    }
    // no kbridge: what the web port says
    let mut seen = Vec::new();
    match get(&format!("{base}/status"), timeout) {
        Ok((200, body)) => {
            if let Some((version, name)) = kiwid_status(&body) {
                return Identity::KiwiSdr { version, name };
            }
            seen.push("/status is not kiwid's".to_string());
        }
        Ok((code, _)) => seen.push(format!("/status answered HTTP {code}")),
        Err(e) => {
            // nothing on the web port either
            return Identity::Other(format!("no kbridge on {port} and {e}"));
        }
    }
    if let Ok((200, body)) = get(&format!("{base}/VER"), timeout)
        && let Some(v) = kiwid_ver(&body)
    {
        return Identity::KiwiSdr { version: Some(v), name: None };
    }
    match get(&format!("{base}/"), timeout) {
        Ok((_, body)) => match page_kind(&body) {
            Some(Page::Kweb) => return Identity::KiwiOffload { info: None, kweb: true },
            Some(Page::Kiwid) => return Identity::KiwiSdr { version: None, name: None },
            None => seen.push("its page is neither kweb's nor a KiwiSDR's".into()),
        },
        Err(e) => seen.push(e),
    }
    Identity::Other(format!("no kbridge on {port}; {}", seen.join("; ")))
}

fn base_url(host: &str, web_port: u16) -> String {
    let h = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    match web_port {
        443 => format!("https://{h}"),
        80 => format!("http://{h}"),
        p => format!("http://{h}:{p}"),
    }
}

/// GET: the status and the body (at most 256 kB), or what went wrong in words.
fn get(url: &str, timeout: Duration) -> Result<(u16, String), String> {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(timeout)).http_status_as_error(false).build().into();
    let mut resp = agent.get(url).header("User-Agent", USER_AGENT).call().map_err(|e| match e {
        ureq::Error::Timeout(_) => format!("no answer from {url}"),
        ureq::Error::ConnectionFailed => format!("nothing answers at {url}"),
        ureq::Error::HostNotFound => format!("{url}: the host was not found"),
        e => format!("{url}: {e}"),
    })?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().with_config().limit(256 << 10).read_to_string().map_err(|e| format!("{url}: {e}"))?;
    Ok((status, body))
}

/// kiwid's `/status` (`rx/rx_server_ajax.cpp`, AJAX_STATUS): newline-separated key=value pairs beginning
/// "status=...", with "offline=", "users=" and "sw_version=KiwiSDR_v1.812" among them. The version and the name.
pub fn kiwid_status(body: &str) -> Option<(Option<String>, Option<String>)> {
    let mut keys = 0;
    let (mut version, mut name, mut status) = (None, None, false);
    for line in body.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            "status" => status = true,
            "offline" | "users" | "users_max" | "sdr_hw" | "bands" => keys += 1,
            "sw_version" => {
                version = v.strip_prefix("KiwiSDR_v").map(|s| s.trim().to_string());
                keys += 1;
            }
            "name" => name = Some(v.trim().to_string()).filter(|s| !s.is_empty()),
            _ => {}
        }
    }
    (status && (version.is_some() || keys >= 2)).then_some((version, name))
}

/// kiwid's `/VER` (AJAX_VERSION): {"maj":1,"min":812,"ts":...,"sp":...}. The version.
pub fn kiwid_ver(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body.trim()).ok()?;
    let (maj, min) = (v.get("maj")?.as_i64()?, v.get("min")?.as_i64()?);
    Some(format!("{maj}.{min}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Kweb,
    Kiwid,
}

/// Whose page it is: kweb's (`<title>kweb</title>`) or kiwid's (`web/openwebrx/index.html`: the kiwi body and logo).
pub(crate) fn page_kind(body: &str) -> Option<Page> {
    let lower = body.to_ascii_lowercase();
    if let Some(i) = lower.find("<title>") {
        let t = &lower[i + 7..];
        let t = &t[..t.find("</title>").unwrap_or(t.len().min(64))];
        if t.trim() == "kweb" || t.trim_start().starts_with("kweb ") {
            return Some(Page::Kweb);
        }
    }
    if lower.contains("id-kiwi-body") || lower.contains("kiwi_check_js_version") || lower.contains("kiwisdr.com") {
        return Some(Page::Kiwid);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// kiwid's /status as its format string makes it (abridged after the keys read here).
    const STATUS: &str = "status=active\noffline=no\nname=A KiwiSDR | Somewhere\nsdr_hw=KiwiSDR 2 v1.812 \u{2063} 📡 GPS \u{2063}\nop_email=\nbands=0-30000000\nfreq_offset=0.000\nmode=RX8_WF8\nusers=1\nusers_max=8\next_api=8\npreempt=0\navatar_ctime=1700000000\ngps=(0.0, 0.0)\ngrid=JJ00\ngps_good=8\nfixes=100\nfixes_min=10\nfixes_hour=600\ntdoa_id=\ntdoa_ch=8\nasl=50\nloc=Somewhere\nsw_version=KiwiSDR_v1.812\nantenna=wire\nsnr=20,15\n";

    #[test]
    fn kiwids_status() {
        let (v, n) = kiwid_status(STATUS).unwrap();
        assert_eq!(v.as_deref(), Some("1.812"));
        assert_eq!(n.as_deref(), Some("A KiwiSDR | Somewhere"));
        // private, with a password: still kiwid's
        let p = "status=private\nauth=password\noffline=no\nname=\nusers=0\nusers_max=4\n";
        assert_eq!(kiwid_status(p), Some((None, None)));
        assert_eq!(kiwid_status("status=ok\n"), None);
        assert_eq!(kiwid_status("<html>404</html>"), None);
        assert_eq!(kiwid_status(""), None);
    }

    #[test]
    fn kiwids_ver() {
        assert_eq!(kiwid_ver("{\"maj\":1,\"min\":812,\"ts\":1734567890123,\"sp\":0}").as_deref(), Some("1.812"));
        assert_eq!(kiwid_ver("{\"maj\":1}"), None);
        assert_eq!(kiwid_ver("nope"), None);
    }

    #[test]
    fn pages() {
        let kweb = "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>kweb</title>";
        assert_eq!(page_kind(kweb), Some(Page::Kweb));
        let kiwid = "<html lang=\"en\">\n\t<head>\n\t\t<title id=\"id-page-title\"></title>\n\t\t<script>var kiwi_check_js_version = [];</script></head>\n\t<body class=\"id-kiwi-body\">";
        assert_eq!(page_kind(kiwid), Some(Page::Kiwid));
        assert_eq!(page_kind("<title>kweb admin</title>"), Some(Page::Kweb));
        assert_eq!(page_kind("<title>OpenWebRX+</title>"), None);
        assert_eq!(page_kind("<title>kwebsite</title>"), None);
    }

    #[test]
    fn urls() {
        assert_eq!(base_url("k.local", 8073), "http://k.local:8073");
        assert_eq!(base_url("2001:db8::1", 8073), "http://[2001:db8::1]:8073");
        assert_eq!(base_url("k.local", 443), "https://k.local");
    }
}
