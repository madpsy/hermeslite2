//! A pretend radio for other crates' tests: the real transmitter, sending to a port on this computer that answers as
//! the gateware does and keeps what it's sent. Nothing here finds, opens or reaches a real radio.

use std::net::{Ipv4Addr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::time::{Duration, Instant};

use hl2::hls1::{Hls1, TxState};
use hl2::proto;
use num_complex::Complex32;
use parking_lot::{Mutex, MutexGuard};

use crate::tx::{Tx, TxCmd};

/// The ports it answers on (a radio's own: 1024 its stream, 1025 its commands): one pretend radio at a time.
static PORTS: Mutex<()> = Mutex::new(());

/// One burst as it was sent: its samples as on the air (48 kHz, 1 = full scale), and when its last came.
#[derive(Clone, Default)]
pub struct Burst {
    pub number: u16,
    pub iq: Vec<Complex32>,
    pub first: Option<Instant>,
    pub last: Option<Instant>,
}

pub struct FakeRadio {
    pub tx: Arc<Tx>,
    bursts: Arc<Mutex<Vec<Burst>>>,
    /// Faults it reports (non-zero: it has dropped the burst, as the gateware does on a trip).
    pub faults: Arc<AtomicU16>,
    gone: Arc<AtomicBool>,
    _ports: MutexGuard<'static, ()>,
}

impl FakeRadio {
    /// Waits for the last one's ports (another test's, in this program or another).
    pub fn start() -> FakeRadio {
        let ports = PORTS.lock();
        let end = Instant::now() + Duration::from_secs(60);
        let (data, cmd) = loop {
            match (UdpSocket::bind("127.0.0.1:1024"), UdpSocket::bind("127.0.0.1:1025")) {
                (Ok(d), Ok(c)) => break (d, c),
                _ if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
                _ => panic!("ports 1024 and 1025 aren't free for the pretend radio"),
            }
        };
        let stream = hl2::io::Stream::new(Ipv4Addr::LOCALHOST).unwrap();
        let (wtx, wrx) = crossbeam_channel::unbounded();
        let (htx, hrx) = crossbeam_channel::unbounded();
        let gate: Arc<crate::KeyGate> = Default::default();
        let (tx, _thread) = crate::tx::start(
            stream.sender().unwrap(),
            wtx,
            gate.clone(),
            hrx,
            Default::default(),
            Default::default(),
            0.0,
            Default::default(),
            Default::default(),
            Default::default(),
            "pretend".into(),
            true,
        )
        .unwrap();
        let (bursts, faults, gone): (Arc<Mutex<Vec<Burst>>>, Arc<AtomicU16>, Arc<AtomicBool>) = Default::default();
        // Its command thread: every write taken, each "on" acknowledged 5 ms after it.
        let g = gone.clone();
        std::thread::spawn(move || {
            let mut seen = u32::MAX;
            while !g.load(Ordering::SeqCst) {
                let e = gate.epoch.load(Ordering::SeqCst);
                if e != seen {
                    seen = e;
                    std::thread::sleep(Duration::from_millis(5));
                    gate.acked.store(e.wrapping_add(1), Ordering::SeqCst);
                }
                while wrx.try_recv().is_ok() {}
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let (b, f, g) = (bursts.clone(), faults.clone(), gone.clone());
        data.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        std::thread::spawn(move || {
            let (_cmd, _stream) = (cmd, stream);
            let mut buf = [0u8; 2048];
            let (mut burst, mut keyed, mut next) = (0u16, false, Instant::now());
            while !g.load(Ordering::SeqCst) {
                let mut got = false;
                if let Ok(n) = data.recv(&mut buf)
                    && n >= 24
                    && &buf[..4] == b"HLT1"
                {
                    let d = &buf[..n];
                    burst = u16::from_le_bytes([d[22], d[23]]);
                    keyed = d[18] & (proto::hlt1::LAST | proto::hlt1::ABORT) == 0;
                    got = true;
                    let mut all = b.lock();
                    if all.last().is_none_or(|x| x.number != burst) {
                        all.push(Burst { number: burst, first: Some(Instant::now()), ..Burst::default() });
                    }
                    let x = all.last_mut().unwrap();
                    x.last = Some(Instant::now());
                    // (the radio's I/Q is the other way round from the air's)
                    let v = |k: usize| i16::from_le_bytes([d[k], d[k + 1]]) as f32 / 32_767.0;
                    let ns = (u16::from_le_bytes([d[20], d[21]]) as usize).min((n - 24) / 4);
                    x.iq.extend((0..ns).map(|k| Complex32::new(v(24 + 4 * k), -v(26 + 4 * k))));
                }
                if got || Instant::now() >= next {
                    next = Instant::now() + Duration::from_millis(100);
                    let faults = f.load(Ordering::SeqCst);
                    let h = Hls1 {
                        seq: 0,
                        burst,
                        fifo: 1_440,
                        state: if keyed && faults == 0 { TxState::Keyed } else { TxState::Idle },
                        atu: 0,
                        faults,
                        tick_now: 0,
                        key_on_tick: 0,
                        key_off_tick: 0,
                        fwd: 0,
                        rev: 2,
                        temp: 1_005, // 30 °C
                        current: 0,
                        zero_filled: 0,
                        late: 0,
                        inputs: 0,
                    };
                    if htx.send(h).is_err() {
                        return;
                    }
                }
            }
        });
        FakeRadio { tx: Arc::new(tx), bursts, faults, gone, _ports: ports }
    }

    /// What it has been sent, a burst each over.
    pub fn bursts(&self) -> Vec<Burst> {
        self.bursts.lock().clone()
    }
}

impl Drop for FakeRadio {
    fn drop(&mut self) {
        let _ = self.tx.cmd.send(TxCmd::Stop);
        self.gone.store(true, Ordering::SeqCst);
        // (its ports are free once its threads have seen it)
        std::thread::sleep(Duration::from_millis(50));
    }
}
