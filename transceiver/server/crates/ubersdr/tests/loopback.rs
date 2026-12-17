//! The client against small stand-ins for the server on 127.0.0.1: the audio and spectrum sockets (tungstenite), a
//! refusal before the upgrade, and the description and admission requests.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;
use tungstenite::Message;
use tungstenite::handshake::server::{Request, Response};
use ubersdr::{AudioStream, Error, Event, SpectrumEvent, SpectrumStream, StreamOptions, Tuning};

const ID: &str = "0e8d6e2a-3c39-4f43-9d3e-2b0f1c7e9a11";

fn data(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn usb() -> Tuning {
    Tuning {
        frequency_hz: 14_074_000,
        mode: "usb".into(),
        low_hz: 50,
        high_hz: 2700,
    }
}

fn text(m: Message) -> serde_json::Value {
    match m {
        Message::Text(t) => serde_json::from_str(t.as_str()).unwrap(),
        m => panic!("expected text, got {m:?}"),
    }
}

/// [u32 len][bytes]... as the vector generator wrote them.
fn packets(name: &str) -> Vec<Vec<u8>> {
    let d = data(&format!("{name}.pkts"));
    let mut out = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let n = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize;
        out.push(d[i + 4..i + 4 + n].to_vec());
        i += 4 + n;
    }
    out
}

// A server too old for version 4 (or one asked for 1-3) sends zstd frames; they are still read.
#[test]
fn audio_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let mut seen = (String::new(), String::new());
        let mut ws = tungstenite::accept_hdr(tcp, |req: &Request, resp: Response| {
            seen.0 = req.uri().to_string();
            seen.1 = req.headers()["User-Agent"].to_str().unwrap().to_string();
            Ok(resp)
        })
        .unwrap();
        assert_eq!(
            seen.0,
            format!(
                "/ws?frequency=14074000&mode=usb&user_session_id={ID}&format=pcm-zstd&version=4&password=pw%201&bandwidthLow=50&bandwidthHigh=2700"
            )
        );
        assert_eq!(seen.1, ubersdr::USER_AGENT);
        // long enough for the client's first, short wait to run out
        thread::sleep(Duration::from_millis(300));
        ws.send(Message::binary(data("v3_full_iq48k.zst"))).unwrap();
        ws.send(Message::binary(data("v3_minimal_iq48k.zst"))).unwrap();
        assert_eq!(
            text(ws.read().unwrap()),
            serde_json::json!({"type": "tune", "frequency": 7074000, "mode": "lsb", "bandwidthLow": -2700, "bandwidthHigh": -50})
        );
        assert_eq!(text(ws.read().unwrap()), serde_json::json!({"type": "ping"}));
        assert_eq!(
            text(ws.read().unwrap()),
            serde_json::json!({"type": "set_squelch", "squelchOpen": -999})
        );
        ws.send(Message::text(
            r#"{"type":"status","frequency":7074000,"mode":"lsb","sampleRate":12000,"channels":1}"#,
        ))
        .unwrap();
        ws.send(Message::text(r#"{"type":"pong","serverTimeNs":1765965600000000000}"#))
            .unwrap();
        ws.send(Message::text(
            r#"{"type":"error","error":"Rate limit exceeded. Please slow down.","status":429}"#,
        ))
        .unwrap();
        ws.close(Some(tungstenite::protocol::CloseFrame {
            code: tungstenite::protocol::frame::coding::CloseCode::Normal,
            reason: "bye".into(),
        }))
        .unwrap();
        // let the close go out and its answer come back
        while ws.read().is_ok() {}
    });

    let base = format!("http://127.0.0.1:{port}");
    let mut s = AudioStream::open(&base, ID, Some("pw 1"), &usb(), &StreamOptions::default()).unwrap();
    assert!(matches!(s.next(Duration::from_millis(50)), Ok(None)));
    let wait = Duration::from_secs(5);
    match s.next(wait) {
        Ok(Some(Event::Audio(p))) => {
            assert_eq!((p.rate, p.channels, p.samples.len()), (48000, 2, 8));
            assert_eq!(p.samples[0], 100.0 / 32768.0);
        }
        e => panic!("{e:?}"),
    }
    // the minimal header takes the full one's format
    match s.next(wait) {
        Ok(Some(Event::Audio(p))) => {
            assert_eq!((p.rate, p.channels), (48000, 2));
            assert_eq!(p.samples, [1.0 / 32768.0, 2.0 / 32768.0, 3.0 / 32768.0, 4.0 / 32768.0]);
        }
        e => panic!("{e:?}"),
    }
    s.tune(&Tuning {
        frequency_hz: 7_074_000,
        mode: "lsb".into(),
        low_hz: -2700,
        high_hz: -50,
    })
    .unwrap();
    s.ping().unwrap();
    s.set_squelch(-999.0, 0.0).unwrap();
    match s.next(wait) {
        Ok(Some(Event::Status(v))) => assert_eq!(v["mode"], "lsb"),
        e => panic!("{e:?}"),
    }
    assert!(matches!(s.next(wait), Ok(Some(Event::Pong))));
    assert!(matches!(s.next(wait), Err(Error::Refused { status: 429, .. })));
    match s.next(wait) {
        Err(Error::Closed(r)) => assert_eq!(r, "bye"),
        e => panic!("{e:?}"),
    }
    assert!(matches!(s.next(wait), Err(Error::Closed(_))));
    s.close();
    server.join().unwrap();
}

