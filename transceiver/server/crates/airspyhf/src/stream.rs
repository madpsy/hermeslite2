//! An HF+ streaming (the skimmer's AirspyHfRadio, without its band splitting): opened by serial, its rate, centre and
//! gain set and the library's own DSP on (IQ correction, fine tuning), its float samples handed over whole as
//! [`Block`]s on a bounded channel. A thread of its own runs sessions: each opens the HF+, starts it, and watches it
//! for silence and for its going (unplugged); a session that ends is followed by another, 1, 2, ... 30 s apart.

use crate::api::{Api, Handle, firmware_of, rates_of};
use crate::error::{Error, serials_text};
use crate::gain::{Gain, OVERLOAD_LEVEL};
use crate::plan::{Window, parse_serial, serial_text};
use crate::{Device, Library, MODEL, SUCCESS};
use crossbeam_channel::{Receiver, Sender, TrySendError};
use num_complex::Complex32;
use parking_lot::{Condvar, Mutex};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How a stream is run.
#[derive(Clone, Debug)]
pub struct Options {
    /// No samples for this long: the HF+ is opened again.
    pub silence: Duration,
    /// No samples this long after starting it: that session failed.
    pub start_timeout: Duration,
    /// The channel's room, in blocks (4096 samples each from the real library); a block that finds it full is
    /// dropped and counted.
    pub queue_blocks: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options { silence: Duration::from_secs(3), start_timeout: Duration::from_secs(10), queue_blocks: 128 }
    }
}

/// A block of the HF+'s stream, as the library gave it.
#[derive(Clone, Debug)]
pub struct Block {
    /// Its first sample's number in the stream's running count: samples the library lost advance it (so do blocks
    /// lost to a full channel), and a new session (the HF+ opened again, or a retune to another rate) advances it by
    /// the time missed at the new rate.
    pub first_sample: u64,
    /// Complex samples, full scale ±1.
    pub iq: Vec<Complex32>,
    /// Where the HF+ was tuned when the library handed the block over. A live retune reaches the samples a few blocks
    /// after it is made (the library's queue and the USB transfers in flight), so blocks around one may be labelled
    /// with the new centre early.
    pub center_hz: f64,
    /// The gain ahead of the ADC as far as known ([`Gain::gain_db`]).
    pub gain_db: f32,
    /// A sample component reached [`OVERLOAD_LEVEL`].
    pub overload: bool,
    /// The stream's rate (S/s).
    pub rate: f64,
    /// The stream isn't continuous with the block before: the first block of a session, or samples were lost before
    /// this one (by the library or to a full channel).
    pub discontinuity: bool,
}

/// What the stream is doing.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub serial: String,
    pub firmware: String,
    /// The window wanted (the one in use once its session has started).
    pub window: Option<Window>,
    pub gain: Gain,
    pub gain_db: f32,
    /// Samples within the last second.
    pub streaming: bool,
    /// It went (stopped streaming, or isn't listed any more) and hasn't come back yet.
    pub removed: bool,
    /// Sessions started again after one ended (not counting retunes to another rate).
    pub restarts: u64,
    /// Why the last session ended; cleared once one streams again.
    pub last_error: String,
    pub samples: u64,
    /// Samples the library said it lost.
    pub dropped: u64,
    /// Samples lost to a full channel (the blocks' reader too slow).
    pub queue_dropped: u64,
    /// Breaks in the blocks within a session: each time the library lost samples after some came, and each run of
    /// blocks lost to a full channel.
    pub gaps: u64,
    /// Samples a second, measured since the session started (updated each half second).
    pub measured_rate: f64,
    /// The stream's mean and peak power over the last half second, dBFS.
    pub level_dbfs: f32,
    pub peak_dbfs: f32,
}

/// An HF+ streaming. Dropped or [`Stream::close`]d: stopped and closed, and the blocks' channel ends.
pub struct Stream {
    sh: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    rx: Receiver<Block>,
}

#[derive(Clone, Copy)]
struct Want {
    window: Window,
    gain: Gain,
}

