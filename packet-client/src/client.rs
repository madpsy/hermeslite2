//! The client: to the server, a session with its radio, a receiver on it, its audio decoded, and
//! the server told what the page's Packet window tells it.

use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use wire::Message as _;
use wire::pb;
use wire::pb::client_message::Msg as C;
use wire::pb::packet_tx::State;
use wire::pb::server_message::Msg as S;

use crate::args::{Args, HIGH_PASS_FROM, LOW_PASSES, Side, Tnc};
use crate::audio::{self, Channel, Decoder, Heard};
use crate::net::{Bad, Server, Socket};
use crate::{out, stopping};

/// Our requests' numbers: which one an answer or an error is to.
const HELLO: u32 = 1;
const TAKE: u32 = 2;
const CREATE: u32 = 3;
const KISS: u32 = 4;
const MODEM: u32 = 5;
const FILTERS: u32 = 6;

/// What the server says when none of the session's connections has its transmitter open.
const NO_TX: &str = "no page of the session has its transmitter open";
/// The server is told of the channel at least this often (three seconds' silence is taken as in use).
const TELL: Duration = Duration::from_millis(950);
/// Another decoder is the TNC: asked again this often (its page may have gone without a word).
const ASK_AGAIN: Duration = Duration::from_secs(10);
const PING: Duration = Duration::from_secs(5);
/// Nothing from the server for this long: it's gone.
const DEAD: Duration = Duration::from_secs(20);
/// The connection stands, but no audio has come for this long: all of it is set up afresh.
const NO_AUDIO: Duration = Duration::from_secs(60);
/// The transmitter's connection went: opened again this often.
const REOPEN: Duration = Duration::from_secs(5);
/// The longest wait before connecting again; and when the server said no (its password changed, say).
const WAIT: u64 = 15;
const WAIT_REFUSED: u64 = 60;
/// The channel is printed as in use or clear once it has been for this long: noise makes it flicker.
const HELD: Duration = Duration::from_millis(300);
/// Our own frame, heard within this of its going out.
const ECHO: Duration = Duration::from_secs(30);

pub struct Client {
    args: Args,
    tnc: Tnc,
    server: Arc<Server>,
    /// Our session with the server, presented again after a reconnect.
    token: Vec<u8>,
    /// The server has let us in; and it was to be waited for since: from then on nothing is given up for good.
    let_in: bool,
    been: bool,
    kiss_set: KissSet,
    filters: Option<Filters>,
    /// --take, once.
    take: bool,
    said: String,
}

/// A radio's receive filters as the server keeps them: automatic, by hand or off; the high-pass; a low-pass's pin.
#[derive(Clone, PartialEq)]
struct FilterSet(String, bool, u32);

impl FilterSet {
    fn of(r: &pb::RadioInfo) -> FilterSet {
        match r.oc_rx_filter.as_str() {
            "off" => FilterSet("manual".into(), false, 0),
            "" | "manual" => FilterSet("manual".into(), r.oc_rx_hpf, r.oc_rx_lpf),
            m => FilterSet(m.into(), r.oc_rx_hpf, r.oc_rx_lpf),
        }
    }

    fn message(&self) -> C {
        C::RxFilterSet(pb::RxFilterSet { rx_filter: self.0.clone(), hpf: self.1, lpf: self.2 })
    }

    fn words(&self) -> String {
        let low = LOW_PASSES.iter().find(|l| l.3 == self.2).map(|l| l.1);
        match (self.0.as_str(), self.1, low) {
            ("auto", ..) => "automatic".into(),
            ("band", ..) => "the band's".into(),
            (_, false, None) => "none".into(),
            (_, true, None) => "the high-pass".into(),
            (_, false, Some(l)) => l.into(),
            (_, true, Some(l)) => format!("the high-pass and {l}"),
        }
    }
}

/// The receive filters of the radio, set once as this was started (the server keeps them with the radio): how they're
/// left on a page since stays.
struct Filters {
    radio: u32,
    /// What they were before, and as we set them: put back when we stop.
    set: Option<(FilterSet, FilterSet)>,
    now: FilterSet,
}

/// The server's KISS switches, set once as this was started: how they're left on a page since stays.
#[derive(Default)]
struct KissSet {
    done: bool,
    /// "Programs may transmit" was off, and we put it on: off again when we stop.
    put_on: bool,
}

/// A connection with its receiver running.
struct Live<'a> {
    args: &'a Args,
    tnc: &'a Tnc,
    server: &'a Arc<Server>,
    host: String,
    rx: Socket,
    tx: Option<Socket>,
    /// The session's transmitter is ours to open; when it was last tried.
    want_tx: bool,
    tx_tried: Option<Instant>,
    /// When it last said anything; one on its way, and the frames that wait for it.
    tx_heard: Instant,
    opening: Option<mpsc::Receiver<Result<Socket, String>>>,
    unsent: Vec<Vec<u8>>,
    token: Vec<u8>,
    receiver: u32,
    dec: Decoder,
    ch: Channel,
    /// We have the TNC (or have asked for it, and when); whether it's someone else's, by the server's word.
    ours: bool,
    asked: Option<Instant>,
    other: Option<String>,
    take: bool,
    told: Option<(bool, Instant)>,
    /// The KISS port, as the server last said.
    kiss: Option<pb::KissStatus>,
    kiss_set: &'a mut KissSet,
    filters: &'a mut Option<Filters>,
    kiss_said: String,
    /// We switched it on, programs allowed to transmit or not, and when: what it was may still be on its way here.
    kiss_sent: Option<(bool, Instant)>,
    clients: Vec<String>,
    /// Frames on their way out, by the server's numbers for them: in words, and themselves.
    out: HashMap<u32, (String, Vec<u8>)>,
    /// Our own number for the last frame sent again.
    again: u32,
    echoes: Vec<(Vec<u8>, Instant)>,
    silent: bool,
    /// The channel: as last printed, as it is, and since when.
    in_use: (Option<bool>, bool, Instant),
}

