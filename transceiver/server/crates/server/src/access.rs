//! Who may use the server. Localhost is open (the operator at the radio; not with `--no-local-trust`); anyone else
//! signs in with the password set in the Radios window (or `--token`), and only then may transmit. With none set, a
//! private network's clients may listen only, and the internet's get nothing.
//!
//! A browser signs in once (`POST /api/login`) and gets an HttpOnly session cookie; other clients send
//! `Authorization: Bearer <token>`. Every WebSocket upgrade also checks that a browser's `Origin` is this server's own
//! page: WebSockets ignore CORS, so without the check any web page the operator opens could key the radio.

use axum::http::{HeaderMap, header};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
#[cfg(not(test))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const COOKIE: &str = "hl2trx_session";
/// The same over https, where it's never sent in the clear (a name of its own: a browser keeps one cookie of a name for
/// both, and lets http replace none that https set).
const SECURE_COOKIE: &str = "__Host-hl2trx_session";
const SESSION_LIFE: Duration = Duration::from_secs(30 * 24 * 3600);

/// On every request that came through the Cloudflare tunnel (`tunnel::mark`: put there by the server, on a port only the
/// tunnel uses, and taken off any that brings its own elsewhere: `visitors::guard`).
pub const TUNNEL: &str = "x-hl2trx-tunnel";

pub fn through_tunnel(h: &HeaderMap) -> bool {
    h.contains_key(TUNNEL)
}

/// The shortest password taken.
pub const MIN_PASSWORD: usize = 12;
/// The longest.
pub const MAX_PASSWORD: usize = 128;

/// The rule, as said to the operator (the page says it the same way).
pub const RULE: &str = "12 or more characters, with three of: lower case, upper case, digits, symbols";

/// Letters and digits that can't be taken for one another (no 0/O, 1/l/I): the page's generator's too.
pub const ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// A new password as the page makes one, like `k7Rm2-Qx9Lp-W4tZc-8NbHd`: four groups of five from [`ALPHABET`]
/// (about 116 bits), always with lower case, upper case and digits, so it meets [`password_problem`]'s rule.
pub fn generate_password() -> String {
    let below = |n: usize| -> usize {
        let limit = 256 - (256 % n);
        loop {
            let mut b = [0u8; 1];
            getrandom::fill(&mut b).expect("the system's random numbers");
            if (b[0] as usize) < limit {
                return b[0] as usize % n;
            }
        }
    };
    loop {
        let pw = (0..4)
            .map(|_| (0..5).map(|_| ALPHABET[below(ALPHABET.len())] as char).collect::<String>())
            .collect::<Vec<_>>()
            .join("-");
        if pw.chars().any(|c| c.is_ascii_lowercase())
            && pw.chars().any(|c| c.is_ascii_uppercase())
            && pw.chars().any(|c| c.is_ascii_digit())
            && password_problem(&pw).is_none()
        {
            return pw;
        }
    }
}

/// What's wrong with a password set from the pages, if anything: at least [`MIN_PASSWORD`] characters (as given:
/// the server trims it first), at most [`MAX_PASSWORD`], with three of the four kinds: lower case, upper case,
/// digits, anything else (a symbol, a space, a letter outside A to Z). The page's rule is this one, word for word
/// (web/src/engine/password.ts), and its generator's passwords pass it.
pub fn password_problem(pw: &str) -> Option<String> {
    let n = pw.chars().count();
    if n < MIN_PASSWORD {
        return Some(format!("at least {MIN_PASSWORD} characters ({n} now)"));
    }
    if n > MAX_PASSWORD {
        return Some(format!("at most {MAX_PASSWORD} characters"));
    }
    let kinds = [
        pw.chars().any(|c| c.is_ascii_lowercase()),
        pw.chars().any(|c| c.is_ascii_uppercase()),
        pw.chars().any(|c| c.is_ascii_digit()),
        pw.chars().any(|c| !c.is_ascii_alphanumeric()),
    ];
    let have = kinds.iter().filter(|k| **k).count();
    if have < 3 {
        return Some(format!("three of: lower case, upper case, digits, symbols ({have} of them now)"));
    }
    None
}

