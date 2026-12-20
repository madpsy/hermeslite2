//! Connecting by name: kbridge listens on IPv4 only, so IPv4 addresses are tried first.

use crate::Error;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// The addresses of host:port, IPv4 first.
pub(crate) fn resolve(host: &str, port: u16) -> Result<Vec<SocketAddr>, Error> {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    let mut a: Vec<SocketAddr> =
        (h, port).to_socket_addrs().map_err(|e| Error::Unreachable(format!("{host} was not found ({e})")))?.collect();
    a.sort_by_key(|x| !x.is_ipv4());
    if a.is_empty() {
        return Err(Error::Unreachable(format!("{host} has no address")));
    }
    Ok(a)
}

/// A TCP connection to the first address of host:port that takes one.
pub(crate) fn connect_any(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, Error> {
    let mut last = String::new();
    for a in resolve(host, port)? {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last = e.to_string(),
        }
    }
    Err(Error::Unreachable(format!("could not connect to {host}:{port} ({last})")))
}
