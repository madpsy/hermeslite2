//! Receivers on an SDR plugged into this server's USB (an SDRplay RSP, an Airspy HF+): receive only. Each device (an
//! RSPduo's tuner counts as one) is one stream, centred where it's tuned, at a rate it offers, into one `IqFeed`, and
//! every receiver on it runs the full receiver chain there, as a KiwiSDR slice's receivers do.
//!
//! The device's window is placed to cover its receivers: their passbands, and as much of their panes as it can hold
//! (a pane zoomed out widens it, up to the device's widest). While the window covers every receiver it stays where it
//! is. When it can't, it follows the receiver tuned last (one running diversity first), and the others say they're outside it, silent, until it
//! comes back over them. The window's DC (a zero-IF rate's) is kept off every passband by the device's own planner.
//!
//! Samples are dated by this computer's clock as they arrive (no GPS): the first block's end at its arrival, then the
//! device's sample count, its true rate measured against the clock as it goes (`RateEst`) so the audio comes in real
//! time. Levels: dBm at the antenna from the device's gain in use (`Backend::fs_dbm` at 0 dB of gain, less the gain,
//! plus the device's calibration).

use crate::kiwi::{Phase, ViewDraw};
use crate::receivers::{AudioSink, ReceiverSpec};
use crate::remote::UbersdrCtl;
use crate::{IqFeed, TimeBase, ViewSink, ViewSpec};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use num_complex::Complex32;
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// A device's window: where it's tuned, its rate (exact) and the span inside it that's usable (alias-free, flat),
/// with a zero-IF rate's DC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Win {
    pub center_hz: f64,
    pub rate: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
    pub dc_hz: Option<f64>,
}

impl Win {
    pub fn holds(&self, lo: f64, hi: f64) -> bool {
        lo >= self.lo_hz
            && hi <= self.hi_hz
            && self.dc_hz.is_none_or(|d| hi <= d - DC_GUARD_HZ || lo >= d + DC_GUARD_HZ)
    }
}

/// How far a passband stays from a zero-IF window's DC.
pub const DC_GUARD_HZ: f64 = 5_000.0;
/// Room kept round a receiver's passband inside the window, so a small retune doesn't move the device.
const MARGIN_HZ: f64 = 2_000.0;

/// A block of a device's samples: full scale ±1, the first's number in the device's count (gaps: samples it lost),
/// the centre and gain in effect for it.
#[derive(Clone, Debug, Default)]
pub struct Blk {
    pub first_sample: u64,
    /// Its first sample's number in a count the device's tuners share (an RSPduo's two, in dual-tuner mode): the
    /// same number on both, the same moment. None: a device with one.
    pub shared: Option<u64>,
    pub iq: Vec<Complex32>,
    pub center_hz: f64,
    pub gain_db: f32,
    pub overload: bool,
}

/// A device's state as it says it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DevState {
    pub gain_db: f32,
    pub overload: bool,
    /// Samples lost (by the device, or not taken in time).
    pub dropped: u64,
    /// It went (unplugged, or its stream stopped for good): opened again.
    pub removed: bool,
}

/// A device driven for its receivers: its planner, its stream.
pub trait Backend: Send {
    /// What it is ("SDRplay RSPduo 223408D934, tuner 1").
    fn name(&self) -> String;
    /// The window it would use to cover `lo_hz..hi_hz` (None: it can't).
    fn plan(&self, lo_hz: f64, hi_hz: f64) -> Option<Win>;
    /// Streaming at `w` (again, if it was).
    fn start(&mut self, w: &Win) -> Result<(), String>;
    /// Moved to `w`, at the rate it streams at (`start` for another).
    fn retune(&mut self, w: &Win) -> Result<(), String>;
    /// Its next block, waiting up to `timeout` (None: none yet, or not streaming).
    fn recv(&mut self, timeout: Duration) -> Option<Blk>;
    fn state(&self) -> DevState;
    /// The most samples a second its window may take for a diversity pair of its tuners to run at once (an RSPduo's:
    /// 2 MS/s, low IF); None: it has no such pair.
    fn paired_rate(&self) -> Option<f64> {
        None
    }
    /// A retune or a change it was making by itself failed: why (taken once), and then it is opened again.
    fn fault(&mut self) -> Option<String> {
        None
    }
    /// What its driver says of how the stream keeps up, for the log when samples are lost ("": nothing).
    fn keeping_up(&self) -> String {
        String::new()
    }
    /// Its settings (gain, antenna...) as the page gives them, its kind's own: applied, or why not.
    fn configure(&mut self, settings: &str) -> Result<(), String>;
    fn stop(&mut self);
    /// dBm at the antenna for a full-scale sample at 0 dB of gain.
    fn fs_dbm(&self) -> f32;
}

