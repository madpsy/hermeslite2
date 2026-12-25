//! AX.25 packet, the server's side: a radio's KISS TNC, whose receivers are the pages' decoders.
//!
//! A page's decoder registers its modem (`PacketModem`) under a KISS port, tells what it hears (`PacketHeard`) and
//! whether its channel is in use (`PacketBusy`). Programs on the KISS port (`kiss.rs`) are sent every frame heard, and
//! send theirs; the page sends its own (`PacketSend`). Each modem's frames wait here for the channel (`access.rs`), then
//! go out together in one transmission (`stream.rs`), an engine data transmission like any other mode's: its band plan,
//! protections, time-out and log. One transmission at a time a radio, and none while anything else has its transmitter.
//!
//! Frames that come while a modem transmits join its transmission, up to the transmitter's time-out: a queue too long
//! for one is sent in several, each waiting for the channel, never cut within a frame. (The original's ARDOP does so;
//! its other modems leave what comes meanwhile for their next transmission.)

pub mod access;
pub mod kiss;
pub mod stream;

use std::collections::{HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use access::Access;
use engine::tx::{DataReq, DataState, DataStatus, DataStream, Emission, Stream, Tx, TxCmd, TxSpec};
use parking_lot::Mutex;
use stream::Outgoing;
use tokio::sync::{Notify, mpsc, watch};
use wire::pb;
use wire::pb::packet_tx::State;

/// Frames a modem may have waiting; more are dropped (a program that never stops can't fill the memory).
pub const MAX_WAITING: usize = 256;
/// A frame's longest (bytes): past what any of the modems carries.
pub const MAX_FRAME: usize = 2_048;
/// A frame that has waited this long is dropped: the station it was for has long given up on it, and what sent it has
/// sent it again.
pub const MAX_WAIT: Duration = Duration::from_secs(300);
/// Kept in hand under the transmitter's time-out: it must never be what ends a transmission.
const SPARE_S: f64 = 2.0;
/// How often the channel and the transmission are looked at.
const TICK: Duration = Duration::from_millis(10);
/// A page's reports not taken yet; past that they're lost (the page is stuck).
pub const REPORTS: usize = 1_024;

pub type Reports = mpsc::Sender<pb::PacketTx>;

/// The transmitter as packet uses it.
pub trait Air: Send + Sync {
    /// Why nothing can start now: something else has it, or it's held (a protection, SO2R).
    fn busy(&self) -> Option<String>;
    /// A transmission's longest, s.
    fn limit_s(&self) -> f64;
    /// Send `r`; its states come on the channel given.
    fn send(&self, user: &str, r: DataReq) -> Result<mpsc::UnboundedReceiver<DataStatus>, String>;
    /// Stop it, on the air or not.
    fn stop(&self, id: u32);
}

/// Each session's transmitter settings, as its pages' /ws/tx have them (the page, its spec; the latest last): what
/// packet goes out with (the drive, the PA, a transverter).
#[derive(Clone, Default)]
pub struct Specs(Arc<Mutex<Vec<(String, u64, TxSpec)>>>);

impl Specs {
    pub fn set(&self, user: &str, client: u64, spec: &TxSpec) {
        let mut m = self.0.lock();
        m.retain(|s| s.1 != client);
        m.push((user.to_string(), client, spec.clone()));
    }
    pub fn gone(&self, client: u64) {
        self.0.lock().retain(|s| s.1 != client);
    }
    fn of(&self, user: &str) -> Option<(u64, TxSpec)> {
        self.0.lock().iter().rev().find(|s| s.0 == user).map(|s| (s.1, s.2.clone()))
    }
}

/// Whatever has a transmitter: the engine (a pretend radio in the tests).
pub trait HasTx: Send + Sync {
    fn tx(&self) -> &Tx;
    /// Whether the radio may be keyed for longer than the first gateware's limit.
    fn long_key(&self) -> bool;
    fn stopped(&self) -> bool {
        false
    }
}

impl HasTx for engine::Engine {
    fn tx(&self) -> &Tx {
        &self.tx
    }
    fn long_key(&self) -> bool {
        self.radio.long_key()
    }
    fn stopped(&self) -> bool {
        self.is_stopped()
    }
}

/// A radio's transmitter, with its session's settings.
pub struct RadioAir {
    pub radio: Arc<dyn HasTx>,
    pub specs: Specs,
}

impl Air for RadioAir {
    fn busy(&self) -> Option<String> {
        if self.radio.stopped() {
            return Some("the radio has gone".into());
        }
        let s = self.radio.tx().status.lock();
        // (`refused` by the frequency or mode it's set to is no matter of ours: packet has its own)
        if let Some(r) = s.refused.as_ref().filter(|_| !s.refused_by_spec) {
            return Some(r.clone());
        }
        let used = s.ptt
            || s.tune
            || s.keyed
            || !s.ext.is_empty()
            || s.atu_busy
            || s.sweep
            || s.cw_pending > 0
            // (one queued for its slot too: another would take its place)
            || s.data.as_ref().is_some_and(|d| !d.state.finished());
        used.then(|| "the transmitter is in use".to_string())
    }

    fn limit_s(&self) -> f64 {
        let set = self.radio.tx().config.lock().timeout_s;
        engine::tx::effective_timeout_s(set, self.radio.long_key()) as f64
    }

    fn send(&self, user: &str, r: DataReq) -> Result<mpsc::UnboundedReceiver<DataStatus>, String> {
        // (the drive and the rest as this session's page has them, not as another's that keyed last left them)
        let (by, spec) = self.specs.of(user).ok_or("no page of the session has its transmitter open")?;
        let tx = self.radio.tx();
        let (t, rx) = mpsc::unbounded_channel();
        tx.data_events.lock().push(t);
        let _ = tx.cmd.send(TxCmd::Own { by, spec, keying: true });
        tx.cmd.send(TxCmd::Data(r)).map_err(|_| "the radio has gone".to_string())?;
        Ok(rx)
    }

    fn stop(&self, id: u32) {
        let _ = self.radio.tx().cmd.send(TxCmd::DataCancel { id, now: true });
    }
}

/// A modem as its page set it.
#[derive(Clone, Debug, PartialEq)]
pub struct ModemSet {
    pub port: u8,
    pub tx: packet::tx::Settings,
    pub freq_hz: f64,
    pub emission: Emission,
    pub level_db: f32,
    pub slot_ms: u32,
    pub persist: u32,
    pub source: String,
}

impl ModemSet {
    /// From the page's message, everything within what the transmitter takes; why it can't be.
    pub fn from_pb(m: &pb::PacketModem) -> Result<ModemSet, String> {
        if m.port > 3 {
            return Err(format!("KISS port {} isn't one of 0 to 3", m.port));
        }
        let modem = packet::Modem::by_id(&m.modem).ok_or_else(|| format!("no packet modem \"{}\"", m.modem))?;
        let emission = match pb::packet_modem::Emission::try_from(m.emission) {
            Ok(pb::packet_modem::Emission::Usb) => Emission::Usb,
            Ok(pb::packet_modem::Emission::Lsb) => Emission::Lsb,
            Ok(pb::packet_modem::Emission::Fm) => Emission::Fm { deviation_hz: stream::deviation(modem) },
            Err(_) => return Err(format!("no emission {}", m.emission)),
        };
        if modem.fm_only() && !matches!(emission, Emission::Fm { .. }) {
            return Err(format!("{} is sent in FM only", modem.name()));
        }
        if !modem.fm_only() && !(200.0..=5_000.0).contains(&m.audio_hz) {
            return Err(format!("{:.0} Hz is outside 200–5000 Hz", m.audio_hz));
        }
        let within = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { lo };
        Ok(ModemSet {
            port: m.port as u8,
            tx: packet::tx::Settings {
                modem,
                hz: match modem.fixed_hz() {
                    // (what the page says or not: the transmitter's filter goes by it)
                    Some(hz) => hz,
                    None if modem.fm_only() => packet::tx::Settings::new(modem).hz,
                    None => m.audio_hz,
                },
                txdelay_ms: m.txdelay_ms.min(5_000) as u16,
                txtail_ms: m.txtail_ms.min(5_000) as u16,
                fx25: match m.fx25 {
                    0 => packet::Fx25::Off,
                    1 => packet::Fx25::Receive,
                    _ => packet::Fx25::Both,
                },
                il2p: match m.il2p {
                    0 => packet::Il2p::Off,
                    1 => packet::Il2p::Receive,
                    2 => packet::Il2p::Both,
                    _ => packet::Il2p::Only,
                },
                il2p_crc: m.il2p_crc,
                hi_tone_db: m.hi_tone_db.min(20) as u8,
                ardop_mode: m.ardop_mode.min(12) as u8,
            },
            freq_hz: m.dial_mhz as f64 / 1e3,
            emission,
            level_db: within(m.level_db, -40.0, 0.0),
            slot_ms: m.slottime_ms.min(10_000),
            persist: m.persist.clamp(1, 255),
            source: m.source.chars().take(40).collect(),
        })
    }
}

impl ModemSet {
    /// Whether a frame goes out just the same as set so (one that comes after the dial moved mustn't go out where it
    /// was).
    fn same_signal(&self, o: &ModemSet) -> bool {
        self.tx == o.tx && self.freq_hz == o.freq_hz && self.emission == o.emission && self.level_db == o.level_db
    }
}

/// A program's connection, as its frames carry it: where an acknowledgement goes.
#[derive(Clone)]
pub struct Program {
    pub conn: u64,
    pub addr: SocketAddr,
    pub reply: mpsc::Sender<Arc<Vec<u8>>>,
}

/// What programs have set on a KISS port, by command (`packet::kiss::TXDELAY` to `FULL_DUPLEX`): by which connection,
/// and its byte. The latest holds, for all the modem sends, until that program goes.
type Asked = [Option<(u64, u8)>; 5];

fn asked(a: &Asked, command: u8) -> Option<u32> {
    a[command as usize - 1].map(|(_, v)| v as u32)
}

impl ModemSet {
    /// With what programs have set in place of the page's.
    fn with(&self, a: &Asked) -> ModemSet {
        use packet::kiss::{PERSISTENCE, SLOT_TIME, TXDELAY, TXTAIL};
        let mut s = self.clone();
        let ms = |command| asked(a, command).map(|v| v * 10);
        s.tx.txdelay_ms = ms(TXDELAY).map_or(s.tx.txdelay_ms, |v| v as u16);
        s.tx.txtail_ms = ms(TXTAIL).map_or(s.tx.txtail_ms, |v| v as u16);
        s.slot_ms = ms(SLOT_TIME).unwrap_or(s.slot_ms);
        s.persist = asked(a, PERSISTENCE).unwrap_or(s.persist);
        s
    }
}

#[derive(Clone)]
struct From {
    program: Program,
    /// ACKMODE: the bytes to send back, with the port they came for.
    ack: Option<(u8, [u8; 2])>,
}

/// A frame on its way out.
struct Frame {
    seq: u32,
    /// The page's number for it (0: a program's).
    id: u32,
    data: Vec<u8>,
    from: Option<From>,
    since: Instant,
    /// How long it takes to send alone, once worked out (with the modem as it is set).
    secs: Option<f64>,
    on_air: bool,
}

/// Why a program's frames are being dropped as they come: said to the page once, not for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Why {
    Off,
    ReceiveOnly,
    Full,
}

