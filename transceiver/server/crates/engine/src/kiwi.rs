//! KiwiSDR (Offload) receivers: a receiver whose antenna is a KiwiSDR running kiwi-offload
//! (https://github.com/madpsy/kiwi-offload), not its stock software. Unlike an UberSDR receiver it takes raw I/Q: a
//! slice of the band from the box's kbridge (TCP 9073), run through this server's own receiver chain as a radio's
//! DDC window is (`feed::IqFeed`), so every control applies and the time of each sample is the box's (GPS when it has
//! a fix).
//!
//! kbridge serves one host at a time, so a box has one attachment for the whole server, shared by every session's
//! receivers on it (`Boxes`): its own thread, attached while a receiver is on the box and let go `LINGER` after the
//! last has gone (so a receiver closed and opened again doesn't lose the box to someone else meanwhile). Each
//! receiver has a slice of its own, as narrow as covers it with room to retune (R 256: 130 kS/s, 104 kHz usable); a
//! retune inside that is local (the channel moves in the slice), past it the slice is moved. The box is never taken
//! from another host: one that has it makes the receivers wait ("in use by …"), looked at again every `BUSY_RECHECK`.

use crate::receivers::{AudioSink, ReceiverSpec};
use crate::{IqFeed, TimeBase, ViewSink, ViewSpec};
use crossbeam_channel::{Receiver as Rx, RecvTimeoutError, Sender};
use dsp::demod::Mode;
use kiwioffload::{Board, Event, Host, IqBlock, Options, SliceMsg, SliceSpec, SliceStatus, TimeMap, TimeSource};
use num_complex::Complex32;
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod boxdemod;

/// How long a box stays attached after its last receiver has gone.
pub const LINGER: Duration = Duration::from_secs(30);
/// A box another host has is looked at again this often.
const BUSY_RECHECK: Duration = Duration::from_secs(15);
/// The box's info (overload, GPS) asked for this often while attached.
const INFO_EVERY: Duration = Duration::from_secs(3);
/// Slice moves at most this often (a VFO drag sends its last position).
const MOVE_GAP: Duration = Duration::from_millis(50);
/// A receiver's slice: R 256, the narrowest a wide DDC gives (any of the 14 can carry it).
pub const RX_R: u32 = 256;
/// Room kept between a receiver's channel and its slice's usable edge before the slice is moved.
const GUARD_HZ: f64 = 2_000.0;
/// A KiwiSDR 2's ADC full scale at the antenna, dBm (unmeasured: its 2 Vpp LTC2248 behind the LTC6401-20's 20 dB,
/// about +10 dBm at the ADC). Each box's calibration (`BoxTarget::cal_db`) corrects it.
pub const ADC_FS_DBM: f32 = -10.0;
/// The mantissa bits asked for a slice (kbridge's default; 14 would cost 17 % more of the link for no audible gain
/// on a receiver's slice).
const BITS: u8 = 12;

/// Which box, and how this server treats it.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxTarget {
    /// The saved box's id (0: not saved).
    pub box_id: u32,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub web_port: u16,
    /// dB added to its levels (its own calibration).
    pub cal_db: f32,
}

impl BoxTarget {
    pub fn key(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Connecting,
    Live,
    /// The network failed: trying again at `retry_ms`.
    Retrying,
    /// The box refused the slice (its link full, no DDC free): stopped until the receiver is tuned or resumed.
    Ended,
    /// Another host has the box's kbridge.
    Busy,
}

/// A receiver's connection now, for its page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KiwiStatus {
    pub phase: Phase,
    pub message: String,
    pub retry_ms: i64,
    pub slice_center_hz: f64,
    pub slice_rate: f64,
    pub slice_bits: u32,
    /// What the box's links carry for this server (all its receivers), and their most.
    pub link_bps: u64,
    pub link_max_bps: u64,
    pub time_source: String,
    pub gps_state: String,
    pub overload: bool,
    pub receivers: u32,
    /// Demodulated by the box: kweb's source its VFO is in, as kweb names it, and the audio's codec.
    pub box_source: String,
    pub box_codec: String,
}

/// Who demodulates a receiver on a box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Demod {
    /// This server: raw I/Q from kbridge through the receiver chain here.
    #[default]
    Server,
    /// The box: a listener on its web server (kweb), its audio processed here after its demodulator.
    Box,
}

enum Cmd {
    Add { id: u32, rx: Box<BoxRx> },
    Spec { id: u32, spec: Box<ReceiverSpec>, keep: bool },
    Remove(u32),
    Resume(u32),
    View { rx: u32, view: u32, v: Option<(ViewSpec, Arc<ViewSink>)> },
    Cal(f32),
}

/// One box's attachment: its thread, while it has receivers (and `LINGER` after).
struct BoxLink {
    tx: Sender<Cmd>,
    /// The thread has finished (or is finishing): a new receiver needs a new link.
    done: Arc<AtomicBool>,
}

/// Told as a box is attached or let go (its key, `BoxTarget::key`), and of each info the box sends while attached (the
/// saved box's id, its key, the info): the saved list's "in use by this server" and its latest info.
pub type AttachedHook = Arc<dyn Fn(&str, bool) + Send + Sync>;
pub type InfoHook = Arc<dyn Fn(u32, &str, &kiwioffload::Info) + Send + Sync>;

/// Every box this server is attached to (or attaching), by its address.
#[derive(Default)]
pub struct Boxes {
    links: Arc<Mutex<HashMap<String, BoxLink>>>,
    /// Boxes attached now (host:port), for the saved list's "in use by this server".
    attached: Arc<Mutex<HashMap<String, bool>>>,
    hooks: Option<(AttachedHook, InfoHook)>,
}

impl Boxes {
    pub fn new() -> Arc<Boxes> {
        Arc::new(Boxes::default())
    }

    pub fn with_hooks(attached: AttachedHook, info: InfoHook) -> Arc<Boxes> {
        Arc::new(Boxes { hooks: Some((attached, info)), ..Boxes::default() })
    }

    /// Whether this server has the box's kbridge now.
    pub fn attached(&self, key: &str) -> bool {
        self.attached.lock().get(key).copied().unwrap_or(false)
    }

    fn send(&self, target: &BoxTarget, cmd: Cmd) {
        let key = target.key();
        let mut links = self.links.lock();
        if let Some(l) = links.get(&key)
            && !l.done.load(Ordering::Acquire)
        {
            match l.tx.send(cmd) {
                Ok(()) => return,
                Err(e) => return self.spawn(&mut links, key, target, e.0),
            }
        }
        self.spawn(&mut links, key, target, cmd);
    }

