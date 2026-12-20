//! Streams: an RSP (an RSPduo's tuner) opened through the API, its samples handed over as [`Block`]s on a channel,
//! retuned and its gain set while it runs; ported from ubersdr-skimmer's `SdrplayRadio` (`src/sdrplay.cpp`).
//!
//! One session per RSP in this process: an RSPduo's two tuners, both streaming here, share it in the RSPduo's
//! dual-tuner mode (low IF, 2 MS/s, each tuner its own window), one alone has single-tuner mode (any window), and a
//! tuner whose other one another program has as master is taken as a slave (low IF at the master's ADC rate). A
//! tuner opened or closed beside the other one starts the session again in its new mode (the other's stream sees a
//! gap). The API calls back on its own thread with 16-bit I and Q: the callback converts them to [`Complex32`] at
//! full scale 1.0, gathers about 10 ms a block and hands it over without waiting (a full channel drops the block,
//! counted). Each block says the frequency it was tuned to and the gain ahead of the ADC as the API said it
//! (`currGain`), both changed at the block the API marks the change in (`rfChanged`, `grChanged`), or 200 ms on if
//! it marks none; the API's own AGC marks nothing and its steps are taken as they are said. Sample numbers run on
//! from the API's (`firstSampleNum`, its 32 bits unwrapped), so lost samples show as a jump and a gap; a restart of
//! the stream is a gap too. A session's thread watches for removal and silence (3 s), each a restart (1, 2, 4 ... 30
//! s apart), and runs ubersdr-skimmer's AGC each half second where it is chosen.
//!
//! In the RSPduo's dual-tuner mode the API takes about a second over each gain Update (0.9-1.5 s, against under 1
//! ms on one tuner: RSPduo, API 3.15.1), so a setting there waits behind the AGC's step; [`Stream::status`] never
//! waits. What queued while a stream opened, unread, is let go: its first block is fresh, marked as a gap.

use crate::api::{Lib, Opened, error_text};
use crate::device::{self, Device};
use crate::error::Error;
use crate::ffi::{self, DevParamsT, DeviceParamsT, DeviceT, ReasonExt1T, ReasonT, RxChannelParamsT};
use crate::gain::{Agc, Gain, GainLoop};
use crate::model::{self, Antenna, Model, Port};
use crate::plan::{LOW_IF, LOW_IF_8, Window};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use num_complex::Complex32;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ffi::{c_uint, c_void};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub(crate) fn now_ns() -> i64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

/// A run of samples from the RSP.
#[derive(Clone, Debug)]
pub struct Block {
    /// Its first sample's number: the API's, unwrapped and counted from the stream's first; lost samples are a jump.
    pub first_sample: u64,
    /// I and Q at full scale 1.0 (the API's 16-bit values over 32768).
    pub iq: Vec<Complex32>,
    /// Where the RSP was tuned for these samples (the window's centre).
    pub center_hz: f64,
    /// The gain ahead of the ADC (dB), as the API said it (`currGain`); NaN until it has.
    pub gain_db: f32,
    /// The API said the ADC was overloaded during these samples.
    pub overload: bool,
    /// Samples were lost, or the stream started again, just before these.
    pub gap: bool,
    /// Its first sample's number in the count both of an RSPduo's tuners share in dual-tuner mode (the API's own,
    /// `firstSampleNum`, unwrapped once for both): the same number on both is the same moment, which lines the two
    /// up. It moves on by the samples, lost ones included; a restart may start it again (compare it only between
    /// the two tuners' blocks of one time, never with itself across a gap).
    pub shared: u64,
}

/// How a stream is going.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// Samples came in the last second.
    pub streaming: bool,
    /// "single tuner", "dual tuner", "slave" (an RSPduo's), or "" for other models; "" while not running.
    pub mode: String,
    pub center_hz: f64,
    pub rate: f64,
    /// The window's format ("low IF", "14 bits", "12 bits").
    pub format: String,
    /// The gain ahead of the ADC now (dB, the API's `currGain`); NaN until it has said.
    pub gain_db: f32,
    /// The IF gain reduction and the LNA's (dB), as the API last said them.
    pub gr_db: u32,
    pub lna_gr_db: u32,
    pub lna_state: u8,
    /// The antenna as the user sees it named ("A", "Hi-Z", "50 Ω").
    pub antenna: String,
    pub overload: bool,
    pub overloads: u64,
    pub samples: u64,
    pub blocks: u64,
    pub blocks_dropped: u64,
    pub samples_dropped: u64,
    pub gaps: u64,
    /// The RSP went (unplugged, or the service stopped); it is looked for again.
    pub removed: bool,
    pub restarts: u64,
    pub last_error: Option<String>,
    /// The rate measured against this computer's clock since the stream started.
    pub measured_rate: f64,
    /// The ADC's level (RMS) and peak over the last half second (dBFS).
    pub adc_level_dbfs: f32,
    pub adc_peak_dbfs: f32,
    /// The share of the last half second this crate spent in the API's sample callbacks, and the longest one (ms):
    /// the API loses samples when its callbacks are late.
    pub callback_busy: f32,
    pub callback_max_ms: f32,
}

/// The times a session keeps (tests shorten them).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Timing {
    pub silence_s: f64,
    pub start_timeout_s: f64,
    pub backoff_first_ms: u64,
    pub backoff_max_ms: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { silence_s: 3.0, start_timeout_s: 10.0, backoff_first_ms: 1000, backoff_max_ms: 30_000 }
    }
}

/// The channel's length, in blocks of about 10 ms.
const CHANNEL_BLOCKS: usize = 100;

// --- A stream's feed: what its callbacks keep ------------------------------------------------------------------

struct FeedState {
    rate: f64,
    flush_len: usize,
    have_first: bool,
    next_fsn: u32,
    /// The next sample's number.
    running: u64,
    /// Samples since the session started.
    since_start: u64,
    acc: Vec<Complex32>,
    acc_first: u64,
    acc_shared: u64,
    acc_gap: bool,
    acc_overload: bool,
    center: f64,
    pending_center: Option<(f64, u64)>,
    gain_db: f32,
    pending_gain: Option<(f32, u64)>,
    gain_changing: bool,
    early_mark: bool,
    agc_api: bool,
    overload: bool,
    gr_db: u32,
    lna_gr_db: u32,
    // The ADC's level and peak over half a second, and the rate since the session's first measurement.
    adc_sum: f64,
    adc_peak: i32,
    adc_n: u64,
    measured_at: i64,
    rate_from_at: i64,
    rate_from_samples: u64,
    measured_rate: f64,
    adc_level_db: f32,
    adc_peak_db: f32,
    busy_ns: i64,
    busy_max_ns: i64,
    busy: f32,
    busy_max_ms: f32,
}

/// What a stream's status says of its session, kept apart so that asking never waits on the session (an RSPduo's
/// gain Update in dual-tuner mode takes about a second, under the session's lock).
#[derive(Clone)]
struct Shown {
    running: bool,
    mode: &'static str,
    format: &'static str,
    lna: u8,
    antenna: String,
    window: Window,
    gain: Gain,
    last_error: Option<String>,
}

pub(crate) struct Feed {
    tuner: u8,
    tx: Sender<Block>,
    rx: Receiver<Block>,
    st: Mutex<FeedState>,
    samples: AtomicU64,
    since_begin: AtomicU64,
    blocks: AtomicU64,
    blocks_dropped: AtomicU64,
    samples_dropped: AtomicU64,
    gaps: AtomicU64,
    overloads: AtomicU64,
    overload_events: AtomicU64,
    last_ns: AtomicI64,
    shown: Mutex<Shown>,
}

impl Feed {
    fn new(tuner: u8, w: &Window, g: &Gain) -> Arc<Feed> {
        let (tx, rx) = bounded(CHANNEL_BLOCKS);
        Arc::new(Feed {
            tuner,
            tx,
            rx,
            st: Mutex::new(FeedState {
                rate: w.rate,
                flush_len: (w.rate / 100.0) as usize,
                have_first: false,
                next_fsn: 0,
                running: 0,
                since_start: 0,
                acc: Vec::new(),
                acc_first: 0,
                acc_shared: 0,
                acc_gap: true,
                acc_overload: false,
                center: w.center_hz,
                pending_center: None,
                gain_db: f32::NAN,
                pending_gain: None,
                gain_changing: false,
                early_mark: false,
                agc_api: false,
                overload: false,
                gr_db: 0,
                lna_gr_db: 0,
                adc_sum: 0.0,
                adc_peak: 0,
                adc_n: 0,
                measured_at: 0,
                rate_from_at: 0,
                rate_from_samples: 0,
                measured_rate: 0.0,
                adc_level_db: -200.0,
                adc_peak_db: -200.0,
                busy_ns: 0,
                busy_max_ns: 0,
                busy: 0.0,
                busy_max_ms: 0.0,
            }),
            samples: AtomicU64::new(0),
            since_begin: AtomicU64::new(0),
            blocks: AtomicU64::new(0),
            blocks_dropped: AtomicU64::new(0),
            samples_dropped: AtomicU64::new(0),
            gaps: AtomicU64::new(0),
            overloads: AtomicU64::new(0),
            overload_events: AtomicU64::new(0),
            last_ns: AtomicI64::new(now_ns()),
            shown: Mutex::new(Shown {
                running: false,
                mode: "",
                format: w.format().name,
                lna: 0,
                antenna: String::new(),
                window: w.clone(),
                gain: g.clone(),
                last_error: None,
            }),
        })
    }

    /// The session (re)starts: a gap before the next samples, its own rate and levels measured afresh.
    fn begin(&self, w: &Window, agc_api: bool) {
        let mut s = self.st.lock();
        self.flush(&mut s);
        s.rate = w.rate;
        s.flush_len = (w.rate / 100.0).max(1.0) as usize;
        s.have_first = false;
        s.since_start = 0;
        s.acc_gap = true;
        s.center = w.center_hz;
        s.pending_center = None;
        s.pending_gain = None;
        s.gain_changing = false;
        s.early_mark = false;
        s.agc_api = agc_api;
        s.overload = false;
        s.acc_overload = false;
        s.adc_sum = 0.0;
        s.adc_peak = 0;
        s.adc_n = 0;
        s.measured_at = 0;
        s.measured_rate = 0.0;
        s.adc_level_db = -200.0;
        s.adc_peak_db = -200.0;
        self.since_begin.store(0, Relaxed);
        self.last_ns.store(now_ns(), Relaxed);
    }

