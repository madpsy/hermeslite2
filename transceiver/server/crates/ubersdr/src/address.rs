use crate::Error;

/// UberSDR's own port when it is not behind a proxy.
const DEFAULT_PORT: u16 = 8080;

/// Address forms a user types or pastes ("host", "host:port", "http[s]://host[:port][/path]", a public_url), to the
/// base URLs to try in order: no scheme, https then http; no port, the scheme's own and, for plain http, 8080 too.
/// A port of 443 or 80 with no scheme says which scheme it is. Bases carry no trailing slash; a path is kept, for a
/// receiver behind a proxy under one.
pub fn candidates(input: &str) -> Result<Vec<String>, Error> {
    let s = input.trim();
    if s.is_empty() {
        return Err(Error::Http("no address entered".into()));
    }
    let lower = s.to_ascii_lowercase();
    // ws[s]:// too, for an address copied from a socket URL
    let (scheme, rest) = if lower.starts_with("https://") {
        (Some("https"), &s[8..])
    } else if lower.starts_with("http://") {
        (Some("http"), &s[7..])
    } else if lower.starts_with("wss://") {
        (Some("https"), &s[6..])
    } else if lower.starts_with("ws://") {
        (Some("http"), &s[5..])
    } else if let Some(i) = s.find("://") {
        return Err(Error::Http(format!("{} addresses are not receivers", &s[..i])));
    } else {
        (None, s)
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    // the path only: a query or fragment from a pasted page link means nothing to the API
    let path = tail.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    // user:password@ in a pasted link is not ours to send
    let authority = authority.rsplit('@').next().unwrap_or("");
    let (host, port) = split_host_port(authority)?;
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err(Error::Http(format!("“{s}” is not an address")));
    }

    let base = |scheme: &str, port: Option<u16>| {
        let default = if scheme == "https" { 443 } else { 80 };
        match port {
            Some(p) if p != default => format!("{scheme}://{host}:{p}{path}"),
            _ => format!("{scheme}://{host}{path}"),
        }
    };
    let out = match (scheme, port) {
        (Some("https"), p) => vec![base("https", p)],
        (Some(_), Some(p)) => vec![base("http", Some(p))],
        (Some(_), None) => vec![base("http", None), base("http", Some(DEFAULT_PORT))],
        (None, Some(443)) => vec![base("https", None)],
        (None, Some(80)) => vec![base("http", None)],
        (None, Some(p)) => vec![base("https", Some(p)), base("http", Some(p))],
        (None, None) => vec![
            base("https", None),
            base("http", None),
            base("http", Some(DEFAULT_PORT)),
        ],
    };
    Ok(out)
}

