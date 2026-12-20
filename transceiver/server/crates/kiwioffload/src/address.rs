//! The address forms a user types or pastes for a KiwiSDR (Offload): "host", "host:port", a kweb page URL
//! ("http://host:8073/", with any path), https, IPv6 in brackets.

use crate::Error;
use crate::wire::{DEFAULT_PORT, WEB_PORT};
use std::fmt;

/// Where a box is: its host, kbridge's port and the web page's port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// A name or an address, lowercased; an IPv6 literal without its brackets.
    pub host: String,
    /// kbridge's host port (9073).
    pub port: u16,
    /// kweb's (or kiwid's) web port (8073).
    pub web_port: u16,
}

impl Address {
    /// `host` and `host:port` (port 8073 is the web page's: kbridge is then the same host's 9073; any other port is
    /// kbridge's), `http[s]://host[:port][/path]` (always a web page: kbridge on 9073; the port, or the scheme's
    /// own, the web port), `[v6]` and `[v6]:port`, or a bare v6 literal.
    pub fn parse(input: &str) -> Result<Address, Error> {
        let s = input.trim();
        if s.is_empty() {
            return Err(Error::BadAddress("no address entered".into()));
        }
        let lower = s.to_ascii_lowercase();
        let (scheme, rest) = if lower.starts_with("https://") {
            (Some(443), &s[8..])
        } else if lower.starts_with("http://") {
            (Some(80), &s[7..])
        } else if let Some(i) = s.find("://") {
            return Err(Error::BadAddress(format!("{} addresses are not receivers", &s[..i])));
        } else {
            (None, s)
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        // user:password@ in a pasted link is not ours to use
        let authority = rest[..end].rsplit('@').next().unwrap_or("");
        let (host, port) = split_host_port(authority, s)?;
        if host.is_empty() || host.contains(char::is_whitespace) || host.contains(['[', ']']) {
            return Err(Error::BadAddress(format!("“{s}” is not an address")));
        }
        let (port, web_port) = match (scheme, port) {
            (Some(default), p) => (DEFAULT_PORT, p.unwrap_or(default)),
            (None, Some(WEB_PORT)) => (DEFAULT_PORT, WEB_PORT),
            (None, Some(p)) => (p, WEB_PORT),
            (None, None) => (DEFAULT_PORT, WEB_PORT),
        };
        Ok(Address { host, port, web_port })
    }

    /// The host as it goes in a URL or before a port (an IPv6 literal bracketed).
    pub fn url_host(&self) -> String {
        if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() }
    }

    /// The web page's URL.
    pub fn web_url(&self) -> String {
        match self.web_port {
            443 => format!("https://{}/", self.url_host()),
            80 => format!("http://{}/", self.url_host()),
            p => format!("http://{}:{p}/", self.url_host()),
        }
    }
}

impl fmt::Display for Address {
    /// "host:port" for kbridge.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.url_host(), self.port)
    }
}