    fn spawn(&self, links: &mut HashMap<String, BoxLink>, key: String, target: &BoxTarget, first: Cmd) {
        let (tx, rx) = crossbeam_channel::unbounded();
        let done = Arc::new(AtomicBool::new(false));
        let _ = tx.send(first);
        links.insert(key.clone(), BoxLink { tx, done: done.clone() });
        let (links_, attached, t, hooks) =
            (self.links.clone(), self.attached.clone(), target.clone(), self.hooks.clone());
        let _ = std::thread::Builder::new().name("kiwi".into()).spawn(move || {
            dsp::flush_denormals();
            let mut b = BoxThread::new(t, attached.clone());
            b.hooks = hooks.clone();
            b.run(&rx, &links_, &done, &key);
            attached.lock().remove(&key);
            if let Some((a, _)) = hooks {
                a(&key, false);
            }
        });
    }
}

/// A receiver on a box. Dropped: its slice goes (or its listener on the box's web server).
pub struct KiwiRx {
    id: u32,
    boxes: Arc<Boxes>,
    pub target: BoxTarget,
    pub status: Arc<Mutex<KiwiStatus>>,
    /// Demodulated by the box: its listener there (None: demodulated here, a slice from the box's thread).
    listener: Option<boxdemod::Listener>,
}

impl Drop for KiwiRx {
    fn drop(&mut self) {
        if self.listener.is_none() {
            self.boxes.send(&self.target, Cmd::Remove(self.id));
        }
    }
}

/// Each receiver's key on its box's thread: unique on this server (sessions' receiver ids aren't, and they share the
/// thread).
static NEXT_KEY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

impl KiwiRx {
    /// A receiver on the box. Demodulated here: attached if it isn't, a slice asked for. By the box: a listener on its
    /// web server. `ctl`: its session's (this station keyed: the audio muted, as the radio's receivers are, unless
    /// `keep`: heard while transmitting).
    pub fn start(
        boxes: &Arc<Boxes>,
        target: BoxTarget,
        spec: ReceiverSpec,
        keep: bool,
        sink: Arc<AudioSink>,
        ctl: Arc<crate::remote::UbersdrCtl>,
        demod: Demod,
    ) -> KiwiRx {
        let id = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
        let status = Arc::new(Mutex::new(KiwiStatus::default()));
        if demod == Demod::Box {
            let l = boxdemod::Listener::start(target.clone(), spec, keep, sink, ctl, status.clone());
            return KiwiRx { id, boxes: boxes.clone(), target, status, listener: Some(l) };
        }
        let mut rx = BoxRx::new(spec, sink, status.clone(), ctl);
        rx.keep = keep;
        boxes.send(&target, Cmd::Add { id, rx: Box::new(rx) });
        boxes.send(&target, Cmd::Cal(target.cal_db));
        KiwiRx { id, boxes: boxes.clone(), target, status, listener: None }
    }

    pub fn demod(&self) -> Demod {
        if self.listener.is_some() { Demod::Box } else { Demod::Server }
    }

    /// New settings: a retune local while the channel stays inside the slice, else the slice moved (by the box: its
    /// VFO set). `keep`: heard while transmitting.
    pub fn set(&self, spec: ReceiverSpec, keep: bool) {
        match self.listener.as_ref() {
            Some(l) => l.set(spec, keep),
            None => self.boxes.send(&self.target, Cmd::Spec { id: self.id, spec: Box::new(spec), keep }),
        }
    }

    /// Ask again now: after the box refused the slice, or instead of waiting for the box (or the network).
    pub fn resume(&self) {
        match self.listener.as_ref() {
            Some(l) => l.resume(),
            None => self.boxes.send(&self.target, Cmd::Resume(self.id)),
        }
    }

    /// A view (by its id) to draw this receiver's box in, or (None) not that one any more: from its slice while the
    /// view's span is inside it, else the box's whole-band rows.
    pub fn set_view(&self, view: u32, v: Option<(ViewSpec, Arc<ViewSink>)>) {
        match self.listener.as_ref() {
            Some(l) => l.set_view(view, v),
            None => self.boxes.send(&self.target, Cmd::View { rx: self.id, view, v }),
        }
    }
}

/// A receiver's part of the box's thread.
struct BoxRx {
    spec: ReceiverSpec,
    sink: Arc<AudioSink>,
    status: Arc<Mutex<KiwiStatus>>,
    ctl: Arc<crate::remote::UbersdrCtl>,
    /// Heard while this station transmits (else muted then).
    keep: bool,
    /// Its slice on the box (this host's slice id), once asked for.
    slice: Option<u32>,
    /// What was asked: centre and width (0: none yet).
    asked: (f64, f64),
    /// The slice as the box has it: R, gain, bits, and the centre for each of its configurations (KOS1 `rel` % 256).
    r: Option<u32>,
    gain: u32,
    bits: u32,
    centers: HashMap<u8, f64>,
    center: f64,
    feed: Option<IqFeed>,
    /// Refused (why), until tuned again or resumed.
    refused: Option<String>,
    /// A move wanted, held until `MOVE_GAP` has passed.
    move_due: Option<Instant>,
    last_move: Option<Instant>,
    views: BTreeMap<u32, ViewDraw>,
    live: bool,
}

impl BoxRx {
    fn new(
        spec: ReceiverSpec,
        sink: Arc<AudioSink>,
        status: Arc<Mutex<KiwiStatus>>,
        ctl: Arc<crate::remote::UbersdrCtl>,
    ) -> BoxRx {
        BoxRx {
            spec,
            sink,
            status,
            ctl,
            keep: false,
            slice: None,
            asked: (0.0, 0.0),
            r: None,
            gain: 0,
            bits: 0,
            centers: HashMap::new(),
            center: 0.0,
            feed: None,
            refused: None,
            move_due: None,
            last_move: None,
            views: BTreeMap::new(),
            live: false,
        }
    }
}

/// Where a receiver's channel is (Hz, absolute) and how far either side of it the slice must reach.
pub fn channel_of(spec: &ReceiverSpec) -> (f64, f64) {
    let c = spec.freq_hz + spec.mode.channel_offset(spec.cw_pitch_hz);
    let iq = if spec.mode == Mode::Iq && crate::receivers::IQ_RATES.contains(&spec.rate) {
        spec.rate as f64 / 2.0
    } else {
        0.0
    };
    let (lo, hi) = spec.widest();
    (c, lo.abs().max(hi.abs()).max(iq) + GUARD_HZ)
}

