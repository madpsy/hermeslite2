//! kweb's waterfall: rows decoded against kweb's own encoder's bytes (data/kweb_rows.bin, data/kweb_held.bin), the
//! messages sent against the page's own (data/kweb_page.txt), and the client against a stand-in kweb WebSocket in
//! this process: joining (the page's query, its first message), full, not kweb, refused, views, rows and deltas, the
//! provider, notes, a lost full row, rows off, kweb closing, silence, and leaving.

use kiwioffload::kweb::{self, Applied, RowDecoder, Tier, View};
use kiwioffload::{Error, KwebEvent, KwebOptions, KwebWaterfall};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::handshake::server::{Request, Response};
use tungstenite::{Message, WebSocket};

fn data(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// kweb_rows.bin's messages and kweb_held.bin's rows.
fn vectors() -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let (r, h) = (data("kweb_rows.bin"), data("kweb_held.bin"));
    let (mut rows, mut held) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < r.len() {
        let n = u32::from_le_bytes(r[i..i + 4].try_into().unwrap()) as usize;
        rows.push(r[i + 4..i + 4 + n].to_vec());
        i += 4 + n;
    }
    let mut j = 0;
    while j < h.len() {
        let n = u16::from_le_bytes([h[j], h[j + 1]]) as usize;
        held.push(h[j + 2..j + 2 + n].to_vec());
        j += 2 + n;
    }
    assert_eq!(rows.len(), held.len());
    (rows, held)
}

#[test]
fn rows_as_kweb_encodes_them() {
    let (rows, held) = vectors();
    assert_eq!(rows.len(), 111);
    let mut d = RowDecoder::new();
    let (mut full, mut deltas, mut provider, mut fill) = (0, 0, 0, 0);
    for (k, (m, want)) in rows.iter().zip(&held).enumerate() {
        let Applied::Row(r) = d.apply(m, None) else { panic!("message {k} not applied") };
        assert_eq!(&r.codes, want, "message {k}");
        // the header as the encoder wrote it: seq counts every row of the encoder, base = seq - 1
        assert_eq!(r.seq, k as u32, "message {k}");
        assert_eq!(r.base_seq, (k as u32).wrapping_sub(1));
        assert_eq!(r.f0, f64::from_le_bytes(m[12..20].try_into().unwrap()));
        assert_eq!(r.px(), u16::from_le_bytes([m[2], m[3]]) as usize);
        assert_eq!(r.full, m[1] & 1 != 0);
        full += r.full as u32;
        deltas += !r.full as u32;
        provider += r.provider_changed as u32;
        fill += r.band_fill as u32;
    }
    // every path is in the vectors: full rows and deltas, both flags, and pixels without data
    assert!(full >= 20 && deltas >= 60, "{full} full, {deltas} deltas");
    assert_eq!(provider, 2);
    assert_eq!(fill, 5);
    assert!(held.iter().any(|h| h.contains(&0)));
    assert!(held.iter().any(|h| h.len() == 8192) && held.iter().any(|h| h.len() == 1));
    // a delta dropped for a lost full row: the next full row starts again
    let mut d = RowDecoder::new();
    assert_eq!(d.apply(&rows[1], None), Applied::DeltaDropped);
    let Applied::Row(r) = d.apply(&rows[51], None) else { panic!() };
    assert_eq!(r.codes, held[51]);
}

#[test]
fn the_views_and_messages_the_page_sends() {
    let text = String::from_utf8(data("kweb_page.txt")).unwrap();
    let mut n = 0;
    for line in text.lines() {
        let (head, json) = line.split_once('\t').unwrap();
        let w: Vec<&str> = head.split(' ').collect();
        match w[0] {
            "view" => {
                let f = |i: usize| w[i].parse::<f64>().unwrap();
                let v = kweb::view_for(f(3), f(4), w[5].parse().unwrap(), f(1), f(2));
                assert_eq!(kweb::view_json(&v), json, "{head}");
                n += 1;
            }
            "vis" => assert_eq!(kweb::vis_json(json.contains("true")), json),
            "wf" => assert_eq!(kweb::wf_json(json.contains("true")), json),
            x => panic!("{x}"),
        }
    }
    assert_eq!(n, 15);
}

// ---- a stand-in kweb

