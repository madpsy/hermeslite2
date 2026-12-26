//! Packet's server side: the queues and the channel by a clock of the tests' own and a transmitter that does as it's
//! told; the KISS port by real connections; and from a program to the air and back with the engine's own transmitter
//! into a pretend radio (never a real one).

use super::*;
use std::sync::atomic::AtomicU64;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// A transmitter that takes what it's given and does what the test says with it.
#[derive(Default)]
struct TestAir {
    busy: Mutex<Option<String>>,
    limit: Mutex<f64>,
    asked: Mutex<Vec<Asked>>,
    stopped: Mutex<Vec<u32>>,
    refuse: Mutex<Option<String>>,
}

struct Asked {
    req: DataReq,
    to: mpsc::UnboundedSender<DataStatus>,
}

impl Air for TestAir {
    fn busy(&self) -> Option<String> {
        self.busy.lock().clone()
    }
    fn limit_s(&self) -> f64 {
        *self.limit.lock()
    }
    fn send(&self, _user: &str, r: DataReq) -> Result<mpsc::UnboundedReceiver<DataStatus>, String> {
        if let Some(e) = self.refuse.lock().clone() {
            return Err(e);
        }
        let (to, rx) = mpsc::unbounded_channel();
        self.asked.lock().push(Asked { req: r, to });
        Ok(rx)
    }
    fn stop(&self, id: u32) {
        self.stopped.lock().push(id);
    }
}

impl TestAir {
    /// The last transmission asked for is now in `state`.
    fn tell(&self, state: DataState, reason: &str) {
        let a = self.asked.lock();
        let a = a.last().unwrap();
        let st = DataStatus {
            id: a.req.id,
            state,
            reason: reason.into(),
            start: None,
            end: None,
            label: a.req.label.clone(),
        };
        let _ = a.to.send(st);
    }
    /// Pull up to `secs` of its audio: how much came.
    fn pull(&self, secs: f64) -> f64 {
        let s = self.asked.lock().last().unwrap().req.stream.clone().unwrap();
        let mut s = s.0.lock();
        let mut b = [0f32; 960];
        let mut n = 0;
        while (n as f64) < secs * 48_000.0 {
            let k = s.fill(&mut b);
            n += k;
            if k < b.len() {
                break;
            }
        }
        n as f64 / 48_000.0
    }
    fn count(&self) -> usize {
        self.asked.lock().len()
    }
    fn id(&self) -> u32 {
        self.asked.lock().last().unwrap().req.id
    }
}

struct Bench {
    p: Arc<Packet>,
    air: Arc<TestAir>,
    /// The page's reports.
    to: Reports,
    rx: mpsc::Receiver<pb::PacketTx>,
    t: Instant,
}

const PAGE: u64 = 1;

fn message(receiver_id: u32, modem: &str) -> pb::PacketModem {
    pb::PacketModem {
        receiver_id,
        on: true,
        modem: modem.into(),
        audio_hz: 1_700.0,
        dial_mhz: 14_105_000_000,
        emission: pb::packet_modem::Emission::Usb as i32,
        level_db: 0.0,
        txdelay_ms: 100,
        txtail_ms: 20,
        slottime_ms: 100,
        persist: 128,
        fx25: 1,
        source: format!("Packet on {}", ["A", "B", "C", "D"][(receiver_id as usize + 1) & 3]),
        ..Default::default()
    }
}

/// `n` bytes that no other frame has.
fn frame(n: usize) -> Vec<u8> {
    static K: AtomicU32 = AtomicU32::new(1);
    let k = K.fetch_add(1, Ordering::Relaxed);
    (0..n as u32).map(|i| (i.wrapping_mul(37) ^ k.wrapping_mul(101) ^ (k >> 8)) as u8).collect()
}

impl Bench {
    fn new() -> Bench {
        let (to, rx) = mpsc::channel(REPORTS);
        let mut p = Packet::idle(None, "aa", Arc::new(station::Db::memory()));
        // (the persistence's draw: none)
        Arc::get_mut(&mut p).unwrap().draw = Box::new(|| 0.0);
        let air = Arc::new(TestAir::default());
        *air.limit.lock() = 60.0;
        Bench { p, air, to, rx, t: Instant::now() }
    }

    fn air(&self) -> Arc<dyn Air> {
        self.air.clone()
    }

    fn modem(&self, client: u64, m: pb::PacketModem) -> Result<(), String> {
        self.p.modem(client, &m, "Anna", &self.air(), true, &self.to, self.t)
    }

    fn send(&self, receiver_id: u32, id: u32, frame: &[u8]) {
        self.p.send(PAGE, pb::PacketSend { receiver_id, id, frame: frame.to_vec() }, self.t).unwrap();
        while self.p.measure() {}
    }

    /// `ms` go by, the channel (of `receivers`) as said each half second.
    fn run(&mut self, ms: u64, busy: bool, receivers: &[u32]) {
        for k in 0..ms / 10 {
            if k % 50 == 0 {
                receivers.iter().for_each(|&r| self.p.busy(PAGE, r, busy, self.t));
            }
            while self.p.measure() {}
            self.p.step(self.t);
            self.t += TICK;
        }
    }

    /// The reports since last asked: (the page's id, or minus the server's number for a program's; the state).
    fn reports(&mut self) -> Vec<(i64, State, String, u32)> {
        std::iter::from_fn(|| self.rx.try_recv().ok())
            .map(|r| {
                let id = if r.id > 0 { r.id as i64 } else { -(r.seq as i64) };
                // (what a report is of, when it's the first of its frame)
                assert!(!r.frame.is_empty() || !matches!(r.state(), State::Queued));
                assert!(r.frame.is_empty() || matches!(r.state(), State::Queued | State::Dropped));
                assert!(r.utc_ns > 0);
                (id, r.state(), r.reason, r.waiting)
            })
            .collect()
    }

    fn states(&mut self) -> Vec<(i64, State)> {
        self.reports().into_iter().map(|r| (r.0, r.1)).collect()
    }
}

use State::{Dropped, OnAir, Queued, Sent};

#[test]
fn a_frame_waits_for_the_channel_and_is_followed_to_its_end() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    b.send(3, 7, &frame(40));
    assert_eq!(b.reports(), [(7, Queued, String::new(), 1)]);
    // In use: it waits, however long.
    b.run(10_000, true, &[3]);
    assert_eq!(b.air.count(), 0);
    // Clear: after the slot time, not before.
    b.run(90, false, &[3]);
    assert_eq!(b.air.count(), 0);
    b.run(200, false, &[3]);
    assert_eq!(b.air.count(), 1);
    {
        let a = b.air.asked.lock();
        let r = &a[0].req;
        assert_eq!(
            (r.freq_hz, r.emission, r.mode.as_str(), r.label.as_str()),
            (14.105e6, Emission::Usb, "Packet", "Packet on A")
        );
        // (1700 ± 800, and room for the filter)
        assert_eq!((r.low_hz, r.high_hz), (750.0, 2_650.0));
        assert!(r.at > Instant::now() - Duration::from_secs(1) && r.at >= b.t - Duration::from_millis(200));
    }
    b.air.tell(DataState::Queued, "");
    b.air.tell(DataState::Armed, "");
    b.run(50, false, &[3]);
    assert!(b.reports().is_empty());
    b.air.tell(DataState::OnAir, "");
    b.run(50, false, &[3]);
    assert_eq!(b.reports(), [(7, OnAir, String::new(), 0)]);
    // (its tail still to go: sent once its last sample is off the air)
    b.air.asked.lock()[0].req.stream.as_ref().unwrap().0.lock().set_lag(4_800);
    let took = b.air.pull(100.0);
    assert!((0.39..0.6).contains(&took), "{took} s");
    b.air.tell(DataState::Done, "data sent");
    b.run(20, false, &[3]);
    assert_eq!(b.states(), [(7, Sent)]);
    let text = b.air.asked.lock()[0].req.stream.as_ref().unwrap().0.lock().text();
    assert!(!text.is_empty());
    // Nothing more: nothing sent.
    b.run(2_000, false, &[3]);
    assert_eq!(b.air.count(), 1);
    assert!(b.reports().is_empty());
}

#[test]
fn nothing_is_sent_blind() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    b.send(3, 1, &frame(20));
    // Never heard of the channel.
    for _ in 0..500 {
        b.p.step(b.t);
        b.t += TICK;
    }
    assert_eq!(b.air.count(), 0);
    // Heard it was clear, 3 s ago.
    b.p.busy(PAGE, 3, false, b.t - access::STALE);
    for _ in 0..500 {
        b.p.step(b.t);
        b.t += TICK;
    }
    assert_eq!(b.air.count(), 0);
    // A modem not the page's says nothing of this one's.
    b.p.busy(2, 3, false, b.t);
    b.p.busy(PAGE, 4, false, b.t);
    b.p.step(b.t);
    b.run(1_000, false, &[3]);
    assert_eq!(b.air.count(), 1);
}

#[test]
fn what_waits_goes_together_and_what_comes_joins_it() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    let f: Vec<Vec<u8>> = (0..5).map(|_| frame(60)).collect();
    b.run(500, true, &[3]);
    b.send(3, 1, &f[0]);
    b.send(3, 2, &f[1]);
    b.run(400, false, &[3]);
    assert_eq!(b.air.count(), 1);
    b.air.tell(DataState::OnAir, "");
    b.air.asked.lock()[0].req.stream.as_ref().unwrap().0.lock().set_lag(0);
    b.run(10, false, &[3]);
    // (60 bytes at 1200: 0.4 s each and a bit, after the 0.1 s of delay)
    b.air.pull(0.3);
    b.send(3, 3, &f[2]);
    b.run(20, false, &[3]);
    assert_eq!(
        b.reports().into_iter().map(|r| (r.0, r.1, r.3)).collect::<Vec<_>>(),
        [(1, Queued, 1), (2, Queued, 2), (1, OnAir, 1), (3, Queued, 1)]
    );
    // The first off the air: said, and the second's start, as it goes.
    b.air.pull(0.4);
    b.run(20, false, &[3]);
    assert_eq!(b.states(), [(1, Sent), (2, OnAir)]);
    b.air.pull(0.42);
    b.run(20, false, &[3]);
    assert_eq!(b.states(), [(2, Sent), (3, OnAir)]);
    // To the end: one transmission for the three.
    let whole = b.air.pull(10.0);
    assert!(whole < 0.5, "{whole}");
    // One that comes as its tail goes waits for the next.
    b.send(3, 4, &f[3]);
    b.run(20, false, &[3]);
    b.air.tell(DataState::Done, "data sent");
    b.run(10, false, &[3]);
    assert_eq!(b.states(), [(4, Queued), (3, Sent)]);
    b.run(80, false, &[3]);
    assert_eq!(b.air.count(), 1, "it waits for the channel, as any");
    b.run(300, false, &[3]);
    assert_eq!(b.air.count(), 2);
}

