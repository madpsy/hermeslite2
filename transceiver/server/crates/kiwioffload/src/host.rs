//! A host connection to kbridge: attach, ask for slices, receive their I/Q as events on a channel, detach.
//!
//! kbridge serves one host at a time. The hello says where the data goes: `KIWI-OFFLOAD-WB2` keeps it on the TCP
//! connection (frames back to back after the `KOC2` preamble), `KIWI-OFFLOAD-WBU` sends it as UDP datagrams to
//! wherever the client's `KIWI-OFFLOAD-UDP` hellos come from (the TCP connection then carries requests one way and
//! `KOJ1` replies the other). A second host's hello is closed at once, before any preamble.
//!
//! A receive thread decodes the stream and sends [`Event`]s on a bounded channel; requests are written from the
//! caller's thread. Slices are kbridge's logical slices 0..=14: those of the box's own `[host]` config (the preamble
//! counts them; their ids are 0..n) and any other this host did not create are never changed or deleted.

use crate::decode::{self, Decoder, Marker, Resync};
use crate::info::{Info, probe};
use crate::net::resolve;
use crate::timemap::TimeMap;
use crate::wire::*;
use crate::{Error, info::holder_words};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use num_complex::Complex32;
use parking_lot::Mutex;
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Where the data comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Transport {
    /// On the TCP connection (`KIWI-OFFLOAD-WB2`): through NAT and firewalls, but a slow reader holds kbridge up.
    #[default]
    Tcp,
    /// As UDP datagrams (`KIWI-OFFLOAD-WBU`): lighter on the box; needs the datagrams to get back to this host.
    Udp,
}

/// How to attach.
#[derive(Clone, Debug)]
pub struct Options {
    pub transport: Transport,
    /// Shown on kweb's admin page as the host (a `KOL1`); empty: none sent.
    pub label: String,
    /// For the connection, the probe and the preamble each.
    pub timeout: Duration,
    /// Probe first, and refuse with [`Error::InUse`] without connecting when another host is attached.
    pub probe_first: bool,
    /// Ask for time frames (`KOT1`) at once.
    pub time_frames: bool,
    /// No data for this long: the connection is taken as gone.
    pub data_timeout: Duration,
    /// Events the channel holds before samples are dropped (and reported as a gap).
    pub capacity: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            transport: Transport::Tcp,
            label: String::new(),
            timeout: Duration::from_secs(5),
            probe_first: true,
            time_frames: true,
            data_timeout: Duration::from_secs(5),
            capacity: 4096,
        }
    }
}

/// A slice to ask for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliceSpec {
    pub center_hz: f64,
    /// The usable width: kbridge gives the slowest rate whose flat 80 % holds it (R = floor(adc / 2 / (width /
    /// 0.8))). 0: keep the slice's rate (a retune).
    pub width_hz: f64,
    /// The DDC's output gain step 0..=8 (+6 dB each); `None`: kbridge's (4 for a new slice, else the slice's).
    pub gain: Option<u8>,
    /// Mantissa bits: 8, 10, 12, 14 or 16.
    pub bits: u8,
    pub route: Route,
}

impl SliceSpec {
    pub fn new(center_hz: f64, width_hz: f64) -> Self {
        SliceSpec { center_hz, width_hz, gain: None, bits: 12, route: Route::Auto }
    }
}

/// Samples of one slice, in order and without a break.
///
/// Scaling: `iq[n] = (re, im) × 2^e / 32768`, re and im being the group's M-bit mantissas (fields 2k + 1 and 2k of
/// the group: the gateware's Q and I) and e its block-floating exponent, so 1.0 is the DDC's 16-bit output full
/// scale (+-32768) whatever the bit depth. Where that is against the antenna depends on the DDC's gain step and R:
/// a real sinusoid of amplitude a (a fraction of the ADC's full scale) at the slice's centre reads a ×
/// [`crate::ddc_gain`]`(r, gain)` here (0.212 × 2^(frac(5 log2 R) + gain) × a): each gain step is +6.02 dB, and a
/// carrier at full ADC scale saturates from gain 3 up (gain 2 and R a power of two: -1.4 dBFS).
#[derive(Clone, Debug, PartialEq)]
pub struct IqBlock {
    pub ddc: u8,
    /// The slice the DDC carries for this configuration (`None`: its `KOS1` has not come, or names another epoch).
    pub slice: Option<u32>,
    /// The configuration's marker: epoch, decimation, release tick, mantissa bits, gain step.
    pub epoch: u8,
    pub r: u32,
    pub rtick: u64,
    pub bits: u8,
    pub gain: u32,
    /// The first sample's number since the marker: its UTC is [`TimeMap::sample_utc_ns`]`(rtick, r, index)`.
    pub index: u64,
    pub iq: Vec<Complex32>,
}