#[derive(Default)]
struct Seen {
    uri: String,
    user_agent: String,
    texts: Vec<String>,
    closed_by_client: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// kweb as it is: status, then rows for a view.
    Kweb,
    /// max_users reached: "full" and a close.
    Full,
    /// Takes the WebSocket and says nothing.
    Silent,
    /// Closes the connection without answering the handshake (kweb's connect handler refusing).
    Refuse,
    /// An HTTP server that is not kweb.
    NotFound,
    /// Status, rows, then closes (1000).
    CloseAfterRows,
    /// Status once, then silence.
    StatusOnce,
}

const STATUS: &str = r#"{"t":"status","top":33333300.0,"you":{"id":3,"owner":false},"users":2,"vfo_max":20,"vfo_per_user":4,"ddc":{"state":"active","fc":7100000.0,"fs":260416.4,"R":128,"want_fc":7100000.0,"want_R":128,"want_fs":260416.4,"host":true,"mine":false,"own":false},"src":-1,"view":{"fc":7100000.0,"fs":260416.4,"state":"active"},"sources":[],"msg":"","presets":[64,87,128,256,511],"vfos":[],"along":null,"onair_ok":true,"gps":{"valid":false},"cpu":{"idle":60,"reserve":15,"free":41.0,"busy":false,"guard":true},"adc":null,"zoom_cfg":{"on":true,"min_span":2000}}"#;

struct Fake {
    port: u16,
    seen: Arc<Mutex<Seen>>,
}

fn start(mode: Mode) -> Fake {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = seen.clone();
    std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        serve(s, mode, s2);
    });
    Fake { port, seen }
}