#[derive(Clone, Copy)]
struct Stamp {
    center_hz: f64,
    gain_db: f32,
    rate: f64,
}

#[derive(Default)]
struct Clock {
    next: u64,
    last: Option<Instant>,
}

#[derive(Default)]
struct Info {
    device: Device,
    last_error: String,
    measured_rate: f64,
    level_dbfs: f32,
    peak_dbfs: f32,
}

#[derive(Default)]
struct Start {
    done: bool,
    error: Option<Error>,
}

struct Shared {
    lib: Library,
    opts: Options,
    /// As asked (0: the only one there is), then the one the first session opened: later sessions open that one.
    serial: AtomicU64,
    want: Mutex<Want>,
    /// The open HF+, for a live retune or gain change; taken away before it is closed.
    dev: Mutex<Option<Handle>>,
    stopping: AtomicBool,
    /// A retune to another rate: the session ends and another starts at once.
    reopen: AtomicBool,
    tx: Mutex<Option<Sender<Block>>>,
    stamp: Mutex<Stamp>,
    clock: Mutex<Clock>,
    samples: AtomicU64,
    dropped: AtomicU64,
    queue_dropped: AtomicU64,
    gaps: AtomicU64,
    restarts: AtomicU64,
    last_ns: AtomicI64,
    removed: AtomicBool,
    info: Mutex<Info>,
    start: Mutex<Start>,
    cv: Condvar,
}

fn now_ns() -> i64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

/// Sleeps `d` in short slices, returning early (false) once the stream is closing.
fn nap(sh: &Shared, d: Duration) -> bool {
    let end = Instant::now() + d;
    while Instant::now() < end {
        if sh.stopping.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10).min(end.saturating_duration_since(Instant::now())));
    }
    !sh.stopping.load(Ordering::Relaxed)
}

fn apply_gain(a: &dyn Api, h: Handle, g: &Gain) -> Result<(), Error> {
    let mut codes = Vec::new();
    if g.agc {
        codes.push(("set_hf_agc", a.set_hf_agc(h, 1)));
        codes.push(("set_hf_agc_threshold", a.set_hf_agc_threshold(h, if g.low_threshold { 0 } else { 1 })));
    } else {
        codes.push(("set_hf_agc", a.set_hf_agc(h, 0)));
        codes.push(("set_hf_att", a.set_hf_att(h, g.att_index())));
    }
    codes.push(("set_hf_lna", a.set_hf_lna(h, u8::from(g.preamp))));
    match codes.into_iter().find(|c| c.1 != SUCCESS) {
        Some((call, code)) => Err(Error::Library { call, code }),
        None => Ok(()),
    }
}

impl Stream {
    /// Opens the HF+ `dev` (its serial; empty or "any": the only one there is) through the built-in library and
    /// starts it at `w` with `g`; returns once samples come. Fails saying why (none found, in use, a rate it doesn't
    /// offer).
    pub fn open(dev: &Device, w: &Window, g: &Gain) -> Result<Stream, Error> {
        Stream::open_in(&Library::system(), dev, w, g, &Options::default())
    }