/// Samples that never arrived: `samples` of them before sample `index`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub ddc: u8,
    pub slice: Option<u32>,
    pub index: u64,
    pub samples: u64,
}

/// What the receive thread reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Iq(IqBlock),
    /// A `KOS1`: a slice made, changed, moved or deleted, or a request refused (`status` Refused, `msg` why).
    Slice(SliceMsg),
    /// A DDC's new configuration starts here (its samples follow from index 0).
    Marker(Marker),
    Gap(Gap),
    Time(TimeMap),
    /// A raw ADC snapshot (op 5): 16384 samples in ADC counts (full scale 2^(adc_bits - 1)).
    Snapshot {
        id: u8,
        samples: Vec<i16>,
    },
    /// A full-band waterfall row (when the box takes snapshots on SPI): every bin's code, level =
    /// `header.dbfs(code)`; bin k of nbins is k × adc_hz / 2 / nbins.
    Waterfall {
        header: WfHeader,
        codes: Vec<u8>,
    },
    /// A delta row whose base was lost: dropped, and a full row asked for.
    WaterfallRefused {
        seq: u32,
        base_seq: u32,
    },
    Info(Box<Info>),
    /// The decoder lost its place (datagrams lost, or a frame that did not parse): gaps follow per DDC.
    Resync(Resync),
    /// The connection is gone; nothing follows.
    Closed(Error),
}

/// What became of one of this host's slices.
#[derive(Clone, Debug, PartialEq)]
pub enum SliceState {
    Requested,
    Active { ddc: u8, r: u32, freq_hz: f64 },
    Refused(String),
    Deleted,
}

/// Counters for the session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostStats {
    pub decoder: decode::Stats,
    /// Sample blocks the channel had no room for (each reported as a gap).
    pub dropped_blocks: u64,
    /// Datagrams from another address than kbridge's (ignored).
    pub foreign_datagrams: u64,
    /// Sample blocks sent before a `KOS1` named their slice (or that none named: `slice` None).
    pub unnamed_blocks: u64,
}

#[derive(Default)]
struct State {
    ours: BTreeMap<u32, SliceState>,
    foreign: BTreeSet<u32>,
    closed: Option<Error>,
    want_full_row: bool,
}

struct Shared {
    /// The control connection's writing side: requests from the caller and the receive thread's own (a full row).
    writer: Mutex<TcpStream>,
    stop: AtomicBool,
    /// Something was asked for that streams (a slice, time frames, snapshots; or standing slices): from then on a
    /// silence means the connection is gone. (An idle host with time frames off receives nothing at all.)
    want_data: AtomicBool,
    state: Mutex<State>,
    stats: Mutex<HostStats>,
}

/// An attached host.
pub struct Host {
    shared: Arc<Shared>,
    events: Receiver<Event>,
    tx: Sender<Event>,
    thread: Option<JoinHandle<()>>,
    transport: Transport,
    host: String,
    port: u16,
    timeout: Duration,
    config: KiwiConfig,
    info: Option<Info>,
}

