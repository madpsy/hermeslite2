//! One radio's runtime. M1: the receive stream, the full-band spectrum from snapshots, DDC windows for zoomed views,
//! and spectrum lines averaged to each view's line rate and binned to its width.
//!
//! Threads: `rx` owns the stream socket, decodes, computes spectra and emits lines (it never blocks on anything but
//! its socket); `ctl` owns the command socket, so a slow command reply never stalls the stream.

pub mod adaptive;
pub mod agc;
pub mod amp;
pub mod atu;
pub mod audiospec;
pub mod bands;
mod bank;
mod clock;
pub mod cw;
pub mod estop;
pub mod feed;
#[cfg(test)]
mod golden;
pub mod ioboard;
pub mod kiwi;
mod narrow;
pub mod oc;
pub mod ps;
pub mod radetx;
pub mod receivers;
pub mod remote;
pub mod sigscan;
pub mod skim;
pub mod so2r;
pub mod spectrogram;
pub mod sweep;
pub mod tx;
pub mod usbsdr;
mod views;
mod windows;

use crossbeam_channel::{Receiver, Sender, unbounded};
use hl2::io::{Batch, Control, Packet, Stream, StreamSender};
use hl2::proto;
use hl2::stream::{Decoder, Epoch, Event, Sink, Snapshot};
use num_complex::Complex32;
use parking_lot::Mutex;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

pub use adaptive::AdaptiveSpec;
pub use bands::FilterBoard;
pub use dsp::demod::{AgcSpeed, AgcTuning, Mode};
pub use dsp::eq::{EqBand, EqKind};
pub use dsp::tx::{TxMeters, TxMode, TxParams};
pub use feed::{IqFeed, TimeBase};
pub use nr::NrModel;
/// Which RADE a transmitter sends (the `rade` crate's).
pub use rade::Version as RadeVersion;
pub use receivers::div::{SLICE_PB, slice_for};
pub use receivers::{
    AudioFrame, AudioSink, BBlock, DivAction, DivLink, DivSpec, IQ_RATES, NbSpec, NrSpec, OthrRadar, OthrSpec,
    OthrStatus, ReceiverInfo, ReceiverSpec, spec_range,
};
pub use sigscan::{Report as ScanReport, ScanSink};
pub use skim::{BandSpec, ChanSpec, SkimBandInfo, SkimFrame, SkimSink, SkimSpec};
pub use tx::{ExtSpec, Jack, TestSignal, TxCmd, TxConfig, TxSpec, TxStatus};
pub use views::{ViewInfo, ViewSpec};
pub use wire::spectrum::Line;

/// What audio frames' ticks count a second: the HL2's ADC clock (76.8 MHz). Frames from elsewhere count at this
/// rate too (a whole number of ticks a sample at every output rate), placed in time by their `utc_ns`.
pub const TICK_HZ: u64 = hl2::proto::ADC_HZ as u64;

/// Where a view's lines and state go: newest wins (a line not yet taken is replaced by the next one).
pub struct ViewSink {
    pub line: Mutex<Option<Arc<Line>>>,
    pub info: Mutex<ViewInfo>,
    pub info_changed: AtomicBool,
    pub notify: Arc<Notify>,
}

impl ViewSink {
    pub fn new(notify: Arc<Notify>) -> Arc<ViewSink> {
        Arc::new(ViewSink {
            line: Mutex::new(None),
            info: Mutex::new(ViewInfo::default()),
            info_changed: AtomicBool::new(false),
            notify,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub streaming: bool,
    pub lna_db: f32,
    pub agc: bool,
    pub agc_state: Option<agc::State>,
    pub agc_ceiling: Option<i32>,
    pub agc_why: String,
    /// Clipped samples since the start (the client's clip light keys on its change).
    pub adc_clips_total: u64,
    pub adc_peak_dbfs: f32,
    pub adc_clips: u32,
    pub datagrams: u64,
    pub lost: u64,
    pub corrupt: u64,
    pub snapshots_per_s: f32,
    pub stream_mbps: f32,
    pub windows: Vec<windows::WindowInfo>,
    /// The ADC clock: "crystal", or the reference and its state ("76.8 MHz on CL1: locked"); CL2's output.
    pub clock: String,
    pub clock_out: String,
    /// The ADC clock against the host's, ppm (an external reference's check).
    pub clock_ppm: Option<f64>,
    /// Times the stream was restarted after the radio's data stopped.
    pub stream_restarts: u32,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub lna_db: i32,
    /// The LNA AGC (from `lna_db`) rather than a fixed gain.
    pub agc: bool,
    /// Snapshots per second from the radio (the views average them down to their own line rates).
    pub snapshot_rate: f32,
    pub ppm: f64,
    /// The S-meter's trim (dB) on top of receivers::LEVEL_DBM_REF.
    pub level_trim_db: f32,
    /// The clock reference: CL1's input and CL2's output.
    pub ref_in: hl2::clock::RefIn,
    pub ref_out: hl2::clock::RefOut,
    /// Where the clock chip's crystal settings are kept.
    pub clock_state: Option<std::path::PathBuf>,
    /// A linear amplifier with a link on a serial port (its band follows the transmit frequency), if one is set.
    pub amp: Option<amp::Config>,
    /// The spectrogram's hour kept (spectrogram.rs): its rows added while this engine runs.
    pub spectrogram: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            lna_db: 20,
            agc: true,
            snapshot_rate: 100.0,
            ppm: 0.0,
            level_trim_db: 0.0,
            ref_in: Default::default(),
            ref_out: Default::default(),
            clock_state: None,
            amp: None,
            spectrogram: true,
        }
    }
}

enum Cmd {
    SetView(u32, ViewSpec, Arc<ViewSink>),
    DeleteView(u32),
    SetReceiver(u32, ReceiverSpec, Arc<AudioSink>),
    DeleteReceiver(u32),
    /// AGC on or off; a manual gain (dB) when given.
    SetGain(bool, Option<i32>),
    /// The skimmer: the whole of what to skim; off.
    SetSkim(SkimSpec, Arc<SkimSink>, bool),
    /// The signal scan: a page's sink added (the scan on while there's one), or taken away.
    ScanAdd(Arc<ScanSink>),
    ScanRemove(Arc<ScanSink>),
    StopSkim(Arc<SkimSink>),
    StopSkimAny(Option<Arc<SkimSink>>),
    /// Frequency calibration (ppm) and the S-meter's trim (dB).
    Calibrate(f64, f32),
    Stop,
}

pub struct Engine {
    cmd: Sender<Cmd>,
    status: Arc<Mutex<Status>>,
    pub status_notify: Arc<Notify>,
    rx: Option<JoinHandle<()>>,
    ctl: Option<JoinHandle<()>>,
    txt: Option<JoinHandle<()>>,
    pub tx: tx::Tx,
    pub radio: proto::Reply,
    pub ip: Ipv4Addr,
    /// The amplifier's link (off unless a port is set).
    pub amp: amp::Amp,
    estop_id: u64,
    clock: Sender<(hl2::clock::RefIn, hl2::clock::RefOut)>,
    /// Views' and receivers' ids in use on this engine (binary frames carry ids as 16 bits: new ones skip these).
    ids: Mutex<std::collections::HashSet<u32>>,
    ticks: Arc<Mutex<clock::Ticks>>,
    /// The receivers muted (keyed, and the operator doesn't hear them while transmitting): UberSDR receivers too.
    rx_muted: Arc<std::sync::atomic::AtomicBool>,
    /// Another radio of the station transmitting near this one (this one a receiver beside it): its LNA's gain held
    /// meanwhile, as for its own (`set_nearby_tx`; whether a receiver here is heard then is its session's choice).
    nearby: Arc<std::sync::atomic::AtomicBool>,
    /// The radio's spectrogram (None: not kept, `Options::spectrogram` off).
    pub spectrogram: Option<Arc<spectrogram::Ring>>,
}

/// A register write for the command thread.
pub(crate) type Write = (u8, u32);

/// Not a register: the transmitter's "on" write (0x34, TX allowed, with the tune carrier or not), queued behind the
/// band's writes so it reaches the radio after them. Its data is the key epoch it was made in: an unkey or a cut since
/// (they go straight to the radio) makes it stale, and it is dropped; one that lands while it is on its way is
/// followed by the "off" again.
pub(crate) const KEY_ON: u8 = 0xff;
#[derive(Default)]
pub(crate) struct KeyGate {
    pub epoch: std::sync::atomic::AtomicU32,
    pub on: std::sync::atomic::AtomicU32,
    pub off: std::sync::atomic::AtomicU32,
    /// The epoch + 1 whose "on" the radio has acknowledged (0: none yet). A burst's datagrams wait for it: sent
    /// before TX is allowed, the radio drops them (and then every later one of the burst, as late).
    pub acked: std::sync::atomic::AtomicU32,
}

impl KeyGate {
    /// The radio has TX allowed for the current key.
    pub fn open(&self) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        self.acked.load(SeqCst) == self.epoch.load(SeqCst).wrapping_add(1)
    }
}

