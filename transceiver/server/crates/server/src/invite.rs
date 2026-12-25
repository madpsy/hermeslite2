//! One-time links: another device signed in without typing the password, by a link or its QR code. The code in it is
//! made here for this computer's pages and those signed in with the password (`Access::trusted`), works once and not for long, and only its hash is kept (`access.rs`); it goes
//! after the address's `#`, which browsers send to nobody, and the page it opens hands it over (`POST /api/login`).
//!
//! `POST /api/invite {replaces?, password?}`: a new one (`replaces`: another given up for it; `password`: the first
//! password, set from this computer, when there's none). `GET /api/invite/{id}`: whether it's been used, and by whom.
//! `DELETE /api/invite/{id}`: given up; used already, the device it signed in is signed out.

use crate::App;
use crate::access::{self, InviteState};
use axum::Json;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, OnceLock};

/// Where the server listens: http, and https if it does.
static AT: OnceLock<(SocketAddr, Option<SocketAddr>)> = OnceLock::new();

pub fn listens(http: SocketAddr, https: Option<SocketAddr>) {
    let _ = AT.set((http, https));
}

/// The page's address for another device on this network: over https if it's served to others, else http; None: to
/// neither. `asked`: the address of this computer's that the page asking was reached by; `lan`: the one it reaches
/// others from.
fn home(http: SocketAddr, https: Option<SocketAddr>, asked: Option<Ipv4Addr>, lan: Option<IpAddr>) -> Option<String> {
    let (scheme, a, usual) = match https.filter(|a| !a.ip().is_loopback()) {
        Some(a) => ("https", a, 443),
        None if !http.ip().is_loopback() => ("http", http, 80),
        None => return None,
    };
    let ip = if a.ip().is_unspecified() { asked.map(IpAddr::V4).or(lan)? } else { a.ip() };
    let port = if a.port() == usual { String::new() } else { format!(":{}", a.port()) };
    Some(match ip {
        IpAddr::V4(ip) => format!("{scheme}://{ip}{port}"),
        IpAddr::V6(ip) => format!("{scheme}://[{ip}]{port}"),
    })
}

/// This computer's address on its network: the one it would reach others from (nothing is sent).
fn lan() -> Option<IpAddr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|a| !a.is_unspecified() && !a.is_loopback())
}

/// The address in a request's Host, where it's one of a private network's (not a name, nor this computer's own).
fn asked(h: &HeaderMap) -> Option<Ipv4Addr> {
    if access::proxied(h) {
        return None;
    }
    let host = h.get(header::HOST)?.to_str().ok()?;
    let ip: Ipv4Addr = host.split(':').next()?.parse().ok()?;
    (ip.is_private() || ip.is_link_local()).then_some(ip)
}

/// The addresses a link may be to.
fn pages(app: &App, h: &HeaderMap) -> serde_json::Value {
    let home = AT.get().and_then(|(http, https)| home(*http, *https, asked(h), lan()));
    let tunnel = access::through_tunnel(h);
    json!({
        "home": home,
        "internet": app.tunnel.status().url,
        // (the page asking came by the internet link; or by another proxy, whose address only the page knows)
        "via": tunnel,
        "proxied": access::proxied(h) && !tunnel,
    })
}

fn no(code: StatusCode, e: &str) -> Response {
    (code, Json(json!({ "error": e }))).into_response()
}

fn answer(v: serde_json::Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response()
}

#[derive(serde::Deserialize, Default)]
pub struct Make {
    replaces: Option<String>,
    password: Option<String>,
}

pub async fn make(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Json(m): Json<Make>,
) -> Response {
    if !app.access.trusted(peer, &h) {
        return no(StatusCode::FORBIDDEN, crate::visitors::UNTRUSTED);
    }
    if !app.access.has_token() {
        let Some(pw) = m.password.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
            let e = json!({ "error": "set a password first: without one nobody signs in", "needs": "password" });
            return (StatusCode::CONFLICT, Json(e)).into_response();
        };
        if let Err((code, e)) = crate::first_password(&app, peer, &h, pw) {
            return no(code, &e);
        }
    }
    // (one that has been used stays signed in: only a link not used yet is given up)
    if let Some(old) = m.replaces.filter(|id| matches!(app.access.invite(id), Some(InviteState::Waiting { .. }))) {
        app.access.end_invite(&old);
    }
    let Some(i) = app.access.make_invite() else {
        return no(StatusCode::INTERNAL_SERVER_ERROR, "the link couldn't be made");
    };
    tracing::info!("access: a one-time link made, from {}", crate::visitors::client_ip(peer, &h));
    answer(json!({ "id": i.id, "code": i.code, "left_s": i.life.as_secs(), "pages": pages(&app, &h) }))
}