#[test]
fn dropped_without_a_word() {
    // what the server does on a kick or the time limit: the connection just goes
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let mut ws = tungstenite::accept(tcp).unwrap();
        ws.send(Message::binary(data("v1_full_mono12k.zst"))).unwrap();
        drop(ws);
    });
    let mut s = AudioStream::open(
        &format!("http://127.0.0.1:{port}"),
        ID,
        None,
        &usb(),
        &StreamOptions::default(),
    )
    .unwrap();
    assert!(matches!(s.next(Duration::from_secs(5)), Ok(Some(Event::Audio(_)))));
    server.join().unwrap();
    match s.next(Duration::from_secs(5)) {
        Err(Error::Closed(r)) => assert_eq!(r, ""),
        e => panic!("{e:?}"),
    }
}

/// Answers one connection with a canned HTTP reply.
fn answer_once(listener: &TcpListener, reply: &str) {
    let (mut tcp, _) = listener.accept().unwrap();
    let mut buf = [0u8; 4096];
    let _ = tcp.read(&mut buf);
    tcp.write_all(reply.as_bytes()).unwrap();
}

#[test]
fn refused_before_the_upgrade() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let body = "Too Many Requests - Connection rate limit exceeded\n";
        answer_once(
            &listener,
            &format!(
                "HTTP/1.1 429 Too Many Requests\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        );
        answer_once(
            &listener,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    });
    let base = format!("http://127.0.0.1:{port}");
    match AudioStream::open(&base, ID, None, &usb(), &StreamOptions::default()) {
        Err(e @ Error::Refused { status: 429, .. }) => {
            assert_eq!(
                e.to_string(),
                "too many connection attempts; wait a minute and try again"
            )
        }
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("opened"),
    }
    assert!(matches!(
        AudioStream::open(&base, ID, None, &usb(), &StreamOptions::default()),
        Err(Error::NotUberSdr(_))
    ));
    server.join().unwrap();
}

#[test]
fn nothing_listening() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert!(matches!(
        AudioStream::open(
            &format!("http://127.0.0.1:{port}"),
            ID,
            None,
            &usb(),
            &StreamOptions::default()
        ),
        Err(Error::Http(_))
    ));
}