/// Opens a device (on its thread, each time it's needed: at the first receiver, after it went).
pub type Opener = Arc<dyn Fn() -> Result<Box<dyn Backend>, String> + Send + Sync>;

/// A device as receivers name it: its key (kind, serial, tuner), its name for people, how to open it, its
/// calibration (dB added to its levels) and its settings.
#[derive(Clone)]
pub struct Target {
    pub key: String,
    pub label: String,
    pub open: Opener,
    pub cal_db: f32,
    pub settings: String,
    /// The most samples a second its window may take (0: as many as it can): the user's limit on its CPU.
    pub max_rate: f64,
}

/// A receiver on a device, for its page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsbStatus {
    pub phase: Phase,
    pub message: String,
    pub retry_ms: i64,
    /// The device as it names itself.
    pub device: String,
    /// The window now (0s: none).
    pub center_hz: f64,
    pub rate: f64,
    pub lo_hz: f64,
    pub hi_hz: f64,
    pub gain_db: f32,
    pub overload: bool,
    pub dropped: u64,
    /// The window is elsewhere (following another receiver): silent until it comes back.
    pub outside: bool,
    /// Receivers on the device, this server's.
    pub receivers: u32,
    /// The receivers' stream: the window's narrowed by this (1: as it is).
    pub narrowed_by: u32,
}

enum Cmd {
    Add { id: u32, rx: Box<DevRx> },
    Spec { id: u32, spec: Box<ReceiverSpec> },
    Remove(u32),
    Resume,
    View { rx: u32, view: u32, v: Option<(ViewSpec, Arc<ViewSink>)> },
    Settings { cal_db: f32, settings: String, max_rate: f64 },
}

struct Link {
    tx: Sender<Cmd>,
    done: Arc<AtomicBool>,
}

/// The devices this server drives: one thread each while it has receivers, shared by every session.
#[derive(Default)]
pub struct UsbSdrs {
    links: Mutex<HashMap<String, Link>>,
    /// Devices open now (by key).
    open: Arc<Mutex<HashMap<String, bool>>>,
}

impl UsbSdrs {
    pub fn new() -> Arc<UsbSdrs> {
        Arc::new(UsbSdrs::default())
    }

    /// Whether this server has the device open now.
    pub fn is_open(&self, key: &str) -> bool {
        self.open.lock().get(key).copied().unwrap_or(false)
    }

    fn send(&self, t: &Target, cmd: Cmd) {
        let mut links = self.links.lock();
        if let Some(l) = links.get(&t.key)
            && !l.done.load(Ordering::Acquire)
        {
            match l.tx.send(cmd) {
                Ok(()) => return,
                Err(e) => return self.spawn(&mut links, t, e.0),
            }
        }
        self.spawn(&mut links, t, cmd);
    }

    fn spawn(&self, links: &mut HashMap<String, Link>, t: &Target, first: Cmd) {
        let (tx, rx) = crossbeam_channel::unbounded();
        let _ = tx.send(first);
        let done = Arc::new(AtomicBool::new(false));
        let (d, open, target) = (done.clone(), self.open.clone(), t.clone());
        let _ = std::thread::Builder::new().name("usb-sdr".into()).spawn(move || {
            dsp::flush_denormals();
            let mut dev = Dev::new(target, open);
            dev.run(&rx);
            d.store(true, Ordering::Release);
        });
        links.insert(t.key.clone(), Link { tx, done });
    }

    /// New settings for a device (from its saved entry): to its thread, if it has one.
    pub fn configure(&self, t: &Target) {
        let links = self.links.lock();
        if let Some(l) = links.get(&t.key)
            && !l.done.load(Ordering::Acquire)
        {
            let _ = l.tx.send(Cmd::Settings { cal_db: t.cal_db, settings: t.settings.clone(), max_rate: t.max_rate });
        }
    }
}

static NEXT_KEY: AtomicU32 = AtomicU32::new(1);

/// A receiver on a device: added to its thread (started if it isn't), removed as it's dropped.
pub struct UsbRx {
    id: u32,
    devs: Arc<UsbSdrs>,
    pub target: Target,
    pub status: Arc<Mutex<UsbStatus>>,
    ctl: Arc<UbersdrCtl>,
    keep: AtomicBool,
}

impl Drop for UsbRx {
    fn drop(&mut self) {
        self.devs.send(&self.target, Cmd::Remove(self.id));
    }
}