    /// [`Stream::open`] through `lib` (a pretend library in tests), run as `opts` says.
    pub fn open_in(lib: &Library, dev: &Device, w: &Window, g: &Gain, opts: &Options) -> Result<Stream, Error> {
        g.validate()?;
        let serial =
            parse_serial(&dev.serial).ok_or_else(|| Error::Settings(format!("not an HF+ serial: {}", dev.serial)))?;
        if w.sample_rate() == 0 {
            return Err(Error::Settings("a window without a rate".into()));
        }
        if !dev.rates.is_empty() && !dev.rates.iter().any(|r| r.0 == w.sample_rate()) {
            return Err(Error::RateNotOffered { rate: w.sample_rate(), fastest: dev.fastest() });
        }
        let (tx, rx) = crossbeam_channel::bounded(opts.queue_blocks.max(1));
        let sh = Arc::new(Shared {
            lib: lib.clone(),
            opts: opts.clone(),
            serial: AtomicU64::new(serial),
            want: Mutex::new(Want { window: *w, gain: *g }),
            dev: Mutex::new(None),
            stopping: AtomicBool::new(false),
            reopen: AtomicBool::new(false),
            tx: Mutex::new(Some(tx)),
            stamp: Mutex::new(Stamp { center_hz: w.center_hz, gain_db: g.gain_db(), rate: w.rate }),
            clock: Mutex::new(Clock::default()),
            samples: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            queue_dropped: AtomicU64::new(0),
            gaps: AtomicU64::new(0),
            restarts: AtomicU64::new(0),
            last_ns: AtomicI64::new(i64::MIN / 2),
            removed: AtomicBool::new(false),
            info: Mutex::new(Info::default()),
            start: Mutex::new(Start::default()),
            cv: Condvar::new(),
        });
        let s2 = sh.clone();
        let thread = std::thread::Builder::new()
            .name("airspyhf".into())
            .spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_loop(&s2)));
                if r.is_err() {
                    // (open() must not wait for ever on a thread that has gone)
                    let mut st = s2.start.lock();
                    if !st.done {
                        st.error = Some(Error::Stream("the HF+'s thread failed".into()));
                    }
                    s2.cv.notify_all();
                }
            })
            .map_err(|e| Error::Stream(format!("no thread for the HF+: {e}")))?;
        let mut st = sh.start.lock();
        while !st.done && st.error.is_none() {
            sh.cv.wait(&mut st);
        }
        let error = st.error.take();
        drop(st);
        let mut s = Stream { sh, thread: Some(thread), rx };
        if let Some(e) = error {
            s.shutdown();
            return Err(e);
        }
        Ok(s)
    }

    /// Retunes it: a new centre at the same rate live (the HF+ retunes without stopping); another rate starts a new
    /// session at once (the blocks say the discontinuity). The rate must be one it offers.
    pub fn retune(&self, w: &Window) -> Result<(), Error> {
        let sh = &self.sh;
        if sh.stopping.load(Ordering::Relaxed) {
            return Err(Error::Closed);
        }
        let rates = sh.info.lock().device.rates.clone();
        if w.sample_rate() == 0 || (!rates.is_empty() && !rates.iter().any(|r| r.0 == w.sample_rate())) {
            let fastest = rates.iter().map(|r| r.0).max().unwrap_or(0);
            return Err(Error::RateNotOffered { rate: w.sample_rate(), fastest });
        }
        let mut want = sh.want.lock();
        let rate_before = want.window.sample_rate();
        want.window = *w;
        if w.sample_rate() != rate_before || sh.reopen.load(Ordering::Relaxed) {
            // (another rate: a new session takes the window as it is then)
            sh.reopen.store(true, Ordering::Relaxed);
            return Ok(());
        }
        if let Some(h) = *sh.dev.lock() {
            let r = sh.lib.api().set_freq_double(h, w.center_hz);
            if r != SUCCESS {
                return Err(Error::Library { call: "set_freq_double", code: r });
            }
        }
        sh.stamp.lock().center_hz = w.center_hz;
        Ok(())
    }

    /// Its gain, live.
    pub fn set_gain(&self, g: &Gain) -> Result<(), Error> {
        g.validate()?;
        let sh = &self.sh;
        if sh.stopping.load(Ordering::Relaxed) {
            return Err(Error::Closed);
        }
        let mut want = sh.want.lock();
        want.gain = *g;
        if let Some(h) = *sh.dev.lock() {
            apply_gain(sh.lib.api().as_ref(), h, g)?;
        }
        sh.stamp.lock().gain_db = g.gain_db();
        Ok(())
    }

    /// The stream's rate (S/s): the window's last asked for.
    pub fn rate(&self) -> f64 {
        self.sh.want.lock().window.rate
    }

    /// The window last asked for.
    pub fn window(&self) -> Window {
        self.sh.want.lock().window
    }

    /// The blocks, in order. The channel ends once the stream is closed.
    pub fn blocks(&self) -> Receiver<Block> {
        self.rx.clone()
    }

    pub fn status(&self) -> Status {
        let sh = &self.sh;
        let want = *sh.want.lock();
        let info = sh.info.lock();
        Status {
            serial: info.device.serial.clone(),
            firmware: info.device.firmware.clone(),
            window: Some(want.window),
            gain: want.gain,
            gain_db: want.gain.gain_db(),
            streaming: now_ns() - sh.last_ns.load(Ordering::Relaxed) < 1_000_000_000,
            removed: sh.removed.load(Ordering::Relaxed),
            restarts: sh.restarts.load(Ordering::Relaxed),
            last_error: info.last_error.clone(),
            samples: sh.samples.load(Ordering::Relaxed),
            dropped: sh.dropped.load(Ordering::Relaxed),
            queue_dropped: sh.queue_dropped.load(Ordering::Relaxed),
            gaps: sh.gaps.load(Ordering::Relaxed),
            measured_rate: info.measured_rate,
            level_dbfs: info.level_dbfs,
            peak_dbfs: info.peak_dbfs,
        }
    }

    /// The HF+ it streams from, as its session found it (serial, firmware, rates).
    pub fn device(&self) -> Device {
        self.sh.info.lock().device.clone()
    }

    /// Stops it and closes the HF+.
    pub fn close(self) {}

    fn shutdown(&mut self) {
        self.sh.stopping.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.sh.tx.lock().take();
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.shutdown();
    }
}