pub fn now_ns() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64)
}

/// "2026-12-26 11:29:33" (UTC).
fn stamp(ns: i64) -> String {
    let s = ns.div_euclid(1_000_000_000);
    let (day, t) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    // (days since 1970 to a date: years from March, in 400-year eras)
    let z = day + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", t / 3_600, t / 60 % 60, t % 60)
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn say(what: &str) {
    out(&format!("{}  {what}", stamp(now_ns())));
}

/// A frame on one line, nothing in it that would move a terminal's cursor.
fn words(frame: &[u8]) -> String {
    let s = packet::ax25::describe(frame);
    let s = if s.trim().is_empty() { format!("{} bytes that aren't an AX.25 frame", frame.len()) } else { s };
    let s: Vec<String> =
        s.split(['\r', '\n']).map(|l| l.chars().map(|c| if c.is_control() { '·' } else { c }).collect()).collect();
    s.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" | ")
}

/// A frame's bytes, 16 to a line, and what they are as text.
fn dump(frame: &[u8]) -> String {
    let line = |(i, c): (usize, &[u8])| {
        let hex: String = c.iter().map(|b| format!("{b:02x} ")).collect();
        let text: String = c.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
        format!("    {:04x}  {hex:<48} {text}", i * 16)
    };
    frame.chunks(16).enumerate().map(line).collect::<Vec<_>>().join("\n")
}

fn again(e: String) -> Bad {
    Bad::Again(e)
}

fn decode(b: &[u8]) -> Option<pb::ServerMessage> {
    match wire::split(b)? {
        (wire::TYPE_CONTROL, _, p) => pb::ServerMessage::decode(p).ok(),
        _ => None,
    }
}

fn mac(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(":")
}

/// The radio asked for.
fn is_radio(r: &pb::RadioInfo, want: &str) -> bool {
    let w = want.trim();
    r.radio_id.to_string() == w
        || r.name.eq_ignore_ascii_case(w)
        || r.address == w
        || mac(&r.mac) == w.to_ascii_lowercase().replace('-', ":")
}

fn can_transmit(r: &pb::RadioInfo) -> bool {
    r.capabilities & 1 != 0 && !r.receive_only
}

fn name(r: &pb::RadioInfo) -> String {
    if r.name.is_empty() { r.address.clone() } else { r.name.clone() }
}

/// Which of the radios: the one asked for, else the one had, else the first that would do (a free one before one in
/// use).
fn choose<'a>(
    radios: &'a [pb::RadioInfo],
    want: Option<&str>,
    had: Option<u32>,
    transmit: bool,
) -> Result<&'a pb::RadioInfo, Bad> {
    if let Some(w) = want {
        let r = radios.iter().find(|r| is_radio(r, w) && !r.removed).ok_or_else(|| {
            let all: Vec<String> = radios
                .iter()
                .filter(|r| !r.removed)
                .map(|r| format!("{} {} ({})", r.radio_id, name(r), r.address))
                .collect();
            again(if all.is_empty() {
                "the server has no radio".into()
            } else {
                format!("no radio “{w}” there: it has {}", all.join(", "))
            })
        })?;
        if had.is_some_and(|h| h != r.radio_id) {
            return Err(again(format!("the session is using another radio than {}", name(r))));
        }
        return Ok(r);
    }
    if let Some(r) = had.and_then(|h| radios.iter().find(|r| r.radio_id == h)) {
        return Ok(r);
    }
    use pb::Availability as A;
    let will = |r: &&pb::RadioInfo, a: A| !r.removed && r.availability == a as i32 && (!transmit || can_transmit(r));
    let free = radios.iter().find(|r| will(r, A::Available));
    free.or_else(|| radios.iter().find(|r| will(r, A::InUse))).ok_or_else(|| {
        again(if transmit {
            "no radio there that may transmit is to be had".into()
        } else {
            "no radio there is to be had".into()
        })
    })
}

/// A session as the server lists it: how many connections are on it.
struct Session {
    id: String,
    name: String,
    clients: u64,
}

fn find<'a>(all: &'a [Session], name: &str) -> Option<&'a Session> {
    // (in quotes, as `which` lists them, from a file of options, where no shell takes them off)
    let bare = name.trim().trim_matches('"').trim();
    all.iter().find(|s| s.name.eq_ignore_ascii_case(name.trim()) || s.name.eq_ignore_ascii_case(bare) || s.id == name)
}

/// The sessions to choose from, for one who named none, or one that isn't there.
fn which(all: &[Session], named: Option<&str>, page: &str) -> String {
    let what = named.map_or("Which session?".into(), |n| format!("There's no session “{n}” on the server."));
    if all.is_empty() {
        return format!(
            "{} The server has no sessions yet: open {page} in a browser and create one there, then start this with --session and its name",
            named.map_or(String::new(), |_| what)
        )
        .trim_start()
        .into();
    }
    let list: Vec<String> = all
        .iter()
        .map(|s| {
            let open = if s.clients > 0 { "   (open now)" } else { "" };
            format!("\n  --session \"{}\"{open}", s.name)
        })
        .collect();
    format!("{what} Start this with one of these:{}", list.concat())
}