const DESCRIPTION: &str = r#"{"receiver":{"name":"Loopback","callsign":"N0CALL","gps":{"lat":51.5,"lon":-0.1,
    "maidenhead":"IO91wm","gps_enabled":false},"location":"Here","antenna":"Wire"},"max_clients":8,
    "available_clients":7,"bypassed_users_only":false,"max_session_time":0,"version":"0.1.70",
    "default_frequency":14074000,"default_mode":"usb","public_iq_modes":[]}"#;

/// A stand-in for the server's HTTP side: the description, and the admission check (which wants the session and
/// a User-Agent). A TLS hello is hung up on, as a plain HTTP server's garbage reply would end it.
fn http_server(listener: TcpListener, connections: usize) {
    for _ in 0..connections {
        let (mut tcp, _) = listener.accept().unwrap();
        handle(&mut tcp);
    }
}

fn handle(tcp: &mut TcpStream) {
    let mut req = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = tcp.read(&mut buf).unwrap_or(0);
        if n == 0 {
            return;
        }
        req.extend_from_slice(&buf[..n]);
        if req[0] == 0x16 {
            return;
        }
        if let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&req[..end]).to_string();
            let len = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap())
                })
                .unwrap_or(0usize);
            while req.len() < end + 4 + len {
                let n = tcp.read(&mut buf).unwrap();
                req.extend_from_slice(&buf[..n]);
            }
            let body = String::from_utf8_lossy(&req[end + 4..end + 4 + len]).to_string();
            let ua = head
                .lines()
                .any(|l| l.eq_ignore_ascii_case(&format!("user-agent: {}", ubersdr::USER_AGENT)));
            let (status, reply) = if head.starts_with("GET /api/description ") {
                (200, DESCRIPTION.to_string())
            } else if head.starts_with("POST /connection ") && ua && body.contains(ID) {
                if body.contains(r#""password":"wrong""#) {
                    (
                        403,
                        r#"{"client_ip":"127.0.0.1","allowed":false,"reason":"Invalid bypass password"}"#.into(),
                    )
                } else {
                    (200, r#"{"client_ip":"127.0.0.1","allowed":true,"session_timeout":0,"max_session_time":0,"bypassed":false,"allowed_iq_modes":[],"daily_time_used_secs":0,"daily_time_remaining_secs":-1}"#.into())
                }
            } else {
                (404, "404 page not found".into())
            };
            let resp = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            );
            let _ = tcp.write_all(resp.as_bytes());
            return;
        }
    }
}

#[test]
fn probe_and_admit() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // the https try, the http description, two admissions, one page that is not a receiver
    let server = thread::spawn(move || http_server(listener, 5));
    let (base, d) = ubersdr::probe(&format!("127.0.0.1:{port}")).unwrap();
    assert_eq!(base, format!("http://127.0.0.1:{port}"));
    assert_eq!(
        (d.name.as_str(), d.max_clients, d.available_clients),
        ("Loopback", 8, 7)
    );
    assert_eq!(d.public_iq_modes, ["iq"]);
    let a = ubersdr::admit(&base, ID, None).unwrap();
    assert!(a.allowed && !a.bypassed && a.daily_remaining_s.is_none());
    assert!(matches!(
        ubersdr::admit(&base, ID, Some("wrong")),
        Err(Error::BadPassword)
    ));
    assert!(matches!(
        ubersdr::describe(&format!("{base}/elsewhere")),
        Err(Error::NotUberSdr(_))
    ));
    server.join().unwrap();
}