enum End {
    Stopped,
    Reopen,
}

fn run_loop(sh: &Arc<Shared>) {
    let mut backoff = 1u64;
    let mut first = true;
    while !sh.stopping.load(Ordering::Relaxed) {
        let began = Instant::now();
        match session(sh, first) {
            Ok(End::Stopped) => break,
            Ok(End::Reopen) => {
                first = false;
                continue;
            }
            Err(e) => {
                let mut st = sh.start.lock();
                if !st.done {
                    // The first session never streamed: open() says why.
                    st.error = Some(e);
                    sh.cv.notify_all();
                    return;
                }
                drop(st);
                if sh.stopping.load(Ordering::Relaxed) {
                    break;
                }
                if matches!(e, Error::NotFound { .. }) {
                    sh.removed.store(true, Ordering::Relaxed);
                }
                sh.info.lock().last_error = e.to_string();
            }
        }
        first = false;
        if sh.stopping.load(Ordering::Relaxed) {
            break;
        }
        sh.restarts.fetch_add(1, Ordering::Relaxed);
        if began.elapsed() > Duration::from_secs(60) {
            backoff = 1;
        }
        if !nap(sh, Duration::from_secs(backoff)) {
            break;
        }
        backoff = (backoff * 2).min(30);
    }
}

/// Closes the HF+ when the session ends (its handle taken from the stream first, so no retune reaches it closed).
struct Closer<'a> {
    sh: &'a Shared,
    h: Handle,
    serial: u64,
}

impl Drop for Closer<'_> {
    fn drop(&mut self) {
        self.sh.dev.lock().take();
        self.sh.lib.api().close(self.h);
        self.sh.lib.release(self.serial);
    }
}

/// Stops its streaming when the session ends (before the Closer closes it).
struct Stopper<'a> {
    a: &'a dyn Api,
    h: Handle,
}

impl Drop for Stopper<'_> {
    fn drop(&mut self) {
        self.a.stop(self.h);
    }
}

