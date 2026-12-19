use super::*;
use engine::so2r::{Seat, Shared};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const R1: &str = "00:1c:c0:a2:13:dd";
const R2: &str = "00:1c:c0:a2:22:ee";

fn on() -> Config {
    Config { enabled: true, radio1: R1.into(), radio2: R2.into(), otrsp: true }
}

fn so2r(addr: Option<SocketAddr>) -> (Arc<So2r>, Arc<Shared>) {
    let board = Arc::new(Shared::new());
    let s = So2r::new(Arc::new(station::Db::memory()), board.clone(), addr);
    (s, board)
}

#[test]
fn settings_are_cleaned_and_on_only_with_two_radios() {
    let c = Config { radio1: " 00-1C-C0-A2-13-DD ".into(), ..on() }.clean().unwrap();
    assert_eq!(c.radio1, R1);
    assert!(Config { radio2: String::new(), ..on() }.clean().unwrap_err().contains("choose radio 1 and radio 2"));
    assert!(Config { radio2: R1.into(), ..on() }.clean().unwrap_err().contains("two radios"));
    assert!(Config { radio1: "vk3".into(), ..on() }.clean().is_err());
    // off, a radio may be left unchosen
    assert!(Config { enabled: false, radio2: String::new(), ..on() }.clean().is_ok());
    assert_eq!((on().seat(R1), on().seat(R2), on().seat("00:00:00:00:00:01")), (1, 2, 0));
    assert_eq!(Config { enabled: false, ..on() }.seat(R1), 0, "off: no seats");
    assert!(!Config::default().on() && Config::default().otrsp);
}

#[test]
fn each_page_is_told_its_own_radio_s_part() {
    let mut v = View { cfg: on(), tx_focus: 2, rx: RxFocus::Rx1S, transmitting: 1, ..Default::default() };
    v.radios[0] = Radio { name: "HL2 .67".into(), id: Some(7), held: true };
    v.radios[1] = Radio { name: "HL2 .70".into(), id: Some(9), held: false };
    let p1 = v.to_pb(Some(7));
    assert_eq!((p1.me, p1.mute, p1.pan, p1.tx_focus, p1.transmitting, p1.rx.as_str()), (1, false, -1.0, 2, 1, "RX1S"));
    let p2 = v.to_pb(Some(9));
    assert_eq!((p2.me, p2.mute, p2.pan), (2, false, 1.0));
    v.rx = RxFocus::Rx1;
    assert_eq!((v.to_pb(Some(7)).pan, v.to_pb(Some(7)).mute, v.to_pb(Some(9)).mute), (0.0, false, true));
    let other = v.to_pb(Some(3));
    assert_eq!((other.me, other.mute, other.radio1.as_str(), other.radio2_held), (0, false, "HL2 .67", false));
    assert_eq!(v.to_pb(None).me, 0);
    v.cfg.enabled = false;
    let off = v.to_pb(Some(7));
    assert_eq!((off.enabled, off.me, off.mute), (false, 0, false), "off: nothing placed");
}

#[tokio::test]
async fn focus_from_the_panel_refused_while_off_or_the_other_transmits() {
    let (s, board) = so2r(None);
    assert!(s.set_tx(2).unwrap_err().contains("isn't on"));
    assert!(s.set_rx(RxFocus::Rx2).is_err());
    s.set_config(on());
    assert!(board.get().on);
    let (a, b) = (Seat::on(board.clone()), Seat::on(board.clone()));
    a.set(1);
    b.set(2);
    assert_eq!(a.claim(), None, "radio 1 has the focus: transmits");
    assert_eq!(s.set_tx(2).unwrap_err(), "not while radio 1 is transmitting");
    assert_eq!(s.subscribe().borrow().tx_focus, 1);
    assert_eq!(s.subscribe().borrow().transmitting, 1, "the pages told who's transmitting");
    a.release();
    s.set_tx(2).unwrap();
    s.set_rx(RxFocus::Rx2R).unwrap();
    let v = s.subscribe().borrow().clone();
    assert_eq!((v.tx_focus, v.rx, v.transmitting), (2, RxFocus::Rx2R, 0));
    assert!(a.claim().unwrap().contains("radio 2 has the TX focus"));
    // kept in the database
    assert!(s.db.setting("so2r").unwrap().contains(R2));
    s.set_config(Config::default());
    assert!(!board.get().on);
    assert_eq!(a.claim(), None, "off: radio 1 as before");
}

