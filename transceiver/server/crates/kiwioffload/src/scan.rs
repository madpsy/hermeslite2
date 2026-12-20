//! Finding boxes on the local network: kbridge's probe sent to every address of some IPv4 networks, and the
//! machine's own networks to look in.

use crate::info::{Info, probe_on};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// The most addresses one scan looks at: a /22.
pub const MAX_ADDRESSES: usize = 1024;
/// How long an address that accepted has to answer the probe.
const ANSWER: Duration = Duration::from_millis(1500);

/// An IPv4 network.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ipv4Net {
    /// The network's address (host bits zero).
    pub addr: Ipv4Addr,
    pub prefix: u8,
}

impl Ipv4Net {
    /// The network holding `addr` (host bits cleared).
    pub fn new(addr: Ipv4Addr, prefix: u8) -> Option<Ipv4Net> {
        if prefix > 32 {
            return None;
        }
        Some(Ipv4Net { addr: Ipv4Addr::from(u32::from(addr) & mask(prefix)), prefix })
    }
    /// "192.168.1.0/24" (or a bare address: /32).
    pub fn parse(s: &str) -> Option<Ipv4Net> {
        let (a, p) = s.trim().split_once('/').unwrap_or((s.trim(), "32"));
        Ipv4Net::new(a.parse().ok()?, p.parse().ok()?)
    }
    /// Its host addresses: all but the network and broadcast addresses (a /31 and a /32: all of them).
    pub fn hosts(&self) -> impl Iterator<Item = Ipv4Addr> + use<> {
        let base = u32::from(self.addr) as u64;
        let size = 1u64 << (32 - self.prefix as u32);
        let (lo, hi) = if self.prefix >= 31 { (0, size) } else { (1, size - 1) };
        (lo..hi).map(move |k| Ipv4Addr::from((base + k) as u32))
    }
    pub fn contains(&self, a: Ipv4Addr) -> bool {
        u32::from(a) & mask(self.prefix) == u32::from(self.addr)
    }
}

impl std::fmt::Display for Ipv4Net {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

fn mask(prefix: u8) -> u32 {
    if prefix == 0 { 0 } else { u32::MAX << (32 - prefix as u32) }
}

/// Probe every host address of `nets` on `port`: `concurrency` at a time, a TCP connection given `timeout` to be
/// accepted (most addresses answer nothing, so this sets the scan's time: 1024 addresses at 64 a time and 300 ms take
/// 5 s), the probe sent only to those that accept. At most [`MAX_ADDRESSES`] addresses are looked at (the first, in
/// the order given). Returns the boxes found, in address order.
pub fn scan(nets: &[Ipv4Net], port: u16, concurrency: usize, timeout: Duration) -> Vec<(Ipv4Addr, Info)> {
    let mut addrs: Vec<Ipv4Addr> = Vec::new();
    for n in nets {
        for a in n.hosts() {
            if addrs.len() >= MAX_ADDRESSES {
                break;
            }
            if !addrs.contains(&a) {
                addrs.push(a);
            }
        }
    }
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for _ in 0..concurrency.clamp(1, 256).min(addrs.len().max(1)) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&a) = addrs.get(i) else { break };
                    let Ok(s) = TcpStream::connect_timeout(&SocketAddr::from((a, port)), timeout) else { continue };
                    if let Ok(info) = probe_on(s, ANSWER) {
                        found.lock().unwrap().push((a, info));
                    }
                }
            });
        }
    });
    let mut v = found.into_inner().unwrap();
    v.sort_by_key(|(a, _)| *a);
    v
}

/// The machine's own IPv4 networks to scan: each interface's network, a /24 at most (a wider one is narrowed to the
/// /24 around the machine's address), without loopback, link-local (169.254/16) and the bridges containers and
/// virtual machines make (docker, br-, veth, virbr, vmnet, vboxnet, cni, flannel, podman, lxc and lxd interfaces,
/// and Docker's default 172.17.0.0/16).
pub fn local_subnets() -> Vec<Ipv4Net> {
    let Ok(ifs) = if_addrs::get_if_addrs() else { return Vec::new() };
    let mut out: Vec<Ipv4Net> = Vec::new();
    for i in ifs {
        let if_addrs::IfAddr::V4(v4) = &i.addr else { continue };
        if let Some(n) = own_net(&i.name, v4.ip, v4.prefixlen)
            && !out.contains(&n)
        {
            out.push(n);
        }
    }
    out
}