/// Opus while demodulating, lossless at the asked-for margin in IQ, and the margin commands: sent before a tune
/// into IQ, on a change while in IQ, never twice, never outside IQ.
#[test]
fn version_4_opus_iq_and_margins() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let mut uri = String::new();
        let mut ws = tungstenite::accept_hdr(tcp, |req: &Request, resp: Response| {
            uri = req.uri().to_string();
            Ok(resp)
        })
        .unwrap();
        assert_eq!(
            uri,
            format!(
                "/ws?frequency=14074000&mode=usb&user_session_id={ID}&format=opus&version=4&bandwidthLow=50&bandwidthHigh=2700"
            )
        );
        let opus = packets("v4_opus12k");
        let iq = packets("v4_iq48k_m15");
        ws.send(Message::binary(opus[0].clone())).unwrap();
        ws.send(Message::binary(opus[1].clone())).unwrap();
        let mut got = Vec::new();
        loop {
            let m = text(ws.read().unwrap());
            if m["type"] == "ping" {
                break;
            }
            got.push(m);
        }
        assert_eq!(
            got,
            [
                serde_json::json!({"type": "set_min_margin", "min_margin": 15}),
                serde_json::json!({"type": "tune", "frequency": 14074000, "mode": "iq48"}),
            ]
        );
        for p in &iq {
            ws.send(Message::binary(p.clone())).unwrap();
        }
        got.clear();
        loop {
            let m = text(ws.read().unwrap());
            if m["type"] == "ping" {
                break;
            }
            got.push(m);
        }
        assert_eq!(
            got,
            [
                serde_json::json!({"type": "set_min_margin", "min_margin": 10}),
                serde_json::json!({"type": "set_min_margin", "min_margin": 0}),
                serde_json::json!({"type": "tune", "frequency": 14074000, "mode": "usb", "bandwidthLow": 50, "bandwidthHigh": 2700}),
            ]
        );
        ws.send(Message::binary(opus[2].clone())).unwrap();
        ws.send(Message::binary(opus[3].clone())).unwrap();
        ws.close(None).unwrap();
        while ws.read().is_ok() {}
    });

    let opts = StreamOptions {
        opus: true,
        ..StreamOptions::default()
    };
    let mut s = AudioStream::open(&format!("http://127.0.0.1:{port}"), ID, None, &usb(), &opts).unwrap();
    let wait = Duration::from_secs(5);
    let audio = |s: &mut AudioStream| match s.next(wait) {
        Ok(Some(Event::Audio(p))) => p,
        e => panic!("{e:?}"),
    };
    for _ in 0..2 {
        let p = audio(&mut s);
        assert_eq!(
            (p.rate, p.channels, p.samples.len(), p.power_dbfs),
            (12000, 1, 240, Some(-50.25))
        );
    }
    s.tune(&Tuning {
        mode: "iq48".into(),
        ..usb()
    })
    .unwrap();
    s.ping().unwrap();
    for _ in 0..4 {
        let p = audio(&mut s);
        assert_eq!((p.rate, p.channels, p.samples.len()), (48000, 2, 1920));
    }
    s.set_iq_margin(10).unwrap();
    s.set_iq_margin(10).unwrap(); // unchanged: nothing sent
    s.set_iq_margin(0).unwrap();
    s.tune(&usb()).unwrap();
    s.set_iq_margin(20).unwrap(); // outside IQ: kept, not sent
    s.ping().unwrap();
    for _ in 0..2 {
        let p = audio(&mut s);
        assert_eq!((p.rate, p.channels, p.samples.len()), (12000, 1, 240));
    }
    assert!(s.bytes_received() > 4 * 2400);
    assert!(matches!(s.next(wait), Err(Error::Closed(_))));
    s.close();
    server.join().unwrap();
}

