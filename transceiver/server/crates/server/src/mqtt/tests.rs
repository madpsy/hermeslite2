use super::*;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

fn cfg() -> Config {
    Config { client_id: "t".into(), ..Default::default() }
}

#[test]
fn settings_cleaned_and_the_password_kept_from_pages() {
    let c = Config {
        host: " broker.lan ".into(),
        prefix: "/shack/".into(),
        password: "secret".into(),
        subs: vec![Sub { topic: " rot/pos ".into(), display: true }, Sub { topic: "".into(), display: false }],
        buttons: vec![Button { label: "".into(), topic: "rot/cmd".into(), payload: "CW".into() }],
        ..cfg()
    };
    let c = c.clean().unwrap();
    assert_eq!(
        (c.host.as_str(), c.prefix.as_str(), c.subs.len(), c.buttons[0].label.as_str()),
        ("broker.lan", "shack", 1, "rot/cmd")
    );
    let p = serde_json::to_string(&c.for_page()).unwrap();
    assert!(!p.contains("secret") && p.contains("\"has_password\":true"));
    assert!(Config { prefix: "a/+".into(), ..cfg() }.clean().is_err());
    assert!(Config { subs: vec![Sub { topic: "a/#/b".into(), display: false }], ..cfg() }.clean().is_err());
    assert!(
        Config { buttons: vec![Button { label: "x".into(), topic: "a/#".into(), payload: String::new() }], ..cfg() }
            .clean()
            .is_err()
    );
    assert!(Config { port: 0, ..cfg() }.clean().is_err());
    let f =
        Config { subs: vec![Sub { topic: "x/y".into(), display: false }], sub_cw_transmit: true, ..cfg() }.filters();
    assert_eq!(f, ["x/y", "hl2trx/antenna/name/+", "hl2trx/antenna/names", "hl2trx/cw/transmit"]);
    // A page's update without a password keeps the one kept; "" clears it.
    let m = Mqtt::new(Arc::new(station::Db::memory()));
    m.set_config(Config { password: String::new(), ..cfg() }, Some("pw".into()));
    m.set_config(cfg(), None);
    assert_eq!(m.config().password, "pw");
    m.set_config(cfg(), Some(String::new()));
    assert_eq!(m.config().password, "");
}