/// "host", "host:port", "[v6]", "[v6]:port" or a bare v6 literal; the host lowercased, a v6 literal unbracketed.
fn split_host_port(a: &str, whole: &str) -> Result<(String, Option<u16>), Error> {
    let bad = || Error::BadAddress(format!("“{whole}” is not an address"));
    let parse_port = |p: &str| match p.parse::<u16>() {
        Ok(0) | Err(_) => Err(Error::BadAddress(format!("“{p}” is not a port"))),
        Ok(n) => Ok(Some(n)),
    };
    if let Some(inner) = a.strip_prefix('[') {
        let close = inner.find(']').ok_or_else(bad)?;
        let host = inner[..close].to_ascii_lowercase();
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return Err(bad());
        }
        let after = &inner[close + 1..];
        return match after.strip_prefix(':') {
            Some(p) => Ok((host, parse_port(p)?)),
            None if after.is_empty() => Ok((host, None)),
            None => Err(bad()),
        };
    }
    match a.matches(':').count() {
        0 => Ok((a.to_ascii_lowercase(), None)),
        1 => {
            let (h, p) = a.split_once(':').unwrap_or((a, ""));
            Ok((h.to_ascii_lowercase(), parse_port(p)?))
        }
        // an unbracketed v6 literal can carry no port
        _ => {
            let h = a.to_ascii_lowercase();
            if h.parse::<std::net::Ipv6Addr>().is_err() {
                return Err(bad());
            }
            Ok((h, None))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> (String, u16, u16) {
        let x = Address::parse(s).unwrap();
        (x.host, x.port, x.web_port)
    }
    fn t(h: &str, p: u16, w: u16) -> (String, u16, u16) {
        (h.into(), p, w)
    }

    #[test]
    fn bare_host_and_port() {
        assert_eq!(a("kiwi.local"), t("kiwi.local", 9073, 8073));
        assert_eq!(a("  192.0.2.9 "), t("192.0.2.9", 9073, 8073));
        assert_eq!(a("Kiwi.Example.ORG"), t("kiwi.example.org", 9073, 8073));
        assert_eq!(a("192.0.2.9:9073"), t("192.0.2.9", 9073, 8073));
        assert_eq!(a("192.0.2.9:8073"), t("192.0.2.9", 9073, 8073)); // kweb's port: the same host's kbridge
        assert_eq!(a("192.0.2.9:19073"), t("192.0.2.9", 19073, 8073)); // (a forwarded kbridge)
        assert_eq!(a("kiwi.local:8073/"), t("kiwi.local", 9073, 8073));
    }

    #[test]
    fn web_page_urls() {
        assert_eq!(a("http://192.0.2.9:8073/"), t("192.0.2.9", 9073, 8073));
        assert_eq!(a("http://192.0.2.9:8073/admin.html?x=1#y"), t("192.0.2.9", 9073, 8073));
        assert_eq!(a("http://kiwi.local:8073"), t("kiwi.local", 9073, 8073));
        assert_eq!(a("HTTP://KIWI.local/"), t("kiwi.local", 9073, 80));
        assert_eq!(a("https://kiwi.example.org/"), t("kiwi.example.org", 9073, 443));
        assert_eq!(a("https://kiwi.example.org:8443/sdr"), t("kiwi.example.org", 9073, 8443));
        assert_eq!(a("http://user:pw@kiwi.local:8073/"), t("kiwi.local", 9073, 8073));
    }

    #[test]
    fn ipv6() {
        assert_eq!(a("[2001:db8::1]"), t("2001:db8::1", 9073, 8073));
        assert_eq!(a("[2001:DB8::1]:9073"), t("2001:db8::1", 9073, 8073));
        assert_eq!(a("[2001:db8::1]:8073"), t("2001:db8::1", 9073, 8073));
        assert_eq!(a("http://[2001:db8::1]:8073/"), t("2001:db8::1", 9073, 8073));
        assert_eq!(a("2001:db8::1"), t("2001:db8::1", 9073, 8073));
        let x = Address::parse("[2001:db8::1]:9073").unwrap();
        assert_eq!(x.to_string(), "[2001:db8::1]:9073");
        assert_eq!(x.web_url(), "http://[2001:db8::1]:8073/");
    }

    #[test]
    fn urls_back() {
        assert_eq!(Address::parse("kiwi.local").unwrap().web_url(), "http://kiwi.local:8073/");
        assert_eq!(Address::parse("https://k.example.org/").unwrap().web_url(), "https://k.example.org/");
        assert_eq!(Address::parse("http://k.example.org/").unwrap().web_url(), "http://k.example.org/");
        assert_eq!(Address::parse("k:9073").unwrap().to_string(), "k:9073");
    }

    #[test]
    fn not_addresses() {
        for s in [
            "",
            "   ",
            "ftp://x.org",
            "host:port",
            "host:0",
            "host:70000",
            "[::1",
            "[::1]x",
            "[nothex]:9073",
            "http://",
            "a b",
            "1:2:3",
            "http://[::1/",
        ] {
            assert!(matches!(Address::parse(s), Err(Error::BadAddress(_))), "{s:?}");
        }
    }
}
