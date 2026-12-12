//! Who may use the server. Localhost is open (the operator at the radio); anyone else signs in with the password
//! set in the Radios window (or `--token`), and only then may transmit. With none set, remote clients may listen only.
//!
//! A browser signs in once (`POST /api/login`) and gets an HttpOnly session cookie; other clients send
//! `Authorization: Bearer <token>`. Every WebSocket upgrade also checks that a browser's `Origin` is this server's own
//! page: WebSockets ignore CORS, so without the check any web page the operator opens could key the radio.

use axum::http::{HeaderMap, header};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

pub const COOKIE: &str = "hl2trx_session";
/// The same over https, where it's never sent in the clear (a name of its own: a browser keeps one cookie of a name for
/// both, and lets http replace none that https set).
const SECURE_COOKIE: &str = "__Host-hl2trx_session";
const SESSION_LIFE: Duration = Duration::from_secs(30 * 24 * 3600);

/// On every request that came through the Cloudflare tunnel (`tunnel::mark`: put there by the server, on a port only the
/// tunnel uses). One that says so of itself elsewhere only gives up being local.
pub const TUNNEL: &str = "x-hl2trx-tunnel";

pub fn through_tunnel(h: &HeaderMap) -> bool {
    h.contains_key(TUNNEL)
}

/// The shortest password taken.
pub const MIN_PASSWORD: usize = 8;

/// Passwords tried through the tunnel: after a few wrong ones, an address waits before the next.
#[derive(Default)]
pub struct Tries(Mutex<HashMap<std::net::IpAddr, (u32, Instant)>>);

const TRIES: u32 = 5;
const TRIES_WAIT: Duration = Duration::from_secs(60);
const TRIES_FORGET: Duration = Duration::from_secs(15 * 60);

impl Tries {
    /// Whose try it is: the visitor's address, as Cloudflare gives it (an IPv6 one's network: a home has all of one).
    pub fn who(h: &HeaderMap) -> std::net::IpAddr {
        match h.get("cf-connecting-ip").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()) {
            Some(std::net::IpAddr::V6(a)) => std::net::Ipv6Addr::from_bits(a.to_bits() >> 64 << 64).into(),
            Some(a) => a,
            None => std::net::Ipv4Addr::UNSPECIFIED.into(),
        }
    }

    pub fn may(&self, who: std::net::IpAddr, now: Instant) -> bool {
        let mut t = self.0.lock();
        t.retain(|_, (_, at)| now.duration_since(*at) < TRIES_FORGET);
        t.get(&who).is_none_or(|(n, at)| *n < TRIES || now.duration_since(*at) >= TRIES_WAIT)
    }

    pub fn tried(&self, who: std::net::IpAddr, right: bool, now: Instant) {
        let mut t = self.0.lock();
        if right {
            t.remove(&who);
        } else {
            let e = t.entry(who).or_insert((0, now));
            *e = (e.0 + 1, now);
        }
    }
}

/// On a request that came over https.
#[derive(Clone, Copy, Debug)]
pub struct Secure;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Refused (a foreign page, or a remote client without the token when one is set).
    None,
    /// Receive only (a remote client, no token configured).
    Listen,
    /// Receive and transmit.
    Full,
}

pub struct Access {
    token: Mutex<Option<String>>,
    /// Given on the command line (or in the environment): not changed from the pages.
    fixed: bool,
    sessions: Mutex<HashMap<String, Instant>>,
}

impl Access {
    pub fn new(token: Option<String>, fixed: bool) -> Access {
        Access { token: Mutex::new(token.filter(|t| !t.trim().is_empty())), fixed, sessions: Mutex::new(HashMap::new()) }
    }

    pub fn has_token(&self) -> bool {
        self.token.lock().is_some()
    }

    pub fn fixed(&self) -> bool {
        self.fixed
    }

