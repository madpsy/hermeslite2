//! What is at an address, against stand-ins on this machine: kbridge's probe and the web pages of kweb, kiwid and
//! something else.

use kiwioffload::{Identity, identify_at};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::Duration;

/// A web server answering paths from a table (anything else: 404), for as long as the test runs.
fn web(pages: &'static [(&'static str, u16, &'static str)]) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            if r.read_line(&mut line).is_err() {
                continue;
            }
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).is_err() || h == "\r\n" || h.is_empty() {
                    break;
                }
            }
            let path = line.split(' ').nth(1).unwrap_or("/");
            let (code, body) = pages.iter().find(|p| p.0 == path).map_or((404, "not found"), |p| (p.1, p.2));
            let _ = write!(
                s,
                "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

/// A kbridge that answers the probe.
fn kbridge() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut b = [0u8; 17];
            if std::io::Read::read_exact(&mut s, &mut b).is_ok() && &b == b"KIWI-OFFLOAD-INF\n" {
                let _ = s.write_all(b"{\"kiwi_offload\":1,\"kbridge\":\"0.9\",\"ddcs\":13}\n");
            }
        }
    });
    port
}

fn closed_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

const T: Duration = Duration::from_millis(1500);
const KWEB: &str = "<!doctype html><html><head><title>kweb</title></head><body></body></html>";
const KIWID: &str =
    "<html><head><title id=\"id-page-title\"></title></head><body class=\"id-kiwi-body\"></body></html>";

#[test]
fn kiwi_offload() {
    let (k, w) = (kbridge(), web(&[("/", 200, KWEB)]));
    match identify_at("127.0.0.1", k, w, T) {
        Identity::KiwiOffload { info: Some(i), kweb: true } => assert_eq!((i.kbridge.as_str(), i.ddcs), ("0.9", 13)),
        x => panic!("{x:?}"),
    }
    // kbridge alone (kweb not running)
    match identify_at("127.0.0.1", k, closed_port(), T) {
        Identity::KiwiOffload { info: Some(_), kweb: false } => {}
        x => panic!("{x:?}"),
    }
    // kweb's page without kbridge answering
    assert_eq!(identify_at("127.0.0.1", closed_port(), w, T), Identity::KiwiOffload { info: None, kweb: true });
}

#[test]
fn stock_kiwisdr() {
    let w = web(&[
        ("/status", 200, "status=active\noffline=no\nname=A Kiwi\nusers=0\nusers_max=4\nsw_version=KiwiSDR_v1.812\n"),
        ("/", 200, KIWID),
    ]);
    assert_eq!(
        identify_at("127.0.0.1", closed_port(), w, T),
        Identity::KiwiSdr { version: Some("1.812".into()), name: Some("A Kiwi".into()) }
    );
    // /status not there: /VER
    let w = web(&[("/VER", 200, "{\"maj\":1,\"min\":790,\"ts\":1,\"sp\":0}"), ("/", 200, KIWID)]);
    assert_eq!(
        identify_at("127.0.0.1", closed_port(), w, T),
        Identity::KiwiSdr { version: Some("1.790".into()), name: None }
    );
    // neither: its page
    let w = web(&[("/", 200, KIWID)]);
    assert_eq!(identify_at("127.0.0.1", closed_port(), w, T), Identity::KiwiSdr { version: None, name: None });
}

#[test]
fn something_else() {
    let w = web(&[("/", 200, "<html><title>OpenWebRX</title></html>"), ("/status", 200, "ok")]);
    let Identity::Other(why) = identify_at("127.0.0.1", closed_port(), w, T) else { panic!() };
    assert!(why.contains("neither kweb's nor a KiwiSDR's"), "{why}");
    let Identity::Other(why) = identify_at("127.0.0.1", closed_port(), closed_port(), T) else { panic!() };
    assert!(why.starts_with("no kbridge on"), "{why}");
}
