//! A pretend libairspyhf ([`Api`]), in this process (the skimmer's tests/fake_airspyhf.h, one per test rather than
//! one for the program, so tests run side by side): its HF+s as a test lists them (serial, firmware, the rates it
//! offers, each low IF or not; one another program holds), and the USB beside it; every setting kept (rate,
//! frequency, AGC, attenuator, preamp); once started, tones (absolute frequencies, amplitude against full scale 1)
//! about where it is tuned, at its rate, in real time, in the library's 4096-sample callbacks, on a thread of its own
//! as the library's. A test can have it lose samples (said in the next callback), fall silent, or go (unplugged: no
//! longer streaming, listed or opened until it is back).

use crate::api::{Api, Handle, Sink, UsbHf};
use crate::{Library, SUCCESS};
use num_complex::Complex32;
use parking_lot::{Mutex, MutexGuard};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const ERROR: i32 = -1;
/// The library's block (SAMPLES_TO_TRANSFER).
pub const BLOCK: usize = 4096;

/// A pretend HF+.
#[derive(Clone, Debug)]
pub struct FakeDevice {
    pub serial: u64,
    pub firmware: String,
    /// The rates it offers, each low IF or not (R6's by default).
    pub rates: Vec<(u32, bool)>,
    /// Another program has it.
    pub busy: bool,
}

impl FakeDevice {
    pub fn new(serial: u64) -> FakeDevice {
        FakeDevice {
            serial,
            firmware: "R6.0.1".into(),
            rates: vec![
                (192_000, true),
                (256_000, true),
                (384_000, true),
                (512_000, false),
                (650_000, true),
                (768_000, false),
                (1_024_000, false),
                (1_475_000, false),
            ],
            busy: false,
        }
    }
}

/// The test's world, and what was set last (-1: never).
#[derive(Debug)]
pub struct State {
    pub devices: Vec<FakeDevice>,
    /// What the USB shows; None: one for each device.
    pub usb: Option<Vec<UsbHf>>,
    /// Why the USB couldn't be looked at, if it couldn't.
    pub usb_how: Option<String>,
    /// list_devices fails (libusb would not start).
    pub list_fails: bool,
    /// Tones: Hz, amplitude.
    pub tones: Vec<(f64, f64)>,
    pub rate: u32,
    pub freq: f64,
    pub agc: i32,
    pub threshold: i32,
    pub att: i32,
    pub lna: i32,
    pub lib_dsp: i32,
    /// Every frequency set, in order.
    pub freqs: Vec<f64>,
    open: HashMap<Handle, (usize, u32)>,
    next: Handle,
}

struct World {
    st: Mutex<State>,
    opens: AtomicUsize,
    closes: AtomicUsize,
    starts: AtomicUsize,
    drop_next: AtomicU64,
    silent: AtomicBool,
    gone: AtomicBool,
    streaming: AtomicBool,
    quit: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// The HF+ streaming (one at a time, as the skimmer's pretend library).
    streaming_handle: Mutex<Option<Handle>>,
}

/// The pretend library: cloned, the same world.
#[derive(Clone)]
pub struct FakeLib {
    w: Arc<World>,
}

impl Default for FakeLib {
    fn default() -> FakeLib {
        FakeLib::new()
    }
}

impl FakeLib {
    pub fn new() -> FakeLib {
        FakeLib {
            w: Arc::new(World {
                st: Mutex::new(State {
                    devices: Vec::new(),
                    usb: None,
                    usb_how: None,
                    list_fails: false,
                    tones: Vec::new(),
                    rate: 0,
                    freq: 0.0,
                    agc: -1,
                    threshold: -1,
                    att: -1,
                    lna: -1,
                    lib_dsp: -1,
                    freqs: Vec::new(),
                    open: HashMap::new(),
                    next: 1,
                }),
                opens: AtomicUsize::new(0),
                closes: AtomicUsize::new(0),
                starts: AtomicUsize::new(0),
                drop_next: AtomicU64::new(0),
                silent: AtomicBool::new(false),
                gone: AtomicBool::new(false),
                streaming: AtomicBool::new(false),
                quit: AtomicBool::new(false),
                thread: Mutex::new(None),
                streaming_handle: Mutex::new(None),
            }),
        }
    }

    /// A [`Library`] over this pretend one.
    pub fn library(&self) -> Library {
        Library::with_api(Arc::new(self.clone()))
    }

