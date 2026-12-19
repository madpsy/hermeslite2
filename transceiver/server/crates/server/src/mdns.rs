//! `--mdns NAME` (HL2TRX_MDNS): the server answers for NAME.local itself, by multicast DNS, so that a page is had at
//! https://NAME.local:PORT/ on the network without the computer being named so, on any OS and beside the computer's
//! own responder (Avahi, Bonjour, Windows'). Each question is answered with this computer's IPv4 address on the
//! network it came from (not IPv6: browsers do badly with link-local addresses). It also says where the pages are
//! (_https._tcp and _http._tcp, "hl2trx on NAME"), for programs that look.

use mdns_sd::{DaemonEvent, IfKind, ServiceDaemon, ServiceInfo};
use std::net::SocketAddr;

/// The name as given, if it may be one: a single label of letters, digits and hyphens (lower-cased; ".local" taken
/// off), or None for "off" or "".
pub fn name(given: &str) -> Result<Option<String>, String> {
    let n = given.trim().trim_end_matches('.').to_ascii_lowercase();
    let n = n.strip_suffix(".local").unwrap_or(&n);
    if n.is_empty() || n == "off" {
        return Ok(None);
    }
    let ok = n.len() <= 63
        && !n.starts_with('-')
        && !n.ends_with('-')
        && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !ok {
        return Err(format!(
            "--mdns: \"{given}\" isn't a name (letters, digits and hyphens, at most 63; off for none)"
        ));
    }
    Ok(Some(n.to_string()))
}

/// Answer for `name`.local, the pages being at `http` and `https` (those only on loopback left out: nothing on the
/// network reaches them). None, said, when there's nothing to announce or mDNS can't be had here. Kept for as long as
/// the server runs.
pub fn start(name: &str, http: Option<SocketAddr>, https: Option<SocketAddr>) -> Option<ServiceDaemon> {
    let open: Vec<(&str, u16)> = [("_https._tcp.local.", https), ("_http._tcp.local.", http)]
        .into_iter()
        .filter_map(|(ty, a)| a.filter(|a| !a.ip().is_loopback()).map(|a| (ty, a.port())))
        .collect();
    if open.is_empty() {
        tracing::info!("mdns: {name}.local not announced: the pages are on this computer only (--listen, --https)");
        return None;
    }
    let daemon = match ServiceDaemon::new() {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("mdns: {name}.local not announced: {e}");
            return None;
        }
    };
    let _ = daemon.disable_interface(IfKind::IPv6);
    let host = format!("{name}.local.");
    let instance = format!("hl2trx on {name}");
    for (ty, port) in &open {
        let info =
            ServiceInfo::new(ty, &instance, &host, (), *port, &[("path", "/")][..]).map(ServiceInfo::enable_addr_auto);
        match info.and_then(|i| daemon.register(i)) {
            Ok(()) => {}
            Err(e) => {
                tracing::warn!("mdns: {name}.local not announced: {e}");
                let _ = daemon.shutdown();
                return None;
            }
        }
    }
    // (another computer answering for the name already: this one takes another, NAME-2.local, and says so)
    if let Ok(events) = daemon.monitor() {
        let _ = std::thread::Builder::new().name("mdns".into()).spawn(move || {
            while let Ok(e) = events.recv() {
                match e {
                    DaemonEvent::Error(e) => tracing::warn!("mdns: {e}"),
                    DaemonEvent::NameChange(c) => tracing::warn!(
                        "mdns: another computer on the network has {}: this one is {} now",
                        c.original.trim_end_matches('.'),
                        c.new_name.trim_end_matches('.')
                    ),
                    _ => {}
                }
            }
        });
    }
    let ports: Vec<String> = open
        .iter()
        .map(|(ty, p)| format!("{}://{name}.local:{p}", if ty.starts_with("_https") { "https" } else { "http" }))
        .collect();
    tracing::info!("mdns: answering for {name}.local ({})", ports.join(", "));
    Some(daemon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(name("hl2trx"), Ok(Some("hl2trx".into())));
        assert_eq!(name("Shack-2.local."), Ok(Some("shack-2".into())));
        assert_eq!(name("off"), Ok(None));
        assert_eq!(name(""), Ok(None));
        for bad in ["a.b", "-x", "x-", "a b", "é", &"x".repeat(64)] {
            assert!(name(bad).is_err(), "{bad}");
        }
    }

    /// The name answered on the network: asked by a resolver of mDNS's own (on this computer's loopback-reachable
    /// interfaces), it comes back with one of this computer's addresses.
    #[test]
    #[ignore = "needs a network interface with multicast (run by hand)"]
    fn the_name_is_answered() {
        let n = format!("hl2trx-test-{}", std::process::id());
        let d = start(&n, Some("0.0.0.0:8073".parse().unwrap()), None).expect("started");
        let r = ServiceDaemon::new().unwrap();
        let _ = r.disable_interface(IfKind::IPv6);
        let ev = r.resolve_hostname(&format!("{n}.local."), Some(5000)).unwrap();
        let mut got = None;
        while let Ok(e) = ev.recv() {
            if let mdns_sd::HostnameResolutionEvent::AddressesFound(_, a) = e {
                got = Some(a);
                break;
            }
        }
        let _ = (d.shutdown(), r.shutdown());
        assert!(got.is_some_and(|a| !a.is_empty()));
    }
}
