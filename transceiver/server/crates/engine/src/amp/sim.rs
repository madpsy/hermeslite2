//! Simulated amplifiers on a pseudo-terminal, each answering as its vendor's document says, with the real link
//! (`Amp`: its thread, the port, polling, band following, commands) on the other end.

use super::*;
use std::io::{Read, Write};
use std::sync::atomic::AtomicBool;

/// What a simulated amplifier is doing, shared with the test.
#[derive(Clone, Debug, Default)]
struct Sim {
    operate: bool,
    band: u32,
    fwd_w: u32,
    fault: String,
    /// Every command it was sent, as text (binary ones as hex).
    got: Vec<String>,
    /// Bytes it was sent that were upper-case letters (a KPA500's boot loader acts on them).
    upper: Vec<u8>,
}

type SimRef = Arc<Mutex<Sim>>;

/// Bytes one way, waited on.
#[derive(Default)]
struct Pipe {
    buf: Mutex<std::collections::VecDeque<u8>>,
    cv: parking_lot::Condvar,
}

impl Pipe {
    fn put(&self, b: &[u8]) {
        self.buf.lock().extend(b.iter().copied());
        self.cv.notify_all();
    }

    fn take(&self, out: &mut [u8], timeout: Duration) -> usize {
        let mut q = self.buf.lock();
        if q.is_empty() {
            self.cv.wait_for(&mut q, timeout);
        }
        let n = q.len().min(out.len());
        for (o, b) in out.iter_mut().zip(q.drain(..n)) {
            *o = b;
        }
        n
    }
}

/// Both ends' pipes and the speed the link set (and whether its DTR and RTS are raised).
#[derive(Default)]
struct Wire {
    to_amp: Pipe,
    from_amp: Pipe,
    baud: std::sync::atomic::AtomicU32,
    lines: AtomicBool,
}

/// The link's end: a serial port in memory.
struct FakePort {
    name: String,
    w: Arc<Wire>,
    timeout: Duration,
}

fn timed_out() -> std::io::Error {
    std::io::Error::new(ErrorKind::TimedOut, "timed out")
}

impl Read for FakePort {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        match self.w.from_amp.take(out, self.timeout) {
            0 => Err(timed_out()),
            n => Ok(n),
        }
    }
}

impl Write for FakePort {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.w.to_amp.put(b);
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl serialport::SerialPort for FakePort {
    fn name(&self) -> Option<String> {
        Some(self.name.clone())
    }
    fn baud_rate(&self) -> serialport::Result<u32> {
        Ok(self.w.baud.load(Ordering::SeqCst))
    }
    fn data_bits(&self) -> serialport::Result<serialport::DataBits> {
        Ok(serialport::DataBits::Eight)
    }
    fn flow_control(&self) -> serialport::Result<serialport::FlowControl> {
        Ok(serialport::FlowControl::None)
    }
    fn parity(&self) -> serialport::Result<serialport::Parity> {
        Ok(serialport::Parity::None)
    }
    fn stop_bits(&self) -> serialport::Result<serialport::StopBits> {
        Ok(serialport::StopBits::One)
    }
    fn timeout(&self) -> Duration {
        self.timeout
    }
    fn set_baud_rate(&mut self, baud: u32) -> serialport::Result<()> {
        self.w.baud.store(baud, Ordering::SeqCst);
        Ok(())
    }
    fn set_data_bits(&mut self, _: serialport::DataBits) -> serialport::Result<()> {
        Ok(())
    }
    fn set_flow_control(&mut self, _: serialport::FlowControl) -> serialport::Result<()> {
        Ok(())
    }
    fn set_parity(&mut self, _: serialport::Parity) -> serialport::Result<()> {
        Ok(())
    }
    fn set_stop_bits(&mut self, _: serialport::StopBits) -> serialport::Result<()> {
        Ok(())
    }
    fn set_timeout(&mut self, t: Duration) -> serialport::Result<()> {
        self.timeout = t;
        Ok(())
    }
    fn write_request_to_send(&mut self, on: bool) -> serialport::Result<()> {
        self.w.lines.store(on, Ordering::SeqCst);
        Ok(())
    }
    fn write_data_terminal_ready(&mut self, on: bool) -> serialport::Result<()> {
        self.w.lines.store(on, Ordering::SeqCst);
        Ok(())
    }
    fn read_clear_to_send(&mut self) -> serialport::Result<bool> {
        Ok(false)
    }
    fn read_data_set_ready(&mut self) -> serialport::Result<bool> {
        Ok(false)
    }
    fn read_ring_indicator(&mut self) -> serialport::Result<bool> {
        Ok(false)
    }
    fn read_carrier_detect(&mut self) -> serialport::Result<bool> {
        Ok(false)
    }
    fn bytes_to_read(&self) -> serialport::Result<u32> {
        Ok(self.w.from_amp.buf.lock().len() as u32)
    }
    fn bytes_to_write(&self) -> serialport::Result<u32> {
        Ok(0)
    }
    fn clear(&self, which: serialport::ClearBuffer) -> serialport::Result<()> {
        if matches!(which, serialport::ClearBuffer::Input | serialport::ClearBuffer::All) {
            self.w.from_amp.buf.lock().clear();
        }
        Ok(())
    }
    fn try_clone(&self) -> serialport::Result<Box<dyn serialport::SerialPort>> {
        Ok(Box::new(FakePort { name: self.name.clone(), w: self.w.clone(), timeout: self.timeout }))
    }
    fn set_break(&self) -> serialport::Result<()> {
        Ok(())
    }
    fn clear_break(&self) -> serialport::Result<()> {
        Ok(())
    }
}

/// The amplifier's end.
struct AmpEnd {
    w: Arc<Wire>,
}

impl AmpEnd {
    fn baud(&self) -> u32 {
        self.w.baud.load(Ordering::SeqCst)
    }
}

impl Read for AmpEnd {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        match self.w.to_amp.take(out, Duration::from_millis(10)) {
            0 => Err(timed_out()),
            n => Ok(n),
        }
    }
}