impl Client {
    pub fn new(args: Args) -> Result<Client, String> {
        let tnc = args.tnc()?;
        let password = match (&args.password, &args.password_file) {
            (Some(p), _) => Some(p.clone()),
            (None, Some(f)) => Some(
                std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?.trim_end_matches(['\r', '\n']).to_string(),
            ),
            _ => None,
        };
        let server = Server::new(&args.server, password.filter(|p| !p.is_empty()), args.ca.as_deref(), args.insecure)?;
        let take = args.take;
        Ok(Client {
            args,
            tnc,
            server: Arc::new(server),
            token: vec![],
            let_in: false,
            been: false,
            kiss_set: KissSet::default(),
            filters: None,
            take,
            said: String::new(),
        })
    }

    /// Till it's stopped, connecting again whenever it has to. An error: it's no use trying again.
    pub fn run(&mut self) -> Result<(), String> {
        if self.server.in_the_clear() {
            say("The password goes over the network unencrypted: https:// would keep it from others on it");
        }
        if self.args.session.is_none() {
            // (nothing to try again for: a session has to be named)
            return Err(match self.sessions() {
                Ok(s) => which(&s, None, &self.server.page()),
                Err(Bad::Stop(e) | Bad::Again(e)) => {
                    format!("Which session? Name it with --session. (Not listed: {e})")
                }
            });
        }
        let mut wait = 1;
        while !stopping() {
            let began = Instant::now();
            let (e, refused) = match self.connection() {
                Ok(()) => break,
                Err(_) if stopping() => break,
                Err(Bad::Stop(e)) if !self.been => return Err(e),
                Err(Bad::Stop(e)) => (e, true),
                Err(Bad::Again(e)) => (e, false),
            };
            self.been |= self.let_in;
            if began.elapsed() > Duration::from_secs(30) {
                wait = 1;
            }
            if e != self.said {
                say(&format!("{} (trying again)", capital(&e)));
                self.said = e;
            }
            let till = Instant::now() + Duration::from_secs(if refused { WAIT_REFUSED } else { wait });
            while Instant::now() < till && !stopping() {
                std::thread::sleep(Duration::from_millis(100));
            }
            wait = (wait * 2).min(WAIT);
        }
        say("Stopped");
        Ok(())
    }

    /// Its sessions.
    fn sessions(&self) -> Result<Vec<Session>, Bad> {
        let v = self.server.get("/api/sessions")?;
        let text = |s: &serde_json::Value, k: &str| s[k].as_str().unwrap_or("").to_string();
        let list = v["sessions"].as_array().ok_or_else(|| again("the server's list of sessions isn't one".into()))?;
        let session =
            |s| Session { id: text(s, "id"), name: text(s, "name"), clients: s["clients"].as_u64().unwrap_or(0) };
        Ok(list.iter().map(session).collect())
    }

