//! CAT: a rigctld (Hamlib NET rigctl, model 2) port for WSJT-X, fldigi, loggers and the like.
//!
//! The radio's VFOs, split, XIT and PTT are the operator's browser's (its controls, its PTT lease and protections),
//! so the browser serves CAT: it tells the server what the radio is doing (`CatState`, the moment it changes, read
//! here to answer the programs' questions at once) and carries out the changes the server relays to it (`CatCommand`,
//! answered with a `CatResult`). Whether the radio is keyed, and the power and SWR while it is, come from its
//! transmitter here instead (`live`): programs see it key and let go the moment the radio says, not when the browser
//! next speaks. The latest browser to offer CAT serves it. PTT keeps the browser's lease and protections, but the
//! lease is renewed here while a program holds PTT (the browser may be hidden behind the program, its timers slowed):
//! the program's connection is the liveness. A program whose connection drops with PTT on has it released, and the
//! renewals stop with it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use wire::pb;
use wire::pb::cat_command::Op;

/// Hamlib's error codes (negated in replies).
pub mod err {
    pub const EINVAL: i32 = -1;
    pub const ENIMPL: i32 = -4;
    pub const ETIMEOUT: i32 = -5;
    pub const ERJCTED: i32 = -9;
    pub const ENAVAIL: i32 = -11;
}

/// How long a change may take the browser.
const ANSWER_WITHIN: Duration = Duration::from_secs(3);
/// Programs at once, and a command line's length.
const MAX_CONNECTIONS: usize = 8;
const MAX_LINE: usize = 1024;

// ---------------------------------------------------------------------------------------------------------------
// The hub: which browser serves CAT, what it last said, and the commands waiting for its answer.

struct Target {
    client: u64,
    user: String,
    state: pb::CatState,
    tx: mpsc::UnboundedSender<pb::CatCommand>,
    pending: HashMap<u32, oneshot::Sender<(i32, String)>>,
}

/// Whether a browser serves CAT: the CAT ports listen while one does (and a little after it goes: a page reloading).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Serving {
    Yes,
    /// Switched off (or never on): the ports close now.
    Off,
    /// The serving browser went (closed, reloading, its link lost): the ports close if none serves within GRACE.
    Gone,
}

/// How long the CAT ports stay open after the serving browser goes.
pub const GRACE: Duration = Duration::from_secs(10);

pub struct CatHub {
    inner: Mutex<(Option<Target>, u32)>,
    /// The browsers whose CAT is on (serving or not): only a browser's turning it on takes it from another.
    on: Mutex<std::collections::HashSet<u64>>,
    serving: watch::Sender<Serving>,
    /// Programs holding PTT on now.
    held: std::sync::atomic::AtomicUsize,
    /// The state as it changes (None: nobody serves CAT), for TCI's notifications.
    changes: watch::Sender<Option<pb::CatState>>,
    /// The receive VFO's audio, mono at 48 kHz, while a program listens (TCI), and how many do.
    audio: broadcast::Sender<Arc<Vec<f32>>>,
    listeners: std::sync::atomic::AtomicUsize,
    /// (the upsampler: to 48 kHz from the receiver's rate)
    audio_up: Mutex<Option<crate::tci::Upsampler>>,
    /// Each user's transmitter, for a program's own audio (TCI): every radio's hub shares one (`Links`).
    tx_audio: TxRoutes,
    /// Who serves it and how many programs are on its CAT ports, for the pages' buttons.
    info: watch::Sender<CatInfo>,
    /// The programs on its CAT ports, by address (in the order they came).
    peers: Mutex<Vec<std::net::SocketAddr>>,
    /// The user whose browser last served it, and a count that goes up when another user's does: the radio has
    /// changed hands, and its programs are disconnected (a program never acts for a session it didn't connect to).
    last_user: Mutex<Option<String>>,
    holder: watch::Sender<u64>,
    /// Each session's radio (its engine), for a program's I/Q (TCI): the serving browser's.
    engines: Mutex<HashMap<u64, Arc<engine::Engine>>>,
}

impl Default for CatHub {
    fn default() -> Self {
        CatHub {
            inner: Mutex::new((None, 0)),
            on: Default::default(),
            serving: watch::channel(Serving::Off).0,
            held: Default::default(),
            changes: watch::channel(None).0,
            audio: broadcast::channel(64).0,
            listeners: Default::default(),
            audio_up: Mutex::new(None),
            tx_audio: Default::default(),
            info: watch::channel(CatInfo::default()).0,
            peers: Mutex::default(),
            last_user: Mutex::new(None),
            holder: watch::channel(0).0,
            engines: Mutex::new(HashMap::new()),
        }
    }
}

/// Each user's transmitter, for a program's own audio (TCI).
pub type TxRoutes = Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Vec<f32>>>>>;

/// A hub's state for the pages: the browser serving it (its client), and the programs on its CAT ports.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CatInfo {
    pub serving: Option<u64>,
    pub programs: u32,
}

impl CatHub {
    pub fn new() -> Arc<CatHub> {
        Arc::new(CatHub::default())
    }

    /// One radio's hub, its programs' audio routed through `routes` (shared by every radio's).
    pub fn with_routes(routes: TxRoutes) -> Arc<CatHub> {
        Arc::new(CatHub { tx_audio: routes, ..CatHub::default() })
    }

    /// Who serves it and the programs on its CAT ports, now and as it changes.
    pub fn info(&self) -> watch::Receiver<CatInfo> {
        self.info.subscribe()
    }

    /// Changes when another user's browser serves it: its programs then go.
    pub fn holder(&self) -> watch::Receiver<u64> {
        self.holder.subscribe()
    }

    fn set_serving(&self, client: Option<u64>) {
        self.info.send_if_modified(|i| std::mem::replace(&mut i.serving, client) != client);
    }

    /// The addresses of the programs on its CAT ports.
    pub fn peers(&self) -> Vec<std::net::SocketAddr> {
        self.peers.lock().clone()
    }

    /// A program connected (or went).
    fn connected(&self, peer: std::net::SocketAddr, on: bool) {
        {
            let mut p = self.peers.lock();
            if on {
                p.push(peer);
            } else if let Some(k) = p.iter().position(|x| *x == peer) {
                p.remove(k);
            }
        }
        self.programs(if on { 1 } else { -1 });
    }

    fn programs(&self, delta: i32) {
        self.info.send_modify(|i| i.programs = i.programs.saturating_add_signed(delta));
    }