pub async fn get(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !app.access.trusted(peer, &h) {
        return no(StatusCode::FORBIDDEN, crate::visitors::UNTRUSTED);
    }
    answer(match app.access.invite(&id) {
        Some(InviteState::Waiting { left }) => {
            json!({ "state": "waiting", "left_s": left.as_secs(), "pages": pages(&app, &h) })
        }
        Some(InviteState::Used { who }) => json!({
            "state": "used",
            "who": { "ip": who.ip.to_string(), "agent": who.agent, "country": who.country, "tunnel": who.tunnel },
        }),
        None => json!({ "state": "gone" }),
    })
}

pub async fn end(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !app.access.trusted(peer, &h) {
        return no(StatusCode::FORBIDDEN, crate::visitors::UNTRUSTED);
    }
    if let Some(key) = app.access.end_invite(&id) {
        let n = app.visitors.end(&key);
        tracing::info!("access: a device signed in by a one-time link signed out ({n} connection(s) closed)");
    }
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_for_another_device() {
        let a = |s: &str| s.parse::<SocketAddr>().unwrap();
        let lan = Some("192.168.1.5".parse().unwrap());
        let (here, all) = (a("127.0.0.1:8073"), a("0.0.0.0:8073"));
        assert_eq!(home(here, Some(a("0.0.0.0:8443")), None, lan).unwrap(), "https://192.168.1.5:8443");
        assert_eq!(home(all, Some(a("0.0.0.0:443")), None, lan).unwrap(), "https://192.168.1.5");
        assert_eq!(home(here, Some(a("[::]:8443")), None, lan).unwrap(), "https://192.168.1.5:8443");
        // the address the page asking got here by, before the one guessed; the one it listens on, before both
        let by = Some(Ipv4Addr::new(10, 0, 0, 7));
        assert_eq!(home(here, Some(a("0.0.0.0:8443")), by, lan).unwrap(), "https://10.0.0.7:8443");
        assert_eq!(home(here, Some(a("192.168.9.2:8443")), by, lan).unwrap(), "https://192.168.9.2:8443");
        assert_eq!(home(here, Some(a("[fd00::2]:8443")), by, lan).unwrap(), "https://[fd00::2]:8443");
        // http only where that's all others get
        assert_eq!(home(all, None, None, lan).unwrap(), "http://192.168.1.5:8073");
        assert_eq!(home(a("0.0.0.0:80"), Some(a("127.0.0.1:8443")), None, lan).unwrap(), "http://192.168.1.5");
        assert_eq!(home(here, None, by, lan), None);
        assert_eq!(home(here, Some(a("127.0.0.1:8443")), by, lan), None);
        assert_eq!(home(here, Some(a("0.0.0.0:8443")), None, None), None);
    }

    #[test]
    fn the_address_the_page_was_reached_by() {
        let h = |kv: &[(&'static str, &str)]| {
            let mut h = HeaderMap::new();
            for (k, v) in kv {
                h.append(*k, v.parse().unwrap());
            }
            asked(&h)
        };
        assert_eq!(h(&[("host", "192.168.9.4:8443")]), Some(Ipv4Addr::new(192, 168, 9, 4)));
        assert_eq!(h(&[("host", "10.1.2.3")]), Some(Ipv4Addr::new(10, 1, 2, 3)));
        for host in ["localhost:8073", "127.0.0.1:8073", "hl2trx.local:8443", "203.0.113.9:8443", "[fd00::2]:8443"] {
            assert_eq!(h(&[("host", host)]), None, "{host}");
        }
        assert_eq!(h(&[("host", "192.168.9.4"), ("x-forwarded-for", "192.168.9.7")]), None, "a proxy's");
        assert_eq!(h(&[]), None);
    }
}