impl Engine {
    /// Probe the radio, configure it and start its stream. Writes no transmit register.
    pub fn start(ip: Ipv4Addr, opts: Options) -> std::io::Result<Engine> {
        let ctl = Control::new(ip)?;
        let radio = ctl
            .probe(Duration::from_millis(500))?
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("no HL2 answers at {ip}")))?;
        if radio.running {
            return Err(std::io::Error::other(format!("the HL2 at {ip} is streaming to another program")));
        }
        // All DDCs off, snapshots on, the LNA gain.
        for n in 0..10u32 {
            ctl.write(0x30, n << 28)?;
        }
        let period = (76.8e6 / 1024.0 / opts.snapshot_rate as f64).round().clamp(1.0, 65535.0) as u16;
        let snap = proto::snapshots(true, period);
        ctl.write(snap.0, snap.1)?;
        let lna = proto::lna(opts.lna_db);
        ctl.write(lna.0, lna.1)?;

        let status = Arc::new(Mutex::new(Status { lna_db: opts.lna_db as f32, ..Default::default() }));
        let ticks = Arc::new(Mutex::new(clock::Ticks::default()));
        let ticks_e = ticks.clone();
        let mut clk = clock::Supervisor::start(&ctl, ip.to_string(), &opts, ticks.clone(), status.clone());

        let io: ioboard::Shared = Default::default();
        let mut iob = ioboard::Poller::probe(&ctl, &io);
        let (wtx, wrx) = unbounded::<Write>();
        let (clk_tx, clk_rx) = unbounded::<(hl2::clock::RefIn, hl2::clock::RefOut)>();
        let io_ctl = io.clone();
        let gate: Arc<KeyGate> = Default::default();
        let gate_ctl = gate.clone();
        let ctl_thread = std::thread::Builder::new().name("hl2-ctl".into()).spawn(move || {
            loop {
                while let Ok((i, o)) = clk_rx.try_recv() {
                    clk.set(&ctl, i, o);
                }
                match wrx.recv_timeout(Duration::from_millis(250)) {
                    Ok((KEY_ON, ep)) => {
                        use std::sync::atomic::Ordering::SeqCst;
                        if gate_ctl.epoch.load(SeqCst) == ep {
                            match ctl.write(0x34, gate_ctl.on.load(SeqCst)) {
                                Ok(_) => gate_ctl.acked.store(ep.wrapping_add(1), SeqCst),
                                Err(e) => tracing::warn!("command 0x34 (TX on): {e}"),
                            }
                            if gate_ctl.epoch.load(SeqCst) != ep {
                                let _ = ctl.write(0x34, gate_ctl.off.load(SeqCst));
                            }
                        }
                    }
                    Ok((a, d)) => {
                        if let Err(e) = ctl.write(a, d) {
                            tracing::warn!("command 0x{a:02x}: {e}");
                        }
                    }
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
                clk.tick(&ctl);
                if let Some(p) = iob.as_mut() {
                    p.tick(&ctl, &io_ctl);
                }
            }
            clk.stop(&ctl);
        })?;

        let stream = Stream::new(ip)?;
        let sender = stream.sender()?;
        // TX allowed off before anything else (a previous program may have left it on).
        let _ = sender.command(0x34, proto::tx_control(false, true, false, false, 0).1);
        let (hls_tx, hls_rx) = unbounded();
        let keyed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mute = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let rx_freqs: tx::RxFreqs = Default::default();
        let amp_now: amp::Shared = Default::default();
        let (txh, txt) = tx::start(
            sender.try_clone()?,
            wtx.clone(),
            gate,
            hls_rx,
            keyed.clone(),
            mute.clone(),
            opts.ppm,
            rx_freqs.clone(),
            io,
            amp_now.clone(),
            ip.to_string(),
            radio.long_key(),
        )?;
        sender.run(true, false)?;
        let estop_id = estop::register(sender.try_clone()?);
        let amp = amp::Amp::new(txh.status.clone(), amp_now);
        amp.set(opts.amp.clone());
        let (ctx, crx) = unbounded();
        let status_notify = Arc::new(Notify::new());
        let st = status.clone();
        let sn = status_notify.clone();
        let nearby = Arc::new(std::sync::atomic::AtomicBool::new(false));
        spectrogram::sweep(utc_ms() / 1000);
        let spec_ring = opts.spectrogram.then(|| spectrogram::ring(radio.mac));
        let spec = spec_ring.clone();
        let rx = std::thread::Builder::new().name("hl2-rx".into()).spawn({
            let mute = mute.clone();
            let nearby = nearby.clone();
            // (every line this radio's stream logs names it: the AGC's, with several radios held, says whose)
            let span = tracing::info_span!("radio", ip = %ip);
            move || {
                let _in = span.entered();
                rx_loop(
                    stream, sender, crx, wtx, snap, st, sn, opts, hls_tx, keyed, mute, nearby, ticks, rx_freqs, spec,
                )
            }
        })?;
        Ok(Engine {
            cmd: ctx,
            status,
            status_notify,
            rx: Some(rx),
            ctl: Some(ctl_thread),
            txt: Some(txt),
            tx: txh,
            radio,
            ip,
            amp,
            estop_id,
            clock: clk_tx,
            ids: Default::default(),
            ticks: ticks_e,
            rx_muted: mute,
            nearby,
            spectrogram: spec_ring,
        })
    }

    /// Another radio of the station is transmitting (`keyed`) beside this one, used as a receiver: its LNA's gain is
    /// held as for its own transmissions (its receivers' audio muted or not by their sessions).
    pub fn set_nearby_tx(&self, keyed: bool) {
        self.nearby.store(keyed, std::sync::atomic::Ordering::Release);
    }

    /// The receivers muted now: transmitting (and for a moment after), unless the operator hears them through it.
    pub fn rx_muted(&self) -> bool {
        self.rx_muted.load(std::sync::atomic::Ordering::Acquire)
    }

    /// A tick's time, ns since the Unix epoch (the host's clock): what receive audio is stamped with. None while the
    /// radio's ticks can't be placed (no snapshots).
    pub fn utc_ns_of(&self, tick: u64) -> Option<i64> {
        utc_ns_at(self.ticks.lock().instant_of(tick)?)
    }

    /// The radio's tick at a moment by this computer's clock (fractional; None while the stream isn't placed).
    pub fn tick_at(&self, at: Instant) -> Option<f64> {
        self.ticks.lock().tick_at(at)
    }

    /// What places the radio's ticks in time lately, and the radio's clock as measured against this one.
    pub fn tick_info(&self) -> clock::TickInfo {
        self.ticks.lock().info()
    }

    /// A new id for a view or a receiver: 1–65535 (what binary frames carry), never one in use here.
    pub fn new_id(&self, counter: &std::sync::atomic::AtomicU32) -> u32 {
        let ids = self.ids.lock();
        loop {
            let id = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 0xffff + 1;
            if !ids.contains(&id) || ids.len() >= 0xfff0 {
                return id;
            }
        }
    }

    pub fn set_view(&self, id: u32, spec: ViewSpec, sink: Arc<ViewSink>) {
        self.ids.lock().insert(id);
        let _ = self.cmd.send(Cmd::SetView(id, spec, sink));
    }

    pub fn delete_view(&self, id: u32) {
        self.ids.lock().remove(&id);
        let _ = self.cmd.send(Cmd::DeleteView(id));
    }

    pub fn set_receiver(&self, id: u32, spec: ReceiverSpec, sink: Arc<AudioSink>) {
        self.ids.lock().insert(id);
        let _ = self.cmd.send(Cmd::SetReceiver(id, spec, sink));
    }

    /// The skimmer: everything it's to hear (checked: an error says what can't be), its frames and state to `sink`.
    /// One a radio: another's is replaced (its sink told) if `take`; else it's left, and this sink told.
    pub fn set_skim(&self, spec: SkimSpec, sink: Arc<SkimSink>, take: bool) -> Result<(), String> {
        spec.check()?;
        let _ = self.cmd.send(Cmd::SetSkim(spec, sink, take));
        Ok(())
    }

    /// The skimmer off, if it's still this sink's.
    pub fn stop_skim(&self, sink: Arc<SkimSink>) {
        let _ = self.cmd.send(Cmd::StopSkim(sink));
    }

    /// The radio's skimmer off, whichever page runs it (`by`: the page asking's own sink, if it has one; another's is
    /// told it was stopped).
    pub fn stop_skim_any(&self, by: Option<Arc<SkimSink>>) {
        let _ = self.cmd.send(Cmd::StopSkimAny(by));
    }

    /// The signal scan's reports to `sink` (about once a second while anything changes), until taken away.
    pub fn scan_add(&self, sink: Arc<ScanSink>) {
        let _ = self.cmd.send(Cmd::ScanAdd(sink));
    }

    pub fn scan_remove(&self, sink: Arc<ScanSink>) {
        let _ = self.cmd.send(Cmd::ScanRemove(sink));
    }

    /// The clock reference, while running (checked and fallen back from as at start).
    pub fn set_clock(&self, ref_in: hl2::clock::RefIn, ref_out: hl2::clock::RefOut) {
        let _ = self.clock.send((ref_in, ref_out));
    }

    /// Frequency calibration (ppm: the radio's clock fast by this much) and the S-meter's trim, while running.
    pub fn set_calibration(&self, ppm: f64, level_trim_db: f32) {
        let _ = self.cmd.send(Cmd::Calibrate(ppm, level_trim_db));
        let _ = self.tx.cmd.send(TxCmd::Ppm(ppm));
    }

    pub fn delete_receiver(&self, id: u32) {
        self.ids.lock().remove(&id);
        let _ = self.cmd.send(Cmd::DeleteReceiver(id));
    }

    pub fn set_gain(&self, agc: bool, db: Option<i32>) {
        let _ = self.cmd.send(Cmd::SetGain(agc, db));
    }

    pub fn status(&self) -> Status {
        self.status.lock().clone()
    }

    /// Stop the radio now (the threads are joined when the last handle goes). Views and gain commands sent after
    /// this are ignored.
    /// Stop everything now: the transmitter (TX cut first), then the stream; with both gone the command thread ends
    /// too (its queue's senders are theirs), whoever still holds this engine.
    pub fn shutdown(&self) {
        self.amp.release();
        let _ = self.tx.cmd.send(TxCmd::Stop);
        let _ = self.cmd.send(Cmd::Stop);
    }

    /// The stream thread has ended (shut down, or the socket failed).
    pub fn is_stopped(&self) -> bool {
        self.rx.as_ref().is_none_or(|t| t.is_finished())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.amp.release();
        let _ = self.tx.cmd.send(TxCmd::Stop);
        if let Some(t) = self.txt.take() {
            let _ = t.join();
        }
        let _ = self.cmd.send(Cmd::Stop);
        if let Some(t) = self.rx.take() {
            let _ = t.join();
        }
        if let Some(t) = self.ctl.take() {
            let _ = t.join();
        }
        estop::unregister(self.estop_id);
    }
}