struct Modem {
    client: u64,
    receiver: u32,
    user: String,
    /// As its page set it, and as it's used: with what programs have set.
    page: ModemSet,
    set: ModemSet,
    /// A program has set full duplex: it doesn't wait for a clear channel.
    full_duplex: bool,
    air: Arc<dyn Air>,
    can_transmit: bool,
    reports: Reports,
    access: Access,
    /// What the page said of the channel last, and when.
    busy: Option<(bool, Instant)>,
    waiting: VecDeque<Frame>,
    /// Its next transmission, made ahead (the modulator takes some milliseconds to set up: `measure`).
    ready: Option<Outgoing>,
    said: HashSet<(u64, Why)>,
}

impl Modem {
    fn is(&self, client: u64, receiver: u32) -> bool {
        self.client == client && self.receiver == receiver
    }

    /// Its settings made again, from its page's and what programs have `asked`.
    fn settle(&mut self, asked: &[Asked; 4]) {
        let a = &asked[self.page.port as usize & 3];
        let set = self.page.with(a);
        self.full_duplex = self::asked(a, packet::kiss::FULL_DUPLEX).is_some_and(|v| v != 0);
        self.access.set(set.slot_ms, set.persist);
        if self.set.tx != set.tx {
            self.waiting.iter_mut().for_each(|f| f.secs = None);
        }
        self.set = set;
    }