    /// A new stream's start: what queued while it started (no one could read it yet) let go, the next block marked
    /// as following a gap, and nothing counted as dropped.
    fn fresh(&self) {
        let mut s = self.st.lock();
        while self.rx.try_recv().is_ok() {}
        s.acc_gap = true;
        self.blocks.store(0, Relaxed);
        self.blocks_dropped.store(0, Relaxed);
        self.samples_dropped.store(0, Relaxed);
    }

    /// Hands over what is gathered, if anything; a full channel drops it (counted).
    fn flush(&self, s: &mut FeedState) {
        if s.acc.is_empty() {
            return;
        }
        let iq = std::mem::replace(&mut s.acc, Vec::with_capacity(s.flush_len + 4096));
        let n = iq.len() as u64;
        let b = Block {
            first_sample: s.acc_first,
            shared: s.acc_shared,
            iq,
            center_hz: s.center,
            gain_db: s.gain_db,
            overload: s.acc_overload,
            gap: s.acc_gap,
        };
        s.acc_gap = false;
        s.acc_overload = s.overload;
        match self.tx.try_send(b) {
            Ok(()) => {
                self.blocks.fetch_add(1, Relaxed);
            }
            Err(TrySendError::Full(_)) => {
                self.blocks_dropped.fetch_add(1, Relaxed);
                self.samples_dropped.fetch_add(n, Relaxed);
                // The next block handed over follows lost samples.
                s.acc_gap = true;
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    fn on_stream(&self, xi: &[i16], xq: &[i16], p: &ffi::StreamCbParamsT, reset: bool, shared: u64) {
        let n = xi.len().min(xq.len());
        let now = now_ns();
        self.last_ns.store(now, Relaxed);
        self.samples.fetch_add(n as u64, Relaxed);
        self.since_begin.fetch_add(n as u64, Relaxed);
        let mut s = self.st.lock();
        let s = &mut *s;
        let fsn = p.firstSampleNum;
        let jumped = s.have_first && fsn != s.next_fsn;
        let gap = reset || jumped;
        let mut lost = 0u64;
        if jumped && !reset {
            let d = fsn.wrapping_sub(s.next_fsn);
            if d < 1 << 31 {
                lost = d as u64;
            }
        }
        s.have_first = true;
        s.next_fsn = fsn.wrapping_add(n as u32);
        if gap && s.since_start > 0 {
            // (The API's first quarter second may skip: its start, not a loss.)
            if s.since_start as f64 > s.rate / 4.0 {
                self.gaps.fetch_add(1, Relaxed);
            }
            self.flush(s);
            s.acc_gap = true;
            s.running += lost;
        }
        // A retune or a gain set takes effect at the block the API marks, or 200 ms on.
        let late = (s.rate / 5.0) as u64;
        if let Some((c, at)) = s.pending_center
            && (p.rfChanged != 0 || s.running.saturating_sub(at) > late)
        {
            self.flush(s);
            s.center = c;
            s.pending_center = None;
        }
        if p.grChanged != 0 && s.pending_gain.is_none() && s.gain_changing {
            s.early_mark = true;
        }
        if let Some((g, at)) = s.pending_gain
            && (p.grChanged != 0 || s.running.saturating_sub(at) > late)
        {
            self.flush(s);
            s.gain_db = g;
            s.pending_gain = None;
        }
        if s.acc.is_empty() {
            s.acc_first = s.running;
            s.acc_shared = shared;
            s.acc.reserve(s.flush_len + 4096);
        }
        let mut sum = 0f64;
        let mut peak = s.adc_peak;
        for k in 0..n {
            let (i, q) = (xi[k], xq[k]);
            s.acc.push(Complex32::new(i as f32 / 32768.0, q as f32 / 32768.0));
            sum += (i as f64) * (i as f64) + (q as f64) * (q as f64);
            peak = peak.max((i as i32).abs()).max((q as i32).abs());
        }
        s.adc_sum += sum;
        s.adc_peak = peak;
        s.adc_n += n as u64;
        s.running += n as u64;
        s.since_start += n as u64;
        if s.acc.len() >= s.flush_len {
            self.flush(s);
        }
        let took = now_ns() - now;
        s.busy_ns += took;
        s.busy_max_ns = s.busy_max_ns.max(took);
        self.measure(s, now);
    }

    fn measure(&self, s: &mut FeedState, t: i64) {
        if s.measured_at == 0 {
            s.measured_at = t;
            s.rate_from_at = t;
            s.rate_from_samples = self.samples.load(Relaxed);
            return;
        }
        if ((t - s.measured_at) as f64) / 1e9 < 0.5 {
            return;
        }
        s.measured_rate =
            (self.samples.load(Relaxed) - s.rate_from_samples) as f64 / ((t - s.rate_from_at) as f64 / 1e9);
        s.busy = (s.busy_ns as f64 / (t - s.measured_at) as f64) as f32;
        s.busy_max_ms = s.busy_max_ns as f32 / 1e6;
        s.busy_ns = 0;
        s.busy_max_ns = 0;
        s.measured_at = t;
        if s.adc_n > 0 {
            s.adc_level_db =
                (10.0 * (s.adc_sum / (2.0 * s.adc_n as f64) / (32768.0 * 32768.0)).max(1e-20).log10()) as f32;
            s.adc_peak_db = (20.0 * (s.adc_peak.max(1) as f64 / 32768.0).log10()) as f32;
        }
        s.adc_sum = 0.0;
        s.adc_peak = 0;
        s.adc_n = 0;
    }

    fn on_gain(&self, g: &ffi::GainCbParamT) {
        let mut s = self.st.lock();
        let s = &mut *s;
        s.gr_db = g.gRdB;
        s.lna_gr_db = g.lnaGRdB;
        let curr = g.currGain as f32;
        let first = s.since_start == 0 && s.acc.is_empty();
        if s.agc_api || first || s.early_mark {
            self.flush(s);
            s.gain_db = curr;
            s.early_mark = false;
            s.pending_gain = None;
        } else {
            s.pending_gain = Some((curr, s.running));
        }
    }

    fn on_overload(&self, detected: bool) {
        let mut s = self.st.lock();
        if detected {
            self.overloads.fetch_add(1, Relaxed);
            self.overload_events.fetch_add(1, Relaxed);
            if !s.overload {
                self.flush(&mut s);
                s.acc_overload = true;
            }
            s.overload = true;
        } else {
            s.overload = false;
        }
    }

    /// A gain is about to be set (Update not returned yet): its mark may come before its event.
    fn gain_changing(&self, on: bool) {
        let mut s = self.st.lock();
        s.gain_changing = on;
        if !on {
            s.early_mark = false;
        }
    }

    fn expect_center(&self, c: f64) {
        let mut s = self.st.lock();
        let at = s.running;
        s.pending_center = Some((c, at));
    }

    fn cancel_center(&self) {
        self.st.lock().pending_center = None;
    }

    fn set_agc_api(&self, on: bool) {
        self.st.lock().agc_api = on;
    }

    /// The last half second's ADC level and peak, once measured after `after` (ns).
    fn adc_after(&self, after: i64) -> Option<(f64, f64)> {
        let s = self.st.lock();
        if s.measured_at <= after || s.adc_level_db <= -199.0 {
            return None;
        }
        Some((s.adc_level_db as f64, s.adc_peak_db as f64))
    }
}

// --- The API's callbacks ---------------------------------------------------------------------------------------

/// What the callbacks are given (Init's context): the feeds by tuner, the overloads to acknowledge, and
/// the sample count both tuners share.
struct CbCtx {
    dual: bool,
    feeds: [Option<Arc<Feed>>; 2],
    removed: Arc<AtomicBool>,
    count: Mutex<SharedCount>,
    /// An overload said on tuner A (0) or B (1), to be acknowledged: by the supervisor, never from the callback,
    /// whose thread an Update would hold (a second in dual-tuner mode; with another thread's Update under way, until
    /// the service gives up on both: ServiceNotResponding).
    ack: [AtomicBool; 2],
}

/// The API's 32-bit sample number unwrapped once for both tuners (each callback's against the latest either has
/// seen, so the two agree), started afresh beyond the old at each (re)start, whose count begins again.
#[derive(Default)]
pub(crate) struct SharedCount {
    last: Option<(u32, u64)>,
    base: u64,
}

impl SharedCount {
    pub(crate) fn at(&mut self, fsn: u32) -> u64 {
        match self.last {
            None => {
                let u = self.base + fsn as u64;
                self.last = Some((fsn, u));
                u
            }
            Some((raw, u)) => {
                // (the other tuner's callback may be a little behind: a signed step)
                let v = (u as i64 + fsn.wrapping_sub(raw) as i32 as i64).max(0) as u64;
                if v > u {
                    self.last = Some((fsn, v));
                }
                v
            }
        }
    }

    /// The API starts again (its count from about 0): carried on from well beyond the old.
    pub(crate) fn restart(&mut self) {
        if let Some((_, u)) = self.last.take() {
            self.base = u + (1u64 << 33);
        }
    }
}

impl CbCtx {
    /// The feed an API tuner's callbacks are for: by its number in dual-tuner mode, else the one there is.
    fn feed_for(&self, api_tuner: ffi::TunerSelectT) -> Option<&Arc<Feed>> {
        if self.dual {
            self.feeds[if api_tuner == ffi::TUNER_B { 1 } else { 0 }].as_ref()
        } else {
            self.feeds.iter().flatten().next()
        }
    }
}

unsafe fn samples<'a>(xi: *mut i16, xq: *mut i16, n: c_uint) -> (&'a [i16], &'a [i16]) {
    if xi.is_null() || xq.is_null() || n == 0 {
        return (&[], &[]);
    }
    unsafe { (std::slice::from_raw_parts(xi, n as usize), std::slice::from_raw_parts(xq, n as usize)) }
}

unsafe extern "C" fn stream_a(
    xi: *mut i16,
    xq: *mut i16,
    p: *mut ffi::StreamCbParamsT,
    n: c_uint,
    reset: c_uint,
    ctx: *mut c_void,
) {
    let c = unsafe { &*(ctx as *const CbCtx) };
    if let (Some(f), Some(p)) = (c.feed_for(ffi::TUNER_A), unsafe { p.as_ref() }) {
        let (i, q) = unsafe { samples(xi, xq, n) };
        let shared = c.count.lock().at(p.firstSampleNum);
        f.on_stream(i, q, p, reset != 0, shared);
    }
}

unsafe extern "C" fn stream_b(
    xi: *mut i16,
    xq: *mut i16,
    p: *mut ffi::StreamCbParamsT,
    n: c_uint,
    reset: c_uint,
    ctx: *mut c_void,
) {
    let c = unsafe { &*(ctx as *const CbCtx) };
    if let (Some(f), Some(p)) = (c.feed_for(ffi::TUNER_B), unsafe { p.as_ref() }) {
        let (i, q) = unsafe { samples(xi, xq, n) };
        let shared = c.count.lock().at(p.firstSampleNum);
        f.on_stream(i, q, p, reset != 0, shared);
    }
}

unsafe extern "C" fn event(id: ffi::EventT, tuner: ffi::TunerSelectT, p: *mut ffi::EventParamsT, ctx: *mut c_void) {
    let c = unsafe { &*(ctx as *const CbCtx) };
    let f = c.feed_for(tuner);
    match id {
        ffi::EVENT_GAIN_CHANGE => {
            if let (Some(f), Some(p)) = (f, unsafe { p.as_ref() }) {
                f.on_gain(unsafe { &p.gainParams });
            }
        }
        ffi::EVENT_POWER_OVERLOAD_CHANGE => {
            if let (Some(f), Some(p)) = (f, unsafe { p.as_ref() }) {
                f.on_overload(unsafe { p.powerOverloadParams.powerOverloadChangeType } == ffi::OVERLOAD_DETECTED);
            }
            // The API waits for this before it says the next: the supervisor's to give.
            c.ack[(tuner == ffi::TUNER_B) as usize].store(true, Relaxed);
        }
        ffi::EVENT_DEVICE_REMOVED | ffi::EVENT_DEVICE_FAILURE => c.removed.store(true, Relaxed),
        ffi::EVENT_RSPDUO_MODE_CHANGE => {
            // A slave's master gone: its stream with it.
            if let Some(p) = unsafe { p.as_ref() } {
                let t = unsafe { p.rspDuoModeParams.modeChangeType };
                if t == 5 {
                    c.removed.store(true, Relaxed);
                }
            }
        }
        _ => {}
    }
}

// --- Choosing the device and setting it ------------------------------------------------------------------------

/// How an RSPduo is run (other models: Single).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mode {
    Single,
    Dual,
    /// Beside another program's master, at its ADC rate.
    Slave(f64),
}

impl Mode {
    fn word(self, m: Model) -> &'static str {
        if !m.is_duo() {
            return "";
        }
        match self {
            Mode::Single => "single tuner",
            Mode::Dual => "dual tuner",
            Mode::Slave(_) => "slave",
        }
    }
}