/// The decoder's sink: spectra into the views.
struct Dsp {
    snap: dsp::snapshot::SnapshotSpectrum,
    snap_power: Vec<f32>,
    bank: bank::Bank,
    last_snapshot_tick: u64,
    snapshots: u32,
    peak: u16,
    clips: u32,
    clips_total: u64,
    last_clip_total: Option<u16>,
    last_window: Option<u32>,
    block: agc::Block,
    recycle: Option<Box<[i16; hl2::stream::SNAP_SAMPLES]>>,
    ticks: Arc<Mutex<clock::Ticks>>,
    /// When the last DDC samples came (the snapshots alone don't show the DDCs are running).
    last_iq: Instant,
    /// When the datagram being decoded arrived (the kernel's time of it, on this clock): what places the radio's
    /// ticks in time.
    arrived: Instant,
    /// The spectrogram's seconds (None: not kept), and what to flag on its next snapshot (keyed, clipped).
    spec: Option<spectrogram::Accum>,
    spec_flags: u8,
}

/// A time by the system clock (a datagram's arrival) as an instant on the monotonic clock the ticks are placed on:
/// `now` by both.
fn on_this_clock((now, sys): (Instant, std::time::SystemTime), at: std::time::SystemTime) -> Instant {
    match sys.duration_since(at) {
        Ok(ago) => now.checked_sub(ago).unwrap_or(now),
        // (stamped "after now": the clocks a hair apart; now is as close as can be had)
        Err(_) => now,
    }
}

/// A moment on the monotonic clock, ns since the Unix epoch by the system clock.
fn utc_ns_at(at: Instant) -> Option<i64> {
    let now = Instant::now();
    let sys = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as i64;
    Some(if at <= now {
        sys - now.duration_since(at).as_nanos() as i64
    } else {
        sys + at.duration_since(now).as_nanos() as i64
    })
}