impl Write for AmpEnd {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.w.from_amp.put(b);
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The ports the link opens in these tests, by name.
static PORTS: Mutex<Vec<(String, Arc<Wire>)>> = Mutex::new(Vec::new());

/// The fake port by this name, if a test made one.
pub(super) fn open(name: &str, baud: u32) -> Option<Port> {
    let w = PORTS.lock().iter().find(|(n, _)| n == name)?.1.clone();
    w.baud.store(baud, Ordering::SeqCst);
    Some(Box::new(FakePort { name: name.into(), w, timeout: Duration::from_millis(20) }))
}

/// A new fake port: its name, and the amplifier's end of it.
fn fake_port() -> (AmpEnd, String) {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let name = format!("fake{}", N.fetch_add(1, Ordering::SeqCst));
    let w = Arc::new(Wire::default());
    PORTS.lock().push((name.clone(), w.clone()));
    (AmpEnd { w }, name)
}

/// An Elecraft amplifier's replies to one `^CMD;` (KXPA100 as its command reference has them; KPA500 as its
/// programmer's reference has them).
fn elecraft_reply(kpa500: bool, c: &str, s: &mut Sim) -> Option<String> {
    let u = c.to_ascii_uppercase();
    let r = u.strip_prefix('^')?;
    let v = |x: &str| Some(format!("^{x};"));
    if kpa500 {
        return match r {
            "RVM" => v("RVM01.54"),
            "SN" => v("SN01234"),
            "OS" => v(if s.operate { "OS1" } else { "OS0" }),
            "OS0" | "OS1" => {
                s.operate = r == "OS1";
                None
            }
            "BN" => v(&format!("BN{:02}", s.band)),
            "FL" => v(if s.fault.is_empty() { "FL00" } else { "FL09" }),
            "FLC" => {
                s.fault.clear();
                None
            }
            "WS" => v(&format!("WS{:03} {}", s.fwd_w, if s.fwd_w > 0 { "012" } else { "000" })),
            "VI" => v("VI534 012"),
            "TM" => v("TM031"),
            _ if r.starts_with("BN") => {
                s.band = r[2..].parse().ok()?;
                None
            }
            _ => None,
        };
    }
    match r {
        "I" => v("IKXPA100"),
        "RV" => v("RV01.18"),
        "SN" => v("SN04321"),
        "TU" => v("TU1"),
        "OP" => v(if s.operate { "OP1" } else { "OP0" }),
        "OP0" | "OP1" => {
            s.operate = r == "OP1";
            None
        }
        "BN" => v(&format!("BN{:02}", s.band)),
        "FL" => v(if s.fault.is_empty() { "FLN00003" } else { "FLT00652" }),
        "FLC" => {
            s.fault.clear();
            None
        }
        "PF" => v(&format!("PF{:04}", s.fwd_w * 10)),
        "PV" => v("PV0034"),
        "PI" => v("PI0050"),
        "PC" => v("PC0125"),
        "PD" => v("PD0410"),
        "SV" => v("SV13400"),
        "TM" => v("TM0271"),
        "SW" => v(if s.fwd_w > 0 { "SW01.3" } else { "SW00.0" }),
        "SB" => v("SB015"),
        "F" => v("F14074"),
        "AN" => v("AN1"),
        "MD" => v("MDM"),
        "TP" => v("TP0"),
        "AT" => v("AT0"),
        "AD" => v("ADN"),
        _ if r.starts_with("BN") => {
            s.band = r[2..].parse().ok()?;
            None
        }
        _ if r.starts_with("MT") => {
            let khz: f64 = r[2..].parse().ok()?;
            s.band = band_of(khz * 1e3)? as u32;
            None
        }
        _ => None,
    }
}

/// An Elecraft amplifier on the pseudo-terminal until `stop`.
fn elecraft(kpa500: bool, mut port: AmpEnd, sim: SimRef, stop: Arc<AtomicBool>) {
    let mut line = Vec::new();
    let mut buf = [0u8; 256];
    while !stop.load(Ordering::SeqCst) {
        let Ok(n) = port.read(&mut buf) else { continue };
        for &b in &buf[..n] {
            let mut s = sim.lock();
            if b.is_ascii_uppercase() {
                s.upper.push(b);
            }
            if b != b';' {
                line.push(b);
                continue;
            }
            let c = String::from_utf8_lossy(&line).into_owned();
            line.clear();
            s.got.push(c.clone());
            if let Some(r) = elecraft_reply(kpa500, &c, &mut s) {
                drop(s);
                let _ = port.write_all(r.as_bytes());
            }
        }
    }
}

/// An SPE Expert 1.5K-FA on the pseudo-terminal until `stop` (its programmer's guide: keys acknowledged, 0x90
/// answered with its status string).
fn spe(mut port: AmpEnd, sim: SimRef, stop: Arc<AtomicBool>) {
    let mut acc: Vec<u8> = Vec::new();
    let mut buf = [0u8; 256];
    while !stop.load(Ordering::SeqCst) {
        let Ok(n) = port.read(&mut buf) else { continue };
        acc.extend_from_slice(&buf[..n]);
        while let Some(i) = acc.windows(3).position(|w| w == [0x55; 3]) {
            if acc.len() < i + 6 {
                break;
            }
            let key = acc[i + 4];
            let ok = acc[i + 3] == 1 && acc[i + 5] == key;
            acc.drain(..i + 6);
            if !ok {
                continue;
            }
            let mut s = sim.lock();
            s.got.push(format!("{key:02X}"));
            let reply = if key == spe::STATUS {
                let f = format!(
                    ",15K,{},{},A,1,{:02},1a,0r,H,{:04}, 1.10, 1.25,{},{}, 33,  0,  0,N,N,",
                    if s.operate { 'O' } else { 'S' },
                    if s.fwd_w > 0 { 'T' } else { 'R' },
                    s.band,
                    s.fwd_w,
                    if s.fwd_w > 0 { "48.0" } else { " 0.0" },
                    if s.fwd_w > 0 { "40.2" } else { " 0.0" },
                );
                let d = f.as_bytes();
                assert_eq!(d.len(), 67, "{f}");
                let sum: u32 = d.iter().map(|&b| b as u32).sum();
                let mut r = vec![0xAA, 0xAA, 0xAA, 0x43];
                r.extend_from_slice(d);
                r.extend_from_slice(&[sum as u8, (sum >> 8) as u8, b'\r', b'\n']);
                r
            } else {
                match key {
                    spe::KEY_OPERATE => s.operate = !s.operate,
                    spe::KEY_BAND_UP => s.band = (s.band + 1).min(11),
                    spe::KEY_BAND_DOWN => s.band = s.band.saturating_sub(1),
                    _ => {}
                }
                vec![0xAA, 0xAA, 0xAA, 0x01, key, key]
            };
            drop(s);
            let _ = port.write_all(&reply);
        }
    }
}

struct Rig {
    amp: Amp,
    tx: Arc<Mutex<TxStatus>>,
    now: Shared,
    sim: SimRef,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.amp.release();
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn rig(kind: Kind, baud: u32, band: u32, freq_hz: f64) -> Rig {
    let (master, name) = fake_port();
    let sim: SimRef = Arc::new(Mutex::new(Sim { band, ..Default::default() }));
    let stop = Arc::new(AtomicBool::new(false));
    let (s2, st2) = (sim.clone(), stop.clone());
    let thread = std::thread::spawn(move || match kind {
        Kind::Kxpa100 => elecraft(false, master, s2, st2),
        Kind::Kpa500 => elecraft(true, master, s2, st2),
        Kind::Spe => spe(master, s2, st2),
        Kind::Acom => unreachable!(),
    });
    let tx = Arc::new(Mutex::new(TxStatus { freq_hz, ..Default::default() }));
    let now: Shared = Default::default();
    let amp = Amp::new(tx.clone(), now.clone());
    amp.set(Some(Config { kind, port: name, baud, follow: true, auto_power: false, guard: true }));
    Rig { amp, tx, now, sim, stop, thread: Some(thread) }
}

/// Waits (up to 5 s) until the link's status passes.
fn until(r: &Rig, what: &str, f: impl Fn(&Status) -> bool) -> Status {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(s) = r.amp.status()
            && f(&s)
        {
            return s;
        }
        assert!(Instant::now() < end, "{what}: {:?}", r.amp.status());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_kxpa100_is_found_read_followed_and_commanded() {
    // at 38400 (as after a firmware load), its speed found; on 20 m, the radio on 40 m
    let r = rig(Kind::Kxpa100, 0, 5, 7.074e6);
    let st = until(&r, "answering", |s| s.link == Link::Up && s.firmware == "01.18" && s.serial == "04321");
    assert_eq!((st.model.as_str(), st.baud), ("KXPA100", 38400));
    // band following: by frequency (its tuner fitted, in manual), read back
    until(&r, "on 40 m", |s| s.band == 1 << 3 && s.state == State::Standby);
    // (its slower readings, a few polls later)
    let st = until(&r, "its readings", |s| s.temp_c > 0.0 && s.supply_v > 0.0 && s.swr_atu > 0.0);
    assert_eq!((st.antennas, st.atu, st.temp_c, st.supply_v, st.swr_atu), (2, Atu::Manual, 27.1, 13.4, 1.5));
    assert!(r.sim.lock().got.iter().any(|c| c == "^MT07074"), "{:?}", r.sim.lock().got);
    // operate, and transmitting told from its output
    r.amp.command(Command::Operate).unwrap();
    until(&r, "operate", |s| s.state == State::Operate);
    r.sim.lock().fwd_w = 95;
    let st = until(&r, "transmitting", |s| s.state == State::Transmitting && s.swr > 0.0 && s.drive_w > 0.0);
    assert_eq!((st.fwd_w, st.rev_w, st.swr, st.drive_w), (95.0, 3.4, 1.3, 5.0));
    let now = r.now.lock().clone().unwrap();
    assert_eq!((now.state, now.guard), (State::Transmitting, false), "it finds its band from the drive: no guard");
    assert_eq!(r.amp.command(Command::Standby).unwrap_err(), "not while transmitting", "it says it is, from its output");
    r.sim.lock().fwd_w = 0;
    until(&r, "operate again", |s| s.state == State::Operate);
    // a fault, shown, and cleared
    r.sim.lock().fault = "T".into();
    let st = until(&r, "a fault", |s| !s.fault.is_empty());
    assert_eq!((st.fault.as_str(), st.fault_detail.as_str()), ("temperature too high", "65.2 °C"));
    r.amp.command(Command::ClearFaults).unwrap();
    until(&r, "cleared", |s| s.fault.is_empty());
    assert!(r.amp.command(Command::PowerOff).unwrap_err().contains("can't switch off"));
    // the radio keyed: nothing goes
    r.tx.lock().keyed = true;
    assert_eq!(r.amp.command(Command::Operate).unwrap_err(), "not while transmitting");
}

#[test]
fn a_kxpa100_is_found_at_another_speed() {
    let (mut amp_end, name) = fake_port();
    let tx = Arc::new(Mutex::new(TxStatus::default()));
    let amp = Amp::new(tx, Default::default());
    amp.set(Some(Config { kind: Kind::Kxpa100, port: name, baud: 0, follow: false, auto_power: false, guard: false }));
    // set to 4800: it hears nothing at 38400 (the speed tried first), answers at 4800
    let t0 = Instant::now();
    let mut asked = vec![];
    let mut buf = [0u8; 64];
    let mut line = vec![];
    while amp.status().is_none_or(|s| s.link != Link::Up) {
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", amp.status());
        let Ok(n) = amp_end.read(&mut buf) else { continue };
        for &b in &buf[..n] {
            if b != b';' {
                line.push(b);
                continue;
            }
            asked.push((String::from_utf8_lossy(&line).into_owned(), amp_end.baud()));
            line.clear();
            if amp_end.baud() == 4800 {
                let _ = amp_end.write_all(b"^IKXPA100;");
            }
        }
    }
    assert_eq!(asked[0], ("^I".to_string(), 38400), "{asked:?}");
    assert_eq!(amp.status().unwrap().baud, 4800);
    assert!(t0.elapsed() >= BAUD_TRY, "the first speed given its time");
    amp.release();
}

#[test]
fn a_kpa500_hears_only_lower_case() {
    let r = rig(Kind::Kpa500, 0, 3, 14.074e6);
    let st = until(&r, "answering", |s| s.link == Link::Up && s.serial == "01234");
    assert_eq!((st.model.as_str(), st.firmware.as_str(), st.baud), ("KPA500", "01.54", 38400));
    until(&r, "on 20 m", |s| s.band == 1 << 5 && s.temp_c == 31.0);
    r.amp.command(Command::Operate).unwrap();
    until(&r, "operate", |s| s.state == State::Operate);
    r.sim.lock().fwd_w = 450;
    let st = until(&r, "transmitting", |s| s.state == State::Transmitting && s.swr > 0.0 && s.drain_a > 1.0);
    assert_eq!((st.fwd_w, st.swr, st.supply_v, st.drain_a), (450.0, 1.2, 53.4, 1.2));
    let now = r.now.lock().clone().unwrap();
    assert!((now.rev_w - 450.0 * (0.2f32 / 2.2).powi(2)).abs() < 0.01, "reflected from the SWR: {}", now.rev_w);
    r.sim.lock().fwd_w = 0;
    until(&r, "operate again", |s| s.state == State::Operate);
    r.amp.command(Command::Standby).unwrap();
    until(&r, "standby", |s| s.state == State::Standby);
    let s = r.sim.lock();
    assert!(s.upper.is_empty(), "upper case sent: {:?}", String::from_utf8_lossy(&s.upper));
    assert!(s.got.iter().any(|c| c == "^bn05"), "{:?}", s.got);
}

#[test]
fn an_spe_is_read_stepped_to_the_band_and_keyed_only_to_change() {
    let r = rig(Kind::Spe, 0, 1, 7.074e6);
    let st = until(&r, "answering", |s| s.link == Link::Up);
    assert_eq!((st.model.as_str(), st.baud, st.antennas, st.level.as_str()), ("SPE Expert 1.5K-FA", 115200, 4, "MAX"));
    // 80 m to 40 m: two steps, each read back
    until(&r, "on 40 m", |s| s.band == 1 << 3);
    assert_eq!(r.sim.lock().got.iter().filter(|c| *c == "03").count(), 2, "{:?}", r.sim.lock().got);
    // in standby: Standby sends nothing, Operate toggles once
    r.amp.command(Command::Standby).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!r.sim.lock().got.iter().any(|c| c == "0D"));
    r.amp.command(Command::Operate).unwrap();
    until(&r, "operate", |s| s.state == State::Operate);
    // its guard: in operate on 40 m, 20 m waits
    let now = r.now.lock().clone().unwrap();
    assert!(now.refusal(14.074e6).unwrap().contains("is on 40 m, not 20 m"));
    assert_eq!(now.refusal(7.074e6), None);
    r.sim.lock().fwd_w = 1450;
    let st = until(&r, "transmitting", |s| s.state == State::Transmitting && s.swr > 0.0);
    assert_eq!((st.fwd_w, st.swr, st.swr_atu, st.supply_v, st.drain_a), (1450.0, 1.25, 1.1, 48.0, 40.2));
    assert_eq!(r.sim.lock().got.iter().filter(|c| *c == "0D").count(), 1);
}

#[test]
fn a_tune_that_bypasses_it_puts_it_in_standby_and_back() {
    let r = rig(Kind::Kpa500, 0, 5, 14.074e6);
    until(&r, "answering", |s| s.link == Link::Up && s.band == 1 << 5);
    r.amp.command(Command::Operate).unwrap();
    until(&r, "operate", |s| s.state == State::Operate);
    // a tune asks for it bypassed: standby; and once it's done, operate again
    r.tx.lock().amp_bypass = true;
    until(&r, "standby for the tune", |s| s.state == State::Standby);
    r.tx.lock().amp_bypass = false;
    until(&r, "operate after it", |s| s.state == State::Operate);
    // one already in standby is left there after (it wasn't put there by the tune)
    r.amp.command(Command::Standby).unwrap();
    until(&r, "standby by hand", |s| s.state == State::Standby);
    r.tx.lock().amp_bypass = true;
    std::thread::sleep(Duration::from_millis(400));
    r.tx.lock().amp_bypass = false;
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(r.amp.status().unwrap().state, State::Standby);
    let got = r.sim.lock().got.clone();
    assert_eq!(got.iter().filter(|c| *c == "^os1").count(), 2, "operate asked by hand, then after the tune: {got:?}");
}
