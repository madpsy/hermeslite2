//! The server on the network, by multicast DNS, on any OS and beside the computer's own responder (Avahi, Bonjour,
//! Windows'):
//!
//! - It says it's here, for programs that look (the desktop app lists every server it finds): a service of our own
//!   type, `_hl2trx._tcp`, "hl2trx on COMPUTER", under a host name of its own (`hl2trx-<id>.local`, so any number of
//!   servers go by without a clash), with what's needed to know it again (TXT, below). Always, when its pages are had
//!   from other computers, unless `--no-announce`.
//! - `--mdns NAME` (HL2TRX_MDNS): it answers for NAME.local too, so that a page is had at https://NAME.local:PORT/
//!   without the computer being named so, and says where the pages are (_https._tcp and _http._tcp).
//!
//! Each question is answered with this computer's IPv4 address on the network it came from (not IPv6: browsers do
//! badly with link-local addresses).
//!
//! The TXT of `_hl2trx._tcp`: `scheme` (https or http: what the port speaks), `version`, and `id`, which stays the
//! server's own whatever its address and name become: the first 16 bytes of its certificate authority's SHA-256
//! fingerprint, in hex (with no https: none). It's a hint, as anything on the network can say anything: a program
//! checks the certificate itself.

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

/// Our own service type.
pub const SERVICE: &str = "_hl2trx._tcp.local.";

/// How the server is known on the network: `id` from its certificate authority's fingerprint ("8B:D2:..."), if it has
/// one.
pub fn id(fingerprint: Option<&str>) -> Option<String> {
    let hex: String = fingerprint?.chars().filter(char::is_ascii_hexdigit).collect();
    (hex.len() == 64).then(|| hex[..32].to_ascii_lowercase())
}

/// The service that says a server is here: `computer`'s name, its pages at `http` and `https` (https when it can be
/// had from other computers, else http; None when neither can), its authority's `fingerprint`.
fn announcement(
    computer: Option<&str>,
    http: Option<SocketAddr>,
    https: Option<SocketAddr>,
    fingerprint: Option<&str>,
) -> Option<ServiceInfo> {
    let open = |a: Option<SocketAddr>| a.filter(|a| !a.ip().is_loopback()).map(|a| a.port());
    let (scheme, port) = open(https).map(|p| ("https", p)).or_else(|| open(http).map(|p| ("http", p)))?;
    let id = id(fingerprint.filter(|_| scheme == "https"));
    // (the computer's own name, without a domain: "mac.local", "pi.shack.lan"; a label is at most 63 bytes)
    let short = computer.and_then(|c| c.trim().split('.').next()).filter(|c| !c.is_empty());
    let mut computer = short.unwrap_or("this network").to_string();
    while computer.len() > 48 {
        computer.pop();
    }
    let host = format!(
        "hl2trx-{}.local.",
        id.as_deref().map_or_else(|| format!("{port}-{}", std::process::id()), |i| i[..12].into())
    );
    let mut txt = vec![("scheme", scheme.to_string()), ("version", env!("CARGO_PKG_VERSION").to_string())];
    if let Some(i) = id {
        txt.push(("id", i));
    }
    ServiceInfo::new(SERVICE, &format!("hl2trx on {computer}"), &host, (), port, &txt[..])
        .map(ServiceInfo::enable_addr_auto)
        .ok()
}