/// Now, ms since the Unix epoch.
pub(crate) fn utc_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Sink for Dsp {
    fn iq(&mut self, epoch: &Epoch, first: u64, data: &[Complex32]) {
        self.last_iq = Instant::now();
        // (dated at the antenna: the DDC's filters' delay taken off the marker's tick)
        let epoch = Epoch { tick: epoch.tick.saturating_sub(epoch.cfg.delay_ticks()), ..*epoch };
        self.bank.iq(&epoch, first, data);
    }
    fn snapshot(&mut self, s: Snapshot) {
        self.snap.power(&s.samples[..], &mut self.snap_power);
        self.bank.snapshot(&self.snap_power, s.tick);
        self.last_snapshot_tick = s.tick;
        // (complete once its last chunk is in, which can't have left before SNAP_LAST ticks after its first sample)
        self.ticks.lock().add_from(self.arrived, s.tick + clock::SNAP_LAST, clock::Source::Snapshot);
        self.snapshots += 1;
        if let Some(a) = &mut self.spec {
            // (placed by its middle sample; not until the ticks can be)
            let at = self.ticks.lock().instant_of(s.tick + spectrogram::SNAP_MID_TICKS);
            if let Some(utc) = at.and_then(utc_ns_at) {
                let (lna_db, trim) = self.bank.view_gain();
                let to_dbm = trim + receivers::ADC_FS_DBM - lna_db as f32;
                a.add(&self.snap_power, utc, to_dbm, lna_db, self.spec_flags);
                self.spec_flags &= spectrogram::FLAG_KEYED;
            }
        }
        self.recycle = Some(s.samples);
    }
    fn adc_status(&mut self, window: u32, peak: u16, clips_total: u16) {
        // One call per datagram, so the same window repeats: windows are counted from the window number, clipped
        // samples from the radio's running count (so none are missed).
        if let Some(w0) = self.last_window
            && window != w0
        {
            self.block.windows += window.wrapping_sub(w0).min(1000);
            // (the radio latched window w at tick w * 2^16 exactly: this datagram left after it)
            self.ticks.lock().add_from(self.arrived, u64::from(window) << 16, clock::Source::Window);
        }
        self.last_window = Some(window);
        self.peak = self.peak.max(peak);
        self.block.peak = self.block.peak.max(peak);
        if let Some(l) = self.last_clip_total {
            let d = clips_total.wrapping_sub(l) as u32;
            if d > 0 {
                self.clips += d;
                self.clips_total += d as u64;
                self.block.clip_samples += d;
                self.block.clip_windows += 1;
                self.spec_flags |= spectrogram::FLAG_CLIPPED;
            }
        }
        self.last_clip_total = Some(clips_total);
    }
    fn event(&mut self, ev: Event) {
        match ev {
            Event::Marker { ddc } => self.bank.marker(ddc),
            Event::Desync { ddc } => self.bank.desync(ddc),
            Event::GroupsMissing { ddc, first, samples, .. } => self.bank.missing(ddc, first, samples),
            _ => {}
        }
    }
}

/// Datagrams are read this often: some 15 at a time from a radio with three DDCs in use, each time one system call and
/// one wake-up. (The socket holds many times that.)
const GATHER: Duration = Duration::from_millis(2);