    /// Whether a modulator is to be made for it.
    fn wants_ready(&self) -> bool {
        !self.waiting.is_empty() && self.ready.as_ref().is_none_or(|o| *o.settings() != self.set.tx)
    }

    /// Whether `measure` has something to do for it.
    fn wants_measure(&self) -> bool {
        self.wants_ready() || self.waiting.iter().any(|f| f.secs.is_none())
    }

    fn report(&self, f: &Frame, state: State, reason: &str, at: Instant, waiting: usize) {
        self.say(f, state, reason, at, waiting, state == State::Queued);
    }

    fn say(&self, f: &Frame, state: State, reason: &str, at: Instant, waiting: usize, fresh: bool) {
        let _ = self.reports.try_send(pb::PacketTx {
            receiver_id: self.receiver,
            id: f.id,
            seq: f.seq,
            state: state as i32,
            reason: reason.into(),
            // (the first word on it)
            frame: if fresh { f.data.clone() } else { Vec::new() },
            utc_ns: crate::data::utc_of(at),
            program: f.from.as_ref().map(|p| p.program.addr.to_string()).unwrap_or_default(),
            waiting: waiting as u32,
        });
    }
}

/// The transmission in hand.
struct Over {
    /// The engine's number for it.
    id: u32,
    client: u64,
    receiver: u32,
    /// The modem as it was set when it began.
    set: ModemSet,
    air: Arc<dyn Air>,
    stream: Arc<Mutex<Outgoing>>,
    events: mpsc::UnboundedReceiver<DataStatus>,
    frames: Vec<Frame>,
    /// The radio was keyed for it.
    keyed: bool,
    /// Its frames said to be sent so far.
    sent: usize,
    /// Its longest, s.
    limit_s: f64,
    /// Stopped by us, and why.
    stopped: Option<String>,
    asked: Instant,
}

#[derive(Default)]
struct Inner {
    modems: Vec<Modem>,
    over: Option<Over>,
    /// What programs have set, by KISS port.
    asked: [Asked; 4],
    /// Programs may transmit: what they set counts only then.
    programs: bool,
}

impl Inner {
    fn settle(&mut self) {
        let none = Default::default();
        let asked = if self.programs { &self.asked } else { &none };
        self.modems.iter_mut().for_each(|m| m.settle(asked));
    }
}

/// One radio's packet: its modems and its KISS port.
pub struct Packet {
    inner: Mutex<Inner>,
    seq: AtomicU32,
    /// Something to look at: a modem came.
    wake: Notify,
    draw: Box<dyn Fn() -> f64 + Send + Sync>,
    /// Frames being measured (`measure`).
    measuring: AtomicBool,
    pub kiss: kiss::Kiss,
}