/// The device chosen from the API's list for the tuners wanted (1, 2 or both), made ready for SelectDevice.
pub(crate) fn choose(list: &[DeviceT], serial: &str, tuners: &[u8]) -> Result<(DeviceT, Mode), Error> {
    let listed: Vec<String> = list
        .iter()
        .filter(|d| d.valid != 0)
        .map(|d| format!("{} ({})", d.serial(), Model::of_hw(d.hwVer).name()))
        .collect();
    let Some(found) = list.iter().find(|d| d.valid != 0 && d.serial().eq_ignore_ascii_case(serial)) else {
        return Err(Error::NotFound(format!(
            "no RSP {serial}: the SDRplay API lists {} (another program may have it)",
            if listed.is_empty() { "none".to_string() } else { listed.join(", ") }
        )));
    };
    let mut dev = *found;
    let m = Model::of_hw(dev.hwVer);
    if !m.is_duo() {
        if tuners.contains(&2) {
            return Err(Error::Refused(format!("an {} has one tuner: only an RSPduo has a tuner 2", m.name())));
        }
        return Ok((dev, Mode::Single));
    }
    if tuners.len() == 2 {
        if dev.tuner != ffi::TUNER_BOTH || dev.rspDuoMode & ffi::RSPDUO_MODE_DUAL_TUNER == 0 {
            return Err(Error::InUse("the RSPduo is not free for both its tuners (another program has one)".into()));
        }
        dev.tuner = ffi::TUNER_BOTH;
        dev.rspDuoMode = ffi::RSPDUO_MODE_DUAL_TUNER;
        dev.rspDuoSampleFreq = LOW_IF.fs;
        return Ok((dev, Mode::Dual));
    }
    let t = tuners[0];
    let want = if t == 2 { ffi::TUNER_B } else { ffi::TUNER_A };
    if dev.tuner & want == 0 {
        return Err(Error::InUse(format!("the RSPduo's tuner {t} is not free (another program has it)")));
    }
    if dev.rspDuoMode & ffi::RSPDUO_MODE_SINGLE_TUNER != 0 {
        dev.tuner = want;
        dev.rspDuoMode = ffi::RSPDUO_MODE_SINGLE_TUNER;
        return Ok((dev, Mode::Single));
    }
    if dev.rspDuoMode & ffi::RSPDUO_MODE_SLAVE != 0 {
        dev.tuner = want;
        dev.rspDuoMode = ffi::RSPDUO_MODE_SLAVE;
        let fs = dev.rspDuoSampleFreq;
        return Ok((dev, Mode::Slave(fs)));
    }
    Err(Error::InUse(format!("the RSPduo's tuner {t} is not free (another program has it)")))
}

/// A tuner's port for the gain's antenna, checked against the model and the window.
fn port_for(m: Model, tuner: u8, g: &Gain, w: &Window) -> Result<Port, Error> {
    let Some(p) = model::port(m, tuner, g.antenna) else {
        let have: Vec<String> =
            model::ports(m, tuner).iter().map(|p| format!("{} ({})", p.antenna.word(), p.label)).collect();
        let a = g.antenna.map(|a| a.word()).unwrap_or("");
        let whose = if m.is_duo() { format!("{}'s tuner {tuner}", m.name()) } else { m.name().to_string() };
        return Err(Error::Refused(format!("an {whose} has no antenna {a}: it has {}", have.join(", "))));
    };
    if w.usable_hi_hz > p.max_hz {
        return Err(Error::Refused(format!("{} receives up to {:.0} MHz", p.label, p.max_hz / 1e6)));
    }
    Ok(p)
}

/// A channel's parameters for a tuner's window, gain and port (ubersdr-skimmer's `set_channel`).
fn set_channel(ch: &mut RxChannelParamsT, m: Model, tuner: u8, w: &Window, g: &Gain, port: &Port) -> u8 {
    let f = w.format();
    let hiz = port.antenna == Antenna::HiZ;
    ch.tunerParams.bwType = f.bw_khz;
    ch.tunerParams.ifType = f.if_khz;
    ch.tunerParams.loMode = ffi::LO_AUTO;
    ch.tunerParams.rfFreq.rfHz = w.center_hz;
    ch.tunerParams.gain.minGr = ffi::NORMAL_MIN_GR;
    let lna = model::lna_state_for(m, hiz, w.center_hz, g.lna_state);
    ch.tunerParams.gain.LNAstate = lna;
    ch.tunerParams.gain.gRdB = g.gr() as i32;
    ch.ctrlParams.decimation.enable = 0;
    ch.ctrlParams.decimation.decimationFactor = 1;
    ch.ctrlParams.dcOffset.DCenable = 1;
    ch.ctrlParams.dcOffset.IQenable = 1;
    set_agc(&mut ch.ctrlParams.agc, g.agc);
    ch.ctrlParams.adsbMode = ffi::ADSB_DECIMATION;
    match m {
        Model::Rsp1a | Model::Rsp1b => ch.rsp1aTunerParams.biasTEnable = g.bias_t as u8,
        Model::Rsp2 => {
            ch.rsp2TunerParams.amPortSel = if hiz { ffi::AMPORT_1 } else { ffi::AMPORT_2 };
            ch.rsp2TunerParams.antennaSel =
                if port.antenna == Antenna::B { ffi::RSP2_ANTENNA_B } else { ffi::RSP2_ANTENNA_A };
            ch.rsp2TunerParams.rfNotchEnable = g.notch_broadcast as u8;
            ch.rsp2TunerParams.biasTEnable = g.bias_t as u8;
        }
        Model::RspDuo => {
            if tuner == 1 {
                ch.rspDuoTunerParams.tuner1AmPortSel = if hiz { ffi::AMPORT_1 } else { ffi::AMPORT_2 };
                ch.rspDuoTunerParams.tuner1AmNotchEnable = g.notch_am as u8;
            } else {
                ch.rspDuoTunerParams.biasTEnable = g.bias_t as u8;
            }
            ch.rspDuoTunerParams.rfNotchEnable = g.notch_broadcast as u8;
            ch.rspDuoTunerParams.rfDabNotchEnable = g.notch_dab as u8;
        }
        _ => {}
    }
    lna
}

fn set_agc(a: &mut ffi::AgcT, agc: Agc) {
    match agc {
        // The API's AGC off: its steps are not marked in the samples.
        Agc::Off | Agc::Loop => a.enable = ffi::AGC_DISABLE,
        Agc::Api { setpoint_dbfs } => {
            a.enable = ffi::AGC_50HZ;
            a.setPoint_dBfs = setpoint_dbfs;
            a.attack_ms = 0;
            a.decay_ms = 0;
            a.decay_delay_ms = 0;
            a.decay_threshold_dB = 0;
            a.syncUpdate = 0;
        }
    }
}

