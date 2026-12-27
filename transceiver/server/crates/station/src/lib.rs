//! Radios, users and ownership (plans/transceiver-server-core.md section 3).
//!
//! The station knows every HL2 it has been told about or has found: configured addresses, radios saved in the
//! config file (by MAC), and discovery. A user takes a radio, which starts its engine; every client of that user
//! shares it; a second user can take a different radio, never the same one. When a user's last client goes, the
//! radio is kept for a grace period (60 s), then released. A radio streaming to some other program is never taken.
//! A user may steal a radio another holds: the holder's transmitter is taken off the air and its engine stopped, its
//! clients are told who took it, and the radio starts again for the thief.

pub mod activation;
pub mod adif;
pub mod backup;
pub mod bookmarks;
pub mod cabrillo;
mod config;
pub mod confirm;
pub mod cty;
pub mod db;
pub mod logbook;
pub mod logedit;
pub mod logfilter;
pub mod lotw;
pub mod refdir;
pub mod sweeps;
pub mod transcripts;
pub mod upload;
pub mod visits;

pub use config::{Config, DivPairing, RadioConfig, RxGainCfg, div_wiring_ok, legacy_path};
pub use db::{Db, now_ms};

use engine::Engine;
use hl2::proto::Reply;
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::broadcast;

pub type Mac = [u8; 6];

const GRACE: Duration = Duration::from_secs(60);
/// A steal waits this long for the holder's transmitter to go off the air (still keyed then: the shutdown cuts it),
/// and for its stream to end; then pauses (the old engine's command thread lets go within 250 ms).
const STEAL_UNKEY: Duration = Duration::from_millis(500);
const STEAL_STOP: Duration = Duration::from_secs(2);
const STEAL_SETTLE: Duration = Duration::from_millis(300);
const SCAN_WAIT: Duration = Duration::from_millis(1200);