/// The radio's thread: reads its datagrams, unpacks them and keeps the state; the windows' work is done by `bank`'s.
#[allow(clippy::too_many_arguments)]
fn rx_loop(
    mut stream: Stream,
    sender: StreamSender,
    cmds: Receiver<Cmd>,
    writes: Sender<Write>,
    keepalive: Write,
    status: Arc<Mutex<Status>>,
    status_notify: Arc<Notify>,
    opts: Options,
    hls: Sender<hl2::hls1::Hls1>,
    keyed: Arc<std::sync::atomic::AtomicBool>,
    mute: Arc<std::sync::atomic::AtomicBool>,
    nearby: Arc<std::sync::atomic::AtomicBool>,
    ticks: Arc<Mutex<clock::Ticks>>,
    rx_freqs: tx::RxFreqs,
    spec: Option<Arc<spectrogram::Ring>>,
) {
    dsp::flush_denormals();
    let mut dec = Decoder::new();
    let mut d = Dsp {
        snap: dsp::snapshot::SnapshotSpectrum::new(),
        snap_power: vec![0.0; dsp::snapshot::BINS],
        bank: bank::Bank::threaded(bank::State {
            views: views::Views::default(),
            rxs: receivers::Receivers::default(),
            windows: windows::Windows::new(writes.clone(), opts.ppm),
            skim: skim::Skimmer::default(),
            scan: sigscan::Scanner::threaded(windows::view_parseval()),
        }),
        last_snapshot_tick: 0,
        snapshots: 0,
        peak: 0,
        clips: 0,
        clips_total: 0,
        last_clip_total: None,
        last_window: None,
        block: agc::Block::default(),
        recycle: None,
        ticks: ticks.clone(),
        last_iq: Instant::now(),
        arrived: Instant::now(),
        spec: spec.and_then(|r| {
            spectrogram::Accum::new(r).map_err(|e| tracing::warn!("spectrogram: no worker thread ({e}): not kept")).ok()
        }),
        spec_flags: 0,
    };
    let s = d.bank.home();
    s.rxs.level_db = receivers::LEVEL_DBM_REF + opts.level_trim_db;
    s.views.level_trim_db = opts.level_trim_db;
    let t0 = Instant::now();
    let mut agc = agc::Agc::new(opts.agc, opts.lna_db);
    let mut next_block = Instant::now() + Duration::from_millis(100);
    let mut next_keepalive = Instant::now();
    // Stream recovery (as the radiod driver): no data for 3 s, the stream is set up and started again; retries back
    // off from 5 s to a minute. The DDCs too: their samples gone for 3 s while the snapshots go on (as after the
    // clock reference is switched under them), the same; not while transmitting, nor in the 3 s after a window is
    // first placed.
    let (mut seen_dg, mut seen_at, mut restart_at, mut restart_wait) = (0u64, Instant::now(), Instant::now(), 1u32);
    let mut placed = false;
    let mut next_status = Instant::now() + Duration::from_secs(1);
    let mut bytes = 0u64;
    let stopping = AtomicBool::new(false);
    let (mut batch, mut read_at) = (Batch::default(), Instant::now());
    while !stopping.load(Ordering::Relaxed) {
        let now = Instant::now();
        while let Ok(c) = cmds.try_recv() {
            let s = d.bank.home();
            match c {
                Cmd::SetView(id, spec, sink) => {
                    s.views.set(id, spec, sink);
                    s.place(utc_ms());
                }
                Cmd::DeleteView(id) => {
                    s.views.remove(id);
                    s.place(utc_ms());
                }
                Cmd::SetReceiver(id, spec, sink) => {
                    s.rxs.set(id, spec, sink);
                    s.place(utc_ms());
                    *rx_freqs.lock() = s.freqs();
                }
                Cmd::DeleteReceiver(id) => {
                    s.rxs.remove(id);
                    s.place(utc_ms());
                    *rx_freqs.lock() = s.freqs();
                }
                Cmd::SetSkim(spec, sink, take) => {
                    s.skim.set(spec, sink, take);
                    s.place(utc_ms());
                    *rx_freqs.lock() = s.freqs();
                }
                Cmd::ScanAdd(sink) => s.scan.add(sink),
                Cmd::ScanRemove(sink) => s.scan.remove(&sink),
                Cmd::StopSkim(sink) => {
                    s.skim.stop(&sink);
                    s.place(utc_ms());
                    *rx_freqs.lock() = s.freqs();
                }
                Cmd::StopSkimAny(by) => {
                    s.skim.stop_any(by.as_ref());
                    s.place(utc_ms());
                    *rx_freqs.lock() = s.freqs();
                }
                Cmd::SetGain(on, db) => {
                    agc.on = on;
                    if let Some(db) = db {
                        let db = db.clamp(-12, 48);
                        let w = proto::lna(db);
                        let _ = writes.send(w);
                        agc.applied(db, t0.elapsed().as_secs_f64());
                        s.views.set_gain(db as i8);
                    }
                    agc.state = if on { agc::State::Holding } else { agc::State::Manual };
                    let mut st = status.lock();
                    st.lna_db = agc.gain as f32;
                    st.agc = agc.on;
                    st.agc_state = Some(agc.state);
                    st.agc_ceiling = None;
                }
                Cmd::Calibrate(ppm, trim) => {
                    s.rxs.level_db = receivers::LEVEL_DBM_REF + trim;
                    s.views.level_trim_db = trim;
                    s.windows.set_ppm(ppm);
                }
                Cmd::Stop => stopping.store(true, Ordering::Relaxed),
            }
        }
        let was_placed = std::mem::replace(&mut placed, d.bank.any_placed());
        if (placed && !was_placed) || keyed.load(Ordering::Acquire) {
            d.last_iq = now;
        }
        let ddc_quiet = placed && now.duration_since(d.last_iq) > Duration::from_secs(3);
        if dec.stats.datagrams != seen_dg && !ddc_quiet {
            seen_dg = dec.stats.datagrams;
            seen_at = now;
            restart_wait = 1;
        } else if (ddc_quiet || now.duration_since(seen_at) > Duration::from_secs(3)) && now >= restart_at {
            if ddc_quiet && dec.stats.datagrams != seen_dg {
                seen_dg = dec.stats.datagrams;
                seen_at = now;
                tracing::warn!(
                    "no DDC data from the radio for {:.0} s (its snapshots still come): restarting its stream ({:?})",
                    now.duration_since(d.last_iq).as_secs_f32(),
                    dec.stats
                );
            } else {
                tracing::warn!(
                    "no data from the radio for {:.0} s: restarting its stream ({:?}, clips {})",
                    now.duration_since(seen_at).as_secs_f32(),
                    dec.stats,
                    d.clips_total
                );
            }
            let _ = sender.run(false, false);
            std::thread::sleep(Duration::from_millis(50));
            for n in 0..10u32 {
                let _ = writes.send((0x30, n << 28));
            }
            let _ = writes.send(keepalive);
            let _ = writes.send(proto::lna(agc.gain));
            d.bank.home().windows.retune_all();
            let _ = sender.run(true, false);
            status.lock().stream_restarts += 1;
            d.last_iq = now;
            restart_at = now + Duration::from_secs(5 * restart_wait as u64);
            restart_wait = (restart_wait * 2).min(12);
        }
        // One window gone quiet among others that aren't (the stream restart above sees only all of them).
        d.bank.watch(now, keyed.load(Ordering::Acquire) || now.duration_since(seen_at) > Duration::from_millis(500));
        if now >= next_keepalive {
            // Keepalive from the stream socket (the transmit watchdog counts host packets).
            let _ = sender.command(keepalive.0, keepalive.1);
            // (late while keyed, past half the gateware's watchdog: said, as the radio may have unkeyed for it)
            let late = now.duration_since(next_keepalive);
            if late > Duration::from_millis(150) && keyed.load(Ordering::Acquire) {
                tracing::warn!("keepalive {} ms late while keyed (the radio's watchdog is 500 ms)", late.as_millis());
            }
            next_keepalive = now + Duration::from_millis(100);
        }
        if now >= next_block {
            next_block += Duration::from_millis(100);
            if next_block < now {
                next_block = now + Duration::from_millis(100);
            }
            let b = std::mem::take(&mut d.block);
            let t = t0.elapsed().as_secs_f64();
            // The ADC status from the stream's first second carries a start-up transient: not the band.
            // Frozen while transmitting (the ADC sees our own signal) and for a moment after.
            let near = nearby.load(Ordering::Acquire);
            let g = if t < 1.0 || keyed.load(Ordering::Acquire) || near { agc.gain } else { agc.step(&b, t) };
            if g != agc.gain {
                let _ = writes.send(proto::lna(g));
                agc.applied(g, t);
            }
            let s = d.bank.home();
            s.views.set_gain(agc.gain as i8);
            s.rxs.lna_db = agc.gain as f32;
            s.rxs.mute = mute.load(Ordering::Acquire);
            s.windows.skim_tick(&mut s.skim, utc_ms());
            s.scan.tick(utc_ms());
            // (keyed: its own signal in the ADC, whichever radio of the station sends it)
            let tx_on = keyed.load(Ordering::Acquire) || near;
            d.spec_flags = (d.spec_flags & !spectrogram::FLAG_KEYED) | if tx_on { spectrogram::FLAG_KEYED } else { 0 };
            if let Some(a) = &mut d.spec {
                a.tick(utc_ms() * 1_000_000);
            }
        }
        d.bank.emit_due(now, d.last_snapshot_tick);
        if now >= next_status {
            let mut s = status.lock();
            s.streaming = dec.stats.datagrams > 0;
            s.adc_peak_dbfs = 20.0 * (d.peak.max(1) as f32 / 2047.0).log10();
            s.adc_clips = d.clips;
            s.adc_clips_total = d.clips_total;
            s.lna_db = agc.gain as f32;
            s.agc = agc.on;
            s.agc_state = Some(agc.state);
            s.agc_ceiling = (agc.on && agc.state == agc::State::Ceiling).then_some(agc.ceiling);
            s.agc_why = agc.why.clone();
            s.datagrams = dec.stats.datagrams;
            s.lost = dec.stats.lost;
            s.corrupt = dec.stats.corrupt;
            s.snapshots_per_s = d.snapshots as f32;
            tracing::trace!(
                "rx: {} snapshots/s, ADC peak {:.1} dBFS, {} clips/s, {:.0} Mb/s, {:?}",
                d.snapshots,
                s.adc_peak_dbfs,
                d.clips,
                bytes as f32 * 8.0 / 1e6,
                dec.stats
            );
            s.stream_mbps = bytes as f32 * 8.0 / 1e6;
            s.windows = d.bank.info();
            drop(s);
            status_notify.notify_waiters();
            d.peak = 0;
            d.clips = 0;
            d.snapshots = 0;
            bytes = 0;
            next_status = now + Duration::from_secs(1);
            // (the spectrograms of radios nobody holds, an hour on, let go of: about once a minute)
            if (utc_ms() / 1000) % 60 == 0 {
                spectrogram::sweep(utc_ms() / 1000);
            }
        }
        // (what comes in a moment read together; while keyed at once: the transmitter goes by the radio's status)
        if cfg!(target_os = "linux") && !keyed.load(Ordering::Acquire) {
            let left = GATHER.saturating_sub(read_at.elapsed());
            if !left.is_zero() {
                std::thread::sleep(left);
            }
        }
        if let Err(e) = stream.recv_batch(Duration::from_millis(5), &mut batch) {
            tracing::error!("stream socket: {e}");
            std::thread::sleep(Duration::from_millis(100));
        }
        read_at = Instant::now();
        let clocks = (read_at, std::time::SystemTime::now());
        for (p, at) in batch.iter() {
            match p {
                Packet::Status(p) => {
                    if let Some(h) = hl2::hls1::Hls1::parse(p) {
                        // (its tick was read as the datagram was made, then it went at once)
                        if h.tick_now != 0 {
                            ticks.lock().add_from(on_this_clock(clocks, at), h.tick_now, clock::Source::Status);
                        }
                        let _ = hls.send(h);
                    }
                }
                Packet::Stream(p) => {
                    bytes += p.len() as u64 + 28;
                    d.arrived = on_this_clock(clocks, at);
                    dec.datagram(p, &mut d);
                    if let Some(b) = d.recycle.take() {
                        dec.recycle(b);
                    }
                }
                _ => {}
            }
        }
    }
    let _ = sender.run(false, false);
    for n in 0..10u32 {
        let _ = writes.send((0x30, n << 28));
    }
    let _ = writes.send((0x38, 0));
    drop(writes);
}