/// The device-wide parameters (ubersdr-skimmer's): the ADC's rate, no ppm, the model's notches, the RSPdx's antenna
/// and bias-T.
fn set_dev(dp: &mut DevParamsT, m: Model, fs: f64, g: &Gain, port: &Port) {
    dp.fsFreq.fsHz = fs;
    dp.ppm = 0.0;
    match m {
        Model::Rsp1a | Model::Rsp1b => {
            dp.rsp1aParams.rfNotchEnable = g.notch_broadcast as u8;
            dp.rsp1aParams.rfDabNotchEnable = g.notch_dab as u8;
        }
        Model::RspDx | Model::RspDxR2 => {
            dp.rspDxParams.antennaSel = match port.antenna {
                Antenna::C => ffi::RSPDX_ANTENNA_C,
                Antenna::B => ffi::RSPDX_ANTENNA_B,
                _ => ffi::RSPDX_ANTENNA_A,
            };
            dp.rspDxParams.hdrEnable = 0;
            dp.rspDxParams.rfNotchEnable = g.notch_broadcast as u8;
            dp.rspDxParams.rfDabNotchEnable = g.notch_dab as u8;
            dp.rspDxParams.biasTEnable = g.bias_t as u8;
        }
        _ => {}
    }
}

/// The Update reasons a change of gain and front end needs on a model's tuner (the second word the RSPdx's).
pub(crate) fn gain_updates(m: Model, tuner: u8, old: &Gain, new: &Gain, gr_or_lna: bool) -> (ReasonT, ReasonExt1T) {
    let mut r: ReasonT = 0;
    let mut x: ReasonExt1T = 0;
    if gr_or_lna {
        r |= ffi::UPDATE_TUNER_GR;
    }
    let api = |a: Agc| match a {
        Agc::Api { setpoint_dbfs } => Some(setpoint_dbfs),
        _ => None,
    };
    if api(old.agc) != api(new.agc) {
        r |= ffi::UPDATE_CTRL_AGC;
    }
    let ant = old.antenna.unwrap_or(Antenna::A) != new.antenna.unwrap_or(Antenna::A);
    let bc = old.notch_broadcast != new.notch_broadcast;
    let dab = old.notch_dab != new.notch_dab;
    let bias = old.bias_t != new.bias_t;
    match m {
        Model::Rsp1a | Model::Rsp1b => {
            if bc {
                r |= ffi::UPDATE_RSP1A_RF_NOTCH;
            }
            if dab {
                r |= ffi::UPDATE_RSP1A_RF_DAB_NOTCH;
            }
            if bias {
                r |= ffi::UPDATE_RSP1A_BIAS_T;
            }
        }
        Model::Rsp2 => {
            if ant {
                r |= ffi::UPDATE_RSP2_ANTENNA | ffi::UPDATE_RSP2_AM_PORT;
            }
            if bc {
                r |= ffi::UPDATE_RSP2_RF_NOTCH;
            }
            if bias {
                r |= ffi::UPDATE_RSP2_BIAS_T;
            }
        }
        Model::RspDuo => {
            if ant && tuner == 1 {
                r |= ffi::UPDATE_RSPDUO_AM_PORT;
            }
            if bc {
                r |= ffi::UPDATE_RSPDUO_RF_NOTCH;
            }
            if dab {
                r |= ffi::UPDATE_RSPDUO_RF_DAB_NOTCH;
            }
            if old.notch_am != new.notch_am && tuner == 1 {
                r |= ffi::UPDATE_RSPDUO_TUNER1_AM_NOTCH;
            }
            if bias && tuner == 2 {
                r |= ffi::UPDATE_RSPDUO_BIAS_T;
            }
        }
        Model::RspDx | Model::RspDxR2 => {
            if ant {
                x |= ffi::UPDATE_RSPDX_ANTENNA;
            }
            if bc {
                x |= ffi::UPDATE_RSPDX_RF_NOTCH;
            }
            if dab {
                x |= ffi::UPDATE_RSPDX_RF_DAB_NOTCH;
            }
            if bias {
                x |= ffi::UPDATE_RSPDX_BIAS_T;
            }
        }
        _ => {}
    }
    (r, x)
}

// --- Sessions --------------------------------------------------------------------------------------------------

struct TunerCfg {
    /// As asked for.
    window: Window,
    gain: Gain,
    feed: Arc<Feed>,
    /// As set while running: the window (a slave's at its master's ADC rate), port, LNA state and IF gain
    /// reduction; the skimmer's AGC and when its last change took effect.
    eff: Window,
    port: Port,
    lna: u8,
    gr: u8,
    gloop: Option<GainLoop>,
    settled: i64,
}

struct Hw {
    dev: Box<DeviceT>,
    params: *mut DeviceParamsT,
    cb: Box<CbCtx>,
    mode: Mode,
    inited: bool,
    began: Instant,
    // (Last: the API closed after the device is let go.)
    _opened: Opened,
}

// The parameters are the API's, written only under the session's lock.
unsafe impl Send for Hw {}

struct SessState {
    tuners: [Option<TunerCfg>; 2],
    hw: Option<Hw>,
    last_error: Option<String>,
    retry_at: Option<Instant>,
    backoff_ms: u64,
}

pub(crate) struct Session {
    serial: String,
    model: Model,
    lib: Arc<Lib>,
    timing: Timing,
    st: Mutex<SessState>,
    removed: Arc<AtomicBool>,
    stop: AtomicBool,
    restarts: AtomicU64,
    sup: Mutex<Option<std::thread::JoinHandle<()>>>,
}

/// Tuner 2's parameters are channel B's, alone or in dual-tuner mode; any other's A's.
fn api_tuner(t: u8) -> ffi::TunerSelectT {
    if t == 2 { ffi::TUNER_B } else { ffi::TUNER_A }
}

impl Session {
    fn api(&self) -> &dyn crate::api::Api {
        &*self.lib.api
    }

    fn channel(&self, hw: &Hw, t: u8) -> *mut RxChannelParamsT {
        let p = unsafe { &*hw.params };
        if t == 2 { p.rxChannelB } else { p.rxChannelA }
    }

    fn open_tuners(st: &SessState) -> Vec<u8> {
        (1..=2u8).filter(|t| st.tuners[*t as usize - 1].is_some()).collect()
    }

    /// The status each stream shows, from the session as it is now.
    fn publish(&self, st: &SessState) {
        let mode = st.hw.as_ref().map(|h| h.mode.word(self.model)).unwrap_or("");
        for c in st.tuners.iter().flatten() {
            *c.feed.shown.lock() = Shown {
                running: st.hw.is_some(),
                mode,
                format: c.eff.format().name,
                lna: c.lna,
                antenna: c.port.label.clone(),
                window: c.window.clone(),
                gain: c.gain.clone(),
                last_error: st.last_error.clone(),
            };
        }
    }

    /// Uninit and release, if running.
    fn stop_hw(&self, st: &mut SessState) {
        if let Some(mut hw) = st.hw.take() {
            unsafe {
                if hw.inited {
                    self.api().uninit(hw.dev.dev);
                }
                self.api().release_device(&mut *hw.dev);
            }
        }
    }

    /// Opens the API, selects the RSP for the tuners open, sets it and starts it; returns once every tuner's
    /// samples come.
    fn start_hw(&self, st: &mut SessState) -> Result<(), Error> {
        let opened = Opened::new(&self.lib)?;
        let api = self.api();
        let tuners = Self::open_tuners(st);
        if tuners.is_empty() {
            return Ok(());
        }
        // Chosen and selected with the device list locked, as the API asks.
        let mut list = [DeviceT::default(); ffi::MAX_DEVICES];
        let mut n: c_uint = 0;
        unsafe { api.lock_device_api() };
        let chosen = (|| {
            let e = unsafe { api.get_devices(list.as_mut_ptr(), &mut n, ffi::MAX_DEVICES as c_uint) };
            if e != ffi::SUCCESS {
                return Err(Error::Api(
                    e,
                    format!("the SDRplay API could not list its devices: {}", error_text(api, e)),
                ));
            }
            let (mut dev, mode) = choose(&list[..(n as usize).min(ffi::MAX_DEVICES)], &self.serial, &tuners)?;
            let e = unsafe { api.select_device(&mut dev) };
            if e != ffi::SUCCESS {
                return Err(Error::InUse(format!(
                    "the RSP could not be had: {} (another program may have it)",
                    error_text(api, e)
                )));
            }
            Ok((dev, mode))
        })();
        unsafe { api.unlock_device_api() };
        let (dev, mode) = chosen?;
        let mut hw = Hw {
            dev: Box::new(dev),
            params: std::ptr::null_mut(),
            cb: Box::new(CbCtx {
                dual: mode == Mode::Dual,
                feeds: [None, None],
                removed: self.removed.clone(),
                count: Mutex::new(SharedCount::default()),
                ack: [AtomicBool::new(false), AtomicBool::new(false)],
            }),
            mode,
            inited: false,
            began: Instant::now(),
            _opened: opened,
        };
        let r = self.set_up(st, &mut hw, &tuners);
        st.hw = Some(hw);
        if r.is_err() {
            self.stop_hw(st);
        }
        r
    }