pub fn mac_string(m: &Mac) -> String {
    m.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

pub fn parse_mac(s: &str) -> Option<Mac> {
    let v: Vec<u8> = s.split([':', '-']).filter_map(|p| u8::from_str_radix(p, 16).ok()).collect();
    v.try_into().ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Availability {
    Available,
    /// Taken by a user of this server.
    InUse,
    /// Streaming to another program.
    BusyElsewhere,
    /// Known but not answering.
    Offline,
    /// Answers, but can't be used: why.
    Unsuitable(String),
    Starting,
}

#[derive(Clone, Debug)]
pub struct Holder {
    pub user: String,
    pub since: SystemTime,
    pub clients: usize,
}

/// A radio held, and by whom (`Station::held`).
#[derive(Clone)]
pub struct Held {
    pub id: u32,
    pub mac: String,
    pub name: String,
    pub user: String,
    pub engine: Arc<Engine>,
}

#[derive(Clone, Debug)]
pub struct RadioEntry {
    pub id: u32,
    pub mac: Mac,
    pub name: String,
    pub address: Option<Ipv4Addr>,
    pub gateware: Option<(u8, u8)>,
    pub ddcs: u8,
    pub can_transmit: bool,
    /// Its gateware can transmit (whatever its settings say).
    pub gateware_transmits: bool,
    pub receive_only: bool,
    /// Marked receive only in its settings (the radio may otherwise be able to).
    pub marked_receive_only: bool,
    pub availability: Availability,
    pub holder: Option<Holder>,
    /// Held as the diversity partner of this radio (by the same holder), or as a receiver radio beside it.
    pub partner_of: Option<u32>,
    /// Held beside that radio for diversity (its receive filters follow that radio's).
    pub for_diversity: bool,
    /// Sessions with receivers on it, held beside that radio.
    pub receiver_holds: usize,
    pub last_seen: Option<SystemTime>,
    pub saved: bool,
    /// The configured clock reference: CL1's input and CL2's output.
    pub clock_in: hl2::clock::RefIn,
    pub clock_out: hl2::clock::RefOut,
    /// The TX config's IARU region and country, and the segments TX is allowed in (Hz) from them.
    pub region: u8,
    pub country: String,
    pub tx_bands: Vec<(f64, f64)>,
    /// Calibration: frequency (ppb) and the S-meter's trim (dB).
    pub freq_ppb: f64,
    pub level_trim_db: f32,
    /// A linear amplifier after it: on, its gain (dB), its rated output (W; 0 not given).
    pub amp_on: bool,
    pub amp_gain_db: f32,
    pub amp_rated_w: f32,
    /// A linear amplifier with a link on a serial port (None: none).
    pub amp_link: Option<engine::amp::Config>,
    /// Its antenna, as described in its settings ("" none).
    pub antenna: String,
    /// The OC pins: the filter board and its receive filters, each band's own pins.
    pub filter_board: engine::FilterBoard,
    pub oc: engine::oc::OcConfig,
    pub transverters: Vec<engine::oc::Transverter>,
    pub power_cal: std::collections::BTreeMap<String, engine::tx::BandCal>,
    /// The whole TX config (its limits: power, SWR, time-outs, temperatures).
    pub tx: engine::TxConfig,
    /// Another radio answers with the same MAC address, from here.
    pub twin: Option<Ipv4Addr>,
    /// Something is kept for it (a name, a marking, ...), used yet or not (`saved`: used).
    pub has_settings: bool,
    /// Removed: listed while it answers, to add back.
    pub removed: bool,
}

#[derive(Clone, Debug)]
pub enum StationEvent {
    /// The list changed: push it to everyone.
    Changed,
    /// A user lost a radio (released elsewhere, grace expired, radio lost).
    Unbound { radio: u32, user: String, reason: UnbindReason },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnbindReason {
    Released,
    Switched,
    RadioLost,
    ServerStopping,
    /// Another user took it (`steal`): who.
    Stolen(String),
}

/// What a steal asks of the engine it takes a radio from (a trait, so the order can be tested without a radio).
pub trait Quiet {
    /// Stop whatever is on the air: PTT, tune, CW, a data transmission, the tuner.
    fn unkey(&self);
    /// Anything still on the air (as the transmitter last reported).
    fn on_air(&self) -> bool;
    /// The TX cut, then the stream.
    fn shutdown(&self);
    /// The stream has ended.
    fn stopped(&self) -> bool;
}

impl Quiet for Engine {
    fn unkey(&self) {
        use engine::TxCmd;
        for c in [
            TxCmd::SweepStop,
            TxCmd::Ptt(false),
            TxCmd::Tune(false),
            TxCmd::CwStop,
            TxCmd::Atu(false),
            TxCmd::DataCancel { id: 0, now: true },
        ] {
            let _ = self.tx.cmd.send(c);
        }
    }
    fn on_air(&self) -> bool {
        let s = self.tx.status.lock();
        s.keyed || s.ptt || s.tune
    }
    fn shutdown(&self) {
        Engine::shutdown(self);
    }
    fn stopped(&self) -> bool {
        self.is_stopped()
    }
}

/// Whether `done` came true within `limit` (asked every 10 ms).
fn wait_until(limit: Duration, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A stolen radio off the air, then stopped: its transmitter unkeyed and waited for (`STEAL_UNKEY`; still keyed
/// then, the shutdown cuts it), then the engine shut down and its stream's end waited for. Whether it unkeyed in time.
fn quieten<E: Quiet>(e: &E) -> bool {
    e.unkey();
    let quiet = wait_until(STEAL_UNKEY, || !e.on_air());
    e.shutdown();
    if !wait_until(STEAL_STOP, || e.stopped()) {
        tracing::warn!(
            "a stolen radio's stream hadn't ended after {} s: starting it again anyway",
            STEAL_STOP.as_secs()
        );
    }
    std::thread::sleep(STEAL_SETTLE);
    quiet
}

#[derive(Debug)]
pub enum TakeError {
    NotFound,
    InUseBy(String),
    BusyElsewhere,
    Offline,
    Unsuitable(String),
    Busy,
    Start(String),
}

impl std::fmt::Display for TakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TakeError::NotFound => write!(f, "no such radio"),
            TakeError::InUseBy(u) => write!(f, "in use by {u}"),
            TakeError::BusyElsewhere => write!(f, "the radio is streaming to another program"),
            TakeError::Offline => write!(f, "the radio isn't answering"),
            TakeError::Unsuitable(w) => write!(f, "{w}"),
            TakeError::Busy => write!(f, "the radio is starting or stopping"),
            TakeError::Start(e) => write!(f, "couldn't start the radio: {e}"),
        }
    }
}

struct Lease<E = Engine> {
    user: String,
    since: SystemTime,
    clients: BTreeSet<u64>,
    grace_until: Option<Instant>,
    engine: Arc<E>,
    /// Held beside the user's radio with this id: receive only, no clients of its own (pages attach to that radio),
    /// and released with it. As its diversity partner (`div`), and as the radio of receivers (`holders`: the
    /// sessions with one on it): let go once neither uses it.
    partner_of: Option<u32>,
    div: bool,
    holders: BTreeSet<u64>,
    /// Tuned with this radio's frequency calibration: the one it's beside, when the two share a clock as wired (on
    /// one clock the two must turn alike); else its own.
    tuned_by: Option<u32>,
    /// As a diversity partner, the radio whose receive filters it follows: the one it's beside, or another held
    /// beside that one (the partner of a receiver there).
    follows: Option<u32>,
}

impl<E> Lease<E> {
    /// Diversity no longer uses this hold beside a radio: whether it's to be let go (no session's receivers on it),
    /// and whether its receive filters go back to its own (it was following the other radio's).
    fn drop_div(&mut self) -> (bool, bool) {
        let was = std::mem::replace(&mut self.div, false);
        (self.holders.is_empty(), was && !self.holders.is_empty())
    }

    /// Session `client`'s receivers no longer use this hold: whether it's to be let go (nor diversity, nor another).
    fn drop_holder(&mut self, client: u64) -> bool {
        self.holders.remove(&client);
        !self.div && self.holders.is_empty()
    }

    /// `user`'s hold on a radio just started, with its first client.
    fn new(user: &str, client: u64, engine: Arc<E>) -> Lease<E> {
        Lease {
            user: user.to_string(),
            since: SystemTime::now(),
            clients: [client].into(),
            grace_until: None,
            engine,
            partner_of: None,
            div: false,
            holders: BTreeSet::new(),
            tuned_by: None,
            follows: None,
        }
    }

    /// `user`'s hold on a radio as the diversity partner of radio `of`.
    #[cfg(test)]
    fn partner(user: &str, of: u32, engine: Arc<E>) -> Lease<E> {
        Lease::beside(user, of, engine, true, None, Some(of))
    }

    /// `user`'s hold on a radio beside radio `of`: for diversity, or for a session's receivers (`holder`).
    fn beside(user: &str, of: u32, engine: Arc<E>, div: bool, holder: Option<u64>, tuned_by: Option<u32>) -> Lease<E> {
        Lease {
            user: user.to_string(),
            since: SystemTime::now(),
            clients: BTreeSet::new(),
            grace_until: None,
            engine,
            partner_of: Some(of),
            div,
            holders: holder.into_iter().collect(),
            tuned_by,
            follows: Some(of),
        }
    }
}

struct Record<E = Engine> {
    id: u32,
    mac: Mac,
    name: Option<String>,
    address: Option<Ipv4Addr>,
    reply: Option<Reply>,
    last_seen: Option<SystemTime>,
    /// Answered the last scan (or is ours and streaming).
    answering: bool,
    saved: bool,
    receive_only: bool,
    /// Removed (its settings forgotten): listed while it answers, never taken, not saved again until added back.
    removed: bool,
    lease: Option<Lease<E>>,
    starting: bool,
    /// Its gateware is being updated, or its MAC address changed (`readdressing`): not taken, not scanned.
    flashing: bool,
    readdressing: bool,
    /// Another radio answered the last scan with the same MAC address, from here.
    twin: Option<Ipv4Addr>,
}

impl<E> Record<E> {
    /// A steal's first step: the lease taken from its holder for `by`, the radio marked starting (no one else takes
    /// it meanwhile). None: no one else holds it (an ordinary take).
    fn seize(&mut self, by: &str) -> Result<Option<Lease<E>>, TakeError> {
        if !self.lease.as_ref().is_some_and(|l| l.user != by) {
            return Ok(None);
        }
        if self.address.is_none() {
            return Err(TakeError::Offline);
        }
        self.starting = true;
        Ok(self.lease.take())
    }

    fn unsuitable(&self) -> Option<String> {
        let r = self.reply.as_ref()?;
        if r.radio_id != 6 {
            return Some(format!("not a Hermes-Lite (radio id {})", r.radio_id));
        }
        if !r.is_kiwi_offload() {
            return Some(format!(
                "stock gateware {}.{}: flash the transmit gateware (Radios: Gateware)",
                r.gateware_major, r.gateware_minor
            ));
        }
        if r.receivers != 10 {
            return Some(format!(
                "{}-DDC receive-only gateware: flash the transmit gateware (Radios: Gateware)",
                r.receivers
            ));
        }
        None
    }

    fn availability(&self) -> Availability {
        if self.readdressing {
            Availability::Unsuitable("its MAC address is being changed".into())
        } else if self.flashing {
            Availability::Unsuitable("its gateware is being updated".into())
        } else if self.starting {
            Availability::Starting
        } else if self.lease.is_some() {
            Availability::InUse
        } else if !self.answering {
            Availability::Offline
        } else if let Some(w) = self.unsuitable() {
            Availability::Unsuitable(w)
        } else if self.reply.as_ref().is_some_and(|r| r.running) {
            Availability::BusyElsewhere
        } else {
            Availability::Available
        }
    }

    fn entry(&self) -> RadioEntry {
        let r = self.reply.as_ref();
        RadioEntry {
            id: self.id,
            mac: self.mac,
            name: self.name.clone().unwrap_or_else(|| format!("HL2 {}", &mac_string(&self.mac)[9..])),
            address: self.address,
            gateware: r.map(|r| (r.gateware_major, r.gateware_minor)),
            ddcs: r.map(|r| r.receivers).unwrap_or(0),
            can_transmit: r.is_some_and(|r| r.can_transmit()) && !self.receive_only,
            gateware_transmits: r.is_some_and(|r| r.can_transmit()),
            receive_only: self.receive_only || !r.is_some_and(|r| r.can_transmit()),
            marked_receive_only: self.receive_only,
            availability: self.availability(),
            holder: self.lease.as_ref().map(|l| Holder {
                user: l.user.clone(),
                since: l.since,
                clients: l.clients.len(),
            }),
            partner_of: self.lease.as_ref().and_then(|l| l.partner_of),
            for_diversity: self.lease.as_ref().is_some_and(|l| l.div),
            receiver_holds: self.lease.as_ref().map_or(0, |l| l.holders.len()),
            last_seen: self.last_seen,
            saved: self.saved,
            clock_in: Default::default(),
            clock_out: Default::default(),
            region: 1,
            country: String::new(),
            tx_bands: vec![],
            freq_ppb: 0.0,
            level_trim_db: 0.0,
            amp_on: false,
            amp_gain_db: 0.0,
            amp_rated_w: 0.0,
            amp_link: None,
            antenna: String::new(),
            filter_board: Default::default(),
            oc: Default::default(),
            transverters: Vec::new(),
            power_cal: Default::default(),
            tx: Default::default(),
            removed: self.removed,
            twin: self.twin,
            has_settings: self.saved,
        }
    }
}

/// The radio `user` holds as their own (not as a diversity partner): where their pages attach.
fn own_of<E>(records: &[Record<E>], user: &str) -> Option<usize> {
    records.iter().position(|r| r.lease.as_ref().is_some_and(|l| l.user == user && l.partner_of.is_none()))
}

/// The radios `user` holds as radio `of`'s diversity partner.
fn partners_of<E>(records: &[Record<E>], of: u32, user: &str) -> Vec<u32> {
    records
        .iter()
        .filter(|r| r.lease.as_ref().is_some_and(|l| l.user == user && l.partner_of == Some(of)))
        .map(|r| r.id)
        .collect()
}

/// Partners whose radio their user no longer holds as their own (released, stolen, switched): to be let go.
fn orphans<E>(records: &[Record<E>]) -> Vec<u32> {
    records
        .iter()
        .filter(|r| {
            r.lease.as_ref().is_some_and(|l| {
                l.partner_of.is_some_and(|of| {
                    !records.iter().any(|o| {
                        o.id == of && o.lease.as_ref().is_some_and(|ol| ol.user == l.user && ol.partner_of.is_none())
                    })
                })
            })
        })
        .map(|r| r.id)
        .collect()
}

/// Whether radio `b` shares radio `a`'s clock as the operator wired them (a diversity pairing with its wiring, not
/// "none"): it then tunes with `a`'s frequency calibration.
fn clock_linked<E>(config: &config::Config, a_mac: &Mac, b: u32, records: &[Record<E>]) -> bool {
    let Some(b_mac) = records.iter().find(|r| r.id == b).map(|r| r.mac) else { return false };
    let (a, b) = (mac_string(a_mac), mac_string(&b_mac));
    config.div_pairs().iter().any(|(x, y, w)| ((*x == a && *y == b) || (*x == b && *y == a)) && w != "none")
}

/// What a diversity partner of radio `a` follows for its receive filters: `a`'s transmitter's status (its receive
/// code) and its filter board. None while `a` isn't running.
fn follow_of(st: &State, a: u32) -> Option<(Arc<parking_lot::Mutex<engine::TxStatus>>, engine::FilterBoard)> {
    let r = st.records.iter().find(|r| r.id == a)?;
    let l = r.lease.as_ref()?;
    Some((l.engine.tx.status.clone(), st.config.tx_config(&r.mac).filter_board))
}

/// The running engines a change to radio `id`'s calibration reaches, with the frequency calibration (ppm) and S-meter
/// trim each should run with (`cal`: a radio's own, as kept). A diversity partner tunes by the frequency calibration
/// of the radio it partners (on one clock the two must turn alike) and keeps its own trim: so a change to the radio
/// reaches its partner too, and a change to a partner's own leaves its tuning as it was.
fn cal_targets<E>(records: &[Record<E>], id: u32, cal: impl Fn(u32) -> Option<(f64, f32)>) -> Vec<(Arc<E>, f64, f32)> {
    let mut out = Vec::new();
    for r in records {
        let Some(l) = r.lease.as_ref() else { continue };
        let tuned_by = l.tuned_by.unwrap_or(r.id);
        if r.id != id && tuned_by != id {
            continue;
        }
        if let (Some((ppm, _)), Some((_, trim))) = (cal(tuned_by), cal(r.id)) {
            out.push((l.engine.clone(), ppm, trim));
        }
    }
    out
}

/// A radio about to have its gateware updated.
#[derive(Debug, Clone)]
pub struct FlashTarget {
    pub ip: Ipv4Addr,
    pub mac: Mac,
    pub board: Option<u8>,
    pub clock_dependents: Vec<String>,
}

struct State {
    records: Vec<Record>,
    next_id: u32,
    config: Config,
    scanning: bool,
    /// Why each user's hold on each radio last ended (radio, user): a client that missed the event asks.
    ended: std::collections::BTreeMap<(u32, String), UnbindReason>,
}

pub struct Station {
    state: Mutex<State>,
    events: broadcast::Sender<StationEvent>,
    engine_opts: engine::Options,
    /// Addresses given on the command line: probed by unicast at every scan.
    configured: Vec<Ipv4Addr>,
    db: Arc<Db>,
    /// Told of a radio's new MAC address (from, to): what else holds it in memory.
    on_move: Mutex<Option<MacMoved>>,
}

type MacMoved = Box<dyn Fn(&str, &str) + Send + Sync>;

impl Station {
    /// `db`: where the station's settings are kept (`legacy`: an old config file, imported into a new one).
    pub fn new(
        db: Arc<Db>,
        legacy: Option<PathBuf>,
        configured: Vec<Ipv4Addr>,
        engine_opts: engine::Options,
    ) -> Arc<Station> {
        let config = Config::open(db.clone(), legacy);
        let mut st = State { records: Vec::new(), next_id: 1, config, scanning: false, ended: Default::default() };
        for rc in st.config.radios.clone() {
            let Some(mac) = parse_mac(&rc.mac) else {
                tracing::warn!("config: bad MAC {:?}", rc.mac);
                continue;
            };
            let id = st.next_id;
            st.next_id += 1;
            st.records.push(Record {
                id,
                mac,
                name: rc.name.clone(),
                address: rc.address,
                reply: None,
                last_seen: None,
                answering: false,
                saved: true,
                receive_only: rc.receive_only,
                removed: false,
                lease: None,
                starting: false,
                flashing: false,
                readdressing: false,
                twin: None,
            });
        }
        let (events, _) = broadcast::channel(64);
        Arc::new(Station { state: Mutex::new(st), events, engine_opts, configured, db, on_move: Mutex::new(None) })
    }

    /// The server's database (the saved sessions are kept there too).
    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    pub fn subscribe(&self) -> broadcast::Receiver<StationEvent> {
        self.events.subscribe()
    }

    pub fn scanning(&self) -> bool {
        self.state.lock().scanning
    }

    /// Every radio, as anyone may see it.
    /// The remote-access token from the config file, if one is set (and not blank).
    pub fn access_token(&self) -> Option<String> {
        self.state.lock().config.access.token.clone().filter(|t| !t.trim().is_empty())
    }

    pub fn radios(&self) -> Vec<RadioEntry> {
        let st = self.state.lock();
        st.records
            .iter()
            .map(|r| {
                let mut e = r.entry();
                e.has_settings |= st.config.knows(&r.mac);
                (e.clock_in, e.clock_out) = st.config.clock(&r.mac);
                (e.freq_ppb, e.level_trim_db) = st.config.calibration(&r.mac);
                (e.amp_on, e.amp_gain_db, e.amp_rated_w) = st.config.amp(&r.mac);
                e.amp_link = st.config.amp_link(&r.mac);
                e.antenna = st.config.antenna(&r.mac);
                let tx = st.config.tx_config(&r.mac);
                e.tx_bands = engine::bands::bands(tx.region)
                    .iter()
                    .chain(engine::bands::national(&tx.country))
                    .copied()
                    .collect();
                e.tx_bands.sort_by(|a, b| a.0.total_cmp(&b.0));
                e.tx = tx.clone();
                (e.region, e.country) = (tx.region, tx.country);
                (e.filter_board, e.oc, e.transverters, e.power_cal) =
                    (tx.filter_board, tx.oc, tx.transverters, tx.power_cal);
                e
            })
            .collect()
    }

    /// Discovery: broadcast on every interface, unicast to configured and saved addresses. Blocks ~1.2 s.
    pub fn scan(&self) {
        let mut targets = vec![Ipv4Addr::BROADCAST];
        if let Ok(ifs) = if_addrs::get_if_addrs() {
            for i in ifs {
                if let if_addrs::IfAddr::V4(v4) = i.addr
                    && !v4.ip.is_loopback()
                    && let Some(b) = v4.broadcast
                {
                    targets.push(b);
                }
            }
        }
        {
            let mut st = self.state.lock();
            // (one at a time: a scan asked for while one runs is that one; none while a radio's gateware is being
            // updated: nothing else is sent to it then)
            if st.scanning || st.records.iter().any(|r| r.flashing) {
                return;
            }
            st.scanning = true;
            targets.extend(self.configured.iter().cloned());
            targets.extend(st.records.iter().filter_map(|r| r.address));
        }
        targets.sort();
        targets.dedup();
        let _ = self.events.send(StationEvent::Changed);
        let found = hl2::io::discover_many(&targets, SCAN_WAIT).unwrap_or_else(|e| {
            tracing::warn!("discovery: {e}");
            Vec::new()
        });
        self.settle_moves(&found);
        let mut st = self.state.lock();
        st.scanning = false;
        let now = SystemTime::now();
        for r in st.records.iter_mut() {
            r.twin = None;
            // A radio of ours that is streaming may not answer discovery: it is answering for our purposes.
            if r.lease.is_none() {
                r.answering = false;
            }
        }
        // (an HPSDR server, this one's own included, isn't a radio)
        for f in found.into_iter().filter(|f| !f.reply.is_server()) {
            let idx = match st.records.iter().position(|r| r.mac == f.reply.mac) {
                Some(i) => i,
                None => {
                    let id = st.next_id;
                    st.next_id += 1;
                    let receive_only = st.config.receive_only(&f.reply.mac);
                    let removed = st.config.is_removed(&f.reply.mac);
                    st.records.push(Record {
                        id,
                        mac: f.reply.mac,
                        name: None,
                        address: None,
                        reply: None,
                        last_seen: None,
                        answering: false,
                        saved: false,
                        receive_only,
                        removed,
                        lease: None,
                        starting: false,
                        flashing: false,
                        readdressing: false,
                        twin: None,
                    });
                    tracing::info!("found radio {} at {}", mac_string(&f.reply.mac), f.ip);
                    st.records.len() - 1
                }
            };
            let r = &mut st.records[idx];
            if r.address.is_some_and(|a| a != f.ip) {
                tracing::info!("radio {} moved from {} to {}", mac_string(&r.mac), r.address.unwrap(), f.ip);
            }
            r.address = Some(f.ip);
            if r.lease.is_none() {
                r.reply = Some(f.reply);
            }
            r.answering = true;
            r.last_seen = Some(now);
            r.twin = f.twin;
            if let Some(t) = f.twin {
                tracing::warn!("two radios answer as {}: at {} and {t}", mac_string(&r.mac), f.ip);
            }
        }
        // A removed radio is listed only while it answers.
        st.records.retain(|r| !(r.removed && !r.answering));
        drop(st);
        let _ = self.events.send(StationEvent::Changed);
    }

    /// The radio this user holds, attaching a client to it.
    pub fn attach(&self, user: &str, client: u64) -> Option<(u32, Arc<Engine>)> {
        let mut st = self.state.lock();
        let i = own_of(&st.records, user)?;
        let r = &mut st.records[i];
        let l = r.lease.as_mut().unwrap();
        if l.clients.insert(client) {
            tracing::info!("radio {}: client {client} on ({} now)", r.id, l.clients.len());
        }
        l.grace_until = None;
        Some((r.id, l.engine.clone()))
    }

    /// The radios held now: id, MAC (as text), name, holder (the session's user) and engine.
    pub fn held(&self) -> Vec<Held> {
        let st = self.state.lock();
        st.records
            .iter()
            .filter_map(|r| {
                let l = r.lease.as_ref()?;
                Some(Held {
                    id: r.id,
                    mac: mac_string(&r.mac),
                    name: r.name.clone().unwrap_or_else(|| mac_string(&r.mac)),
                    user: l.user.clone(),
                    engine: l.engine.clone(),
                })
            })
            .collect()
    }

    /// Whether `user` still holds radio `id` with this engine (not released, not taken again since).
    pub fn holds(&self, user: &str, id: u32, engine: &Arc<Engine>) -> bool {
        self.state
            .lock()
            .records
            .iter()
            .any(|r| r.id == id && r.lease.as_ref().is_some_and(|l| l.user == user && Arc::ptr_eq(&l.engine, engine)))
    }

    /// A client went away: the last one of a lease starts its grace period. Announced only if it was attached to
    /// something: a page without a radio detaches at every change it hears of, and announcing those set it off again.
    pub fn detach(&self, client: u64) {
        let mut st = self.state.lock();
        let mut was = false;
        for r in st.records.iter_mut() {
            let Some(l) = r.lease.as_mut() else { continue };
            if !l.clients.remove(&client) {
                continue;
            }
            was = true;
            tracing::info!("radio {}: client {client} off ({} left)", r.id, l.clients.len());
            if l.clients.is_empty() {
                l.grace_until = Some(Instant::now() + GRACE);
                tracing::info!("radio {}: no clients; released in {} s unless one returns", r.id, GRACE.as_secs());
            }
        }
        drop(st);
        if was {
            let _ = self.events.send(StationEvent::Changed);
        }
    }

    /// Take a radio for `user` (releasing any other radio the user holds). Blocks while the engine starts.
    pub fn take(&self, user: &str, client: u64, id: u32) -> Result<Arc<Engine>, TakeError> {
        self.claim(user, client, id, false)
    }

    /// Take a radio for `user` even if another user holds it: that user's transmitter goes off the air and its engine
    /// stops, its clients are unbound (`UnbindReason::Stolen`, naming `user`), then the radio starts again for `user`.
    /// A radio no one else holds is simply taken.
    pub fn steal(&self, user: &str, client: u64, id: u32) -> Result<Arc<Engine>, TakeError> {
        self.claim(user, client, id, true)
    }

    /// Why `user`'s hold on radio `id` last ended, if it has.
    pub fn why_unbound(&self, user: &str, id: u32) -> Option<UnbindReason> {
        self.state.lock().ended.get(&(id, user.to_string())).cloned()
    }

    fn claim(&self, user: &str, client: u64, id: u32, steal: bool) -> Result<Arc<Engine>, TakeError> {
        // (this user's diversity partner, taken as the radio itself: the partnership ends first)
        let partner = self
            .state
            .lock()
            .records
            .iter()
            .any(|r| r.id == id && r.lease.as_ref().is_some_and(|l| l.user == user && l.partner_of.is_some()));
        if partner {
            self.release_inner(id, UnbindReason::Switched);
        }
        let (ip, receive_only, seized) = {
            let mut st = self.state.lock();
            let r = st.records.iter_mut().find(|r| r.id == id).ok_or(TakeError::NotFound)?;
            let seized = if steal { r.seize(user)? } else { None };
            if seized.is_none() {
                if let Some(l) = r.lease.as_mut() {
                    if l.user == user {
                        if l.clients.insert(client) {
                            tracing::info!("radio {id}: client {client} on, taking it ({} now)", l.clients.len());
                        }
                        l.grace_until = None;
                        return Ok(l.engine.clone());
                    }
                    return Err(TakeError::InUseBy(l.user.clone()));
                }
                if r.removed {
                    return Err(TakeError::Unsuitable("removed: add it back (Radios) to use it".into()));
                }
                match r.availability() {
                    Availability::Available => {}
                    Availability::BusyElsewhere => return Err(TakeError::BusyElsewhere),
                    Availability::Offline => return Err(TakeError::Offline),
                    Availability::Unsuitable(w) => return Err(TakeError::Unsuitable(w)),
                    Availability::Starting => return Err(TakeError::Busy),
                    Availability::InUse => unreachable!(),
                }
            }
            let ip = r.address.ok_or(TakeError::Offline)?;
            r.starting = true;
            let receive_only = r.receive_only;
            if let Some(l) = &seized {
                st.ended.insert((id, l.user.clone()), UnbindReason::Stolen(user.to_string()));
            }
            (ip, receive_only, seized)
        };
        let stolen = seized.is_some();
        if let Some(l) = seized {
            self.hand_over(id, l, user);
        }
        // One radio per user: release the other first.
        let others: Vec<u32> = self
            .state
            .lock()
            .records
            .iter()
            .filter(|r| r.id != id && r.lease.as_ref().is_some_and(|l| l.user == user && l.partner_of.is_none()))
            .map(|r| r.id)
            .collect();
        for o in others {
            self.release_inner(o, UnbindReason::Switched);
        }
        let _ = self.events.send(StationEvent::Changed);
        let start = || {
            let opts = {
                let st = self.state.lock();
                let mac = st.records.iter().find(|r| r.id == id).map(|r| r.mac).unwrap_or_default();
                st.config.engine_opts(&mac, &self.engine_opts)
            };
            Engine::start(ip, opts)
        };
        let mut started = start();
        // (a stolen radio's stream has only just stopped: its discovery reply may still say streaming for a moment)
        for _ in 0..3 {
            match &started {
                Err(e) if stolen && e.to_string().contains("streaming to another program") => {
                    std::thread::sleep(Duration::from_millis(400));
                    started = start();
                }
                _ => break,
            }
        }
        let mut st = self.state.lock();
        let Some(idx) = st.records.iter().position(|r| r.id == id) else {
            return Err(TakeError::NotFound);
        };
        st.records[idx].starting = false;
        let result = match started {
            Ok(e) => {
                if e.radio.mac != st.records[idx].mac {
                    // Another radio now has this address.
                    e.shutdown();
                    st.records[idx].answering = false;
                    Err(TakeError::Start(format!("{ip} is now {}, not this radio", e.radio.mac_string())))
                } else {
                    let e = Arc::new(e);
                    let txc = st.config.tx_config(&st.records[idx].mac);
                    let _ = e.tx.cmd.send(engine::TxCmd::Config(txc));
                    let r = &mut st.records[idx];
                    r.reply = Some(e.radio.clone());
                    r.answering = true;
                    r.last_seen = Some(SystemTime::now());
                    r.lease = Some(Lease::new(user, client, e.clone()));
                    tracing::info!(
                        "radio {} ({}) taken by {user}{}",
                        r.id,
                        mac_string(&r.mac),
                        if receive_only { "; receive only" } else { "" }
                    );
                    if !r.saved {
                        r.saved = true;
                    }
                    let (mac, name, addr) = (r.mac, r.name.clone(), r.address);
                    st.config.remember(&mac, name, addr);
                    Ok(e)
                }
            }
            Err(e) => {
                if e.to_string().contains("streaming to another program") {
                    if let Some(rp) = st.records[idx].reply.as_mut() {
                        rp.running = true;
                    }
                    Err(TakeError::BusyElsewhere)
                } else {
                    st.records[idx].answering = false;
                    Err(TakeError::Start(e.to_string()))
                }
            }
        };
        drop(st);
        let _ = self.events.send(StationEvent::Changed);
        result
    }

    /// A radio's RF gain as just set (AGC, or held at `db`): kept, and given to its engine whenever it starts.
    pub fn remember_rx_gain(&self, id: u32, agc: bool, db: i32) {
        let mut st = self.state.lock();
        let Some(mac) = st.records.iter().find(|r| r.id == id).map(|r| r.mac) else { return };
        st.config.set_rx_gain(&mac, config::RxGainCfg { agc, db });
    }

    /// Set a radio's clock reference: saved, and applied at once if the radio is running. A CL2 change is refused
    /// while another running radio takes its clock from CL2 (its CL1 set to 76.8 MHz): it would lose its clock.
    pub fn set_clock(&self, id: u32, ref_in: hl2::clock::RefIn, ref_out: hl2::clock::RefOut) -> Result<(), String> {
        use hl2::clock::{RefIn, RefOut};
        let engine = {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            let (_, old_out) = st.config.clock(&mac);
            if old_out == RefOut::Hl2 && ref_out != RefOut::Hl2 {
                let dependents: Vec<String> = st
                    .records
                    .iter()
                    .filter(|r| r.id != id && r.lease.is_some() && st.config.clock(&r.mac).0 == RefIn::Hl2)
                    .map(|r| r.name.clone().unwrap_or_else(|| format!("radio {}", r.id)))
                    .collect();
                if !dependents.is_empty() {
                    return Err(format!(
                        "{} takes its clock from this radio's CL2: release it or set it to its crystal first",
                        dependents.join(", ")
                    ));
                }
            }
            st.config.set_clock(&mac, ref_in, ref_out);
            st.records[i].lease.as_ref().map(|l| l.engine.clone())
        };
        if let Some(e) = engine {
            e.set_clock(ref_in, ref_out);
        }
        tracing::info!("radio {id}: clock reference set: CL1 {}, CL2 {}", ref_in.name(), ref_out.name());
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// Mark a radio receive only, or not: kept, and at once (every transmitter on it stops and refuses).
    pub fn set_receive_only(&self, id: u32, on: bool) -> Result<(), String> {
        {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            st.config.set_receive_only(&mac, on);
            st.records[i].receive_only = on;
        }
        tracing::info!(
            "radio {id}: {}",
            if on { "marked receive only" } else { "may transmit (receive only cleared)" }
        );
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// Add a radio by address (or add back a removed one): it must answer there. Kept, with its address (asked at
    /// every scan). Blocks up to ~1.2 s. Its id.
    pub fn add(&self, addr: Ipv4Addr) -> Result<u32, String> {
        if addr.is_unspecified() || addr.is_broadcast() || addr.is_multicast() || addr.is_loopback() {
            return Err(format!("{addr}: not a radio's address"));
        }
        let found = hl2::io::discover_many(&[addr], SCAN_WAIT).map_err(|e| format!("asking {addr}: {e}"))?;
        self.settle_moves(&found);
        let f = found.into_iter().find(|f| f.ip == addr).ok_or_else(|| format!("no Hermes-Lite answered at {addr}"))?;
        if f.reply.is_server() {
            return Err(format!("{addr} is an HPSDR server (a program answering for a radio), not a radio"));
        }
        let id = {
            let mut st = self.state.lock();
            let idx = match st.records.iter().position(|r| r.mac == f.reply.mac) {
                Some(i) => i,
                None => {
                    let id = st.next_id;
                    st.next_id += 1;
                    st.records.push(Record {
                        id,
                        mac: f.reply.mac,
                        name: None,
                        address: None,
                        reply: None,
                        last_seen: None,
                        answering: false,
                        saved: false,
                        receive_only: false,
                        removed: false,
                        lease: None,
                        starting: false,
                        flashing: false,
                        readdressing: false,
                        twin: None,
                    });
                    st.records.len() - 1
                }
            };
            let r = &mut st.records[idx];
            r.address = Some(addr);
            if r.lease.is_none() {
                r.reply = Some(f.reply);
            }
            r.answering = true;
            r.last_seen = Some(SystemTime::now());
            r.removed = false;
            r.saved = true;
            let (id, mac, name) = (r.id, r.mac, r.name.clone());
            st.config.remember(&mac, name, Some(addr));
            st.records[idx].receive_only = st.config.receive_only(&mac);
            id
        };
        tracing::info!("radio {id} added at {addr}");
        let _ = self.events.send(StationEvent::Changed);
        Ok(id)
    }

    /// Remove a radio: its settings forgotten, discovery no longer adding it (listed as removed while it answers).
    /// Refused while it's in use.
    pub fn remove(&self, id: u32) -> Result<(), String> {
        {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let r = &st.records[i];
            if let Some(l) = &r.lease {
                return Err(format!("in use by {}: it must be released first", l.user));
            }
            if r.starting {
                return Err("the radio is starting or stopping".into());
            }
            if r.flashing {
                return Err("its gateware is being updated, or its MAC address changed".into());
            }
            let mac = r.mac;
            st.config.remove(&mac);
            let r = &mut st.records[i];
            if r.answering {
                (r.removed, r.name, r.receive_only, r.saved) = (true, None, false, false);
            } else {
                st.records.remove(i);
            }
        }
        tracing::info!("radio {id} removed");
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// A radio's transmit limits, IARU region (1–3) and country ("" or "GB"): checked (out of range is refused),
    /// kept, and applied at once if it's running.
    pub fn set_limits(
        &self,
        id: u32,
        region: u8,
        country: &str,
        limits: impl FnOnce(&mut engine::TxConfig),
    ) -> Result<(), String> {
        if !(1..=3).contains(&region) {
            return Err("IARU region: 1, 2 or 3".into());
        }
        let country = match country.trim().to_ascii_uppercase().as_str() {
            "" => String::new(),
            "GB" | "UK" => "GB".into(),
            c => return Err(format!("country {c:?}: none, or GB (the UK's 60 m segments)")),
        };
        let (engine, tx) = {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            let mut want = st.config.tx_config(&mac);
            limits(&mut want);
            (want.region, want.country) = (region, country);
            let wrong = want.clone().sanitize();
            if !wrong.is_empty() {
                return Err(wrong.join("; "));
            }
            let tx = st.config.set_limits(&mac, |t| *t = want);
            (st.records[i].lease.as_ref().map(|l| l.engine.clone()), tx)
        };
        if let Some(e) = engine {
            let _ = e.tx.cmd.send(engine::TxCmd::Config(tx.clone()));
        }
        tracing::info!(
            "radio {id}: transmit limits set: {} W, SWR {}/{}, {} s",
            tx.max_power_w,
            tx.swr_backoff,
            tx.swr_trip,
            tx.timeout_s
        );
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// Keep the remote-access password (None: none).
    pub fn set_access_token(&self, token: Option<String>) {
        self.state.lock().config.set_token(token);
    }

    /// A radio's name, kept: spaces collapsed, control characters dropped, at most 40 characters; empty clears it
    /// (the pages then show "HL2" and the end of its MAC).
    pub fn set_name(&self, id: u32, name: &str) -> Result<(), String> {
        let clean: String = name
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let clean: String = clean.chars().take(40).collect();
        let name = (!clean.is_empty()).then_some(clean);
        {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            st.config.set_name(&mac, name.clone());
            st.records[i].name = name.clone();
        }
        tracing::info!("radio {id}: named {}", name.as_deref().unwrap_or("(none)"));
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// A radio's antenna, kept: free text, spaces collapsed, control characters dropped, at most 100 characters;
    /// empty clears it. PSK Reporter shows it with the spots.
    pub fn set_antenna(&self, id: u32, antenna: &str) -> Result<(), String> {
        let clean: String = antenna
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let clean: String = clean.chars().take(100).collect();
        let antenna = (!clean.is_empty()).then_some(clean);
        {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            st.config.set_antenna(&mac, antenna.clone());
        }
        tracing::info!("radio {id}: antenna {}", antenna.as_deref().unwrap_or("(none)"));
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// A linear amplifier after the radio: on with its gain (dB, 0.1–30) and its max power (W, 10–2000; 0 not
    /// given), or off (both kept). For the meters.
    pub fn set_amp(&self, id: u32, on: bool, gain_db: f32, rated_w: f32) -> Result<(), String> {
        if !gain_db.is_finite() || !(0.0..=30.0).contains(&gain_db) || (on && gain_db < 0.1) {
            return Err("amplifier gain: 0.1 to 30 dB".into());
        }
        if !rated_w.is_finite() || !(rated_w == 0.0 || (10.0..=2000.0).contains(&rated_w)) {
            return Err("amplifier max power: 10 to 2000 W".into());
        }
        let (engine, tx) = {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            st.config.set_amp(&mac, on, gain_db, rated_w);
            (st.records[i].lease.as_ref().map(|l| l.engine.clone()), st.config.tx_config(&mac))
        };
        // (an amplifier fitted or not: how the tuner tunes)
        if let Some(e) = engine {
            let _ = e.tx.cmd.send(engine::TxCmd::Config(tx));
        }
        tracing::info!(
            "radio {id}: linear amplifier {}",
            if on { format!("on, {gain_db:.1} dB") } else { "off".into() }
        );
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// The live link of a running radio's amplifier on this port, if one has it open.
    pub fn amp_on(&self, port: &str) -> Option<engine::amp::Status> {
        let engines: Vec<_> =
            self.state.lock().records.iter().filter_map(|r| r.lease.as_ref().map(|l| l.engine.clone())).collect();
        engines.iter().filter_map(|e| e.amp.status()).find(|s| s.port == port)
    }

    /// An amplifier with a link on a serial port of this computer (None: none): kept, and applied at once if the radio
    /// is running (its link opened, moved or closed).
    pub fn set_amp_link(&self, id: u32, cfg: Option<engine::amp::Config>) -> Result<(), String> {
        let cfg = cfg
            .filter(|c| !c.port.trim().is_empty())
            .map(|c| engine::amp::Config { port: c.port.trim().to_string(), ..c });
        if cfg.as_ref().is_some_and(|c| c.port.len() > 200) {
            return Err("serial port: too long a name".into());
        }
        if let Some(c) = cfg.as_ref()
            && c.baud != 0
            && !c.kind.caps().bauds.contains(&c.baud)
        {
            return Err(format!("{} bit/s isn't one of the {}'s speeds", c.baud, c.kind.caps().family));
        }
        let (engine, tx) = {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            st.config.set_amp_link(&mac, cfg.clone());
            (st.records[i].lease.as_ref().map(|l| l.engine.clone()), st.config.tx_config(&mac))
        };
        if let Some(e) = engine {
            e.amp.set(cfg.clone());
            let _ = e.tx.cmd.send(engine::TxCmd::Config(tx));
        }
        match &cfg {
            Some(c) => tracing::info!(
                "radio {id}: {} {} on {}{}, band following {}, auto power {}, band guard {}",
                c.kind.caps().maker,
                c.kind.caps().family,
                c.port,
                if c.baud != 0 { format!(" at {} bit/s", c.baud) } else { String::new() },
                if c.follow { "on" } else { "off" },
                if c.auto_power { "on" } else { "off" },
                if c.guard { "on" } else { "off" }
            ),
            None => tracing::info!("radio {id}: no amplifier link"),
        }
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// Frequency calibration (ppb, within ±100 ppm) and the S-meter's trim (dB, within ±30): kept, and applied at
    /// once if the radio is running.
    pub fn set_calibration(&self, id: u32, freq_ppb: f64, level_trim_db: f32) -> Result<(), String> {
        if !freq_ppb.is_finite() || freq_ppb.abs() > 100_000.0 {
            return Err("frequency calibration: within ±100,000 ppb (±100 ppm)".into());
        }
        if !level_trim_db.is_finite() || level_trim_db.abs() > 30.0 {
            return Err("S-meter trim: within ±30 dB".into());
        }
        // (each running engine with what it should tune by: a diversity partner by its radio's frequency calibration,
        // its own S-meter trim; see `cal_targets`)
        let targets = {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            st.config.set_calibration(&mac, freq_ppb, level_trim_db);
            let cal = |id: u32| {
                st.records.iter().find(|r| r.id == id).map(|r| {
                    let o = st.config.engine_opts(&r.mac, &self.engine_opts);
                    (o.ppm, o.level_trim_db)
                })
            };
            cal_targets(&st.records, id, cal)
        };
        for (e, ppm, trim) in targets {
            e.set_calibration(ppm, trim);
        }
        tracing::info!("radio {id}: calibration set: {freq_ppb:+.0} ppb, S-meter {level_trim_db:+.1} dB");
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// A radio's filter board and OC pins: kept, and applied at once if it's running.
    /// A file for a radio's saved state beside the config (`<what>-<mac>.json`); None without a config path.
    pub fn radio_file(&self, mac: &[u8; 6], what: &str) -> Option<std::path::PathBuf> {
        self.state.lock().config.dir().map(|d| d.join(format!("{what}-{}.json", mac_string(mac).replace(':', ""))))
    }

    pub fn set_oc(
        &self,
        id: u32,
        board: engine::FilterBoard,
        oc: engine::oc::OcConfig,
        xv: Vec<engine::oc::Transverter>,
    ) -> Result<(), String> {
        engine::oc::check(&oc)?;
        engine::oc::check_transverters(&xv)?;
        let (engine, tx) = {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            let tx = st.config.set_oc(&mac, board, oc, xv);
            (st.records[i].lease.as_ref().map(|l| l.engine.clone()), tx)
        };
        if let Some(e) = engine {
            let _ = e.tx.cmd.send(engine::TxCmd::Config(tx.clone()));
        }
        // (its diversity partners follow its receive filters: a new board told)
        {
            let st = self.state.lock();
            if let Some(lead) = follow_of(&st, id) {
                for r in st.records.iter().filter(|r| r.lease.as_ref().is_some_and(|l| l.div && l.follows == Some(id)))
                {
                    let _ = r.lease.as_ref().unwrap().engine.tx.cmd.send(engine::TxCmd::FollowRx(Some(lead.clone())));
                }
            }
        }
        tracing::info!(
            "radio {id}: OC pins set: board {:?}, receive filters {:?}, {} band settings",
            tx.filter_board,
            tx.oc.rx_filter,
            tx.oc.bands.len()
        );
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// A radio's receive filters (its other OC settings as they are): kept, and applied at once if it's running.
    pub fn set_rx_filter(&self, id: u32, mode: engine::oc::RxFilter, hpf: bool, lpf: u8) -> Result<(), String> {
        let (board, mut oc, xv) = {
            let st = self.state.lock();
            let r = st.records.iter().find(|r| r.id == id).ok_or("no such radio")?;
            let tx = st.config.tx_config(&r.mac);
            (tx.filter_board, tx.oc, tx.transverters)
        };
        oc.rx_filter = mode;
        oc.rx_hpf = hpf;
        oc.rx_lpf = lpf;
        self.set_oc(id, board, oc, xv)
    }

    /// A radio's power calibration: kept, and applied at once if it's running.
    pub fn set_power_cal(
        &self,
        id: u32,
        cal: std::collections::BTreeMap<String, engine::tx::BandCal>,
    ) -> Result<(), String> {
        engine::TxConfig::check_power_cal(&cal)?;
        let (engine, tx) = {
            let mut st = self.state.lock();
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let mac = st.records[i].mac;
            let tx = st.config.set_power_cal(&mac, cal);
            (st.records[i].lease.as_ref().map(|l| l.engine.clone()), tx)
        };
        if let Some(e) = engine {
            let _ = e.tx.cmd.send(engine::TxCmd::Config(tx.clone()));
        }
        tracing::info!("radio {id}: power calibration set for {} bands", tx.power_cal.len());
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// Take radio `b` as the diversity partner of radio `a`, which `user` holds: receive only whatever its settings say
    /// (pages attach to `a`, never to it, so nothing transmits on it), tuned with `a`'s frequency calibration when the
    /// two share a clock as wired (on one clock the two must turn alike), its receive filters `a`'s, and released with
    /// `a`. Already held beside `a` (as the radio of receivers): its engine, now following `a`'s filters too.
    pub fn take_partner(&self, user: &str, a: u32, b: u32) -> Result<Arc<Engine>, TakeError> {
        self.take_beside(user, a, a, b, None)
    }

    /// Take radio `b` as the diversity partner of `lead`, a radio held beside `user`'s radio `a` (the partner of a
    /// receiver there): as `take_partner`, with `lead`'s clock and filters, released with `a`.
    pub fn take_partner_led(&self, user: &str, a: u32, lead: u32, b: u32) -> Result<Arc<Engine>, TakeError> {
        self.take_beside(user, a, lead, b, None)
    }

    /// Take radio `b` for receivers of `user`'s session `client`, beside radio `a`, which `user` holds: receive only,
    /// as a diversity partner is (the same hold: one may be both), its own receive filters while it isn't one, and
    /// released with `a` or once neither diversity nor any session's receivers use it (`release_receiver_radio`).
    pub fn take_receiver_radio(&self, user: &str, client: u64, a: u32, b: u32) -> Result<Arc<Engine>, TakeError> {
        self.take_beside(user, a, a, b, Some(client))
    }

    /// `b` held beside `user`'s radio `a`: for diversity with `lead` (`a`, or a radio held beside it) when `holder` is
    /// None, else for that session's receivers.
    fn take_beside(
        &self,
        user: &str,
        a: u32,
        lead: u32,
        b: u32,
        holder: Option<u64>,
    ) -> Result<Arc<Engine>, TakeError> {
        let div = holder.is_none();
        let (ip, opts, tuned_by) = {
            let mut st = self.state.lock();
            if a == b || lead == b {
                return Err(TakeError::Unsuitable(if div {
                    "a radio can't be its own diversity partner".into()
                } else {
                    "that's the radio this session has: add a receiver on it".into()
                }));
            }
            let a_mac = st
                .records
                .iter()
                .find(|r| r.id == a && r.lease.as_ref().is_some_and(|l| l.user == user && l.partner_of.is_none()))
                .map(|r| r.mac)
                .ok_or_else(|| {
                    TakeError::Unsuitable(if div {
                        "take the first radio before its diversity partner".into()
                    } else {
                        "take a radio first: another one is a receiver beside it".into()
                    })
                })?;
            // (the lead: the radio itself, or one held beside it by the same user)
            let (lead_mac, lead_tuned) = if lead == a {
                (a_mac, None)
            } else {
                st.records
                    .iter()
                    .find(|r| {
                        r.id == lead && r.lease.as_ref().is_some_and(|l| l.user == user && l.partner_of == Some(a))
                    })
                    .map(|r| (r.mac, r.lease.as_ref().unwrap().tuned_by))
                    .ok_or_else(|| TakeError::Unsuitable("that receiver's radio isn't running".into()))?
            };
            let linked = clock_linked(&st.config, &lead_mac, b, &st.records);
            // (on the lead's clock: tuned as the lead is, by its own calibration or the one it's tuned by)
            let root = lead_tuned.unwrap_or(lead);
            let root_mac = st.records.iter().find(|r| r.id == root).map_or(lead_mac, |r| r.mac);
            let follow = if div { follow_of(&st, lead) } else { None };
            let r = st.records.iter_mut().find(|r| r.id == b).ok_or(TakeError::NotFound)?;
            if let Some(l) = r.lease.as_mut() {
                if l.user == user && l.partner_of == Some(a) {
                    // (held beside it already: diversity and receivers share the one hold)
                    match holder {
                        Some(c) => {
                            l.holders.insert(c);
                        }
                        None if !l.div => {
                            l.div = true;
                            l.follows = Some(lead);
                            let _ = l.engine.tx.cmd.send(engine::TxCmd::FollowRx(follow));
                        }
                        None => {}
                    }
                    let e = l.engine.clone();
                    drop(st);
                    let _ = self.events.send(StationEvent::Changed);
                    return Ok(e);
                }
                return Err(TakeError::InUseBy(l.user.clone()));
            }
            if r.removed {
                return Err(TakeError::Unsuitable("removed: add it back (Radios) to use it".into()));
            }
            match r.availability() {
                Availability::Available => {}
                Availability::BusyElsewhere => return Err(TakeError::BusyElsewhere),
                Availability::Offline => return Err(TakeError::Offline),
                Availability::Unsuitable(w) => return Err(TakeError::Unsuitable(w)),
                Availability::Starting => return Err(TakeError::Busy),
                Availability::InUse => unreachable!(),
            }
            let ip = r.address.ok_or(TakeError::Offline)?;
            r.starting = true;
            let b_mac = r.mac;
            let mut opts = st.config.engine_opts(&b_mac, &self.engine_opts);
            if linked {
                opts.ppm = st.config.engine_opts(&root_mac, &self.engine_opts).ppm;
            }
            (ip, opts, linked.then_some(root))
        };
        let _ = self.events.send(StationEvent::Changed);
        let started = Engine::start(ip, opts);
        let mut st = self.state.lock();
        let Some(idx) = st.records.iter().position(|r| r.id == b) else {
            return Err(TakeError::NotFound);
        };
        st.records[idx].starting = false;
        // (the first radio may have gone while this one started)
        let a_held = st
            .records
            .iter()
            .any(|r| r.id == a && r.lease.as_ref().is_some_and(|l| l.user == user && l.partner_of.is_none()));
        let result = match started {
            Ok(e) if e.radio.mac != st.records[idx].mac => {
                e.shutdown();
                st.records[idx].answering = false;
                Err(TakeError::Start(format!("{ip} is now {}, not this radio", e.radio.mac_string())))
            }
            Ok(e) if !a_held => {
                e.shutdown();
                Err(TakeError::Unsuitable("the first radio was let go meanwhile".into()))
            }
            Ok(e) => {
                let e = Arc::new(e);
                // (its filter board and OC pins, as any radio taken: the receive filters follow its tap, so a
                // medium-wave slice takes the high-pass out in Auto)
                let txc = st.config.tx_config(&st.records[idx].mac);
                let _ = e.tx.cmd.send(engine::TxCmd::Config(txc));
                // (and, as a diversity partner, the radio's receive filters, not its own: the two hear through the same)
                if div && let Some(f) = follow_of(&st, lead) {
                    let _ = e.tx.cmd.send(engine::TxCmd::FollowRx(Some(f)));
                }
                let r = &mut st.records[idx];
                r.reply = Some(e.radio.clone());
                r.answering = true;
                r.last_seen = Some(SystemTime::now());
                let mut l = Lease::beside(user, a, e.clone(), div, holder, tuned_by);
                l.follows = Some(lead);
                r.lease = Some(l);
                let what = if div { "diversity partner" } else { "receiver radio" };
                tracing::info!(
                    "radio {b} ({}) taken by {user} as radio {a}'s {what}{}",
                    mac_string(&r.mac),
                    if tuned_by.is_some() { ", on its clock" } else { "" }
                );
                Ok(e)
            }
            Err(e) => {
                if e.to_string().contains("streaming to another program") {
                    if let Some(rp) = st.records[idx].reply.as_mut() {
                        rp.running = true;
                    }
                    Err(TakeError::BusyElsewhere)
                } else {
                    st.records[idx].answering = false;
                    Err(TakeError::Start(e.to_string()))
                }
            }
        };
        drop(st);
        let _ = self.events.send(StationEvent::Changed);
        result
    }

    /// The diversity pairs the operator confirmed, by radio id (radios the station doesn't know left out), and the
    /// wiring (`config::div_wiring_ok`).
    pub fn div_pairs(&self) -> Vec<(u32, u32, String)> {
        let st = self.state.lock();
        let id = |m: &str| parse_mac(m).and_then(|m| st.records.iter().find(|r| r.mac == m)).map(|r| r.id);
        st.config.div_pairs().into_iter().filter_map(|(a, b, w)| Some((id(&a)?, id(&b)?, w))).collect()
    }

    /// Pair two radios for diversity with this wiring, or unpair them (None).
    pub fn set_div_pair(&self, a: u32, b: u32, wiring: Option<&str>) -> Result<(), String> {
        let mut st = self.state.lock();
        let mac = |id: u32| st.records.iter().find(|r| r.id == id).map(|r| r.mac).ok_or("no such radio");
        let (ma, mb) = (mac(a)?, mac(b)?);
        st.config.set_div_pair(&ma, &mb, wiring)?;
        drop(st);
        let _ = self.events.send(StationEvent::Changed);
        Ok(())
    }

    /// `user`'s diversity partner of radio `a` let go (if there is one).
    pub fn release_partner(&self, user: &str, a: u32) {
        let ids = partners_of(&self.state.lock().records, a, user);
        for id in ids {
            // (still the radio of receivers: kept, its filters its own again)
            let keep = {
                let mut st = self.state.lock();
                let l = st.records.iter_mut().find(|r| r.id == id).and_then(|r| r.lease.as_mut());
                match l {
                    Some(l) => {
                        let (gone, own_filters) = l.drop_div();
                        if own_filters {
                            let _ = l.engine.tx.cmd.send(engine::TxCmd::FollowRx(None));
                        }
                        !gone
                    }
                    None => false,
                }
            };
            if !keep {
                self.release_inner(id, UnbindReason::Released);
            }
        }
        let _ = self.events.send(StationEvent::Changed);
    }

    /// Whose frequency calibration a radio held beside another tunes with: that radio's when they share a clock as
    /// wired (None: its own, or not held beside one).
    pub fn tuned_by(&self, id: u32) -> Option<u32> {
        self.state.lock().records.iter().find(|r| r.id == id).and_then(|r| r.lease.as_ref()).and_then(|l| l.tuned_by)
    }

    /// Session `client`'s receivers no longer use radio `b`, held beside `user`'s radio: let go once nothing does.
    pub fn release_receiver_radio(&self, user: &str, client: u64, b: u32) {
        let gone = {
            let mut st = self.state.lock();
            let Some(l) = st
                .records
                .iter_mut()
                .find(|r| r.id == b)
                .and_then(|r| r.lease.as_mut())
                .filter(|l| l.user == user && l.partner_of.is_some())
            else {
                return;
            };
            l.drop_holder(client)
        };
        if gone {
            self.release_inner(b, UnbindReason::Released);
        }
        let _ = self.events.send(StationEvent::Changed);
    }

    pub fn release(&self, user: &str, id: u32) -> bool {
        let ok =
            self.state.lock().records.iter().any(|r| r.id == id && r.lease.as_ref().is_some_and(|l| l.user == user));
        if ok {
            self.release_inner(id, UnbindReason::Released);
        }
        ok
    }

    /// A stolen radio's holder: its clients told who took it, then its transmitter off the air and its engine
    /// stopped (`quieten`), before the radio starts again for the thief.
    fn hand_over<E: Quiet>(&self, id: u32, l: Lease<E>, by: &str) {
        let _ = self.events.send(StationEvent::Unbound {
            radio: id,
            user: l.user.clone(),
            reason: UnbindReason::Stolen(by.to_string()),
        });
        let quiet = quieten(&*l.engine);
        tracing::info!("radio {id} taken from {} by {by}{}", l.user, if quiet { "" } else { " (still keyed: cut)" });
        let _ = self.events.send(StationEvent::Changed);
    }

    fn release_inner(&self, id: u32, reason: UnbindReason) {
        let lease = {
            let mut st = self.state.lock();
            let l = st.records.iter_mut().find(|r| r.id == id).and_then(|r| r.lease.take());
            if let Some(l) = &l {
                st.ended.insert((id, l.user.clone()), reason.clone());
            }
            l
        };
        if let Some(l) = lease {
            // TX cut first, once there is a transmitter (section 3.2); then the stream.
            l.engine.shutdown();
            tracing::info!("radio {id} released ({reason:?})");
            let _ = self.events.send(StationEvent::Unbound { radio: id, user: l.user.clone(), reason });
            let _ = self.events.send(StationEvent::Changed);
            // (its diversity partner goes with it)
            let partners = partners_of(&self.state.lock().records, id, &l.user);
            for p in partners {
                self.release_inner(p, UnbindReason::Released);
            }
        }
    }

    /// Once a second: grace periods, engines that died.
    pub fn tick(&self) {
        let now = Instant::now();
        let st = self.state.lock();
        let orphaned = orphans(&st.records);
        let expired: Vec<(u32, UnbindReason)> = st
            .records
            .iter()
            .filter_map(|r| {
                let l = r.lease.as_ref()?;
                if l.engine.is_stopped() {
                    Some((r.id, UnbindReason::RadioLost))
                } else if orphaned.contains(&r.id) {
                    Some((r.id, UnbindReason::Released))
                } else if l.grace_until.is_some_and(|g| now >= g) {
                    Some((r.id, UnbindReason::Released))
                } else {
                    None
                }
            })
            .collect();
        drop(st);
        for (id, why) in expired {
            self.release_inner(id, why);
        }
    }

    /// Start updating a radio's gateware: it must be answering, and free (a hold with no client left, in its grace
    /// period, is released). One radio at a time; until `end_flash` it isn't taken and no scan is made. Its
    /// address, MAC, the board its last reply gave, and the radios whose clock comes from its CL2 (they lose it while
    /// it restarts).
    pub fn begin_flash(&self, id: u32) -> Result<FlashTarget, String> {
        self.hold(id, false)
    }

    /// `begin_flash`'s work, and `begin_mac`'s (`readdressing`).
    fn hold(&self, id: u32, readdressing: bool) -> Result<FlashTarget, String> {
        use hl2::clock::{RefIn, RefOut};
        let (target, release) = {
            let mut st = self.state.lock();
            if let Some(r) = st.records.iter().find(|r| r.flashing) {
                return Err(format!(
                    "{} is being updated: one radio at a time",
                    r.name.clone().unwrap_or_else(|| format!("radio {}", r.id))
                ));
            }
            if st.scanning {
                return Err("a scan is running: try again in a moment".into());
            }
            let i = st.records.iter().position(|r| r.id == id).ok_or("no such radio")?;
            let r = &st.records[i];
            if r.starting {
                return Err("the radio is starting or stopping: try again in a moment".into());
            }
            let release = match &r.lease {
                Some(l) if !l.clients.is_empty() => {
                    return Err(format!("in use by {}: it must be released first", l.user));
                }
                Some(_) => true,
                None => false,
            };
            let ip = match (r.answering, r.address) {
                (true, Some(ip)) => ip,
                _ => return Err("it isn't answering: scan for it first".into()),
            };
            let mac = r.mac;
            let dependents: Vec<String> = if st.config.clock(&mac).1 == RefOut::Hl2 {
                st.records
                    .iter()
                    .filter(|o| o.id != id && o.lease.is_some() && st.config.clock(&o.mac).0 == RefIn::Hl2)
                    .map(|o| o.name.clone().unwrap_or_else(|| format!("radio {}", o.id)))
                    .collect()
            } else {
                Vec::new()
            };
            let board = r.reply.as_ref().map(|p| p.board_id);
            (st.records[i].flashing, st.records[i].readdressing) = (true, readdressing);
            (FlashTarget { ip, mac, board, clock_dependents: dependents }, release)
        };
        if release {
            self.release_inner(id, UnbindReason::Released);
        }
        tracing::info!("radio {id} ({}): update starting", mac_string(&target.mac));
        let _ = self.events.send(StationEvent::Changed);
        Ok(target)
    }

    /// A gateware update over: the radio as it came back (its address may have changed), or None (it isn't
    /// answering yet; the next scan looks for it). Scanning resumes.
    pub fn end_flash(&self, id: u32, back: Option<(Ipv4Addr, Reply)>) {
        {
            let mut st = self.state.lock();
            let Some(r) = st.records.iter_mut().find(|r| r.id == id) else { return };
            r.flashing = false;
            match back {
                Some((ip, reply)) => {
                    if r.address != Some(ip) {
                        tracing::info!("radio {} moved from {:?} to {ip}", mac_string(&r.mac), r.address);
                    }
                    (r.address, r.reply, r.answering, r.last_seen) =
                        (Some(ip), Some(reply), true, Some(SystemTime::now()));
                }
                None => r.answering = false,
            }
            let (mac, name, addr, saved) = (r.mac, r.name.clone(), r.address, r.saved);
            if saved {
                st.config.remember(&mac, name, addr);
            }
        }
        tracing::info!("radio {id}: gateware update over");
        let _ = self.events.send(StationEvent::Changed);
    }

    /// Start changing a radio's MAC address to `to`: held as for a gateware update (`begin_flash`), until `end_mac`.
    /// `move_settings`: what's kept for the radio goes with it, once it's seen with the new address; otherwise it
    /// stays for another radio with the old one. Refused for an address another radio has, and while two radios
    /// answer with this one's (which would be changed can't be told).
    pub fn begin_mac(&self, id: u32, to: &Mac, move_settings: bool) -> Result<FlashTarget, String> {
        {
            let st = self.state.lock();
            let r = st.records.iter().find(|r| r.id == id).ok_or("no such radio")?;
            if r.removed {
                return Err("it was removed: add it back first".into());
            }
            if r.mac == *to {
                return Err(format!("its address is {} already", mac_string(to)));
            }
            if let Some(o) = st.records.iter().find(|o| o.mac == *to) {
                return Err(format!("{} is {}'s address: choose another", mac_string(to), o.entry().name));
            }
            if r.twin.is_some() {
                return Err(format!(
                    "two radios are answering as {}: switch off the one you aren't changing, then scan",
                    mac_string(&r.mac)
                ));
            }
        }
        let target = self.hold(id, true)?;
        // (kept before anything is written: a radio marked receive only mustn't come back as one never seen)
        self.state.lock().config.set_mac_move(&target.mac, to, move_settings);
        Ok(target)
    }

    /// A MAC address change over: `back`, the radio as it came back with its new address; None: it hasn't been seen
    /// with it (`stored`: it may yet come back with it, and its settings wait for that). The caller then scans.
    pub fn end_mac(&self, id: u32, from: &Mac, to: &Mac, stored: bool, back: Option<(Ipv4Addr, Reply)>) {
        {
            let mut st = self.state.lock();
            if !stored && back.is_none() {
                st.config.set_mac_move(from, to, false);
            }
            if let Some(r) = st.records.iter_mut().find(|r| r.id == id) {
                (r.flashing, r.readdressing, r.answering) = (false, false, false);
            }
        }
        if let Some((ip, reply)) = back {
            self.settle_moves(&[hl2::proto::Found { ip, reply: reply.clone(), twin: None }]);
            let mut st = self.state.lock();
            if let Some(i) = st.records.iter().position(|r| r.mac == *to) {
                let r = &mut st.records[i];
                (r.address, r.reply, r.answering, r.last_seen) = (Some(ip), Some(reply), true, Some(SystemTime::now()));
                if r.saved {
                    let name = r.name.clone();
                    st.config.remember(to, name, Some(ip));
                }
            }
        }
        tracing::info!("radio {id}: MAC address change over");
        let _ = self.events.send(StationEvent::Changed);
    }

    /// What else to tell of a radio's new MAC address (from, to), before the radio can be taken with it.
    pub fn on_mac_moved(&self, f: impl Fn(&str, &str) + Send + Sync + 'static) {
        *self.on_move.lock() = Some(Box::new(f));
    }

    /// Radios answering with an address one of ours was changed to: that radio, with all that's kept for it.
    fn settle_moves(&self, found: &[hl2::proto::Found]) {
        let moves = self.state.lock().config.mac_moves();
        for (f, t) in moves {
            let (Some(from), Some(to)) = (parse_mac(&f), parse_mac(&t)) else { continue };
            if !found.iter().any(|x| x.reply.mac == to) {
                continue;
            }
            let mut st = self.state.lock();
            // (in use: another radio with the old address; the next scan looks again)
            if st.records.iter().any(|r| (r.mac == from || r.mac == to) && (r.lease.is_some() || r.starting)) {
                continue;
            }
            st.config.move_mac(&from, &to);
            st.config.set_mac_move(&from, &to, false);
            if st.records.iter().any(|r| r.mac == from) {
                st.records.retain(|r| r.mac != to);
            }
            for r in st.records.iter_mut().filter(|r| r.mac == from) {
                (r.mac, r.twin) = (to, None);
            }
            if let Some(f2) = self.on_move.lock().as_ref() {
                f2(&f, &t);
            }
            tracing::info!("radio {f} is now {t}: its settings are kept under its new address");
        }
    }

    /// Stop every radio (server shutdown).
    pub fn stop_all(&self) {
        let ids: Vec<u32> = self.state.lock().records.iter().filter(|r| r.lease.is_some()).map(|r| r.id).collect();
        for id in ids {
            self.release_inner(id, UnbindReason::ServerStopping);
        }
    }
}

/// Keep the remote-access password in `db` without a station running (the server's `--set-password`): what the
/// server reads at its next start. (A config file from before is taken in first, as a new station's would be.)
pub fn store_access_token(db: Arc<Db>, legacy: Option<PathBuf>, token: Option<String>) {
    Config::open(db, legacy).set_token(token);
}

/// The setting the server keeps the browsers' sign-ins in (left out of backups: one put back would sign in again who was
/// signed out since).
pub const SIGN_INS: &str = "access.signins";

/// The setting with the passes UberSDR receivers gave for their human check, by session (left out of backups too).
pub const HUMAN_PASSES: &str = "ubersdr.passes";

/// The remote-access password kept in `db`, if one is (read only: a running server's database may be read).
pub fn stored_access_token(db: &Db) -> Option<String> {
    db.setting(config::TOKEN).filter(|t| !t.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Naming a radio: tidied, kept across a restart, everyone told; empty clears it.
    #[test]
    fn a_radio_is_named() {
        let dir = std::env::temp_dir().join(format!("hl2trx-station-name-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Config::open(Arc::new(Db::open(Some(path.clone()))), None).set_name(&[0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14], None);
        let st = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        let id = st.radios()[0].id;
        assert_eq!(st.radios()[0].name, "HL2 a2:3f:14");
        let mut ev = st.subscribe();
        st.set_name(id, "  Shack \t HL2\u{7}  ").unwrap();
        assert!(matches!(ev.try_recv(), Ok(StationEvent::Changed)));
        assert_eq!(st.radios()[0].name, "Shack HL2");
        assert_eq!(
            Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default()).radios()[0]
                .name,
            "Shack HL2",
            "kept across a restart"
        );
        st.set_name(id, &"x".repeat(60)).unwrap();
        assert_eq!(st.radios()[0].name.len(), 40);
        st.set_name(id, "   ").unwrap();
        assert_eq!(
            Station::new(Arc::new(Db::open(Some(path))), None, vec![], engine::Options::default()).radios()[0].name,
            "HL2 a2:3f:14",
            "cleared"
        );
        assert!(st.set_name(999, "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A gateware update: only on a radio that answers, one at a time; meanwhile it isn't taken or removed and no
    /// scan is made; afterwards it's where it came back.
    #[test]
    fn a_radio_being_flashed_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("hl2trx-station-flash-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mac = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15];
        let cfg = Config::open(Arc::new(Db::open(Some(path.clone()))), None);
        let mut cfg = cfg;
        cfg.remember(&mac, Some("bench".into()), Some(Ipv4Addr::new(192, 168, 9, 67)));
        cfg.set_name(&[0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14], Some("other".into()));
        let st = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        let id = st.radios().iter().find(|r| r.mac == mac).unwrap().id;
        let other = st.radios().iter().find(|r| r.mac != mac).unwrap().id;
        assert!(st.begin_flash(id).unwrap_err().contains("isn't answering"));
        for r in st.state.lock().records.iter_mut() {
            r.answering = true;
            r.address.get_or_insert(Ipv4Addr::new(192, 168, 9, 70));
        }
        let t = st.begin_flash(id).unwrap();
        assert_eq!((t.ip, t.mac), (Ipv4Addr::new(192, 168, 9, 67), mac));
        assert!(st.begin_flash(other).unwrap_err().contains("one radio at a time"));
        assert!(
            matches!(st.take("u", 1, id), Err(TakeError::Unsuitable(w)) if w.contains("gateware is being updated"))
        );
        assert!(st.remove(id).is_err());
        st.scan();
        assert!(!st.scanning());
        let mut reply = hl2::proto::Reply::parse(&{
            let mut b = [0u8; 60];
            b[..3].copy_from_slice(&[0xef, 0xfe, 2]);
            b[3..9].copy_from_slice(&mac);
            (b[0x0a], b[0x13], b[0x14], b[0x15], b[0x16]) = (6, 10, 5, 201, 1);
            b
        })
        .unwrap();
        reply.gateware_major = 74;
        st.end_flash(id, Some((Ipv4Addr::new(192, 168, 9, 80), reply)));
        let r = st.radios().into_iter().find(|r| r.id == id).unwrap();
        assert_eq!((r.address, r.gateware), (Some(Ipv4Addr::new(192, 168, 9, 80)), Some((74, 201))));
        assert!(matches!(r.availability, Availability::Available));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn found(mac: Mac, ip: [u8; 4]) -> hl2::proto::Found {
        let mut b = [0u8; 60];
        b[..3].copy_from_slice(&[0xef, 0xfe, 2]);
        b[3..9].copy_from_slice(&mac);
        (b[0x09], b[0x0a], b[0x13], b[0x14], b[0x15], b[0x16]) = (74, 6, 10, 5, 204, 1);
        hl2::proto::Found { ip: ip.into(), reply: Reply::parse(&b).unwrap(), twin: None }
    }

    const SHIPPED: Mac = [0, 0x1c, 0xc0, 0xa2, 0x13, 0xdd];
    const OWN: Mac = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x16];

    /// A station with a saved radio, "Bench" (receive only, as shipped, answering), and one with an address of its own.
    fn mac_station(what: &str) -> (Arc<Station>, PathBuf, u32) {
        let dir = std::env::temp_dir().join(format!("hl2trx-station-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut c = Config::open(Arc::new(Db::open(Some(dir.join("hl2trx.db")))), None);
        c.remember(&SHIPPED, Some("Bench".into()), Some(Ipv4Addr::new(192, 0, 2, 67)));
        c.set_receive_only(&SHIPPED, true);
        c.set_name(&[0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14], Some("Other".into()));
        let st = mac_reopen(&dir);
        let id = st.radios().iter().find(|r| r.mac == SHIPPED).unwrap().id;
        st.state.lock().records.iter_mut().find(|r| r.id == id).unwrap().answering = true;
        (st, dir, id)
    }

    fn mac_reopen(dir: &std::path::Path) -> Arc<Station> {
        let db = Arc::new(Db::open(Some(dir.join("hl2trx.db"))));
        Station::new(db, None, vec![], engine::Options::default())
    }

    /// A radio given its own MAC address keeps its place in the list, its name and its marking, and what holds its
    /// address in memory is told; the old address is nobody's.
    #[test]
    fn a_changed_mac_keeps_its_radio() {
        let (st, dir, id) = mac_station("mac");
        let told = Arc::new(Mutex::new(Vec::new()));
        let t = told.clone();
        st.on_mac_moved(move |a, b| t.lock().push((a.to_string(), b.to_string())));
        let target = st.begin_mac(id, &OWN, true).unwrap();
        assert_eq!(target.mac, SHIPPED);
        let r = st.radios().into_iter().find(|r| r.id == id).unwrap();
        assert!(matches!(r.availability, Availability::Unsuitable(w) if w.contains("MAC address is being changed")));
        assert!(st.take("u", 1, id).is_err() && st.remove(id).is_err());
        let f = found(OWN, [192, 0, 2, 80]);
        st.end_mac(id, &SHIPPED, &OWN, true, Some((f.ip, f.reply)));
        let r = st.radios().into_iter().find(|r| r.id == id).unwrap();
        assert_eq!((r.mac, r.name.as_str(), r.address), (OWN, "Bench", Some(Ipv4Addr::new(192, 0, 2, 80))));
        assert!(r.marked_receive_only && !r.can_transmit && matches!(r.availability, Availability::Available));
        assert!(!st.radios().iter().any(|r| r.mac == SHIPPED));
        assert_eq!(*told.lock(), [(mac_string(&SHIPPED), mac_string(&OWN))]);
        drop(st);
        let r = mac_reopen(&dir).radios().into_iter().find(|r| r.mac == OWN).unwrap();
        assert!(r.name == "Bench" && r.marked_receive_only && r.address == Some(Ipv4Addr::new(192, 0, 2, 80)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Stored, but it only restarts later, after the server has too: found then with the new address, it's still
    /// the same radio, receive only (never one unknown, free to transmit).
    #[test]
    fn a_radio_restarted_later_is_still_itself() {
        let (st, dir, id) = mac_station("maclater");
        st.begin_mac(id, &OWN, true).unwrap();
        st.end_mac(id, &SHIPPED, &OWN, true, None);
        assert_eq!(st.radios().iter().find(|r| r.id == id).unwrap().mac, SHIPPED, "not seen with it yet");
        drop(st);
        let st = mac_reopen(&dir);
        st.settle_moves(&[found(SHIPPED, [192, 0, 2, 67])]);
        assert!(st.radios().iter().any(|r| r.mac == SHIPPED), "still on its old address: nothing moves");
        st.settle_moves(&[found(OWN, [192, 0, 2, 80])]);
        let r = st.radios().into_iter().find(|r| r.mac == OWN).unwrap();
        assert!(r.name == "Bench" && r.marked_receive_only);
        assert!(st.state.lock().config.mac_moves().is_empty(), "once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A second radio as shipped, changed: the first one's settings stay with the address it still has.
    #[test]
    fn another_radio_with_the_same_mac_leaves_the_settings() {
        let (st, dir, id) = mac_station("macother");
        st.begin_mac(id, &OWN, false).unwrap();
        let f = found(OWN, [192, 0, 2, 80]);
        st.end_mac(id, &SHIPPED, &OWN, true, Some((f.ip, f.reply)));
        let r = st.radios().into_iter().find(|r| r.id == id).unwrap();
        assert!(r.mac == SHIPPED && r.name == "Bench" && r.marked_receive_only);
        assert!(matches!(r.availability, Availability::Offline));
        assert!(st.state.lock().config.mac_moves().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Named or marked but never used is known all the same: which radio it is must be asked.
    #[test]
    fn a_radio_marked_and_never_used_has_settings() {
        let (st, dir, id) = mac_station("macknown");
        st.state.lock().records.iter_mut().for_each(|r| r.saved = false);
        let e = || st.radios().into_iter().find(|r| r.id == id).unwrap();
        assert!(e().has_settings && !e().saved);
        st.state.lock().config.radios.clear();
        assert!(!e().has_settings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mac_change_is_refused_or_undone() {
        let (st, dir, id) = mac_station("macno");
        let why = |to: &Mac| st.begin_mac(id, to, true).unwrap_err();
        assert!(why(&SHIPPED).contains("already"));
        assert!(why(&[0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14]).contains("Other's address"));
        st.state.lock().records.iter_mut().find(|r| r.id == id).unwrap().twin = Some(Ipv4Addr::new(192, 0, 2, 68));
        assert!(why(&OWN).contains("two radios are answering"));
        st.state.lock().records.iter_mut().for_each(|r| r.twin = None);
        assert!(st.state.lock().config.mac_moves().is_empty(), "refused: nothing expected");
        // Refused by the radio itself, nothing written: as it was.
        st.begin_mac(id, &OWN, true).unwrap();
        assert!(st.begin_mac(id, &OWN, true).unwrap_err().contains("one radio at a time"));
        st.end_mac(id, &SHIPPED, &OWN, false, None);
        assert!(st.state.lock().config.mac_moves().is_empty());
        assert_eq!(st.radios().iter().find(|r| r.id == id).unwrap().mac, SHIPPED);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Marking a saved radio receive only: kept across a restart, the list says so (and that it can't transmit),
    /// and everyone is told at once (each transmitter rebinds on the event, and stops).
    #[test]
    fn a_radios_antenna_is_kept() {
        let dir = std::env::temp_dir().join(format!("hl2trx-station-antenna-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Config::open(Arc::new(Db::open(Some(path.clone()))), None)
            .set_name(&[0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14], Some("bench".into()));
        let st = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        let id = st.radios()[0].id;
        assert_eq!(st.radios()[0].antenna, "");
        st.set_antenna(id, "  End-fed\thalf  wave ").unwrap();
        assert_eq!(st.radios()[0].antenna, "End-fed half wave");
        assert!(st.set_antenna(999, "dipole").is_err());
        st.set_antenna(id, &"x".repeat(150)).unwrap();
        assert_eq!(st.radios()[0].antenna.len(), 100);
        st.set_antenna(id, "Dipole").unwrap();
        drop(st);
        let again = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        assert_eq!(again.radios()[0].antenna, "Dipole", "kept across a restart");
        again.set_antenna(id, " ").unwrap();
        drop(again);
        assert_eq!(
            Station::new(Arc::new(Db::open(Some(path))), None, vec![], engine::Options::default()).radios()[0].antenna,
            "",
            "cleared"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_radios_amplifier_link_is_kept() {
        use engine::amp::{Config as Link, Kind};
        let dir = std::env::temp_dir().join(format!("hl2trx-station-amplink-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mac = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15];
        Config::open(Arc::new(Db::open(Some(path.clone()))), None).set_name(&mac, Some("bench".into()));
        let st = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        let id = st.radios()[0].id;
        assert_eq!(st.radios()[0].amp_link, None);
        assert!(st.set_amp_link(999, None).is_err());
        let kxpa = Link {
            kind: Kind::Kxpa100,
            port: " /dev/ttyUSB0 ".into(),
            baud: 19200,
            follow: false,
            auto_power: true,
            guard: false,
        };
        st.set_amp_link(id, Some(kxpa.clone())).unwrap();
        let kept = Link { port: "/dev/ttyUSB0".into(), ..kxpa.clone() };
        assert_eq!(st.radios()[0].amp_link, Some(kept.clone()));
        assert!(st.set_amp_link(id, Some(Link { baud: 1234, ..kxpa })).unwrap_err().contains("isn't one of"));
        drop(st);
        let again = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        assert_eq!(again.radios()[0].amp_link, Some(kept.clone()));
        let opts = Config::open(Arc::new(Db::open(Some(path))), None).engine_opts(&mac, &engine::Options::default());
        assert_eq!(opts.amp, Some(kept));
        // an empty port: none
        again
            .set_amp_link(
                id,
                Some(Link {
                    kind: Kind::Acom,
                    port: " ".into(),
                    baud: 0,
                    follow: true,
                    auto_power: false,
                    guard: true,
                }),
            )
            .unwrap();
        assert_eq!(again.radios()[0].amp_link, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Settings kept before there were other families: an ACOM's, under their old names.
    #[test]
    fn an_acom_kept_under_the_old_names_is_read() {
        let r: config::RadioConfig = serde_json::from_str(
            r#"{"mac":"00:1c:c0:a2:3f:15","acom_port":"/dev/ttyUSB0","acom_follow":false,"acom_auto_power":true}"#,
        )
        .unwrap();
        let mut c = config::Config::default();
        c.radios.push(r);
        let mac = [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15];
        assert_eq!(
            c.amp_link(&mac),
            Some(engine::amp::Config {
                kind: engine::amp::Kind::Acom,
                port: "/dev/ttyUSB0".into(),
                baud: 0,
                follow: false,
                auto_power: true,
                guard: true
            })
        );
        let j = serde_json::to_string(&c.radios[0]).unwrap();
        assert!(j.contains("\"amp_port\"") && !j.contains("acom"), "{j}");
    }

    #[test]
    fn a_radios_linear_amplifier_is_kept() {
        let dir = std::env::temp_dir().join(format!("hl2trx-station-amp-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Config::open(Arc::new(Db::open(Some(path.clone()))), None)
            .set_name(&[0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14], Some("bench".into()));
        let st = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        let id = st.radios()[0].id;
        assert_eq!((st.radios()[0].amp_on, st.radios()[0].amp_gain_db, st.radios()[0].amp_rated_w), (false, 0.0, 0.0));
        st.set_amp(id, true, 13.0, 0.0).unwrap();
        assert!(st.set_amp(id, true, 0.0, 0.0).is_err());
        assert!(st.set_amp(id, true, 31.0, 0.0).is_err());
        assert!(st.set_amp(id, true, f32::NAN, 0.0).is_err());
        assert!(st.set_amp(999, true, 10.0, 0.0).is_err());
        assert!(st.set_amp(id, true, 13.0, 9.0).is_err(), "a max power under 10 W");
        assert!(st.set_amp(id, true, 13.0, 2001.0).is_err(), "over 2000 W");
        st.set_amp(id, true, 13.0, 2000.0).unwrap();
        st.set_amp(id, true, 13.0, 10.0).unwrap();
        assert!(st.set_amp(id, true, 13.0, f32::INFINITY).is_err());
        assert_eq!((st.radios()[0].amp_on, st.radios()[0].amp_gain_db), (true, 13.0));
        st.set_amp(id, true, 13.0, 100.0).unwrap();
        assert_eq!(st.radios()[0].amp_rated_w, 100.0);
        // off keeps the gain and rating for next time; kept across a restart
        st.set_amp(id, false, 13.0, 100.0).unwrap();
        drop(st);
        let again = Station::new(Arc::new(Db::open(Some(path))), None, vec![], engine::Options::default());
        assert_eq!(
            (again.radios()[0].amp_on, again.radios()[0].amp_gain_db, again.radios()[0].amp_rated_w),
            (false, 13.0, 100.0)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_radio_marked_receive_only() {
        let dir = std::env::temp_dir().join(format!("hl2trx-station-rxonly-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Config::open(Arc::new(Db::open(Some(path.clone()))), None)
            .set_name(&[0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14], Some("bench".into()));
        let st = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        let id = st.radios()[0].id;
        assert!(!st.radios()[0].marked_receive_only);
        let mut ev = st.subscribe();
        st.set_receive_only(id, true).unwrap();
        assert!(matches!(ev.try_recv(), Ok(StationEvent::Changed)));
        let r = &st.radios()[0];
        assert!(r.marked_receive_only && r.receive_only && !r.can_transmit);
        assert!(st.set_receive_only(999, true).is_err());

        let again = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        assert!(again.radios()[0].marked_receive_only, "kept across a restart");
        again.set_receive_only(again.radios()[0].id, false).unwrap();
        assert!(
            !Station::new(Arc::new(Db::open(Some(path))), None, vec![], engine::Options::default()).radios()[0]
                .marked_receive_only
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The receive filters set from the panel: the rest of the OC settings (the board, a band's pins, the
    /// transverters) kept as they were.
    #[test]
    fn the_receive_filters_keep_the_rest() {
        let dir = std::env::temp_dir().join(format!("hl2trx-station-rxfilter-{}", std::process::id()));
        let path = dir.join("hl2trx.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Config::open(Arc::new(Db::open(Some(path.clone()))), None)
            .set_name(&[0, 0x1c, 0xc0, 0xa2, 0x3f, 0x14], Some("bench".into()));
        let st = Station::new(Arc::new(Db::open(Some(path.clone()))), None, vec![], engine::Options::default());
        let id = st.radios()[0].id;
        let mut oc = engine::oc::OcConfig::default();
        oc.bands.insert("20m".into(), engine::oc::BandOc { ant_rx: Some(2), ..Default::default() });
        let x = engine::oc::Transverter {
            name: "2m".into(),
            rf_hz: 144e6,
            if_hz: 28e6,
            width_hz: 2e6,
            ..Default::default()
        };
        st.set_oc(id, engine::FilterBoard::N2adr, oc.clone(), vec![x.clone()]).unwrap();
        st.set_rx_filter(id, engine::oc::RxFilter::Manual, true, 0x08).unwrap();
        let r = &st.radios()[0];
        assert_eq!(r.filter_board, engine::FilterBoard::N2adr);
        assert_eq!((r.oc.rx_filter, r.oc.rx_hpf, r.oc.rx_lpf), (engine::oc::RxFilter::Manual, true, 0x08));
        assert_eq!(r.oc.bands, oc.bands);
        assert_eq!(r.transverters, vec![x]);
        assert!(st.set_rx_filter(id, engine::oc::RxFilter::Manual, false, 0x0c).is_err(), "one low-pass");
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// An engine as a steal sees it: what was asked of it, in order. Keyed until it's unkeyed (off the air 50 ms
    /// later), or for good (`stuck`).
    struct FakeEngine {
        calls: Mutex<Vec<&'static str>>,
        off_at: Mutex<Option<Instant>>,
        stuck: bool,
        stopped: std::sync::atomic::AtomicBool,
    }

    impl FakeEngine {
        fn new(stuck: bool) -> FakeEngine {
            FakeEngine { calls: Mutex::new(vec![]), off_at: Mutex::new(None), stuck, stopped: Default::default() }
        }
    }

    impl Quiet for FakeEngine {
        fn unkey(&self) {
            self.calls.lock().push("unkey");
            if !self.stuck {
                *self.off_at.lock() = Some(Instant::now() + Duration::from_millis(50));
            }
        }
        fn on_air(&self) -> bool {
            let on = !self.stopped.load(std::sync::atomic::Ordering::SeqCst)
                && self.off_at.lock().is_none_or(|t| Instant::now() < t);
            self.calls.lock().push(if on { "on air" } else { "off the air" });
            on
        }
        fn shutdown(&self) {
            self.calls.lock().push("shutdown");
            self.stopped.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        fn stopped(&self) -> bool {
            self.stopped.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn record(lease: Option<Lease<FakeEngine>>) -> Record<FakeEngine> {
        Record {
            id: 7,
            mac: [0, 0x1c, 0xc0, 0xa2, 0x3f, 0x15],
            name: None,
            address: Some(Ipv4Addr::new(192, 0, 2, 67)),
            reply: None,
            last_seen: None,
            answering: true,
            saved: true,
            receive_only: false,
            removed: false,
            lease,
            starting: false,
            flashing: false,
            readdressing: false,
            twin: None,
        }
    }

    fn quiet_station(what: &str) -> (Arc<Station>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("hl2trx-station-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (Station::new(Arc::new(Db::open(Some(dir.join("hl2trx.db")))), None, vec![], engine::Options::default()), dir)
    }

    /// A steal: the holder's lease taken (the radio starting meanwhile, so no one else takes it); its clients told
    /// who took it; its transmitter off the air before its engine stops; then the radio held by the thief.
    #[test]
    fn a_steal_takes_the_holder_off_the_air_then_binds_the_thief() {
        let alice = Arc::new(FakeEngine::new(false));
        let mut r = record(Some(Lease::new("alice", 1, alice.clone())));
        assert!(r.seize("alice").unwrap().is_none(), "one's own radio: an ordinary take");
        assert!(record(None).seize("bob").unwrap().is_none(), "a free radio: an ordinary take");
        let mut nowhere = record(Some(Lease::new("alice", 1, alice.clone())));
        nowhere.address = None;
        assert!(matches!(nowhere.seize("bob"), Err(TakeError::Offline)) && nowhere.lease.is_some());

        let l = r.seize("bob").unwrap().expect("alice's lease");
        assert_eq!(l.user, "alice");
        assert!(r.lease.is_none());
        assert_eq!(r.availability(), Availability::Starting, "no one else takes it while it changes hands");

        let (st, dir) = quiet_station("steal");
        let mut ev = st.subscribe();
        st.hand_over(7, l, "bob");
        match ev.try_recv() {
            Ok(StationEvent::Unbound { radio: 7, user, reason }) => {
                assert_eq!(user, "alice");
                assert_eq!(reason, UnbindReason::Stolen("bob".into()));
            }
            e => panic!("alice's clients unbound first, not {e:?}"),
        }
        assert!(matches!(ev.try_recv(), Ok(StationEvent::Changed)));
        let calls = alice.calls.lock().clone();
        assert_eq!(calls[0], "unkey");
        let off = calls.iter().position(|c| *c == "off the air").expect("off the air");
        let down = calls.iter().position(|c| *c == "shutdown").expect("shut down");
        assert!(off < down, "unkeyed before the engine stopped: {calls:?}");
        assert!(calls[..off].iter().skip(1).all(|c| *c == "on air"));

        r.lease = Some(Lease::new("bob", 2, Arc::new(FakeEngine::new(false))));
        r.starting = false;
        let e = r.entry();
        assert_eq!(e.availability, Availability::InUse);
        assert_eq!(e.holder.map(|h| (h.user, h.clients)), Some(("bob".to_string(), 1)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Diversity partners: pages attach to the user's own radio, never to its partner; a partner is found by the
    /// radio it partners and its user; one whose radio its user no longer holds (released, stolen, switched) is let go;
    /// the list shows whose partner it is.
    #[test]
    fn a_diversity_partner_is_never_attached_and_goes_with_its_radio() {
        let rec = |id: u32, lease: Option<Lease<FakeEngine>>| Record { id, ..record(lease) };
        let e = || Arc::new(FakeEngine::new(false));
        let mut rs = vec![
            rec(1, Some(Lease::partner("alice", 2, e()))),
            rec(2, Some(Lease::new("alice", 1, e()))),
            rec(3, Some(Lease::new("bob", 2, e()))),
            rec(4, None),
        ];
        assert_eq!(own_of(&rs, "alice"), Some(1), "radio 2, not its partner (listed first)");
        assert_eq!(own_of(&rs, "bob"), Some(2));
        assert_eq!(own_of(&rs, "carol"), None);
        assert_eq!(partners_of(&rs, 2, "alice"), [1]);
        assert!(partners_of(&rs, 2, "bob").is_empty() && partners_of(&rs, 3, "alice").is_empty());
        assert!(orphans(&rs).is_empty());
        assert_eq!(rs[0].entry().partner_of, Some(2));
        assert_eq!(rs[0].entry().availability, Availability::InUse);
        assert_eq!(rs[0].entry().holder.map(|h| (h.user, h.clients)), Some(("alice".into(), 0)));
        assert_eq!(rs[1].entry().partner_of, None);
        // Alice's radio released, or taken by Bob: the partner is an orphan.
        rs[1].lease = None;
        assert_eq!(orphans(&rs), [1]);
        rs[1].lease = Some(Lease::new("bob", 9, e()));
        assert_eq!(orphans(&rs), [1]);
        // Alice holding radio 2 as someone's partner herself doesn't count as holding it.
        rs[1].lease = Some(Lease::partner("alice", 4, e()));
        assert_eq!(orphans(&rs), [0, 1].map(|i| rs[i].id));
    }

    #[test]
    fn a_hold_beside_a_radio_is_shared_by_diversity_and_receivers() {
        let e = || Arc::new(FakeEngine::new(false));
        // diversity alone: let go when it stops
        let mut l = Lease::beside("alice", 2, e(), true, None, Some(2));
        assert_eq!(l.drop_div(), (true, false));
        // receivers alone: let go when the last session's go, not before
        let mut l = Lease::beside("alice", 2, e(), false, Some(10), None);
        l.holders.insert(11);
        assert!(!l.drop_holder(10));
        assert!(!l.drop_holder(10), "(the same session again: no change)");
        assert!(l.drop_holder(11));
        // both: diversity stopping keeps it for the receivers (its filters its own again)
        let mut l = Lease::beside("alice", 2, e(), true, Some(10), Some(2));
        assert_eq!(l.drop_div(), (false, true));
        assert!(l.drop_holder(10));
        // both, the receivers going first: kept for diversity
        let mut l = Lease::beside("alice", 2, e(), true, Some(10), Some(2));
        assert!(!l.drop_holder(10));
        assert_eq!(l.drop_div(), (true, false));
        // receivers only, diversity never on it: its release leaves it (and its filters) alone
        let mut l = Lease::beside("alice", 2, e(), false, Some(10), None);
        assert_eq!(l.drop_div(), (false, false));
        assert!(l.drop_holder(10));
    }

    #[test]
    fn a_radio_beside_another_tunes_by_its_clock_only_when_wired_to_it() {
        let rec = |id: u32, lease: Option<Lease<FakeEngine>>| Record { id, ..record(lease) };
        let rs = vec![
            rec(1, Some(Lease::new("alice", 1, Arc::new(FakeEngine::new(false))))),
            rec(2, Some(Lease::beside("alice", 1, Arc::new(FakeEngine::new(false)), false, Some(9), Some(1)))),
            rec(3, Some(Lease::beside("alice", 1, Arc::new(FakeEngine::new(false)), false, Some(9), None))),
        ];
        let cal = |id: u32| Some((id as f64 * 0.1, id as f32));
        // a change to radio 1's calibration reaches 1 and 2 (on its clock), not 3 (its own crystal)
        let t = cal_targets(&rs, 1, cal);
        assert_eq!(t.iter().map(|(_, ppm, trim)| (*ppm, *trim)).collect::<Vec<_>>(), [(0.1, 1.0), (0.1, 2.0)]);
        // 3's own calibration reaches only 3, with its own ppm
        let t = cal_targets(&rs, 3, cal);
        assert_eq!(t.iter().map(|(_, ppm, trim)| (*ppm, *trim)).collect::<Vec<_>>(), [(0.30000000000000004, 3.0)]);
    }

    /// Calibration with a diversity partner: a change to the radio retunes its partner by it (the partner's own trim
    /// kept); a change to the partner's own keeps its tuning by the radio's; others are untouched.
    #[test]
    fn a_partner_tunes_by_its_radios_calibration() {
        let rec = |id: u32, lease: Option<Lease<FakeEngine>>| Record { id, ..record(lease) };
        let (ea, eb, ec) =
            (Arc::new(FakeEngine::new(false)), Arc::new(FakeEngine::new(false)), Arc::new(FakeEngine::new(false)));
        let rs = vec![
            rec(1, Some(Lease::new("alice", 1, ea.clone()))),
            rec(2, Some(Lease::partner("alice", 1, eb.clone()))),
            rec(3, Some(Lease::new("bob", 2, ec.clone()))),
            rec(4, None),
        ];
        let cal = |id: u32| Some(([0.0, -1.5, 2.25, 0.5, 9.0][id as usize], [0.0, 1.0, -2.0, 3.0, 4.0][id as usize]));
        let got = |v: Vec<(Arc<FakeEngine>, f64, f32)>| {
            v.into_iter()
                .map(|(e, p, t)| {
                    let who = if Arc::ptr_eq(&e, &ea) {
                        "a"
                    } else if Arc::ptr_eq(&e, &eb) {
                        "b"
                    } else {
                        "c"
                    };
                    (who, p, t)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(got(cal_targets(&rs, 1, cal)), [("a", -1.5, 1.0), ("b", -1.5, -2.0)], "A's change reaches B");
        assert_eq!(got(cal_targets(&rs, 2, cal)), [("b", -1.5, -2.0)], "B's own: still tuned by A's");
        assert_eq!(got(cal_targets(&rs, 3, cal)), [("c", 0.5, 3.0)]);
        assert!(cal_targets(&rs, 4, cal).is_empty(), "not running");
    }

    /// A client attached to nothing goes unannounced: a page with no radio detaches at every change it hears of, so
    /// announcing that had the server send it the radios thousands of times a second.
    #[test]
    fn detaching_from_nothing_is_no_change() {
        let (st, dir) = quiet_station("detach");
        let mut ev = st.subscribe();
        st.detach(5);
        assert!(ev.try_recv().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A transmitter that won't unkey is waited for only so long: the shutdown cuts it.
    #[test]
    fn a_steal_cuts_a_transmitter_that_stays_keyed() {
        let e = FakeEngine::new(true);
        let t = Instant::now();
        assert!(!quieten(&e), "still keyed when the wait ran out");
        assert!(t.elapsed() >= STEAL_UNKEY);
        let calls = e.calls.lock().clone();
        assert_eq!(calls.first(), Some(&"unkey"));
        assert_eq!(calls.last(), Some(&"shutdown"));
        assert!(e.stopped());
    }
}
