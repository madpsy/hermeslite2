//! Whether there's a newer hl2trx, as the server knows it (its `/api/version`: it asks GitHub, this doesn't).

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// How often the server is asked (it's on this computer).
pub const EVERY: Duration = Duration::from_secs(60);
const WAIT: Duration = Duration::from_secs(3);
/// Where a release's files are: nothing else is opened, whatever answers at the server's port.
const FILES: &str = "https://github.com/madpsy/hermeslite2/releases/";

#[derive(Debug, Clone, PartialEq)]
pub struct Newer {
    pub version: String,
    /// Its file for this computer, or else its page.
    pub get: String,
}

/// The server's answer read: Ok(None) when this is the newest.
fn read(answer: &str) -> Option<Option<Newer>> {
    let (head, body) = answer.split_once("\r\n\r\n")?;
    if head.lines().next()?.split(' ').nth(1)? != "200" {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    if !v["newer"].as_bool()? {
        return Some(None);
    }
    let version = v["newest"].as_str()?;
    if version.len() > 20 || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let get = [&v["url"], &v["notes"]].into_iter().filter_map(|u| u.as_str()).find(|u| u.starts_with(FILES))?;
    Some(Some(Newer { version: version.into(), get: get.into() }))
}

/// The server at HOST:PORT asked (None: it didn't say).
pub fn ask(page: &str) -> Option<Option<Newer>> {
    let mut s = page.to_socket_addrs().ok()?.find_map(|a| TcpStream::connect_timeout(&a, WAIT).ok())?;
    s.set_read_timeout(Some(WAIT)).ok()?;
    s.set_write_timeout(Some(WAIT)).ok()?;
    // (HTTP/1.0: the answer whole, then the end)
    let q = format!("GET /api/version HTTP/1.0\r\nHost: {page}\r\nUser-Agent: hl2trx-server\r\n\r\n");
    s.write_all(q.as_bytes()).ok()?;
    let mut b = Vec::new();
    s.take(64 << 10).read_to_end(&mut b).ok()?;
    read(std::str::from_utf8(&b).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(body: &str) -> String {
        format!("HTTP/1.0 200 OK\r\ncontent-type: application/json\r\n\r\n{body}")
    }

    #[test]
    fn the_servers_answer() {
        let file = format!("{FILES}download/v0.21.0/x.dmg");
        let page = format!("{FILES}tag/v0.21.0");
        let n = |get: &str| Some(Some(Newer { version: "0.21.0".into(), get: get.into() }));
        let j = |url: &str| answer(&format!(r#"{{"newer":true,"newest":"0.21.0","url":{url},"notes":"{page}"}}"#));
        assert_eq!(read(&j(&format!("\"{file}\""))), n(&file));
        assert_eq!(read(&j("null")), n(&page));
        // (never anywhere else)
        assert_eq!(read(&j("\"https://evil.example/x.dmg\"")), n(&page));
        assert_eq!(read(&answer(r#"{"newer":true,"newest":"0.21.0","url":"file:///x","notes":null}"#)), None);
        assert_eq!(read(&answer(&format!(r#"{{"newer":true,"newest":"0.21 & x","notes":"{page}"}}"#))), None);
        assert_eq!(read(&answer(r#"{"newer":false,"newest":"0.20.0","url":null}"#)), Some(None));
        for bad in ["", "HTTP/1.0 403 Forbidden\r\n\r\n{\"newer\":false}", &answer("{}"), &answer("<html>")] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }

    #[test]
    fn asked_over_the_network() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let page = l.local_addr().unwrap().to_string();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0; 1024];
            let n = s.read(&mut b).unwrap();
            s.write_all(answer(r#"{"newer":false}"#).as_bytes()).unwrap();
            String::from_utf8_lossy(&b[..n]).into_owned()
        });
        assert_eq!(ask(&page), Some(None));
        assert!(t.join().unwrap().starts_with("GET /api/version HTTP/1.0\r\nHost: 127.0.0.1:"));
        // (nobody there any more)
        assert_eq!(ask(&page), None);
    }
}