#[test]
fn a_queue_too_long_for_one_transmission_goes_in_several() {
    let mut b = Bench::new();
    // (time for 4 s: 2 s in hand under 6)
    *b.air.limit.lock() = 6.0;
    b.modem(PAGE, message(3, "afsk300")).unwrap();
    b.run(100, true, &[3]);
    // 30 bytes at 300: 0.9 s; ten of them, and one that could never go.
    for id in 1..=10 {
        b.send(3, id, &frame(30));
    }
    b.send(3, 11, &frame(200));
    b.send(3, 12, &frame(30));
    let r = b.reports();
    let long = r.iter().find(|r| r.1 == Dropped).unwrap();
    assert!(long.0 == 11 && long.2.contains("over the transmit time-out (6 s)"), "{long:?}");
    let mut sent = Vec::new();
    for over in 1..=4 {
        b.run(400, false, &[3]);
        assert_eq!(b.air.count(), over, "{sent:?}");
        b.air.tell(DataState::OnAir, "");
        b.run(20, false, &[3]);
        // (what's left would join it if there were time, all along it)
        let mut took = 0.0;
        loop {
            let k = b.air.pull(0.1);
            took += k;
            b.run(20, false, &[3]);
            if k < 0.1 {
                break;
            }
        }
        assert!(took <= 4.05, "{took} s in one transmission");
        b.air.tell(DataState::Done, "data sent");
        b.run(10, false, &[3]);
        sent.extend(b.states().into_iter().filter(|r| r.1 == Sent).map(|r| r.0));
        if sent.len() == 11 {
            break;
        }
    }
    assert_eq!(sent, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12], "each once, in order");
}

#[test]
fn a_frame_after_a_change_waits_for_the_next() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    b.send(3, 1, &frame(60));
    b.run(400, false, &[3]);
    b.air.tell(DataState::OnAir, "");
    b.run(20, false, &[3]);
    // The dial moves under it: the frame that comes now is for the new frequency.
    b.modem(PAGE, pb::PacketModem { dial_mhz: 7_050_000_000, ..message(3, "afsk1200") }).unwrap();
    b.send(3, 2, &frame(60));
    b.run(20, false, &[3]);
    assert!(b.air.pull(10.0) < 0.7, "it joined it");
    b.air.tell(DataState::Done, "");
    b.run(400, false, &[3]);
    assert_eq!(b.air.count(), 2);
    assert_eq!(b.air.asked.lock()[1].req.freq_hz, 7.05e6);
    b.air.tell(DataState::OnAir, "");
    b.air.pull(10.0);
    b.air.tell(DataState::Done, "");
    b.run(20, false, &[3]);
    // The time-out shortened after a frame was measured: said, not cut in the middle.
    b.states();
    b.send(3, 3, &frame(600));
    *b.air.limit.lock() = 5.0;
    b.send(3, 4, &frame(20));
    b.run(400, false, &[3]);
    let r = b.reports();
    assert!(r.iter().any(|r| r.0 == 3 && r.1 == Dropped && r.2.contains("time-out (5 s)")), "{r:?}");
    assert_eq!(b.air.count(), 3);
    assert!(b.air.pull(10.0) < 0.6);
}

#[test]
fn it_waits_for_the_transmitter_and_goes_after() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    b.send(3, 1, &frame(20));
    b.send(3, 2, &frame(20));
    // Something else transmits: nothing asked for.
    *b.air.busy.lock() = Some("the transmitter is in use".into());
    b.run(5_000, false, &[3]);
    assert_eq!(b.air.count(), 0);
    *b.air.busy.lock() = None;
    // (a slot's wait after it, as after any)
    b.run(90, false, &[3]);
    assert_eq!(b.air.count(), 0);
    b.run(200, false, &[3]);
    assert_eq!(b.air.count(), 1);
    b.states();
    // Beaten to it, each way it can be: kept, in order, and asked for again.
    for (n, (state, why)) in [
        (DataState::Refused, engine::tx::DATA_BUSY),
        (DataState::Refused, engine::tx::DATA_OTHER),
        (DataState::Cancelled, engine::tx::DATA_REPLACED),
        (DataState::Cancelled, engine::tx::DATA_OPERATOR),
    ]
    .into_iter()
    .enumerate()
    {
        b.air.tell(state, why);
        b.run(20, false, &[3]);
        assert!(b.states().is_empty(), "{why}");
        b.run(400, false, &[3]);
        assert_eq!(b.air.count(), n + 2, "{why}");
    }
    // Refused for what it is: said, and dropped.
    b.air.tell(DataState::Refused, "14.1050–14.1070 MHz is outside the bands allowed here");
    b.run(1_000, false, &[3]);
    let r = b.reports();
    assert!(r.len() == 2 && r.iter().all(|r| r.1 == Dropped && r.2.contains("outside the bands")), "{r:?}");
    assert_eq!(b.air.count(), 5);
    // Not even asked for.
    *b.air.refuse.lock() = Some("no page of the session has its transmitter open".into());
    b.send(3, 3, &frame(20));
    b.run(1_000, false, &[3]);
    assert!(b.reports()[1].2.contains("no page"));
}

#[test]
fn a_transmission_cut_off_says_what_went() {
    for (state, why) in
        [(DataState::Cancelled, engine::tx::DATA_OPERATOR), (DataState::Failed, "radio: reflected power")]
    {
        let mut b = Bench::new();
        b.modem(PAGE, message(3, "afsk1200")).unwrap();
        (1..=3).for_each(|id| b.send(3, id, &frame(60)));
        b.run(400, false, &[3]);
        b.air.tell(DataState::Armed, "");
        b.air.tell(DataState::OnAir, "");
        // (the transmitter has it 100 ms ahead of the air: what it has isn't sent until it's out)
        b.air.asked.lock()[0].req.stream.as_ref().unwrap().0.lock().set_lag(4_800);
        b.air.pull(0.98);
        b.run(20, false, &[3]);
        assert_eq!(b.states()[3..], [(1, OnAir), (1, Sent), (2, OnAir)]);
        b.send(3, 4, &frame(60));
        b.run(10, false, &[3]);
        *b.air.busy.lock() = Some("held".into());
        b.air.tell(state, why);
        b.run(20, false, &[3]);
        let r = b.reports();
        // (the fourth had joined it)
        assert_eq!(
            r.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(),
            [(4, Queued), (2, Dropped), (3, Dropped), (4, Dropped)]
        );
        assert!(r[1..].iter().all(|r| r.2 == why));
    }
}

#[test]
fn a_transmission_whose_end_never_comes_is_let_go() {
    let mut b = Bench::new();
    *b.air.limit.lock() = 10.0;
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    b.send(3, 1, &frame(20));
    b.run(400, false, &[3]);
    b.run(75_000, false, &[3]);
    assert_eq!(*b.air.stopped.lock(), [b.air.id()]);
    assert_eq!(b.states(), [(1, Queued), (1, Dropped)]);
    // The radio gone (its events' other end dropped): at once.
    b.send(3, 2, &frame(20));
    b.run(400, false, &[3]);
    b.air.asked.lock().clear();
    b.run(20, false, &[3]);
    assert_eq!(b.reports()[1], (2, Dropped, "the radio has gone".into(), 0));
}

#[test]
fn one_decoder_transmits_and_the_page_says_which() {
    let mut b = Bench::new();
    let who = |b: &Bench, client| {
        let s = b.p.status(client, b.p.kiss.watch().borrow().clone());
        (s.modem, s.receiver_id)
    };
    assert_eq!(who(&b, PAGE), (String::new(), None));
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    assert_eq!(who(&b, PAGE), ("Packet on A".into(), Some(3)));
    assert_eq!(who(&b, 2), ("Packet on A".into(), None));
    b.run(100, true, &[3]);
    b.send(3, 1, &frame(20));
    // Another of its decoders chosen: what waited was for the first's frequency, and goes. Its modem is what's sent with.
    b.modem(PAGE, message(4, "bpsk300")).unwrap();
    assert_eq!(who(&b, PAGE), ("Packet on B".into(), Some(4)));
    assert_eq!(b.reports()[1], (1, Dropped, "Packet on B transmits now".into(), 0));
    let late = pb::PacketSend { receiver_id: 3, id: 2, frame: vec![1] };
    assert_eq!(b.p.send(PAGE, late, b.t).unwrap_err(), "another decoder transmits");
    // (nor does the first's word on its channel count, nor its closing)
    b.p.modem_off(PAGE, 3);
    b.send(4, 3, &frame(20));
    b.run(1_000, false, &[3]);
    assert_eq!(b.air.count(), 0);
    b.run(400, false, &[4]);
    assert_eq!(b.air.count(), 1);
    let sent = |b: &Bench| b.air.asked.lock().last().map(|a| (a.req.label.clone(), a.req.high_hz));
    assert_eq!(sent(&b), Some(("Packet on B".into(), 1_700.0 + 312.5 + 150.0)));
    // Chosen while the other is on the air: that one is stopped, and nothing starts till it's off.
    b.air.tell(DataState::OnAir, "");
    b.run(50, false, &[4]);
    b.reports();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    assert_eq!(*b.air.stopped.lock(), [b.air.id()]);
    assert_eq!(b.reports(), [(3, Dropped, "Packet on A transmits now".into(), 0)]);
    b.send(3, 4, &frame(20));
    b.run(1_000, false, &[3]);
    assert_eq!(b.air.count(), 1);
    b.air.tell(DataState::Cancelled, "cancelled");
    b.run(1_000, false, &[3]);
    assert_eq!(b.air.count(), 2);
}

