//! Who may use the server. Localhost is open (the operator at the radio; not with `--no-local-trust`); anyone else
//! signs in with the password set in the Radios window (or `--token`), and only then may transmit. With none set, a
//! private network's clients may listen only, and the internet's get nothing.
//!
//! A browser signs in once (`POST /api/login`) and gets an HttpOnly session cookie; other clients send
//! `Authorization: Bearer <token>`. A one-time link (`invite.rs`) signs one in without the password. Sign-ins are kept in
//! the database, so that a restart signs nobody out, as a hash of the cookie and the password together: worth nothing
//! by itself, nor with another password. One given by a link may use the radios as any other, but not decide who gets in
//! (`Access::trusted`): else whoever had it could stay for good. Every WebSocket upgrade also checks that a browser's `Origin` is this server's own
//! page: WebSockets ignore CORS, so without the check any web page the operator opens could key the radio.

use crate::visitors::Visitor;
use aws_lc_rs::pbkdf2;
use axum::http::{HeaderMap, header};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use station::db::now_ms;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
#[cfg(not(test))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const COOKIE: &str = "hl2trx_session";
/// The same over https, where it's never sent in the clear (a name of its own: a browser keeps one cookie of a name for
/// both, and lets http replace none that https set).
const SECURE_COOKIE: &str = "__Host-hl2trx_session";
const SESSION_LIFE: Duration = Duration::from_secs(30 * 24 * 3600);
/// The sign-ins kept, at most: past it, the one soonest to run out goes.
const MOST: usize = 500;

/// How long a one-time link works, how long it's remembered who used it, and how many there are at most.
const INVITE_LIFE: Duration = Duration::from_secs(60 * 60);
const INVITE_KEPT: Duration = Duration::from_secs(3 * 60 * 60);
const INVITES: usize = 16;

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

/// A browser signed in: until when (ms), the addresses it has been used from, and whether by a one-time link.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct SignIn {
    until: i64,
    from: HashSet<IpAddr>,
    #[serde(default)]
    link: bool,
}

/// A one-time link: its code's hash, when it was made, and whose it became (and the sign-in it gave).
struct Invite {
    id: String,
    code: [u8; 32],
    /// By both clocks: one stops while the computer sleeps, the other may be set.
    made: Instant,
    made_ms: i64,
    used: Option<(Visitor, String)>,
}

impl Invite {
    fn left(&self) -> Option<Duration> {
        let slept = Duration::from_millis((now_ms() - self.made_ms).max(0) as u64);
        INVITE_LIFE.checked_sub(self.made.elapsed().max(slept)).filter(|l| !l.is_zero())
    }
}

/// The sign-ins as they're kept: with a mark of the password they're of (so that another given on the command line ends
/// them for good, as one set in the page does).
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    mark: String,
    list: HashMap<String, SignIn>,
}

/// A password's mark: slow to try passwords against.
fn mark(token: &str, salt: &str) -> String {
    let mut out = [0u8; 32];
    let n = std::num::NonZeroU32::new(200_000).expect("not 0");
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, n, salt.as_bytes(), token.as_bytes(), &mut out);
    format!("{salt}.{}", out.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

/// One just made. The code is known only to who asked for it.
pub struct NewInvite {
    pub id: String,
    pub code: String,
    pub life: Duration,
}

pub enum InviteState {
    Waiting { left: Duration },
    Used { who: Visitor },
}

/// Random letters and digits, as in a password made here: 5.8 bits each.
fn random_text(n: usize) -> Option<String> {
    let mut out = String::with_capacity(n);
    while out.len() < n {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).ok()?;
        // (those past the last whole round of the alphabet are left out: every character as likely)
        let whole = 256 - 256 % ALPHABET.len();
        let left = n - out.len();
        out.extend(
            b.iter()
                .filter(|x| (**x as usize) < whole)
                .map(|x| ALPHABET[*x as usize % ALPHABET.len()] as char)
                .take(left),
        );
    }
    Some(out)
}

/// What a sign-in is kept as: its cookie and the password together, hashed.
fn key(id: &str, token: &str) -> String {
    let d = Sha256::new().chain_update(id).chain_update([0]).chain_update(token).finalize();
    d.iter().map(|x| format!("{x:02x}")).collect()
}