/// The receive path's cost, measured: run by hand (`cargo test --release -p engine bench -- --ignored --nocapture`;
/// `BENCH_SECS` for longer, to profile it; `BENCH_WORKERS`: on that many threads, the figures then the radio's thread's).
#[cfg(test)]
mod bench {
    use super::*;
    use dsp::demod::AgcSpeed;
    use hl2::proto::DdcCfg;

    fn rx(freq_hz: f64, mode: Mode) -> ReceiverSpec {
        let (low_hz, high_hz) = mode.default_passband();
        ReceiverSpec {
            freq_hz,
            mode,
            low_hz,
            high_hz,
            cw_pitch_hz: 600.0,
            agc: AgcSpeed::Medium,
            agc_tuning: Default::default(),
            eq_on: false,
            eq_graphic: false,
            eq: vec![],
            gain_db: 0.0,
            rate: 48_000,
            nr: None,
            raw: false,
            squelch: None,
            squelch_hang_s: 0.5,
            nb: None,
            notches: vec![],
            anf: false,
            apf: None,
            sam_sideband: 0,
            binaural: false,
            ctcss_hz: 0.0,
            cw_decode: false,
            adaptive: None,
            diversity: None,
            othr: None,
        }
    }

    /// As the radio's thread runs it, with a full-band view (snapshots, 100/s), a 192 kHz view and a 24 kHz one (the
    /// finer spectrum), and six receivers on two DDC windows; the audio taken away as a session would.
    #[test]
    #[ignore]
    fn rx_path() {
        dsp::flush_denormals();
        let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse().ok());
        let secs = env("BENCH_SECS").unwrap_or(10);
        let workers = env("BENCH_WORKERS").unwrap_or(0);
        let (wtx, _wrx) = unbounded::<Write>();
        let mut d = Dsp {
            snap: dsp::snapshot::SnapshotSpectrum::new(),
            snap_power: vec![0.0; dsp::snapshot::BINS],
            bank: bank::Bank::with_workers(
                bank::State {
                    views: views::Views::default(),
                    rxs: receivers::Receivers::default(),
                    windows: windows::Windows::new(wtx, 0.0),
                    skim: skim::Skimmer::default(),
                    scan: sigscan::Scanner::new(windows::view_parseval()),
                },
                workers,
            ),
            last_snapshot_tick: 0,
            snapshots: 0,
            peak: 0,
            clips: 0,
            clips_total: 0,
            last_clip_total: None,
            last_window: None,
            block: agc::Block::default(),
            recycle: None,
            ticks: Default::default(),
            last_iq: Instant::now(),
            arrived: Instant::now(),
            // (its share of the receive thread measured too)
            spec: Some(spectrogram::Accum::new(Arc::new(spectrogram::Ring::new())).unwrap()),
            spec_flags: 0,
        };
        d.bank.home().rxs.level_db = receivers::LEVEL_DBM_REF;
        let notify = Arc::new(Notify::new());
        let view = |c: f64, span: f64| ViewSpec {
            center_hz: c,
            span_hz: span,
            width_px: 1600,
            line_rate: 25,
            peak: false,
            allow_ddc: true,
        };
        let vsinks: Vec<_> = (0..3).map(|_| ViewSink::new(notify.clone())).collect();
        let b = d.bank.home();
        b.views.set(1, view(27.5e6, 55e6), vsinks[0].clone());
        b.views.set(2, view(14.2e6, 192e3), vsinks[1].clone());
        b.views.set(3, view(7.1e6, 24e3), vsinks[2].clone());
        b.place(utc_ms());
        let specs = [
            rx(14.2e6, Mode::Usb),
            rx(14.074e6, Mode::Usb),
            rx(14.06e6, Mode::Cwu),
            rx(7.1e6, Mode::Lsb),
            rx(7.2e6, Mode::Am),
            rx(7.15e6, Mode::Fm),
        ];
        let sinks: Vec<_> = specs.iter().map(|_| AudioSink::new(notify.clone())).collect();
        for (i, (s, k)) in specs.iter().zip(&sinks).enumerate() {
            d.bank.home().rxs.set(10 + i as u32, s.clone(), k.clone());
            d.bank.home().place(utc_ms());
        }
        let active: Vec<u8> = d.bank.info().iter().filter(|w| w.tuning).map(|w| w.index).collect();
        for &w in &active {
            d.bank.marker(w);
        }
        assert_eq!(active.len(), 2, "{:?}", d.bank.info());
        // A second of noise with carriers, for every window (the same samples each second).
        let mut seed = 1u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 - 0.5
        };
        let data: Vec<Complex32> = (0..768_000)
            .map(|n| {
                let t = n as f32 / 768e3;
                let tone = |hz: f32, a: f32| Complex32::from_polar(a, std::f32::consts::TAU * hz * t);
                Complex32::new(rnd(), rnd()) * 1e-3
                    + tone(1_000.0, 1e-2)
                    + tone(-126_000.0, 3e-3)
                    + tone(50_000.0, 1e-3)
            })
            .collect();
        let snap: Vec<i16> =
            (0..hl2::stream::SNAP_SAMPLES).map(|n| (rnd() * 40.0 + 300.0 * (n as f32 * 0.37).sin()) as i16).collect();
        let epochs: Vec<Epoch> = active
            .iter()
            .map(|&w| Epoch { ddc: w, epoch: 1, cfg: DdcCfg { r2: 1, bits: 16, enable: true }, tick: 0 })
            .collect();
        const CHUNK: usize = 630; // (about a datagram's worth)
        let t0 = Instant::now();
        let (mut t_snap, mut t_iq, mut t_emit) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
        let mut first = 0u64;
        let mut frames = 0usize;
        for s in 0..secs {
            // 10 ms at a time: each window's samples, a snapshot, the views' lines due, the audio taken.
            for k in 0..100 {
                let a = Instant::now();
                for e in &epochs {
                    for (j, c) in data[k * 7680..(k + 1) * 7680].chunks(CHUNK).enumerate() {
                        d.iq(e, first + (j * CHUNK) as u64, c);
                    }
                }
                first += 7680;
                let b = Instant::now();
                let mut samples = Box::new([0i16; hl2::stream::SNAP_SAMPLES]);
                samples.copy_from_slice(&snap);
                d.snapshot(Snapshot { tick: (s * 100 + k) as u64 * 768_000, samples });
                let c = Instant::now();
                d.bank.emit_due(t0 + Duration::from_millis((s * 1000 + k * 10) as u64), 0);
                for v in &vsinks {
                    v.line.lock().take();
                }
                for k in &sinks {
                    frames += k.frames.lock().drain(..).count();
                }
                let e = Instant::now();
                t_iq += b - a;
                t_snap += c - b;
                t_emit += e - c;
            }
        }
        d.bank.home();
        frames += sinks.iter().map(|k| k.frames.lock().drain(..).count()).sum::<usize>();
        let all = t0.elapsed().as_secs_f64();
        let pct = |t: Duration| 100.0 * t.as_secs_f64() / secs as f64;
        println!(
            "rx path: {:.1} % of a core ({secs} s of data in {all:.2} s): DDC windows and receivers {:.1} %, snapshots {:.1} %, view lines {:.1} %; {frames} audio frames",
            100.0 * all / secs as f64,
            pct(t_iq),
            pct(t_snap),
            pct(t_emit)
        );
        assert_eq!(frames, specs.len() * 50 * secs, "every receiver's audio, every 20 ms");
    }
}