    /// Whether a browser serves CAT, now and as it changes.
    pub fn serving(&self) -> watch::Receiver<Serving> {
        self.serving.subscribe()
    }

    /// The state, now and as it changes.
    pub fn watch(&self) -> watch::Receiver<Option<pb::CatState>> {
        self.changes.subscribe()
    }

    /// Listen to the receive VFO's audio (mono, 48 kHz); `unlisten` when done.
    pub fn listen(&self) -> broadcast::Receiver<Arc<Vec<f32>>> {
        self.listeners.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.audio.subscribe()
    }
    pub fn unlisten(&self) {
        let _ =
            self.listeners.try_update(std::sync::atomic::Ordering::AcqRel, std::sync::atomic::Ordering::Acquire, |n| {
                n.checked_sub(1)
            });
    }

    /// Whether this session's receiver `rx` is the one a program listens to.
    pub fn wants_audio(&self, client: u64, rx: u32) -> bool {
        self.listeners.load(std::sync::atomic::Ordering::Acquire) > 0
            && self.inner.lock().0.as_ref().is_some_and(|t| t.client == client && t.state.rx_id == rx)
    }

    /// The receive VFO's audio (interleaved when stereo, at 12, 24 or 48 kHz): mono, raised to 48 kHz, to the
    /// listeners.
    pub fn audio(&self, samples: &[f32], rate: u32, channels: u8) {
        let ch = channels.max(1) as usize;
        let up = (48_000 / rate.clamp(12_000, 48_000)) as usize;
        let mono: Vec<f32> = samples.chunks_exact(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect();
        let mut g = self.audio_up.lock();
        if g.as_ref().is_none_or(|u| u.factor() != up) {
            *g = Some(crate::tci::Upsampler::new(up));
        }
        let _ = self.audio.send(Arc::new(g.as_mut().unwrap().run(&mono)));
    }

    /// A user's transmitter takes a program's audio through `tx`.
    pub fn tx_audio_route(&self, user: &str, tx: mpsc::UnboundedSender<Vec<f32>>) {
        self.tx_audio.lock().insert(user.to_string(), tx);
    }

    /// Its session ended (the route goes only if it is still that session's: a second tab may have taken it).
    pub fn tx_audio_unroute(&self, user: &str, tx: &mpsc::UnboundedSender<Vec<f32>>) {
        let mut m = self.tx_audio.lock();
        if m.get(user).is_some_and(|t| t.same_channel(tx)) {
            m.remove(user);
        }
    }

    /// A program's audio (mono, 48 kHz) to the serving browser's user's transmitter.
    pub fn tx_audio(&self, samples: Vec<f32>) -> bool {
        let Some(user) = self.inner.lock().0.as_ref().map(|t| t.user.clone()) else { return false };
        self.tx_audio.lock().get(&user).is_some_and(|t| t.send(samples).is_ok())
    }

    /// A browser's state: turning CAT on makes it the one serving CAT (in place of any other), off stops it serving.
    /// A browser that has had it on all along serves only if nobody does: two browsers of one session both have CAT
    /// on (it's the session's setting), and each update of theirs taking it from the other would swap it back and
    /// forth (and give programs the other's frequency).
    pub fn update(&self, client: u64, user: &str, state: pb::CatState, tx: &mpsc::UnboundedSender<pb::CatCommand>) {
        let mut g = self.inner.lock();
        let mine = g.0.as_ref().is_some_and(|t| t.client == client);
        if !state.on {
            self.on.lock().remove(&client);
            if mine {
                g.0 = None;
                self.changes.send_replace(None);
                self.serving.send_replace(Serving::Off);
                self.set_serving(None);
            }
            return;
        }
        let turned_on = self.on.lock().insert(client);
        if !mine && g.0.is_some() && !turned_on {
            return;
        }
        self.changes.send_replace(Some(state.clone()));
        self.serving.send_if_modified(|s| std::mem::replace(s, Serving::Yes) != Serving::Yes);
        if mine {
            g.0.as_mut().unwrap().state = state;
        } else {
            if g.0.is_some() {
                tracing::info!("CAT: another browser serves it now");
            }
            let was = self.last_user.lock().replace(user.to_string());
            if was.is_some_and(|w| w != user) {
                tracing::info!(
                    "CAT: {user}'s session serves the radio now: the programs connected for the last are disconnected"
                );
                self.holder.send_modify(|n| *n += 1);
            }
            g.0 = Some(Target { client, user: user.to_string(), state, tx: tx.clone(), pending: HashMap::new() });
            self.set_serving(Some(client));
        }
    }

    /// A session took a radio (Some) or let it go (None).
    pub fn bind(&self, client: u64, engine: Option<Arc<engine::Engine>>) {
        let mut m = self.engines.lock();
        match engine {
            Some(e) => m.insert(client, e),
            None => m.remove(&client),
        };
    }

    /// The radio of the browser serving CAT (None: nobody serves it, or its session holds no radio).
    pub fn engine(&self) -> Option<Arc<engine::Engine>> {
        let client = self.inner.lock().0.as_ref().map(|t| t.client)?;
        self.engines.lock().get(&client).filter(|e| !e.is_stopped()).cloned()
    }

    /// The radio while any page holds it (the one serving CAT's first): what HPSDR programs use, which need a page
    /// open on the radio and nothing else of the pages.
    pub fn radio_engine(&self) -> Option<Arc<engine::Engine>> {
        self.engine().or_else(|| self.engines.lock().values().find(|e| !e.is_stopped()).cloned())
    }

    /// The browser's session ended.
    pub fn gone(&self, client: u64) {
        self.engines.lock().remove(&client);
        self.on.lock().remove(&client);
        let mut g = self.inner.lock();
        if g.0.as_ref().is_some_and(|t| t.client == client) {
            g.0 = None;
            self.changes.send_replace(None);
            self.serving.send_replace(Serving::Gone);
            self.set_serving(None);
        }
    }

    /// Whether `user`'s transmitter lease is to be renewed for CAT: a program holds PTT and `user`'s browser serves
    /// CAT.
    pub fn renews_for(&self, user: &str) -> bool {
        self.held.load(std::sync::atomic::Ordering::Acquire) > 0
            && self.inner.lock().0.as_ref().is_some_and(|t| t.user == user)
    }

    pub(crate) fn hold(&self, on: bool) {
        use std::sync::atomic::Ordering::AcqRel;
        if on {
            self.held.fetch_add(1, AcqRel);
        } else {
            let _ = self.held.try_update(AcqRel, std::sync::atomic::Ordering::Acquire, |n| n.checked_sub(1));
        }
    }

    /// What CAT answers from: the serving browser's state with its radio's transmitter laid over it (`live`).
    pub fn state(&self) -> Option<pb::CatState> {
        let st = self.inner.lock().0.as_ref().map(|t| t.state.clone())?;
        Some(self.live(st))
    }

    /// `st` with the serving radio's transmitter as it is now (none: as it is).
    pub fn live(&self, st: pb::CatState) -> pb::CatState {
        match self.engine() {
            Some(e) => live(st, &e.tx.status.lock()),
            None => st,
        }
    }

    /// Until the serving radio's transmitter changes: its keying the moment the radio reports it, its meters as they're
    /// published (none serving: never; the state's next change comes first).
    pub async fn tx_changed(&self) {
        match self.engine() {
            Some(e) => e.tx.notify.notified().await,
            None => std::future::pending().await,
        }
    }

    /// The browser's answer to a command.
    pub fn result(&self, client: u64, id: u32, code: i32, why: String) {
        let mut g = self.inner.lock();
        if let Some(t) = g.0.as_mut().filter(|t| t.client == client)
            && let Some(w) = t.pending.remove(&id)
        {
            let _ = w.send((code, why));
        }
    }

    /// Relay a change to the browser and wait for its answer.
    pub async fn command(&self, op: Op) -> (i32, String) {
        let (rx, id) = {
            let mut g = self.inner.lock();
            g.1 = g.1.wrapping_add(1);
            let id = g.1;
            let Some(t) = g.0.as_mut() else { return (err::ENAVAIL, "no browser serves CAT".into()) };
            let (w, rx) = oneshot::channel();
            if t.tx.send(pb::CatCommand { id, op: Some(op) }).is_err() {
                return (err::ENAVAIL, "the browser has gone".into());
            }
            t.pending.insert(id, w);
            (rx, id)
        };
        match tokio::time::timeout(ANSWER_WITHIN, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => (err::ENAVAIL, "the browser has gone".into()),
            Err(_) => {
                // (its answer, if it ever comes, has nobody to go to)
                if let Some(t) = self.inner.lock().0.as_mut() {
                    t.pending.remove(&id);
                }
                (err::ETIMEOUT, "the browser did not answer".into())
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The protocol: a line's commands, each answered from the state or turned into a change.

/// What a command needs.
#[derive(Debug, PartialEq)]
pub enum Act {
    /// The reply, as it goes out.
    Reply(String),
    /// A change for the browser; the reply follows its answer (`echo`: the extended-mode first line).
    Change {
        op: Op,
        echo: Option<String>,
    },
    Quit,
}

/// The modes offered: Hamlib's mode bits (AM CW USB LSB FM CWR AMS PKTLSB PKTUSB).
const MODES_MASK: &str = "0xeaf";
const MODE_NAMES: &str = "USB LSB CW CWR AM AMS FM PKTUSB PKTLSB";
const GET_LEVELS: &[(&str, u32)] = &[("SWR", 28), ("STRENGTH", 30), ("RFPOWER_METER", 32), ("RFPOWER_METER_WATTS", 39)];

/// The highest frequency a program may set (Hz): past the HL2's 38.4 MHz for a transverter's RF (the page turns it
/// into the IF, or refuses it).
pub const MAX_HZ: f64 = 10e9;

/// `dump_state` as Hamlib 4's netrigctl_open reads it (protocol 1): the HL2's receive range (to 38.4 MHz) and
/// transmit range (1.8–30 MHz, 5 W), the modes, steps, filters, ±9999 Hz RIT/XIT, the levels it reads, CAT PTT.
fn dump_state() -> String {
    let level_mask: u64 = GET_LEVELS.iter().fold(0, |m, (_, b)| m | (1u64 << b));
    let m = MODES_MASK;
    [
        "1".to_string(),
        "2".into(),
        "0".into(),
        format!("0.000000 38400000.000000 {m} -1 -1 0x3 0x0"),
        "0 0 0 0 0 0 0".into(),
        format!("1800000.000000 30000000.000000 {m} 1 5000 0x3 0x0"),
        "0 0 0 0 0 0 0".into(),
        format!("{m} 1"),
        format!("{m} 10"),
        format!("{m} 100"),
        format!("{m} 1000"),
        "0 0".into(),
        "0x82 500".into(),
        "0x82 250".into(),
        "0xc0c 2700".into(),
        "0xc0c 1800".into(),
        "0x201 6000".into(),
        "0x20 12000".into(),
        "0 0".into(),
        "9999".into(),
        "9999".into(),
        "0".into(),
        "0".into(),
        "".into(),
        "".into(),
        "0x0".into(),
        "0x0".into(),
        format!("0x{level_mask:x}"),
        "0x0".into(),
        "0x0".into(),
        "0x0".into(),
        "0x0".into(),
        "1".into(),
        "0x3".into(),
        "1".into(),
        "1".into(),
        "1".into(),
        "1".into(),
        "0".into(),
        "0".into(),
        "0".into(),
        "0".into(),
        "0".into(),
        "0".into(),
        "0".into(),
        "done".into(),
    ]
    .join("\n")
        + "\n"
}

fn rprt(code: i32) -> String {
    format!("RPRT {code}\n")
}

/// A reply to a question: `values` as (extended label, value); bare, the values alone.
/// The browser's state with the transmitter's own laid over it: PTT as the radio reports it (keyed: RF may be on, as
/// the page's own TX status says) and the forward power and SWR read while keyed. The browser tells the server what
/// it shows a quarter of a second apart at best, and far less often from a tab in the background; the transmitter's
/// status is here already, so programs see the radio key and let go the moment it does.
pub fn live(mut st: pb::CatState, tx: &engine::TxStatus) -> pb::CatState {
    st.ptt = tx.keyed;
    st.power_w = if tx.keyed { tx.fwd_w } else { f32::NAN };
    st.swr = if tx.keyed { tx.swr.unwrap_or(f32::NAN) } else { f32::NAN };
    st
}

fn values(name: &str, ext: bool, values: &[(&str, String)]) -> String {
    if ext {
        let mut s = format!("{name}:\n");
        for (l, v) in values {
            s += &format!("{l}: {v}\n");
        }
        s + &rprt(0)
    } else {
        values.iter().map(|(_, v)| format!("{v}\n")).collect()
    }
}

/// Short command letters to their long names.
fn long_name(c: char) -> Option<&'static str> {
    Some(match c {
        'f' => "get_freq",
        'F' => "set_freq",
        'm' => "get_mode",
        'M' => "set_mode",
        'v' => "get_vfo",
        'V' => "set_vfo",
        't' => "get_ptt",
        'T' => "set_ptt",
        's' => "get_split_vfo",
        'S' => "set_split_vfo",
        'i' => "get_split_freq",
        'I' => "set_split_freq",
        'x' => "get_split_mode",
        'X' => "set_split_mode",
        'k' => "get_split_freq_mode",
        'K' => "set_split_freq_mode",
        'j' => "get_rit",
        'J' => "set_rit",
        'z' => "get_xit",
        'Z' => "set_xit",
        'l' => "get_level",
        'L' => "set_level",
        'u' => "get_func",
        'U' => "set_func",
        '_' => "get_info",
        '1' => "dump_caps",
        '3' => "dump_conf",
        'q' | 'Q' => "quit",
        _ => return None,
    })
}

fn is_vfo(s: &str) -> bool {
    matches!(s.to_ascii_uppercase().as_str(), "VFOA" | "VFOB" | "MAIN" | "SUB" | "CURRVFO" | "TX" | "RX" | "VFOC")
}

/// Whether a VFO token names the transmit VFO (B / SUB / TX).
fn is_tx_vfo(s: &str) -> bool {
    matches!(s.to_ascii_uppercase().as_str(), "VFOB" | "SUB" | "TX")
}

/// A line's commands (`;` separates several; a leading `+` asks for extended replies).
pub fn handle_line(line: &str, st: Option<&pb::CatState>) -> Vec<Act> {
    let mut line = line.trim();
    let mut ext = false;
    if let Some(r) = line.strip_prefix('+') {
        ext = true;
        line = r.trim_start();
    }
    if line.is_empty() {
        return vec![];
    }
    line.split(';').map(str::trim).filter(|c| !c.is_empty()).map(|c| command(c, ext, st)).collect()
}

/// One command.
pub fn command(cmd: &str, ext: bool, st: Option<&pb::CatState>) -> Act {
    let (name, rest) = if let Some(long) = cmd.strip_prefix('\\') {
        match long.split_once(char::is_whitespace) {
            Some((n, r)) => (n.to_string(), r.trim()),
            None => (long.to_string(), ""),
        }
    } else {
        let mut ch = cmd.chars();
        let c = ch.next().unwrap();
        match long_name(c) {
            Some(n) => (n.to_string(), ch.as_str().trim()),
            None => return Act::Reply(rprt(err::ENIMPL)),
        }
    };
    let mut args: Vec<&str> = rest.split_whitespace().collect();
    // An optional leading VFO (sent by programs in VFO mode): B is the transmit VFO.
    let tx = args.first().is_some_and(|a| is_vfo(a)) && is_tx_vfo(args.remove(0));
    let echo = ext.then(|| format!("{name}: {}", rest));
    let change = |op: Op| Act::Change { op, echo: echo.clone() };
    let need = |st: Option<&pb::CatState>| st.cloned();
    let n = name.as_str();

    // Questions with fixed answers.
    match n {
        "dump_state" => return Act::Reply(dump_state() + if ext { "RPRT 0\n" } else { "" }),
        "chk_vfo" => return Act::Reply(values(n, ext, &[("VFO Mode", "0".into())])),
        "get_powerstat" => return Act::Reply(values(n, ext, &[("Power Status", "1".into())])),
        "get_lock_mode" => {
            return Act::Reply(if ext {
                values(n, ext, &[("Lock Mode", "0".into())])
            } else {
                "0\n".to_string() + &rprt(0)
            });
        }
        "hamlib_version" => {
            return Act::Reply(if ext {
                values(n, ext, &[("Hamlib Version", "hl2trx".into())])
            } else {
                "hl2trx\n".to_string() + &rprt(0)
            });
        }
        "get_info" => return Act::Reply(values(n, ext, &[("Info", "Hermes-Lite 2 (hl2trx)".into())])),
        "get_modes" => return Act::Reply(values(n, ext, &[("Modes", MODE_NAMES.into())])),
        "get_vfo" => return Act::Reply(values(n, ext, &[("VFO", "VFOA".into())])),
        "get_trn" => return Act::Reply(values(n, ext, &[("Transceive", "0".into())])),
        "get_twiddle" | "get_cache" => return Act::Reply(values(n, ext, &[("Value", "0".into())])),
        "dump_conf" => return Act::Reply("done\n".into()),
        "quit" | "halt" => return Act::Quit,
        // Accepted, nothing to do: VFO selection (A receives, B transmits), the program's announcements.
        "set_vfo" | "set_vfo_opt" | "client_version" | "set_trn" | "set_powerstat" | "set_lock_mode"
        | "set_twiddle" | "set_cache" | "password" => {
            if n == "set_powerstat" && args.first().is_some_and(|a| *a != "1") {
                return Act::Reply(rprt(err::ERJCTED));
            }
            if n == "set_lock_mode" && args.first().is_some_and(|a| *a != "0") {
                return Act::Reply(rprt(err::ERJCTED));
            }
            return Act::Reply(echo.map(|e| e + "\n").unwrap_or_default() + &rprt(0));
        }
        "get_vfo_list" => return Act::Reply(values(n, ext, &[("VFOs", "VFOA VFOB".into())])),
        _ => {}
    }

    // Changes.
    let num = |i: usize| args.get(i).and_then(|a| a.parse::<f64>().ok()).filter(|v| v.is_finite());
    match n {
        "set_freq" | "set_split_freq" => {
            let Some(hz) = num(0).filter(|&h| (0.0..=crate::cat::MAX_HZ).contains(&h)) else {
                return Act::Reply(rprt(err::EINVAL));
            };
            return change(Op::Freq(pb::CatFreq { tx: tx || n == "set_split_freq", hz: hz.round() as u64 }));
        }
        "set_mode" | "set_split_mode" => {
            let Some(m) = args.first().map(|m| m.to_ascii_uppercase()) else { return Act::Reply(rprt(err::EINVAL)) };
            if m == "?" {
                return Act::Reply(MODE_NAMES.to_string() + "\n");
            }
            if !MODE_NAMES.split(' ').any(|x| x == m) {
                return Act::Reply(rprt(err::EINVAL));
            }
            let pb_hz = num(1).map(|v| v.max(0.0) as u32).unwrap_or(0);
            return change(Op::Mode(pb::CatMode { tx: tx || n == "set_split_mode", mode: m, passband: pb_hz }));
        }
        "set_split_freq_mode" => {
            // (freq, mode, passband: the frequency now, the mode as a second change would be needed; programs send
            // them separately as well)
            let Some(hz) = num(0).filter(|&h| (0.0..=crate::cat::MAX_HZ).contains(&h)) else {
                return Act::Reply(rprt(err::EINVAL));
            };
            return change(Op::Freq(pb::CatFreq { tx: true, hz: hz.round() as u64 }));
        }
        "set_ptt" => {
            let Some(v) = num(0) else { return Act::Reply(rprt(err::EINVAL)) };
            return change(Op::Ptt(v != 0.0));
        }
        "set_split_vfo" => {
            let Some(v) = num(0) else { return Act::Reply(rprt(err::EINVAL)) };
            return change(Op::Split(v != 0.0));
        }
        "set_rit" | "set_xit" => {
            let Some(v) = num(0).filter(|v| v.abs() <= 9999.0) else { return Act::Reply(rprt(err::EINVAL)) };
            return change(if n == "set_rit" { Op::RitHz(v as i32) } else { Op::XitHz(v as i32) });
        }
        "set_level" | "set_func" | "get_func" => return Act::Reply(rprt(err::ENAVAIL)),
        _ => {}
    }

    // Questions about the radio.
    let Some(s) = need(st) else {
        return Act::Reply(if n.starts_with("get_") { rprt(err::ENAVAIL) } else { rprt(err::ENIMPL) });
    };
    let (hz, mode, pbw) = if tx { (s.tx_hz, &s.tx_mode, s.tx_passband) } else { (s.rx_hz, &s.rx_mode, s.rx_passband) };
    Act::Reply(match n {
        "get_freq" => values(n, ext, &[("Frequency", hz.to_string())]),
        "get_mode" => values(n, ext, &[("Mode", mode.clone()), ("Passband", pbw.to_string())]),
        "get_ptt" => values(n, ext, &[("PTT", u8::from(s.ptt).to_string())]),
        "get_split_vfo" => values(
            n,
            ext,
            &[("Split", u8::from(s.split).to_string()), ("TX VFO", if s.split { "VFOB" } else { "VFOA" }.into())],
        ),
        "get_split_freq" => values(n, ext, &[("TX Frequency", s.tx_hz.to_string())]),
        "get_split_mode" => {
            values(n, ext, &[("TX Mode", s.tx_mode.clone()), ("TX Passband", s.tx_passband.to_string())])
        }
        "get_split_freq_mode" => values(
            n,
            ext,
            &[
                ("TX Frequency", s.tx_hz.to_string()),
                ("TX Mode", s.tx_mode.clone()),
                ("TX Passband", s.tx_passband.to_string()),
            ],
        ),
        "get_rit" => values(n, ext, &[("RIT", s.rit_hz.to_string())]),
        "get_xit" => values(n, ext, &[("XIT", s.xit_hz.to_string())]),
        "get_vfo_info" => values(
            n,
            ext,
            &[
                ("Freq", hz.to_string()),
                ("Mode", mode.clone()),
                ("Width", pbw.to_string()),
                ("Split", u8::from(s.split).to_string()),
                ("SatMode", "0".into()),
            ],
        ),
        "get_level" => {
            let which = args.first().map(|a| a.to_ascii_uppercase()).unwrap_or_default();
            let v = match which.as_str() {
                "STRENGTH" if s.strength_db.is_finite() => format!("{}", s.strength_db.round() as i32),
                "STRENGTH" => "-54".into(),
                "SWR" => format!("{:.2}", if s.swr.is_finite() { s.swr } else { 1.0 }),
                "RFPOWER_METER" => {
                    format!("{:.3}", if s.power_w.is_finite() { (s.power_w / 5.0).clamp(0.0, 1.0) } else { 0.0 })
                }
                "RFPOWER_METER_WATTS" => format!("{:.2}", if s.power_w.is_finite() { s.power_w } else { 0.0 }),
                "?" => GET_LEVELS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(" "),
                _ => return Act::Reply(rprt(err::ENAVAIL)),
            };
            values(n, ext, &[(if which == "?" { "Levels" } else { which.as_str() }, v)])
        }
        "get_dcd" => values(n, ext, &[("DCD", "0".into())]),
        "dump_caps" => rprt(err::ENIMPL),
        _ => rprt(err::ENIMPL),
    })
}

/// Whether a connection's first line (or Kenwood command) is an HTTP request.
pub fn looks_like_http(first: &str) -> bool {
    let t = first.trim_start();
    ["GET ", "POST ", "PUT ", "HEAD ", "OPTIONS ", "DELETE ", "PATCH ", "CONNECT ", "TRACE "]
        .iter()
        .any(|m| t.starts_with(m))
        || t.contains(" HTTP/1.")
}

/// The reply to a change, once the browser has answered.
pub fn change_reply(echo: Option<String>, code: i32) -> String {
    echo.map(|e| e + "\n").unwrap_or_default() + &rprt(code)
}

// ---------------------------------------------------------------------------------------------------------------
// The port.

/// The protocols a port speaks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dialect {
    /// Hamlib's rigctld: lines.
    Rigctl,
    /// Kenwood TS-2000 with the ZZ extensions: commands ending in `;`.
    Kenwood,
}

/// A CAT port: listening while a browser serves CAT (see `Serving`); closed, its programs go too (PTT released).
pub async fn port(addr: std::net::SocketAddr, hub: Arc<CatHub>, dialect: Dialect, mut stopping: watch::Receiver<bool>) {
    let name = if dialect == Dialect::Kenwood { "CAT (Kenwood)" } else { "CAT (rigctld)" };
    let mut serving = hub.serving();
    let mut warned = false;
    loop {
        // (until a browser serves)
        tokio::select! {
            r = serving.wait_for(|s| *s == Serving::Yes) => if r.is_err() { return },
            _ = stopping.changed() => return,
        }
        let listener = match TcpListener::bind(addr).await {
            Ok(l) => l,
            Err(e) => {
                if !std::mem::replace(&mut warned, true) {
                    tracing::warn!(
                        "{name}: can't listen on {addr} ({e}); is another CAT server running? (trying again)"
                    );
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                    _ = stopping.changed() => return,
                }
                continue;
            }
        };
        warned = false;
        if !addr.ip().is_loopback() {
            tracing::warn!("{name} on {addr}: it has no sign-in, so anyone who reaches it can tune and transmit");
        }
        tracing::info!("{name} on {addr}");
        // Its programs end with it.
        let (close, closed) = watch::channel(false);
        let open = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut gone_at: Option<tokio::time::Instant> = None;
        let ending = loop {
            let grace = async {
                match gone_at {
                    Some(t) => tokio::time::sleep_until(t + GRACE).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                a = listener.accept() => {
                    let Ok((sock, peer)) = a else { continue };
                    if open.load(std::sync::atomic::Ordering::Relaxed) >= MAX_CONNECTIONS {
                        tracing::warn!("CAT: {peer} refused: {MAX_CONNECTIONS} programs already connected");
                        continue;
                    }
                    open.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let (hub, open, closed) = (hub.clone(), open.clone(), closed.clone());
                    tokio::spawn(async move {
                        tracing::info!("{name} on {addr}: {peer} connected");
                        hub.connected(peer, true);
                        connection(sock, &hub, dialect, closed).await;
                        hub.connected(peer, false);
                        open.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                        tracing::info!("{name} on {addr}: {peer} disconnected");
                    });
                }
                r = serving.changed() => {
                    if r.is_err() { break false; }
                    match *serving.borrow_and_update() {
                        Serving::Yes => gone_at = None,
                        Serving::Off => break false,
                        Serving::Gone => gone_at = gone_at.or(Some(tokio::time::Instant::now())),
                    }
                }
                _ = grace => break false,
                _ = stopping.changed() => break true,
            }
        };
        let _ = close.send(true);
        drop(listener);
        if ending {
            return;
        }
        tracing::info!("{name} on {addr}: no browser serves its radio's CAT: closed");
    }
}

/// One program, until it goes or the port closes (`stopping`).
async fn connection(sock: tokio::net::TcpStream, hub: &CatHub, dialect: Dialect, mut stopping: watch::Receiver<bool>) {
    let end = if dialect == Dialect::Kenwood { b';' } else { b'\n' };
    let _ = sock.set_nodelay(true);
    let (r, mut w) = sock.into_split();
    let mut r = BufReader::new(r);
    let mut line = Vec::new();
    // Whether this program has PTT on: released if it goes.
    let mut keyed = false;
    let mut first = true;
    let mut holder = hub.holder();
    loop {
        line.clear();
        let mut limited = (&mut r).take(MAX_LINE as u64 + 1);
        let n = tokio::select! {
            n = limited.read_until(end, &mut line) => n,
            _ = stopping.changed() => break,
            _ = holder.changed() => break,
        };
        let Ok(n) = n else { break };
        if n == 0 || line.len() > MAX_LINE {
            break;
        }
        let text = String::from_utf8_lossy(&line).to_string();
        // A web page can't open a raw connection, but it can send an HTTP request here, and the lines of its body
        // would be commands (a page's "T 1" keying the transmitter): a connection that starts as HTTP is dropped.
        if first && looks_like_http(&text) {
            tracing::warn!("CAT: an HTTP request (a web page?) refused");
            break;
        }
        first = false;
        let mut out = String::new();
        let mut quit = false;
        let acts = match dialect {
            Dialect::Rigctl => handle_line(&text, hub.state().as_ref()),
            Dialect::Kenwood => crate::kenwood::handle(&text, hub.state().as_ref()).into_iter().collect(),
        };
        for act in acts {
            match act {
                Act::Reply(s) => out += &s,
                Act::Quit => {
                    out += &rprt(0);
                    quit = true;
                }
                Act::Change { op, echo } => {
                    let ptt = if let Op::Ptt(on) = op { Some(on) } else { None };
                    let (code, why) = hub.command(op).await;
                    if code != 0 {
                        tracing::info!("CAT: refused ({code}): {why}");
                    }
                    if let Some(on) = ptt {
                        let now = on && code == 0;
                        if now != keyed {
                            hub.hold(now);
                        }
                        keyed = now;
                    }
                    out += &match dialect {
                        Dialect::Rigctl => change_reply(echo, code),
                        // (Kenwood: silence when done, "?;" when not)
                        Dialect::Kenwood if code == 0 => String::new(),
                        Dialect::Kenwood => "?;".into(),
                    };
                }
            }
        }
        if !out.is_empty() && w.write_all(out.as_bytes()).await.is_err() {
            break;
        }
        if quit {
            break;
        }
    }
    if keyed {
        tracing::info!("CAT: the program went with PTT on: released");
        hub.hold(false);
        let _ = hub.command(Op::Ptt(false)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_programs_connected_by_address() {
        let hub = CatHub::new();
        let (a, b): (std::net::SocketAddr, std::net::SocketAddr) =
            ("192.168.9.10:50001".parse().unwrap(), "127.0.0.1:50002".parse().unwrap());
        hub.connected(a, true);
        hub.connected(b, true);
        assert_eq!((hub.peers(), hub.info().borrow().programs), (vec![a, b], 2));
        hub.connected(a, false);
        assert_eq!((hub.peers(), hub.info().borrow().programs), (vec![b], 1));
        hub.connected(b, false);
        assert!(hub.peers().is_empty() && hub.info().borrow().programs == 0);
    }

    fn state() -> pb::CatState {
        pb::CatState {
            on: true,
            rx_hz: 14_074_000,
            rx_mode: "PKTUSB".into(),
            rx_passband: 3000,
            split: false,
            tx_hz: 14_074_000,
            tx_mode: "PKTUSB".into(),
            tx_passband: 3000,
            ptt: false,
            rit_hz: 0,
            xit_hz: 0,
            strength_db: -12.4,
            power_w: f32::NAN,
            swr: f32::NAN,
            can_ptt: true,
            ..Default::default()
        }
    }
    fn reply(line: &str, st: Option<&pb::CatState>) -> String {
        handle_line(line, st)
            .into_iter()
            .map(|a| match a {
                Act::Reply(s) => s,
                other => panic!("not a reply: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn questions_are_answered_from_the_browser_state() {
        let s = state();
        assert_eq!(reply("f", Some(&s)), "14074000\n");
        assert_eq!(reply("f VFOA", Some(&s)), "14074000\n");
        assert_eq!(reply("m", Some(&s)), "PKTUSB\n3000\n");
        assert_eq!(reply("\\get_freq", Some(&s)), "14074000\n");
        assert_eq!(reply("+f", Some(&s)), "get_freq:\nFrequency: 14074000\nRPRT 0\n");
        assert_eq!(reply("t", Some(&s)), "0\n");
        assert_eq!(reply("s", Some(&s)), "0\nVFOA\n");
        assert_eq!(reply("l STRENGTH", Some(&s)), "-12\n");
        assert_eq!(reply("\\get_vfo_info VFOA", Some(&s)), "14074000\nPKTUSB\n3000\n0\n0\n");
        // Two at once.
        assert_eq!(reply("f;t", Some(&s)), "14074000\n0\n");
        // No browser: not available (but the program can still open: dump_state, chk_vfo).
        assert_eq!(reply("f", None), "RPRT -11\n");
        assert_eq!(reply("\\chk_vfo", None), "0\n");
        assert!(reply("\\dump_state", None).ends_with("done\n"));
        assert_eq!(reply("w FA;", None), "RPRT -4\n");
    }

    #[test]
    fn ptt_and_the_tx_meters_are_the_transmitters_own() {
        // Keyed: PTT on whatever the browser last said, with the transmitter's power and SWR.
        let tx = engine::TxStatus { keyed: true, fwd_w: 4.5, swr: Some(1.5), ..Default::default() };
        let st = live(pb::CatState { ptt: false, power_w: f32::NAN, swr: f32::NAN, ..state() }, &tx);
        assert!(st.ptt);
        assert_eq!((st.power_w, st.swr), (4.5, 1.5));
        assert_eq!(reply("t", Some(&st)), "1\n");
        assert_eq!(reply("+\\get_ptt", Some(&st)), "get_ptt:\nPTT: 1\nRPRT 0\n");
        assert_eq!(st.rx_hz, state().rx_hz, "the rest is the browser's");
        // Keyed with no SWR read yet: none.
        let st = live(state(), &engine::TxStatus { keyed: true, ..Default::default() });
        assert!(st.swr.is_nan());
        // Let go: PTT off at once, no meters, though the browser still says keyed.
        let st = live(pb::CatState { ptt: true, power_w: 4.5, swr: 1.5, ..state() }, &tx_idle());
        assert!(!st.ptt);
        assert!(st.power_w.is_nan() && st.swr.is_nan());
        assert_eq!(reply("t", Some(&st)), "0\n");
    }

    fn tx_idle() -> engine::TxStatus {
        engine::TxStatus { keyed: false, fwd_w: 0.2, swr: Some(3.0), ..Default::default() }
    }

    #[test]
    fn dump_state_has_every_line_netrigctl_reads() {
        let d = dump_state();
        let lines: Vec<&str> = d.lines().collect();
        assert_eq!(lines[0], "1"); // protocol
        assert_eq!(lines[1], "2"); // NET rigctl
        assert!(lines[3].starts_with("0.000000 38400000.000000 0xeaf"));
        assert!(lines[5].starts_with("1800000.000000 30000000.000000 0xeaf 1 5000"));
        assert_eq!(*lines.last().unwrap(), "done");
        // The level mask: the levels it answers.
        assert!(lines.contains(&format!("0x{:x}", (1u64 << 28) | (1 << 30) | (1 << 32) | (1 << 39)).as_str()));
        assert_eq!(lines.len(), 46);
    }

    #[test]
    fn changes_go_to_the_browser() {
        let acts = handle_line("F 7074000", None);
        assert_eq!(acts, vec![Act::Change { op: Op::Freq(pb::CatFreq { tx: false, hz: 7_074_000 }), echo: None }]);
        let acts = handle_line("F VFOB 7076000.0", None);
        assert_eq!(acts, vec![Act::Change { op: Op::Freq(pb::CatFreq { tx: true, hz: 7_076_000 }), echo: None }]);
        let acts = handle_line("I 7076000", None);
        assert_eq!(acts, vec![Act::Change { op: Op::Freq(pb::CatFreq { tx: true, hz: 7_076_000 }), echo: None }]);
        let acts = handle_line("M PKTUSB 3000", None);
        assert_eq!(
            acts,
            vec![Act::Change {
                op: Op::Mode(pb::CatMode { tx: false, mode: "PKTUSB".into(), passband: 3000 }),
                echo: None
            }]
        );
        let acts = handle_line("\\set_mode cw -1", None);
        assert_eq!(
            acts,
            vec![Act::Change { op: Op::Mode(pb::CatMode { tx: false, mode: "CW".into(), passband: 0 }), echo: None }]
        );
        assert_eq!(handle_line("T 1", None), vec![Act::Change { op: Op::Ptt(true), echo: None }]);
        assert_eq!(handle_line("S 1 VFOB", None), vec![Act::Change { op: Op::Split(true), echo: None }]);
        assert_eq!(
            handle_line("+Z -120", None),
            vec![Act::Change { op: Op::XitHz(-120), echo: Some("set_xit: -120".into()) }]
        );
        assert_eq!(change_reply(Some("set_xit: -120".into()), 0), "set_xit: -120\nRPRT 0\n");
        assert_eq!(change_reply(None, err::ERJCTED), "RPRT -9\n");
    }

    #[test]
    fn a_web_pages_request_is_recognised() {
        assert!(looks_like_http("POST / HTTP/1.1\r\n"));
        assert!(looks_like_http("GET /x HTTP/1.0\r\n"));
        assert!(looks_like_http("OPTIONS * HTTP/1.1"));
        // (Kenwood reads to the first ';': the whole head arrives as one command)
        assert!(looks_like_http("POST / HTTP/1.1\r\nHost: 127.0.0.1:4533\r\n\r\nTX"));
        assert!(!looks_like_http("\\dump_state\n"));
        assert!(!looks_like_http("F 14074000\n"));
        assert!(!looks_like_http("FA00014074000"));
    }

    #[test]
    fn nonsense_is_refused_not_acted_on() {
        for l in ["F", "F abc", "F -5", "F 1e12", "F NaN", "M", "M RTTY", "T", "J 20000", "S"] {
            assert_eq!(reply(l, None), "RPRT -1\n", "{l}");
        }
        assert_eq!(reply("\\set_powerstat 0", None), "RPRT -9\n");
        assert_eq!(reply("V VFOB", None), "RPRT 0\n");
        assert_eq!(handle_line("q", None), vec![Act::Quit]);
        assert!(handle_line("   ", None).is_empty());
    }

    /// The port listens only while a browser serves CAT: closed until one does; switched off, it closes and its
    /// programs are dropped; the serving browser gone, it stays open (a page reloading) and serving again keeps it.
    /// Gone and not back within the grace: closed.
    #[tokio::test(start_paused = true)]
    async fn the_port_closes_after_the_grace() {
        let addr = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let hub = CatHub::new();
        let (_stop, stopping) = watch::channel(false);
        tokio::spawn(port(addr, hub.clone(), Dialect::Rigctl, stopping));
        let (tx, _rx) = mpsc::unbounded_channel();
        hub.update(1, "op", state(), &tx);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(tokio::net::TcpStream::connect(addr).await.is_ok());
        hub.gone(1);
        tokio::time::sleep(GRACE - Duration::from_secs(1)).await;
        assert!(tokio::net::TcpStream::connect(addr).await.is_ok(), "within the grace");
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(tokio::net::TcpStream::connect(addr).await.is_err(), "after it");
    }

    #[tokio::test]
    async fn the_port_follows_the_cat_button() {
        let addr = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let hub = CatHub::new();
        let (_stop, stopping) = watch::channel(false);
        tokio::spawn(port(addr, hub.clone(), Dialect::Rigctl, stopping));
        let up = || async { tokio::net::TcpStream::connect(addr).await.is_ok() };
        let settle = || tokio::time::sleep(Duration::from_millis(150));
        settle().await;
        assert!(!up().await, "nobody serves CAT: closed");
        let (tx, _rx) = mpsc::unbounded_channel();
        hub.update(1, "op", state(), &tx);
        settle().await;
        let mut prog = tokio::net::TcpStream::connect(addr).await.expect("serving: open");
        hub.update(1, "op", pb::CatState { on: false, ..state() }, &tx);
        settle().await;
        assert!(!up().await, "switched off: closed");
        let mut b = [0u8; 16];
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), prog.read(&mut b)).await.unwrap().unwrap_or(0),
            0,
            "the program is dropped"
        );
        hub.update(2, "op", state(), &tx);
        settle().await;
        assert!(up().await);
        hub.gone(2);
        settle().await;
        assert!(up().await, "the serving browser gone: open for a while");
        hub.update(3, "op", state(), &tx);
        settle().await;
        assert!(up().await);
    }

    #[tokio::test]
    async fn the_hub_relays_to_the_serving_browser_and_waits_for_it() {
        let hub = CatHub::new();
        // Nobody serves CAT.
        assert_eq!(hub.command(Op::Ptt(true)).await.0, err::ENAVAIL);
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.update(7, "u1", state(), &tx);
        assert_eq!(hub.state().unwrap().rx_hz, 14_074_000);
        assert!(!hub.renews_for("u1"));
        let h2 = hub.clone();
        let browser = tokio::spawn(async move {
            let c = rx.recv().await.unwrap();
            assert_eq!(c.op, Some(Op::Ptt(true)));
            // (an answer from another session is ignored)
            h2.result(8, c.id, 0, String::new());
            h2.result(7, c.id, err::ERJCTED, "the microphone is off".into());
        });
        assert_eq!(hub.command(Op::Ptt(true)).await, (err::ERJCTED, "the microphone is off".into()));
        browser.await.unwrap();
        // A newer browser takes over; the old one's "off" changes nothing; its end does.
        let (tx2, _rx2) = mpsc::unbounded_channel();
        hub.update(9, "u2", pb::CatState { rx_hz: 7_000_000, ..state() }, &tx2);
        hub.update(7, "u1", pb::CatState { on: false, ..state() }, &tx);
        // A program holding PTT: the serving browser's user is renewed, nobody else.
        hub.hold(true);
        assert!(hub.renews_for("u2") && !hub.renews_for("u1"));
        hub.hold(false);
        hub.hold(false); // (never below none)
        assert!(!hub.renews_for("u2"));
        assert_eq!(hub.state().unwrap().rx_hz, 7_000_000);
        hub.gone(9);
        assert!(hub.state().is_none());
    }

    #[tokio::test]
    async fn two_browsers_with_cat_on_dont_take_it_in_turn() {
        // One session in two browsers: both have CAT on and send their state as it changes. The second to turn it on
        // serves; the first's updates change nothing (not even the state programs see) until the second goes.
        let hub = CatHub::new();
        let (tx1, _r1) = mpsc::unbounded_channel();
        let (tx2, _r2) = mpsc::unbounded_channel();
        hub.update(1, "op", pb::CatState { rx_hz: 7_000_000, ..state() }, &tx1);
        hub.update(2, "op", pb::CatState { rx_hz: 14_000_000, ..state() }, &tx2);
        for _ in 0..5 {
            hub.update(1, "op", pb::CatState { rx_hz: 7_000_000, ..state() }, &tx1);
            hub.update(2, "op", pb::CatState { rx_hz: 14_000_000, ..state() }, &tx2);
            hub.update(1, "op", pb::CatState { rx_hz: 7_000_000, ..state() }, &tx1);
            assert_eq!(hub.state().unwrap().rx_hz, 14_000_000);
        }
        // Turned off and on again in the first: it takes it.
        hub.update(1, "op", pb::CatState { on: false, ..state() }, &tx1);
        hub.update(1, "op", pb::CatState { rx_hz: 7_000_000, ..state() }, &tx1);
        assert_eq!(hub.state().unwrap().rx_hz, 7_000_000);
        hub.update(2, "op", pb::CatState { rx_hz: 14_000_000, ..state() }, &tx2);
        assert_eq!(hub.state().unwrap().rx_hz, 7_000_000);
        // The serving one gone: the other's next update serves.
        hub.gone(1);
        hub.update(2, "op", pb::CatState { rx_hz: 14_000_000, ..state() }, &tx2);
        assert_eq!(hub.state().unwrap().rx_hz, 14_000_000);
    }

    #[tokio::test(start_paused = true)]
    async fn a_browser_that_never_answers_times_out() {
        let hub = CatHub::new();
        let (tx, _rx) = mpsc::unbounded_channel();
        hub.update(1, "u", state(), &tx);
        assert_eq!(hub.command(Op::Split(true)).await.0, err::ETIMEOUT);
    }
}