/// A contest program's end of an OTRSP connection: sends a burst, reads what comes back (until `want` bytes or a
/// quiet moment).
async fn say<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(c: &mut S, burst: &str, want: usize) -> String {
    c.write_all(burst.as_bytes()).await.unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 256];
    while got.len() < want {
        match tokio::time::timeout(Duration::from_millis(500), c.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => got.extend_from_slice(&buf[..n]),
            _ => break,
        }
    }
    String::from_utf8(got).unwrap()
}

#[tokio::test]
async fn a_contest_program_sets_and_reads_the_focus() {
    let (s, board) = so2r(None);
    s.set_config(on());
    let (prog, ours) = tokio::io::duplex(4096);
    let serve =
        tokio::spawn(s.clone().serve(ours, "127.0.0.1:5000".parse().unwrap(), s.generation.load(Ordering::SeqCst)));
    let mut prog = prog;
    assert_eq!(say(&mut prog, "?NAME\r", 11).await, "NAMEhl2trx\r");
    assert_eq!(say(&mut prog, "TX2\r?TX\rRX1S\r?RX\r", 9).await, "TX2\rRX1S\r");
    assert_eq!((board.get().focus, *s.rx.lock()), (2, RxFocus::Rx1S));
    // radio 2 transmitting: TX1 refused, ?TX says so
    let r2 = Seat::on(board.clone());
    r2.set(2);
    assert_eq!(r2.claim(), None);
    assert_eq!(say(&mut prog, "TX1\r?TX\r", 4).await, "TX2\r");
    r2.release();
    assert_eq!(say(&mut prog, "TX1\r?TX\r", 4).await, "TX1\r");
    // unknown queries echoed, unknown commands ignored
    assert_eq!(say(&mut prog, "?\rAUX104\r?AUX1\r", 8).await, "?\r?AUX1\r");
    assert_eq!(s.subscribe().borrow().clients, 1);
    // SO2R turned off: focus queries echoed; then the connection is closed (the settings changed)
    s.set_config(Config { enabled: false, ..on() });
    let t0 = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(3), serve).await.expect("closed").unwrap();
    assert!(t0.elapsed() < Duration::from_secs(3));
    assert_eq!(s.subscribe().borrow().clients, 0);
}

#[tokio::test]
async fn otrsp_listens_only_while_so2r_is_on() {
    let addr = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap() };
    let (s, _board) = so2r(Some(addr));
    tokio::spawn(s.clone().listen());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(tokio::net::TcpStream::connect(addr).await.is_err(), "off: not listening");
    s.set_config(on());
    let mut c = None;
    for _ in 0..40 {
        if let Ok(x) = tokio::net::TcpStream::connect(addr).await {
            c = Some(x);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut c = c.expect("listening once on");
    assert_eq!(say(&mut c, "RX2\r?RX\r?TX\r", 8).await, "RX2\rTX1\r");
    assert!(s.subscribe().borrow().otrsp);
    // eight at most
    let mut more = vec![];
    for _ in 0..7 {
        more.push(tokio::net::TcpStream::connect(addr).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.subscribe().borrow().clients, 8);
    let mut ninth = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut buf = [0u8; 8];
    let n = tokio::time::timeout(Duration::from_secs(2), ninth.read(&mut buf)).await.unwrap().unwrap_or(0);
    assert_eq!(n, 0, "the ninth closed at once");
    // OTRSP switched off: the connections and the port closed
    s.set_config(Config { otrsp: false, ..on() });
    let n = tokio::time::timeout(Duration::from_secs(3), c.read(&mut buf)).await.unwrap().unwrap_or(0);
    assert_eq!(n, 0);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(tokio::net::TcpStream::connect(addr).await.is_err(), "not listening");
    assert!(!s.subscribe().borrow().otrsp);
}