/// Say the server is here (above), for as long as what's returned is kept.
pub fn announce(
    computer: Option<&str>,
    http: Option<SocketAddr>,
    https: Option<SocketAddr>,
    fingerprint: Option<&str>,
) -> Option<ServiceDaemon> {
    let info = announcement(computer, http, https, fingerprint)?;
    let what = info.get_fullname().trim_end_matches(&format!(".{SERVICE}")).to_string();
    let daemon = ServiceDaemon::new().and_then(|d| {
        d.disable_interface(IfKind::IPv6)?;
        d.register(info)?;
        Ok(d)
    });
    match daemon {
        Ok(d) => {
            tracing::info!("mdns: found on the network as \"{what}\"");
            Some(d)
        }
        Err(e) => {
            tracing::warn!("mdns: not announced on the network: {e}");
            None
        }
    }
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

    const FP: &str = "8B:D2:F9:4B:B1:0C:D5:2E:1C:42:1B:46:CB:68:92:47:4C:1D:04:08:CA:DB:45:47:D9:24:A8:BF:59:05:D3:90";

    #[test]
    fn the_id_is_from_the_authority() {
        assert_eq!(id(Some(FP)).as_deref(), Some("8bd2f94bb10cd52e1c421b46cb689247"));
        assert_eq!(id(Some("8B:D2")), None);
        assert_eq!(id(None), None);
    }

    #[test]
    fn a_server_others_can_reach_is_announced() {
        let a = |s: &str| Some(s.parse::<SocketAddr>().unwrap());
        let i = announcement(Some("rpi4"), a("0.0.0.0:80"), a("0.0.0.0:443"), Some(FP)).unwrap();
        assert_eq!(i.get_fullname(), "hl2trx on rpi4._hl2trx._tcp.local.");
        assert_eq!((i.get_hostname(), i.get_port()), ("hl2trx-8bd2f94bb10c.local.", 443));
        assert_eq!(i.get_property_val_str("scheme"), Some("https"));
        assert_eq!(i.get_property_val_str("id"), Some("8bd2f94bb10cd52e1c421b46cb689247"));
        assert_eq!(i.get_property_val_str("version"), Some(env!("CARGO_PKG_VERSION")));
        // (https kept to this computer: http, which has no authority to be known by)
        let i = announcement(None, a("0.0.0.0:8073"), a("127.0.0.1:8443"), Some(FP)).unwrap();
        assert_eq!((i.get_fullname(), i.get_port()), ("hl2trx on this network._hl2trx._tcp.local.", 8073));
        assert_eq!((i.get_property_val_str("scheme"), i.get_property_val_str("id")), (Some("http"), None));
        let i = announcement(Some("Shack-Mac.local"), a("0.0.0.0:80"), None, None).unwrap();
        assert_eq!(i.get_fullname(), "hl2trx on Shack-Mac._hl2trx._tcp.local.");
        // (nothing others can reach)
        assert!(announcement(Some("mac"), a("127.0.0.1:8073"), None, None).is_none());
        // (a long name cut where a character ends)
        let i = announcement(Some(&"é".repeat(60)), a("0.0.0.0:80"), None, None).unwrap();
        assert!(i.get_fullname().starts_with(&format!("hl2trx on {}.", "é".repeat(24))));
    }

    /// Two servers on one network, each found by who looks for the type.
    #[test]
    #[ignore = "needs a network interface with multicast (run by hand)"]
    fn every_server_is_found() {
        let fp = |c: char| FP.replace('8', &c.to_string());
        let a = |s: &str| Some(s.parse::<SocketAddr>().unwrap());
        let one = announce(Some("test-one"), None, a("0.0.0.0:8443"), Some(&fp('1'))).expect("announced");
        let two = announce(Some("test-two"), None, a("0.0.0.0:8444"), Some(&fp('2'))).expect("announced");
        let r = ServiceDaemon::new().unwrap();
        let ev = r.browse(SERVICE).unwrap();
        let mut got = std::collections::BTreeMap::new();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while got.len() < 2 && std::time::Instant::now() < until {
            if let Ok(mdns_sd::ServiceEvent::ServiceResolved(i)) =
                ev.recv_timeout(std::time::Duration::from_millis(500))
                && i.get_fullname().contains("test-")
            {
                got.insert(i.get_fullname().to_string(), i.get_port());
            }
        }
        let _ = (one.shutdown(), two.shutdown(), r.shutdown());
        assert_eq!(got.into_values().collect::<Vec<_>>(), [8443, 8444]);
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