/// Receive audio's stamps against the samples: a burst at a known ADC tick, through a DDC window and a receiver,
/// comes out stamped at that tick. The I/Q here stands for the DDC's output, so the burst was at the antenna the
/// DDC's delay before it.
#[cfg(test)]
mod timing {
    use super::*;
    use dsp::demod::{AgcSpeed, Mode};
    use hl2::proto::DdcCfg;

    fn dsp() -> Dsp {
        let (wtx, _wrx) = unbounded::<Write>();
        // (the sender is dropped: the windows' register writes go nowhere, as in a test they should)
        Dsp {
            snap: dsp::snapshot::SnapshotSpectrum::new(),
            snap_power: vec![0.0; dsp::snapshot::BINS],
            bank: bank::Bank::with_workers(
                bank::State {
                    views: views::Views::default(),
                    rxs: receivers::Receivers::default(),
                    windows: windows::Windows::new(wtx, 0.0),
                    skim: skim::Skimmer::default(),
                    scan: sigscan::Scanner::new(windows::view_parseval()),
                },
                0,
            ),
            last_snapshot_tick: 0,
            snapshots: 0,
            peak: 0,
            clips: 0,
            clips_total: 0,
            last_clip_total: None,
            last_window: None,
            block: agc::Block::default(),
            recycle: None,
            ticks: Default::default(),
            last_iq: Instant::now(),
            arrived: Instant::now(),
            spec: None,
            spec_flags: 0,
        }
    }

    /// Where a burst centred on `at_tick` comes out of a receiver, by the stamps: the energy's centroid, in ticks.
    fn heard_at(mode: Mode, rate: u32, at_tick: u64, marker_tick: u64) -> f64 {
        dsp::flush_denormals();
        let mut d = dsp();
        d.bank.home().rxs.level_db = receivers::LEVEL_DBM_REF;
        let notify = Arc::new(Notify::new());
        let freq = 14.074e6;
        let (low_hz, high_hz) = mode.default_passband();
        let spec = ReceiverSpec {
            freq_hz: freq,
            mode,
            low_hz,
            high_hz,
            cw_pitch_hz: 600.0,
            agc: AgcSpeed::Off,
            agc_tuning: Default::default(),
            eq_on: false,
            eq_graphic: false,
            eq: vec![],
            gain_db: 0.0,
            rate,
            nr: None,
            raw: false,
            squelch: None,
            squelch_hang_s: 0.5,
            nb: None,
            notches: vec![],
            anf: false,
            apf: None,
            sam_sideband: 0,
            binaural: false,
            ctcss_hz: 0.0,
            cw_decode: false,
            adaptive: None,
            diversity: None,
            othr: None,
        };
        let sink = AudioSink::new(notify);
        d.bank.home().rxs.set(1, spec, sink.clone());
        d.bank.home().place(utc_ms());
        let w = d.bank.info().into_iter().find(|w| w.receivers.contains(&1)).expect("a window for the receiver");
        d.bank.marker(w.index);
        let e = Epoch { ddc: w.index, epoch: 1, cfg: DdcCfg { r2: 1, bits: 16, enable: true }, tick: marker_tick };
        // the burst: at the passband's middle (CW: the receiver's frequency, heard at the pitch), a Gaussian 2 ms wide
        let off = if matches!(mode, Mode::Cwu | Mode::Cwl) { 0.0 } else { (low_hz + high_hz) / 2.0 };
        let f = freq + off - w.center_hz;
        let (fs, centre, sigma) = (windows::DDC_RATE, at_tick as f64 / 100.0, 1536.0);
        let n = 2 * 768_000usize;
        let data: Vec<Complex32> = (0..n)
            .map(|k| {
                let a = (-0.5 * ((k as f64 - centre) / sigma).powi(2)).exp() * 1e-2;
                Complex32::from_polar(a as f32, (std::f64::consts::TAU * f * k as f64 / fs) as f32)
            })
            .collect();
        for (j, c) in data.chunks(630).enumerate() {
            d.iq(&e, (j * 630) as u64, c);
        }
        // the frames: each sample at its stamp's tick, its energy weighed
        let (mut sum, mut wsum) = (0.0f64, 0.0f64);
        for fr in sink.frames.lock().drain(..) {
            let per = TICK_HZ as f64 / fr.rate as f64;
            let ch = fr.channels as usize;
            for (j, s) in fr.samples.chunks(ch).enumerate() {
                let e2: f64 = s.iter().map(|&v| v as f64 * v as f64).sum();
                let t = fr.tick as f64 + j as f64 * per;
                sum += t * e2;
                wsum += e2;
            }
        }
        assert!(wsum > 0.0, "{mode:?}: nothing heard");
        sum / wsum
    }

    /// The DDC's delay at r2 = 1 (the windows here).
    const DDC: u64 = 975 + 53;

    #[test]
    fn a_burst_comes_out_stamped_at_its_tick() {
        let at: u64 = 1_200_000 * 100 / 768 * 768 / 100 * 100; // (1.2 s in, on a sample)
        let mut worst = (0.0f64, String::new());
        for rate in [48_000u32, 12_000] {
            for mode in [Mode::Usb, Mode::Lsb, Mode::Cwu, Mode::Cwl, Mode::Iq] {
                let err_us = (heard_at(mode, rate, at, 0) - (at - DDC) as f64) / 76.8;
                eprintln!("{mode:?} at {rate}: {err_us:+.1} µs");
                if err_us.abs() > worst.0.abs() {
                    worst = (err_us, format!("{mode:?} at {rate}"));
                }
            }
        }
        assert!(worst.0.abs() < 25.0, "{}: {:+.1} µs", worst.1, worst.0);
        // (the measure sees an error: the same samples under a marker 1 ms later come out 1 ms later)
        let moved = (heard_at(Mode::Usb, 12_000, at, 76_800) - (at - DDC) as f64) / 76.8;
        assert!((moved - 1000.0).abs() < 1.0, "{moved:+.1} µs");
    }
}

/// The radio's thread as it runs: three DDCs at the full rate over a socket, in real time (Linux, by hand: `cargo test
/// --release -p engine real_time -- --ignored --nocapture`; `BENCH_SECS`).
#[cfg(all(test, target_os = "linux"))]
mod real_time {
    use super::*;
    use dsp::demod::AgcSpeed;
    use hl2::proto::DdcCfg;
    use std::net::UdpSocket;