    /// A new password (None or blank: none). Every sign-in ends. Refused when it was given on the command line.
    pub fn set_token(&self, token: Option<String>) -> Result<(), &'static str> {
        if self.fixed {
            return Err("the password was set when the server was started (--token or HL2TRX_TOKEN): change it there");
        }
        *self.token.lock() = token.filter(|t| !t.trim().is_empty());
        self.sessions.lock().clear();
        Ok(())
    }

    /// What a request may do.
    pub fn level(&self, peer: SocketAddr, h: &HeaderMap) -> Level {
        if !same_origin(h) {
            return Level::None;
        }
        if is_local(peer, h) || self.signed_in(h) {
            return Level::Full;
        }
        // (from the internet nobody even listens without the password)
        if self.has_token() || through_tunnel(h) { Level::None } else { Level::Listen }
    }

    fn signed_in(&self, h: &HeaderMap) -> bool {
        let Some(t) = self.token.lock().clone() else { return false };
        if let Some(b) = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")) {
            return eq_ct(b.trim().as_bytes(), t.as_bytes());
        }
        let mut s = self.sessions.lock();
        let now = Instant::now();
        s.retain(|_, until| *until > now);
        [SECURE_COOKIE, COOKIE].into_iter().filter_map(|c| cookie(h, c)).any(|id| s.contains_key(id))
    }

    /// A sign-in: a new session id when the token is right.
    pub fn login(&self, token: &str) -> Option<String> {
        let t = self.token.lock().clone()?;
        if !eq_ct(token.trim().as_bytes(), t.as_bytes()) {
            return None;
        }
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).ok()?;
        let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
        self.sessions.lock().insert(id.clone(), Instant::now() + SESSION_LIFE);
        Some(id)
    }

    pub fn logout(&self, h: &HeaderMap) {
        for id in [SECURE_COOKIE, COOKIE].into_iter().filter_map(|c| cookie(h, c)) {
            self.sessions.lock().remove(id);
        }
    }

    /// The cookie a sign-in gives, over https or not.
    pub fn session_cookie(id: &str, secure: bool) -> String {
        Self::set_cookie(id, SESSION_LIFE.as_secs(), secure)
    }

    /// What takes it away again.
    pub fn no_cookie(secure: bool) -> String {
        Self::set_cookie("", 0, secure)
    }

    fn set_cookie(id: &str, age: u64, secure: bool) -> String {
        let (name, attr) = if secure { (SECURE_COOKIE, "; Secure") } else { (COOKIE, "") };
        format!("{name}={id}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}{attr}")
    }
}

/// The operator's own machine: a loopback peer that no proxy forwarded (a proxy on this host would make every remote
/// client look local), asking for a loopback name (a page whose own name was pointed at 127.0.0.1 afterwards, DNS
/// rebinding, passes the origin check but names itself, not localhost).
pub fn is_local(peer: SocketAddr, h: &HeaderMap) -> bool {
    loopback_peer(peer, h) && h.get(header::HOST).and_then(|v| v.to_str().ok()).is_none_or(loopback_host)
}

/// `localhost` (or a name under it), 127.x.x.x or [::1], with or without a port.
fn loopback_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(n, p)| if p.chars().all(|c| c.is_ascii_digit()) { n } else { host })
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost" || name.ends_with(".localhost") || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn loopback_peer(peer: SocketAddr, h: &HeaderMap) -> bool {
    let ip = match peer.ip() {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map(std::net::IpAddr::V4).unwrap_or(std::net::IpAddr::V6(v6)),
        ip => ip,
    };
    ip.is_loopback() && ![TUNNEL, "forwarded", "x-forwarded-for", "x-real-ip"].iter().any(|k| h.contains_key(*k))
}

/// No `Origin` (not a browser), or the page's origin is this server (its host and port).
pub fn same_origin(h: &HeaderMap) -> bool {
    let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return true };
    let Some(host) = h.get(header::HOST).and_then(|v| v.to_str().ok()) else { return false };
    let o = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")).unwrap_or("");
    o.eq_ignore_ascii_case(host)
}