    pub fn add(&self, d: FakeDevice) {
        self.w.st.lock().devices.push(d);
    }
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.w.st.lock()
    }
    pub fn set_tones(&self, tones: &[(f64, f64)]) {
        self.w.st.lock().tones = tones.to_vec();
    }
    /// Samples lost before the next callback (said in it).
    pub fn drop_next(&self, n: u64) {
        self.w.drop_next.store(n, Ordering::Relaxed);
    }
    pub fn set_silent(&self, on: bool) {
        self.w.silent.store(on, Ordering::Relaxed);
    }
    /// Unplugged (true) or back.
    pub fn set_gone(&self, on: bool) {
        self.w.gone.store(on, Ordering::Relaxed);
    }
    pub fn opens(&self) -> usize {
        self.w.opens.load(Ordering::Relaxed)
    }
    pub fn closes(&self) -> usize {
        self.w.closes.load(Ordering::Relaxed)
    }
    pub fn starts(&self) -> usize {
        self.w.starts.load(Ordering::Relaxed)
    }
    pub fn streaming(&self) -> bool {
        self.w.streaming.load(Ordering::Relaxed)
    }
    /// HF+s open now.
    pub fn open_now(&self) -> usize {
        self.w.st.lock().open.len()
    }

    /// Stops `d`'s stream, if it is the one streaming.
    fn stop_of(&self, d: Handle) {
        if *self.w.streaming_handle.lock() == Some(d) {
            self.stop_stream();
        }
    }

    fn stop_stream(&self) {
        self.w.streaming_handle.lock().take();
        self.w.quit.store(true, Ordering::Relaxed);
        let t = self.w.thread.lock().take();
        if let Some(t) = t {
            let _ = t.join();
        }
        self.w.quit.store(false, Ordering::Relaxed);
        self.w.streaming.store(false, Ordering::Relaxed);
    }

    fn set(&self, d: Handle, f: impl FnOnce(&mut State)) -> i32 {
        let mut st = self.w.st.lock();
        if !st.open.contains_key(&d) {
            return ERROR;
        }
        f(&mut st);
        SUCCESS
    }

    fn gone(&self) -> bool {
        self.w.gone.load(Ordering::Relaxed)
    }
}