/// 0–1, any value as likely.
fn random() -> f64 {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    u32::from_le_bytes(b) as f64 / u32::MAX as f64
}

impl Packet {
    /// One radio's: its KISS port on `addr` (None: the server was started without), its switches kept under the radio's
    /// MAC address.
    pub fn start(
        addr: Option<SocketAddr>,
        mac: &str,
        db: Arc<station::Db>,
        stopping: watch::Receiver<bool>,
    ) -> Arc<Packet> {
        let p = Self::idle(addr, mac, db);
        tokio::spawn(run(Arc::downgrade(&p), stopping.clone()));
        if let Some(a) = addr {
            tokio::spawn(kiss::supervise(p.clone(), a, stopping));
        }
        p
    }

    /// One whose tasks aren't started (the tests run them).
    pub fn idle(addr: Option<SocketAddr>, mac: &str, db: Arc<station::Db>) -> Arc<Packet> {
        let kiss = kiss::Kiss::new(addr, mac, db);
        let programs = kiss.transmit();
        Arc::new(Packet {
            inner: Mutex::new(Inner { programs, ..Default::default() }),
            seq: AtomicU32::new(1),
            wake: Notify::new(),
            draw: Box::new(random),
            measuring: AtomicBool::new(false),
            kiss,
        })
    }

    // From the pages.

    /// A page's modem, as it now is. Its KISS port has one modem: another's is refused. Whatever is refused, nothing
    /// goes out any more as the modem was: what the page says of the channel is of where it is now.
    #[allow(clippy::too_many_arguments)]
    pub fn modem(
        &self,
        client: u64,
        m: &pb::PacketModem,
        user: &str,
        air: &Arc<dyn Air>,
        can_transmit: bool,
        reports: &Reports,
        now: Instant,
    ) -> Result<(), String> {
        let receiver = m.receiver_id;
        let mut set = match ModemSet::from_pb(m) {
            Ok(s) => s,
            Err(e) => {
                self.remove(|m| m.is(client, receiver), &e);
                return Err(e);
            }
        };
        // (a page that went without a word, its connection not yet known to be gone: it could send nothing anyway)
        self.remove(
            |m| {
                m.set.port == set.port
                    && m.client != client
                    && m.busy.is_some_and(|b| now.saturating_duration_since(b.1) >= access::STALE)
            },
            "its page went",
        );
        let mut taken = None;
        {
            let mut g = self.inner.lock();
            let other = g.modems.iter().find(|m| m.set.port == set.port && !m.is(client, receiver));
            let mine = g.modems.iter().find(|m| m.is(client, receiver)).map(|m| m.set.port);
            if let Some(o) = other {
                let of = if o.set.source.is_empty() { "another modem" } else { &o.set.source };
                let e = format!("KISS port {} is {of}'s: choose another", set.port);
                // (one that's on keeps the port it has)
                set.port = mine.ok_or_else(|| e.clone())?;
                taken = Some(e);
            }
            match g.modems.iter_mut().find(|m| m.is(client, receiver)) {
                Some(m) => (m.page, m.air, m.can_transmit) = (set, air.clone(), can_transmit),
                None => g.modems.push(Modem {
                    client,
                    receiver,
                    user: user.to_string(),
                    access: Access::new(set.slot_ms, set.persist),
                    page: set.clone(),
                    set,
                    full_duplex: false,
                    air: air.clone(),
                    can_transmit,
                    reports: reports.clone(),
                    busy: None,
                    waiting: VecDeque::new(),
                    ready: None,
                    said: HashSet::new(),
                }),
            }
            g.settle();
            self.tell_ports(&g);
        }
        self.wake.notify_one();
        taken.map_or(Ok(()), Err)
    }

    /// The decoder was closed: its port is free, what it had waiting is dropped, what it has on the air stopped.
    pub fn modem_off(&self, client: u64, receiver: u32) {
        self.remove(|m| m.is(client, receiver), "the decoder was closed");
    }

    /// The page went, or its session let the radio go or lost it.
    pub fn gone(&self, client: u64) {
        self.remove(|m| m.client == client, "the radio was let go");
    }

    fn remove(&self, which: impl Fn(&Modem) -> bool, why: &str) {
        let now = Instant::now();
        let mut g = self.inner.lock();
        for m in g.modems.iter().filter(|m| which(m)) {
            for (k, f) in m.waiting.iter().enumerate() {
                m.report(f, State::Dropped, why, now, m.waiting.len() - k - 1);
            }
        }
        let i = &mut *g;
        if let Some(o) = &mut i.over
            && i.modems.iter().any(|m| m.is(o.client, o.receiver) && which(m))
        {
            // (its frames' end is said now: once the modem is gone there's no one to tell)
            let left: Vec<Frame> = o.frames.drain(o.sent..).collect();
            if let Some(m) = i.modems.iter().find(|m| m.is(o.client, o.receiver)) {
                left.iter().for_each(|f| m.report(f, State::Dropped, why, now, 0));
            }
            o.stopped = Some(why.into());
            o.air.stop(o.id);
        }
        g.modems.retain(|m| !which(m));
        self.tell_ports(&g);
    }