fn session(sh: &Arc<Shared>, first: bool) -> Result<End, Error> {
    let api = sh.lib.api().clone();
    let a = api.as_ref();
    // Which HF+: the one named (or opened before), or the only one there is.
    let mut serial = sh.serial.load(Ordering::Relaxed);
    if serial == 0 {
        let n = a.list_devices(&mut []);
        if n < 0 {
            return Err(Error::Usb("libairspyhf could not list the HF+s (libusb would not start)".into()));
        }
        if n == 0 {
            return Err(Error::NotFound { serial: String::new(), present: Vec::new() });
        }
        let mut v = vec![0u64; n as usize];
        let got = a.list_devices(&mut v).clamp(0, n) as usize;
        v.truncate(got);
        if v.len() > 1 {
            return Err(Error::Ambiguous(serials_text(&v)));
        }
        serial = *v.first().ok_or(Error::NotFound { serial: String::new(), present: Vec::new() })?;
    }
    let h = match a.open_sn(serial) {
        Ok(h) => h,
        Err(_) => {
            // Not listed, or held by another program.
            let mut v = vec![0u64; 16];
            let n = a.list_devices(&mut v).clamp(0, 16) as usize;
            v.truncate(n);
            if !v.contains(&serial) {
                return Err(Error::NotFound { serial: serial_text(serial), present: serials_text(&v) });
            }
            return Err(Error::InUse(serial_text(serial)));
        }
    };
    let _closer = Closer { sh, h, serial };

    let d = Device {
        serial: serial_text(serial),
        model: MODEL.into(),
        firmware: firmware_of(a, h),
        rates: rates_of(a, h),
        ..Default::default()
    };
    if d.rates.is_empty() {
        return Err(Error::Stream(format!("HF+ {} said no sample rates", d.serial)));
    }
    // (held until the HF+ is the stream's, so a retune or gain change made meanwhile isn't lost: it waits, then
    // reaches the HF+ live)
    let want_guard = sh.want.lock();
    sh.reopen.store(false, Ordering::Relaxed);
    let want = *want_guard;
    let w = want.window;
    if !d.rates.iter().any(|r| r.0 == w.sample_rate()) {
        return Err(Error::RateNotOffered { rate: w.sample_rate(), fastest: d.fastest() });
    }
    if a.set_samplerate(h, w.sample_rate()) != SUCCESS {
        return Err(Error::Stream(format!("it would not take {} S/s", w.sample_rate())));
    }
    a.set_lib_dsp(h, 1); // the library's IQ correction, IF shift and fine tuning
    if a.set_freq_double(h, w.center_hz) != SUCCESS {
        return Err(Error::Stream(format!("it would not tune to {:.3} MHz", w.center_hz / 1e6)));
    }
    let _ = apply_gain(a, h, &want.gain);

    sh.serial.store(serial, Ordering::Relaxed);
    sh.lib.hold(&d);
    sh.info.lock().device = d;
    *sh.stamp.lock() = Stamp { center_hz: w.center_hz, gain_db: want.gain.gain_db(), rate: w.rate };
    *sh.dev.lock() = Some(h);
    drop(want_guard);
    {
        // A new session: the running count moves on by the time since the last block, at the new rate.
        let mut c = sh.clock.lock();
        if let Some(last) = c.last {
            c.next += (last.elapsed().as_secs_f64() * w.rate).round() as u64;
        }
    }

    let tx = sh.tx.lock().clone().ok_or(Error::Closed)?;
    let got = Arc::new(AtomicBool::new(false));
    let mut run = Run::new(sh.clone(), tx, got.clone());
    // (silence counted from the start at the earliest; `last_ns` itself only ever a sample's time, as status()'s
    // streaming is judged by it)
    let started_ns = now_ns();
    if a.start(h, Box::new(move |x, dropped| run.on_samples(x, dropped))) != SUCCESS {
        return Err(Error::Stream("it would not start streaming".into()));
    }
    let _stopper = Stopper { a, h };

    // Started once samples come.
    let began = Instant::now();
    while !sh.stopping.load(Ordering::Relaxed) && !got.load(Ordering::Relaxed) {
        if began.elapsed() > sh.opts.start_timeout {
            return Err(Error::Stream(format!("no samples in {:.0} s", sh.opts.start_timeout.as_secs_f64())));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    {
        let mut st = sh.start.lock();
        if first && !st.done {
            st.done = true;
            sh.cv.notify_all();
        }
        sh.info.lock().last_error.clear();
        sh.removed.store(false, Ordering::Relaxed);
    }
    // Running: watched for silence and for its going (unplugged).
    let silence_ns = sh.opts.silence.as_nanos() as i64;
    while !sh.stopping.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(20));
        if sh.reopen.load(Ordering::Relaxed) {
            return Ok(End::Reopen);
        }
        if now_ns() - sh.last_ns.load(Ordering::Relaxed).max(started_ns) > silence_ns {
            return Err(Error::Stream(format!("it sent nothing for {:.0} s", sh.opts.silence.as_secs_f64())));
        }
        if a.is_streaming(h) == 0 {
            sh.removed.store(true, Ordering::Relaxed);
            return Err(Error::Stream("it stopped streaming (unplugged?)".into()));
        }
    }
    Ok(End::Stopped)
}