    /// One connection, to its end: Ok, we were told to stop.
    fn connection(&mut self) -> Result<(), Bad> {
        // (it also says at once whether the password is right)
        let sessions = self.sessions()?;
        self.let_in = true;
        let Some(profile) = self.args.session.as_deref().and_then(|n| find(&sessions, n)) else {
            return Err(Bad::Stop(which(&sessions, self.args.session.as_deref(), &self.server.page())));
        };
        // (a page of the session has the transmitter as its operator set it: ours isn't opened beside it)
        let alone = profile.clients == 0;

        let mut rx = self.server.socket("/ws/rx", wire::SUBPROTOCOL_RX)?;
        rx.send(
            C::Hello(pb::Hello {
                protocol_minor: wire::PROTOCOL_MINOR,
                client: format!("hl2trx-packet {}", crate::args::VERSION),
                session: self.token.clone(),
                profile: profile.id.clone(),
                ..Default::default()
            }),
            HELLO,
        )
        .map_err(again)?;
        let (mut radios, mut had, mut kiss) = (vec![], None, None);
        let ready = wait_for(&mut rx, "hello", |m| {
            match m {
                S::Welcome(w) => self.token = w.session.clone(),
                S::RadioList(l) => radios = l.radios.clone(),
                S::RadioBound(b) => had = Some(b.radio_id),
                S::KissStatus(k) => kiss = Some(k.clone()),
                S::SnapshotEnd(_) => return Some(Ok(())),
                S::Error(e) => return Some(Err(e.message.clone())),
                _ => {}
            }
            None
        });
        ready?;

        let r = choose(&radios, self.args.radio.as_deref(), had, self.args.transmit)?;
        if self.args.transmit && !can_transmit(r) {
            return Err(Bad::Stop(format!(
                "{} may only receive: start without --transmit, or with another --radio",
                name(r)
            )));
        }
        if had.is_none() {
            if let Some(h) = r.holder.as_ref().filter(|h| !h.you) {
                return Err(again(format!("{} is in use by session {}", name(r), h.user)));
            }
            rx.send(C::RadioTake(pb::RadioTake { radio_id: r.radio_id }), TAKE).map_err(again)?;
            wait_for(&mut rx, "the radio", |m| match m {
                S::KissStatus(k) => {
                    kiss = Some(k.clone());
                    None
                }
                S::RadioBound(_) => Some(Ok(())),
                S::Error(e) => Some(Err(e.message.clone())),
                _ => None,
            })?;
        }

        let receiver = self.receiver(&mut rx, &mut kiss)?;
        let transmit = self.args.transmit;
        let t = &self.tnc;
        say(&format!(
            "{} on {}, {:.5} MHz {}{}{}",
            t.modem.name(),
            name(r),
            t.dial_hz / 1e6,
            match t.side {
                Side::Usb => "USB",
                Side::Lsb => "LSB",
                Side::Fm => "FM",
            },
            if t.modem.fm_only() { String::new() } else { format!(", centred on {:.0} Hz", t.centre) },
            match t.il2p {
                packet::Il2p::Off => String::new(),
                i => format!(
                    ", IL2P{} {}",
                    if t.il2p_crc { "+CRC" } else { "" },
                    match i {
                        packet::Il2p::Receive => "received",
                        packet::Il2p::Only => "only",
                        _ => "sent and received",
                    }
                ),
            }
        ));
        self.said.clear();
        let mut live = Live {
            args: &self.args,
            tnc: &self.tnc,
            server: &self.server,
            host: self.server.host.clone(),
            rx,
            tx: None,
            want_tx: transmit && alone,
            tx_tried: None,
            tx_heard: Instant::now(),
            opening: None,
            unsent: vec![],
            token: self.token.clone(),
            receiver,
            dec: Decoder::new(self.args.receiver(&self.tnc)),
            ch: Channel::default(),
            ours: false,
            asked: None,
            other: None,
            take: std::mem::take(&mut self.take),
            told: None,
            kiss,
            kiss_set: &mut self.kiss_set,
            filters: &mut self.filters,
            kiss_said: String::new(),
            kiss_sent: None,
            clients: vec![],
            out: HashMap::new(),
            again: 0,
            echoes: vec![],
            silent: false,
            in_use: (None, true, Instant::now()),
        };
        let r = live.filters(r, alone).map_err(again).and_then(|_| live.run());
        // (what waits to be sent is dropped, and what's on the air stops)
        let _ =
            live.rx.send(C::PacketModem(pb::PacketModem { receiver_id: receiver, on: false, ..Default::default() }), 0);
        let _ = live.rx.send(C::ReceiverDelete(pb::ReceiverDelete { receiver_id: receiver }), 0);
        if r.is_ok()
            && let Some(Filters { set: Some((was, ours)), now, .. }) = &live.filters
            && now == ours
        {
            let _ = live.rx.send(was.message(), 0);
        }
        if r.is_ok() && live.kiss_set.put_on && live.kiss.as_ref().is_some_and(|k| k.transmit) {
            let on = live.kiss.as_ref().is_some_and(|k| k.on);
            let _ = live.rx.send(C::KissSet(pb::KissSet { on, transmit: false }), 0);
        }
        live.rx.close();
        if let Some(tx) = &mut live.tx {
            tx.close();
        }
        r
    }