    fn tell_ports(&self, g: &Inner) {
        let mut p: Vec<u32> = g.modems.iter().map(|m| m.set.port as u32).collect();
        p.sort_unstable();
        self.kiss.update(|s| s.ports = p);
    }

    /// Whether the radio may transmit, for a page's modems (marked receive only, or cleared, since).
    pub fn can_transmit(&self, client: u64, yes: bool) {
        let mut g = self.inner.lock();
        for m in g.modems.iter_mut().filter(|m| m.client == client) {
            m.can_transmit = yes;
            m.said.retain(|s| s.1 != Why::ReceiveOnly);
        }
        if yes {
            return;
        }
        self.drop_waiting(&mut g, |m| m.client == client, |_| true, RECEIVE_ONLY);
        if let Some(o) = g.over.as_mut().filter(|o| o.client == client) {
            o.stopped = Some(RECEIVE_ONLY.into());
            o.air.stop(o.id);
        }
    }

    /// Frames a page's decoder heard: to every program.
    pub fn heard(&self, client: u64, h: &pb::PacketHeard) {
        let port = self.inner.lock().modems.iter().find(|m| m.is(client, h.receiver_id)).map(|m| m.set.port);
        let Some(port) = port else { return };
        for f in h.frames.iter().filter(|f| !f.data.is_empty() && f.data.len() <= MAX_FRAME) {
            self.kiss.to_all(packet::kiss::encode(port, packet::kiss::DATA, &f.data));
        }
    }

    /// Whether a page's decoder's channel is in use.
    pub fn busy(&self, client: u64, receiver: u32, busy: bool, now: Instant) {
        if let Some(m) = self.inner.lock().modems.iter_mut().find(|m| m.is(client, receiver)) {
            m.busy = Some((busy, now));
            if busy && !m.full_duplex {
                // (however short: it may be clear again before it's next looked at)
                m.access.in_use();
            }
        }
    }

    /// The page's own frame, `id` its number for it: said if it can't be (its modem isn't on here).
    pub fn send(&self, client: u64, s: pb::PacketSend, now: Instant) -> Result<(), String> {
        let mut g = self.inner.lock();
        let m = g
            .modems
            .iter_mut()
            .find(|m| m.is(client, s.receiver_id))
            .ok_or("the decoder's modem isn't on at the server")?;
        let refused = if s.id == 0 {
            return Err("a frame needs a number".into());
        } else if s.frame.is_empty() || s.frame.len() > MAX_FRAME {
            Some(format!("a frame has 1 to {MAX_FRAME} bytes"))
        } else if !m.can_transmit {
            Some(RECEIVE_ONLY.into())
        } else if m.waiting.len() >= MAX_WAITING {
            Some(FULL.into())
        } else {
            None
        };
        let f = self.frame(s.id, s.frame, None, now);
        self.queue(m, f, refused.as_deref(), now);
        Ok(())
    }

    fn frame(&self, id: u32, data: Vec<u8>, from: Option<From>, since: Instant) -> Frame {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        Frame { seq, id, data, from, since, secs: None, on_air: false }
    }

    /// `f` among those waiting, or dropped.
    fn queue(&self, m: &mut Modem, f: Frame, refused: Option<&str>, now: Instant) {
        if let Some(r) = refused {
            m.say(&f, State::Dropped, r, now, m.waiting.len(), true);
            return;
        }
        m.report(&f, State::Queued, "", now, m.waiting.len() + 1);
        m.waiting.push_back(f);
    }

    /// What a modem has waiting is dropped, and its transmission stopped.
    pub fn cancel(&self, client: u64, receiver: u32) {
        let mut g = self.inner.lock();
        self.drop_waiting(&mut g, |m| m.is(client, receiver), |_| true, CANCELLED);
        if let Some(o) = &mut g.over
            && (o.client, o.receiver) == (client, receiver)
        {
            o.stopped = Some(CANCELLED.into());
            o.air.stop(o.id);
        }
    }

    /// Drop what waits of `which` modems' frames that `what` says.
    fn drop_waiting(&self, g: &mut Inner, which: impl Fn(&Modem) -> bool, what: impl Fn(&Frame) -> bool, why: &str) {
        let now = Instant::now();
        for m in g.modems.iter_mut().filter(|m| which(m)) {
            let (out, keep): (VecDeque<Frame>, VecDeque<Frame>) =
                std::mem::take(&mut m.waiting).into_iter().partition(&what);
            m.waiting = keep;
            out.iter().for_each(|f| m.report(f, State::Dropped, why, now, m.waiting.len()));
        }
    }

    // From the programs.