impl UsbRx {
    /// `ctl`: its session's (this station keyed: muted, unless `keep`: heard while transmitting).
    pub fn start(
        devs: &Arc<UsbSdrs>,
        target: Target,
        spec: ReceiverSpec,
        keep: bool,
        sink: Arc<AudioSink>,
        ctl: Arc<UbersdrCtl>,
    ) -> UsbRx {
        let id = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
        let status = Arc::new(Mutex::new(UsbStatus { device: target.label.clone(), ..UsbStatus::default() }));
        let rx = DevRx::new(spec, sink, status.clone());
        devs.send(&target, Cmd::Add { id, rx: Box::new(rx) });
        devs.send(
            &target,
            Cmd::Settings { cal_db: target.cal_db, settings: target.settings.clone(), max_rate: target.max_rate },
        );
        UsbRx { id, devs: devs.clone(), target, status, ctl, keep: AtomicBool::new(keep) }
    }

    pub fn set(&self, spec: ReceiverSpec, keep: bool) {
        self.keep.store(keep, Ordering::Relaxed);
        self.devs.send(&self.target, Cmd::Spec { id: self.id, spec: Box::new(spec) });
    }

    /// Open it again now, instead of waiting.
    pub fn resume(&self) {
        self.devs.send(&self.target, Cmd::Resume);
    }

    /// A view (by its id) drawn from the device's samples, or (None) not any more.
    pub fn set_view(&self, view: u32, v: Option<(ViewSpec, Arc<ViewSink>)>) {
        self.devs.send(&self.target, Cmd::View { rx: self.id, view, v });
    }

    /// Its audio is to be silent now: this station transmitting, and not set to be heard then.
    pub fn muted(&self) -> bool {
        self.ctl.keyed.load(Ordering::Relaxed) && !self.keep.load(Ordering::Relaxed)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The device's thread

/// A device's thread ends this long after its last receiver goes (a reload doesn't close it).
#[cfg(not(test))]
const LINGER: Duration = Duration::from_secs(10);
#[cfg(test)]
const LINGER: Duration = Duration::from_millis(200);
/// Its status published at most this often while nothing else changes.
const PUBLISH: Duration = Duration::from_millis(500);

struct DevRx {
    spec: ReceiverSpec,
    sink: Arc<AudioSink>,
    status: Arc<Mutex<UsbStatus>>,
    views: BTreeMap<u32, ViewDraw>,
    /// Inside the window (its receiver on the feed).
    inside: bool,
    /// When it was last tuned (the device follows the latest).
    tuned: u64,
}

impl DevRx {
    fn new(spec: ReceiverSpec, sink: Arc<AudioSink>, status: Arc<Mutex<UsbStatus>>) -> DevRx {
        DevRx { spec, sink, status, views: BTreeMap::new(), inside: false, tuned: 0 }
    }

    /// The span it needs: its passband (the window's whole rate for I/Q is its own; its channel then), with room.
    fn need(&self) -> (f64, f64) {
        let (a, b) = self.spec.passband();
        let f = self.spec.freq_hz + self.spec.mode.channel_offset(self.spec.cw_pitch_hz);
        (f + a - MARGIN_HZ, f + b + MARGIN_HZ)
    }

    fn view_spans(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.views
            .values()
            .filter_map(|v| v.spec.as_ref().map(|s| (s.center_hz - s.span_hz / 2.0, s.center_hz + s.span_hz / 2.0)))
    }
}

/// The device's true rate, measured against this computer's clock: the samples counted since an anchor over the time
/// since, once that's long enough for the arrival jitter not to matter (USB bursts: a few ms in tens of seconds).
#[derive(Clone, Debug)]
pub(crate) struct RateEst {
    nominal: f64,
    anchor: Option<(u64, i64)>,
    pub(crate) fs: f64,
}

/// Measured over at least this long before it's used; held to this close to the nominal rate.
const EST_MIN_NS: i64 = 10_000_000_000;
const EST_MAX_PPM: f64 = 300.0;

impl RateEst {
    pub(crate) fn new(nominal: f64) -> RateEst {
        RateEst { nominal, anchor: None, fs: nominal }
    }

    /// Samples up to `end` (the device's count) had arrived at `now_ns`: the time base for the samples, and whether
    /// the rate changed.
    pub(crate) fn arrived(&mut self, end: u64, now_ns: i64) -> (TimeBase, bool) {
        let Some((t0, n0)) = self.anchor else {
            self.anchor = Some((end, now_ns));
            return (TimeBase { tick: end as f64, utc_ns: now_ns, ns_per_tick: 1e9 / self.fs }, false);
        };
        let dt = now_ns - n0;
        let mut changed = false;
        if dt >= EST_MIN_NS && end > t0 {
            let fs = (end - t0) as f64 / (dt as f64 * 1e-9);
            let lim = self.nominal * EST_MAX_PPM * 1e-6;
            let fs = fs.clamp(self.nominal - lim, self.nominal + lim);
            changed = (fs - self.fs).abs() > self.nominal * 1e-7;
            self.fs = fs;
        }
        (TimeBase { tick: t0 as f64, utc_ns: n0, ns_per_tick: 1e9 / self.fs }, changed)
    }

    /// The count broke (a gap it couldn't say, a restart): measured afresh, the rate kept.
    pub(crate) fn reset(&mut self) {
        self.anchor = None;
    }
}

fn now_ns() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64)
}