    fn set_up(&self, st: &mut SessState, hw: &mut Hw, tuners: &[u8]) -> Result<(), Error> {
        let api = self.api();
        let m = self.model;
        // The windows as they will be run, and the antennas.
        for &t in tuners {
            let cfg = st.tuners[t as usize - 1].as_mut().unwrap();
            cfg.eff = match hw.mode {
                Mode::Slave(fs) => {
                    if !cfg.window.is_low_if() {
                        return Err(Error::Refused(format!(
                            "another program has the RSPduo's tuner {} as master: tuner {t} is to be had only \
                             beside it, as a slave, low IF (1.4 MHz)",
                            3 - t
                        )));
                    }
                    cfg.window.with_format(if fs > 7e6 { &LOW_IF_8 } else { &LOW_IF })
                }
                _ => cfg.window.clone(),
            };
            cfg.port = port_for(m, t, &cfg.gain, &cfg.eff)?;
        }
        let mut params: *mut DeviceParamsT = std::ptr::null_mut();
        let e = unsafe { api.get_device_params(hw.dev.dev, &mut params) };
        if e != ffi::SUCCESS || params.is_null() {
            return Err(Error::Api(
                e,
                format!("the SDRplay API gave no parameters for the RSP: {}", error_text(api, e)),
            ));
        }
        hw.params = params;
        let first = st.tuners[tuners[0] as usize - 1].as_ref().unwrap();
        let dp = unsafe { (*params).devParams };
        if !dp.is_null() && !matches!(hw.mode, Mode::Slave(_)) {
            let fs = if hw.mode == Mode::Dual { LOW_IF.fs } else { first.eff.format().fs };
            set_dev(unsafe { &mut *dp }, m, fs, &first.gain, &first.port);
        }
        for &t in tuners {
            let ch = self.channel(hw, t);
            if ch.is_null() {
                return Err(Error::Api(ffi::FAIL, format!("the SDRplay API gave no parameters for tuner {t}")));
            }
            let cfg = st.tuners[t as usize - 1].as_mut().unwrap();
            cfg.lna = set_channel(unsafe { &mut *ch }, m, t, &cfg.eff, &cfg.gain, &cfg.port);
            cfg.gr = cfg.gain.gr();
            cfg.feed.begin(&cfg.eff, matches!(cfg.gain.agc, Agc::Api { .. }));
            hw.cb.feeds[t as usize - 1] = Some(cfg.feed.clone());
        }
        self.removed.store(false, Relaxed);
        hw.cb.count.lock().restart();
        let mut cbs =
            ffi::CallbackFnsT { StreamACbFn: Some(stream_a), StreamBCbFn: Some(stream_b), EventCbFn: Some(event) };
        let ctx = &*hw.cb as *const CbCtx as *mut c_void;
        let e = unsafe { api.init(hw.dev.dev, &mut cbs, ctx) };
        if e != ffi::SUCCESS {
            return Err(Error::Api(e, format!("the RSP would not start: {}", error_text(api, e))));
        }
        hw.inited = true;
        if hw.mode == Mode::Dual {
            // Dual-tuner Init gives tuner B tuner A's settings: B's own, again.
            let cfg = st.tuners[1].as_mut().unwrap();
            let ch = self.channel(hw, 2);
            cfg.lna = set_channel(unsafe { &mut *ch }, m, 2, &cfg.eff, &cfg.gain, &cfg.port);
            let a = st.tuners[0].as_ref().unwrap();
            let b = st.tuners[1].as_ref().unwrap();
            let mut reasons = ffi::UPDATE_TUNER_FRF | ffi::UPDATE_TUNER_GR | ffi::UPDATE_CTRL_AGC;
            if a.gain.notch_broadcast || b.gain.notch_broadcast {
                reasons |= ffi::UPDATE_RSPDUO_RF_NOTCH;
            }
            if a.gain.notch_dab || b.gain.notch_dab {
                reasons |= ffi::UPDATE_RSPDUO_RF_DAB_NOTCH;
            }
            if b.gain.bias_t {
                reasons |= ffi::UPDATE_RSPDUO_BIAS_T;
            }
            let e = unsafe { api.update(hw.dev.dev, ffi::TUNER_B, reasons, ffi::UPDATE_EXT1_NONE) };
            if e != ffi::SUCCESS {
                return Err(Error::Api(e, format!("the RSPduo's tuner 2 could not be set: {}", error_text(api, e))));
            }
        }
        // Streaming once every tuner's samples come.
        let t0 = Instant::now();
        loop {
            if tuners.iter().all(|&t| st.tuners[t as usize - 1].as_ref().unwrap().feed.since_begin.load(Relaxed) > 0) {
                break;
            }
            if self.removed.load(Relaxed) {
                return Err(Error::Removed);
            }
            if t0.elapsed().as_secs_f64() > self.timing.start_timeout_s {
                return Err(Error::NoSamples(self.timing.start_timeout_s));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // The skimmer's AGC where chosen, from the gain as set.
        for &t in tuners {
            let cfg = st.tuners[t as usize - 1].as_mut().unwrap();
            cfg.gloop = (cfg.gain.agc == Agc::Loop).then(|| {
                let hiz = cfg.port.antenna == Antenna::HiZ;
                GainLoop::new(cfg.gr, cfg.lna, cfg.lna, model::max_lna(m, hiz, cfg.eff.center_hz))
            });
            cfg.settled = now_ns();
        }
        Ok(())
    }

    /// A session's thread: removal and silence each a restart, a session that failed tried again, the skimmer's
    /// AGC each half second.
    fn supervise(self: Arc<Self>) {
        while !self.stop.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            let mut st = self.st.lock();
            if self.stop.load(Relaxed) || Self::open_tuners(&st).is_empty() {
                break;
            }
            self.tick(&mut st);
            self.publish(&st);
        }
    }

    fn tick(&self, st: &mut SessState) {
        if st.hw.is_none() {
            if st.retry_at.is_some_and(|t| Instant::now() < t) {
                return;
            }
            match self.start_hw(st) {
                Ok(()) => {
                    st.last_error = None;
                    st.retry_at = None;
                }
                Err(e) => self.failed(st, e.to_string(), false),
            }
            return;
        }
        if self.removed.load(Relaxed) {
            self.failed(st, Error::Removed.to_string(), true);
            return;
        }
        self.acknowledge(st);
        let now = now_ns();
        let silent = st
            .tuners
            .iter()
            .flatten()
            .find(|c| (now - c.feed.last_ns.load(Relaxed)) as f64 / 1e9 > self.timing.silence_s)
            .map(|c| c.feed.tuner);
        if let Some(t) = silent {
            let why = format!("tuner {t} sent nothing for {:.0} s", self.timing.silence_s);
            self.failed(st, why, true);
            return;
        }
        self.run_loops(st, now);
    }

    /// The overloads the callback was told of, acknowledged (with the session's lock held, as every Update is).
    fn acknowledge(&self, st: &SessState) {
        let Some(hw) = st.hw.as_ref() else { return };
        for (k, tuner) in [(0, ffi::TUNER_A), (1, ffi::TUNER_B)] {
            if hw.cb.ack[k].swap(false, Relaxed) {
                unsafe {
                    self.api().update(hw.dev.dev, tuner, ffi::UPDATE_CTRL_OVERLOAD_MSG_ACK, ffi::UPDATE_EXT1_NONE)
                };
            }
        }
    }

    /// A session ended (or would not start): said, and tried again after the backoff (1 s, doubling to 30; back to
    /// 1 after a session that ran a minute).
    fn failed(&self, st: &mut SessState, why: String, was_running: bool) {
        if was_running {
            if st.hw.as_ref().is_some_and(|h| h.began.elapsed() > Duration::from_secs(60)) {
                st.backoff_ms = self.timing.backoff_first_ms;
            }
            self.stop_hw(st);
            self.restarts.fetch_add(1, Relaxed);
        }
        st.last_error = Some(why);
        st.retry_at = Some(Instant::now() + Duration::from_millis(st.backoff_ms));
        st.backoff_ms = (st.backoff_ms * 2).min(self.timing.backoff_max_ms);
    }

    fn run_loops(&self, st: &mut SessState, now: i64) {
        let Some(hw) = st.hw.as_ref() else { return };
        let dev = hw.dev.dev;
        let chans: Vec<*mut RxChannelParamsT> = (1..=2u8).map(|t| self.channel(hw, t)).collect();
        for cfg in st.tuners.iter_mut().flatten() {
            let Some(gl) = cfg.gloop.as_mut() else { continue };
            // A measurement wholly after the last change took effect.
            let Some((rms, peak)) = cfg.feed.adc_after(cfg.settled + 600_000_000) else { continue };
            cfg.settled = now - 600_000_000;
            let overload = cfg.feed.overload_events.swap(0, Relaxed) > 0;
            let Some(set) = gl.step(rms, peak, overload) else { continue };
            let ch = chans[cfg.feed.tuner as usize - 1];
            if ch.is_null() {
                continue;
            }
            let ch = unsafe { &mut *ch };
            let (gr0, lna0) = (ch.tunerParams.gain.gRdB, ch.tunerParams.gain.LNAstate);
            ch.tunerParams.gain.gRdB = set.gr as i32;
            ch.tunerParams.gain.LNAstate = set.lna;
            cfg.feed.gain_changing(true);
            let e = unsafe {
                self.api().update(dev, api_tuner(cfg.feed.tuner), ffi::UPDATE_TUNER_GR, ffi::UPDATE_EXT1_NONE)
            };
            cfg.feed.gain_changing(false);
            if e == ffi::SUCCESS {
                cfg.gr = set.gr;
                cfg.lna = set.lna;
                // (From when the Update returned: an RSPduo's in dual-tuner mode takes about a second.)
                cfg.settled = now_ns();
            } else {
                ch.tunerParams.gain.gRdB = gr0;
                ch.tunerParams.gain.LNAstate = lna0;
            }
            // One Update a pass (the session's lock is held through it); the other tuner's at the next.
            break;
        }
    }

    fn shutdown(&self) {
        self.stop.store(true, Relaxed);
        if let Some(h) = self.sup.lock().take() {
            let _ = h.join();
        }
        let mut st = self.st.lock();
        self.stop_hw(&mut st);
    }
}

// --- The context: the API and the sessions in this process -----------------------------------------------------

pub(crate) struct Ctx {
    /// None: the installed API.
    pub(crate) lib: Option<Arc<Lib>>,
    pub(crate) usb: fn() -> Result<Vec<crate::usb::UsbRsp>, String>,
    pub(crate) timing: Timing,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
}

impl Ctx {
    pub(crate) fn new(lib: Option<Arc<Lib>>) -> Ctx {
        Ctx { lib, usb: crate::usb::usb_rsps, timing: Timing::default(), sessions: Mutex::new(HashMap::new()) }
    }

    pub(crate) fn lib(&self) -> Result<Arc<Lib>, Error> {
        match &self.lib {
            Some(l) => Ok(l.clone()),
            None => crate::api::installed(),
        }
    }