    /// A receiver for the modem, its audio as it is.
    fn receiver(&self, rx: &mut Socket, kiss: &mut Option<pb::KissStatus>) -> Result<u32, Bad> {
        let t = &self.tnc;
        let mode = match t.side {
            Side::Usb => pb::Mode::Usb,
            Side::Lsb => pb::Mode::Lsb,
            Side::Fm => pb::Mode::Fm,
        };
        rx.send(
            C::ReceiverCreate(pb::ReceiverCreate {
                client_ref: 1,
                params: Some(pb::ReceiverParams {
                    freq_mhz: Some((t.dial_hz * 1_000.0).round() as i64),
                    mode: Some(mode as i32),
                    low_hz: Some(t.passband.0),
                    high_hz: Some(t.passband.1),
                    name: Some("Packet".into()),
                    ..Default::default()
                }),
                audio: Some(pb::AudioSubscribe {
                    codec: pb::Codec::PcmS16le as i32,
                    sample_rate: t.modem.rate(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            CREATE,
        )
        .map_err(again)?;
        let mut id = 0;
        wait_for(rx, "a receiver", |m| {
            match m {
                S::KissStatus(k) => *kiss = Some(k.clone()),
                S::ReceiverState(s) if s.client_ref == 1 => {
                    id = s.receiver_id;
                    return Some(Ok(()));
                }
                S::Error(e) => return Some(Err(e.message.clone())),
                S::RadioUnbound(u) => return Some(Err(unbound(u))),
                _ => {}
            }
            None
        })?;
        Ok(id)
    }
}

fn unbound(u: &pb::RadioUnbound) -> String {
    match (u.message.as_str(), u.by.as_str()) {
        ("", "") => "the radio was let go".into(),
        ("", by) => format!("{by} took the radio"),
        (m, _) => format!("the radio went: {m}"),
    }
}

/// The modem for the server: what it decodes, and how it sends.
fn modem(a: &Args, t: &Tnc, receiver_id: u32, take: bool) -> pb::PacketModem {
    use pb::packet_modem::Emission as E;
    pb::PacketModem {
        receiver_id,
        on: true,
        take,
        modem: t.modem.id().into(),
        audio_hz: t.centre,
        // (one that only receives has no frequency to send on: the transmitter refuses 0 Hz, whatever's switched on
        // since, and however late we hear of it)
        dial_mhz: if a.transmit { (t.dial_hz * 1_000.0).round() as i64 } else { 0 },
        emission: match t.side {
            Side::Usb => E::Usb,
            Side::Lsb => E::Lsb,
            Side::Fm => E::Fm,
        } as i32,
        level_db: a.level as f32,
        txdelay_ms: a.txdelay,
        txtail_ms: a.txtail,
        slottime_ms: a.slottime,
        persist: a.persist,
        fx25: t.fx25 as u32,
        il2p: t.il2p as u32,
        il2p_crc: t.il2p_crc,
        ardop_mode: a.ardop_mode as u32,
        hi_tone_db: a.high_tone,
        source: "Packet client".into(),
        drive4: a.drive.map(u32::from),
        drive_db: a.drive.map(|_| 0.0),
    }
}

/// The server's messages till one is what's waited for.
fn wait_for(s: &mut Socket, what: &str, mut f: impl FnMut(&S) -> Option<Result<(), String>>) -> Result<(), Bad> {
    let till = Instant::now() + Duration::from_secs(20);
    while Instant::now() < till && !stopping() {
        let Some(b) = s.read(Duration::from_millis(250)).map_err(again)? else { continue };
        if let Some(r) = decode(&b).and_then(|m| m.msg).and_then(|m| f(&m)) {
            return r.map_err(again);
        }
    }
    Err(again(format!("the server didn't answer ({what})")))
}

impl Live<'_> {
    fn run(&mut self) -> Result<(), Bad> {
        let began = Instant::now();
        let (mut heard_at, mut pinged, mut ticked) = (began, began, began);
        while !stopping() {
            if let Some(b) = self.rx.read(Duration::from_millis(50)).map_err(again)? {
                heard_at = Instant::now();
                match audio::parse(&b) {
                    Some(f) if f.receiver == self.receiver => self.audio(&f).map_err(again)?,
                    _ => {
                        if let Some(m) = decode(&b) {
                            self.message(m)?;
                        }
                    }
                }
            }
            let now = Instant::now();
            if now.duration_since(ticked) >= Duration::from_millis(50) {
                ticked = now;
                self.listen_tx(now).map_err(again)?;
                if self.want_tx
                    && self.tx.is_none()
                    && self.opening.is_none()
                    && self.tx_tried.is_none_or(|t| now.duration_since(t) >= REOPEN)
                {
                    self.open_tx();
                }
                self.tell(now).map_err(again)?;
            }
            if now.duration_since(pinged) >= PING {
                pinged = now;
                self.rx.send(C::Ping(pb::Ping { client_ms: 0.0 }), 0).map_err(again)?;
                if let Some(tx) = &mut self.tx
                    && tx.send(C::Ping(pb::Ping { client_ms: 0.0 }), 0).is_err()
                {
                    self.lose_tx();
                }
            }
            if now.duration_since(heard_at) > DEAD {
                return Err(again("the server has gone quiet".into()));
            }
            if now.duration_since(self.ch.last.unwrap_or(began)) > NO_AUDIO {
                return Err(again("no audio has come from the receiver for a minute".into()));
            }
        }
        Ok(())
    }

    /// The radio's receive filters as asked for (none, unless they were), once. A page that has the radio too keeps its
    /// own, unless some were asked for.
    fn filters(&mut self, r: &pb::RadioInfo, alone: bool) -> Result<(), String> {
        if self.filters.as_ref().is_some_and(|f| f.radio == r.radio_id) {
            return Ok(());
        }
        let was = FilterSet::of(r);
        let want = FilterSet("manual".into(), self.tnc.hpf, self.tnc.lpf);
        let asked = self.args.hpf.is_some() || self.args.band_filter.is_some();
        let mut set = None;
        let board = r.filter_board == "n2adr";
        if !board {
            if want.1 || want.2 != 0 {
                say(&format!(
                    "{} has no filter board set in hl2trx (Radios, OC pins): no receive filter is switched in",
                    name(r)
                ));
            }
        } else if was != want && (asked || alone) {
            self.rx.send(want.message(), FILTERS)?;
            say(&format!("Receive filters: {} (they were: {})", want.words(), was.words()));
            set = Some((was.clone(), want.clone()));
        } else if was != want {
            say(&format!("Receive filters: {}, as the session's page has them", was.words()));
        } else if asked {
            say(&format!("Receive filters: {}", want.words()));
        }
        let hz = self.tnc.dial_hz;
        if board && want.1 && hz < HIGH_PASS_FROM {
            say("The high-pass cuts this frequency: it's for those from 3 MHz up");
        }
        if board && LOW_PASSES.iter().any(|l| l.3 == want.2 && hz > l.2) {
            say("The band filter cuts this frequency: it's for a lower band");
        }
        *self.filters = Some(Filters { radio: r.radio_id, now: if set.is_some() { want } else { was }, set });
        Ok(())
    }

    fn audio(&mut self, f: &audio::Frame) -> Result<(), String> {
        if !self.dec.takes(f.rate) {
            return Err(format!(
                "the audio comes at {} Hz: {} needs {}",
                f.rate,
                self.tnc.modem.name(),
                self.tnc.modem.rate()
            ));
        }
        let got = self.dec.feed(f, now_ns());
        let now = Instant::now();
        self.ch.heard(f, self.dec.busy(), now);
        self.echoes.retain(|e| now.duration_since(e.1) < ECHO);
        // (our own, on a receiver that isn't muted while we send)
        let got: Vec<Heard> = got.into_iter().filter(|h| self.echoes.iter().all(|e| e.0 != h.data)).collect();
        if !self.args.quiet {
            for h in &got {
                out(&format!("{}  {}  [{}]", stamp(h.utc_ns), words(&h.data), h.how));
                if self.args.verbose {
                    out(&dump(&h.data));
                }
            }
        }
        if self.ours && !got.is_empty() {
            let frames =
                got.into_iter().map(|h| pb::PacketFrame { data: h.data, how: h.how, utc_ns: h.utc_ns }).collect();
            self.rx.send(C::PacketHeard(pb::PacketHeard { receiver_id: self.receiver, frames }), 0)?;
        }
        // (a change is told at once)
        self.tell(now)
    }

    fn message(&mut self, m: pb::ServerMessage) -> Result<(), Bad> {
        match m.msg {
            Some(S::RadioUnbound(u)) => {
                return Err(again(unbound(&u)));
            }
            Some(S::ReceiverRemoved(r)) if r.receiver_id == self.receiver => {
                return Err(again("the receiver was closed".into()));
            }
            Some(S::ReceiverState(s))
                if s.receiver_id == self.receiver && s.status == pb::ReceiverStatus::RxNoFreeDdc as i32 =>
            {
                say("The radio has no receiver free for this frequency: waiting for one");
            }
            Some(S::RadioList(l)) => {
                if let Some(f) = self.filters.as_mut()
                    && let Some(r) = l.radios.iter().find(|r| r.radio_id == f.radio)
                {
                    f.now = FilterSet::of(r);
                }
            }
            Some(S::KissStatus(k)) => self.kiss_status(k).map_err(again)?,
            Some(S::PacketTx(t)) if t.receiver_id == self.receiver => self.sent(&t).map_err(again)?,
            Some(S::Ack(_)) if m.req_id == MODEM => {
                if !self.ours {
                    self.ours = true;
                    self.told = None;
                    if self.other.take().is_some() {
                        say("The TNC again");
                    }
                    self.set_kiss().map_err(again)?;
                }
            }
            Some(S::Error(e)) if m.req_id == MODEM => {
                self.ours = false;
                if self.other.as_ref() != Some(&e.message) {
                    say(&format!("Not the TNC now: {}", e.message));
                    self.other = Some(e.message);
                }
            }
            Some(S::Error(e)) => say(&format!("The server says: {}", e.message)),
            _ => {}
        }
        Ok(())
    }

    /// The server's KISS switches as this was started, once we're the TNC: on, and programs may transmit if they're to.
    /// (One that only receives leaves that as it is: nothing goes out through it either way, see `modem`.)
    fn set_kiss(&mut self) -> Result<(), String> {
        let Some(k) = self.kiss.as_ref().filter(|k| k.available && !self.kiss_set.done) else { return Ok(()) };
        self.kiss_set.done = true;
        let transmit = k.transmit || self.args.transmit;
        if k.on && k.transmit == transmit {
            return Ok(());
        }
        self.kiss_set.put_on = transmit && !k.transmit;
        self.kiss_sent = Some((transmit, Instant::now()));
        self.rx.send(C::KissSet(pb::KissSet { on: true, transmit }), KISS)
    }

    /// The TNC as the server has it.
    fn kiss_status(&mut self, k: pb::KissStatus) -> Result<(), String> {
        if k.receiver_id != Some(self.receiver) && self.ours {
            self.ours = false;
            if k.modem.is_empty() {
                // (nobody's: asked for again at once)
                self.asked = None;
            } else {
                self.asked = Some(Instant::now());
                say(&format!("{} is the TNC now, chosen on a page: this takes over again when it lets go", k.modem));
                self.other = Some(k.modem.clone());
            }
        } else if !self.ours && k.modem.is_empty() && self.other.is_some() {
            self.asked = None;
        }
        self.kiss = Some(k.clone());
        if self.ours {
            self.set_kiss()?;
        }
        let at = if !k.available {
            // (no radio bound yet, or a server without the port: `tell` says that)
            String::new()
        } else if !self.kiss_set.done
            || self
                .kiss_sent
                .is_some_and(|(t, at)| (k.on, k.transmit) != (true, t) && at.elapsed() < Duration::from_secs(2))
        {
            String::new()
        } else if !k.on {
            "KISS was switched off from a page: programs can't connect till it's on again".into()
        } else if !k.error.is_empty() {
            format!("KISS: {}", k.error)
        } else if k.listening {
            let port = k.address.rsplit(':').next().unwrap_or("8100");
            let sends = match (k.transmit, self.args.transmit) {
                (true, true) => "programs may transmit",
                (false, true) => "programs may not transmit: that was switched off from a page",
                (_, false) => "receive only",
            };
            format!("KISS TNC: programs connect to {} port {port} ({sends})", self.host)
        } else {
            String::new()
        };
        if !at.is_empty() && at != self.kiss_said {
            say(&at);
            self.kiss_said = at;
        }
        for c in k.clients.iter().filter(|c| !self.clients.contains(c)) {
            say(&format!("Program connected: {c}"));
        }
        for c in self.clients.iter().filter(|c| !k.clients.contains(c)) {
            say(&format!("Program gone: {c}"));
        }
        self.clients = k.clients.clone();
        Ok(())
    }

    /// The modem, if it isn't the server's yet; and whether its channel is in use.
    fn tell(&mut self, now: Instant) -> Result<(), String> {
        if self.ch.silent(now) != self.silent && (self.silent || self.told.is_some()) {
            self.silent = !self.silent;
            say(if self.silent { "No audio comes from the receiver" } else { "The audio is back" });
        }
        if !self.ours {
            if self.asked.is_none_or(|t| now.duration_since(t) >= ASK_AGAIN) {
                self.asked = Some(now);
                let m = modem(self.args, self.tnc, self.receiver, self.take);
                self.rx.send(C::PacketModem(m), MODEM)?;
                self.take = false;
            }
            return Ok(());
        }
        let no_port = "The server has no KISS port (it was started with --kiss off): programs can't connect";
        if self.kiss.as_ref().is_none_or(|k| !k.available)
            && self.asked.is_some_and(|t| now.duration_since(t) > Duration::from_secs(3))
            && self.kiss_said != no_port
        {
            say(no_port);
            self.kiss_said = no_port.into();
        }
        // (one that only receives never says that the channel is clear)
        let busy = !self.args.transmit || self.ch.busy(now);
        let in_use = self.ch.busy(now);
        if self.in_use.1 != in_use {
            self.in_use = (self.in_use.0, in_use, now);
        }
        if self.args.verbose && self.in_use.0 != Some(in_use) && now.duration_since(self.in_use.2) >= HELD {
            self.in_use.0 = Some(in_use);
            say(if in_use { "Channel in use" } else { "Channel clear" });
        }
        if self.told.is_none_or(|(b, t)| b != busy || now.duration_since(t) >= TELL) {
            self.told = Some((busy, now));
            self.rx.send(C::PacketBusy(pb::PacketBusy { receiver_id: self.receiver, busy }), 0)?;
        }
        Ok(())
    }

    // ---- sending ----

    /// The session's transmitter, for the server to send with; no page of it has it open. On a thread of its own: we
    /// go on listening meanwhile.
    fn open_tx(&mut self) {
        self.want_tx = true;
        self.tx_tried = Some(Instant::now());
        let set = pb::TxSettings {
            freq_mhz: Some((self.tnc.dial_hz * 1_000.0).round() as i64),
            mode: Some(pb::TxModeKind::TxDigu as i32),
            profile: Some(pb::TxProfile::ProfileData as i32),
            drive_db: Some(0.0),
            drive4: self.args.drive.map(u32::from),
            ..Default::default()
        };
        let hello =
            pb::Hello { protocol_minor: wire::PROTOCOL_MINOR, session: self.token.clone(), ..Default::default() };
        let (server, (t, r)) = (self.server.clone(), mpsc::channel());
        std::thread::spawn(move || {
            let s = server.socket("/ws/tx", wire::SUBPROTOCOL_TX).map_err(|e| match e {
                Bad::Stop(e) | Bad::Again(e) => e,
            });
            let _ = t.send(s.and_then(|mut s| {
                s.send(C::TxSettings(set), 0)?;
                s.send(C::Hello(hello), HELLO)?;
                Ok(s)
            }));
        });
        self.opening = Some(r);
    }

    fn lose_tx(&mut self) {
        self.tx = None;
        self.ch.keyed = false;
    }

    /// The transmitter's connection: once it's open, the frames that waited for it; and what it says, whether the radio's
    /// keyed.
    fn listen_tx(&mut self, now: Instant) -> Result<(), String> {
        if let Some(r) = self.opening.as_ref().map(|o| o.try_recv())
            && !matches!(r, Err(mpsc::TryRecvError::Empty))
        {
            self.opening = None;
            let frames = std::mem::take(&mut self.unsent);
            match r {
                Ok(Ok(s)) => {
                    (self.tx, self.tx_heard) = (Some(s), now);
                    for frame in frames {
                        self.again += 1;
                        let m = pb::PacketSend { receiver_id: self.receiver, id: self.again, frame };
                        self.rx.send(C::PacketSend(m), 0)?;
                    }
                }
                Ok(Err(e)) => {
                    say(&format!("The transmitter couldn't be opened: {e}"));
                    frames.iter().for_each(|f| say(&format!("{}  [not sent: no transmitter]", words(f))));
                }
                Err(_) => {}
            }
        }
        while let Some(tx) = &mut self.tx {
            match tx.poll() {
                Ok(Some(b)) => {
                    self.tx_heard = now;
                    if let Some(S::TxStatus(s)) = decode(&b).and_then(|m| m.msg) {
                        self.ch.keyed = s.keyed;
                    }
                }
                // (it says something every second)
                Ok(None) if now.duration_since(self.tx_heard) < DEAD => break,
                _ => self.lose_tx(),
            }
        }
        Ok(())
    }

    /// A frame on its way out.
    fn sent(&mut self, t: &pb::PacketTx) -> Result<(), String> {
        let state = State::try_from(t.state).unwrap_or(State::Queued);
        let now = Instant::now();
        if !t.frame.is_empty() {
            self.out.insert(t.seq, (words(&t.frame), t.frame.clone()));
            if state == State::Queued && self.args.transmit {
                self.echoes.push((t.frame.clone(), now));
            }
        }
        let step = match state {
            State::Queued => "waiting",
            State::OnAir => "on the air",
            _ => "",
        };
        if self.args.verbose && !step.is_empty() {
            let from = if t.program.is_empty() { String::new() } else { format!(", from {}", t.program) };
            say(&format!("{}  [{step}{from}]", self.out.get(&t.seq).map_or("", |w| &w.0)));
            if !t.frame.is_empty() {
                out(&dump(&t.frame));
            }
        }
        if state == State::Queued && !self.args.transmit {
            // (it can't go: not left waiting)
            self.rx.send(C::PacketCancel(pb::PacketCancel { receiver_id: self.receiver }), 0)?;
        }
        let what = match state {
            State::Queued | State::OnAir => return Ok(()),
            State::Dropped if !self.args.transmit => "not sent: this was started without --transmit".to_string(),
            State::Sent => "sent".to_string(),
            State::Dropped => format!("not sent: {}", t.reason),
        };
        let (words, frame) = self.out.remove(&t.seq).unwrap_or_default();
        if !self.args.quiet || state == State::Dropped {
            say(&format!("{words}  [{what}]"));
        }
        // (the session's page had the transmitter, and is gone; or ours has died, and we didn't know. A program's frame,
        // not one sent again already)
        if state == State::Dropped && t.reason == NO_TX && t.id == 0 && self.args.transmit && !frame.is_empty() {
            self.unsent.push(frame);
            if self.opening.is_none() {
                say("No page of the session has its transmitter open: opening it, to send that again");
                self.lose_tx();
                self.open_tx();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_in_words() {
        assert_eq!(stamp(0), "1970-01-01 00:00:00");
        assert_eq!(stamp(1_709_210_096_500_000_000), "2024-02-29 12:34:56");
        assert_eq!(stamp(1_798_761_599_000_000_000), "2026-12-31 23:59:59");
        assert_eq!(stamp(1_798_761_600_000_000_000), "2027-01-01 00:00:00");
    }

    #[test]
    fn a_frame_on_one_line() {
        let f = packet::ax25::ui("M0ABC-7", "CQ", &["WIDE1-1"], b"hello\r\x1b[2Jthere").unwrap();
        let w = words(&f);
        assert!(w.contains("M0ABC-7") && w.contains(" | hello | ") && !w.contains(char::is_control), "{w}");
        assert_eq!(words(&[1, 2]), "2 bytes that aren't an AX.25 frame");
        assert_eq!(dump(b"0123456789abcdef\x00z").lines().count(), 2);
        assert!(dump(b"\x00z").ends_with(" .z") && dump(b"\x00z").contains("0000  00 7a "));
        assert_eq!((capital("“é”"), capital("éa"), capital("")), ("“é”".into(), "Éa".into(), String::new()));
    }

    /// Started to receive only, the server has nothing it could send by.
    #[test]
    fn without_transmit_there_is_no_frequency_to_send_on() {
        use clap::Parser;
        let m = |line: &str| {
            let a = Args::parse_from(std::iter::once("x").chain(line.split_whitespace()));
            modem(&a, &a.tnc().unwrap(), 7, false)
        };
        assert_eq!(m("--band 40eu").dial_mhz, 0);
        assert_eq!(m("--band 40eu --drive 9").dial_mhz, 0);
        let t = m("--band 40eu --transmit --drive 9");
        assert_eq!((t.dial_mhz, t.drive4, t.audio_hz, t.il2p, t.il2p_crc), (7_049_450_000, Some(9), 850.0, 2, true));
    }

    #[test]
    fn the_sessions_to_choose_from() {
        let s = |id: &str, name: &str, clients| Session { id: id.into(), name: name.into(), clients };
        let all = [s("a1", "Home", 0), s("b2", "Field day", 2)];
        assert_eq!(find(&all, "field DAY").map(|s| s.id.as_str()), Some("b2"));
        assert_eq!(find(&all, "\"Field day\"").map(|s| s.id.as_str()), Some("b2"));
        assert!(find(&all, "a1").is_some() && find(&all, "Club").is_none() && find(&all, "").is_none());
        assert_eq!(
            which(&all, None, "http://x/"),
            "Which session? Start this with one of these:\n  --session \"Home\"\n  --session \"Field day\"   (open now)"
        );
        assert!(which(&all, Some("Club"), "http://x/").starts_with("There's no session “Club” on the server. Start"));
        assert!(which(&[], None, "http://x/").starts_with("The server has no sessions yet: open http://x/ in"));
        assert!(
            which(&[], Some("Club"), "http://x/").starts_with("There's no session “Club” on the server. The server")
        );
    }

    fn radio(id: u32, name: &str, a: pb::Availability, caps: u32) -> pb::RadioInfo {
        pb::RadioInfo {
            radio_id: id,
            name: name.into(),
            address: format!("192.0.2.{id}"),
            mac: vec![0, 0x1c, 0xc0, 0xa2, 0x3f, id as u8],
            availability: a as i32,
            capabilities: caps,
            ..Default::default()
        }
    }

    #[test]
    fn the_radio_asked_for_or_the_first_that_will_do() {
        use pb::Availability as A;
        let all = [
            radio(1, "Attic", A::Offline, 3),
            radio(2, "Shack", A::InUse, 3),
            radio(3, "Barn", A::Available, 0),
            radio(4, "Shed", A::Available, 3),
        ];
        let id = |w: Option<&str>, had, tx| choose(&all, w, had, tx).map(|r| r.radio_id);
        assert_eq!(id(None, None, false), Ok(3));
        assert_eq!(id(None, None, true), Ok(4));
        assert_eq!(id(None, Some(2), true), Ok(2));
        for w in ["2", "shack", "192.0.2.2", "00:1C:C0:A2:3F:02", "00-1c-c0-a2-3f-02"] {
            assert_eq!(id(Some(w), None, true), Ok(2), "{w}");
        }
        assert!(id(Some("Loft"), None, false).is_err() && id(Some("Barn"), Some(2), false).is_err());
        // (only one in use would do: it's waited for)
        assert_eq!(choose(&all[..2], None, None, true).unwrap().radio_id, 2);
        assert!(choose(&all[..1], None, None, false).is_err() && choose(&all[2..3], None, None, true).is_err());
    }
}