fn now_ms() -> i64 {
    now_ns() / 1_000_000
}

struct Dev {
    target: Target,
    open: Arc<Mutex<HashMap<String, bool>>>,
    backend: Option<Box<dyn Backend>>,
    win: Option<Win>,
    feed: Option<IqFeed>,
    /// The stream narrowed before the feed, when its receivers and panes need only part of the window.
    narrow: Option<narrow::Narrow>,
    narrowed: Vec<Complex32>,
    est: Option<RateEst>,
    next_sample: Option<u64>,
    gain_db: f32,
    rxs: BTreeMap<u32, DevRx>,
    tunes: u64,
    /// The window to be placed again (a receiver tuned, added or gone, a pane changed).
    replace: bool,
    /// The diversity partners' windows' change counts, as last placed for (a tap's tuner sits where its partner's is).
    tap_gen: u32,
    /// Not opened again before (it failed): when, and why.
    wait: Option<(Instant, i64, String)>,
    tries: u32,
    empty_since: Option<Instant>,
    published: Option<Instant>,
    overload: bool,
    /// Breaks in the sample count seen (samples lost, or a restart), and what the log has said of them and of the
    /// device's own drops.
    breaks: u64,
    breaks_logged: u64,
    dropped_logged: u64,
}

/// A device's planner held to the user's most samples a second.
struct Capped<'a>(&'a dyn Backend, f64);

impl Capped<'_> {
    fn plan(&self, lo_hz: f64, hi_hz: f64) -> Option<Win> {
        self.0.plan(lo_hz, hi_hz).filter(|w| self.1 <= 0.0 || w.rate <= self.1 + 1.0)
    }
}

impl Dev {
    fn new(target: Target, open: Arc<Mutex<HashMap<String, bool>>>) -> Dev {
        Dev {
            target,
            open,
            backend: None,
            win: None,
            feed: None,
            narrow: None,
            narrowed: Vec::new(),
            est: None,
            next_sample: None,
            gain_db: 0.0,
            rxs: BTreeMap::new(),
            tunes: 0,
            replace: true,
            tap_gen: 0,
            wait: None,
            tries: 0,
            empty_since: None,
            published: None,
            overload: false,
            breaks: 0,
            breaks_logged: 0,
            dropped_logged: 0,
        }
    }

    fn run(&mut self, rx: &Receiver<Cmd>) {
        loop {
            // Commands: waited for while nothing streams.
            let first = if self.backend.is_some() {
                rx.try_recv().ok()
            } else {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            };
            if let Some(c) = first {
                self.command(c);
                while let Ok(c) = rx.try_recv() {
                    self.command(c);
                }
            }
            if self.rxs.is_empty() {
                let since = *self.empty_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= LINGER {
                    break;
                }
                if self.backend.is_some() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                continue;
            }
            self.empty_since = None;
            if self.backend.is_none() && self.wait.as_ref().is_none_or(|w| Instant::now() >= w.0) {
                self.open_device();
            }
            // (a diversity partner's tuner moved: this one with it)
            let g = self
                .rxs
                .values()
                .filter_map(|r| r.sink.iq_tap.lock().as_ref().map(|l| l.a_win_gen()))
                .fold(0u32, u32::wrapping_add);
            if g != self.tap_gen {
                self.tap_gen = g;
                self.replace = true;
            }
            if self.backend.is_some() && self.replace {
                self.replace = false;
                self.place();
            }
            if let Some(b) = self.backend.as_mut() {
                match b.recv(Duration::from_millis(20)) {
                    Some(blk) => self.block(blk),
                    None => {
                        if b.state().removed {
                            self.lost("it went (unplugged?)".into());
                        }
                    }
                }
            }
            if let Some(e) = self.backend.as_mut().and_then(|b| b.fault()) {
                self.lost(e);
            }
            self.publish(false);
        }
        self.close();
        self.open.lock().remove(&self.target.key);
    }

    fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Add { id, mut rx } => {
                self.tunes += 1;
                rx.tuned = self.tunes;
                self.rxs.insert(id, *rx);
                self.replace = true;
            }
            Cmd::Spec { id, spec } => {
                if let Some(r) = self.rxs.get_mut(&id) {
                    if r.spec.freq_hz != spec.freq_hz || r.spec.mode != spec.mode {
                        self.tunes += 1;
                        r.tuned = self.tunes;
                    }
                    r.spec = *spec;
                    if r.inside
                        && let Some(f) = self.feed.as_mut()
                    {
                        f.set_receiver(id, r.spec.clone(), r.sink.clone());
                    }
                    self.replace = true;
                }
            }
            Cmd::Remove(id) => {
                if self.rxs.remove(&id).is_some() {
                    if let Some(f) = self.feed.as_mut() {
                        f.remove_receiver(id);
                    }
                    self.replace = true;
                }
            }
            Cmd::Resume => {
                if let Some(w) = self.wait.as_mut() {
                    w.0 = Instant::now();
                }
            }
            Cmd::View { rx, view, v } => {
                if let Some(r) = self.rxs.get_mut(&rx) {
                    match v {
                        Some((spec, sink)) => {
                            let d = r.views.entry(view).or_insert_with(|| {
                                let mut d = ViewDraw::new(sink.clone());
                                d.source = wire::pb::SpectrumSource::UsbSdr;
                                d.partial = true;
                                d
                            });
                            let moved = d
                                .spec
                                .as_ref()
                                .is_none_or(|s| s.center_hz != spec.center_hz || s.span_hz != spec.span_hz);
                            d.set(spec, sink);
                            self.replace |= moved;
                        }
                        None => {
                            r.views.remove(&view);
                        }
                    }
                }
            }
            Cmd::Settings { cal_db, settings, max_rate } => {
                let cal = cal_db != self.target.cal_db;
                self.target.cal_db = cal_db;
                if max_rate != self.target.max_rate {
                    self.target.max_rate = max_rate;
                    self.replace = true;
                }
                if settings != self.target.settings {
                    self.target.settings = settings;
                    if let Some(b) = self.backend.as_mut()
                        && let Err(e) = b.configure(&self.target.settings)
                    {
                        tracing::info!("{}: its settings: {e}", self.target.label);
                    }
                }
                if cal {
                    self.set_level();
                }
            }
        }
    }

    fn open_device(&mut self) {
        self.set_phase(Phase::Connecting, String::new(), 0);
        match (self.target.open)() {
            Ok(mut b) => {
                if let Err(e) = b.configure(&self.target.settings) {
                    tracing::info!("{}: its settings: {e}", self.target.label);
                }
                tracing::info!("{}: opened", b.name());
                self.target.label = b.name();
                self.backend = Some(b);
                self.win = None;
                self.replace = true;
                self.open.lock().insert(self.target.key.clone(), true);
            }
            Err(e) => self.failed(e),
        }
    }

    fn failed(&mut self, why: String) {
        self.tries += 1;
        let s = (2u64 << self.tries.min(4)).min(30);
        let ms = now_ms() + s as i64 * 1000;
        tracing::info!("{}: {why} (again in {s} s)", self.target.label);
        self.wait = Some((Instant::now() + Duration::from_secs(s), ms, why.clone()));
        self.set_phase(Phase::Retrying, why, ms);
    }

    fn lost(&mut self, why: String) {
        self.close();
        self.failed(why);
    }

    fn close(&mut self) {
        if let Some(mut b) = self.backend.take() {
            b.stop();
            tracing::info!("{}: closed", self.target.label);
        }
        self.open.lock().insert(self.target.key.clone(), false);
        self.win = None;
        self.feed = None;
        self.est = None;
        self.next_sample = None;
        for r in self.rxs.values_mut() {
            r.inside = false;
        }
    }

    /// The window for the receivers (and their panes, as far as it can): kept while it holds them all, else the one
    /// that does, else the one round the receiver tuned last (the others outside it).
    fn place(&mut self) {
        let Some(dev) = self.backend.as_ref() else { return };
        // (no window faster than the user allows; a diversity pair's tuners at the rate they can run together)
        let paired = self
            .rxs
            .values()
            .any(|r| r.spec.diversity.is_some() || r.sink.iq_tap.lock().is_some())
            .then(|| dev.paired_rate())
            .flatten();
        let cap = match (self.target.max_rate, paired) {
            (u, Some(p)) if u <= 0.0 || p < u => p,
            (u, _) => u,
        };
        let pair_cap = paired.is_some_and(|p| p == cap);
        let b = Capped(dev.as_ref(), cap);
        let needs: Vec<(u32, (f64, f64))> = self.rxs.iter().map(|(&id, r)| (id, r.need())).collect();
        if needs.is_empty() {
            return;
        }
        let union = |it: &mut dyn Iterator<Item = (f64, f64)>| {
            it.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (lo, hi)| (a.min(lo), b.max(hi)))
        };
        let all = union(&mut needs.iter().map(|(_, s)| *s));
        let panes = union(&mut self.rxs.values().flat_map(|r| r.view_spans()));
        let fits_all = |w: &Win| needs.iter().all(|(_, (lo, hi))| w.holds(*lo, *hi));
        // The best for the receivers and their panes: the panes whole if it can, else as much of them round the
        // receivers as it can (narrowed towards them), else the receivers alone.
        let best = if panes.0.is_finite() {
            let c = (all.0 + all.1) / 2.0;
            let (mut lo, mut hi) = panes;
            let mut found = None;
            for _ in 0..24 {
                if let Some(w) = b.plan(all.0.min(lo), all.1.max(hi)).filter(&fits_all) {
                    found = Some(w);
                    break;
                }
                lo = c - (c - lo) * 0.7;
                hi = c + (hi - c) * 0.7;
            }
            found.or_else(|| b.plan(all.0, all.1))
        } else {
            b.plan(all.0, all.1)
        };
        // (kept while it holds every receiver and shows as much of the panes as the best would: no move for nothing)
        let keep = self.win.filter(|w| {
            fits_all(w)
                && (cap <= 0.0 || w.rate <= cap + 1.0)
                && (!panes.0.is_finite()
                    || best.is_none_or(|bw| {
                        w.lo_hz <= panes.0.max(bw.lo_hz) + 1.0 && w.hi_hz >= panes.1.min(bw.hi_hz) - 1.0
                    }))
        });
        let want = if let Some(w) = keep {
            w
        } else if let Some(w) = best {
            w
        } else {
            let lead = self.lead();
            let span = lead.and_then(|id| needs.iter().find(|(i, _)| *i == id)).map(|(_, s)| *s);
            match span.and_then(|(lo, hi)| b.plan(lo, hi)) {
                Some(w) => w,
                None => {
                    // (wider than the device: nothing it can do for the one tuned last; the window stays)
                    match self.win {
                        Some(w) => w,
                        None => {
                            let msg = if pair_cap {
                                format!(
                                    "wider than {:.1} MS/s takes (both its tuners at once, for diversity)",
                                    cap / 1e6
                                )
                            } else if cap > 0.0 {
                                format!("wider than {:.1} MS/s takes (its settings' limit)", cap / 1e6)
                            } else {
                                "wider than the device can take".to_string()
                            };
                            for r in self.rxs.values() {
                                set_status(r, |s| {
                                    s.phase = Phase::Ended;
                                    s.message = msg.clone();
                                });
                            }
                            return;
                        }
                    }
                }
            }
        };
        // A diversity partner's tap: its tuner where the partner's is, to the hertz, whenever that holds it (an
        // RSPduo's two tuners at one centre are off by the same, whatever their synthesisers give; at two, by
        // different amounts, and the phase between them turns).
        let follow = self.rxs.values().find_map(|r| r.sink.iq_tap.lock().as_ref().and_then(|l| l.a_win()));
        let want = match follow {
            Some(w) if w.rate == want.rate && w.dc_hz.is_some() == want.dc_hz.is_some() && fits_all(&w) => w,
            _ => want,
        };
        if self.win != Some(want) {
            let b = self.backend.as_mut().expect("open");
            tracing::debug!(
                "{}: window at {:.3} kHz, {:.3} MS/s ({:.3}–{:.3} MHz)",
                b.name(),
                want.center_hz / 1e3,
                want.rate / 1e6,
                want.lo_hz / 1e6,
                want.hi_hz / 1e6
            );
            let same_rate = self.win.is_some_and(|w| w.rate == want.rate);
            let r = if same_rate { b.retune(&want) } else { b.start(&want) };
            if let Err(e) = r {
                self.lost(e);
                return;
            }
            if !same_rate || self.feed.is_none() {
                self.feed = None;
                self.est = Some(RateEst::new(want.rate));
                self.next_sample = None;
            }
            self.win = Some(want);
        }
        // Narrowed to what the receivers inside it and the panes (as far as it shows them) need: kept while that
        // still holds them and narrowing further wouldn't save a factor of 4 (each change starts the receivers
        // afresh).
        let inside = union(&mut needs.iter().filter(|(_, (lo, hi))| want.holds(*lo, *hi)).map(|(_, s)| *s));
        let kept = if panes.0.is_finite() {
            let (lo, hi) = (panes.0.max(want.lo_hz), panes.1.min(want.hi_hz));
            if hi > lo { (inside.0.min(lo), inside.1.max(hi)) } else { inside }
        } else {
            inside
        };
        let min_rate = self.rxs.values().map(|r| r.spec.rate as f64).fold(0.0, f64::max);
        let div = self.rxs.values().any(|r| r.spec.diversity.is_some() || r.sink.iq_tap.lock().is_some());
        let best = narrow::choose(want.rate, want.lo_hz, want.hi_hz, kept.0, kept.1, min_rate, div);
        let cur = self.narrow.as_ref().map(|n| n.plan).filter(|_| self.feed.is_some());
        let plan = match (cur, best) {
            (Some(c), Some(b)) if c.holds(want.rate, kept.0, kept.1) && b.d < 4 * c.d => Some(c),
            _ => best,
        };
        if self.feed.is_none() || plan != cur {
            let (fs, center, per) = match plan {
                Some(p) => (want.rate / p.d as f64, p.center_hz, p.d as f64),
                None => (want.rate, want.center_hz, 1.0),
            };
            tracing::debug!(
                "{}: its receivers' stream at {:.1} kS/s round {:.3} kHz",
                self.target.label,
                fs / 1e3,
                center / 1e3
            );
            let mut f = IqFeed::new(fs, center, per);
            if let Some(e) = self.est.as_ref() {
                f.set_true_rate(e.fs / per);
            }
            self.feed = Some(f);
            self.narrow = plan.map(|p| narrow::Narrow::new(p, want.rate));
            for r in self.rxs.values_mut() {
                r.inside = false;
            }
            self.set_level();
        }
        let feed = self.feed.as_mut().expect("a feed");
        for (id, (lo, hi)) in needs {
            let r = self.rxs.get_mut(&id).expect("a receiver");
            let inside = want.holds(lo, hi);
            if inside && !r.inside {
                feed.set_receiver(id, r.spec.clone(), r.sink.clone());
            } else if !inside && r.inside {
                feed.remove_receiver(id);
            }
            r.inside = inside;
        }
        // (a receiver running diversity: its window, for its partner's tuner to sit at)
        for r in self.rxs.values() {
            if let Some(ds) = r.spec.diversity.as_ref() {
                ds.link.set_a_win(self.win);
            }
        }
        self.publish(true);
    }

    fn set_level(&mut self) {
        let (Some(b), Some(f)) = (self.backend.as_ref(), self.feed.as_mut()) else { return };
        f.set_level_db(b.fs_dbm() - self.gain_db + self.target.cal_db);
    }

    fn block(&mut self, blk: Blk) {
        let Some(f) = self.feed.as_mut() else { return };
        if blk.iq.is_empty() {
            return;
        }
        // (narrowed: the feed's centre is the narrowing's, whatever the device's)
        if self.narrow.is_none() && blk.center_hz != f.center() && blk.center_hz > 0.0 {
            f.set_center(blk.center_hz);
        }
        if blk.gain_db != self.gain_db {
            self.gain_db = blk.gain_db;
            self.set_level();
        }
        self.overload = blk.overload;
        let f = self.feed.as_mut().expect("a feed");
        let d = self.narrow.as_ref().map_or(1.0, |n| n.plan.d as f64);
        // (a gap the device says nothing of, or a restart: the clock measured afresh)
        let est = self.est.get_or_insert_with(|| RateEst::new(f.rate() * d));
        if self.next_sample.is_some_and(|n| n != blk.first_sample) {
            est.reset();
            self.breaks += 1;
        }
        let end = blk.first_sample + blk.iq.len() as u64;
        let (tb, changed) = est.arrived(end, now_ns());
        if changed {
            f.set_true_rate(est.fs / d);
        }
        f.set_time(Some(tb));
        self.next_sample = Some(end);
        f.set_shared_off(blk.shared.map(|n| n as i64 - blk.first_sample as i64));
        f.set_gain_db(Some(blk.gain_db));
        let iq: &[Complex32] = match self.narrow.as_mut() {
            None => {
                f.push(blk.first_sample, &blk.iq);
                &blk.iq
            }
            Some(n) => {
                // (the shift's phase from the count an RSPduo's tuners share, when there is one: both alike)
                let at = blk.shared.unwrap_or(blk.first_sample);
                if let Some(t) = n.push(blk.first_sample, at, blk.center_hz, &blk.iq, &mut self.narrowed) {
                    f.push(t, &self.narrowed);
                }
                &self.narrowed
            }
        };
        let (center, fs) = (f.center(), f.rate());
        let to_dbm = self.backend.as_ref().map_or(0.0, |b| b.fs_dbm()) - self.gain_db + self.target.cal_db;
        for r in self.rxs.values_mut() {
            for v in r.views.values_mut() {
                v.samples(iq, center, fs, to_dbm);
            }
        }
        if self.tries > 0 {
            self.tries = 0;
            self.wait = None;
        }
    }

    fn set_phase(&mut self, phase: Phase, message: String, retry_ms: i64) {
        for r in self.rxs.values() {
            set_status(r, |s| {
                s.phase = phase;
                s.message = message.clone();
                s.retry_ms = retry_ms;
            });
        }
    }

    /// The receiver the window follows when it can't hold them all: one running diversity (or a diversity
    /// partner's tap), whose pair is lost outside it, else the one tuned last.
    fn lead(&self) -> Option<u32> {
        self.rxs
            .iter()
            .max_by_key(|(_, r)| (r.spec.diversity.is_some() || r.sink.iq_tap.lock().is_some(), r.tuned))
            .map(|(&id, _)| id)
    }

    /// Each receiver's status from the device's (at once when `now`, else at most every `PUBLISH`).
    fn publish(&mut self, now: bool) {
        if !now && self.published.is_some_and(|t| t.elapsed() < PUBLISH) {
            return;
        }
        self.published = Some(Instant::now());
        let Some(b) = self.backend.as_ref() else { return };
        let st = b.state();
        // (each break said once, with what the driver says of keeping up: heard as clicks)
        if self.breaks > self.breaks_logged || st.dropped > self.dropped_logged {
            let up = b.keeping_up();
            tracing::warn!(
                "{}: samples lost: {} break{} in the count (lost by the device or its driver), {} samples dropped as late{}{}",
                b.name(),
                self.breaks - self.breaks_logged,
                if self.breaks - self.breaks_logged == 1 { "" } else { "s" },
                st.dropped.saturating_sub(self.dropped_logged),
                if up.is_empty() { "" } else { "; " },
                up
            );
            self.breaks_logged = self.breaks;
            self.dropped_logged = st.dropped;
        }
        let n = self.rxs.len() as u32;
        let (win, label, gain, ovl) = (self.win, b.name(), self.gain_db, self.overload || st.overload);
        let by = self.narrow.as_ref().map_or(1, |n| n.plan.d as u32);
        let lead = self.lead();
        for (&id, r) in &self.rxs {
            let outside = win.is_some() && !r.inside;
            set_status(r, |s| {
                s.device = label.clone();
                s.receivers = n;
                s.gain_db = gain;
                s.overload = ovl;
                s.dropped = st.dropped;
                s.narrowed_by = by;
                if let Some(w) = win {
                    (s.center_hz, s.rate, s.lo_hz, s.hi_hz) = (w.center_hz, w.rate, w.lo_hz, w.hi_hz);
                }
                s.outside = outside;
                if s.phase != Phase::Ended || win.is_some() {
                    s.phase = Phase::Live;
                    s.retry_ms = 0;
                    s.message = if outside {
                        let w = win.expect("a window");
                        let why = if Some(id) != lead { "following another receiver" } else { "" };
                        format!(
                            "outside its window, {:.3}–{:.3} MHz{}{}",
                            w.lo_hz / 1e6,
                            w.hi_hz / 1e6,
                            if why.is_empty() { "" } else { ": " },
                            why
                        )
                    } else {
                        String::new()
                    };
                }
            });
        }
    }
}

/// A receiver's status changed as `f` says: its page told when it did.
fn set_status(r: &DevRx, f: impl FnOnce(&mut UsbStatus)) {
    let mut s = r.status.lock();
    let was = s.clone();
    f(&mut s);
    if *s != was {
        drop(s);
        r.sink.info_changed.store(true, Ordering::Release);
        r.sink.notify.notify_one();
    }
}

pub mod airspy;
pub mod narrow;
pub mod rsp;

#[cfg(test)]
mod tests;