    /// The devices the API lists, with those streaming here marked.
    pub(crate) fn devices(&self) -> Result<Vec<Device>, Error> {
        let lib = self.lib()?;
        let _op = Opened::new(&lib)?;
        let api = &*lib.api;
        let mut list = [DeviceT::default(); ffi::MAX_DEVICES];
        let mut n: c_uint = 0;
        unsafe { api.lock_device_api() };
        let e = unsafe { api.get_devices(list.as_mut_ptr(), &mut n, ffi::MAX_DEVICES as c_uint) };
        unsafe { api.unlock_device_api() };
        if e != ffi::SUCCESS {
            return Err(Error::Api(e, format!("the SDRplay API could not list its devices: {}", error_text(api, e))));
        }
        let mut out: Vec<Device> = list[..(n as usize).min(ffi::MAX_DEVICES)]
            .iter()
            .filter(|d| d.valid != 0)
            .flat_map(device::listed)
            .collect();
        for s in self.sessions.lock().values() {
            let st = s.st.lock();
            let open = Session::open_tuners(&st);
            // (A slave's other tuner is another program's.)
            let slave = st.hw.as_ref().is_some_and(|h| matches!(h.mode, Mode::Slave(_)));
            drop(st);
            let duo = s.model.is_duo();
            for t in if duo { vec![1u8, 2] } else { vec![1u8] } {
                let tuner = duo.then_some(t);
                let here = open.contains(&t);
                let other_here = duo && open.contains(&(3 - t)) && !slave;
                if !here && !other_here {
                    continue;
                }
                let i = match out.iter().position(|d| d.serial.eq_ignore_ascii_case(&s.serial) && d.tuner == tuner) {
                    Some(i) => i,
                    None => {
                        out.push(Device {
                            serial: s.serial.clone(),
                            model: s.model.name().into(),
                            kind: s.model,
                            tuner,
                            in_use: false,
                            detail: String::new(),
                            other_tuner_in_use: false,
                            slave: false,
                        });
                        out.len() - 1
                    }
                };
                let d = &mut out[i];
                if here {
                    d.in_use = true;
                    d.detail = "streaming here".into();
                    d.other_tuner_in_use = other_here;
                } else if other_here {
                    d.in_use = false;
                    d.other_tuner_in_use = true;
                    d.detail = "free: opening it here puts the RSPduo in dual-tuner mode, 1.4 MHz (low IF) on each \
                                tuner"
                        .into();
                }
            }
        }
        out.sort_by(|a, b| a.serial.cmp(&b.serial).then(a.tuner.cmp(&b.tuner)));
        Ok(out)
    }

    /// Whether a device's tuner would be beside its other one (here, in dual-tuner mode, or another program's as a
    /// slave): its windows then low IF only.
    pub(crate) fn beside_other(&self, dev: &Device) -> bool {
        if !dev.kind.is_duo() {
            return false;
        }
        if dev.slave {
            return true;
        }
        let t = dev.tuner.unwrap_or(1);
        self.sessions
            .lock()
            .get(&dev.serial.to_ascii_lowercase())
            .is_some_and(|s| s.st.lock().tuners[2 - t as usize].is_some())
    }

    pub(crate) fn open(self: &Arc<Self>, dev: &Device, w: &Window, g: &Gain) -> Result<Stream, Error> {
        let m = dev.kind;
        let t = match (m.is_duo(), dev.tuner) {
            (true, Some(t @ (1 | 2))) => t,
            (true, _) => return Err(Error::Refused("an RSPduo's tuner is 1 or 2".into())),
            (false, None | Some(1)) => 1,
            (false, Some(_)) => {
                return Err(Error::Refused(format!("an {} has one tuner: only an RSPduo has a tuner 2", m.name())));
            }
        };
        let port = port_for(m, t, g, w)?;
        let key = dev.serial.to_ascii_lowercase();
        let feed = Feed::new(t, w, g);
        let cfg = TunerCfg {
            window: w.clone(),
            gain: g.clone(),
            feed: feed.clone(),
            eff: w.clone(),
            port,
            lna: 0,
            gr: g.gr(),
            gloop: None,
            settled: 0,
        };
        let mut sessions = self.sessions.lock();
        if let Some(s) = sessions.get(&key).cloned() {
            if !m.is_duo() {
                return Err(Error::InUse(format!("the {} {} is streaming here already", m.name(), dev.serial)));
            }
            let mut st = s.st.lock();
            if st.hw.as_ref().is_some_and(|h| matches!(h.mode, Mode::Slave(_))) {
                return Err(Error::InUse(format!("the RSPduo's tuner {t} is not free (another program has it)")));
            }
            if st.tuners[t as usize - 1].is_some() {
                return Err(Error::InUse(format!("the RSPduo {}'s tuner {t} is streaming here already", dev.serial)));
            }
            let other = st.tuners[2 - t as usize].as_ref().unwrap();
            if !w.is_low_if() || !other.window.is_low_if() {
                let wide = if !w.is_low_if() { t } else { 3 - t };
                return Err(Error::Refused(format!(
                    "in the RSPduo's dual-tuner mode (both its tuners streaming) each tuner takes 1.4 MHz (low IF): \
                     tuner {wide}'s window is {:.1} MHz wide",
                    if wide == t { w.format().usable } else { other.window.format().usable } / 1e6
                )));
            }
            st.tuners[t as usize - 1] = Some(cfg);
            s.stop_hw(&mut st);
            if let Err(e) = s.start_hw(&mut st) {
                // Back to the other tuner alone (or left to the session's thread to try again).
                st.tuners[t as usize - 1] = None;
                if let Err(e2) = s.start_hw(&mut st) {
                    s.failed(&mut st, e2.to_string(), false);
                }
                s.publish(&st);
                return Err(e);
            }
            st.last_error = None;
            s.publish(&st);
            drop(st);
            feed.fresh();
            return Ok(Stream { ctx: self.clone(), session: s, feed, tuner: t, dev: dev.clone() });
        }
        let lib = self.lib()?;
        let s = Arc::new(Session {
            serial: dev.serial.clone(),
            model: m,
            lib,
            timing: self.timing,
            st: Mutex::new(SessState {
                tuners: [None, None],
                hw: None,
                last_error: None,
                retry_at: None,
                backoff_ms: self.timing.backoff_first_ms,
            }),
            removed: Arc::new(AtomicBool::new(false)),
            stop: AtomicBool::new(false),
            restarts: AtomicU64::new(0),
            sup: Mutex::new(None),
        });
        {
            let mut st = s.st.lock();
            st.tuners[t as usize - 1] = Some(cfg);
            s.start_hw(&mut st)?;
            s.publish(&st);
        }
        let s2 = s.clone();
        let h = std::thread::Builder::new()
            .name("rsp".into())
            .spawn(move || s2.supervise())
            .map_err(|e| Error::Api(ffi::FAIL, format!("no thread for the RSP: {e}")))?;
        *s.sup.lock() = Some(h);
        sessions.insert(key, s.clone());
        feed.fresh();
        Ok(Stream { ctx: self.clone(), session: s, feed, tuner: t, dev: dev.clone() })
    }

    fn close(&self, serial: &str, tuner: u8) {
        let key = serial.to_ascii_lowercase();
        let mut sessions = self.sessions.lock();
        let Some(s) = sessions.get(&key).cloned() else { return };
        let mut st = s.st.lock();
        st.tuners[tuner as usize - 1] = None;
        if Session::open_tuners(&st).is_empty() {
            drop(st);
            sessions.remove(&key);
            drop(sessions);
            s.shutdown();
            return;
        }
        // The other tuner alone again: single-tuner mode.
        s.stop_hw(&mut st);
        if let Err(e) = s.start_hw(&mut st) {
            s.failed(&mut st, e.to_string(), false);
        }
        s.publish(&st);
    }
}

// --- Streams ---------------------------------------------------------------------------------------------------

/// An RSP (an RSPduo's tuner) streaming. Closed on drop: stopped, and the device let go once nothing here has it.
pub struct Stream {
    ctx: Arc<Ctx>,
    session: Arc<Session>,
    feed: Arc<Feed>,
    tuner: u8,
    dev: Device,
}

impl Stream {
    /// Opens the device with the window and gain and starts it; returns once samples come.
    pub fn open(dev: &Device, w: &Window, g: &Gain) -> Result<Stream, Error> {
        crate::Sdrplay::system().open(dev, w, g)
    }

    /// The device as it was opened.
    pub fn device(&self) -> &Device {
        &self.dev
    }

    /// To another window. One of the same format is a retune where it runs (`Tuner_Frf`); another format starts
    /// the session again (a gap). In dual-tuner mode only low-IF windows are taken.
    pub fn retune(&self, w: &Window) -> Result<(), Error> {
        let mut st = self.session.st.lock();
        let r = self.retune_locked(&mut st, w);
        self.session.publish(&st);
        r
    }