    /// A program's data frame for the modem on `port` (`ack`: ACKMODE's two bytes, sent back once it has been sent).
    fn program(&self, from: &Program, port: u8, data: Vec<u8>, ack: Option<[u8; 2]>, now: Instant) {
        if data.is_empty() || data.len() > MAX_FRAME {
            return;
        }
        let mut g = self.inner.lock();
        // (asked with the lock held: switched off meanwhile, `programs` would have been and gone)
        let transmit = self.kiss.transmit();
        let Some(m) = g.modems.iter_mut().find(|m| m.set.port == port) else {
            tracing::debug!("KISS: {} sent a frame for port {port}, which has no modem", from.addr);
            return;
        };
        let why = if !transmit {
            Some((Why::Off, PROGRAMS_OFF))
        } else if !m.can_transmit {
            Some((Why::ReceiveOnly, RECEIVE_ONLY))
        } else if m.waiting.len() >= MAX_WAITING {
            Some((Why::Full, FULL))
        } else {
            None
        };
        if let Some((w, _)) = why
            && !m.said.insert((from.conn, w))
        {
            return;
        }
        let from = From { program: from.clone(), ack: ack.map(|a| (port, a)) };
        let f = self.frame(0, data, Some(from), now);
        self.queue(m, f, why.map(|w| w.1), now);
    }

    /// A program has set one of the transmitter's settings (`packet::kiss::TXDELAY` to `FULL_DUPLEX`) on `port`.
    fn ask(&self, from: &Program, port: u8, command: u8, value: u8) {
        let mut g = self.inner.lock();
        let was = g.asked[port as usize][command as usize - 1].replace((from.conn, value));
        if was.is_some_and(|w| w.1 == value) {
            return;
        }
        tracing::info!("KISS: {} set command {command} on port {port} to {value}", from.addr);
        g.settle();
        self.tell_timing(&g);
    }

    fn tell_timing(&self, g: &Inner) {
        use packet::kiss::{FULL_DUPLEX, PERSISTENCE, SLOT_TIME, TXDELAY, TXTAIL};
        let all = g.asked.iter().enumerate().filter(|(_, a)| g.programs && a.iter().any(Option::is_some));
        let timing = all
            .map(|(port, a)| pb::KissTiming {
                port: port as u32,
                txdelay_ms: asked(a, TXDELAY).map(|v| v * 10),
                persist: asked(a, PERSISTENCE),
                slottime_ms: asked(a, SLOT_TIME).map(|v| v * 10),
                txtail_ms: asked(a, TXTAIL).map(|v| v * 10),
                full_duplex: asked(a, FULL_DUPLEX).map(|v| v != 0),
            })
            .collect();
        self.kiss.update(|s| s.timing = timing);
    }

    /// A program has gone, and what it had set with it. What it has waiting still goes out (one that only sends a beacon
    /// connects, sends and goes).
    fn forget(&self, conn: u64) {
        let mut g = self.inner.lock();
        g.modems.iter_mut().for_each(|m| m.said.retain(|s| s.0 != conn));
        g.asked.iter_mut().flatten().for_each(|a| *a = a.filter(|a| a.0 != conn));
        g.settle();
        self.tell_timing(&g);
    }

    /// The programs' switches changed: what they have waiting goes if they may no longer transmit, and what of theirs
    /// is on the air stops.
    fn programs(&self, may: bool) {
        let mut g = self.inner.lock();
        g.modems.iter_mut().for_each(|m| m.said.retain(|s| s.1 != Why::Off));
        g.programs = may;
        g.settle();
        self.tell_timing(&g);
        if may {
            return;
        }
        self.drop_waiting(&mut g, |_| true, |f| f.from.is_some(), PROGRAMS_OFF);
        if let Some(o) = &mut g.over
            && o.frames[o.sent..].iter().any(|f| f.from.is_some())
        {
            o.stopped = Some(PROGRAMS_OFF.into());
            o.air.stop(o.id);
        }
    }

    // The channel and the transmissions.

    /// What takes too long to do with the lock held: a modulator for the next transmission of each modem with frames
    /// waiting, and how long each frame takes to send. One at a time: false when there was nothing to do.
    fn measure(&self) -> bool {
        let new = self.inner.lock().modems.iter().find(|m| m.wants_ready()).map(|m| (m.client, m.receiver, m.set.tx));
        if let Some((client, receiver, set)) = new {
            let out = Outgoing::new(set);
            if let Some(m) = self.inner.lock().modems.iter_mut().find(|m| m.is(client, receiver)) {
                m.ready = Some(out);
            }
            return true;
        }
        let found = self.inner.lock().modems.iter().find_map(|m| {
            m.waiting.iter().find(|f| f.secs.is_none()).map(|f| (f.seq, m.set.tx, f.data.clone(), m.air.clone()))
        });
        let Some((seq, set, data, air)) = found else { return false };
        let limit = air.limit_s() - SPARE_S;
        let secs = stream::seconds(&set, &data).and_then(|s| {
            if s <= limit {
                return Ok(s);
            }
            Err(too_long(s, limit))
        });
        let mut g = self.inner.lock();
        for m in g.modems.iter_mut().filter(|m| m.set.tx == set) {
            let Some(k) = m.waiting.iter().position(|f| f.seq == seq) else { continue };
            match &secs {
                Ok(s) => m.waiting[k].secs = Some(*s),
                Err(e) => {
                    let f = m.waiting.remove(k).unwrap();
                    m.report(&f, State::Dropped, e, Instant::now(), m.waiting.len());
                }
            }
        }
        true
    }