/// One interface's network to scan, or `None` for those that are not a LAN.
pub(crate) fn own_net(name: &str, ip: Ipv4Addr, prefix: u8) -> Option<Ipv4Net> {
    let n = name.to_ascii_lowercase();
    const VIRTUAL: [&str; 12] =
        ["docker", "br-", "veth", "virbr", "vmnet", "vboxnet", "cni", "flannel", "podman", "lxc", "lxd", "lo"];
    if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || VIRTUAL.iter().any(|v| n.starts_with(v)) {
        return None;
    }
    if Ipv4Net::new(Ipv4Addr::new(172, 17, 0, 0), 16).is_some_and(|d| d.contains(ip)) {
        return None;
    }
    if prefix >= 32 {
        return None; // (a point-to-point address: nothing else there)
    }
    Ipv4Net::new(ip, prefix.max(24))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks() {
        let n = Ipv4Net::parse("192.168.1.77/24").unwrap();
        assert_eq!(n.to_string(), "192.168.1.0/24");
        let h: Vec<_> = n.hosts().collect();
        assert_eq!((h.len(), h[0], h[253]), (254, Ipv4Addr::new(192, 168, 1, 1), Ipv4Addr::new(192, 168, 1, 254)));
        assert_eq!(Ipv4Net::parse("10.0.0.5/32").unwrap().hosts().collect::<Vec<_>>(), [Ipv4Addr::new(10, 0, 0, 5)]);
        assert_eq!(Ipv4Net::parse("10.0.0.4/31").unwrap().hosts().count(), 2);
        assert_eq!(Ipv4Net::parse("10.0.0.0/30").unwrap().hosts().count(), 2);
        assert_eq!(Ipv4Net::parse("10.0.0.0/22").unwrap().hosts().count(), 1022);
        assert!(Ipv4Net::parse("10.0.0.0/33").is_none());
        assert!(Ipv4Net::parse("10.0.0/24").is_none());
        assert!(n.contains(Ipv4Addr::new(192, 168, 1, 200)) && !n.contains(Ipv4Addr::new(192, 168, 10, 1)));
    }

    #[test]
    fn own_networks() {
        assert_eq!(own_net("en0", Ipv4Addr::new(192, 168, 1, 20), 24), Ipv4Net::parse("192.168.1.0/24"));
        // a /16 narrowed to the /24 around the machine
        assert_eq!(own_net("eth0", Ipv4Addr::new(10, 1, 2, 3), 16), Ipv4Net::parse("10.1.2.0/24"));
        assert_eq!(own_net("eth0", Ipv4Addr::new(10, 1, 2, 3), 28), Ipv4Net::parse("10.1.2.0/28"));
        assert_eq!(own_net("lo0", Ipv4Addr::LOCALHOST, 8), None);
        assert_eq!(own_net("en5", Ipv4Addr::new(169, 254, 3, 4), 16), None);
        assert_eq!(own_net("docker0", Ipv4Addr::new(172, 18, 0, 1), 16), None);
        assert_eq!(own_net("br-1234abcd", Ipv4Addr::new(172, 19, 0, 1), 16), None);
        assert_eq!(own_net("eth1", Ipv4Addr::new(172, 17, 0, 1), 16), None);
        assert_eq!(own_net("utun3", Ipv4Addr::new(10, 8, 0, 2), 32), None);
    }

    /// A scan of 127.0.0.0/30-ish: a stand-in kbridge on one port answers; the rest refuse.
    #[test]
    fn finds_a_kbridge() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().take(1) {
                let mut s = s.unwrap();
                let mut b = [0u8; 17];
                s.read_exact(&mut b).unwrap();
                assert_eq!(&b, b"KIWI-OFFLOAD-INF\n");
                s.write_all(b"{\"kiwi_offload\":1,\"kbridge\":\"test\"}\n").unwrap();
            }
        });
        let nets = [Ipv4Net::parse("127.0.0.1/32").unwrap(), Ipv4Net::parse("127.0.0.2/32").unwrap()];
        let found = scan(&nets, port, 64, Duration::from_millis(300));
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0, found[0].1.kbridge.as_str()), (Ipv4Addr::new(127, 0, 0, 1), "test"));
    }
}