/// "host", "host:port", "[v6]", "[v6]:port" or a bare v6 literal; the host lowercased, a v6 literal bracketed.
fn split_host_port(a: &str) -> Result<(String, Option<u16>), Error> {
    let bad_port = |p: &str| Error::Http(format!("“{p}” is not a port"));
    let parse_port = |p: &str| match p.parse::<u16>() {
        Ok(0) | Err(_) => Err(bad_port(p)),
        Ok(n) => Ok(Some(n)),
    };
    if let Some(inner) = a.strip_prefix('[') {
        let close = inner
            .find(']')
            .ok_or_else(|| Error::Http(format!("“{a}” is not an address")))?;
        let host = format!("[{}]", inner[..close].to_ascii_lowercase());
        let after = &inner[close + 1..];
        return match after.strip_prefix(':') {
            Some(p) => Ok((host, parse_port(p)?)),
            None if after.is_empty() => Ok((host, None)),
            None => Err(Error::Http(format!("“{a}” is not an address"))),
        };
    }
    match a.matches(':').count() {
        0 => Ok((a.to_ascii_lowercase(), None)),
        1 => {
            let (h, p) = a.split_once(':').unwrap_or((a, ""));
            Ok((h.to_ascii_lowercase(), parse_port(p)?))
        }
        // an unbracketed v6 literal can carry no port
        _ => Ok((format!("[{}]", a.to_ascii_lowercase()), None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> Vec<String> {
        candidates(s).unwrap()
    }

    #[test]
    fn bare_host() {
        assert_eq!(
            c("sdr.example.org"),
            [
                "https://sdr.example.org",
                "http://sdr.example.org",
                "http://sdr.example.org:8080"
            ]
        );
        assert_eq!(
            c("  44.31.241.12 "),
            [
                "https://44.31.241.12",
                "http://44.31.241.12",
                "http://44.31.241.12:8080"
            ]
        );
        assert_eq!(
            c("SDR.Example.ORG"),
            [
                "https://sdr.example.org",
                "http://sdr.example.org",
                "http://sdr.example.org:8080"
            ]
        );
    }

    #[test]
    fn host_and_port() {
        assert_eq!(
            c("44.31.241.12:8080"),
            ["https://44.31.241.12:8080", "http://44.31.241.12:8080"]
        );
        assert_eq!(c("sdr.example.org:443"), ["https://sdr.example.org"]);
        assert_eq!(c("sdr.example.org:80"), ["http://sdr.example.org"]);
        assert_eq!(
            c("sdr.example.org:8073/"),
            ["https://sdr.example.org:8073", "http://sdr.example.org:8073"]
        );
    }

    #[test]
    fn with_scheme() {
        assert_eq!(c("https://sdr.example.org"), ["https://sdr.example.org"]);
        assert_eq!(c("https://sdr.example.org:443/"), ["https://sdr.example.org"]);
        assert_eq!(c("https://sdr.example.org:8443"), ["https://sdr.example.org:8443"]);
        assert_eq!(c("http://44.31.241.12:8080/"), ["http://44.31.241.12:8080"]);
        assert_eq!(
            c("http://sdr.example.org"),
            ["http://sdr.example.org", "http://sdr.example.org:8080"]
        );
        assert_eq!(c("http://sdr.example.org:80"), ["http://sdr.example.org"]);
        assert_eq!(c("HTTPS://SDR.example.org"), ["https://sdr.example.org"]);
        assert_eq!(c("wss://sdr.example.org/ws"), ["https://sdr.example.org/ws"]);
        assert_eq!(c("ws://10.0.0.5:8080"), ["http://10.0.0.5:8080"]);
    }

    #[test]
    fn public_url_and_paths() {
        assert_eq!(
            c("https://m9psy-1.instance.ubersdr.org/"),
            ["https://m9psy-1.instance.ubersdr.org"]
        );
        assert_eq!(c("https://proxy.example.org/sdr/"), ["https://proxy.example.org/sdr"]);
        assert_eq!(
            c("https://sdr.example.org/?freq=14074000#x"),
            ["https://sdr.example.org"]
        );
        assert_eq!(
            c("sdr.example.org/sdr?x=1"),
            [
                "https://sdr.example.org/sdr",
                "http://sdr.example.org/sdr",
                "http://sdr.example.org:8080/sdr"
            ]
        );
        assert_eq!(c("https://user:pw@sdr.example.org"), ["https://sdr.example.org"]);
    }

    #[test]
    fn ipv6() {
        assert_eq!(
            c("[2001:db8::1]:8080"),
            ["https://[2001:db8::1]:8080", "http://[2001:db8::1]:8080"]
        );
        assert_eq!(
            c("http://[2001:DB8::1]"),
            ["http://[2001:db8::1]", "http://[2001:db8::1]:8080"]
        );
        assert_eq!(
            c("2001:db8::1"),
            [
                "https://[2001:db8::1]",
                "http://[2001:db8::1]",
                "http://[2001:db8::1]:8080"
            ]
        );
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
            "http://",
            "a b",
        ] {
            assert!(matches!(candidates(s), Err(Error::Http(_))), "{s:?}");
        }
    }
}