    /// Time has come to `now`: what the transmission has done, and whether a modem may start one.
    fn step(&self, now: Instant) {
        let mut g = self.inner.lock();
        let i = &mut *g;
        self.follow(i, now);
        for m in i.modems.iter_mut() {
            while m.waiting.front().is_some_and(|f| now.saturating_duration_since(f.since) >= MAX_WAIT) {
                let f = m.waiting.pop_front().unwrap();
                let why = m.air.busy().unwrap_or_else(|| "the channel in use".into());
                let s = MAX_WAIT.as_secs() / 60;
                m.report(&f, State::Dropped, &format!("waited {s} minutes ({why})"), now, m.waiting.len());
            }
            if m.waiting.len() < MAX_WAITING / 2 {
                m.said.retain(|s| s.1 != Why::Full);
            }
        }
        let Inner { modems, over, .. } = i;
        for m in modems.iter_mut() {
            if over.is_some() || m.air.busy().is_some() {
                m.access.hold();
                continue;
            }
            // (nothing said of the channel for a while: the page is asleep or its link is down; nothing sent blind)
            // (full duplex: whether it's in use is no matter, but the page must still be there)
            let in_use =
                m.busy.is_none_or(|(b, at)| b && !m.full_duplex || now.saturating_duration_since(at) >= access::STALE);
            if m.access.step(now, in_use, &mut || (self.draw)()) && !m.waiting.is_empty() && m.can_transmit {
                *over = Self::begin(m, now);
            }
        }
    }

    /// A transmission of what `m` has waiting, as much as fits in one.
    fn begin(m: &mut Modem, now: Instant) -> Option<Over> {
        let limit_s = m.air.limit_s() - SPARE_S;
        // (not measured yet, or no modulator: a moment; it goes at the next chance)
        m.waiting.front()?.secs?;
        let mut out = m.ready.take_if(|o| *o.settings() == m.set.tx)?;
        let mut frames = Vec::new();
        Self::join(m, &mut out, &mut frames, limit_s, now);
        if frames.is_empty() {
            return None;
        }
        let plan = stream::plan(&m.set.tx, m.set.emission);
        let id = crate::data::next_id();
        let stream = Arc::new(Mutex::new(out));
        let pull: Arc<Mutex<dyn DataStream>> = stream.clone();
        let req = DataReq {
            id,
            audio: Arc::default(),
            at: stream::soon(now),
            freq_hz: m.set.freq_hz,
            emission: m.set.emission,
            low_hz: plan.low_hz,
            high_hz: plan.high_hz,
            level_db: m.set.level_db,
            label: if m.set.source.is_empty() { "Packet".into() } else { m.set.source.clone() },
            mode: "Packet".into(),
            text: String::new(),
            stream: Some(Stream(pull)),
            envelope: plan.envelope,
        };
        match m.air.send(&m.user, req) {
            Ok(events) => Some(Over {
                id,
                client: m.client,
                receiver: m.receiver,
                set: m.set.clone(),
                air: m.air.clone(),
                stream,
                events,
                frames,
                keyed: false,
                sent: 0,
                limit_s,
                stopped: None,
                asked: now,
            }),
            Err(e) => {
                frames.iter().for_each(|f| m.report(f, State::Dropped, &e, now, m.waiting.len()));
                None
            }
        }
    }

    /// Frames waiting put in `out`, in order, while they fit.
    fn join(m: &mut Modem, out: &mut Outgoing, frames: &mut Vec<Frame>, limit_s: f64, now: Instant) {
        while let Some((secs, seq)) = m.waiting.front().and_then(|f| f.secs.map(|s| (s, f.seq))) {
            let first = frames.is_empty();
            if !first && out.length_s() + secs - stream::shared_s(&m.set.tx) > limit_s {
                break;
            }
            let mut f = m.waiting.pop_front().unwrap();
            debug_assert_eq!(f.seq, seq);
            if secs > limit_s {
                // (it fitted when it was measured: the time-out is shorter since)
                m.report(&f, State::Dropped, &too_long(secs, limit_s), now, m.waiting.len());
                continue;
            }
            match out.push(&f.data, secs) {
                Ok(()) => {
                    f.on_air = false;
                    frames.push(f);
                }
                Err(e) => m.report(&f, State::Dropped, &e, now, m.waiting.len()),
            }
        }
    }