pub struct Access {
    token: Mutex<Option<String>>,
    /// Given on the command line (or in the environment): not changed from the pages.
    fixed: bool,
    /// By `key`.
    sessions: Mutex<HashMap<String, SignIn>>,
    invites: Mutex<Vec<Invite>>,
    /// Where the sign-ins are kept, and the password's mark (made when first needed).
    db: Option<Arc<station::Db>>,
    mark: Mutex<Option<String>>,
}

impl Access {
    pub fn new(token: Option<String>, fixed: bool) -> Access {
        Access {
            token: Mutex::new(token.filter(|t| !t.trim().is_empty())),
            fixed,
            sessions: Mutex::new(HashMap::new()),
            invites: Mutex::default(),
            db: None,
            mark: Mutex::default(),
        }
    }

    /// The sign-ins kept in `db`, from now on and from before.
    pub fn kept_in(mut self, db: Arc<station::Db>) -> Access {
        let was = db.setting(station::SIGN_INS);
        let token = self.token.lock().clone();
        if let (Some(k), Some(t)) = (was.as_deref().and_then(|v| serde_json::from_str::<Kept>(v).ok()), token)
            && let Some((salt, _)) = k.mark.split_once('.')
            && eq_ct(mark(&t, salt).as_bytes(), k.mark.as_bytes())
        {
            self.sessions = Mutex::new(k.list);
            self.mark = Mutex::new(Some(k.mark));
        } else if was.is_some() {
            db.set_setting(station::SIGN_INS, None);
        }
        self.db = Some(db);
        self
    }

    fn keep(&self, s: &HashMap<String, SignIn>) {
        if let Some(db) = &self.db {
            let v = (!s.is_empty())
                .then(|| {
                    let mut m = self.mark.lock();
                    if m.is_none() {
                        *m = Some(mark(self.token.lock().as_deref()?, &random_text(22)?));
                    }
                    serde_json::to_string(&Kept { mark: m.clone()?, list: s.clone() }).ok()
                })
                .flatten();
            db.set_setting(station::SIGN_INS, v.as_deref());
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
        // (the links first, held: none is used between)
        let mut links = self.invites.lock();
        links.clear();
        *self.token.lock() = token.filter(|t| !t.trim().is_empty());
        let mut s = self.sessions.lock();
        s.clear();
        *self.mark.lock() = None;
        self.keep(&s);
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
        let keys = self.keys(h);
        let mut s = self.sessions.lock();
        let (now, had) = (now_ms(), s.len());
        s.retain(|_, i| i.until > now);
        let mut changed = s.len() != had;
        let i = keys.iter().find(|k| s.contains_key(*k)).and_then(|k| s.get_mut(k));
        let found = i.is_some();
        if let Some(i) = i.filter(|i| i.from.len() < 64) {
            changed |= i.from.insert(crate::visitors::net(Visitor::of(peer, h).ip));
        }
        if changed {
            self.keep(&s);
        }
        found
    }

    /// What the cookies of a request would be kept as.
    fn keys(&self, h: &HeaderMap) -> Vec<String> {
        let t = self.token.lock().clone();
        let of =
            |t: String| [SECURE_COOKIE, COOKIE].iter().filter_map(|c| cookie(h, c)).map(|id| key(id, &t)).collect();
        t.map(of).unwrap_or_default()
    }

    /// The sign-ins a request is of: one, or one over http and another over https (none: this computer's, or by the
    /// password itself).
    pub fn sign_ins(&self, h: &HeaderMap) -> Vec<String> {
        let keys = self.keys(h);
        let s = self.sessions.lock();
        keys.into_iter().filter(|k| s.contains_key(k)).collect()
    }

    /// May decide who gets in (one-time links, signing others out, blocking an address) and take a backup, which has the
    /// password in it: this computer, and whoever signed in with the password. Not a sign-in by a one-time link: it
    /// could make itself another, to come back by. And asked by our own page, not another site's open in the browser.
    pub fn trusted(&self, peer: SocketAddr, h: &HeaderMap) -> bool {
        same_origin(h)
            && self.level(peer, h) == Level::Full
            && (is_local(peer, h) || bearer(h).is_some() || self.sign_ins(h).iter().any(|k| !self.by_link(k)))
    }

    /// What a cookie's sign-in is kept as.
    pub fn kept_as(&self, id: &str) -> Option<String> {
        self.token.lock().as_deref().map(|t| key(id, t))
    }

    /// It was given by a one-time link.
    pub fn by_link(&self, key: &str) -> bool {
        self.sessions.lock().get(key).is_some_and(|i| i.link)
    }

    /// A sign-in ended: whoever has it signs in again, with the password or a new one-time link.
    pub fn end(&self, key: &str) {
        let mut s = self.sessions.lock();
        if s.remove(key).is_some() {
            self.keep(&s);
        }
    }

    /// Still signed in.
    pub fn holds(&self, key: &str) -> bool {
        self.sessions.lock().contains_key(key)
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
        let own = self.keys(h);
        let mut s = self.sessions.lock();
        s.retain(|k, i| !i.from.contains(&net) || own.contains(k));
        self.keep(&s);
    }

    /// A sign-in: a new session id when the token is right.
    pub fn login(&self, token: &str) -> Option<String> {
        let t = self.token.lock().clone()?;
        if !eq_ct(token.trim().as_bytes(), t.as_bytes()) {
            return None;
        }
        self.new_session(&t, false).map(|(id, _)| id)
    }

    /// A new sign-in: its cookie, and what it's kept as.
    fn new_session(&self, token: &str, link: bool) -> Option<(String, String)> {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).ok()?;
        let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let k = key(&id, token);
        let mut s = self.sessions.lock();
        if s.len() >= MOST
            && let Some(first) = s.iter().min_by_key(|(_, i)| i.until).map(|(k, _)| k.clone())
        {
            s.remove(&first);
        }
        s.insert(k.clone(), SignIn { until: now_ms() + SESSION_LIFE.as_millis() as i64, from: HashSet::new(), link });
        self.keep(&s);
        Some((id, k))
    }