/// Whether this computer's own requests are the operator's (`--no-local-trust`: not; everyone signs in). (Per thread
/// under test, so that tests of both run side by side.)
#[cfg(not(test))]
static LOCAL_TRUST: AtomicBool = AtomicBool::new(true);
#[cfg(test)]
thread_local! { static LOCAL_TRUST: std::cell::Cell<bool> = const { std::cell::Cell::new(true) }; }

pub fn set_local_trust(on: bool) {
    #[cfg(not(test))]
    LOCAL_TRUST.store(on, Ordering::Relaxed);
    #[cfg(test)]
    LOCAL_TRUST.with(|c| c.set(on));
}

pub fn local_trust() -> bool {
    #[cfg(not(test))]
    return LOCAL_TRUST.load(Ordering::Relaxed);
    #[cfg(test)]
    LOCAL_TRUST.with(|c| c.get())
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

/// A browser signed in: until when, and the addresses it has been used from.
struct SignIn {
    until: Instant,
    from: HashSet<IpAddr>,
}

pub struct Access {
    token: Mutex<Option<String>>,
    /// Given on the command line (or in the environment): not changed from the pages.
    fixed: bool,
    sessions: Mutex<HashMap<String, SignIn>>,
}

impl Access {
    pub fn new(token: Option<String>, fixed: bool) -> Access {
        Access {
            token: Mutex::new(token.filter(|t| !t.trim().is_empty())),
            fixed,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn has_token(&self) -> bool {
        self.token.lock().is_some()
    }

    pub fn fixed(&self) -> bool {
        self.fixed
    }

    /// The password set is weaker than [`password_problem`] asks (one from before the rule, or given on the command
    /// line): it still works.
    pub fn weak(&self) -> bool {
        self.token.lock().as_deref().is_some_and(|t| password_problem(t).is_some())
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
        if is_local(peer, h) || self.signed_in(peer, h) {
            return Level::Full;
        }
        // (without a password a private network's clients may listen; the internet's, by the tunnel or not, get nothing)
        if self.has_token() || closed(peer, h) { Level::None } else { Level::Listen }
    }

    fn signed_in(&self, peer: SocketAddr, h: &HeaderMap) -> bool {
        if !self.has_token() {
            return false;
        }
        if bearer(h).is_some() {
            return self.bearer_right(h);
        }
        let mut s = self.sessions.lock();
        let now = Instant::now();
        s.retain(|_, i| i.until > now);
        let Some(id) = [SECURE_COOKIE, COOKIE].into_iter().filter_map(|c| cookie(h, c)).find(|id| s.contains_key(*id))
        else {
            return false;
        };
        if let Some(i) = s.get_mut(id).filter(|i| i.from.len() < 64) {
            i.from.insert(crate::visitors::net(crate::visitors::Visitor::of(peer, h).ip));
        }
        true
    }

    /// The password sent with the request is right.
    pub fn bearer_right(&self, h: &HeaderMap) -> bool {
        match (bearer(h), self.token.lock().as_deref()) {
            (Some(b), Some(t)) => eq_ct(b.as_bytes(), t.as_bytes()),
            _ => false,
        }
    }

    /// Every sign-in used from this address (`visitors::net`) ends, but the one `h` is of.
    pub fn forget(&self, net: IpAddr, h: &HeaderMap) {
        let own = [SECURE_COOKIE, COOKIE].map(|c| cookie(h, c));
        self.sessions.lock().retain(|id, i| !i.from.contains(&net) || own.contains(&Some(id.as_str())));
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
        self.sessions.lock().insert(id.clone(), SignIn { until: Instant::now() + SESSION_LIFE, from: HashSet::new() });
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

/// No password set, would this client be shut out: one from the internet (by the tunnel, or an address outside the
/// private networks, as a proxy here gives it), as opposed to a private network's, which may listen. With
/// `--no-local-trust` this computer's own address is the internet's too: a proxy here that doesn't say whom it
/// forwards looks like it.
pub fn closed(peer: SocketAddr, h: &HeaderMap) -> bool {
    let ip = crate::visitors::client_ip(peer, h);
    through_tunnel(h) || !crate::visitors::private(ip) || (!local_trust() && ip.is_loopback())
}

/// The operator's own machine (unless `--no-local-trust`): a loopback peer that no proxy forwarded (a proxy on this host would make every remote
/// client look local), asking for a loopback name (a page whose own name was pointed at 127.0.0.1 afterwards, DNS
/// rebinding, passes the origin check but names itself, not localhost).
pub fn is_local(peer: SocketAddr, h: &HeaderMap) -> bool {
    local_trust()
        && loopback_peer(peer, h)
        && h.get(header::HOST).and_then(|v| v.to_str().ok()).is_none_or(loopback_host)
}

/// `localhost` (or a name under it), 127.x.x.x or [::1], with or without a port.
fn loopback_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(n, p)| if p.chars().all(|c| c.is_ascii_digit()) { n } else { host })
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn loopback_peer(peer: SocketAddr, h: &HeaderMap) -> bool {
    let ip = match peer.ip() {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map(std::net::IpAddr::V4).unwrap_or(std::net::IpAddr::V6(v6)),
        ip => ip,
    };
    ip.is_loopback() && !proxied(h)
}

/// A proxy (the tunnel's, or another) passed this on: the browser sees that one's certificate, not ours.
pub fn proxied(h: &HeaderMap) -> bool {
    [TUNNEL, "forwarded", "x-forwarded-for", "x-real-ip"].iter().any(|k| h.contains_key(*k))
}

/// No `Origin` (not a browser), or the page's origin is this server (its host and port).
pub fn same_origin(h: &HeaderMap) -> bool {
    let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return true };
    let Some(host) = h.get(header::HOST).and_then(|v| v.to_str().ok()) else { return false };
    let o = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")).unwrap_or("");
    o.eq_ignore_ascii_case(host)
}

/// The password a request brings (`Authorization: Bearer`).
pub fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ").map(str::trim)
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
    fn a_proxy_is_told_by_its_headers() {
        assert!(!proxied(&hm(&[("host", "hl2trx.local")])));
        for k in [TUNNEL, "forwarded", "x-forwarded-for", "x-real-ip"] {
            assert!(proxied(&hm(&[(k, "203.0.113.9")])), "{k}");
        }
    }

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
            assert_eq!(
                a.level(peer, &hm(&[("host", host), (TUNNEL, "1"), ("cookie", &format!("{SECURE_COOKIE}={id}"))])),
                Level::Full
            );
        }
    }

    /// A blocked address takes the sign-ins used from it along, but never the one who blocked it.
    #[test]
    fn a_blocked_addresss_sign_ins_end() {
        let a = Access::new(Some("s3cret".into()), false);
        let with = |id: &str, ip: &str| {
            hm(&[(TUNNEL, "1"), ("cf-connecting-ip", ip), ("cookie", &format!("{SECURE_COOKIE}={id}"))])
        };
        let peer = LOCAL.parse().unwrap();
        let (bad, own, other) = (a.login("s3cret").unwrap(), a.login("s3cret").unwrap(), a.login("s3cret").unwrap());
        for (id, ip) in [(&bad, "203.0.113.9"), (&own, "203.0.113.9"), (&own, "198.51.100.7"), (&other, "198.51.100.7")]
        {
            assert_eq!(a.level(peer, &with(id, ip)), Level::Full);
        }
        a.forget("203.0.113.9".parse().unwrap(), &with(&own, "198.51.100.7"));
        assert_eq!(a.level(peer, &with(&bad, "192.0.2.1")), Level::None);
        assert_eq!(a.level(peer, &with(&own, "198.51.100.7")), Level::Full);
        assert_eq!(a.level(peer, &with(&other, "198.51.100.7")), Level::Full);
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

    /// The rule, with the same cases as the page's (web/src/engine/password.test.ts).
    #[test]
    fn the_password_rule() {
        for ok in [
            "abcdefGHIJ12",
            "abcdefghij1!",
            "ABCDEFGHIJ1 ",
            "Pa55word-xyz",
            "k7Rm2-Qx9Lp-W4tZc-8NbHd",
            "abcDEF!@#$%^",
            "ábcdefgh1234",
        ] {
            assert_eq!(password_problem(ok), None, "{ok}");
        }
        for (bad, why) in [
            ("abcDEF123", "at least 12"),
            ("abcdefghijkl", "three of"),
            ("ABCDEFGH1234", "three of"),
            ("abcdefgh!!!!", "three of"),
            ("", "at least 12"),
        ] {
            assert!(password_problem(bad).is_some_and(|e| e.contains(why)), "{bad}");
        }
        assert!(password_problem(&format!("aA1{}", "x".repeat(126))).is_some_and(|e| e.contains("at most")));
        assert_eq!(password_problem(&format!("aA1{}", "x".repeat(125))), None);
        // (counted in characters, not bytes)
        assert!(password_problem("ééééééééAA1").is_some());
        assert!(
            Access::new(Some("short".into()), false).weak() && !Access::new(Some("abcdefGHIJ12".into()), false).weak()
        );
        assert!(!Access::new(None, false).weak());
    }

    /// No password: a private network's clients listen; the internet's (an address outside them, as the peer or as a
    /// proxy here says, the tunnel, or one a proxy doesn't say) get nothing.
    #[test]
    fn without_a_password_the_internet_gets_nothing() {
        let open = Access::new(None, false);
        for peer in ["192.168.9.20:5", "10.1.2.3:5", "172.16.0.9:5", "[fd00::1]:5", "[fe80::1]:5"] {
            assert_eq!(open.level(peer.parse().unwrap(), &hm(&[])), Level::Listen, "{peer}");
        }
        for peer in ["203.0.113.9:5", "8.8.8.8:5", "[2001:db8::1]:5", "[::ffff:203.0.113.9]:5"] {
            assert_eq!(open.level(peer.parse().unwrap(), &hm(&[])), Level::None, "{peer}");
            assert!(closed(peer.parse().unwrap(), &hm(&[])));
        }
        let lo = LOCAL.parse().unwrap();
        assert_eq!(
            open.level(lo, &hm(&[("x-forwarded-for", "203.0.113.9")])),
            Level::None,
            "a proxy here, for the internet"
        );
        assert_eq!(
            open.level(lo, &hm(&[("x-forwarded-for", "192.168.9.20")])),
            Level::Listen,
            "a proxy here, for the network"
        );
        assert_eq!(
            open.level(lo, &hm(&[("forwarded", "for=192.168.9.20")])),
            Level::None,
            "a proxy that doesn't say in a way read"
        );
        assert_eq!(
            open.level(lo, &hm(&[(TUNNEL, "1"), ("cf-connecting-ip", "192.168.9.20")])),
            Level::None,
            "the tunnel"
        );
        // (a remote peer's own headers say nothing)
        assert_eq!(
            open.level("203.0.113.9:5".parse().unwrap(), &hm(&[("x-forwarded-for", "192.168.1.2")])),
            Level::None
        );
        assert_eq!(
            open.level("192.168.9.20:5".parse().unwrap(), &hm(&[("x-forwarded-for", "203.0.113.9")])),
            Level::Listen
        );
    }

    /// `--no-local-trust`: this computer is nobody special: it signs in; without a password, it's the internet's.
    #[test]
    fn without_local_trust_this_computer_signs_in() {
        set_local_trust(false);
        let peer = LOCAL.parse().unwrap();
        let h = hm(&[("host", "127.0.0.1:8073")]);
        assert!(!is_local(peer, &h));
        let a = Access::new(Some("abcdefGHIJ12".into()), false);
        assert_eq!(a.level(peer, &h), Level::None);
        assert_eq!(
            a.level(peer, &hm(&[("host", "127.0.0.1:8073"), ("authorization", "Bearer abcdefGHIJ12")])),
            Level::Full
        );
        let open = Access::new(None, false);
        assert_eq!(open.level(peer, &h), Level::None, "a proxy here that doesn't say: not the network's");
        assert_eq!(open.level(peer, &hm(&[("x-forwarded-for", "192.168.9.20")])), Level::Listen);
        assert_eq!(open.level("192.168.9.20:5".parse().unwrap(), &hm(&[])), Level::Listen);
        set_local_trust(true);
        assert!(is_local(peer, &h));
        assert_eq!(a.level(peer, &h), Level::Full);
    }

    /// The command line's generator: the page's shape and alphabet, always meeting the rule, never the same twice.
    #[test]
    fn generated_passwords_meet_the_rule() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..3000 {
            let pw = generate_password();
            assert_eq!(password_problem(&pw), None, "{pw}");
            let groups: Vec<&str> = pw.split('-').collect();
            assert!(
                groups.len() == 4 && groups.iter().all(|g| g.len() == 5 && g.bytes().all(|c| ALPHABET.contains(&c))),
                "{pw}"
            );
            assert!(seen.insert(pw));
        }
        assert_eq!(ALPHABET.len(), 56);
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