    /// The transmission in hand: its changes, what of it is on the air, and what joins it.
    fn follow(&self, i: &mut Inner, now: Instant) {
        let Inner { modems, over, .. } = i;
        let Some(o) = over else { return };
        let mut m = modems.iter_mut().find(|m| m.is(o.client, o.receiver));
        let mut end = None;
        loop {
            match o.events.try_recv() {
                Ok(s) if s.id != o.id => {}
                Ok(s) => match s.state {
                    DataState::Queued => {}
                    DataState::Armed => o.keyed = true,
                    DataState::OnAir => {
                        o.keyed = true;
                        Self::on_air(o, m.as_deref(), 0, s.start.unwrap_or(now));
                    }
                    _ => {
                        end = Some((s.state, s.reason));
                        break;
                    }
                },
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    end = Some((DataState::Failed, "the radio has gone".into()));
                    break;
                }
            }
        }
        // (its end never came: nothing may wait for it for ever)
        if end.is_none() && now.saturating_duration_since(o.asked).as_secs_f64() > o.limit_s + 60.0 {
            o.air.stop(o.id);
            end = Some((DataState::Failed, "its end never came".into()));
        }
        let Some((state, reason)) = end else {
            if o.frames.first().is_some_and(|f| f.on_air) {
                let gone = o.stream.lock().gone().min(o.frames.len());
                Self::sent(o, m.as_deref(), gone, now);
                Self::on_air(o, m.as_deref(), gone, now);
            }
            if let Some(m) = m.as_deref_mut().filter(|_| o.stopped.is_none()) {
                let mut s = o.stream.lock();
                if s.open() && m.set.same_signal(&o.set) {
                    Self::join(m, &mut s, &mut o.frames, o.limit_s, now);
                }
            }
            return;
        };
        let mut o = over.take().unwrap();
        let never = !o.keyed && o.stopped.is_none();
        let wait =
            [engine::tx::DATA_BUSY, engine::tx::DATA_OTHER, engine::tx::DATA_REPLACED, engine::tx::DATA_OPERATOR];
        let gone = {
            let s = o.stream.lock();
            if state == DataState::Done { s.made() } else { s.gone() }
        };
        // (one that was kept off the air never sent any)
        let gone = if o.keyed { gone.min(o.frames.len()) } else { 0 };
        Self::sent(&mut o, m.as_deref(), gone, now);
        let left: Vec<Frame> = o.frames.drain(gone.min(o.frames.len())..).collect();
        // Its acknowledgements, now that the channel is free for the answer (as the original sends them; there, not
        // after an ARDOP or a G3RUH transmission: an oversight, its own comment says they should be).
        for f in &o.frames {
            if let Some(From { program, ack: Some((port, bytes)) }) = &f.from {
                let _ = program.reply.try_send(Arc::new(packet::kiss::encode(*port, packet::kiss::ACKMODE, bytes)));
            }
        }
        if left.is_empty() {
            return;
        }
        let Some(m) = m else { return };
        if o.stopped.is_none() && (state == DataState::Done || never && wait.contains(&reason.as_str())) {
            // Not got to (something else had the transmitter first, or they came as it ended): first in the next.
            for mut f in left.into_iter().rev() {
                f.on_air = false;
                m.waiting.push_front(f);
            }
            return;
        }
        let why = o.stopped.unwrap_or(reason);
        left.iter().for_each(|f| m.report(f, State::Dropped, &why, now, m.waiting.len()));
    }

    /// Frame `k` of the transmission has started on the air.
    fn on_air(o: &mut Over, m: Option<&Modem>, k: usize, at: Instant) {
        let left = o.frames.len().saturating_sub(k + 1);
        let Some(f) = o.frames.get_mut(k).filter(|f| !f.on_air) else { return };
        f.on_air = true;
        if let Some(m) = m {
            m.report(f, State::OnAir, "", at, m.waiting.len() + left);
        }
    }

    /// The first `n` frames of the transmission are off the air.
    fn sent(o: &mut Over, m: Option<&Modem>, n: usize, now: Instant) {
        while o.sent < n {
            Self::on_air(o, m, o.sent, now);
            let left = o.frames.len() - o.sent - 1;
            if let Some(m) = m {
                m.report(&o.frames[o.sent], State::Sent, "", now, m.waiting.len() + left);
            }
            o.sent += 1;
        }
    }

    fn idle_now(&self) -> bool {
        let g = self.inner.lock();
        g.modems.is_empty() && g.over.is_none()
    }
}

fn too_long(secs: f64, limit_s: f64) -> String {
    format!("it takes {secs:.0} s to send, over the transmit time-out ({:.0} s)", limit_s + SPARE_S)
}

const RECEIVE_ONLY: &str = "this radio is receive only";
const PROGRAMS_OFF: &str = "programs may not transmit (KISS transmit is off)";
const FULL: &str = "too many frames waiting";
const CANCELLED: &str = "cancelled";

/// The radio's packet run until the server stops: looked at every 10 ms while it has a modem.
async fn run(p: std::sync::Weak<Packet>, mut stopping: watch::Receiver<bool>) {
    let mut t = tokio::time::interval(TICK);
    t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let Some(me) = p.upgrade() else { return };
        if me.idle_now() {
            tokio::select! {
                _ = me.wake.notified() => {}
                _ = stopping.changed() => return,
            }
        }
        me.step(Instant::now());
        // (on a thread of its own: it makes the frames' whole signals)
        let todo = me.inner.lock().modems.iter().any(Modem::wants_measure);
        if todo && !me.measuring.swap(true, Ordering::AcqRel) {
            let me = me.clone();
            tokio::task::spawn_blocking(move || {
                while me.measure() {}
                me.measuring.store(false, Ordering::Release);
            });
        }
        drop(me);
        tokio::select! {
            _ = t.tick() => {}
            _ = stopping.changed() => return,
        }
    }
}

#[cfg(test)]
mod tests;