    fn rx(freq_hz: f64, mode: Mode, nb: bool) -> ReceiverSpec {
        let (low_hz, high_hz) = mode.default_passband();
        ReceiverSpec {
            freq_hz,
            mode,
            low_hz,
            high_hz,
            cw_pitch_hz: 600.0,
            agc: AgcSpeed::Medium,
            agc_tuning: Default::default(),
            eq_on: false,
            eq_graphic: false,
            eq: vec![],
            gain_db: 0.0,
            rate: 48_000,
            nr: None,
            raw: false,
            squelch: None,
            squelch_hang_s: 0.5,
            nb: nb.then_some(receivers::NbSpec { kind: dsp::nb::Kind::Nb, fill: dsp::nb::Fill::Zero, level: 0.5 }),
            notches: vec![],
            anf: false,
            apf: None,
            sam_sideband: 0,
            binaural: false,
            ctcss_hz: 0.0,
            cw_decode: false,
            adaptive: None,
            diversity: None,
            othr: None,
        }
    }

    /// Each thread's name and CPU so far, s.
    fn threads() -> std::collections::BTreeMap<String, f64> {
        let mut m = std::collections::BTreeMap::new();
        for t in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
            let read = |f: &str| std::fs::read_to_string(t.path().join(f)).unwrap_or_default();
            let ns = read("schedstat").split(' ').next().and_then(|n| n.parse::<f64>().ok()).unwrap_or(0.0);
            *m.entry(read("comm").trim().to_string()).or_default() += ns / 1e9;
        }
        m
    }

    #[test]
    #[ignore]
    fn nothing_is_lost() {
        let secs: f64 = std::env::var("BENCH_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(8.0);
        // (an address of its own: what the loop sends the radio goes nowhere)
        let ip = Ipv4Addr::new(127, 0, 0, 2);
        let stream = Stream::new(ip).unwrap();
        let (to, sender) = (("127.0.0.1", stream.port()), stream.sender().unwrap());
        let (ctx, crx) = unbounded();
        let (wtx, _wrx) = unbounded();
        let (htx, _hrx) = unbounded();
        let status = Arc::new(Mutex::new(Status::default()));
        let st = status.clone();
        let t = std::thread::Builder::new()
            .name("hl2-rx".into())
            .spawn(move || {
                let (off, notify) = (|| Arc::new(AtomicBool::new(false)), Arc::new(Notify::new()));
                let (ticks, freqs) = (Default::default(), Default::default());
                rx_loop(
                    stream,
                    sender,
                    crx,
                    wtx,
                    (0x39, 0),
                    st,
                    notify,
                    Options::default(),
                    htx,
                    off(),
                    off(),
                    off(),
                    ticks,
                    freqs,
                    None,
                )
            })
            .unwrap();
        let notify = Arc::new(Notify::new());
        let specs = [rx(909e3, Mode::Am, true), rx(3.72e6, Mode::Lsb, false), rx(7.103e6, Mode::Lsb, false)];
        let sinks: Vec<_> = specs.iter().map(|_| AudioSink::new(notify.clone())).collect();
        for (i, (s, k)) in specs.iter().zip(&sinks).enumerate() {
            ctx.send(Cmd::SetReceiver(i as u32, s.clone(), k.clone())).unwrap();
        }
        let v = ViewSink::new(notify.clone());
        let view =
            ViewSpec { center_hz: 3.7e6, span_hz: 45.7e3, width_px: 1600, line_rate: 25, peak: false, allow_ddc: true };
        ctx.send(Cmd::SetView(1, view, v.clone())).unwrap();
        std::thread::sleep(Duration::from_millis(100));

        let sock = UdpSocket::bind((ip, 0)).unwrap();
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 25) & 0x3f
        };
        // Per DDC six groups of 15 samples and a SYNC: 21 groups, 8,533 datagrams a second.
        let words: Vec<[u32; 16]> =
            (0..64).map(|_| std::array::from_fn(|_| (noise() << 24) | (noise() << 8))).collect();
        let datagram = |seq: u32, index: u32, groups: &[[u32; 16]]| -> Vec<u8> {
            let nw = 16 * groups.len() as u32;
            let mut d = b"KOD1".to_vec();
            d.extend(seq.to_le_bytes());
            d.extend([0, 0]);
            d.extend(((24 + 4 * nw) as u16).to_le_bytes());
            d.extend(b"KOW2");
            for w in [seq, 0, 0, index, nw].into_iter().chain(groups.iter().flatten().copied()) {
                d.extend(w.to_le_bytes());
            }
            d
        };
        let w = DdcCfg { r2: 1, bits: 16, enable: true }.word();
        let markers: Vec<[u32; 16]> = (0..3u32)
            .map(|t| {
                let mut g = [0u32; 16];
                g[0] = (t << 28) | (15 << 24) | (1 << 16) | ((w >> 8) & 0xffff);
                g[1] = ((w & 0xff) << 24) | (((w >> 24) & 1) << 16);
                g
            })
            .collect();
        sock.send_to(&datagram(0, 0, &markers), to).unwrap();
        let (mut seq, mut index) = (1u32, 48u32);
        let (t0, before) = (Instant::now(), threads());
        let (mut frames, mut lines, mut late) = (0, 0, Duration::ZERO);
        while t0.elapsed().as_secs_f64() < secs {
            let due = (t0.elapsed().as_secs_f64() * 768e3 / 90.0) as u32;
            while seq <= due {
                let mut g = Vec::with_capacity(21);
                for t in 0..3u32 {
                    for k in 0..6 {
                        let mut x = words[((seq * 7 + t * 5 + k) % 64) as usize];
                        x[0] = (t << 28) | (x[0] >> 8);
                        x[15] &= 0xff00_0000;
                        g.push(x);
                    }
                    let mut x = [0u32; 16];
                    x[0] = (t << 28) | (14 << 24) | (1 << 16) | ((6 * seq) & 0xffff);
                    g.push(x);
                }
                sock.send_to(&datagram(seq, index, &g), to).unwrap();
                index = index.wrapping_add(16 * 21);
                seq += 1;
            }
            frames += sinks.iter().map(|k| k.frames.lock().drain(..).count()).sum::<usize>();
            lines += v.line.lock().take().is_some() as usize;
            let a = Instant::now();
            std::thread::sleep(Duration::from_millis(1));
            late = late.max(a.elapsed());
        }
        let ran = t0.elapsed().as_secs_f64();
        for (k, v) in threads() {
            let pct = 100.0 * (v - before.get(&k).unwrap_or(&0.0)) / ran;
            if pct > 0.05 {
                println!("{k:>16} {pct:6.2} % of a core");
            }
        }
        std::thread::sleep(Duration::from_millis(1100));
        frames += sinks.iter().map(|k| k.frames.lock().drain(..).count()).sum::<usize>();
        let s = status.lock().clone();
        println!("{} datagrams of {seq}, {} lost, {frames} frames, {lines} lines in {ran:.2} s", s.datagrams, s.lost);
        ctx.send(Cmd::Stop).unwrap();
        t.join().unwrap();
        assert_eq!((s.datagrams, s.lost, s.corrupt), (seq as u64, 0, 0));
        let want = (ran * 150.0) as usize;
        assert!(frames + 6 >= want, "{frames} frames of {want}");
        assert!(lines as f64 >= ran * 20.0, "{lines} lines");
    }
}