/// Opened in IQ: the margin rides the URL, so the same margin again sends nothing.
#[test]
fn margin_on_the_url() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let mut uri = String::new();
        let mut ws = tungstenite::accept_hdr(tcp, |req: &Request, resp: Response| {
            uri = req.uri().to_string();
            Ok(resp)
        })
        .unwrap();
        assert_eq!(
            uri,
            format!("/ws?frequency=7074000&mode=iq&user_session_id={ID}&format=pcm-zstd&version=4&min_margin=15")
        );
        assert_eq!(
            text(ws.read().unwrap()),
            serde_json::json!({"type": "set_min_margin", "min_margin": 30})
        );
        assert_eq!(text(ws.read().unwrap()), serde_json::json!({"type": "ping"}));
        ws.close(None).unwrap();
        while ws.read().is_ok() {}
    });
    let t = Tuning {
        frequency_hz: 7_074_000,
        mode: "iq".into(),
        low_hz: 0,
        high_hz: 0,
    };
    let mut s = AudioStream::open(
        &format!("http://127.0.0.1:{port}"),
        ID,
        None,
        &t,
        &StreamOptions::default(),
    )
    .unwrap();
    s.set_iq_margin(15).unwrap();
    s.set_iq_margin(30).unwrap();
    s.ping().unwrap();
    assert!(matches!(s.next(Duration::from_secs(5)), Err(Error::Closed(_))));
    s.close();
    server.join().unwrap();
}

/// A control message as the spectrum socket sends them: gzipped JSON in a binary frame.
fn gz(v: serde_json::Value) -> Message {
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(v.to_string().as_bytes()).unwrap();
    Message::binary(z.finish().unwrap())
}