    fn retune_locked(&self, st: &mut SessState, w: &Window) -> Result<(), Error> {
        let s = &self.session;
        let t = self.tuner;
        let (same, dual) = {
            let cfg = st.tuners[t as usize - 1].as_ref().ok_or(Error::Removed)?;
            port_for(s.model, t, &cfg.gain, w)?;
            (cfg.window.format() == w.format(), st.hw.as_ref().is_some_and(|h| h.mode == Mode::Dual))
        };
        if same && let Some(hw) = st.hw.as_ref() {
            let dev = hw.dev.dev;
            let ch = s.channel(hw, t);
            let cfg = st.tuners[t as usize - 1].as_mut().unwrap();
            let eff = Window::new(cfg.eff.format(), w.center_hz);
            let ch = unsafe { &mut *ch };
            let (old_hz, old_lna) = (ch.tunerParams.rfFreq.rfHz, ch.tunerParams.gain.LNAstate);
            let hiz = cfg.port.antenna == Antenna::HiZ;
            // The LNA's states differ from band to band: the gain's own state for the new band, or (the skimmer's
            // AGC running) the state it has now, brought within the band.
            let lna = match cfg.gloop {
                None => model::lna_state_for(s.model, hiz, w.center_hz, cfg.gain.lna_state),
                Some(_) => model::lna_state_for(s.model, hiz, w.center_hz, Some(old_lna)),
            };
            let mut reasons = ffi::UPDATE_TUNER_FRF;
            if lna != old_lna {
                ch.tunerParams.gain.LNAstate = lna;
                reasons |= ffi::UPDATE_TUNER_GR;
            }
            ch.tunerParams.rfFreq.rfHz = w.center_hz;
            cfg.feed.expect_center(w.center_hz);
            let gr = reasons & ffi::UPDATE_TUNER_GR != 0;
            if gr {
                cfg.feed.gain_changing(true);
            }
            let e = unsafe { s.api().update(dev, api_tuner(t), reasons, ffi::UPDATE_EXT1_NONE) };
            if gr {
                cfg.feed.gain_changing(false);
            }
            if e != ffi::SUCCESS {
                ch.tunerParams.rfFreq.rfHz = old_hz;
                ch.tunerParams.gain.LNAstate = old_lna;
                cfg.feed.cancel_center();
                return Err(Error::Api(e, format!("the RSP could not be retuned: {}", error_text(s.api(), e))));
            }
            cfg.window = w.clone();
            cfg.eff = eff;
            cfg.lna = lna;
            if gr && cfg.gloop.is_some() {
                let max = model::max_lna(s.model, hiz, w.center_hz).max(lna);
                cfg.gloop = Some(GainLoop::new(cfg.gr, lna, lna, max));
            }
            return Ok(());
        }
        if dual && !w.is_low_if() {
            return Err(Error::Refused(format!(
                "in the RSPduo's dual-tuner mode (both its tuners streaming) each tuner takes 1.4 MHz (low IF): \
                 this window is {:.1} MHz wide",
                w.format().usable / 1e6
            )));
        }
        let old = {
            let cfg = st.tuners[t as usize - 1].as_mut().unwrap();
            std::mem::replace(&mut cfg.window, w.clone())
        };
        s.stop_hw(st);
        match s.start_hw(st) {
            Ok(()) => {
                st.last_error = None;
                Ok(())
            }
            Err(e) => {
                if matches!(e, Error::Refused(_)) {
                    st.tuners[t as usize - 1].as_mut().unwrap().window = old;
                }
                s.failed(st, e.to_string(), false);
                Err(e)
            }
        }
    }

    /// The gain and front end: what changed is sent to the RSP as it runs (`Update`), with the reasons it needs.
    pub fn set_gain(&self, g: &Gain) -> Result<(), Error> {
        let mut st = self.session.st.lock();
        let r = self.set_gain_locked(&mut st, g);
        self.session.publish(&st);
        r
    }

    fn set_gain_locked(&self, st: &mut SessState, g: &Gain) -> Result<(), Error> {
        let s = &self.session;
        let m = s.model;
        let t = self.tuner;
        let Some(cfg) = st.tuners[t as usize - 1].as_ref() else { return Err(Error::Removed) };
        let port = port_for(m, t, g, &cfg.eff)?;
        let Some(hw) = st.hw.as_ref() else {
            let cfg = st.tuners[t as usize - 1].as_mut().unwrap();
            cfg.gain = g.clone();
            cfg.port = port;
            return Ok(());
        };
        let dev = hw.dev.dev;
        let ch = s.channel(hw, t);
        let dp = unsafe { (*hw.params).devParams };
        let slave = matches!(hw.mode, Mode::Slave(_));
        let cfg = st.tuners[t as usize - 1].as_mut().unwrap();
        let ch = unsafe { &mut *ch };
        let hiz = port.antenna == Antenna::HiZ;
        let lna = model::lna_state_for(m, hiz, cfg.eff.center_hz, g.lna_state);
        let lna_before =
            model::lna_state_for(m, cfg.port.antenna == Antenna::HiZ, cfg.eff.center_hz, cfg.gain.lna_state);
        let user_gain_changed = g.gr() != cfg.gain.gr() || g.lna_state != cfg.gain.lna_state || lna != lna_before;
        let loop_now = g.agc == Agc::Loop && cfg.gain.agc != Agc::Loop;
        // A fixed gain chosen (from either AGC) is set as given.
        let set_gr = user_gain_changed || (g.agc == Agc::Off && cfg.gain.agc != Agc::Off);
        let (r, x) = gain_updates(m, t, &cfg.gain, g, set_gr);
        let saved_ch = *ch;
        let saved_dp = if dp.is_null() { None } else { Some(unsafe { *dp }) };
        // The parameters as they are to be: the channel's front end from the gain, its gain as set now unless the
        // gain is to change; and the device-wide ones the model keeps there.
        let (new_lna, new_gr) =
            if set_gr { (lna, g.gr() as i32) } else { (ch.tunerParams.gain.LNAstate, ch.tunerParams.gain.gRdB) };
        set_channel(ch, m, t, &cfg.eff, g, &port);
        ch.tunerParams.gain.LNAstate = new_lna;
        ch.tunerParams.gain.gRdB = new_gr;
        if !dp.is_null() && !slave {
            let fs = unsafe { (*dp).fsFreq.fsHz };
            set_dev(unsafe { &mut *dp }, m, fs, g, &port);
        }
        cfg.feed.set_agc_api(matches!(g.agc, Agc::Api { .. }));
        let api = s.api();
        let mut err = None;
        if r != 0 {
            let gr = r & ffi::UPDATE_TUNER_GR != 0;
            if gr {
                cfg.feed.gain_changing(true);
            }
            let e = unsafe { api.update(dev, api_tuner(t), r, ffi::UPDATE_EXT1_NONE) };
            if gr {
                cfg.feed.gain_changing(false);
            }
            if e != ffi::SUCCESS {
                err = Some(Error::Api(e, format!("the RSP's gain could not be set: {}", error_text(api, e))));
            }
        }
        if err.is_none() && x != 0 {
            let e = unsafe { api.update(dev, api_tuner(t), ffi::UPDATE_NONE, x) };
            if e != ffi::SUCCESS {
                err = Some(Error::Api(e, format!("the RSP's front end could not be set: {}", error_text(api, e))));
            }
        }
        if let Some(e) = err {
            *ch = saved_ch;
            if let Some(d) = saved_dp {
                unsafe { *dp = d };
            }
            cfg.feed.set_agc_api(matches!(cfg.gain.agc, Agc::Api { .. }));
            return Err(e);
        }
        cfg.lna = ch.tunerParams.gain.LNAstate;
        cfg.gr = ch.tunerParams.gain.gRdB as u8;
        cfg.gain = g.clone();
        cfg.port = port;
        if g.agc != Agc::Loop {
            cfg.gloop = None;
        } else if loop_now || user_gain_changed || cfg.gloop.is_none() {
            cfg.gloop = Some(GainLoop::new(cfg.gr, cfg.lna, cfg.lna, model::max_lna(m, hiz, cfg.eff.center_hz)));
            cfg.settled = now_ns();
        }
        Ok(())
    }

    /// The exact output rate.
    pub fn rate(&self) -> f64 {
        self.window().rate
    }

    /// The window as asked for.
    pub fn window(&self) -> Window {
        self.feed.shown.lock().window.clone()
    }

    /// The gain as last set.
    pub fn gain(&self) -> Gain {
        self.feed.shown.lock().gain.clone()
    }

    /// The blocks, as they come (one receiver of the stream's one channel; clones share it).
    pub fn blocks(&self) -> Receiver<Block> {
        self.feed.rx.clone()
    }

    pub fn status(&self) -> Status {
        let s = &self.session;
        let f = &self.feed;
        let sh = f.shown.lock().clone();
        let fs = f.st.lock();
        Status {
            streaming: sh.running && now_ns() - f.last_ns.load(Relaxed) < 1_000_000_000,
            mode: sh.mode.into(),
            center_hz: fs.center,
            rate: fs.rate,
            format: sh.format.into(),
            gain_db: fs.gain_db,
            gr_db: fs.gr_db,
            lna_gr_db: fs.lna_gr_db,
            lna_state: sh.lna,
            antenna: sh.antenna,
            overload: fs.overload,
            overloads: f.overloads.load(Relaxed),
            samples: f.samples.load(Relaxed),
            blocks: f.blocks.load(Relaxed),
            blocks_dropped: f.blocks_dropped.load(Relaxed),
            samples_dropped: f.samples_dropped.load(Relaxed),
            gaps: f.gaps.load(Relaxed),
            removed: s.removed.load(Relaxed)
                || (!sh.running && sh.last_error.as_deref() == Some(&Error::Removed.to_string())),
            restarts: s.restarts.load(Relaxed),
            last_error: sh.last_error,
            measured_rate: fs.measured_rate,
            adc_level_dbfs: fs.adc_level_db,
            adc_peak_dbfs: fs.adc_peak_db,
            callback_busy: fs.busy,
            callback_max_ms: fs.busy_max_ms,
        }
    }