impl Host {
    /// Attach to kbridge at host:port. With `probe_first`, a box another host holds is refused before connecting
    /// ([`Error::InUse`]); either way a hello closed without a preamble is told apart by probing.
    pub fn attach(host: &str, port: u16, opts: Options) -> Result<Host, Error> {
        let info = if opts.probe_first {
            let i = probe(host, port, opts.timeout)?;
            if i.host_attached {
                return Err(Error::InUse(holder_words(&i.host_label, &i.host)));
            }
            Some(i)
        } else {
            None
        };
        let addrs: Vec<SocketAddr> = resolve(host, port)?.into_iter().filter(|a| a.is_ipv4()).collect();
        let mut last = String::from("no IPv4 address");
        let mut stream = None;
        for a in &addrs {
            match TcpStream::connect_timeout(a, opts.timeout) {
                Ok(s) => {
                    stream = Some((s, *a));
                    break;
                }
                Err(e) => last = e.to_string(),
            }
        }
        let Some((mut s, kiwi)) = stream else {
            return Err(Error::Unreachable(format!("could not connect to {host}:{port} ({last})")));
        };
        let _ = s.set_nodelay(true);
        s.set_read_timeout(Some(opts.timeout)).map_err(io_err)?;
        s.set_write_timeout(Some(opts.timeout)).map_err(io_err)?;
        let hello = match opts.transport {
            Transport::Tcp => HELLO_TCP,
            Transport::Udp => HELLO_WBU,
        };
        s.write_all(hello).map_err(|e| Error::Closed(e.to_string()))?;
        let mut pre = [0u8; KOC2_LEN];
        if let Err(e) = s.read_exact(&mut pre) {
            // closed at once: another host holds the port (kbridge's answer to a second host), or not a kbridge
            if let Ok(i) = probe(host, port, opts.timeout)
                && i.host_attached
            {
                return Err(Error::InUse(holder_words(&i.host_label, &i.host)));
            }
            return Err(match e.kind() {
                io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset => {
                    Error::Closed("closed before its preamble".into())
                }
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                    Error::NotKbridge("no preamble came after the hello".into())
                }
                _ => Error::Closed(e.to_string()),
            });
        }
        let config =
            KiwiConfig::parse(&pre).ok_or_else(|| Error::NotKbridge("its preamble is not kbridge's".into()))?;
        if !config.packed {
            return Err(Error::NotKbridge("kbridge is not sending packed groups (its pack setting is off)".into()));
        }
        let ctl = s.try_clone().map_err(io_err)?;
        let udp = match opts.transport {
            Transport::Tcp => None,
            Transport::Udp => {
                let u = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).map_err(io_err)?;
                let _ = u.set_recv_buffer_size(8 << 20); // (bursts while this thread is held up; the OS may cap it)
                u.bind(&SocketAddr::from(([0, 0, 0, 0], 0)).into()).map_err(io_err)?;
                let u: UdpSocket = u.into();
                u.send_to(HELLO_UDP, kiwi).map_err(io_err)?;
                Some(u)
            }
        };
        let mut st = State::default();
        // the standing slices' ids: 0..nch (kbridge numbers them by their place in its config)
        st.foreign.extend(0..config.nch.min(16));
        let shared = Arc::new(Shared {
            writer: Mutex::new(ctl),
            stop: AtomicBool::new(false),
            want_data: AtomicBool::new(opts.time_frames || config.nch > 0),
            state: Mutex::new(st),
            stats: Mutex::new(HostStats::default()),
        });
        let (tx, events) = bounded(opts.capacity.max(16));
        let rx_sock = s;
        let mut rx = Receiver_ {
            shared: shared.clone(),
            tx: tx.clone(),
            dec: Decoder::new(),
            ddc: Default::default(),
            pending: Default::default(),
            lost: [0; 16],
            data_timeout: opts.data_timeout,
            ctl_in: Vec::new(),
            ctl: rx_sock,
            udp,
            kiwi,
        };
        let thread = std::thread::Builder::new()
            .name("kiwioffload-rx".into())
            .spawn(move || rx.run())
            .map_err(|e| Error::Closed(e.to_string()))?;
        let h = Host {
            shared,
            events,
            tx,
            thread: Some(thread),
            transport: opts.transport,
            host: host.to_string(),
            port,
            timeout: opts.timeout,
            config,
            info,
        };
        if !opts.label.is_empty() {
            h.write(&label_bytes(None, &opts.label))?;
        }
        if opts.time_frames {
            h.send(&Request::time(true))?;
        }
        Ok(h)
    }

    /// The events: samples, slice messages, time frames, ... and `Closed` if the connection goes (not after
    /// [`Host::detach`]). The channel ends when the host is dropped.
    pub fn events(&self) -> Receiver<Event> {
        self.events.clone()
    }

    /// kbridge's description from the probe made before attaching (`None` without `probe_first`).
    pub fn info(&self) -> Option<&Info> {
        self.info.as_ref()
    }

    /// The preamble: the box's standing slices.
    pub fn config(&self) -> &KiwiConfig {
        &self.config
    }

    pub fn transport(&self) -> Transport {
        self.transport
    }

    /// Slice ids this host must leave alone: the box's standing slices and any other it did not create.
    pub fn foreign_slices(&self) -> Vec<u32> {
        self.shared.state.lock().foreign.iter().copied().collect()
    }

    /// This host's slices and what became of them.
    pub fn slices(&self) -> BTreeMap<u32, SliceState> {
        self.shared.state.lock().ours.clone()
    }

    /// A slice id free for a new slice: the highest not in use (the standing slices sit at the bottom).
    pub fn free_slice(&self) -> Option<u32> {
        let st = self.shared.state.lock();
        (0..=MAX_SLICE).rev().find(|s| {
            !st.foreign.contains(s)
                && !matches!(st.ours.get(s), Some(SliceState::Requested | SliceState::Active { .. }))
        })
    }

    /// Create slice `slice`, or change one of this host's. The answer comes as an `Event::Slice` ("created",
    /// "changed", "moved", or a refusal with its reason).
    pub fn set_slice(&self, slice: u32, spec: &SliceSpec) -> Result<(), Error> {
        self.own(slice)?;
        let bits = valid_bits(spec.bits).then_some(spec.bits);
        let gain = spec.gain.map(|g| g.min(8));
        self.shared.state.lock().ours.entry(slice).or_insert(SliceState::Requested);
        self.shared.want_data.store(true, Ordering::Relaxed);
        self.send(&Request::set(slice, spec.center_hz, spec.width_hz, gain, bits, spec.route))
    }

    /// A new centre for one of this host's slices, its rate and depth kept.
    pub fn retune(&self, slice: u32, center_hz: f64) -> Result<(), Error> {
        self.own(slice)?;
        if !self.shared.state.lock().ours.contains_key(&slice) {
            return Err(Error::NotOurs(slice));
        }
        self.send(&Request::retune(slice, center_hz))
    }

    /// Delete one of this host's slices.
    pub fn delete_slice(&self, slice: u32) -> Result<(), Error> {
        self.own(slice)?;
        if !self.shared.state.lock().ours.contains_key(&slice) {
            return Err(Error::NotOurs(slice));
        }
        self.send(&Request::delete(slice))
    }

    /// A label for one of this host's slices (kweb's admin page shows it).
    pub fn label_slice(&self, slice: u32, text: &str) -> Result<(), Error> {
        self.own(slice)?;
        self.write(&label_bytes(Some(slice), text))
    }

    /// The host's label.
    pub fn label(&self, text: &str) -> Result<(), Error> {
        self.write(&label_bytes(None, text))
    }

    /// Time frames (`KOT1`, once a second) on or off.
    pub fn time_frames(&self, on: bool) -> Result<(), Error> {
        if on {
            self.shared.want_data.store(true, Ordering::Relaxed);
        }
        self.send(&Request::time(on))
    }

    /// The raw ADC snapshots to this host too (as `Event::Snapshot`; about 2.8 Mbit/s at the box's 10 a second).
    pub fn raw_snapshots(&self, on: bool) -> Result<(), Error> {
        if on {
            self.shared.want_data.store(true, Ordering::Relaxed);
        }
        self.send(&Request::raw_snapshots(on))
    }

    /// The box's raw snapshot period (`None`: off), on the lanes or SPI. This is the box's setting: it changes the
    /// full-band waterfall for every user, and its rate counts against the links.
    pub fn snapshot_period(&self, ms: Option<f64>, lanes: bool) -> Result<(), Error> {
        self.send(&Request::snapshot_period(ms, lanes))
    }

    /// The next waterfall row in full (done by itself after a refused delta).
    pub fn request_full_row(&self) -> Result<(), Error> {
        self.send(&Request::full_row())
    }

    /// What the kbridge is, as an `Event::Info`. With the data on UDP it is op 10 on the control connection; with
    /// the data on TCP it is a probe on a second connection instead: kbridge writes op 10's `KOJ1` from another
    /// thread than the one writing frames to the same socket, so it can land inside a frame.
    pub fn request_info(&self) -> Result<(), Error> {
        if self.shared.state.lock().closed.is_some() {
            return Err(Error::NotAttached);
        }
        match self.transport {
            Transport::Udp => self.send(&Request::info()),
            Transport::Tcp => {
                let (host, port, timeout, tx) = (self.host.clone(), self.port, self.timeout, self.tx.clone());
                std::thread::spawn(move || {
                    if let Ok(i) = probe(&host, port, timeout) {
                        let _ = tx.send_timeout(Event::Info(Box::new(i)), Duration::from_secs(1));
                    }
                });
                Ok(())
            }
        }
    }

    pub fn stats(&self) -> HostStats {
        self.shared.stats.lock().clone()
    }

    /// Whether the connection is gone, and why.
    pub fn closed(&self) -> Option<Error> {
        self.shared.state.lock().closed.clone()
    }

    /// Delete this host's slices (waiting up to a second for kbridge to say so) and close. kbridge deletes a host's
    /// slices itself when it leaves; deleting them first makes each go with its own `KOS1`.
    pub fn detach(mut self) -> Result<(), Error> {
        self.close()
    }

    fn close(&mut self) -> Result<(), Error> {
        if self.thread.is_none() {
            return Ok(());
        }
        let live: Vec<u32> = {
            let st = self.shared.state.lock();
            if st.closed.is_some() {
                Vec::new()
            } else {
                st.ours
                    .iter()
                    .filter(|(_, s)| matches!(s, SliceState::Requested | SliceState::Active { .. }))
                    .map(|(&k, _)| k)
                    .collect()
            }
        };
        let mut res = Ok(());
        for &s in &live {
            if let Err(e) = self.send(&Request::delete(s)) {
                res = Err(e);
                break;
            }
        }
        if res.is_ok() && !live.is_empty() {
            let t_end = Instant::now() + Duration::from_secs(1);
            while Instant::now() < t_end {
                let st = self.shared.state.lock();
                let pending = live.iter().any(|s| matches!(st.ours.get(s), Some(SliceState::Active { .. })));
                if !pending || st.closed.is_some() {
                    break;
                }
                drop(st);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // Our side closed, then what is left read until kbridge closes its own (up to a second): it has detached
        // this host by then, so the box is free when this returns (a probe straight after a plain close still
        // finds this host attached).
        let w = self.shared.writer.lock();
        let _ = w.shutdown(Shutdown::Write);
        let _ = w.set_read_timeout(Some(Duration::from_millis(50)));
        let t_end = Instant::now() + Duration::from_secs(1);
        let mut b = [0u8; 65536];
        while Instant::now() < t_end {
            match (&*w).read(&mut b) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
        let _ = w.shutdown(Shutdown::Both);
        res
    }

    fn own(&self, slice: u32) -> Result<(), Error> {
        if slice > MAX_SLICE || self.shared.state.lock().foreign.contains(&slice) {
            return Err(Error::NotOurs(slice));
        }
        Ok(())
    }

    fn send(&self, r: &Request) -> Result<(), Error> {
        self.write(&r.to_bytes())
    }

    fn write(&self, b: &[u8]) -> Result<(), Error> {
        if let Some(e) = self.shared.state.lock().closed.clone() {
            return Err(e);
        }
        if self.thread.is_none() {
            return Err(Error::NotAttached);
        }
        self.shared.writer.lock().write_all(b).map_err(|e| Error::Closed(e.to_string()))
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

fn io_err(e: io::Error) -> Error {
    Error::Unreachable(e.to_string())
}

/// What the thread knows of a DDC: its slice messages (newest last) and its current configuration's marker.
#[derive(Default)]
struct DdcMap {
    kos: VecDeque<(u32, u32, bool)>, // (rel, slice, active)
    marker: Option<Marker>,
}

impl DdcMap {
    /// The slice of the current configuration: the newest message for its epoch.
    fn slice(&self) -> Option<u32> {
        let m = self.marker?;
        self.kos.iter().rev().find(|(rel, _, _)| (*rel & 0xff) as u8 == m.epoch).and_then(|&(_, s, a)| a.then_some(s))
    }
}

struct Receiver_ {
    shared: Arc<Shared>,
    tx: Sender<Event>,
    dec: Decoder,
    ddc: [DdcMap; 16],
    pending: [Option<IqBlock>; 16],
    /// Samples dropped for want of room, per DDC: reported as a gap before its next block.
    lost: [u64; 16],
    data_timeout: Duration,
    ctl_in: Vec<u8>,
    ctl: TcpStream,
    udp: Option<UdpSocket>,
    kiwi: SocketAddr,
}

impl Receiver_ {
    fn run(&mut self) {
        let err = match self.udp.is_some() {
            false => self.run_tcp(),
            true => self.run_udp(),
        };
        self.flush_all();
        if self.shared.stop.load(Ordering::Relaxed) {
            self.shared.state.lock().closed.get_or_insert(Error::NotAttached);
            return; // (detached: no news)
        }
        self.shared.state.lock().closed = Some(err.clone());
        let _ = self.tx.send_timeout(Event::Closed(err), Duration::from_secs(1));
    }

    fn run_tcp(&mut self) -> Error {
        let mut buf = vec![0u8; 1 << 16];
        let _ = self.ctl.set_read_timeout(Some(Duration::from_millis(50)));
        let mut t_data = Instant::now();
        loop {
            if self.shared.stop.load(Ordering::Relaxed) {
                return Error::NotAttached;
            }
            match self.ctl.read(&mut buf) {
                Ok(0) => return Error::Closed(String::new()),
                Ok(n) => {
                    t_data = Instant::now();
                    let mut dec = std::mem::take(&mut self.dec);
                    dec.stream(&buf[..n], &mut |e| self.event(e));
                    self.dec = dec;
                    self.after_batch();
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Error::Closed(e.to_string()),
            }
            if !self.shared.want_data.load(Ordering::Relaxed) {
                t_data = Instant::now();
            } else if t_data.elapsed() > self.data_timeout {
                return Error::NoData(format!("no data for {:.0} s", self.data_timeout.as_secs_f64()));
            }
        }
    }

    fn run_udp(&mut self) -> Error {
        let udp = self.udp.take().unwrap();
        let _ = udp.set_read_timeout(Some(Duration::from_millis(20)));
        let _ = self.ctl.set_read_timeout(Some(Duration::from_millis(1)));
        let mut buf = vec![0u8; 65536];
        let mut cbuf = [0u8; 4096];
        let mut t0 = Instant::now();
        let (mut t_hello, mut t_data, mut got_data) = (t0, t0, false);
        let no_udp = || {
            Error::NoData(
                "no UDP data arrived: kbridge sends it to where this host's UDP hellos come from, and something on the \
                 way drops them or the data (a firewall, or NAT); try TCP"
                    .into(),
            )
        };
        loop {
            if self.shared.stop.load(Ordering::Relaxed) {
                return Error::NotAttached;
            }
            let now = Instant::now();
            // hellos until data flows (kbridge attaches on the newest it has within 3 s of the TCP hello, and in
            // the first 5 s after takes a newer one from another port); then one every 20 s for a NAT on the way
            let every = if got_data { Duration::from_secs(20) } else { Duration::from_millis(500) };
            if now - t_hello >= every {
                let _ = udp.send_to(HELLO_UDP, self.kiwi);
                t_hello = now;
            }
            let mut n_dg = 0;
            loop {
                match udp.recv_from(&mut buf) {
                    Ok((n, src)) if src.ip() == self.kiwi.ip() => {
                        got_data = true;
                        t_data = Instant::now();
                        let mut dec = std::mem::take(&mut self.dec);
                        dec.datagram(&buf[..n], &mut |e| self.event(e));
                        self.dec = dec;
                        n_dg += 1;
                        if n_dg >= 256 {
                            break;
                        }
                        let _ = udp.set_read_timeout(Some(Duration::from_micros(200)));
                    }
                    Ok(_) => self.shared.stats.lock().foreign_datagrams += 1,
                    Err(_) => break,
                }
            }
            let _ = udp.set_read_timeout(Some(Duration::from_millis(20)));
            if n_dg > 0 {
                self.after_batch();
            }
            match self.ctl.read(&mut cbuf) {
                // (kbridge closes a host whose UDP hello never came within 3 s)
                Ok(0) => return if got_data { Error::Closed(String::new()) } else { no_udp() },
                Ok(n) => {
                    self.ctl_in.extend_from_slice(&cbuf[..n]);
                    self.ctl_records();
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) if !got_data => return no_udp(),
                Err(e) => return Error::Closed(e.to_string()),
            }
            if !self.shared.want_data.load(Ordering::Relaxed) {
                (t0, t_data) = (Instant::now(), Instant::now());
            } else if !got_data && t0.elapsed() > Duration::from_secs(4) {
                return no_udp();
            } else if got_data && t_data.elapsed() > self.data_timeout {
                return Error::NoData(format!("no data for {:.0} s", self.data_timeout.as_secs_f64()));
            }
        }
    }

    /// kbridge's replies on the control connection (data on UDP): `KOJ1` {magic, length} + JSON.
    fn ctl_records(&mut self) {
        while self.ctl_in.len() >= 8 {
            let (magic, len) = (le32(&self.ctl_in, 0), le32(&self.ctl_in, 4) as usize);
            if magic != KOJ1 || len > 1 << 20 {
                self.ctl_in.clear(); // (nothing else is sent on it)
                break;
            }
            if self.ctl_in.len() < 8 + len {
                break;
            }
            if let Some(i) = Info::parse(&self.ctl_in[8..8 + len]) {
                self.send(Event::Info(Box::new(i)));
            }
            self.ctl_in.drain(..8 + len);
        }
    }

    fn after_batch(&mut self) {
        self.flush_all();
        self.shared.stats.lock().decoder = self.dec.stats.clone();
        let full = std::mem::take(&mut self.shared.state.lock().want_full_row);
        if full {
            let _ = self.shared.writer.lock().write_all(&Request::full_row().to_bytes());
        }
    }

    fn event(&mut self, e: decode::Event) {
        match e {
            decode::Event::Samples { ddc, index, iq, .. } => {
                let d = ddc as usize;
                if let Some(b) = &self.pending[d]
                    && b.index + b.iq.len() as u64 != index
                {
                    self.flush(d);
                }
                if self.pending[d].is_none() {
                    let m = self.ddc[d].marker;
                    self.pending[d] = Some(IqBlock {
                        ddc,
                        slice: self.ddc[d].slice(),
                        epoch: m.map_or(0, |m| m.epoch),
                        r: m.map_or(0, |m| m.r),
                        rtick: m.map_or(0, |m| m.rtick),
                        bits: m.map_or(12, |m| m.bits),
                        gain: m.map_or(0, |m| m.gain),
                        index,
                        iq: Vec::with_capacity(1024),
                    });
                }
                let b = self.pending[d].as_mut().unwrap();
                const SCALE: f32 = 1.0 / 32768.0;
                b.iq.extend(iq.iter().map(|&[re, im]| Complex32::new(re as f32 * SCALE, im as f32 * SCALE)));
                if b.iq.len() >= 8192 {
                    self.flush(d);
                }
            }
            decode::Event::Marker(m) => {
                let d = m.ddc as usize;
                self.flush(d);
                self.lost[d] = 0;
                self.ddc[d].marker = Some(m);
                self.send(Event::Marker(m));
            }
            decode::Event::Gap { ddc, index, samples } => {
                let d = ddc as usize;
                self.flush(d);
                self.send(Event::Gap(Gap { ddc, slice: self.ddc[d].slice(), index, samples }));
            }
            decode::Event::Slice(m) => {
                self.flush_all();
                self.slice_msg(&m);
                self.send(Event::Slice(m));
            }
            decode::Event::Time(t) => self.send(Event::Time(t)),
            decode::Event::Snapshot { id, samples } => self.send(Event::Snapshot { id, samples: samples.to_vec() }),
            decode::Event::Waterfall { header, codes } => self.send(Event::Waterfall { header, codes: codes.to_vec() }),
            decode::Event::WaterfallRefused { seq, base_seq } => {
                self.shared.state.lock().want_full_row = true;
                self.send(Event::WaterfallRefused { seq, base_seq });
            }
            decode::Event::Info(i) => self.send(Event::Info(i)),
            decode::Event::Resync(r) => {
                self.flush_all();
                self.send(Event::Resync(r));
            }
        }
    }

    /// A `KOS1`: the DDC's slice history, and this host's slices' states.
    fn slice_msg(&mut self, m: &SliceMsg) {
        if let Some(d) = m.ddc {
            let k = &mut self.ddc[d as usize].kos;
            k.push_back((m.rel, m.slice, m.status == SliceStatus::Active));
            if k.len() > 8 {
                k.pop_front();
            }
            // a KOS1 after its marker: the slice of the samples to come (those already sent said None)
            if let (Some(mk), Some(b)) = (self.ddc[d as usize].marker, self.pending[d as usize].as_mut())
                && (m.rel & 0xff) as u8 == mk.epoch
                && b.slice.is_none()
                && m.status == SliceStatus::Active
            {
                b.slice = Some(m.slice);
            }
        }
        if m.slice > MAX_SLICE {
            return;
        }
        let mut st = self.shared.state.lock();
        let ours = st.ours.contains_key(&m.slice);
        match (m.status, ours) {
            (SliceStatus::Active, true) => {
                st.ours.insert(m.slice, SliceState::Active { ddc: m.ddc.unwrap_or(0xff), r: m.r, freq_hz: m.freq_hz });
            }
            (SliceStatus::Active, false) => {
                st.foreign.insert(m.slice);
            }
            (SliceStatus::Refused, true) => {
                // (a refused change leaves the slice as it was)
                if matches!(
                    st.ours.get(&m.slice),
                    Some(SliceState::Requested | SliceState::Deleted | SliceState::Refused(_))
                ) {
                    st.ours.insert(m.slice, SliceState::Refused(m.msg.clone()));
                }
            }
            (SliceStatus::Deleted | SliceStatus::Preempted, true) if m.msg != "moved away" => {
                st.ours.insert(m.slice, SliceState::Deleted);
            }
            _ => {}
        }
    }

    fn flush(&mut self, d: usize) {
        let Some(mut b) = self.pending[d].take() else { return };
        if b.slice.is_none() {
            b.slice = self.ddc[d].slice();
            if b.slice.is_none() {
                self.shared.stats.lock().unnamed_blocks += 1;
            }
        }
        if self.lost[d] > 0 {
            let samples = std::mem::take(&mut self.lost[d]);
            let g = Gap { ddc: b.ddc, slice: b.slice, index: b.index.saturating_sub(samples), samples };
            if self.tx.try_send(Event::Gap(g)).is_err() {
                self.lost[d] = samples;
            }
        }
        let n = b.iq.len() as u64;
        if let Err(TrySendError::Full(_)) = self.tx.try_send(Event::Iq(b)) {
            self.lost[d] += n;
            self.shared.stats.lock().dropped_blocks += 1;
        }
    }

    fn flush_all(&mut self) {
        for d in 0..16 {
            self.flush(d);
        }
    }

    fn send(&mut self, e: Event) {
        let _ = self.tx.send_timeout(e, Duration::from_millis(100));
    }
}