fn cookie<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

/// Equal, in a time that doesn't depend on where they differ.
fn eq_ct(a: &[u8], b: &[u8]) -> bool {
    let mut d = (a.len() ^ b.len()) as u8 | (a.len() != b.len()) as u8;
    for (i, x) in a.iter().enumerate() {
        d |= x ^ b.get(i % b.len().max(1)).copied().unwrap_or(0);
    }
    d == 0
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_loopback_names_are_the_operator() {
        for h in ["localhost:8073", "127.0.0.1:8073", "[::1]:8073", "localhost", "a.localhost:1", "127.1.2.3"] {
            assert!(super::loopback_host(h), "{h}");
        }
        for h in ["evil.example:8073", "192.168.1.5:8073", "localhost.evil.example", "127.0.0.1.evil.example:80"] {
            assert!(!super::loopback_host(h), "{h}");
        }
    }

    use super::*;
    use axum::http::HeaderValue;

    fn hm(kv: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in kv {
            h.append(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }
    const LOCAL: &str = "127.0.0.1:50000";
    const REMOTE: &str = "192.168.9.20:50000";

    #[test]
    fn localhost_is_open_unless_proxied() {
        let a = Access::new(Some("s3cret".into()), false);
        assert_eq!(a.level(LOCAL.parse().unwrap(), &hm(&[("host", "127.0.0.1:8073")])), Level::Full);
        assert_eq!(a.level("[::1]:5".parse().unwrap(), &hm(&[])), Level::Full);
        assert_eq!(a.level(LOCAL.parse().unwrap(), &hm(&[("x-forwarded-for", "203.0.113.9")])), Level::None);
    }

    #[test]
    fn remote_needs_the_token_and_listens_without_one_set() {
        let open = Access::new(None, false);
        assert_eq!(open.level(REMOTE.parse().unwrap(), &hm(&[])), Level::Listen);
        assert!(open.login("anything").is_none());
        let a = Access::new(Some("s3cret".into()), false);
        let peer = REMOTE.parse().unwrap();
        assert_eq!(a.level(peer, &hm(&[])), Level::None);
        assert_eq!(a.level(peer, &hm(&[("authorization", "Bearer s3cret")])), Level::Full);
        assert_eq!(a.level(peer, &hm(&[("authorization", "Bearer s3cre")])), Level::None);
        assert!(a.login("wrong").is_none());
        let id = a.login("s3cret").unwrap();
        assert_eq!(id.len(), 64);
        let with = hm(&[("cookie", &format!("theme=dark; {COOKIE}={id}"))]);
        assert_eq!(a.level(peer, &with), Level::Full);
        a.logout(&with);
        assert_eq!(a.level(peer, &with), Level::None);
        assert_eq!(a.level(peer, &hm(&[("cookie", &format!("{COOKIE}=00"))])), Level::None);
        // Over https the cookie is another, sent over https only; an old one of http's beside it does no harm.
        let id = a.login("s3cret").unwrap();
        let set = Access::session_cookie(&id, true);
        assert!(set.starts_with(&format!("__Host-hl2trx_session={id}; Path=/;")) && set.ends_with("; Secure"), "{set}");
        let with = hm(&[("cookie", &format!("{COOKIE}=00; {SECURE_COOKIE}={id}"))]);
        assert_eq!(a.level(peer, &with), Level::Full);
        a.logout(&with);
        assert_eq!(a.level(peer, &with), Level::None);
    }

    /// A new password takes over at once and ends every sign-in; clearing it leaves remote clients listening; one
    /// given on the command line can't be changed.
    #[test]
    fn the_password_is_changed_from_the_pages() {
        let a = Access::new(Some("old".into()), false);
        let peer = REMOTE.parse().unwrap();
        let id = a.login("old").unwrap();
        let with = hm(&[("cookie", &format!("{COOKIE}={id}"))]);
        assert_eq!(a.level(peer, &with), Level::Full);
        a.set_token(Some("new one".into())).unwrap();
        assert_eq!(a.level(peer, &with), Level::None, "signed out");
        assert!(a.login("old").is_none() && a.login("new one").is_some());
        a.set_token(Some("  ".into())).unwrap();
        assert!(!a.has_token());
        assert_eq!(a.level(peer, &hm(&[])), Level::Listen);
        let f = Access::new(Some("cli".into()), true);
        assert!(f.set_token(None).is_err() && f.has_token());
    }

    /// The tunnel's visitors connect from this computer, and may say they asked for localhost: they're never the
    /// operator, and get nothing without the password, even where others may listen.
    #[test]
    fn through_the_tunnel_only_with_the_password() {
        let peer = LOCAL.parse().unwrap();
        for host in ["a-b.trycloudflare.com", "localhost:8073", "127.0.0.1"] {
            let open = Access::new(None, false);
            assert_eq!(open.level(peer, &hm(&[("host", host), (TUNNEL, "1")])), Level::None, "{host}");
            let a = Access::new(Some("s3cret".into()), false);
            assert!(!is_local(peer, &hm(&[("host", host), (TUNNEL, "1")])));
            assert_eq!(a.level(peer, &hm(&[("host", host), (TUNNEL, "1")])), Level::None, "{host}");
            let id = a.login("s3cret").unwrap();
            assert_eq!(a.level(peer, &hm(&[("host", host), (TUNNEL, "1"), ("cookie", &format!("{SECURE_COOKIE}={id}"))])), Level::Full);
        }
    }

    #[test]
    fn wrong_passwords_are_slowed_by_address() {
        let t = Tries::default();
        let (a, b) = (Tries::who(&hm(&[("cf-connecting-ip", "203.0.113.9")])), Tries::who(&hm(&[("cf-connecting-ip", "2001:db8:1:2:3:4:5:6")])));
        assert_eq!(b, Tries::who(&hm(&[("cf-connecting-ip", "2001:db8:1:2::9")])));
        let now = Instant::now();
        for _ in 0..TRIES {
            assert!(t.may(a, now));
            t.tried(a, false, now);
        }
        assert!(!t.may(a, now) && t.may(b, now));
        assert!(t.may(a, now + TRIES_WAIT));
        t.tried(a, false, now + TRIES_WAIT);
        assert!(!t.may(a, now + TRIES_WAIT + Duration::from_secs(1)), "one wrong one more: waits again");
        t.tried(a, true, now + TRIES_WAIT * 2);
        assert!(t.may(a, now + TRIES_WAIT * 2));
    }

    #[test]
    fn a_foreign_page_is_refused_even_on_localhost() {
        let a = Access::new(None, false);
        let peer = LOCAL.parse().unwrap();
        assert_eq!(a.level(peer, &hm(&[("host", "127.0.0.1:8073"), ("origin", "http://127.0.0.1:8073")])), Level::Full);
        assert_eq!(a.level(peer, &hm(&[("host", "127.0.0.1:8073"), ("origin", "https://evil.example")])), Level::None);
        assert_eq!(a.level(peer, &hm(&[("host", "127.0.0.1:8073"), ("origin", "http://127.0.0.1:9999")])), Level::None);
        assert_eq!(a.level(peer, &hm(&[("origin", "http://127.0.0.1:8073")])), Level::None);
    }

    #[test]
    fn constant_time_equality() {
        assert!(eq_ct(b"abc", b"abc"));
        assert!(!eq_ct(b"abc", b"abd"));
        assert!(!eq_ct(b"abc", b"abcd"));
        assert!(!eq_ct(b"", b"a"));
        assert!(!eq_ct(b"a", b""));
        assert!(eq_ct(b"", b""));
    }
}