/// The slice a receiver wants: its usable width (R 256's, or the IQ rate's when wider), on the board.
pub fn slice_width(board: &Board, spec: &ReceiverSpec) -> f64 {
    let base = board.width_for_r(RX_R);
    let (_, half) = channel_of(spec);
    base.max(2.0 * half).min(board.max_width_hz())
}

/// Whether a receiver tuned to `spec` still fits its slice (centred `center`, `usable` Hz wide): a local retune.
pub fn fits(spec: &ReceiverSpec, center: f64, usable: f64) -> bool {
    let (c, half) = channel_of(spec);
    (c - center).abs() + half <= usable / 2.0
}

/// A slice's centre for a channel at `c`: on 100 Hz (kbridge tunes to the Hz; a round centre reads better), within
/// what the box tunes.
pub fn slice_center(c: f64, board: &Board) -> f64 {
    ((c / 100.0).round() * 100.0).clamp(0.0, board.max_center_hz())
}

/// dB added to a slice's passband power (its samples' units: the DDC's 16-bit full scale is 1) to give dBm at the
/// antenna: the ADC's full scale in dBm, less where an ADC full-scale sine sits in those units at this R and gain.
pub fn level_db(r: u32, gain: u32, cal_db: f32) -> f32 {
    let g = kiwioffload::ddc_gain(r, gain.min(8) as u8);
    ADC_FS_DBM - (20.0 * g.max(1e-12).log10()) as f32 + cal_db
}

/// A slice's samples' time: the feed's ticks are the box's ADC ticks of each sample's 2Rk slot (rtick + 2Rk); a
/// sample's UTC is the map's, at that tick plus the slice's filter offset (t_off_c0 + t_off_c1 R).
pub fn time_base(m: &TimeMap, r: u32) -> Option<TimeBase> {
    if !m.valid() {
        return None;
    }
    let off = m.t_off_c0 as f64 + m.t_off_c1 as f64 * r as f64;
    // (whole seconds as an integer: map_utc × 1e9 is past what an f64 holds to the nanosecond)
    let secs = m.map_utc.floor();
    let utc_ns = secs as i64 * 1_000_000_000 + ((m.map_utc - secs) * 1e9).round() as i64;
    Some(TimeBase { tick: m.map_ticks as f64 - off, utc_ns, ns_per_tick: 1e9 / m.adc_hz })
}

/// What a box is asked, so the thread can be tried without one (tests).
trait Kbridge {
    fn set_slice(&self, slice: u32, spec: &SliceSpec) -> Result<(), kiwioffload::Error>;
    fn retune(&self, slice: u32, center_hz: f64) -> Result<(), kiwioffload::Error>;
    fn delete_slice(&self, slice: u32) -> Result<(), kiwioffload::Error>;
    fn free_slice(&self) -> Option<u32>;
}

impl Kbridge for Host {
    fn set_slice(&self, slice: u32, spec: &SliceSpec) -> Result<(), kiwioffload::Error> {
        Host::set_slice(self, slice, spec)
    }
    fn retune(&self, slice: u32, center_hz: f64) -> Result<(), kiwioffload::Error> {
        Host::retune(self, slice, center_hz)
    }
    fn delete_slice(&self, slice: u32) -> Result<(), kiwioffload::Error> {
        Host::delete_slice(self, slice)
    }
    fn free_slice(&self) -> Option<u32> {
        Host::free_slice(self)
    }
}

/// A box's thread: its attachment, its receivers, their slices and feeds.
struct BoxThread {
    target: BoxTarget,
    attached: Arc<Mutex<HashMap<String, bool>>>,
    rxs: BTreeMap<u32, BoxRx>,
    board: Board,
    time: Option<TimeMap>,
    info: Option<kiwioffload::Info>,
    cal_db: f32,
    /// The box's whole-band row (dBFS per bin, 0 Hz up to adc/2), the latest.
    row: Option<(f64, Vec<f32>)>,
    asked_rows: bool,
    /// The box's raw ADC snapshots (16384 samples, 10 a second): the full band as the radio's is made, by this
    /// server's own FFT. Asked for while a pane is wider than its slice; its rows (`row`) only stand in until they come.
    snap: Option<dsp::snapshot::SnapshotSpectrum>,
    snap_on: bool,
    last_snap: Option<Instant>,
    /// Why the receivers wait, and until when (the next attach; and as ms since 1970, for the page).
    wait: Option<(Phase, String, Instant, i64)>,
    tries: u32,
    hooks: Option<(AttachedHook, InfoHook)>,
    /// The box's own zoomable waterfall (kweb's, as its web page has it): a pane zoomed in away from its receiver's
    /// slice, 1.96 MHz across or less, drawn from it.
    kweb: KwebLink,
}

/// A link to the box's web server's waterfall, for one zoomed pane at a time (kweb: one view a listener).
#[derive(Default)]
struct KwebLink {
    conn: Option<kiwioffload::KwebWaterfall>,
    connecting: Option<crossbeam_channel::Receiver<Result<kiwioffload::KwebWaterfall, kiwioffload::Error>>>,
    /// The pane it draws (receiver, view) and the view sent for it.
    pane: Option<(u32, u32)>,
    sent: Option<(f64, f64, u32)>,
    /// The view as kweb has it (its edges: moved inside the band, at least its narrowest span).
    view: Option<kiwioffload::kweb::View>,
    detail_hz: f64,
    last_row: Option<Instant>,
    /// Not tried again before (it failed, or the box has no web server).
    retry_at: Option<Instant>,
    /// No pane zoomed since: let go after `KWEB_LINGER` (a pan or a band change doesn't join again).
    unused_since: Option<Instant>,
}

/// How long the box's web waterfall is kept with no pane zoomed, and how long after a failure it's tried again.
const KWEB_LINGER: Duration = Duration::from_secs(15);
const KWEB_RETRY: Duration = Duration::from_secs(30);
/// The rows of the web waterfall stand for a pane's only while fresh (else the full band's snapshots draw it).
const KWEB_FRESH: Duration = Duration::from_secs(2);

impl KwebLink {
    fn fresh(&self, rx: u32, view: u32) -> bool {
        self.pane == Some((rx, view)) && self.last_row.is_some_and(|t| t.elapsed() < KWEB_FRESH)
    }
}