#[test]
fn another_pages_decoder_transmits_only_once_chosen_there() {
    let b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    // (a page that opens the same station, or comes back, has one too: the first keeps it)
    assert_eq!(b.modem(2, message(3, "afsk300")).unwrap_err(), "Packet on A transmits, in another page");
    let whose = |b: &Bench| b.p.inner.lock().modem.as_ref().map(|m| (m.client, m.receiver));
    assert_eq!(whose(&b), Some((PAGE, 3)));
    let mut told = b.p.kiss.watch();
    told.borrow_and_update();
    b.modem(2, pb::PacketModem { take: true, ..message(3, "afsk300") }).unwrap();
    assert_eq!(whose(&b), Some((2, 3)));
    // (both pages are told, though it's called the same)
    assert!(told.has_changed().unwrap());
    // The first's changes don't take it back, nor does its going end the other's.
    assert!(b.modem(PAGE, message(3, "bpsk300")).is_err());
    b.p.gone(PAGE);
    assert_eq!(whose(&b), Some((2, 3)));
    b.p.gone(2);
    assert_eq!(whose(&b), None);
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    assert_eq!(whose(&b), Some((PAGE, 3)));
}

#[test]
fn its_bands_drive_goes_with_it() {
    let mut b = Bench::new();
    let with = |drive4, drive_db| pb::PacketModem { drive4, drive_db, ..message(3, "afsk1200") };
    for (m, want) in [
        (with(None, None), None),
        (with(Some(9), Some(-3.5)), Some((9, -3.5))),
        (with(Some(99), Some(7.0)), Some((15, 0.0))),
    ] {
        b.modem(PAGE, m).unwrap();
        b.send(3, 1, &frame(20));
        b.run(600, false, &[3]);
        assert_eq!(b.air.asked.lock().last().unwrap().req.drive, want);
        b.air.tell(DataState::Done, "");
        b.run(20, false, &[3]);
    }
    assert_eq!(b.air.count(), 3);
}

#[test]
fn cancelled_closed_or_let_go_nothing_goes_on() {
    for way in 0..4 {
        let mut b = Bench::new();
        b.modem(PAGE, message(3, "afsk1200")).unwrap();
        b.send(3, 1, &frame(60));
        b.run(400, false, &[3]);
        b.air.tell(DataState::OnAir, "");
        b.air.pull(0.2);
        b.run(20, false, &[3]);
        // (one that doesn't fit in it: it waits)
        *b.air.limit.lock() = 2.0;
        b.p.send(PAGE, pb::PacketSend { receiver_id: 3, id: 2, frame: frame(60) }, b.t).unwrap();
        b.states();
        let why = match way {
            0 => {
                b.p.cancel(PAGE, 3);
                "cancelled"
            }
            1 => {
                b.p.modem_off(PAGE, 3);
                "the decoder was closed, or no longer transmits"
            }
            2 => {
                b.p.gone(PAGE);
                "the radio was let go"
            }
            _ => {
                b.p.can_transmit(PAGE, false);
                RECEIVE_ONLY
            }
        };
        assert_eq!(*b.air.stopped.lock(), [b.air.id()], "{why}");
        b.air.tell(DataState::Cancelled, "asked");
        b.run(20, false, &[3]);
        let r = b.reports();
        let mut ids: Vec<i64> = r.iter().map(|r| r.0).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2], "each said once: {r:?}");
        assert!(r.iter().all(|r| r.1 == Dropped), "{r:?}");
        assert!(r.iter().all(|r| r.2 == why), "{r:?}");
        b.run(2_000, false, &[3]);
        assert_eq!(b.air.count(), 1);
        if way == 3 {
            b.send(3, 3, &frame(20));
            assert_eq!(b.reports(), [(3, Dropped, RECEIVE_ONLY.into(), 0)]);
            b.p.can_transmit(PAGE, true);
        } else if way > 0 {
            assert!(b.p.idle_now());
            b.modem(PAGE, message(3, "afsk1200")).unwrap();
        }
        *b.air.limit.lock() = 60.0;
        b.send(3, 4, &frame(20));
        b.run(400, false, &[3]);
        assert_eq!(b.air.count(), 2, "it goes on after");
    }
}

#[test]
fn too_many_too_old_and_what_a_modem_cant_carry() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    for id in 1..=MAX_WAITING as u32 + 2 {
        b.p.send(PAGE, pb::PacketSend { receiver_id: 3, id, frame: vec![1; 20] }, b.t).unwrap();
    }
    let r = b.reports();
    assert!(r[..MAX_WAITING].iter().all(|r| r.1 == Queued));
    assert_eq!(r[MAX_WAITING..], [(257, Dropped, FULL.into(), 256), (258, Dropped, FULL.into(), 256)]);
    // (another decoder's, chosen instead: a queue of its own)
    b.modem(PAGE, message(4, "afsk1200")).unwrap();
    assert!(b.states().iter().all(|r| r.1 == Dropped));
    b.send(4, 300, &frame(19));
    assert_eq!(b.states(), [(300, Queued)]);
    b.p.cancel(PAGE, 3);
    b.states();
    // Never clear: given up in the end.
    b.run(299_000, true, &[3, 4]);
    assert!(b.states().is_empty());
    b.run(2_000, true, &[3, 4]);
    assert_eq!(b.reports(), [(300, Dropped, "waited 5 minutes (the channel in use)".into(), 0)]);
    // Not a frame; and one the modem has no room for.
    for (id, f) in [(1, vec![]), (2, vec![0; MAX_FRAME + 1])] {
        b.p.send(PAGE, pb::PacketSend { receiver_id: 4, id, frame: f }, b.t).unwrap();
        let r = b.rx.try_recv().unwrap();
        assert_eq!((r.id, r.state()), (id, Dropped));
    }
    assert!(b.p.send(PAGE, pb::PacketSend { receiver_id: 4, id: 0, frame: vec![1] }, b.t).is_err());
    // A page that takes none of its reports doesn't hold anything up.
    for id in 1..=3 * REPORTS as u32 {
        b.p.send(PAGE, pb::PacketSend { receiver_id: 4, id, frame: vec![1; 20] }, b.t).unwrap();
    }
}

#[test]
fn a_modems_settings_as_the_page_gives_them() {
    let ok = |f: &dyn Fn(&mut pb::PacketModem)| {
        let mut m = message(3, "afsk1200");
        f(&mut m);
        ModemSet::from_pb(&m)
    };
    assert_eq!(ok(&|_| {}).unwrap().freq_hz, 14.105e6);
    assert!(ok(&|m| m.modem = "afsk9999".into()).unwrap_err().contains("afsk9999"));
    assert!(ok(&|m| m.emission = 9).is_err());
    assert!(ok(&|m| m.audio_hz = f32::NAN).is_err());
    assert!(ok(&|m| m.audio_hz = 20.0).is_err());
    // G3RUH: FM only, whatever its middle's set to.
    assert!(ok(&|m| m.modem = "ruh9600".into()).unwrap_err().contains("FM only"));
    let fm = pb::packet_modem::Emission::Fm as i32;
    let r = ok(&|m| (m.modem, m.emission, m.audio_hz) = ("ruh9600".into(), fm, 0.0)).unwrap();
    assert_eq!(r.emission, Emission::Fm { deviation_hz: 2_400.0 });
    assert_eq!(ok(&|m| m.emission = fm).unwrap().emission, Emission::Fm { deviation_hz: 3_000.0 });
    // Out of range: brought in.
    let w = ok(&|m| {
        (m.level_db, m.persist, m.txdelay_ms, m.slottime_ms, m.ardop_mode, m.hi_tone_db, m.il2p, m.fx25) =
            (7.0, 0, u32::MAX, u32::MAX, 99, 99, 9, 9);
        m.source = "x".repeat(500);
    })
    .unwrap();
    assert_eq!((w.level_db, w.persist, w.tx.txdelay_ms, w.slot_ms), (0.0, 1, 5_000, 10_000));
    assert_eq!((w.tx.ardop_mode, w.tx.hi_tone_db, w.source.len()), (12, 20, 40));
    assert_eq!((w.tx.il2p, w.tx.fx25), (packet::Il2p::Only, packet::Fx25::Both));
    assert_eq!(ok(&|m| m.level_db = f32::NAN).unwrap().level_db, -40.0);
}

// The signal.

/// The interpolator: flat over every modem's band, its images out of the way, the same delay throughout.
#[test]
fn the_interpolator_is_flat_and_clean() {
    let at = |x: &[f32], hz: f64| {
        let w = std::f64::consts::TAU * hz / 48_000.0;
        let (a, b) = x.iter().enumerate().fold((0f64, 0f64), |(a, b), (i, &v)| {
            (a + v as f64 * (w * i as f64).cos(), b - v as f64 * (w * i as f64).sin())
        });
        num_complex::Complex64::new(a, b) * 2.0 / x.len() as f64
    };
    let mut worst = (0f64, -200f64);
    for hz in [100.0, 300.0, 1_000.0, 1_700.0, 2_500.0, 3_400.0, 4_000.0, 4_500.0] {
        let mut u = nr::Resampler::new(4, 1, stream::SIDE, 12_000.0, stream::CUT_HZ, stream::BETA);
        let x: Vec<f32> =
            (0..14_000).map(|i| (std::f64::consts::TAU * hz * i as f64 / 12_000.0).sin() as f32).collect();
        let mut y = Vec::new();
        x.chunks(131).for_each(|b| u.process(b, &mut y));
        // (a second of it, whole cycles)
        let y = &y[2_000..50_000];
        let g = at(y, hz);
        worst.0 = worst.0.max((20.0 * g.norm().log10()).abs());
        for image in [12_000.0 - hz, 12_000.0 + hz, 24_000.0 - hz] {
            worst.1 = worst.1.max(20.0 * at(y, image).norm().log10());
        }
        // (the phase of a sine 2,000 − 96 samples in: −90°, less the delay)
        let turn = std::f64::consts::TAU * hz * (2_000.0 - 4.0 * stream::SIDE as f64) / 48_000.0;
        let off = (g * num_complex::Complex64::from_polar(1.0, std::f64::consts::FRAC_PI_2 - turn)).arg();
        assert!(off.abs() < 0.002, "{hz} Hz: {off} rad");
    }
    println!("the interpolator: within {:.4} dB to 4.5 kHz, images at {:.1} dB", worst.0, worst.1);
    assert!(worst.0 < 0.01 && worst.1 < -70.0, "{worst:?}");
}