/// A session's own: the library's callback into the stream, and what it measures.
struct Run {
    sh: Arc<Shared>,
    tx: Sender<Block>,
    got: Arc<AtomicBool>,
    samples: u64,
    first: bool,
    lost_to_queue: bool,
    sum: f64,
    peak: f32,
    n: u64,
    measured_at: i64,
    from_at: i64,
    from_samples: u64,
}

impl Run {
    fn new(sh: Arc<Shared>, tx: Sender<Block>, got: Arc<AtomicBool>) -> Run {
        Run {
            sh,
            tx,
            got,
            samples: 0,
            first: true,
            lost_to_queue: false,
            sum: 0.0,
            peak: 0.0,
            n: 0,
            measured_at: 0,
            from_at: 0,
            from_samples: 0,
        }
    }

    /// The library's thread: its samples (full scale ±1), and how many it lost before them.
    fn on_samples(&mut self, x: &[Complex32], dropped: u64) {
        let sh = &*self.sh;
        sh.last_ns.store(now_ns(), Ordering::Relaxed);
        if self.samples == 0 {
            // (back: said with its first samples, as streaming is)
            sh.removed.store(false, Ordering::Relaxed);
        }
        let k = x.len() as u64;
        let mut c = sh.clock.lock();
        if dropped > 0 {
            sh.dropped.fetch_add(dropped, Ordering::Relaxed);
            if self.samples > 0 {
                sh.gaps.fetch_add(1, Ordering::Relaxed);
            }
            c.next += dropped;
        }
        let first_sample = c.next;
        c.next += k;
        c.last = Some(Instant::now());
        drop(c);
        self.samples += k;
        self.got.store(true, Ordering::Relaxed);
        sh.samples.fetch_add(k, Ordering::Relaxed);
        let mut overload = false;
        for s in x {
            let p = s.norm_sqr();
            self.sum += p as f64;
            self.peak = self.peak.max(p);
            overload |= s.re.abs() >= OVERLOAD_LEVEL || s.im.abs() >= OVERLOAD_LEVEL;
        }
        self.n += k;
        let stamp = *sh.stamp.lock();
        let block = Block {
            first_sample,
            iq: x.to_vec(),
            center_hz: stamp.center_hz,
            gain_db: stamp.gain_db,
            overload,
            rate: stamp.rate,
            discontinuity: self.first || self.lost_to_queue || dropped > 0,
        };
        match self.tx.try_send(block) {
            Ok(()) => {
                self.first = false;
                self.lost_to_queue = false;
            }
            Err(TrySendError::Full(_)) => {
                sh.queue_dropped.fetch_add(k, Ordering::Relaxed);
                if !self.lost_to_queue && !self.first {
                    sh.gaps.fetch_add(1, Ordering::Relaxed);
                }
                self.lost_to_queue = true;
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
        self.measure();
    }

    /// The stream's rate and level, each half second.
    fn measure(&mut self) {
        let t = now_ns();
        if self.measured_at == 0 {
            self.measured_at = t;
            self.from_at = t;
            self.from_samples = self.samples;
            return;
        }
        if t - self.measured_at < 500_000_000 {
            return;
        }
        let mut info = self.sh.info.lock();
        info.measured_rate = (self.samples - self.from_samples) as f64 / ((t - self.from_at) as f64 / 1e9);
        self.measured_at = t;
        if self.n > 0 {
            info.level_dbfs = (10.0 * (self.sum / self.n as f64).max(1e-20).log10()) as f32;
            info.peak_dbfs = (10.0 * (self.peak as f64).max(1e-20).log10()) as f32;
        }
        self.sum = 0.0;
        self.peak = 0.0;
        self.n = 0;
    }
}