impl BoxThread {
    fn new(target: BoxTarget, attached: Arc<Mutex<HashMap<String, bool>>>) -> BoxThread {
        BoxThread {
            cal_db: target.cal_db,
            target,
            attached,
            rxs: BTreeMap::new(),
            board: Board::of(kiwioffload::BoardKind::KiwiSdr),
            time: None,
            info: None,
            row: None,
            asked_rows: false,
            snap: None,
            snap_on: false,
            last_snap: None,
            wait: None,
            tries: 0,
            hooks: None,
            kweb: KwebLink::default(),
        }
    }

    fn set_attached(&self, key: &str, on: bool) {
        self.attached.lock().insert(key.to_string(), on);
        if let Some((a, _)) = self.hooks.as_ref() {
            a(key, on);
        }
    }

    fn run(&mut self, cmds: &Rx<Cmd>, links: &Mutex<HashMap<String, BoxLink>>, done: &AtomicBool, key: &str) {
        let mut host: Option<Host> = None;
        let mut events: Option<Rx<Event>> = None;
        let mut idle_since: Option<Instant> = None;
        let mut last_info = Instant::now();
        loop {
            // Commands first (all waiting), then the box's events (a short wait when there are none).
            while let Ok(c) = cmds.try_recv() {
                self.command(c, host.as_ref().map(|h| h as &dyn Kbridge));
            }
            if self.rxs.is_empty() {
                let since = *idle_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= LINGER || host.is_none() {
                    // (gone for good only with nothing queued: a receiver added meanwhile keeps the thread)
                    let mut l = links.lock();
                    if cmds.is_empty() {
                        done.store(true, Ordering::Release);
                        l.remove(key);
                        drop(l);
                        if let Some(h) = host.take() {
                            let _ = h.detach();
                        }
                        tracing::info!("KiwiSDR (Offload) {}: let go", self.target.key());
                        return;
                    }
                    continue;
                }
            } else {
                idle_since = None;
            }
            if host.is_none() && !self.rxs.is_empty() {
                let due = self.wait.as_ref().is_none_or(|(_, _, at, _)| Instant::now() >= *at);
                if due && let Ok(h) = self.attach() {
                    events = Some(h.events());
                    host = Some(h);
                    self.set_attached(key, true);
                    last_info = Instant::now() - INFO_EVERY;
                }
            }
            if let Some(h) = host.as_ref() {
                self.slices(h);
                if last_info.elapsed() >= INFO_EVERY {
                    last_info = Instant::now();
                    let _ = h.request_info();
                }
                let wide = self.wants_rows();
                if wide && !self.asked_rows {
                    self.asked_rows = h.request_full_row().is_ok();
                }
                if wide != self.snap_on && h.raw_snapshots(wide).is_ok() {
                    self.snap_on = wide;
                }
            }
            let ev = match events.as_ref() {
                Some(e) => e.recv_timeout(Duration::from_millis(20)),
                None => {
                    // (no box: wait on the commands instead)
                    match cmds.recv_timeout(Duration::from_millis(200)) {
                        Ok(c) => self.command(c, None),
                        Err(RecvTimeoutError::Disconnected) => {}
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    self.kweb_tick();
                    self.publish();
                    continue;
                }
            };
            match ev {
                Ok(Event::Closed(e)) => {
                    let why = e.to_string();
                    tracing::info!("KiwiSDR (Offload) {}: {why}", self.target.key());
                    host = None;
                    events = None;
                    self.set_attached(key, false);
                    self.lost(&why);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    host = None;
                    events = None;
                    self.set_attached(key, false);
                    self.lost("the connection ended");
                }
                Ok(e) => {
                    let h = host.as_ref().map(|h| h as &dyn Kbridge);
                    self.event(e, h);
                    // (more waiting: taken in one go, up to a block's worth, so the commands aren't starved)
                    if let Some(rx) = events.as_ref() {
                        for _ in 0..64 {
                            match rx.try_recv() {
                                Ok(Event::Closed(e)) => {
                                    let why = e.to_string();
                                    tracing::info!("KiwiSDR (Offload) {}: {why}", self.target.key());
                                    host = None;
                                    self.set_attached(key, false);
                                    self.lost(&why);
                                    break;
                                }
                                Ok(e) => self.event(e, host.as_ref().map(|h| h as &dyn Kbridge)),
                                Err(_) => break,
                            }
                        }
                        if host.is_none() {
                            events = None;
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.kweb_tick();
            self.publish();
        }
    }

    fn attach(&mut self) -> Result<Host, ()> {
        let opts = Options {
            label: format!("hl2trx {}", env!("CARGO_PKG_VERSION")),
            probe_first: true,
            time_frames: true,
            ..Options::default()
        };
        match Host::attach(&self.target.host, self.target.port, opts) {
            Ok(h) => {
                tracing::info!("KiwiSDR (Offload) {}: attached", self.target.key());
                if let Some(i) = h.info() {
                    self.board = i.hardware();
                    if let Some((_, f)) = self.hooks.as_ref() {
                        f(self.target.box_id, &self.target.key(), i);
                    }
                    self.info = Some(i.clone());
                }
                self.wait = None;
                self.tries = 0;
                for r in self.rxs.values_mut() {
                    r.slice = None;
                    r.asked = (0.0, 0.0);
                }
                Ok(h)
            }
            Err(kiwioffload::Error::InUse(who)) => {
                let msg =
                    if who.is_empty() { "in use by another host".to_string() } else { format!("in use by {who}") };
                self.wait = Some(waiting(Phase::Busy, msg, BUSY_RECHECK));
                Err(())
            }
            Err(e) => {
                self.tries += 1;
                let s = (2u64 << self.tries.min(4)).min(30);
                self.wait = Some(waiting(Phase::Retrying, e.to_string(), Duration::from_secs(s)));
                Err(())
            }
        }
    }

    /// The connection is gone: every slice with it; tried again soon.
    fn lost(&mut self, why: &str) {
        self.tries += 1;
        let s = (2u64 << self.tries.min(4)).min(30);
        self.wait = Some(waiting(Phase::Retrying, why.to_string(), Duration::from_secs(s)));
        self.asked_rows = false;
        self.snap_on = false;
        for r in self.rxs.values_mut() {
            r.slice = None;
            r.asked = (0.0, 0.0);
            r.live = false;
        }
    }

    fn command(&mut self, c: Cmd, h: Option<&dyn Kbridge>) {
        match c {
            Cmd::Add { id, rx } => {
                self.rxs.insert(id, *rx);
            }
            Cmd::Spec { id, spec, keep } => {
                if let Some(r) = self.rxs.get_mut(&id) {
                    r.spec = *spec;
                    r.keep = keep;
                    r.refused = None;
                    if let Some(f) = r.feed.as_mut() {
                        f.set_receiver(id, r.spec.clone(), r.sink.clone());
                    }
                    // (moved or widened when it no longer fits: held to `MOVE_GAP`)
                    let usable = r.asked.1;
                    if r.slice.is_some()
                        && (!fits(&r.spec, r.center_or_asked(), usable)
                            || slice_width(&self.board, &r.spec) > usable + 1.0)
                    {
                        r.move_due = Some(r.last_move.map_or(Instant::now(), |t| t + MOVE_GAP));
                    }
                }
            }
            Cmd::Remove(id) => {
                if let Some(r) = self.rxs.remove(&id)
                    && let (Some(s), Some(h)) = (r.slice, h)
                {
                    let _ = h.delete_slice(s);
                }
            }
            Cmd::Resume(id) => {
                if let Some(r) = self.rxs.get_mut(&id) {
                    r.refused = None;
                }
                // (waiting on the box or the network: now)
                if let Some((_, _, at, ms)) = self.wait.as_mut() {
                    *at = Instant::now();
                    *ms = now_ms();
                }
            }
            Cmd::View { rx, view, v } => {
                if let Some(r) = self.rxs.get_mut(&rx) {
                    match v {
                        Some((spec, sink)) => {
                            r.views.entry(view).or_insert_with(|| ViewDraw::new(sink.clone())).set(spec, sink);
                        }
                        None => {
                            r.views.remove(&view);
                        }
                    }
                }
            }
            Cmd::Cal(db) => {
                self.cal_db = db;
                for r in self.rxs.values_mut() {
                    if let (Some(f), Some(rr)) = (r.feed.as_mut(), r.r) {
                        f.set_level_db(level_db(rr, r.gain, db));
                    }
                }
            }
        }
    }

    /// Slices asked for (receivers without), and moves that are due.
    fn slices(&mut self, h: &dyn Kbridge) {
        let board = self.board;
        let ids: Vec<u32> = self.rxs.keys().copied().collect();
        for id in ids {
            let r = self.rxs.get_mut(&id).unwrap();
            if r.refused.is_some() {
                continue;
            }
            let width = slice_width(&board, &r.spec);
            let (c, _) = channel_of(&r.spec);
            match r.slice {
                None => {
                    let Some(s) = h.free_slice() else {
                        r.refused = Some("no slice free on the box".into());
                        continue;
                    };
                    let center = slice_center(c, &board);
                    let spec = SliceSpec {
                        center_hz: center,
                        width_hz: width,
                        gain: None,
                        bits: BITS,
                        route: kiwioffload::Route::Auto,
                    };
                    match h.set_slice(s, &spec) {
                        Ok(()) => {
                            r.slice = Some(s);
                            r.asked = (center, width);
                            r.last_move = Some(Instant::now());
                        }
                        Err(e) => r.refused = Some(e.to_string()),
                    }
                }
                Some(s) => {
                    if r.move_due.is_some_and(|t| Instant::now() >= t) {
                        r.move_due = None;
                        let center = slice_center(c, &board);
                        let res = if width > r.asked.1 + 1.0 || width + 1.0 < r.asked.1 {
                            h.set_slice(
                                s,
                                &SliceSpec {
                                    center_hz: center,
                                    width_hz: width,
                                    gain: None,
                                    bits: BITS,
                                    route: kiwioffload::Route::Auto,
                                },
                            )
                        } else {
                            h.retune(s, center)
                        };
                        match res {
                            Ok(()) => {
                                r.asked = (center, width);
                                r.last_move = Some(Instant::now());
                            }
                            Err(e) => r.refused = Some(e.to_string()),
                        }
                    }
                }
            }
        }
    }

    fn event(&mut self, e: Event, h: Option<&dyn Kbridge>) {
        match e {
            Event::Iq(b) => self.iq(b),
            Event::Slice(m) => self.slice_msg(m, h),
            Event::Time(m) => {
                self.time = Some(m);
                for r in self.rxs.values_mut() {
                    if let (Some(f), Some(rr)) = (r.feed.as_mut(), r.r) {
                        f.set_true_rate(m.rate(rr));
                        f.set_time(time_base(&m, rr));
                    }
                }
            }
            Event::Info(i) => {
                self.board = i.hardware();
                if let Some((_, f)) = self.hooks.as_ref() {
                    f(self.target.box_id, &self.target.key(), &i);
                }
                self.info = Some(*i);
            }
            Event::Waterfall { header, codes } => {
                let adc = self.time.map_or(self.board.adc_hz, |t| t.adc_hz);
                let bin = adc / 2.0 / header.nbins.max(1) as f64;
                self.row = Some((bin, codes.iter().map(|&c| if c == 0 { f32::NAN } else { header.dbfs(c) }).collect()));
                // (only until the raw snapshots come, or if they stop)
                if self.last_snap.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                    self.draw_rows();
                }
            }
            Event::Snapshot { samples, .. } if samples.len() == dsp::snapshot::N => self.snapshot(&samples),
            _ => {}
        }
    }

    fn slice_msg(&mut self, m: SliceMsg, h: Option<&dyn Kbridge>) {
        let Some((&id, r)) = self.rxs.iter_mut().find(|(_, r)| r.slice == Some(m.slice)) else { return };
        match m.status {
            SliceStatus::Active => {
                let epoch = (m.rel % 256) as u8;
                r.centers.insert(epoch, m.freq_hz);
                r.gain = m.gain;
                r.bits = m.bits;
                if r.r != Some(m.r) || r.feed.is_none() {
                    // A new rate: a new feed (its blocks and filters are the rate's).
                    let fs = m.fs;
                    let mut f = IqFeed::new(fs, m.freq_hz, 2.0 * m.r as f64);
                    if let Some(t) = self.time {
                        f.set_true_rate(t.rate(m.r));
                        f.set_time(time_base(&t, m.r));
                    }
                    f.set_level_db(level_db(m.r, m.gain, self.cal_db));
                    f.set_receiver(id, r.spec.clone(), r.sink.clone());
                    r.feed = Some(f);
                    r.r = Some(m.r);
                    r.center = m.freq_hz;
                } else if let Some(f) = r.feed.as_mut() {
                    f.set_level_db(level_db(m.r, m.gain, self.cal_db));
                }
            }
            SliceStatus::Refused => {
                tracing::info!("KiwiSDR (Offload) {}: slice refused: {}", self.target.key(), m.msg);
                r.refused = Some(m.msg.clone());
                // (nothing changed on the box: a new slice is asked for again only when tuned or resumed; a refused
                // move leaves the old slice, which is still ours)
                if r.r.is_none() {
                    r.slice = None;
                }
            }
            SliceStatus::Other(_) => {}
            SliceStatus::Deleted | SliceStatus::Preempted => {
                if m.msg != "moved" && m.msg != "changed" {
                    r.slice = None;
                    r.r = None;
                    r.feed = None;
                    r.live = false;
                }
            }
        }
        let _ = h;
    }

    fn iq(&mut self, b: IqBlock) {
        let Some(slice) = b.slice else { return };
        let Some((_, r)) = self.rxs.iter_mut().find(|(_, r)| r.slice == Some(slice)) else { return };
        if r.r != Some(b.r) {
            return;
        }
        let Some(f) = r.feed.as_mut() else { return };
        if let Some(&c) = r.centers.get(&b.epoch)
            && c != r.center
        {
            r.center = c;
            f.set_center(c);
        }
        // (the gain step each configuration's marker carries: the level follows it)
        if b.gain != r.gain {
            r.gain = b.gain;
            f.set_level_db(level_db(b.r, b.gain, self.cal_db));
        }
        f.set_mute(!r.keep && r.ctl.keyed.load(Ordering::Relaxed));
        let tick = b.rtick.wrapping_add(2 * b.r as u64 * b.index);
        f.push(tick, &b.iq);
        r.live = true;
        let center = r.center;
        let fs = self.time.map_or(f.rate(), |t| t.rate(b.r));
        for v in r.views.values_mut() {
            v.samples(&b.iq, center, fs, level_db(b.r, r.gain, self.cal_db));
        }
    }

    /// A raw snapshot: its spectrum (dBm a bin, 0 Hz up) to every pane wider than its receiver's slice.
    fn snapshot(&mut self, samples: &[i16]) {
        self.last_snap = Some(Instant::now());
        let bits = self.info.as_ref().map_or(14, |i| i.adc_bits).clamp(8, 16);
        let snap = self
            .snap
            .get_or_insert_with(|| dsp::snapshot::SnapshotSpectrum::with_full_scale((1u32 << (bits - 1)) as f64));
        let mut p = vec![0.0f32; dsp::snapshot::BINS];
        snap.power(samples, &mut p);
        let to_dbm = ADC_FS_DBM + self.cal_db;
        let db: Vec<f32> = p.iter().map(|&x| dsp::db::power_db(x) + to_dbm).collect();
        let adc = self.time.map_or(self.board.adc_hz, |t| t.adc_hz);
        let bin = adc / dsp::snapshot::N as f64;
        for (&id, r) in self.rxs.iter_mut() {
            let (center, usable) = (r.center, r.asked.1);
            for (&vid, v) in r.views.iter_mut() {
                if v.wide(center, usable) && !self.kweb.fresh(id, vid) {
                    v.full(bin, &db);
                }
            }
        }
    }

    /// The box's web waterfall for the first pane zoomed away from its slice: joined (in the background: it waits on
    /// the box's first word), its view kept as the pane's, its rows drawn there; let go when no pane wants it.
    fn kweb_tick(&mut self) {
        let adc = self.time.map_or(self.board.adc_hz, |t| t.adc_hz);
        let max_span = kiwioffload::kweb::snapshot_max_span_hz(adc / 2.0);
        let want = self.rxs.iter().find_map(|(&id, r)| {
            r.views.iter().find_map(|(&vid, v)| {
                let s = v.spec.as_ref()?;
                (v.wide(r.center, r.asked.1) && s.span_hz <= max_span).then_some((
                    id,
                    vid,
                    s.center_hz,
                    s.span_hz,
                    s.width_px,
                ))
            })
        });
        let k = &mut self.kweb;
        let now = Instant::now();
        if let Some(rx) = k.connecting.as_ref() {
            match rx.try_recv() {
                Ok(Ok(c)) => {
                    tracing::info!("KiwiSDR (Offload) {}: its web waterfall joined", self.target.key());
                    k.conn = Some(c);
                    k.connecting = None;
                    k.sent = None;
                }
                Ok(Err(e)) => {
                    tracing::info!("KiwiSDR (Offload) {}: its web waterfall: {e}", self.target.key());
                    k.connecting = None;
                    k.retry_at = Some(now + KWEB_RETRY);
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    k.connecting = None;
                    k.retry_at = Some(now + KWEB_RETRY);
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {}
            }
        }
        match want {
            None => {
                let since = *k.unused_since.get_or_insert(now);
                k.pane = None;
                if k.conn.is_some() && now.duration_since(since) >= KWEB_LINGER {
                    tracing::info!("KiwiSDR (Offload) {}: its web waterfall let go", self.target.key());
                    k.conn = None;
                    k.sent = None;
                }
            }
            Some((id, vid, center, span, px)) => {
                k.unused_since = None;
                if k.pane != Some((id, vid)) {
                    k.pane = Some((id, vid));
                    k.last_row = None;
                }
                if k.conn.is_none()
                    && k.connecting.is_none()
                    && self.target.web_port != 0
                    && k.retry_at.is_none_or(|t| now >= t)
                {
                    let (tx, rx) = crossbeam_channel::bounded(1);
                    let (host, port) = (self.target.host.clone(), self.target.web_port);
                    std::thread::Builder::new()
                        .name("kweb-join".into())
                        .spawn(move || {
                            let _ = tx.send(kiwioffload::KwebWaterfall::connect(&host, port, Default::default()));
                        })
                        .ok();
                    k.connecting = Some(rx);
                }
                let want_view = (center, span, px.clamp(1, 8192));
                if let Some(c) = k.conn.as_ref()
                    && k.sent != Some(want_view)
                {
                    match c.set_view(center, span, want_view.2) {
                        Ok(v) => {
                            k.sent = Some(want_view);
                            k.view = Some(v);
                        }
                        Err(e) => tracing::debug!("kweb view: {e}"),
                    }
                }
            }
        }
        // Its rows, for the pane (those of a view since left are let pass).
        let Some(c) = k.conn.as_ref() else { return };
        let events = c.events();
        let mut closed = None;
        let mut rows = Vec::new();
        while let Ok(e) = events.try_recv() {
            match e {
                kiwioffload::KwebEvent::Row(r) => rows.push(r),
                kiwioffload::KwebEvent::Zoom(z) => k.detail_hz = z.detail_hz,
                kiwioffload::KwebEvent::Closed(e) => closed = Some(e),
                _ => {}
            }
        }
        if let Some(e) = closed {
            tracing::info!("KiwiSDR (Offload) {}: its web waterfall ended: {e}", self.target.key());
            k.conn = None;
            k.sent = None;
            k.retry_at = Some(now + KWEB_RETRY);
            return;
        }
        let Some((id, vid)) = k.pane else { return };
        let Some(view) = k.view else { return };
        let to_dbm = ADC_FS_DBM + self.cal_db;
        for row in rows {
            // (a row or two of the view before can follow a change: let pass)
            let tol = (view.f1 - view.f0) * 1e-3 + 1.0;
            if (row.f0 - view.f0).abs() > tol || (row.f1 - view.f1).abs() > tol {
                continue;
            }
            if let Some(z) = row.zoom.as_ref() {
                k.detail_hz = z.detail_hz;
            }
            let detail = k.detail_hz;
            let Some(v) = self.rxs.get_mut(&id).and_then(|r| r.views.get_mut(&vid)) else { continue };
            if v.span_row(row.f0, row.f1, &row.levels(), to_dbm, detail) {
                k.last_row = Some(now);
            }
        }
    }

    fn wants_rows(&self) -> bool {
        self.rxs.values().any(|r| r.views.values().any(|v| v.wide(r.center, r.asked.1)))
    }

    fn draw_rows(&mut self) {
        let Some((bin, row)) = self.row.as_ref() else { return };
        let to_dbm = ADC_FS_DBM + self.cal_db;
        for (&id, r) in self.rxs.iter_mut() {
            let (center, usable) = (r.center, r.asked.1);
            for (&vid, v) in r.views.iter_mut() {
                if v.wide(center, usable) && !self.kweb.fresh(id, vid) {
                    v.row(*bin, row, to_dbm);
                }
            }
        }
    }

    /// Each receiver's status, as its page sees it.
    fn publish(&mut self) {
        let n = self.rxs.len() as u32;
        let adc_nominal = self.board.adc_hz;
        let link: f64 = self
            .rxs
            .values()
            .filter_map(|r| r.r.map(|rr| kiwioffload::link_bps(adc_nominal, rr, r.bits.max(8) as u8)))
            .sum();
        let (time_source, gps_state, overload, link_max) = match self.info.as_ref() {
            Some(i) => (
                self.time.map_or_else(
                    || i.time_source.clone(),
                    |t| match t.src {
                        TimeSource::Gps => "gps".to_string(),
                        TimeSource::SystemClock => "system clock".to_string(),
                        _ => "none".to_string(),
                    },
                ),
                i.gps.as_ref().map(|g| g.state.clone()).unwrap_or_default(),
                i.hw.as_ref().is_some_and(|h| h.adc_overload_per_s > 0.0),
                i.total_max_bps.max(0.0) as u64,
            ),
            None => (String::new(), String::new(), false, 0),
        };
        for r in self.rxs.values() {
            let mut s = r.status.lock();
            let (phase, message, retry_ms) = if let Some(why) = r.refused.as_ref() {
                (Phase::Ended, why.clone(), 0)
            } else if let Some((p, m, _, ms)) = self.wait.as_ref() {
                (*p, m.clone(), *ms)
            } else if r.live {
                (Phase::Live, String::new(), 0)
            } else {
                (Phase::Connecting, String::new(), 0)
            };
            let new = KiwiStatus {
                phase,
                message,
                retry_ms: if phase == Phase::Retrying || phase == Phase::Busy { retry_ms } else { 0 },
                slice_center_hz: if r.r.is_some() { r.center } else { 0.0 },
                slice_rate: r.r.map_or(0.0, |rr| self.time.map_or(adc_nominal / (2.0 * rr as f64), |t| t.rate(rr))),
                slice_bits: r.bits,
                link_bps: link as u64,
                link_max_bps: link_max,
                time_source: time_source.clone(),
                gps_state: gps_state.clone(),
                overload,
                receivers: n,
                box_source: String::new(),
                box_codec: String::new(),
            };
            if *s != new {
                *s = new;
                drop(s);
                r.sink.info_changed.store(true, Ordering::Release);
                r.sink.notify.notify_one();
            }
        }
    }
}

impl BoxRx {
    fn center_or_asked(&self) -> f64 {
        if self.r.is_some() { self.center } else { self.asked.0 }
    }
}

fn waiting(p: Phase, msg: String, after: Duration) -> (Phase, String, Instant, i64) {
    (p, msg, Instant::now() + after, now_ms() + after.as_millis() as i64)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

// ---------------------------------------------------------------------------------------------------------------------
// Views: a receiver's box drawn in a pane

/// A pane drawing a receiver's box: inside the slice, from the slice's samples (a Hann FFT of 4096 bins, averaged to
/// the pane's line rate, a carrier reading its power in dBm); wider, the box's whole-band rows.
pub(crate) struct ViewDraw {
    pub(crate) spec: Option<ViewSpec>,
    /// What its lines say they're from (a KiwiSDR's, unless set).
    pub(crate) source: wire::pb::SpectrumSource,
    /// A pane wider than the samples show draws the part they do (else nothing: the box's rows draw it).
    pub(crate) partial: bool,
    sink: Arc<ViewSink>,
    buf: Vec<Complex32>,
    acc: crate::remote::FrameAvg,
    /// The last line drawn (None: none yet, the first goes at once).
    last: Option<Instant>,
    lines: u64,
    /// Blocks gathered since the last line.
    pending: bool,
    fft: Option<Plan>,
    /// Frames still to pass over before the next transformed (a wide stream's, spread out).
    skip: u32,
}

const VIEW_N: usize = 4096;
/// The most frames a view transforms a second: plenty to average for its lines (30 a second at most); a wider
/// stream's frames between are passed over, evenly (8 MS/s is ~1950 frames a second, nearly all averaged away).
const VIEW_FFTS_PER_S: f64 = 300.0;

/// An FFT planned for a size, and its window.
type Plan = (usize, Arc<dyn rustfft::Fft<f32>>, Vec<f32>);

impl ViewDraw {
    pub(crate) fn new(sink: Arc<ViewSink>) -> ViewDraw {
        ViewDraw {
            spec: None,
            source: wire::pb::SpectrumSource::Kiwi,
            partial: false,
            sink,
            buf: Vec::new(),
            acc: Default::default(),
            last: None,
            lines: 0,
            pending: false,
            fft: None,
            skip: 0,
        }
    }

    pub(crate) fn set(&mut self, spec: ViewSpec, sink: Arc<ViewSink>) {
        self.spec = Some(spec);
        self.sink = sink;
    }

    /// Wider than the slice can show: the box's rows instead.
    fn wide(&self, center: f64, usable: f64) -> bool {
        self.spec
            .as_ref()
            .is_some_and(|v| usable <= 0.0 || (v.center_hz - center).abs() + v.span_hz / 2.0 > usable / 2.0 + 1.0)
    }

    fn due(&mut self) -> bool {
        let rate = self.spec.as_ref().map_or(10, |v| v.line_rate.clamp(1, 30));
        let every = Duration::from_millis(1000 / rate as u64);
        if self.last.is_some_and(|t| t.elapsed() + Duration::from_millis(5) < every) {
            return false;
        }
        self.last = Some(Instant::now());
        true
    }

    pub(crate) fn samples(&mut self, iq: &[Complex32], center: f64, fs: f64, to_dbm: f32) {
        let Some(spec) = self.spec.clone() else { return };
        if !self.partial && (spec.center_hz - center).abs() + spec.span_hz / 2.0 > fs * 0.4 + 1.0 {
            self.buf.clear();
            return;
        }
        self.buf.extend_from_slice(iq);
        let stride = ((fs / VIEW_N as f64) / VIEW_FFTS_PER_S).ceil().max(1.0) as u32;
        let mut at = 0;
        while self.buf.len() - at >= VIEW_N {
            if self.skip > 0 {
                self.skip -= 1;
            } else {
                self.skip = stride - 1;
                let mut db = spectrum_db(&mut self.fft, &self.buf[at..at + VIEW_N]);
                db.iter_mut().for_each(|d| *d += to_dbm);
                self.acc.add(center, fs / VIEW_N as f64, &db, spec.peak);
                self.pending = true;
            }
            at += VIEW_N;
        }
        self.buf.drain(..at);
        if self.pending
            && self.due()
            && let Some((c, bin, db)) = self.acc.take()
        {
            self.pending = false;
            self.line(&spec, c, bin, &db, bin * 1.5);
        }
    }

    /// A full-band spectrum from a raw snapshot (dBm a bin from 0 Hz), averaged to the pane's line rate as the radio's
    /// are.
    fn full(&mut self, bin: f64, db: &[f32]) {
        let Some(spec) = self.spec.clone() else { return };
        let center = bin * (db.len() / 2) as f64;
        self.acc.add(center, bin, db, spec.peak);
        self.pending = true;
        if self.due()
            && let Some((c, bin, db)) = self.acc.take()
        {
            self.pending = false;
            // (Blackman-Harris: two bins' noise bandwidth, as the radio's snapshot lines say)
            self.line(&spec, c, bin, &db, bin * 2.0);
        }
    }

    fn row(&mut self, bin: f64, row: &[f32], to_dbm: f32) {
        let Some(spec) = self.spec.clone() else { return };
        if !self.due() {
            return;
        }
        // (the row's bins from 0 Hz: as a frame centred on the middle bin)
        let n = row.len();
        let center = bin * (n as f64 / 2.0);
        let db: Vec<f32> = row.iter().map(|d| if d.is_finite() { d + to_dbm } else { -160.0 }).collect();
        self.line(&spec, center, bin, &db, bin);
    }

    /// A row of the box's web waterfall: dBFS a pixel across [f0, f1] (NaN: no data there); whether it was drawn.
    fn span_row(&mut self, f0: f64, f1: f64, levels: &[f32], to_dbm: f32, detail_hz: f64) -> bool {
        let Some(spec) = self.spec.clone() else { return false };
        if levels.is_empty() || f1 <= f0 {
            return false;
        }
        if !self.due() {
            // (a row in time still counts: the pane is the web waterfall's)
            return true;
        }
        let bin = (f1 - f0) / levels.len() as f64;
        let center = f0 + bin * (levels.len() / 2) as f64;
        let db: Vec<f32> = levels.iter().map(|d| if d.is_finite() { d + to_dbm } else { -160.0 }).collect();
        let rbw = if detail_hz > 0.0 { detail_hz.max(bin) } else { bin };
        self.line(&spec, center, bin, &db, rbw);
        true
    }

    fn line(&mut self, spec: &ViewSpec, center: f64, bin: f64, db: &[f32], rbw: f64) {
        let (first, hzpp, px) = crate::remote::bins_to_pixels(spec, center, bin, db);
        self.lines += 1;
        let info = crate::ViewInfo {
            source: self.source as i32,
            window: None,
            first_px_hz: first,
            hz_per_px: hzpp,
            rbw_hz: rbw,
            line_rate: spec.line_rate.clamp(1, 30),
        };
        {
            let mut cur = self.sink.info.lock();
            if *cur != info {
                *cur = info;
                self.sink.info_changed.store(true, Ordering::Release);
            }
        }
        *self.sink.line.lock() = Some(Arc::new(wire::spectrum::Line {
            source: self.source as u8,
            first_px_hz: first,
            hz_per_px: hzpp,
            frames: 1,
            tick: self.lines,
            window: None,
            windows_stitched: 0,
            lna_db: 0,
            rx_filter: 0,
            flags: 0,
            db: px,
        }));
        self.sink.notify.notify_one();
    }
}

/// A block's spectrum, dB a bin, centred (bin n/2 is the centre): Hann-windowed and scaled so a carrier of complex
/// amplitude A on a bin reads 20 log10 |A| (its power, as the S-meter has it).
fn spectrum_db(fft: &mut Option<Plan>, block: &[Complex32]) -> Vec<f32> {
    let n = block.len();
    if fft.as_ref().is_none_or(|(m, _, _)| *m != n) {
        let plan = rustfft::FftPlanner::new().plan_fft_forward(n);
        let w: Vec<f32> =
            (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect();
        *fft = Some((n, plan, w));
    }
    let (_, plan, w) = fft.as_ref().unwrap();
    let sum: f32 = w.iter().sum();
    let mut x: Vec<Complex32> = block.iter().zip(w).map(|(z, w)| z * *w).collect();
    plan.process(&mut x);
    let k = 1.0 / (sum * sum);
    (0..n)
        .map(|i| {
            let z = x[(i + n / 2) % n];
            10.0 * (z.norm_sqr() * k).max(1e-20).log10()
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests;