/// Every modem's signal through its interpolator and the transmitter's chain, set as `plan` says: nothing for the ALC
/// to cut, no clamp, and what's outside its band gone.
#[test]
fn each_modem_goes_through_the_chain_whole() {
    for m in packet::Modem::ALL {
        for ardop in if m == packet::Modem::Ardop { (0..13).collect() } else { vec![0] } {
            let hz = m.fixed_hz().unwrap_or(1_700.0);
            let set = packet::tx::Settings { ardop_mode: ardop, hz, ..packet::tx::Settings::new(m) };
            // (the same bytes every time, whatever ran before: how far the wave goes over depends on them. ARDOP packet's
            // narrowest modes carry 202)
            let mut k = 1u32;
            let f: Vec<u8> = std::iter::repeat_with(|| {
                k = k.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (k >> 16) as u8
            })
            .take(if m == packet::Modem::Ardop { 200 } else { 300 })
            .collect();
            let emission = if m.fm_only() { Emission::Fm { deviation_hz: 2_400.0 } } else { Emission::Usb };
            let plan = stream::plan(&set, emission);
            let mut o = Outgoing::new(set);
            o.sent_on(emission);
            let secs = stream::seconds(&set, &f).unwrap();
            for _ in 0..2 {
                o.push(&f, secs).unwrap();
            }
            let est = o.length_s();
            let mut b = [0f32; 960];
            let mut x = Vec::new();
            loop {
                let n = o.fill(&mut b);
                x.extend_from_slice(&b[..n]);
                if n < b.len() {
                    break;
                }
            }
            let took = x.len() as f64 / 48_000.0;
            assert!(took <= est + 0.05 && took > est * 0.6, "{m:?}: {took:.2} s, told {est:.2}");
            assert_eq!(o.made(), 2);
            let peak = x.iter().fold(0f32, |a, v| a.max(v.abs()));
            let mean = (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
            println!("{:<18} peak {peak:.3}, crest {:.1} dB", m.name(), 20.0 * (peak / mean).log10());
            // (FM's modulator would clip it over 1; a sideband's filter comes before anything that would)
            let most = if matches!(emission, Emission::Fm { .. }) { 1.0 } else { 1.04 };
            assert!(peak <= most, "{m:?} {ardop}: peak {peak}");
            // Set as the engine sets it for this envelope.
            if matches!(emission, Emission::Fm { .. }) {
                continue;
            }
            let p = dsp::tx::TxParams {
                low_hz: plan.low_hz,
                high_hz: plan.high_hz,
                constant_envelope: true,
                ..dsp::tx::TxParams::data(dsp::tx::TxMode::DigU)
            };
            let mut c = dsp::tx::TxChain::new(p);
            let (mut z, mut alc, mut clamps) = (Vec::new(), 0f32, 0);
            x.resize(x.len().next_multiple_of(960) + 9_600, 0.0);
            for b in x.as_chunks::<960>().0 {
                let b: Vec<f32> = b.iter().map(|v| v * 0.501).collect();
                let m = c.process(&b, &mut z);
                (alc, clamps) = (alc.min(m.alc_db), clamps + m.clamps);
            }
            let out = z.iter().map(|v| v.norm()).fold(0f32, f32::max);
            // (its envelope's crest while it's on, away from its ends)
            let mid = &z[z.len() / 5..z.len() * 3 / 5];
            let mean = (mid.iter().map(|v| v.norm_sqr()).sum::<f32>() / mid.len() as f32).sqrt();
            let crest = 20.0 * (mid.iter().map(|v| v.norm()).fold(0f32, f32::max) / mean).log10();
            println!("{:<18} out {:.2} dBFS, envelope {crest:.1} dB, ALC {alc:.2} dB", m.name(), 20.0 * out.log10());
            assert!(clamps == 0 && alc > -0.1, "{m:?}: ALC {alc} dB, {clamps} clamps");
            assert!(plan.envelope == engine::tx::Envelope::Peaked && crest > 0.5, "{m:?}: envelope {crest} dB");
        }
    }
}

// The KISS port.

fn mac() -> String {
    static K: AtomicU64 = AtomicU64::new(1);
    format!("00:1c:c0:a2:00:{:02x}", K.fetch_add(1, Ordering::Relaxed))
}

/// A port nobody has (let go of, for the server to take).
fn free_port() -> SocketAddr {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap()
}

struct Net {
    b: Bench,
    addr: SocketAddr,
    stop: watch::Sender<bool>,
    db: Arc<station::Db>,
    mac: String,
}

impl Net {
    /// A radio's KISS on a port of this computer's, switched on; its transmissions the test's to step.
    async fn new(transmit: bool) -> Net {
        let (addr, mac, db) = (free_port(), mac(), Arc::new(station::Db::memory()));
        let (stop, stopping) = watch::channel(false);
        let mut b = Bench::new();
        let mut p = Packet::idle(Some(addr), &mac, db.clone());
        Arc::get_mut(&mut p).unwrap().draw = Box::new(|| 0.0);
        b.p = p;
        tokio::spawn(kiss::supervise(b.p.clone(), addr, stopping));
        b.modem(PAGE, message(3, "afsk1200")).unwrap();
        b.p.set_kiss(true, transmit).unwrap();
        let n = Net { b, addr, stop, db, mac };
        n.until(|s| s.listening).await;
        n
    }

    /// Wait for its status to be so.
    async fn until(&self, f: impl FnMut(&pb::KissStatus) -> bool) {
        let mut w = self.b.p.kiss.watch();
        tokio::time::timeout(Duration::from_secs(5), w.wait_for(f)).await.expect("in time").unwrap();
    }

    async fn program(&self) -> TcpStream {
        let was = self.b.p.kiss.watch().borrow().programs;
        let s = TcpStream::connect(self.addr).await.unwrap();
        self.until(|s| s.programs == was + 1).await;
        s
    }

    /// The reports, once `n` have come.
    async fn reports(&mut self, n: usize) -> Vec<pb::PacketTx> {
        let mut out = Vec::new();
        while out.len() < n {
            let r = tokio::time::timeout(Duration::from_secs(5), self.b.rx.recv()).await;
            out.push(r.unwrap_or_else(|_| panic!("{} of {n} reports: {out:?}", out.len())).unwrap());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        while let Ok(r) = self.b.rx.try_recv() {
            out.push(r);
        }
        out
    }

    /// Send all that waits, one transmission.
    fn transmit(&mut self) {
        while self.b.p.measure() {}
        let n = self.b.air.count();
        self.b.run(400, false, &[3]);
        assert_eq!(self.b.air.count(), n + 1);
        self.b.air.tell(DataState::OnAir, "");
        self.b.air.pull(100.0);
        self.b.air.tell(DataState::Done, "data sent");
        self.b.run(20, false, &[3]);
    }
}

async fn read(s: &mut TcpStream, n: usize) -> Vec<u8> {
    let mut b = vec![0; n];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut b)).await.expect("in time").unwrap();
    b
}

/// Nothing more comes, and it's still open.
async fn quiet(s: &mut TcpStream) {
    let mut b = [0; 64];
    let r = tokio::time::timeout(Duration::from_millis(150), s.read(&mut b)).await;
    assert!(r.is_err(), "{r:?}: {b:x?}");
}