impl Api for FakeLib {
    fn list_devices(&self, serials: &mut [u64]) -> i32 {
        let st = self.w.st.lock();
        if st.list_fails {
            return ERROR;
        }
        let present: Vec<u64> = if self.gone() { Vec::new() } else { st.devices.iter().map(|d| d.serial).collect() };
        if serials.is_empty() {
            return present.len() as i32;
        }
        let n = present.len().min(serials.len());
        serials[..n].copy_from_slice(&present[..n]);
        n as i32
    }
    fn open_sn(&self, serial: u64) -> Result<Handle, i32> {
        let mut st = self.w.st.lock();
        if self.gone() {
            return Err(ERROR);
        }
        let Some(i) = st.devices.iter().position(|d| d.serial == serial) else { return Err(ERROR) };
        if st.devices[i].busy {
            return Err(ERROR);
        }
        let rate = st.devices[i].rates.first().map(|r| r.0).unwrap_or(0);
        let h = st.next;
        st.next += 1;
        st.open.insert(h, (i, rate));
        self.w.opens.fetch_add(1, Ordering::Relaxed);
        Ok(h)
    }
    fn close(&self, d: Handle) -> i32 {
        self.stop_of(d);
        self.w.st.lock().open.remove(&d);
        self.w.closes.fetch_add(1, Ordering::Relaxed);
        SUCCESS
    }
    fn samplerate_count(&self, d: Handle, count: &mut u32) -> i32 {
        let st = self.w.st.lock();
        let Some(&(i, _)) = st.open.get(&d) else { return ERROR };
        *count = st.devices[i].rates.len() as u32;
        SUCCESS
    }
    fn get_samplerates(&self, d: Handle, buf: &mut [u32]) -> i32 {
        let st = self.w.st.lock();
        let Some(&(i, _)) = st.open.get(&d) else { return ERROR };
        let rs = &st.devices[i].rates;
        if buf.len() > rs.len() {
            return ERROR;
        }
        for (b, r) in buf.iter_mut().zip(rs) {
            *b = r.0;
        }
        SUCCESS
    }
    fn set_samplerate(&self, d: Handle, rate: u32) -> i32 {
        let mut st = self.w.st.lock();
        let Some(&(i, _)) = st.open.get(&d) else { return ERROR };
        if !st.devices[i].rates.iter().any(|r| r.0 == rate) {
            return ERROR;
        }
        st.open.insert(d, (i, rate));
        st.rate = rate;
        SUCCESS
    }
    fn is_low_if(&self, d: Handle) -> i32 {
        let st = self.w.st.lock();
        let Some(&(i, rate)) = st.open.get(&d) else { return 0 };
        st.devices[i].rates.iter().find(|r| r.0 == rate).map(|r| i32::from(r.1)).unwrap_or(0)
    }
    fn set_freq_double(&self, d: Handle, hz: f64) -> i32 {
        self.set(d, |st| {
            st.freq = hz;
            st.freqs.push(hz);
        })
    }
    fn set_lib_dsp(&self, d: Handle, on: u8) -> i32 {
        self.set(d, |st| st.lib_dsp = on as i32)
    }
    fn set_hf_agc(&self, d: Handle, on: u8) -> i32 {
        self.set(d, |st| st.agc = on as i32)
    }
    fn set_hf_agc_threshold(&self, d: Handle, high: u8) -> i32 {
        self.set(d, |st| st.threshold = high as i32)
    }
    fn set_hf_att(&self, d: Handle, index: u8) -> i32 {
        self.set(d, |st| st.att = index as i32)
    }
    fn set_hf_lna(&self, d: Handle, on: u8) -> i32 {
        self.set(d, |st| st.lna = on as i32)
    }
    fn start(&self, d: Handle, mut sink: Sink) -> i32 {
        self.stop_stream();
        let rate = match self.w.st.lock().open.get(&d) {
            Some(&(_, rate)) if rate > 0 => rate as f64,
            _ => return ERROR,
        };
        self.w.starts.fetch_add(1, Ordering::Relaxed);
        self.w.streaming.store(true, Ordering::Relaxed);
        *self.w.streaming_handle.lock() = Some(d);
        let w = self.w.clone();
        let t = std::thread::spawn(move || {
            let mut buf = vec![Complex32::new(0.0, 0.0); BLOCK];
            let t0 = Instant::now();
            let mut sent: u64 = 0;
            while !w.quit.load(Ordering::Relaxed) {
                // In real time: the next block once its time has come.
                let due = t0 + Duration::from_secs_f64(sent as f64 / rate);
                let now = Instant::now();
                if due > now {
                    std::thread::sleep(due - now);
                }
                if w.quit.load(Ordering::Relaxed) {
                    break;
                }
                if w.silent.load(Ordering::Relaxed) || w.gone.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(20));
                    // (time goes on while it sends nothing)
                    sent = (t0.elapsed().as_secs_f64() * rate) as u64;
                    continue;
                }
                let (centre, tones) = {
                    let st = w.st.lock();
                    (st.freq, st.tones.clone())
                };
                let lost = w.drop_next.swap(0, Ordering::Relaxed);
                sent += lost;
                for (k, b) in buf.iter_mut().enumerate() {
                    let t = (sent + k as u64) as f64 / rate;
                    let mut x = num_complex::Complex64::new(0.0, 0.0);
                    for &(hz, amp) in &tones {
                        x += num_complex::Complex64::from_polar(amp, 2.0 * std::f64::consts::PI * (hz - centre) * t);
                    }
                    *b = Complex32::new(x.re as f32, x.im as f32);
                }
                sent += BLOCK as u64;
                sink(&buf, lost);
            }
            w.streaming.store(false, Ordering::Relaxed);
        });
        *self.w.thread.lock() = Some(t);
        SUCCESS
    }
    fn stop(&self, d: Handle) -> i32 {
        self.stop_of(d);
        SUCCESS
    }
    fn is_streaming(&self, d: Handle) -> i32 {
        let mine = *self.w.streaming_handle.lock() == Some(d);
        i32::from(mine && self.w.streaming.load(Ordering::Relaxed) && !self.gone())
    }
    fn version_string_read(&self, d: Handle, out: &mut [u8]) -> i32 {
        let st = self.w.st.lock();
        let Some(&(i, _)) = st.open.get(&d) else { return ERROR };
        if out.is_empty() {
            return ERROR;
        }
        let v = st.devices[i].firmware.as_bytes();
        let n = v.len().min(out.len() - 1);
        out[..n].copy_from_slice(&v[..n]);
        out[n] = 0;
        SUCCESS
    }
    fn lib_version(&self) -> (u32, u32, u32) {
        (1, 8, 1)
    }
    fn libusb_version(&self) -> String {
        "1.0.30".into()
    }
    fn usb(&self) -> (Vec<UsbHf>, Option<String>) {
        let st = self.w.st.lock();
        if let Some(how) = &st.usb_how {
            return (Vec::new(), Some(how.clone()));
        }
        if let Some(u) = &st.usb {
            return (u.clone(), None);
        }
        let n = if self.gone() { 0 } else { st.devices.len() };
        let v = (0..n)
            .map(|i| UsbHf { location: format!("bus 1 device {}", i + 2), node: true, driver: String::new() })
            .collect();
        (v, None)
    }
}