fn serve(mut s: TcpStream, mode: Mode, seen: Arc<Mutex<Seen>>) {
    match mode {
        Mode::Refuse => {
            let mut b = [0u8; 1024];
            let _ = s.read(&mut b);
            return;
        }
        Mode::NotFound => {
            let mut b = [0u8; 1024];
            let _ = s.read(&mut b);
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        _ => {}
    }
    let seen2 = seen.clone();
    let mut ws = tungstenite::accept_hdr(s, move |req: &Request, resp: Response| {
        let mut st = seen2.lock().unwrap();
        st.uri = req.uri().to_string();
        st.user_agent = req.headers().get("User-Agent").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
        Ok(resp)
    })
    .unwrap();
    match mode {
        Mode::Full => {
            ws.send(Message::text(r#"{"t":"full","max":10}"#)).unwrap();
            let _ = ws.close(Some(tungstenite::protocol::CloseFrame {
                code: tungstenite::protocol::frame::coding::CloseCode::Normal,
                reason: "".into(),
            }));
            let _ = ws.flush();
            std::thread::sleep(Duration::from_millis(200));
            return;
        }
        Mode::Silent => {
            std::thread::sleep(Duration::from_millis(1500));
            return;
        }
        _ => {}
    }
    // as kweb's join: the listener put on its default source (zoom_pick's message for a view not set yet), then
    // the status
    ws.send(Message::text(r#"{"t":"zoom","tier":"full","src":-99,"detail_hz":4069.0,"fine":null}"#)).unwrap();
    ws.send(Message::text(STATUS)).unwrap();
    if mode == Mode::StatusOnce {
        // read what comes, say nothing more
        ws.get_mut().set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let t_end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < t_end {
            match ws.read() {
                Ok(Message::Text(t)) => seen.lock().unwrap().texts.push(t.to_string()),
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_) => break,
            }
        }
        return;
    }
    kweb_session(&mut ws, mode, &seen);
}

/// As kweb: a view message → a zoom message and the vector rows; a note; deltas for an old view (dropped), a
/// narrow row and an audio frame (ignored); the status each "second" (here every 200 ms).
fn kweb_session(ws: &mut WebSocket<TcpStream>, mode: Mode, seen: &Arc<Mutex<Seen>>) {
    let (rows, _) = vectors();
    ws.get_mut().set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let mut t_status = Instant::now();
    let t_end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < t_end {
        if t_status.elapsed() > Duration::from_millis(200) {
            t_status = Instant::now();
            if ws.send(Message::text(STATUS)).is_err() {
                return;
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                let t = t.to_string();
                seen.lock().unwrap().texts.push(t.clone());
                if t.starts_with(r#"{"t":"view""#) {
                    ws.send(Message::text(r#"{"t":"note","msg":"pick a source to listen to"}"#)).unwrap();
                    ws.send(Message::text(r#"{"t":"zoom","tier":"snapshot","src":-99,"detail_hz":24.4,"fine":[14049000.0,14099000.0],"live":false,"name":"spare receiver"}"#)).unwrap();
                    // the first 59 vector rows: the full band's (a key row, deltas, provider changed)
                    for m in &rows[..59] {
                        ws.send(Message::binary(m.clone())).unwrap();
                    }
                    // a delta for another view than the one held (as after a lost full row): dropped
                    ws.send(Message::binary(rows[60].clone())).unwrap();
                    // a narrow row and an audio frame: not asked for, ignored
                    let mut narrow = rows[59].clone();
                    narrow[0] = 2;
                    ws.send(Message::binary(narrow)).unwrap();
                    ws.send(Message::binary(vec![0x10, 0, 1, 0, 0, 0, 0, 0])).unwrap();
                    ws.send(Message::text(r#"{"t":"zoom","tier":"full","src":-99,"detail_hz":4069.0,"fine":null,"why":"no spare receiver for detail just now"}"#)).unwrap();
                    // the snapshot rows (their own view: full first)
                    for m in &rows[65..75] {
                        ws.send(Message::binary(m.clone())).unwrap();
                    }
                    if mode == Mode::CloseAfterRows {
                        let _ = ws.close(Some(tungstenite::protocol::CloseFrame {
                            code: tungstenite::protocol::frame::coding::CloseCode::Normal,
                            reason: "kweb restarting".into(),
                        }));
                        let _ = ws.flush();
                    }
                }
            }
            Ok(Message::Close(_)) => {
                seen.lock().unwrap().closed_by_client = true;
                let _ = ws.flush();
                return;
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return,
        }
    }
}

fn opts() -> KwebOptions {
    KwebOptions { timeout: Duration::from_millis(800), data_timeout: Duration::from_secs(1), ..KwebOptions::default() }
}

fn wait_for<T>(
    rx: &crossbeam_channel::Receiver<KwebEvent>,
    secs: f64,
    mut f: impl FnMut(&KwebEvent) -> Option<T>,
) -> T {
    let t_end = Instant::now() + Duration::from_secs_f64(secs);
    loop {
        let left = t_end.saturating_duration_since(Instant::now());
        let e = rx.recv_timeout(left).expect("timed out waiting for an event");
        if let Some(x) = f(&e) {
            return x;
        }
    }
}

#[test]
fn joins_sets_views_and_gets_rows() {
    let fake = start(Mode::Kweb);
    let (_, held) = vectors();
    let w = KwebWaterfall::connect("127.0.0.1", fake.port, opts()).unwrap();
    {
        let st = fake.seen.lock().unwrap();
        assert_eq!(st.uri, "/ws?noaudio");
        assert!(st.user_agent.starts_with("kiwioffload/"));
    }
    let s = w.status().unwrap();
    assert_eq!((s.top_hz, s.min_span_hz, s.zoom_on), (33_333_300.0, 2000.0, true));
    // what came before the status is kept: the provider kweb named as it took this listener
    assert_eq!(w.zoom().unwrap().tier, Tier::Full);
    let rx = w.events();
    assert!(matches!(rx.try_recv(), Ok(KwebEvent::Zoom(z)) if z.tier == Tier::Full));
    assert!(matches!(rx.try_recv(), Ok(KwebEvent::Status(_))));
    // the page's view for 14.074 MHz +-25 kHz at 1000 px; asked again: nothing sent
    let v = w.set_view(14.074e6, 50e3, 1000).unwrap();
    assert_eq!(v, View { f0: 14.049e6, f1: 14.099e6, px: 1000 });
    assert_eq!(w.set_view(14.074e6, 50e3, 1000).unwrap(), v);
    assert_eq!(w.view(), Some(v));
    let mut got = Vec::new();
    let mut notes = Vec::new();
    let mut zooms = Vec::new();
    wait_for(&rx, 5.0, |e| {
        match e {
            KwebEvent::Row(r) => got.push(r.clone()),
            KwebEvent::Note(n) => notes.push(n.clone()),
            KwebEvent::Zoom(z) => zooms.push(z.clone()),
            _ => {}
        }
        (got.len() == 69).then_some(())
    });
    // rows 0..59 and 65..75 of the vectors, each as the encoder holds it; the dropped delta and the narrow row and
    // audio never came out
    let want: Vec<&Vec<u8>> = held[..59].iter().chain(&held[65..75]).collect();
    for (k, (r, h)) in got.iter().zip(want).enumerate() {
        assert_eq!(&r.codes, h, "row {k}");
    }
    assert_eq!(notes, ["pick a source to listen to"]);
    assert_eq!(zooms.len(), 2);
    // each row carries the provider kweb named before it
    assert_eq!(got[0].zoom.as_ref().unwrap().tier, Tier::Snapshot);
    assert_eq!(got[68].zoom.as_ref().unwrap().tier, Tier::Full);
    assert!(got[55].provider_changed);
    assert_eq!(w.zoom().unwrap().why.as_deref(), Some("no spare receiver for detail just now"));
    let st = w.stats();
    assert_eq!((st.rows, st.deltas_dropped, st.ignored, st.malformed, st.rows_dropped), (69, 1, 2, 0, 0));
    // a view past the top, then rows off and on, and the tab hidden: the page's messages
    let v = w.set_view(33.3e6, 200e3, 640).unwrap();
    assert_eq!((v.f0, v.f1), (33_133_300.0, 33_333_300.0));
    w.set_waterfall(false).unwrap();
    w.set_waterfall(true).unwrap();
    w.set_visible(false).unwrap();
    // leaving: a close kweb sees
    let seen = fake.seen.clone();
    std::thread::sleep(Duration::from_millis(300));
    drop(w);
    let st = seen.lock().unwrap();
    assert!(st.closed_by_client);
    assert_eq!(
        st.texts,
        [
            r#"{"t":"vis","on":true}"#,
            r#"{"t":"view","wide":{"f0":14049000,"f1":14099000,"px":1000},"narrow":{"f0":0,"f1":0,"px":0}}"#,
            r#"{"t":"view","wide":{"f0":33133300,"f1":33333300,"px":640},"narrow":{"f0":0,"f1":0,"px":0}}"#,
            r#"{"t":"wf","on":false}"#,
            r#"{"t":"wf","on":true}"#,
            r#"{"t":"vis","on":false}"#,
        ]
    );
}

#[test]
fn full_refused_and_not_kweb() {
    let fake = start(Mode::Full);
    assert_eq!(KwebWaterfall::connect("127.0.0.1", fake.port, opts()).err(), Some(Error::Full(10)));
    let fake = start(Mode::Refuse);
    assert!(matches!(KwebWaterfall::connect("127.0.0.1", fake.port, opts()).err(), Some(Error::Refused(_))));
    let fake = start(Mode::NotFound);
    assert_eq!(
        KwebWaterfall::connect("127.0.0.1", fake.port, opts()).err(),
        Some(Error::NotKweb("HTTP 404 to the WebSocket request".into()))
    );
    let fake = start(Mode::Silent);
    assert_eq!(
        KwebWaterfall::connect("127.0.0.1", fake.port, opts()).err(),
        Some(Error::NotKweb("no status came after joining".into()))
    );
    // nothing listening
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert!(matches!(KwebWaterfall::connect("127.0.0.1", port, opts()).err(), Some(Error::Unreachable(_))));
}

#[test]
fn kweb_closing_and_going_quiet() {
    let fake = start(Mode::CloseAfterRows);
    let w = KwebWaterfall::connect("127.0.0.1", fake.port, opts()).unwrap();
    w.set_edges(14.049e6, 14.099e6, 1000).unwrap();
    let why = wait_for(&w.events(), 5.0, |e| match e {
        KwebEvent::Closed(e) => Some(e.clone()),
        _ => None,
    });
    assert_eq!(why, Error::Closed("kweb restarting".into()));
    assert_eq!(w.closed(), Some(Error::Closed("kweb restarting".into())));
    assert_eq!(w.set_view(7.1e6, 200e3, 800).err(), Some(Error::Closed("kweb restarting".into())));
    assert_eq!(w.stats().rows, 69);

    let fake = start(Mode::StatusOnce);
    let w = KwebWaterfall::connect("127.0.0.1", fake.port, KwebOptions { waterfall: false, ..opts() }).unwrap();
    assert_eq!(fake.seen.lock().unwrap().uri, "/ws?nowf&noaudio");
    let why = wait_for(&w.events(), 5.0, |e| match e {
        KwebEvent::Closed(e) => Some(e.clone()),
        _ => None,
    });
    assert_eq!(why, Error::Closed("nothing from kweb for 1 s".into()));
}
