//! Plain http sent on to https, for another computer's browser: a page over http gets no audio from it (no
//! AudioWorklet, no WebCodecs: secure pages only), so no receive audio, no Monitor, and none of our own transmission
//! on the FT waterfalls. On the http listener only, and only while https is served where others can reach it. Not
//! for this computer's own pages (localhost is a secure page), anything but GET and HEAD, a websocket, the API
//! (scripts), nor /ca.crt (fetched before the certificate is trusted). A 307: a browser keeps no permanent redirect,
//! so http works again at once with https switched off.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// Where `uri`, asked for over http by `peer`, goes over https on `port`; None: served over http as it is.
pub fn target(peer: SocketAddr, method: &Method, h: &HeaderMap, uri: &Uri, port: u16) -> Option<String> {
    if peer.ip().is_loopback() || (method != Method::GET && method != Method::HEAD) {
        return None;
    }
    if h.contains_key(header::UPGRADE) {
        return None;
    }
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") || path == "/ca.crt" {
        return None;
    }
    let host = h.get(header::HOST)?.to_str().ok()?.trim();
    // (the name without its port: "[fe80::1]:80" → "[fe80::1]", "pi.local:80" → "pi.local")
    let name = if host.starts_with('[') {
        host.split_inclusive(']').next()?
    } else {
        host.split(':').next()?
    };
    if name.is_empty() || name.contains(['/', '\\', '@', ' ']) {
        return None;
    }
    let pq = uri.path_and_query().map_or("/", |p| p.as_str());
    Some(if port == 443 {
        format!("https://{name}{pq}")
    } else {
        format!("https://{name}:{port}{pq}")
    })
}

/// The layer: sends on what `target` says goes.
pub async fn layer(port: u16, ConnectInfo(peer): ConnectInfo<SocketAddr>, r: Request, next: Next) -> Response {
    match target(peer, r.method(), r.headers(), r.uri(), port) {
        Some(to) => (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, to)]).into_response(),
        None => next.run(r).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(
        peer: &str,
        method: Method,
        host: Option<&str>,
        uri: &str,
        extra: &[(header::HeaderName, &str)],
    ) -> Option<String> {
        let mut h = HeaderMap::new();
        if let Some(x) = host {
            h.insert(header::HOST, x.parse().unwrap());
        }
        for (k, v) in extra {
            h.insert(k.clone(), v.parse().unwrap());
        }
        target(peer.parse().unwrap(), &method, &h, &uri.parse().unwrap(), 443)
    }

    #[test]
    fn another_computers_page_goes_to_https_with_its_path() {
        let lan = "192.168.9.55:50000";
        assert_eq!(
            ask(lan, Method::GET, Some("hl2trx.local"), "/?s=abc", &[]).as_deref(),
            Some("https://hl2trx.local/?s=abc")
        );
        assert_eq!(
            ask(lan, Method::GET, Some("192.168.9.110:80"), "/assets/x.js", &[]).as_deref(),
            Some("https://192.168.9.110/assets/x.js")
        );
        assert_eq!(
            ask(lan, Method::HEAD, Some("[fe80::1]:80"), "/", &[]).as_deref(),
            Some("https://[fe80::1]/")
        );
        let mut h = HeaderMap::new();
        h.insert(header::HOST, "pi.local:8073".parse().unwrap());
        assert_eq!(
            target(lan.parse().unwrap(), &Method::GET, &h, &"/".parse().unwrap(), 8443).as_deref(),
            Some("https://pi.local:8443/")
        );
    }

    #[test]
    fn this_computer_the_api_a_websocket_a_post_and_the_ca_stay() {
        let lan = "192.168.9.55:50000";
        assert_eq!(
            ask("127.0.0.1:50000", Method::GET, Some("localhost:8073"), "/", &[]),
            None
        );
        assert_eq!(ask("[::1]:50000", Method::GET, Some("localhost:8073"), "/", &[]), None);
        assert_eq!(ask(lan, Method::POST, Some("hl2trx.local"), "/", &[]), None);
        assert_eq!(ask(lan, Method::GET, Some("hl2trx.local"), "/api/info", &[]), None);
        assert_eq!(ask(lan, Method::GET, Some("hl2trx.local"), "/ca.crt", &[]), None);
        assert_eq!(
            ask(
                lan,
                Method::GET,
                Some("hl2trx.local"),
                "/ws/rx",
                &[(header::UPGRADE, "websocket")]
            ),
            None
        );
        // (no name to send it to, or one that isn't a name)
        assert_eq!(ask(lan, Method::GET, None, "/", &[]), None);
        assert_eq!(ask(lan, Method::GET, Some("evil.com@x"), "/", &[]), None);
    }
}