    pub fn logout(&self, h: &HeaderMap) {
        let own = self.keys(h);
        let mut s = self.sessions.lock();
        let had = s.len();
        s.retain(|k, _| !own.contains(k));
        if s.len() != had {
            self.keep(&s);
        }
    }

    /// A new one-time link's code (None: no password, so nobody signs in).
    pub fn make_invite(&self) -> Option<NewInvite> {
        if !self.has_token() {
            return None;
        }
        let (id, code) = (random_text(12)?, random_text(22)?);
        let mut v = self.invites.lock();
        v.retain(|i| i.made.elapsed() < INVITE_KEPT);
        if v.len() >= INVITES {
            v.remove(0);
        }
        v.push(Invite {
            id: id.clone(),
            code: Sha256::digest(&code).into(),
            made: Instant::now(),
            made_ms: now_ms(),
            used: None,
        });
        Some(NewInvite { id, code, life: INVITE_LIFE })
    }

    /// A one-time link used: a sign-in, the first time and while it lasts. `trusted`: the browser had signed in with the
    /// password already (it's no less for it).
    pub fn redeem(&self, code: &str, who: &Visitor, trusted: bool) -> Option<String> {
        if code.len() > 64 {
            return None;
        }
        let hash: [u8; 32] = Sha256::digest(code.trim()).into();
        // (held throughout: of two at once, one gets it. The password is read under it: one changed since has taken
        // the link away, or takes the sign-in away after)
        let mut v = self.invites.lock();
        let i = v.iter_mut().find(|i| eq_ct(&i.code, &hash))?;
        if i.used.is_some() {
            return None;
        }
        i.left()?;
        let token = self.token.lock().clone()?;
        let (id, k) = self.new_session(&token, !trusted)?;
        i.used = Some((who.clone(), k));
        Some(id)
    }

    /// How a link is (None: run out, given up, or never was).
    pub fn invite(&self, id: &str) -> Option<InviteState> {
        let v = self.invites.lock();
        let i = v.iter().find(|i| i.id == id)?;
        match &i.used {
            Some((who, _)) => Some(InviteState::Used { who: who.clone() }),
            None => i.left().map(|left| InviteState::Waiting { left }),
        }
    }