/// It was closed by the server.
async fn closed(s: &mut TcpStream) {
    let mut b = [0; 4_096];
    let end = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout_at(end, s.read(&mut b)).await.expect("closed in time") {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

#[tokio::test]
async fn every_program_hears_every_frame_to_the_byte() {
    let n = Net::new(false).await;
    let (mut a, mut b) = (n.program().await, n.program().await);
    let hear = |receiver_id: u32, data: &[u8]| {
        let f = pb::PacketFrame { data: data.to_vec(), how: "F".into(), utc_ns: 1 };
        n.b.p.heard(PAGE, &pb::PacketHeard { receiver_id, frames: vec![f] })
    };
    hear(3, &[0x82, 0xc0, 0x01, 0xdb, 0xdc, 0xdd, 0xff]);
    hear(4, &[8]);
    hear(3, &[0x00, 0x7e]);
    // (one with nothing in it, and one from a decoder that isn't the one that transmits: nothing)
    hear(3, &[]);
    hear(9, &[1]);
    let want = [
        0xc0, 0x00, 0x82, 0xdb, 0xdc, 0x01, 0xdb, 0xdd, 0xdc, 0xdd, 0xff, 0xc0, //
        0xc0, 0x00, 0x00, 0x7e, 0xc0,
    ];
    for s in [&mut a, &mut b] {
        assert_eq!(read(s, want.len()).await, want);
        quiet(s).await;
    }
    let st = n.b.p.kiss.watch().borrow().clone();
    assert_eq!((st.programs, st.clients.len(), st.address), (2, 2, n.addr.to_string()));
    assert!(st.clients.contains(&a.local_addr().unwrap().to_string()));
    // One goes: the other carries on.
    drop(a);
    n.until(|s| s.programs == 1).await;
    hear(3, &[5]);
    assert_eq!(read(&mut b, 4).await, [0xc0, 0, 5, 0xc0]);
    let _ = n.stop.send(true);
    closed(&mut b).await;
}

#[tokio::test]
async fn a_programs_frames_however_theyre_written() {
    let mut n = Net::new(true).await;
    let mut a = n.program().await;
    let f = [[&[0xc0, 0xdb, 1, 2, 3][..], &frame(20)].concat(), frame(200), vec![0xdc; 16]];
    let wire: Vec<u8> = f.iter().flat_map(|f| packet::kiss::encode(0, 0, f)).collect();
    // A byte at a time; all at once; and in two with a pause within an escape.
    for b in &wire {
        a.write_all(&[*b]).await.unwrap();
    }
    a.write_all(&wire).await.unwrap();
    a.write_all(&wire[..3]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    a.write_all(&wire[3..]).await.unwrap();
    let r = n.reports(9).await;
    assert_eq!(r.len(), 9);
    for (k, r) in r.iter().enumerate() {
        assert_eq!((r.state(), r.id, &r.frame), (Queued, 0, &f[k % 3]));
        assert_eq!(r.program, a.local_addr().unwrap().to_string());
        assert_eq!(r.waiting as usize, k + 1);
    }
    let seqs: HashSet<u32> = r.iter().map(|r| r.seq).collect();
    assert_eq!(seqs.len(), 9);
    n.transmit();
    let r = n.reports(18).await;
    assert_eq!(r.iter().filter(|r| r.state() == Sent).count(), 9);
    // (data not to be acknowledged isn't)
    quiet(&mut a).await;
}

#[tokio::test]
async fn an_acknowledgement_goes_to_the_program_that_asked_once_its_sent() {
    let mut n = Net::new(true).await;
    let (mut a, mut b) = (n.program().await, n.program().await);
    // (two bytes that need escaping: the original sent them as they are, which ends the frame early)
    a.write_all(&packet::kiss::encode(0, 12, &[&[0xc0, 0xdb][..], &frame(30)].concat())).await.unwrap();
    n.reports(1).await;
    b.write_all(&packet::kiss::encode(0, 12, &[&[0x12, 0x34][..], &frame(30)].concat())).await.unwrap();
    n.reports(1).await;
    quiet(&mut a).await;
    // On the air: not yet either.
    while n.b.p.measure() {}
    n.b.run(400, false, &[3]);
    n.b.air.tell(DataState::OnAir, "");
    n.b.air.pull(100.0);
    n.b.run(50, false, &[3]);
    quiet(&mut a).await;
    n.b.air.tell(DataState::Done, "data sent");
    n.b.run(20, false, &[3]);
    assert_eq!(read(&mut a, 7).await, [0xc0, 0x0c, 0xdb, 0xdc, 0xdb, 0xdd, 0xc0]);
    assert_eq!(read(&mut b, 5).await, [0xc0, 0x0c, 0x12, 0x34, 0xc0]);
    quiet(&mut a).await;
    quiet(&mut b).await;
    // ...and the next.
    a.write_all(&packet::kiss::encode(0, 12, &[&[1, 2][..], &frame(30)].concat())).await.unwrap();
    n.b.states();
    n.reports(1).await;
    n.transmit();
    assert_eq!(read(&mut a, 5).await, [0xc0, 0x0c, 1, 2, 0xc0]);
    // Cut off before it had gone: none.
    a.write_all(&packet::kiss::encode(0, 12, &[&[3, 4][..], &frame(30)].concat())).await.unwrap();
    n.b.states();
    n.reports(1).await;
    while n.b.p.measure() {}
    n.b.run(400, false, &[3]);
    n.b.air.tell(DataState::OnAir, "");
    n.b.air.pull(0.1);
    n.b.air.tell(DataState::Failed, "radio: reflected power");
    n.b.run(20, false, &[3]);
    quiet(&mut a).await;
    // Gone before its frame was sent: sent all the same, and nothing breaks.
    a.write_all(&packet::kiss::encode(0, 12, &[&[5, 6][..], &frame(30)].concat())).await.unwrap();
    n.b.states();
    n.reports(1).await;
    drop(a);
    n.until(|s| s.programs == 1).await;
    n.transmit();
    assert!(n.b.states().iter().any(|r| r.1 == Sent));
}

#[tokio::test]
async fn what_isnt_for_us_does_nothing() {
    let mut n = Net::new(true).await;
    let mut a = n.program().await;
    // Settings without a value or for another port than 0, SetHardware, commands there aren't, exit KISS, frames for
    // other ports, empty ones, ACKMODE too short.
    let settings = (1..=5).flat_map(|c| [(0, c, &[][..]), (1, c, &[9]), (4, c, &[9])]);
    let others = (6..=11).chain(13..=15).map(|c| (0, c, &[1, 2, 3][..]));
    for (port, command, data) in settings.chain(others).chain([(15, 15, &[][..])]) {
        a.write_all(&packet::kiss::encode(port, command, data)).await.unwrap();
    }
    a.write_all(&[0xc0, 0xff, 0xc0]).await.unwrap();
    for port in 1..16 {
        a.write_all(&packet::kiss::encode(port, 0, &[1, 2, 3])).await.unwrap();
        a.write_all(&packet::kiss::encode(port, 12, &[1, 2, 3])).await.unwrap();
    }
    a.write_all(&[0xc0, 0xc0, 0xc0, 0x00, 0xc0, 0x0c, 0xc0, 0x0c, 1, 0xc0, 0x0c, 1, 2, 0xc0, 0xdb, 0xc0])
        .await
        .unwrap();
    // ...and the frame after them all is heard.
    a.write_all(&packet::kiss::encode(0, 0, &[9; 9])).await.unwrap();
    let r = n.reports(1).await;
    assert_eq!((r.len(), &r[0].frame), (1, &vec![9; 9]));
    quiet(&mut a).await;
    assert_eq!(n.b.p.kiss.watch().borrow().timing, None);
}

/// The paper's commands 1 to 5: what a program sets is used, in place of the page's, till it goes.
#[tokio::test]
async fn a_program_sets_the_timing() {
    let n = Net::new(true).await;
    let used = || {
        let g = n.b.p.inner.lock();
        let m = g.modem.as_ref().unwrap();
        (m.set.tx.txdelay_ms, m.set.persist, m.set.slot_ms, m.set.tx.txtail_ms, m.full_duplex)
    };
    let told = || n.b.p.kiss.watch().borrow().timing;
    let was = (100, 128, 100, 20, false);
    let (mut a, mut b) = (n.program().await, n.program().await);
    let all: Vec<u8> =
        [(1, 50), (2, 63), (3, 12), (4, 3), (5, 1)].iter().flat_map(|&(c, v)| [0xc0, c, v, 0xc0]).collect();
    assert_eq!(used(), was);
    a.write_all(&all).await.unwrap();
    n.until(|s| s.timing.is_some_and(|t| t.full_duplex.is_some())).await;
    assert_eq!(used(), (500, 63, 120, 30, true));
    let want = pb::KissTiming {
        txdelay_ms: Some(500),
        persist: Some(63),
        slottime_ms: Some(120),
        txtail_ms: Some(30),
        full_duplex: Some(true),
    };
    assert_eq!(told(), Some(want));
    // The page's settings changed meanwhile: kept, for when the program has gone; what a program hasn't set, used.
    let mut m = message(3, "afsk1200");
    (m.txdelay_ms, m.audio_hz) = (300, 1_500.0);
    n.b.modem(PAGE, m).unwrap();
    assert_eq!(used().0, 500);
    assert_eq!(n.b.p.inner.lock().modem.as_ref().map(|m| (m.page.tx.txdelay_ms, m.set.tx.hz)), Some((300, 1_500.0)));
    // Another program's too: the latest holds. The longest there is, and none at all.
    b.write_all(&[0xc0, 0x04, 255, 0xc0, 0x05, 0, 0xc0, 0x01, 0, 0xc0]).await.unwrap();
    n.until(|s| s.timing.is_some_and(|t| t.txdelay_ms == Some(0))).await;
    assert_eq!(used(), (0, 63, 120, 2_550, false));
    // Programs may only listen: the page's again, and nothing said to be set. Then they may, and what they set is back.
    n.b.p.set_kiss(true, false).unwrap();
    assert_eq!((used(), told()), ((300, 128, 100, 20, false), None));
    n.b.p.set_kiss(true, true).unwrap();
    assert_eq!(used(), (0, 63, 120, 2_550, false));
    // Another decoder chosen to transmit has what was set, too.
    n.b.modem(PAGE, message(5, "bpsk300")).unwrap();
    assert_eq!(used(), (0, 63, 120, 2_550, false));
    // They go, and what each had set with it.
    drop(b);
    n.until(|s| s.programs == 1).await;
    assert_eq!(used(), (100, 63, 120, 20, false));
    drop(a);
    n.until(|s| s.programs == 0).await;
    assert_eq!((used(), told()), (was, None));
}

/// ...and the transmission is so: its delay and tail, the wait before it, and full duplex's none.
#[tokio::test]
async fn what_a_program_sets_is_on_the_air() {
    let mut n = Net::new(true).await;
    let mut a = n.program().await;
    let f = frame(40);
    let data = packet::kiss::encode(0, 0, &f);
    // How long until it's sent for, ms, and how long it is, s.
    async fn over(n: &mut Net, a: &mut TcpStream, data: &[u8], busy: bool) -> (Option<u64>, f64) {
        n.b.run(100, true, &[3]);
        n.b.reports();
        a.write_all(data).await.unwrap();
        n.reports(1).await;
        let count = n.b.air.count();
        for t in 0..400 {
            n.b.run(10, busy, &[3]);
            if n.b.air.count() > count {
                n.b.air.tell(DataState::OnAir, "");
                let secs = n.b.air.pull(100.0);
                n.b.air.tell(DataState::Done, "data sent");
                n.b.run(20, true, &[3]);
                return (Some(t * 10), secs);
            }
        }
        n.b.p.cancel(PAGE, 3);
        (None, 0.0)
    }
    let set = |c: u8, v: u8| [0xc0, c, v, 0xc0];
    let (wait, secs) = over(&mut n, &mut a, &data, false).await;
    a.write_all(&[set(1, 60), set(4, 22)].concat()).await.unwrap();
    n.until(|s| s.timing.is_some_and(|t| t.txtail_ms.is_some())).await;
    let (_, longer) = over(&mut n, &mut a, &data, false).await;
    // (500 ms more before it and 200 after; the modem sends whole blocks of 43 ms)
    assert!((longer - secs - 0.7).abs() < 0.09, "{secs} s, then {longer}");
    a.write_all(&set(3, 100)).await.unwrap();
    n.until(|s| s.timing.is_some_and(|t| t.slottime_ms == Some(1_000))).await;
    let (slow, _) = over(&mut n, &mut a, &data, false).await;
    assert!(slow.unwrap() >= wait.unwrap() + 850, "{wait:?}, then {slow:?}");
    // On a channel in use, only with full duplex; and even so not when nothing's known of it (the page is gone).
    assert_eq!(over(&mut n, &mut a, &data, true).await.0, None);
    a.write_all(&[set(5, 1), set(3, 10)].concat()).await.unwrap();
    n.until(|s| s.timing.is_some_and(|t| t.slottime_ms == Some(100))).await;
    assert!(over(&mut n, &mut a, &data, true).await.0.is_some_and(|t| t < 400));
    a.write_all(&data).await.unwrap();
    n.reports(1).await;
    n.b.t += access::STALE;
    let count = n.b.air.count();
    n.b.run(3_000, true, &[]);
    assert_eq!(n.b.air.count(), count);
}

/// What comes before the first FEND is no frame, however it's cut, and sets nothing, though it would read as a setting.
#[tokio::test]
async fn before_the_first_fend() {
    let mut n = Net::new(true).await;
    let f = frame(50);
    let wire = packet::kiss::encode(0, 0, &f);
    for cut in [0, 1, 20, wire.len() - 2] {
        let mut a = n.program().await;
        a.write_all(&wire[1..1 + cut]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        // (and another, whole, in the same piece)
        a.write_all(&[&wire[1 + cut..], &wire].concat()).await.unwrap();
        let r = n.reports(1).await;
        assert!(r.len() == 1 && r[0].frame == f, "{cut}: {r:?}");
        drop(a);
        n.until(|s| s.programs == 0).await;
    }
    let mut a = n.program().await;
    a.write_all(&[&b"\x03\r\nKISS ON\r"[..], &wire].concat()).await.unwrap();
    assert_eq!(n.reports(1).await[0].frame, f);
    assert_eq!(n.b.p.kiss.watch().borrow().timing, None);
}

/// Junk of every kind, a lot of it: nothing breaks, the memory's bounded, and the port goes on.
#[tokio::test]
async fn junk_and_floods() {
    let mut n = Net::new(true).await;
    let mut a = n.program().await;
    let mut x = 1u32;
    let mut junk = vec![0xc0u8];
    junk.extend((0..300_000).map(|_| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        // (FENDs often enough for frames of every length)
        if x >> 24 < 6 { 0xc0 } else { (x >> 16) as u8 }
    }));
    a.write_all(&junk).await.unwrap();
    // A frame that never ends, a megabyte of it.
    a.write_all(&vec![0x55; 1 << 20]).await.unwrap();
    // Two thousand frames as fast as they go.
    let one = packet::kiss::encode(0, 0, &frame(100));
    let many: Vec<u8> = std::iter::once(0xc0).chain((0..2_000).flat_map(|_| one.clone())).collect();
    a.write_all(&many).await.unwrap();
    // (taken: the next thing is answered)
    n.b.p.heard(
        PAGE,
        &pb::PacketHeard { receiver_id: 3, frames: vec![pb::PacketFrame { data: vec![7], ..Default::default() }] },
    );
    assert_eq!(read(&mut a, 4).await, [0xc0, 0, 7, 0xc0]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let r = n.b.reports();
    assert!(n.b.p.inner.lock().modem.as_ref().unwrap().waiting.len() == MAX_WAITING, "{}", r.len());
    // (that it dropped the rest: said once)
    assert_eq!(r.iter().filter(|r| r.1 == Queued).count(), MAX_WAITING);
    assert_eq!(r.iter().filter(|r| r.1 == Dropped).map(|r| r.2.as_str()).collect::<Vec<_>>(), [FULL]);
    // ...and again once it has had room since.
    n.b.p.cancel(PAGE, 3);
    n.b.run(20, true, &[3]);
    n.b.reports();
    a.write_all(&many).await.unwrap();
    let r = n.reports(MAX_WAITING + 1).await;
    assert_eq!(r.iter().filter(|r| r.state() == Dropped).count(), 1);
}

#[tokio::test]
async fn programs_transmit_only_when_theyre_let() {
    let mut n = Net::new(false).await;
    let (mut a, mut b) = (n.program().await, n.program().await);
    for s in [&mut a, &mut b] {
        for _ in 0..3 {
            s.write_all(&packet::kiss::encode(0, 12, &[1, 2, 3, 4])).await.unwrap();
        }
    }
    // Dropped, said once for each program; nothing acknowledged.
    let r = n.reports(2).await;
    assert_eq!(r.len(), 2);
    assert!(r.iter().all(|r| r.state() == Dropped && r.reason == PROGRAMS_OFF && r.id == 0 && !r.program.is_empty()));
    quiet(&mut a).await;
    // The page's own go all the same.
    n.b.send(3, 1, &frame(20));
    n.transmit();
    assert_eq!(n.b.states(), [(1, Queued), (1, OnAir), (1, Sent)]);
    // Let: they go; and no more once they aren't, what waits dropped, what's on the air stopped.
    n.b.p.set_kiss(true, true).unwrap();
    a.write_all(&packet::kiss::encode(0, 0, &frame(60))).await.unwrap();
    n.reports(1).await;
    while n.b.p.measure() {}
    n.b.run(400, false, &[3]);
    n.b.air.tell(DataState::OnAir, "");
    n.b.air.pull(0.1);
    n.b.run(20, false, &[3]);
    *n.b.air.limit.lock() = 2.0;
    a.write_all(&packet::kiss::encode(0, 0, &frame(61))).await.unwrap();
    n.reports(2).await;
    n.b.p.set_kiss(true, false).unwrap();
    assert_eq!(*n.b.air.stopped.lock(), [n.b.air.id()]);
    n.b.air.tell(DataState::Cancelled, "asked");
    n.b.run(20, false, &[3]);
    let r = n.b.reports();
    assert!(r.len() == 2 && r.iter().all(|r| r.1 == Dropped && r.2 == PROGRAMS_OFF), "{r:?}");
    // (said again, now that it changed)
    a.write_all(&packet::kiss::encode(0, 0, &[1, 2])).await.unwrap();
    assert_eq!(n.reports(1).await[0].reason, PROGRAMS_OFF);
    // The switches are kept, under the radio's address.
    let kept = |k: &str| n.db.setting(&format!("kiss.{k}:{}", n.mac));
    assert_eq!((kept("on").as_deref(), kept("transmit").as_deref()), (Some("1"), Some("0")));
    let again = Packet::idle(Some(n.addr), &n.mac, n.db.clone());
    let st = again.kiss.watch().borrow().clone();
    assert!(st.on && !st.transmit && st.available && !st.listening);
    // (another radio's: off, until chosen)
    let other = Packet::idle(Some(n.addr), "bb", n.db.clone());
    let st = other.kiss.watch().borrow().clone();
    assert!(!st.on && !st.transmit);
    // Receive only: said once.
    n.b.p.set_kiss(true, true).unwrap();
    n.b.p.can_transmit(PAGE, false);
    a.write_all(&packet::kiss::encode(0, 0, &[1, 2]).repeat(3)).await.unwrap();
    let r = n.reports(1).await;
    assert_eq!((r.len(), r[0].reason.as_str()), (1, RECEIVE_ONLY));
}

#[tokio::test]
async fn a_program_that_doesnt_read_is_dropped_and_holds_no_one_up() {
    let n = Net::new(false).await;
    let (mut a, mut b) = (n.program().await, n.program().await);
    // The second reads nothing: some megabytes of frames, and it's gone; the first has had every one, in order.
    let frames = 6_000u32;
    let hear = |k: u32| {
        let mut d = vec![0x55u8; 1_000];
        d[..4].copy_from_slice(&(k | 0x01010101 << 1).to_le_bytes());
        n.b.p.heard(
            PAGE,
            &pb::PacketHeard { receiver_id: 3, frames: vec![pb::PacketFrame { data: d, ..Default::default() }] },
        );
    };
    let mut got = packet::kiss::Decoder::default();
    let mut count = 0;
    let mut buf = vec![0; 65_536];
    for k in 0..frames {
        hear(k);
        if k % 100 == 99 {
            while count <= k {
                let m = tokio::time::timeout(Duration::from_secs(5), a.read(&mut buf)).await.unwrap().unwrap();
                assert!(m > 0, "the one that reads was dropped");
                count += got.push(&buf[..m]).len() as u32;
            }
        }
    }
    assert_eq!(count, frames);
    n.until(|s| s.programs == 1).await;
    closed(&mut b).await;
    hear(1);
    assert!(a.read(&mut buf).await.unwrap() > 0);
}

#[tokio::test]
async fn no_more_than_eight_and_never_a_web_page() {
    let mut n = Net::new(true).await;
    let mut all = Vec::new();
    for _ in 0..kiss::MAX_CONNECTIONS {
        all.push(n.program().await);
    }
    let mut more = TcpStream::connect(n.addr).await.unwrap();
    closed(&mut more).await;
    // (one goes, another may come)
    all.pop();
    n.until(|s| s.programs == 7).await;
    let mut w = n.program().await;
    // A page's request, its body a frame to transmit; its first line in two pieces.
    w.write_all(b"PO").await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    let body = packet::kiss::encode(0, 0, &[1, 2, 3]);
    let _ = w.write_all(&[&b"ST / HTTP/1.1\r\nHost: x\r\n\r\n"[..], &body].concat()).await;
    closed(&mut w).await;
    n.until(|s| s.programs == 7).await;
    let mut w = n.program().await;
    let _ = w.write_all(&[&b"POST / HTTP/1.1\r\n\r\n"[..], &body].concat()).await;
    closed(&mut w).await;
    // Text with no KISS in it, for ever.
    n.until(|s| s.programs == 7).await;
    let mut w = n.program().await;
    let _ = w.write_all(&vec![b'x'; 10_000]).await;
    closed(&mut w).await;
    // What a program sends a TNC to put it in KISS first is no harm.
    n.until(|s| s.programs == 7).await;
    let mut w = n.program().await;
    w.write_all(&[&b"\x03\r\nKISS ON\rRESTART\r"[..], &body].concat()).await.unwrap();
    let r = n.reports(1).await;
    assert_eq!((r.len(), &r[0].frame), (1, &vec![1, 2, 3]));
}

#[tokio::test]
async fn the_programs_go_when_the_radio_changes_hands_and_the_port_with_its_switch() {
    let n = Net::new(false).await;
    n.b.p.kiss.held_by("Anna");
    let mut a = n.program().await;
    // The same user's page again (a reload): nothing.
    n.b.p.kiss.held_by("Anna");
    quiet(&mut a).await;
    n.b.p.kiss.held_by("Bob");
    closed(&mut a).await;
    n.until(|s| s.programs == 0).await;
    // The port is there still.
    let mut a = n.program().await;
    quiet(&mut a).await;
    n.b.p.set_kiss(false, false).unwrap();
    closed(&mut a).await;
    n.until(|s| !s.listening && !s.on && s.programs == 0).await;
    assert!(TcpStream::connect(n.addr).await.is_err());
    // On again: at once. In use by something else: said, and had when it's free.
    n.b.p.set_kiss(true, false).unwrap();
    n.until(|s| s.listening).await;
    n.b.p.set_kiss(false, false).unwrap();
    n.until(|s| !s.listening).await;
    let other = std::net::TcpListener::bind(n.addr).unwrap();
    n.b.p.set_kiss(true, false).unwrap();
    n.until(|s| !s.listening && s.error.contains("can't listen on")).await;
    n.b.p.set_kiss(false, false).unwrap();
    n.until(|s| s.error.is_empty()).await;
    drop(other);
    n.b.p.set_kiss(true, false).unwrap();
    n.until(|s| s.listening && s.error.is_empty()).await;
    // Its radio's address changed: kept there from now on.
    n.b.p.kiss.mac_moved("cc");
    n.b.p.set_kiss(true, true).unwrap();
    assert_eq!(n.db.setting("kiss.transmit:cc").as_deref(), Some("1"));
    // The server without a KISS port: can't be switched on.
    let none = Packet::idle(None, "dd", n.db.clone());
    assert!(none.set_kiss(true, true).unwrap_err().contains("--kiss off"));
    assert!(!none.kiss.watch().borrow().available);
    let _ = n.stop.send(true);
    n.until(|s| !s.listening).await;
}

// From a program to the air and back: the engine's transmitter, a pretend radio.

struct Pretend(Arc<Tx>);

impl HasTx for Pretend {
    fn tx(&self) -> &Tx {
        &self.0
    }
    fn long_key(&self) -> bool {
        true
    }
}

/// What an ordinary receiver, set as the transmitter was, hears of a burst: 12 kHz audio (48 kHz for the FM modems).
fn receive(z: &[num_complex::Complex32], emission: Emission, rate: u32) -> Vec<f32> {
    let audio: Vec<f32> = match emission {
        Emission::Usb | Emission::Lsb => z.iter().map(|v| v.re).collect(),
        Emission::Fm { deviation_hz } => {
            let k = std::f32::consts::TAU * deviation_hz / 48_000.0;
            z.windows(2).map(|w| (w[1] * w[0].conj()).arg() / k).collect()
        }
    };
    if rate == 48_000 {
        return audio;
    }
    let mut d = nr::Resampler::new(1, 4, 32, 48_000.0, 5_000.0, 8.0);
    let mut out = Vec::new();
    d.process(&audio, &mut out);
    out
}

/// The share of a burst's power above the carrier.
fn above(z: &[num_complex::Complex32]) -> f64 {
    // (the mean turn of the phase, weighted by the power: −½ to ½ of the rate)
    let (mut up, mut all) = (0f64, 0f64);
    let n = 4_096;
    for b in z.chunks_exact(n).skip(4) {
        for k in (0..n / 8).step_by(4) {
            for s in [1.0, -1.0] {
                let w = -s * std::f64::consts::TAU * k as f64 / n as f64;
                let v: num_complex::Complex64 = b
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        num_complex::Complex64::new(v.re as f64, v.im as f64)
                            // (a Hann window: no leaks across the carrier)
                            * num_complex::Complex64::from_polar(
                                (std::f64::consts::PI * i as f64 / n as f64).sin().powi(2),
                                w * i as f64,
                            )
                    })
                    .sum();
                all += v.norm_sqr();
                if s > 0.0 {
                    up += v.norm_sqr();
                }
            }
        }
    }
    up / all
}

struct Whole {
    radio: engine::fake::FakeRadio,
    p: Arc<Packet>,
    to: Reports,
    rx: mpsc::Receiver<pb::PacketTx>,
    air: Arc<dyn Air>,
    specs: Specs,
    addr: SocketAddr,
    _stop: watch::Sender<bool>,
}

impl Whole {
    async fn new() -> Whole {
        let radio = tokio::task::block_in_place(engine::fake::FakeRadio::start);
        let addr = free_port();
        let (stop, stopping) = watch::channel(false);
        let p = Packet::start(Some(addr), &mac(), Arc::new(station::Db::memory()), stopping);
        p.set_kiss(true, true).unwrap();
        let mut w = p.kiss.watch();
        w.wait_for(|s| s.listening).await.unwrap();
        drop(w);
        let specs = Specs::default();
        specs.set("Anna", 5, &TxSpec { freq_hz: 7.1e6, ..TxSpec::default() });
        let air: Arc<dyn Air> = Arc::new(RadioAir { radio: Arc::new(Pretend(radio.tx.clone())), specs: specs.clone() });
        let (to, rx) = mpsc::channel(REPORTS);
        Whole { radio, p, to, rx, air, specs, addr, _stop: stop }
    }

    fn modem(&self, m: pb::PacketModem) -> ModemSet {
        let s = ModemSet::from_pb(&m).unwrap();
        self.p.modem(PAGE, &m, "Anna", &self.air, true, &self.to, Instant::now()).unwrap();
        self.p.busy(PAGE, m.receiver_id, false, Instant::now());
        s
    }

    /// Reports until `n` frames are sent (the channel said to be clear all along).
    async fn until_sent(&mut self, receiver: u32, n: usize) -> Vec<pb::PacketTx> {
        let mut out: Vec<pb::PacketTx> = Vec::new();
        let end = Instant::now() + Duration::from_secs(40);
        while out.iter().filter(|r| r.state() == Sent).count() < n {
            assert!(Instant::now() < end, "{out:?}");
            self.p.busy(PAGE, receiver, false, Instant::now());
            if let Ok(Some(r)) = tokio::time::timeout(Duration::from_millis(200), self.rx.recv()).await {
                assert_ne!(r.state(), Dropped, "{}", r.reason);
                out.push(r);
            }
        }
        out
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn from_a_program_to_the_air_and_back() {
    use pb::packet_modem::Emission::{Fm, Lsb, Usb};
    let mut w = Whole::new().await;
    let mut a = TcpStream::connect(w.addr).await.unwrap();
    let mut overs = 0;
    for (modem, emission) in [
        ("afsk1200", Usb),
        ("afsk300", Lsb),
        ("bpsk1200", Usb),
        ("ardop", Usb),
        ("ardop", Lsb),
        ("afsk1200", Fm),
        ("ruh9600", Fm),
        ("ruh4800", Fm),
    ] {
        // (4PSK/500 for ARDOP packet: these frames fit it)
        let m = pb::PacketModem { emission: emission as i32, txdelay_ms: 250, ardop_mode: 2, ..message(3, modem) };
        let set = w.modem(m);
        // An AX.25 UI frame, "CQ" from M9PSY; one of every byte; and one in two halves.
        let mut ui: Vec<u8> = b"CQ    ".iter().map(|b| b << 1).collect();
        ui.push(0xe0);
        ui.extend(b"M9PSY ".iter().map(|b| b << 1));
        ui.extend([0x61, 0x03, 0xf0]);
        ui.extend(b"Hello from a program");
        let sent = [ui, (0..=255).collect::<Vec<u8>>()];
        a.write_all(&packet::kiss::encode(0, 0, &sent[0])).await.unwrap();
        let b = packet::kiss::encode(0, 12, &[&[0xab, 0xcd][..], &sent[1]].concat());
        a.write_all(&b[..100]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
        a.write_all(&b[100..]).await.unwrap();
        let r = w.until_sent(3, 2).await;
        assert_eq!(r.iter().filter(|r| r.state() == OnAir).count(), 2, "{r:?}");
        // Acknowledged, once it's over.
        assert_eq!(read(&mut a, 5).await, [0xc0, 0x0c, 0xab, 0xcd, 0xc0]);
        overs += 1;
        let bursts = w.radio.bursts();
        assert_eq!(bursts.len(), overs, "one transmission for both");
        let z = &bursts.last().unwrap().iq;
        // On the side it was asked for...
        match set.emission {
            Emission::Usb => assert!(above(z) > 0.9999, "{}", above(z)),
            Emission::Lsb => assert!(above(z) < 0.0001, "{}", above(z)),
            Emission::Fm { .. } => {}
        }
        // ...and heard, by the modem's own receiver.
        let mut rx = packet::rx::Receiver::new(packet::rx::Settings::new(set.tx.modem));
        rx.feed(&receive(z, set.emission, set.tx.modem.rate()));
        rx.feed(&[0.0; 4_096]);
        let heard: Vec<Vec<u8>> = rx.take().into_iter().map(|h| h.data).collect();
        assert_eq!(heard, sent, "{modem} {emission:?}");
        assert_eq!(w.radio.tx.status.lock().data.as_ref().unwrap().label, "Packet on A");
    }
    let t = Instant::now();
    while w.radio.tx.status.lock().freq_hz != 7.1e6 {
        assert!(t.elapsed() < Duration::from_secs(1), "the transmitter's own frequency isn't back");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_the_air_it_gives_way_joins_and_is_stopped() {
    let mut w = Whole::new().await;
    let (otx, mut log) = mpsc::unbounded_channel();
    w.radio.tx.overs.lock().push(otx);
    let send = |w: &Whole, id: u32, n: usize| {
        w.p.send(PAGE, pb::PacketSend { receiver_id: 3, id, frame: frame(n) }, Instant::now()).unwrap();
    };
    w.modem(message(3, "afsk1200"));
    // The operator talks: it waits, and goes after.
    let renew = |w: &Whole| w.radio.tx.cmd.send(TxCmd::Renew).unwrap();
    w.radio.tx.cmd.send(TxCmd::Ptt(true)).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    send(&w, 1, 60);
    for _ in 0..10 {
        renew(&w);
        w.p.busy(PAGE, 3, false, Instant::now());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(w.radio.tx.status.lock().ptt);
    assert_eq!(w.rx.try_recv().unwrap().state(), Queued);
    assert!(w.rx.try_recv().is_err(), "it went while the operator talked");
    w.radio.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
    // On the air: another joins it.
    loop {
        w.p.busy(PAGE, 3, false, Instant::now());
        let r = tokio::time::timeout(Duration::from_secs(5), w.rx.recv()).await.unwrap().unwrap();
        if r.state() == OnAir {
            break;
        }
    }
    let n = w.radio.bursts().len();
    send(&w, 2, 60);
    let r = w.until_sent(3, 2).await;
    assert_eq!(
        r.iter().map(|r| (r.id, r.state())).collect::<Vec<_>>(),
        [(2, Queued), (1, Sent), (2, OnAir), (2, Sent)]
    );
    assert_eq!(w.radio.bursts().len(), n, "the same transmission");
    // (the log: the operator's over, and one of packet with both)
    log.recv().await.unwrap();
    let o = log.recv().await.unwrap();
    assert_eq!((o.mode.as_str(), o.label.as_str(), o.cut), ("Packet", "Packet on A", false));
    assert_eq!(o.text.split(" | ").count(), 2, "{}", o.text);
    // Stopped by its page in the middle: off the air at once, the rest dropped.
    send(&w, 3, 250);
    send(&w, 4, 250);
    while w.rx.recv().await.unwrap().state() != OnAir {
        w.p.busy(PAGE, 3, false, Instant::now());
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = Instant::now();
    w.p.cancel(PAGE, 3);
    for id in [3, 4] {
        let r = tokio::time::timeout(Duration::from_secs(2), w.rx.recv()).await.unwrap().unwrap();
        assert_eq!((r.id, r.state(), r.reason.as_str()), (id, Dropped, CANCELLED));
    }
    assert!(t.elapsed() < Duration::from_millis(500), "{:?}", t.elapsed());
    // The page goes in the middle of one: stopped, and the radio is free.
    for way in 0..2 {
        w.modem(message(3, "afsk1200"));
        send(&w, 5, 250);
        while w.rx.recv().await.unwrap().state() != OnAir {
            w.p.busy(PAGE, 3, false, Instant::now());
        }
        let t = Instant::now();
        if way == 0 {
            w.p.gone(PAGE)
        } else {
            w.radio.tx.cmd.send(TxCmd::Ptt(true)).unwrap()
        }
        let r = w.rx.recv().await.unwrap();
        assert_eq!((r.id, r.state()), (5, Dropped));
        assert_eq!(r.reason, if way == 0 { "the radio was let go" } else { engine::tx::DATA_OPERATOR });
        while w.radio.tx.status.lock().data.as_ref().is_some_and(|d| !d.state.finished()) {
            assert!(t.elapsed() < Duration::from_secs(1));
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        w.radio.tx.cmd.send(TxCmd::Ptt(false)).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    // A radio that trips in the middle: said why.
    w.modem(message(3, "afsk1200"));
    send(&w, 6, 250);
    while w.rx.recv().await.unwrap().state() != OnAir {
        w.p.busy(PAGE, 3, false, Instant::now());
    }
    w.radio.faults.store(1 << 7, Ordering::SeqCst);
    let r = w.rx.recv().await.unwrap();
    assert_eq!((r.state(), r.reason.as_str()), (Dropped, "radio: reflected power"));
    // No page's transmitter settings: nothing goes out on someone else's.
    w.radio.faults.store(0, Ordering::SeqCst);
    w.radio.tx.cmd.send(TxCmd::Clear).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    w.specs.gone(5);
    send(&w, 7, 20);
    loop {
        w.p.busy(PAGE, 3, false, Instant::now());
        let r = tokio::time::timeout(Duration::from_secs(3), w.rx.recv()).await.unwrap().unwrap();
        if r.state() == Dropped {
            assert!(r.reason.contains("no page"), "{}", r.reason);
            break;
        }
    }
}

/// ARDOP packet is about 1500 Hz whatever centre the page gives: the transmitter's filter must be there too.
#[test]
fn ardops_filter_is_where_its_signal_is() {
    let m = |ardop_mode| pb::PacketModem { ardop_mode, ..message(1, "ardop") };
    for (mode, low, high) in [(0, 1_100.0, 1_900.0), (12, 100.0, 2_900.0)] {
        let p = stream::plan(&ModemSet::from_pb(&m(mode)).unwrap().tx, Emission::Usb);
        assert_eq!((p.low_hz, p.high_hz), (low, high));
    }
}

/// Whatever the data and the centre, no modem's wave goes over full scale between its samples.
#[test]
fn no_modem_goes_over_full_scale() {
    std::thread::scope(|t| {
        for m in packet::Modem::ALL {
            t.spawn(move || {
                for k in 0..16 {
                    let hz = m.fixed_hz().unwrap_or([1_700.0, 1_500.0, 1_000.0, 2_200.0][k % 4]);
                    let set = packet::tx::Settings { hz, ardop_mode: k as u8 % 13, ..packet::tx::Settings::new(m) };
                    let mut o = Outgoing::new(set);
                    o.push(&frame(200), 1.0).unwrap();
                    let mut b = [0f32; 4_800];
                    let mut n = b.len();
                    while n == b.len() {
                        n = o.fill(&mut b);
                        let top = b[..n].iter().fold(0f32, |a, v| a.max(v.abs()));
                        assert!(top <= 1.0, "{m:?} at {hz} Hz: {top}");
                    }
                }
            });
        }
    });
}

/// How high a modem's envelope goes on a sideband, out of the transmitter's chain, and the most its ALC took, dB: of
/// `frames` frames of many lengths, each at one of four centres, their highest in order.
fn heights(m: packet::Modem, ardop_mode: u8, frames: usize) -> (Vec<f32>, f32) {
    let (mut all, mut alc) = (Vec::new(), 0f32);
    let new = packet::tx::Settings::new(m);
    // (a wide one's band has to be on its own side of the carrier, and within the audio)
    let wide = stream::plan(&new, Emission::Usb).high_hz - new.hz > 900.0;
    let at = if wide { [1_700.0, 1_500.0, 1_600.0, 1_800.0] } else { [1_700.0, 1_500.0, 850.0, 2_200.0] };
    for k in 0..frames {
        let hz = m.fixed_hz().unwrap_or(at[k % 4]);
        let set = packet::tx::Settings { hz, ardop_mode, txdelay_ms: 50, ..new };
        let plan = stream::plan(&set, Emission::Usb);
        assert_eq!(plan.envelope, engine::tx::Envelope::Peaked);
        let mut o = Outgoing::new(set);
        o.sent_on(Emission::Usb);
        let mut r = k as u32 * 7_919 + 1;
        let f = std::iter::repeat_with(|| {
            r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (r >> 16) as u8
        });
        o.push(&f.take(20 + k * 37 % 180).collect::<Vec<_>>(), 1.0).unwrap();
        // (as the engine sets it for this envelope)
        let mut c = dsp::tx::TxChain::new(dsp::tx::TxParams {
            low_hz: plan.low_hz,
            high_hz: plan.high_hz,
            constant_envelope: true,
            ..dsp::tx::TxParams::data(dsp::tx::TxMode::DigU)
        });
        let (mut z, mut b, mut n, mut after, mut top) = (Vec::new(), [0f32; 960], 960, 0, 0f32);
        while after < 10 {
            b.fill(0.0);
            if n == b.len() {
                n = o.fill(&mut b);
            } else {
                after += 1;
            }
            b.iter_mut().for_each(|v| *v *= 0.501);
            z.clear();
            alc = alc.min(c.process(&b, &mut z).alc_db);
            top = z.iter().map(|v| v.norm()).fold(top, f32::max);
        }
        all.push(20.0 * top.log10());
    }
    all.sort_by(f32::total_cmp);
    (all, alc)
}

/// On a sideband every modem goes out as loud as it can, as FT8 does (its peaks at −0.5 dBFS): nothing for the ALC to cut.
#[test]
fn each_modem_is_as_loud_as_it_can_be() {
    // (the levels were set from 400)
    const FRAMES: usize = 40;
    let ardop = |m| if m == packet::Modem::Ardop { 13 } else { 1 };
    let sideband = packet::Modem::ALL.into_iter().filter(|m| !m.fm_only());
    let jobs: Vec<_> = sideband.flat_map(|m| (0..ardop(m)).map(move |a| (m, a))).collect();
    let next = AtomicU64::new(0);
    std::thread::scope(|t| {
        for _ in 0..8 {
            t.spawn(|| {
                while let Some(&(m, a)) = jobs.get(next.fetch_add(1, Ordering::Relaxed) as usize) {
                    let (all, alc) = heights(m, a, FRAMES);
                    let (mid, top) = (all[FRAMES / 2], all[FRAMES - 1]);
                    println!("{:<18} {a:>2}: most {mid:.2} dBFS, the highest {top:.2}, ALC {alc:.2} dB", m.name());
                    assert!(top < -0.1 && alc > -0.02, "{m:?} {a}: {top} dBFS, ALC {alc} dB");
                    assert!(mid > -1.3 && top > -0.8, "{m:?} {a}: {mid} and {top} dBFS");
                }
            });
        }
    });
}

#[test]
fn a_modem_that_cant_be_is_no_longer_what_it_was() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    b.run(100, true, &[3]);
    b.send(3, 1, &frame(20));
    let e = b.modem(PAGE, message(3, "ruh9600")).unwrap_err();
    assert_eq!(e, "G3RUH 9600 is sent in FM only");
    b.run(1_000, false, &[3]);
    assert_eq!(b.air.count(), 0);
    assert_eq!(b.reports()[1], (1, Dropped, e, 0));
    assert!(b.p.idle_now());
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    assert!(!b.p.idle_now());
}

#[test]
fn a_page_that_went_without_a_word_leaves_the_transmitter() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    // (just there, nothing said yet; and lately heard from: still its own)
    b.t += access::STALE;
    assert!(b.modem(2, message(3, "afsk1200")).is_err());
    b.run(100, false, &[3]);
    b.t += access::STALE / 2;
    assert!(b.modem(2, message(3, "afsk1200")).is_err());
    b.t += access::STALE;
    b.modem(2, message(3, "afsk1200")).unwrap();
    assert_eq!(b.p.inner.lock().modem.as_ref().map(|m| m.client), Some(2));
}

#[test]
fn stopped_as_it_ends_nothing_of_it_waits_for_another() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    b.send(3, 1, &frame(60));
    b.run(400, false, &[3]);
    b.air.tell(DataState::OnAir, "");
    b.run(20, false, &[3]);
    b.states();
    // Cancelled just as the transmitter is done with it.
    b.p.cancel(PAGE, 3);
    b.air.tell(DataState::Done, "data sent");
    b.run(1_000, false, &[3]);
    assert_eq!(b.reports(), [(1, Dropped, CANCELLED.into(), 0)]);
    assert_eq!(b.air.count(), 1);
}

#[test]
fn no_frame_of_a_programs_once_kiss_is_off() {
    let mut b = Bench::new();
    b.modem(PAGE, message(3, "afsk1200")).unwrap();
    // (switched off with "programs may transmit" left on; one still connected says one thing more)
    b.p.kiss.update(|s| (s.on, s.transmit) = (false, true));
    let (reply, _r) = mpsc::channel(8);
    b.p.program(&Program { conn: 1, addr: free_port(), reply }, frame(20), None, b.t);
    assert_eq!(b.reports().into_iter().map(|r| (r.1, r.2)).collect::<Vec<_>>(), [(Dropped, PROGRAMS_OFF.into())]);
    b.run(1_000, false, &[3]);
    assert_eq!(b.air.count(), 0);
}

/// What comes before a program's first FEND is no frame, whether it comes with the FEND or ahead of it.
#[tokio::test]
async fn whats_before_the_first_fend_is_no_frame() {
    let mut n = Net::new(true).await;
    // (NUL: port 0, data, were it one)
    let head = b"\0restart the TNC in KISS mode\r";
    let body = packet::kiss::encode(0, 0, &[7; 20]);
    let mut a = n.program().await;
    a.write_all(&[&head[..], &body].concat()).await.unwrap();
    let mut b = n.program().await;
    b.write_all(head).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    b.write_all(&body).await.unwrap();
    let r = n.reports(2).await;
    assert_eq!(r.iter().map(|r| r.frame.clone()).collect::<Vec<_>>(), [vec![7; 20], vec![7; 20]]);
}