    /// Stops it (the same as dropping it).
    pub fn close(self) {}
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.ctx.close(&self.session.serial, self.tuner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(serial: &str, hw: u8, tuner: ffi::TunerSelectT, mode: ffi::RspDuoModeT) -> DeviceT {
        let mut d = DeviceT { hwVer: hw, tuner, rspDuoMode: mode, valid: 1, ..Default::default() };
        d.set_serial(serial);
        d
    }

    const FREE: ffi::RspDuoModeT =
        ffi::RSPDUO_MODE_SINGLE_TUNER | ffi::RSPDUO_MODE_DUAL_TUNER | ffi::RSPDUO_MODE_MASTER;

    #[test]
    fn the_device_is_chosen_by_serial_and_an_rspduo_put_in_the_mode_its_tuners_need() {
        let list = [dev("1A0001", ffi::RSP1A_ID, 1, 0), dev("D1", ffi::RSPDUO_ID, ffi::TUNER_BOTH, FREE)];
        let (d, m) = choose(&list, "1a0001", &[1]).unwrap();
        assert_eq!((d.serial().as_str(), m), ("1A0001", Mode::Single));
        let e = choose(&list, "XYZ", &[1]).unwrap_err();
        assert_eq!(
            e.to_string(),
            "no RSP XYZ: the SDRplay API lists 1A0001 (RSP1A), D1 (RSPduo) (another program may have it)"
        );
        assert!(choose(&[], "XYZ", &[1]).unwrap_err().to_string().contains("lists none"));
        assert_eq!(
            choose(&list, "1A0001", &[2]).unwrap_err(),
            Error::Refused("an RSP1A has one tuner: only an RSPduo has a tuner 2".into())
        );
        let (d, m) = choose(&list, "D1", &[2]).unwrap();
        assert_eq!((d.tuner, d.rspDuoMode, m), (ffi::TUNER_B, ffi::RSPDUO_MODE_SINGLE_TUNER, Mode::Single));
        let (d, m) = choose(&list, "D1", &[1, 2]).unwrap();
        assert_eq!(
            (d.tuner, d.rspDuoMode, d.rspDuoSampleFreq, m),
            (ffi::TUNER_BOTH, ffi::RSPDUO_MODE_DUAL_TUNER, 6e6, Mode::Dual)
        );
        // Another program has tuner 1 as master: tuner 2 as a slave at its rate; tuner 1, or both, not at all.
        let mut s = dev("D1", ffi::RSPDUO_ID, ffi::TUNER_B, ffi::RSPDUO_MODE_SLAVE);
        s.rspDuoSampleFreq = 8e6;
        let (d, m) = choose(&[s], "D1", &[2]).unwrap();
        assert_eq!((d.tuner, d.rspDuoMode, m), (ffi::TUNER_B, ffi::RSPDUO_MODE_SLAVE, Mode::Slave(8e6)));
        assert!(choose(&[s], "D1", &[1]).unwrap_err().to_string().contains("tuner 1 is not free"));
        assert!(choose(&[s], "D1", &[1, 2]).unwrap_err().to_string().contains("not free for both"));
    }

    #[test]
    fn a_change_of_gain_and_front_end_sends_the_reasons_the_model_needs() {
        let g = Gain::default();
        let fixed = Gain { agc: Agc::Off, gr_db: 45, ..g.clone() };
        assert_eq!(gain_updates(Model::Rsp1a, 1, &g, &fixed, true), (ffi::UPDATE_TUNER_GR, 0));
        let api = Gain { agc: Agc::Api { setpoint_dbfs: -30 }, ..g.clone() };
        assert_eq!(gain_updates(Model::Rsp1a, 1, &g, &api, false), (ffi::UPDATE_CTRL_AGC, 0));
        // The API's AGC between Off and the skimmer's own: no change to the API.
        assert_eq!(gain_updates(Model::Rsp1a, 1, &g, &fixed, false), (0, 0));
        let no_notch = Gain { notch_broadcast: false, notch_dab: false, ..g.clone() };
        assert_eq!(
            gain_updates(Model::Rsp1b, 1, &g, &no_notch, false),
            (ffi::UPDATE_RSP1A_RF_NOTCH | ffi::UPDATE_RSP1A_RF_DAB_NOTCH, 0)
        );
        assert_eq!(gain_updates(Model::Rsp2, 1, &g, &no_notch, false), (ffi::UPDATE_RSP2_RF_NOTCH, 0));
        assert_eq!(
            gain_updates(Model::RspDuo, 2, &g, &no_notch, false),
            (ffi::UPDATE_RSPDUO_RF_NOTCH | ffi::UPDATE_RSPDUO_RF_DAB_NOTCH, 0)
        );
        assert_eq!(
            gain_updates(Model::RspDx, 1, &g, &no_notch, false),
            (0, ffi::UPDATE_RSPDX_RF_NOTCH | ffi::UPDATE_RSPDX_RF_DAB_NOTCH)
        );
        let b = Gain { antenna: Some(Antenna::B), ..g.clone() };
        assert_eq!(
            gain_updates(Model::Rsp2, 1, &g, &b, false),
            (ffi::UPDATE_RSP2_ANTENNA | ffi::UPDATE_RSP2_AM_PORT, 0)
        );
        assert_eq!(gain_updates(Model::RspDxR2, 1, &g, &b, false), (0, ffi::UPDATE_RSPDX_ANTENNA));
        let hiz = Gain { antenna: Some(Antenna::HiZ), ..g.clone() };
        assert_eq!(gain_updates(Model::RspDuo, 1, &g, &hiz, false), (ffi::UPDATE_RSPDUO_AM_PORT, 0));
        // An antenna named as the default it is: no change.
        let a = Gain { antenna: Some(Antenna::A), ..g.clone() };
        assert_eq!(gain_updates(Model::Rsp2, 1, &g, &a, false), (0, 0));
        let bias = Gain { bias_t: true, ..g.clone() };
        assert_eq!(gain_updates(Model::Rsp1a, 1, &g, &bias, false), (ffi::UPDATE_RSP1A_BIAS_T, 0));
        assert_eq!(gain_updates(Model::Rsp2, 1, &g, &bias, false), (ffi::UPDATE_RSP2_BIAS_T, 0));
        assert_eq!(gain_updates(Model::RspDuo, 2, &g, &bias, false), (ffi::UPDATE_RSPDUO_BIAS_T, 0));
        assert_eq!(gain_updates(Model::RspDuo, 1, &g, &bias, false), (0, 0));
        assert_eq!(gain_updates(Model::RspDx, 1, &g, &bias, false), (0, ffi::UPDATE_RSPDX_BIAS_T));
        assert_eq!(gain_updates(Model::Rsp1, 1, &g, &bias, false), (0, 0));
        let am = Gain { notch_am: true, ..g.clone() };
        assert_eq!(gain_updates(Model::RspDuo, 1, &g, &am, false), (ffi::UPDATE_RSPDUO_TUNER1_AM_NOTCH, 0));
        assert_eq!(gain_updates(Model::RspDuo, 2, &g, &am, false), (0, 0));
    }

    #[test]
    fn a_channel_is_set_as_the_skimmer_sets_it() {
        let w = crate::plan::plan_model(Model::RspDuo, 14.0e6, 14.35e6, false).unwrap();
        let mut ch = RxChannelParamsT::default();
        let g = Gain { antenna: Some(Antenna::HiZ), notch_am: true, ..Gain::default() };
        let p = model::port(Model::RspDuo, 1, g.antenna).unwrap();
        let lna = set_channel(&mut ch, Model::RspDuo, 1, &w, &g, &p);
        assert_eq!(lna, 2);
        assert_eq!((ch.tunerParams.bwType, ch.tunerParams.ifType, ch.tunerParams.loMode), (1536, 1620, ffi::LO_AUTO));
        assert_eq!(ch.tunerParams.rfFreq.rfHz, 14.175e6);
        assert_eq!((ch.tunerParams.gain.gRdB, ch.tunerParams.gain.LNAstate, ch.tunerParams.gain.minGr), (40, 2, 20));
        assert_eq!((ch.ctrlParams.decimation.enable, ch.ctrlParams.decimation.decimationFactor), (0, 1));
        assert_eq!((ch.ctrlParams.dcOffset.DCenable, ch.ctrlParams.dcOffset.IQenable), (1, 1));
        assert_eq!(ch.ctrlParams.agc.enable, ffi::AGC_DISABLE);
        assert_eq!(ch.rspDuoTunerParams.tuner1AmPortSel, ffi::AMPORT_1);
        assert_eq!(
            (
                ch.rspDuoTunerParams.tuner1AmNotchEnable,
                ch.rspDuoTunerParams.rfNotchEnable,
                ch.rspDuoTunerParams.rfDabNotchEnable
            ),
            (1, 1, 1)
        );
        let api = Gain { agc: Agc::Api { setpoint_dbfs: -25 }, lna_state: Some(9), bias_t: true, ..Gain::default() };
        let p2 = model::port(Model::Rsp2, 1, Some(Antenna::B)).unwrap();
        let lna = set_channel(&mut ch, Model::Rsp2, 1, &w, &Gain { antenna: Some(Antenna::B), ..api.clone() }, &p2);
        assert_eq!(lna, 8);
        assert_eq!((ch.ctrlParams.agc.enable, ch.ctrlParams.agc.setPoint_dBfs), (ffi::AGC_50HZ, -25));
        assert_eq!(
            (ch.rsp2TunerParams.antennaSel, ch.rsp2TunerParams.amPortSel, ch.rsp2TunerParams.biasTEnable),
            (ffi::RSP2_ANTENNA_B, ffi::AMPORT_2, 1)
        );
        let mut dp = DevParamsT::default();
        let pc = model::port(Model::RspDx, 1, Some(Antenna::C)).unwrap();
        set_dev(&mut dp, Model::RspDx, 6e6, &api, &pc);
        assert_eq!(
            (dp.fsFreq.fsHz, dp.rspDxParams.antennaSel, dp.rspDxParams.biasTEnable),
            (6e6, ffi::RSPDX_ANTENNA_C, 1)
        );
        assert_eq!(
            (dp.rspDxParams.rfNotchEnable, dp.rspDxParams.rfDabNotchEnable, dp.rspDxParams.hdrEnable),
            (1, 1, 0)
        );
    }

    #[test]
    fn an_antenna_the_tuner_has_not_or_one_that_does_not_reach_is_refused() {
        let w = crate::plan::plan_model(Model::RspDuo, 14.0e6, 14.35e6, false).unwrap();
        let g = Gain { antenna: Some(Antenna::HiZ), ..Gain::default() };
        assert_eq!(
            port_for(Model::RspDuo, 2, &g, &w).unwrap_err().to_string(),
            "an RSPduo's tuner 2 has no antenna hiz: it has A (50 Ω)"
        );
        assert_eq!(
            port_for(Model::Rsp1a, 1, &Gain { antenna: Some(Antenna::B), ..Gain::default() }, &w)
                .unwrap_err()
                .to_string(),
            "an RSP1A has no antenna B: it has A (A)"
        );
        let vhf = crate::plan::plan_model(Model::RspDuo, 100e6, 100.2e6, false).unwrap();
        assert_eq!(port_for(Model::RspDuo, 1, &g, &vhf).unwrap_err().to_string(), "Hi-Z receives up to 60 MHz");
        assert!(port_for(Model::RspDuo, 1, &g, &w).is_ok());
    }
}