    /// A link given up; or used, its sign-in ended: which that was.
    pub fn end_invite(&self, id: &str) -> Option<String> {
        let mut v = self.invites.lock();
        let at = v.iter().position(|i| i.id == id)?;
        let (_, k) = v.remove(at).used?;
        self.end(&k);
        Some(k)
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

    fn who(ip: &str) -> Visitor {
        Visitor { ip: ip.parse().unwrap(), tunnel: false, country: String::new(), agent: "a phone".into() }
    }
    fn by(id: &str) -> HeaderMap {
        hm(&[("cookie", &format!("{SECURE_COOKIE}={id}"))])
    }

    /// A one-time link signs in one device, once, for as long as it lasts; the password isn't in it.
    #[test]
    fn a_one_time_link_works_once() {
        let a = Access::new(Some("s3cret".into()), false);
        let peer = REMOTE.parse().unwrap();
        let i = a.make_invite().unwrap();
        assert_eq!((i.code.len(), i.id.len()), (22, 12));
        assert!(i.code.bytes().all(|b| ALPHABET.contains(&b)) && i.code != a.make_invite().unwrap().code);
        assert!(matches!(a.invite(&i.id), Some(InviteState::Waiting { left }) if left > Duration::from_secs(3590)));
        // neither its name, a wrong code nor nothing at all
        for bad in [i.id.as_str(), "", "s3cret", &i.code[1..]] {
            assert!(a.redeem(bad, &who("192.168.9.20"), false).is_none(), "{bad}");
        }
        let id = a.redeem(&i.code, &who("192.168.9.20"), false).unwrap();
        assert_eq!(a.level(peer, &by(&id)), Level::Full);
        assert!(a.redeem(&i.code, &who("192.168.9.21"), false).is_none(), "used");
        assert!(matches!(a.invite(&i.id), Some(InviteState::Used { who }) if who.agent == "a phone"));
        // it may use the radios, not decide who gets in; one with the password may, by a link too
        let with_pw = a.login("s3cret").unwrap();
        assert!(!a.trusted(peer, &by(&id)) && a.trusted(peer, &by(&with_pw)));
        assert!(a.trusted(LOCAL.parse().unwrap(), &hm(&[])) && !a.trusted(peer, &hm(&[])));
        assert!(a.trusted(peer, &hm(&[("authorization", "Bearer s3cret")])));
        // nor another site's page, open on the server's own computer
        let site = |o: &str| hm(&[("host", "127.0.0.1:8073"), ("origin", o)]);
        assert!(a.trusted(LOCAL.parse().unwrap(), &site("http://127.0.0.1:8073")));
        assert!(!a.trusted(LOCAL.parse().unwrap(), &site("https://evil.example")));
        let again = a.redeem(&a.make_invite().unwrap().code, &who("192.168.9.20"), true).unwrap();
        assert!(a.trusted(peer, &by(&again)));
        // the code is no password, nor the password a code
        assert!(a.login(&i.code).is_none());
        // not mine: signed out
        let k = a.sign_ins(&by(&id)).remove(0);
        assert!(a.holds(&k) && a.by_link(&k));
        let pw = a.sign_ins(&by(&a.login("s3cret").unwrap())).remove(0);
        assert!(a.holds(&pw) && !a.by_link(&pw));
        assert_eq!(a.end_invite(&i.id), Some(k.clone()));
        assert!(!a.holds(&k) && a.invite(&i.id).is_none());
        assert_eq!(a.level(peer, &by(&id)), Level::None);
    }

    #[test]
    fn a_one_time_link_runs_out_is_given_up_and_goes_with_the_password() {
        let a = Access::new(Some("s3cret".into()), false);
        let i = a.make_invite().unwrap();
        let late = |by: Duration, slept: i64| {
            let mut v = a.invites.lock();
            let i = v.last_mut().unwrap();
            i.made = Instant::now().checked_sub(by).unwrap();
            i.made_ms = now_ms() - by.as_millis() as i64 - slept;
        };
        late(Duration::from_secs(3590), 0);
        assert!(matches!(a.invite(&i.id), Some(InviteState::Waiting { left }) if left <= Duration::from_secs(10)));
        // (its hour goes by while the computer sleeps, too)
        for (by, slept) in [(INVITE_LIFE, 0), (Duration::from_secs(60), INVITE_LIFE.as_millis() as i64)] {
            late(by, slept);
            assert!(a.invite(&i.id).is_none() && a.redeem(&i.code, &who("192.168.9.20"), false).is_none(), "too late");
        }
        assert_eq!(a.end_invite(&i.id), None);
        assert!(a.redeem(&i.code, &who("192.168.9.20"), false).is_none(), "given up");
        let i = a.make_invite().unwrap();
        a.set_token(Some("another".into())).unwrap();
        assert!(a.redeem(&i.code, &who("192.168.9.20"), false).is_none(), "the password changed");
        // no more than so many: the first made goes
        let first = a.make_invite().unwrap();
        for _ in 0..INVITES {
            a.make_invite().unwrap();
        }
        assert!(a.redeem(&first.code, &who("192.168.9.20"), false).is_none());
        a.set_token(None).unwrap();
        assert!(a.make_invite().is_none(), "no password: nobody signs in");
    }

    /// Two devices at the same moment: one of them.
    #[test]
    fn a_one_time_link_isnt_shared() {
        let a = Access::new(Some("s3cret".into()), false);
        for _ in 0..50 {
            let i = a.make_invite().unwrap();
            let n: usize = std::thread::scope(|s| {
                let t: Vec<_> = (0..4)
                    .map(|_| s.spawn(|| a.redeem(&i.code, &who("192.168.9.20"), false).is_some() as usize))
                    .collect();
                t.into_iter().map(|t| t.join().unwrap()).sum()
            });
            assert_eq!(n, 1);
        }
    }

    /// Kept over a restart, unless the password is another by then; neither it nor the cookies are in what's kept.
    #[test]
    fn sign_ins_outlive_a_restart() {
        let db = Arc::new(station::Db::memory());
        let peer = REMOTE.parse().unwrap();
        let start = |pw: &str| Access::new(Some(pw.into()), false).kept_in(db.clone());
        let a = start("s3cret");
        let (id, out) = (a.login("s3cret").unwrap(), a.login("s3cret").unwrap());
        let i = a.make_invite().unwrap();
        let phone = a.redeem(&i.code, &who("192.168.9.20"), false).unwrap();
        a.logout(&by(&out));
        let text = db.setting(station::SIGN_INS).unwrap();
        for secret in ["s3cret", &id, &phone, &i.code] {
            assert!(!text.contains(secret));
        }
        let b = start("s3cret");
        assert_eq!([&id, &phone, &out].map(|id| b.level(peer, &by(id))), [Level::Full, Level::Full, Level::None]);
        assert!(b.redeem(&i.code, &who("192.168.9.20"), false).is_none(), "the links aren't kept");
        assert_eq!(start("changed").level(peer, &by(&id)), Level::None);
        // (an address it was used from is kept with it: blocked after a restart, it goes)
        b.forget("192.168.9.20".parse().unwrap(), &hm(&[]));
        assert_eq!(start("s3cret").level(peer, &by(&id)), Level::None);
        b.set_token(Some("changed".into())).unwrap();
        assert_eq!(db.setting(station::SIGN_INS), None);
        // back to an old password from the command line: those signed in by it stay out
        let c = start("changed");
        let id = c.login("changed").unwrap();
        assert_eq!(start("changed").level(peer, &by(&id)), Level::Full);
        start("other");
        assert_eq!(start("changed").level(peer, &by(&id)), Level::None);
        // one that has run out goes
        let old = SignIn { until: 5, from: HashSet::new(), link: false };
        let k = Kept { mark: mark("s3cret", "salt"), list: HashMap::from([(key("x", "s3cret"), old)]) };
        db.set_setting(station::SIGN_INS, Some(&serde_json::to_string(&k).unwrap()));
        assert_eq!(start("s3cret").level(peer, &by("x")), Level::None);
        // (what can't be read is as nothing)
        db.set_setting(station::SIGN_INS, Some("?"));
        assert!(start("s3cret").login("s3cret").is_some());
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