#[test]
fn commands_read() {
    let c = cfg();
    assert_eq!(
        command(&c, "hl2trx/antenna/name/2", b" Beam "),
        vec![Command::Antenna { radio: "2".into(), name: "Beam".into() }]
    );
    let mut n = command(&c, "hl2trx/antenna/names", br#"{"1":"Vertical","Shack":"Loop","x":3}"#);
    n.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    assert_eq!(
        n,
        vec![
            Command::Antenna { radio: "1".into(), name: "Vertical".into() },
            Command::Antenna { radio: "Shack".into(), name: "Loop".into() }
        ]
    );
    // CW: only when switched on.
    assert!(command(&c, "hl2trx/cw/transmit", b"CQ").is_empty());
    let c = Config { sub_cw_transmit: true, ..c };
    assert_eq!(
        command(&c, "hl2trx/cw/transmit", b"CQ TEST"),
        vec![Command::Cw { radio: "".into(), text: "CQ TEST".into(), wpm: 0, stop: false }]
    );
    assert_eq!(
        command(&c, "hl2trx/cw/transmit", br#"{"text":"de G4ABC","speed_wpm":99,"radio":2,"pitch_hz":600}"#),
        vec![Command::Cw { radio: "2".into(), text: "de G4ABC".into(), wpm: 60, stop: false }]
    );
    assert_eq!(
        command(&c, "hl2trx/cw/transmit", br#"{"stop":true}"#),
        vec![Command::Cw { radio: "".into(), text: "".into(), wpm: 0, stop: true }]
    );
    assert!(command(&c, "hl2trx/cw/transmit", b"  ").is_empty());
    assert!(command(&c, "other/cw/transmit", b"CQ").is_empty());
    assert_eq!(which("", &[(3, "A".into())]), Ok(3));
    assert!(which("", &[]).is_err());
    assert!(which("", &[(1, "A".into()), (2, "B".into())]).unwrap_err().contains("say which"));
    assert_eq!(which("b", &[(1, "A".into()), (2, "B".into())]), Ok(2));
    assert_eq!(which("1", &[(1, "A".into())]), Ok(1));
}

#[test]
fn state_and_decodes_as_published() {
    let tx = engine::TxStatus {
        freq_hz: 14_074_000.4,
        keyed: true,
        ptt: true,
        fwd_w: 4.96,
        swr: Some(1.234),
        max_power_w: 5.0,
        ..Default::default()
    };
    assert_eq!(
        radio_json(1, "HL2", &tx, None),
        serde_json::json!({ "radio": "HL2", "id": 1, "connected": true, "tx": true, "freq": 14074000u64, "max_power_w": 5.0 })
    );
    let cat = pb::CatState { rx_hz: 7_074_000, rx_mode: "PKTUSB".into(), ..Default::default() };
    assert_eq!(radio_json(1, "HL2", &tx, Some(&cat))["mode"], "PKTUSB");
    let t = tx_json(1, "HL2", &tx);
    assert_eq!((t["fwd_w"].as_f64(), t["swr"].as_f64(), t["keyed"].as_bool()), (Some(5.0), Some(1.23), Some(true)));
    let c = crate::report::Cycle {
        mode: "FT8".into(),
        dial_hz: 14_074_000.0,
        period_ms: 1000,
        ft: vec![crate::report::FtHeard {
            snr: -10,
            dt: 0.12,
            freq: 1234.4,
            message: "CQ G4ABC IO91".into(),
            low_confidence: false,
            ap: 0,
        }],
        wspr: vec![],
    };
    assert_eq!(
        decode_json(&c, false)[0],
        serde_json::json!({ "mode": "FT8", "dial_hz": 14074000u64, "time_ms": 1000, "snr": -10, "dt": 0.1, "freq_hz": 1234, "message": "CQ G4ABC IO91", "skimmer": false })
    );
    // JS8: what was said, not who said it once more; everything of the other modes
    assert!(published("JS8", true) && !published("JS8", false));
    assert!(published("FT8", true) && published("FT8", false) && published("WSPR", false));
}

/// A broker stand-in: takes the CONNECT (sent back to the test), answers CONNACK `code`, then the test's bytes go
/// out and what the client sends comes back as packets.
async fn broker(code: u8) -> (SocketAddr, mpsc::UnboundedReceiver<(u8, Vec<u8>)>, mpsc::UnboundedSender<Vec<u8>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let (got_tx, got) = mpsc::unbounded_channel();
    let (send, mut to_client) = mpsc::unbounded_channel::<Vec<u8>>();
    tokio::spawn(async move {
        let (s, _) = l.accept().await.unwrap();
        let (mut r, mut w) = tokio::io::split(s);
        let mut buf = Vec::new();
        loop {
            tokio::select! {
                p = raw_packet(&mut r, &mut buf) => {
                    let Some((first, body)) = p else { return };
                    if first == 0x10 {
                        w.write_all(&[0x20, 2, 0, code]).await.unwrap();
                    }
                    let _ = got_tx.send((first, body));
                }
                Some(b) = to_client.recv() => w.write_all(&b).await.unwrap(),
            }
        }
    });
    (addr, got, send)
}

async fn raw_packet<R: AsyncRead + Unpin>(r: &mut R, buf: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    loop {
        if buf.len() >= 2
            && let Ok(Some((hl, n))) = packet::remaining(&buf[1..])
            && buf.len() >= 1 + hl + n
        {
            let first = buf[0];
            let body = buf[1 + hl..1 + hl + n].to_vec();
            buf.drain(..1 + hl + n);
            return Some((first, body));
        }
        let mut c = [0u8; 1024];
        let k = r.read(&mut c).await.ok()?;
        if k == 0 {
            return None;
        }
        buf.extend_from_slice(&c[..k]);
    }
}

async fn next_publish(got: &mut mpsc::UnboundedReceiver<(u8, Vec<u8>)>) -> (String, String) {
    loop {
        let (first, body) = tokio::time::timeout(Duration::from_secs(5), got.recv()).await.unwrap().unwrap();
        if first >> 4 == 3 {
            let Packet::Publish { topic, payload, .. } = packet::parse(first, &body).unwrap() else { unreachable!() };
            return (topic, String::from_utf8(payload).unwrap());
        }
    }
}

fn server_parts() -> (Arc<station::Db>, Arc<station::Station>, Arc<crate::links::Links>) {
    let db = Arc::new(station::Db::memory());
    let station = station::Station::new(db.clone(), None, vec![], engine::Options::default());
    let links = crate::links::Links::new(crate::links::Bases::default(), db.clone(), watch::channel(false).1);
    (db, station, links)
}

async fn until(w: &mut watch::Receiver<pb::MqttState>, ok: impl Fn(&pb::MqttState) -> bool) -> pb::MqttState {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            {
                let s = w.borrow_and_update();
                if ok(&s) {
                    return s.clone();
                }
            }
            w.changed().await.unwrap();
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the state never came: {:?}", w.borrow()))
}

#[tokio::test]
async fn talks_to_a_broker() {
    let (addr, mut got, send) = broker(0).await;
    let (db, station, links) = server_parts();
    let m = Mqtt::new(db);
    m.start(station, links);
    let c = Config {
        enabled: true,
        host: "127.0.0.1".into(),
        port: addr.port(),
        user: "op".into(),
        subs: vec![Sub { topic: "rotator/pos".into(), display: true }, Sub { topic: "shack/#".into(), display: false }],
        buttons: vec![Button { label: "CW".into(), topic: "rotator/cmd".into(), payload: "CW".into() }],
        sub_cw_transmit: true,
        ..cfg()
    };
    m.set_config(c, Some("pw".into()));
    // CONNECT with the user and password; then the subscriptions.
    let (first, body) = got.recv().await.unwrap();
    assert_eq!(first, 0x10);
    assert!(body.ends_with(&[0, 2, b'o', b'p', 0, 2, b'p', b'w']));
    let (first, body) = got.recv().await.unwrap();
    assert_eq!(first, 0x82);
    assert!(String::from_utf8_lossy(&body).contains("hl2trx/cw/transmit"));
    let mut w = m.subscribe();
    until(&mut w, |s| s.connected).await;
    // A displayed topic: its value shown, and in the log.
    send.send(packet::publish("rotator/pos", b"240", false)).unwrap();
    send.send(packet::publish("shack/temp", b"21", true)).unwrap();
    let s = until(&mut w, |s| s.log.len() >= 2).await;
    assert_eq!(
        s.displays.iter().map(|d| (d.topic.as_str(), d.value.as_str())).collect::<Vec<_>>(),
        [("rotator/pos", "240")]
    );
    assert_eq!(s.log[1].topic, "shack/temp");
    // A button.
    m.button(0).unwrap();
    assert_eq!(next_publish(&mut got).await, ("rotator/cmd".into(), "CW".into()));
    assert!(m.button(5).is_err());
    // CW with no radio: refused, said.
    send.send(packet::publish("hl2trx/cw/transmit", b"CQ", false)).unwrap();
    let (t, p) = next_publish(&mut got).await;
    assert_eq!(t, "hl2trx/cw/result");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&p).unwrap()["why"], "no radio is in use");
    // A decode: once, however many pages give it.
    let c = crate::report::Cycle {
        mode: "FT8".into(),
        dial_hz: 14_074_000.0,
        period_ms: 15_000,
        ft: vec![crate::report::FtHeard {
            snr: -3,
            dt: 0.1,
            freq: 1500.0,
            message: "CQ K1ABC FN42".into(),
            low_confidence: false,
            ap: 0,
        }],
        wspr: vec![],
    };
    m.decodes(&c, false);
    m.decodes(&c, false);
    let (t, p) = next_publish(&mut got).await;
    assert_eq!(t, "hl2trx/decode");
    assert!(p.contains("CQ K1ABC FN42"));
    // (the second was the same decode: the next thing published is the button's)
    m.button(0).unwrap();
    assert_eq!(next_publish(&mut got).await.0, "rotator/cmd");
}

#[tokio::test]
async fn a_refusal_is_said() {
    let (addr, _got, _send) = broker(4).await;
    let (db, station, links) = server_parts();
    let m = Mqtt::new(db);
    m.start(station, links);
    m.set_config(Config { enabled: true, host: "127.0.0.1".into(), port: addr.port(), ..cfg() }, None);
    let mut w = m.subscribe();
    let s = until(&mut w, |s| s.status.contains("refused")).await;
    assert!(!s.connected && s.status.starts_with("the broker refused the user name or password"), "{s:?}");
    m.set_config(Config { enabled: false, ..m.config() }, None);
    until(&mut w, |s| s.status == "off").await;
}