#[test]
fn spectrum_socket() {
    let frames = packets("spec_v2");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let mut seen = (String::new(), String::new());
        let mut ws = tungstenite::accept_hdr(tcp, |req: &Request, resp: Response| {
            seen.0 = req.uri().to_string();
            seen.1 = req.headers()["User-Agent"].to_str().unwrap().to_string();
            Ok(resp)
        })
        .unwrap();
        // the opening bin width is snapped to the server's ladder (2.9 to 2)
        assert_eq!(
            seen.0,
            format!(
                "/ws/user-spectrum?user_session_id={ID}&mode=binary8&version=2&password=pw&frequency=15000000&bin_bandwidth=2"
            )
        );
        assert_eq!(seen.1, ubersdr::USER_AGENT);
        ws.send(Message::binary(data("spec_config.gz"))).unwrap();
        // a delta before any full frame is passed over; then a full frame and its deltas
        ws.send(Message::binary(frames[1].clone())).unwrap();
        for f in &frames[..5] {
            ws.send(Message::binary(f.clone())).unwrap();
        }
        assert_eq!(
            text(ws.read().unwrap()),
            serde_json::json!({"type": "zoom", "frequency": 14074000, "binBandwidth": 0.25})
        );
        assert_eq!(
            text(ws.read().unwrap()),
            serde_json::json!({"type": "pan", "frequency": 7074000})
        );
        assert_eq!(
            text(ws.read().unwrap()),
            serde_json::json!({"type": "set_rate", "divisor": 2})
        );
        assert_eq!(text(ws.read().unwrap()), serde_json::json!({"type": "ping"}));
        assert_eq!(text(ws.read().unwrap()), serde_json::json!({"type": "reset"}));
        assert_eq!(text(ws.read().unwrap()), serde_json::json!({"type": "get_status"}));
        // a deep zoom: fewer, narrower bins, then a full frame of them
        ws.send(gz(
            serde_json::json!({"type": "config", "centerFreq": 7074000, "binCount": 256,
            "binBandwidth": 0.5, "totalBandwidth": 128.0, "sessionId": "s", "defaultBinCount": 1024,
            "defaultBinBandwidth": 29296.875}),
        ))
        .unwrap();
        let narrow = frames.iter().find(|f| f.len() == 24 + 3 + 256).unwrap();
        ws.send(Message::binary(narrow.clone())).unwrap();
        ws.send(gz(serde_json::json!({"type": "pong"}))).unwrap();
        ws.send(gz(
            serde_json::json!({"type": "error", "error": "Center frequency must be at least 10 kHz"}),
        ))
        .unwrap();
        // an older server's uncompressed text
        ws.send(Message::text(
            r#"{"type":"status","centerFreq":7074000,"binCount":256,"binBandwidth":0.5}"#,
        ))
        .unwrap();
        ws.close(Some(tungstenite::protocol::CloseFrame {
            code: tungstenite::protocol::frame::coding::CloseCode::Normal,
            reason: "bye".into(),
        }))
        .unwrap();
        while ws.read().is_ok() {}
    });

    let wait = Duration::from_secs(5);
    let mut s = SpectrumStream::open(&format!("http://127.0.0.1:{port}"), ID, Some("pw"), 15_000_000, 2.9).unwrap();
    match s.next(wait) {
        Ok(Some(SpectrumEvent::Config {
            center_hz,
            bin_count,
            bin_bw_hz,
            ..
        })) => {
            assert_eq!((center_hz, bin_count, bin_bw_hz), (15_000_000, 1024, 29296.875));
        }
        e => panic!("{e:?}"),
    }
    for i in 0..5 {
        match s.next(wait) {
            Ok(Some(SpectrumEvent::Frame(f))) => {
                assert_eq!((f.center_hz, f.bin_bw_hz, f.db.len()), (15e6, 29296.875, 1024));
                assert_eq!(f.utc_ms, 1_765_000_000_000 + 100 * i);
                // the generator's carriers: raw bin 100 is 100 above the centre, raw 1000 is 24 below it
                assert!(f.db[512 + 100] > -60.0 && f.db[512 - 24] > -45.0, "frame {i}");
                assert!(f.db[300] < -95.0);
            }
            e => panic!("frame {i}: {e:?}"),
        }
    }
    s.zoom(14_074_000, 0.25).unwrap();
    s.pan(7_074_000).unwrap();
    s.set_rate(2).unwrap();
    s.ping().unwrap();
    s.reset().unwrap();
    s.get_status().unwrap();
    match s.next(wait) {
        Ok(Some(SpectrumEvent::Config {
            bin_count,
            bin_bw_hz,
            total_bw_hz,
            ..
        })) => assert_eq!((bin_count, bin_bw_hz, total_bw_hz), (256, 0.5, 128.0)),
        e => panic!("{e:?}"),
    }
    assert_eq!(s.config().unwrap().center_hz, 7_074_000);
    match s.next(wait) {
        Ok(Some(SpectrumEvent::Frame(f))) => assert_eq!((f.bin_bw_hz, f.db.len()), (0.5, 256)),
        e => panic!("{e:?}"),
    }
    assert_eq!(s.next(wait).unwrap(), Some(SpectrumEvent::Pong));
    match s.next(wait) {
        Err(Error::Refused { status: 0, reason }) => assert_eq!(reason, "Center frequency must be at least 10 kHz"),
        e => panic!("{e:?}"),
    }
    assert!(matches!(s.next(wait), Ok(Some(SpectrumEvent::Config { .. }))));
    match s.next(wait) {
        Err(Error::Closed(r)) => assert_eq!(r, "bye"),
        e => panic!("{e:?}"),
    }
    // the narrow frame came from further on in the stream (sequence 61 after 5)
    assert_eq!(s.gaps(), 1);
    assert!(s.bytes_received() > 5 * 700);
    s.close();
    server.join().unwrap();
}

#[test]
fn spectrum_refused() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let body = "Invalid session. Please refresh the page and try again.\n";
        answer_once(
            &listener,
            &format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        );
        answer_once(
            &listener,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    });
    let base = format!("http://127.0.0.1:{port}");
    match SpectrumStream::open(&base, ID, None, 0, 0.0) {
        Err(Error::Refused { status: 400, reason }) => {
            assert_eq!(reason, "Invalid session. Please refresh the page and try again.")
        }
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("opened"),
    }
    match SpectrumStream::open(&base, ID, None, 0, 0.0) {
        Err(Error::NotUberSdr(m)) => assert!(m.ends_with("has no spectrum socket"), "{m}"),
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("opened"),
    }
    server.join().unwrap();
}
