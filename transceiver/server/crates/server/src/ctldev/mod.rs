//! Hardware controllers plugged into the server computer: E-Coder panels, Icom RC-28s and ELAD TM-2s (HID) and MIDI
//! controllers, found as they come and go (`io`). A device serves one radio at a time (kept: the radio of the page that took it), as CAT does,
//! and the page of that radio's session focused last applies it: its controls go to that page (`CtlInput`) to be
//! bound and carried out as the page's own devices' are. The E-Coder's footswitch and paddle key here instead,
//! through the transmitter's connection of that page's session (`DevKey`, carried out by tx.rs with its guards): the
//! paddle by the keyer here, the footswitch as PTT (CW: the key; a voice mode: the page's PTT, whose microphone it
//! is). So do the other controls that page binds to PTT (`CtlKeyer.ptt`: an RC-28's TX button, a TM-2's key, a MIDI
//! note or CC), held or toggled, left out of what goes on to the page. What the page sends back (LEDs, a TM-2's
//! display, MIDI feedback) goes out to the device (`CtlOut`). Nothing keys again by itself after a release: the device
//! going, its radio changing, no page to apply it.

pub mod ecoder;
pub mod io;
pub mod keyer;
pub mod midi;
pub mod rc28;
pub mod tm2;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;
use tokio::sync::{mpsc, watch};
use wire::pb;

use keyer::{Keyer, Mode, Paddle};

const ASSIGN_KEY: &str = "controllers.assign";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ecoder,
    Midi,
    Rc28,
    Tm2,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Ecoder => "ecoder",
            Kind::Midi => "midi",
            Kind::Rc28 => "rc28",
            Kind::Tm2 => "tm2",
        }
    }

    /// The switches a release blocks until let go (those it may key from).
    fn keying(self) -> u32 {
        match self {
            Kind::Ecoder => ecoder::FOOT | ecoder::DOT | ecoder::DASH,
            Kind::Rc28 => rc28::BUTTONS as u32,
            Kind::Tm2 => tm2::BUTTONS,
            Kind::Midi => 0,
        }
    }

    /// Its switches down, from a report (HID devices).
    fn pressed(self, data: &[u8]) -> Option<u32> {
        match self {
            Kind::Ecoder => ecoder::parse(data).map(|r| r.word),
            Kind::Rc28 => rc28::pressed(data),
            Kind::Tm2 => tm2::pressed(data),
            Kind::Midi => None,
        }
    }

    /// What leaves it dark (its LEDs off, a TM-2's display blank).
    pub fn dark(self) -> Option<Vec<u8>> {
        match self {
            Kind::Ecoder => Some(vec![0]),
            Kind::Rc28 => Some(rc28::dark()),
            Kind::Tm2 => Some(tm2::blank()),
            Kind::Midi => None,
        }
    }
}

/// What the transmitter's connection is to do for a device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DevKey {
    /// A CW key edge at a time on the server's clock (ms).
    Cw { down: bool, at_ms: f64 },
    /// PTT from the footswitch or a control bound to it (`toggle`: toggled, which CW ignores).
    Ptt { on: bool, toggle: bool },
}

struct Page {
    mac: Option<String>,
    user: String,
    full: bool,
    seq: u64,
    tx: mpsc::UnboundedSender<pb::CtlInput>,
    keyer: pb::CtlKeyer,
}

#[derive(Default)]
struct Keying {
    /// The switches of the last report (None: none yet; the first is where they are, nothing keyed by it).
    word: Option<u32>,
    /// Switches held at a release: they key again only once let go.
    blocked: u32,
    /// PTT on from the footswitch or the controls bound to it (held or toggled), and for whom.
    ptt: bool,
    toggled: bool,
    /// The switches a release blocks (the device's kind's).
    keys: u32,
    /// MIDI controls bound to PTT down now, and those held at a release.
    midi_down: BTreeSet<String>,
    midi_blocked: BTreeSet<String>,
    keyer: Keyer,
    /// The session the keying goes to (its transmitter's connection).
    user: Option<String>,
}

struct Dev {
    kind: Kind,
    name: String,
    /// Bytes for the device, to its reader (an E-Coder's LED byte, an RC-28's or a TM-2's output report) or MIDI
    /// output port.
    out: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    key: Keying,
    /// The last report passed on (with the switches keyed here cleared): an unchanged one isn't sent again.
    last: Vec<u8>,
}

#[derive(Default)]
struct Inner {
    devs: BTreeMap<String, Dev>,
    /// Each device's radio (its MAC), kept.
    assign: BTreeMap<String, String>,
    pages: HashMap<u64, Page>,
    routes: HashMap<String, mpsc::UnboundedSender<DevKey>>,
    seq: u64,
}

pub struct CtlDevs {
    inner: Mutex<Inner>,
    db: Option<Arc<station::Db>>,
    changed: watch::Sender<u64>,
    epoch: Instant,
    pub available: bool,
    error: Mutex<String>,
}

impl CtlDevs {
    pub fn new(db: Option<Arc<station::Db>>, available: bool) -> Arc<CtlDevs> {
        let assign = db
            .as_ref()
            .and_then(|d| d.setting(ASSIGN_KEY))
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default();
        Arc::new(CtlDevs {
            inner: Mutex::new(Inner {
                assign,
                ..Inner::default()
            }),
            db,
            changed: watch::channel(0).0,
            epoch: Instant::now(),
            available,
            error: Mutex::default(),
        })
    }

    /// The server's clock for key edges, ms.
    pub fn now_ms(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64() * 1000.0
    }

    /// Changes whenever a page's view of the list may have changed.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn bump(&self) {
        self.changed.send_modify(|v| *v += 1);
    }

    pub fn set_error(&self, e: String) {
        if *self.error.lock() != e {
            *self.error.lock() = e;
            self.bump();
        }
    }

    fn keep(&self, i: &Inner) {
        if let Some(db) = &self.db {
            db.set_setting(ASSIGN_KEY, serde_json::to_string(&i.assign).ok().as_deref());
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Devices

    pub fn added(&self, id: &str, kind: Kind, name: &str, out: Option<std::sync::mpsc::Sender<Vec<u8>>>) {
        tracing::info!("controller on this computer: {name} ({id})");
        self.inner.lock().devs.insert(
            id.to_string(),
            Dev {
                kind,
                name: name.to_string(),
                out,
                key: Keying {
                    keys: kind.keying(),
                    ..Keying::default()
                },
                last: vec![],
            },
        );
        self.bump();
    }

    /// It went: whatever it keyed is let go.
    pub fn removed(&self, id: &str) {
        let now = self.now_ms();
        let mut i = self.inner.lock();
        if let Some(mut d) = i.devs.remove(id) {
            tracing::info!("controller gone: {} ({id})", d.name);
            release(&i.routes, &mut d.key, now);
        }
        drop(i);
        self.bump();
    }

    pub fn has(&self, id: &str) -> bool {
        self.inner.lock().devs.contains_key(id)
    }

    /// The devices of a kind found.
    pub fn ids(&self, kind: Kind) -> Vec<String> {
        self.inner.lock().devs.iter().filter(|(_, d)| d.kind == kind).map(|(id, _)| id.clone()).collect()
    }

    /// Whether a device serves a radio: only then is it opened (so a browser on this computer can have it otherwise:
    /// macOS gives HID devices to one program, Windows MIDI inputs too).
    pub fn wanted(&self, id: &str) -> bool {
        let i = self.inner.lock();
        i.devs.contains_key(id) && i.assign.contains_key(id)
    }

    /// It was opened (with its output byte's channel, an E-Coder's) or closed: closed, whatever it keyed is let go.
    pub fn opened(&self, id: &str, out: Option<std::sync::mpsc::Sender<Vec<u8>>>) {
        let now = self.now_ms();
        let mut g = self.inner.lock();
        let i = &mut *g;
        if let Some(d) = i.devs.get_mut(id) {
            if out.is_none() {
                release(&i.routes, &mut d.key, now);
            }
            d.out = out;
        }
    }

    /// The page applying a device: of its radio's pages (signed in), the one focused last.
    fn target(i: &Inner, id: &str) -> Option<u64> {
        let mac = i.assign.get(id)?;
        i.pages
            .iter()
            .filter(|(_, p)| p.full && p.mac.as_deref() == Some(mac.as_str()))
            .max_by_key(|(_, p)| p.seq)
            .map(|(c, _)| *c)
    }

    /// A report or message from a device.
    pub fn input(&self, id: &str, data: &[u8]) {
        let now = self.now_ms();
        let mut g = self.inner.lock();
        let target = Self::target(&g, id);
        let i = &mut *g;
        let Some(d) = i.devs.get_mut(id) else { return };
        let Some(c) = target else {
            // (nobody applies it: nothing keyed, nothing passed on)
            release(&i.routes, &mut d.key, now);
            if let Some(w) = d.kind.pressed(data) {
                d.key.word = Some(w);
            }
            d.last.clear();
            return;
        };
        let page = &i.pages[&c];
        match d.kind {
            Kind::Midi => {
                if !midi::forward(data) {
                    return;
                }
                let bound = midi::control(data).and_then(|(ctl, down)| {
                    let full = format!("{id}/{ctl}");
                    page.keyer
                        .ptt
                        .iter()
                        .find(|p| p.control == full)
                        .map(|p| (full, down, p.toggle))
                });
                let Some((ctl, down, toggle)) = bound else {
                    let _ = page.tx.send(pb::CtlInput {
                        device: id.to_string(),
                        data: data.to_vec(),
                    });
                    return;
                };
                let k = &mut d.key;
                claim(&i.routes, k, &page.user, now);
                let route = i.routes.get(&page.user);
                let send = |m: DevKey| {
                    if let Some(t) = route {
                        let _ = t.send(m);
                    }
                };
                // (held at a release: keys again only once let go)
                if !down && k.midi_blocked.remove(&ctl) {
                    return;
                }
                if k.midi_blocked.contains(&ctl) {
                    return;
                }
                let rose = down && k.midi_down.insert(ctl.clone());
                if !down {
                    k.midi_down.remove(&ctl);
                }
                let held = page
                    .keyer
                    .ptt
                    .iter()
                    .any(|p| !p.toggle && k.midi_down.contains(&p.control));
                key_ptt(k, held, u32::from(rose && toggle), send);
            }
            Kind::Rc28 | Kind::Tm2 => {
                let Some(word) = d.kind.pressed(data) else {
                    // (an RC-28's firmware answer: on to the page as it is)
                    let _ = page.tx.send(pb::CtlInput {
                        device: id.to_string(),
                        data: data.to_vec(),
                    });
                    return;
                };
                let rc28 = d.kind == Kind::Rc28;
                let k = &mut d.key;
                let was = k.word.unwrap_or(word);
                k.word = Some(word);
                claim(&i.routes, k, &page.user, now);
                k.blocked &= word;
                let route = i.routes.get(&page.user);
                let send = |m: DevKey| {
                    if let Some(t) = route {
                        let _ = t.send(m);
                    }
                };
                let (mut hold, mut toggle) = (0u32, 0u32);
                for p in &page.keyer.ptt {
                    let bit = if rc28 {
                        rc28::bit(&p.control)
                    } else {
                        tm2::bit(&p.control)
                    };
                    match bit {
                        Some(b) if p.toggle => toggle |= b,
                        Some(b) => hold |= b,
                        None => {}
                    }
                }
                let free = word & !k.blocked;
                let rose = free & !was;
                key_ptt(k, free & hold != 0, (rose & toggle).count_ones(), send);
                let mask = hold | toggle;
                let out = if rc28 {
                    rc28::strip(data, mask)
                } else {
                    tm2::strip(data, mask)
                };
                // (the RC-28's dial reports its counts: each is news, the same bytes or not)
                let turned = rc28 && out.get(1).is_some_and(|&n| n != 0);
                if turned || out != d.last {
                    d.last = out.clone();
                    let _ = page.tx.send(pb::CtlInput {
                        device: id.to_string(),
                        data: out,
                    });
                }
            }
            Kind::Ecoder => {
                let Some(r) = ecoder::parse(data) else { return };
                let k = &mut d.key;
                let was = k.word.unwrap_or(r.word);
                k.word = Some(r.word);
                claim(&i.routes, k, &page.user, now);
                // (a switch held at a release keys again only once let go)
                k.blocked &= r.word;
                let route = i.routes.get(&page.user);
                let send = |m: DevKey| {
                    if let Some(t) = route {
                        let _ = t.send(m);
                    }
                };
                let ch = r.word ^ was;
                let cfg = &page.keyer;
                let mut mask = ecoder::DOT | ecoder::DASH;
                if cfg.foot == 1 || cfg.foot == 2 {
                    mask |= ecoder::FOOT;
                    if ch & ecoder::FOOT != 0 && k.blocked & ecoder::FOOT == 0 {
                        let down = r.word & ecoder::FOOT != 0;
                        if cfg.foot == 1 && down != k.ptt {
                            k.ptt = down;
                            send(DevKey::Ptt {
                                on: down,
                                toggle: false,
                            });
                        } else if cfg.foot == 2 && down {
                            k.toggled = !k.toggled;
                            send(DevKey::Ptt {
                                on: k.toggled,
                                toggle: true,
                            });
                        }
                    }
                }
                k.keyer.mode = Mode::parse(&cfg.paddle);
                k.keyer.wpm = if cfg.wpm > 0.0 { cfg.wpm } else { 20.0 };
                k.keyer.weight = if cfg.weight > 0 { cfg.weight } else { 50 };
                let mut edges = vec![];
                for (bit, contact) in [(ecoder::DOT, Paddle::Dit), (ecoder::DASH, Paddle::Dah)] {
                    if ch & bit == 0 || k.blocked & bit != 0 {
                        continue;
                    }
                    let p = if cfg.swap { contact.other() } else { contact };
                    // (straight: the dot contact is the key)
                    if k.keyer.mode == Mode::Straight && p != Paddle::Dit {
                        continue;
                    }
                    k.keyer.paddle(p, r.word & bit != 0, now, &mut edges);
                }
                for (down, at_ms) in edges {
                    send(DevKey::Cw { down, at_ms });
                }
                if r.turned() || ch & !mask != 0 {
                    let _ = page.tx.send(pb::CtlInput {
                        device: id.to_string(),
                        data: ecoder::strip(data, mask),
                    });
                }
            }
        }
    }

    /// The keyer's timer (the device's reader calls it every few milliseconds).
    pub fn poll(&self, id: &str) {
        let now = self.now_ms();
        let mut g = self.inner.lock();
        let i = &mut *g;
        let Some(d) = i.devs.get_mut(id) else { return };
        if !d.key.keyer.busy() {
            return;
        }
        let mut edges = vec![];
        d.key.keyer.poll(now, &mut edges);
        if let Some(t) = d.key.user.as_ref().and_then(|u| i.routes.get(u)) {
            for (down, at_ms) in edges {
                let _ = t.send(DevKey::Cw { down, at_ms });
            }
        }
    }

    /// Whether `user`'s transmitter lease is to be renewed for a device: it keys for that session now.
    pub fn renews_for(&self, user: &str) -> bool {
        self.inner
            .lock()
            .devs
            .values()
            .any(|d| d.key.user.as_deref() == Some(user) && (d.key.ptt || d.key.toggled || d.key.keyer.busy()))
    }

    // -----------------------------------------------------------------------------------------------------------
    // Pages

    /// A page's session and radio (as it binds, or its session holds none: None), and where its inputs go. A page
    /// moving to another radio lets go of what the devices of its old one keyed for it.
    pub fn page(
        &self,
        client: u64,
        mac: Option<&str>,
        user: &str,
        full: bool,
        tx: &mpsc::UnboundedSender<pb::CtlInput>,
    ) {
        let now = self.now_ms();
        let mut i = self.inner.lock();
        let before: Vec<(String, Option<u64>)> = i.devs.keys().map(|d| (d.clone(), Self::target(&i, d))).collect();
        i.seq += 1;
        let seq = i.seq;
        let keyer = i.pages.get(&client).map(|p| p.keyer.clone()).unwrap_or_default();
        i.pages.insert(
            client,
            Page {
                mac: mac.map(str::to_string),
                user: user.to_string(),
                full,
                seq,
                tx: tx.clone(),
                keyer,
            },
        );
        self.retarget(&mut i, before, now);
        drop(i);
        self.bump();
    }

    /// The page closed.
    pub fn gone(&self, client: u64) {
        let now = self.now_ms();
        let mut i = self.inner.lock();
        let before: Vec<(String, Option<u64>)> = i.devs.keys().map(|d| (d.clone(), Self::target(&i, d))).collect();
        if i.pages.remove(&client).is_none() {
            return;
        }
        self.retarget(&mut i, before, now);
        drop(i);
        self.bump();
    }

    /// The page focused: it applies its radio's devices now.
    pub fn focus(&self, client: u64) {
        let now = self.now_ms();
        let mut i = self.inner.lock();
        let before: Vec<(String, Option<u64>)> = i.devs.keys().map(|d| (d.clone(), Self::target(&i, d))).collect();
        i.seq += 1;
        let seq = i.seq;
        let Some(p) = i.pages.get_mut(&client) else { return };
        p.seq = seq;
        self.retarget(&mut i, before, now);
        drop(i);
        self.bump();
    }

    /// A device whose page changed to another session's, or to none: what it keyed is let go.
    fn retarget(&self, i: &mut Inner, before: Vec<(String, Option<u64>)>, now: f64) {
        for (id, was) in before {
            let t = Self::target(i, &id);
            if t == was {
                continue;
            }
            let user = t.and_then(|c| i.pages.get(&c)).map(|p| p.user.clone());
            let Inner { devs, routes, .. } = i;
            if let Some(d) = devs.get_mut(&id) {
                if d.key.user != user {
                    release(routes, &mut d.key, now);
                }
                d.last.clear();
                // (nobody applies it: what the last page showed on it goes)
                if t.is_none()
                    && matches!(d.kind, Kind::Rc28 | Kind::Tm2)
                    && let (Some(out), Some(b)) = (&d.out, d.kind.dark())
                {
                    let _ = out.send(b);
                }
            }
        }
    }

    pub fn keyer(&self, client: u64, k: pb::CtlKeyer) {
        let now = self.now_ms();
        let mut g = self.inner.lock();
        let i = &mut *g;
        let Some(p) = i.pages.get_mut(&client) else { return };
        let foot_changed = p.keyer.foot != k.foot || p.keyer.ptt != k.ptt;
        p.keyer = k;
        // (the footswitch's meaning, or which controls key PTT, changed under a press: let go)
        if foot_changed {
            let ids: Vec<String> = i
                .devs
                .keys()
                .filter(|d| Self::target(i, d) == Some(client))
                .cloned()
                .collect();
            for id in ids {
                if let Some(d) = i.devs.get_mut(&id) {
                    release(&i.routes, &mut d.key, now);
                }
            }
        }
    }

    /// Take a device for the page's radio (on) or let it go. Signed-in pages only.
    pub fn assign(&self, client: u64, id: &str, on: bool) -> Result<(), String> {
        let now = self.now_ms();
        let mut i = self.inner.lock();
        let Some(p) = i.pages.get(&client) else {
            return Err("no such page".into());
        };
        if !p.full {
            return Err("sign in to use the server computer's controllers".into());
        }
        if !i.devs.contains_key(id) && on {
            return Err("no such controller on the server computer".into());
        }
        let mac = p.mac.clone();
        if on {
            let Some(mac) = mac else {
                return Err("take a radio first".into());
            };
            i.assign.insert(id.to_string(), mac);
        } else {
            i.assign.remove(id);
        }
        let Inner { devs, routes, .. } = &mut *i;
        if let Some(d) = devs.get_mut(id) {
            release(routes, &mut d.key, now);
        }
        self.keep(&i);
        drop(i);
        self.bump();
        Ok(())
    }

    /// An E-Coder's output byte, from the page applying it (any other's is ignored).
    pub fn leds(&self, client: u64, id: &str, bits: u32) {
        let i = self.inner.lock();
        if Self::target(&i, id) != Some(client) {
            return;
        }
        if let Some(out) = i
            .devs
            .get(id)
            .filter(|d| d.kind == Kind::Ecoder)
            .and_then(|d| d.out.as_ref())
        {
            let _ = out.send(vec![bits as u8]);
        }
    }

    /// Bytes for a device from the page applying it (any other's are ignored): an RC-28's LED report, a TM-2's
    /// display, MIDI messages (notes and CCs only, whole).
    pub fn out(&self, client: u64, id: &str, data: &[u8]) {
        let i = self.inner.lock();
        if Self::target(&i, id) != Some(client) {
            return;
        }
        let Some(d) = i.devs.get(id) else { return };
        let Some(bytes) = out_bytes(d.kind, data) else { return };
        if let Some(out) = &d.out {
            let _ = out.send(bytes);
        }
    }

    /// The list as a page sees it.
    pub fn view(&self, client: u64, radio_name: impl Fn(&str) -> String) -> pb::CtlDevices {
        let i = self.inner.lock();
        let mine = i.pages.get(&client).and_then(|p| p.mac.clone());
        let devices = i
            .devs
            .iter()
            .map(|(id, d)| {
                let radio = i.assign.get(id).cloned().unwrap_or_default();
                pb::CtlDevice {
                    id: id.clone(),
                    kind: d.kind.name().into(),
                    name: d.name.clone(),
                    radio_name: if radio.is_empty() {
                        String::new()
                    } else {
                        radio_name(&radio)
                    },
                    here: !radio.is_empty() && mine.as_deref() == Some(radio.as_str()),
                    applying: Self::target(&i, id) == Some(client),
                    radio,
                }
            })
            .collect();
        pb::CtlDevices {
            devices,
            available: self.available,
            error: self.error.lock().clone(),
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // The transmitters' connections

    /// A session's transmitter connection takes its devices' keying through `tx` (the latest of its pages').
    pub fn route(&self, user: &str, tx: mpsc::UnboundedSender<DevKey>) {
        self.inner.lock().routes.insert(user.to_string(), tx);
    }

    pub fn unroute(&self, user: &str, tx: &mpsc::UnboundedSender<DevKey>) {
        let mut i = self.inner.lock();
        if i.routes.get(user).is_some_and(|t| t.same_channel(tx)) {
            i.routes.remove(user);
        }
    }
}

/// What a page may send a device: a whole report of its kind (shorter: padded), or MIDI notes and CCs.
fn out_bytes(kind: Kind, data: &[u8]) -> Option<Vec<u8>> {
    let len = match kind {
        Kind::Ecoder => return None,
        Kind::Midi => {
            let ok = !data.is_empty()
                && data.len().is_multiple_of(3)
                && data.chunks(3).all(|m| midi::forward(m) && m[0] & 0xf0 != 0xe0);
            return ok.then(|| data.to_vec());
        }
        Kind::Rc28 => rc28::REPORT_LEN,
        Kind::Tm2 => tm2::OUTPUT_LEN,
    };
    if data.is_empty() || data.len() > len {
        return None;
    }
    let mut v = data.to_vec();
    v.resize(len, 0);
    Some(v)
}

/// A device's keying now for `user`'s session: what it keyed for another let go first.
fn claim(routes: &HashMap<String, mpsc::UnboundedSender<DevKey>>, k: &mut Keying, user: &str, now: f64) {
    if k.user.as_deref() != Some(user) {
        release(routes, k, now);
        k.user = Some(user.to_string());
    }
}

/// PTT from the controls bound to it: `held`, whether one held is down now; `presses`, how many toggling ones went
/// down.
fn key_ptt(k: &mut Keying, held: bool, presses: u32, send: impl Fn(DevKey)) {
    if held != k.ptt {
        k.ptt = held;
        send(DevKey::Ptt {
            on: held,
            toggle: false,
        });
    }
    for _ in 0..presses {
        k.toggled = !k.toggled;
        send(DevKey::Ptt {
            on: k.toggled,
            toggle: true,
        });
    }
}

/// Everything a device keys let go: PTT off, the keyer stopped (a straight key up), the switches held now blocked
/// until let go.
fn release(routes: &HashMap<String, mpsc::UnboundedSender<DevKey>>, k: &mut Keying, now: f64) {
    let route = k.user.as_ref().and_then(|u| routes.get(u));
    let send = |m: DevKey| {
        if let Some(t) = route {
            let _ = t.send(m);
        }
    };
    if k.ptt || k.toggled {
        send(DevKey::Ptt {
            on: false,
            toggle: false,
        });
    }
    let busy = k.keyer.busy();
    let mut edges = vec![];
    k.keyer.stop(now, &mut edges);
    if busy && edges.is_empty() {
        edges.push((false, now));
    }
    for (down, at_ms) in edges {
        send(DevKey::Cw { down, at_ms });
    }
    k.ptt = false;
    k.toggled = false;
    k.blocked = k.word.unwrap_or(0) & k.keys;
    let down = std::mem::take(&mut k.midi_down);
    k.midi_blocked.extend(down);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rep(b3: u8, b1: u8, dial: i8) -> Vec<u8> {
        let mut b = vec![0u8; 17];
        b[0] = 0xff;
        b[1] = b1;
        b[3] = b3;
        b[13] = dial as u8;
        b
    }
    const IDLE: u8 = 0;
    const FOOT: u8 = 0x08;
    const DOT: u8 = 0x20;
    const DASH: u8 = 0x10;

    struct Rig {
        hub: Arc<CtlDevs>,
        page_rx: mpsc::UnboundedReceiver<pb::CtlInput>,
        page_tx: mpsc::UnboundedSender<pb::CtlInput>,
        keys: mpsc::UnboundedReceiver<DevKey>,
        leds: std::sync::mpsc::Receiver<Vec<u8>>,
    }

    /// An E-Coder on radio "aa", page 1 of session "u" applying it (signed in), its transmitter connected.
    fn rig(foot: u32) -> Rig {
        let hub = CtlDevs::new(None, true);
        let (tx, rx) = std::sync::mpsc::channel();
        hub.added("ecoder:1", Kind::Ecoder, "E-Coder panel", Some(tx));
        let (page_tx, page_rx) = mpsc::unbounded_channel();
        hub.page(1, Some("aa"), "u", true, &page_tx);
        hub.assign(1, "ecoder:1", true).unwrap();
        hub.keyer(
            1,
            pb::CtlKeyer {
                foot,
                paddle: "iambicB".into(),
                swap: false,
                wpm: 20.0,
                weight: 50,
                ..Default::default()
            },
        );
        let (ktx, keys) = mpsc::unbounded_channel();
        hub.route("u", ktx);
        hub.input("ecoder:1", &rep(IDLE, 0, 0));
        Rig {
            hub,
            page_rx,
            page_tx,
            keys,
            leds: rx,
        }
    }

    fn drain<T>(rx: &mut mpsc::UnboundedReceiver<T>) -> Vec<T> {
        let mut v = vec![];
        while let Ok(m) = rx.try_recv() {
            v.push(m);
        }
        v
    }

    fn ptts(keys: &mut mpsc::UnboundedReceiver<DevKey>) -> Vec<bool> {
        drain(keys)
            .into_iter()
            .filter_map(|k| if let DevKey::Ptt { on, .. } = k { Some(on) } else { None })
            .collect()
    }

    #[test]
    fn a_device_is_wanted_open_only_while_it_serves_a_radio_and_closing_it_lets_go() {
        let hub = CtlDevs::new(None, true);
        hub.added("ecoder:2", Kind::Ecoder, "E-Coder panel", None);
        assert!(!hub.wanted("ecoder:2"));
        let (page_tx, _page_rx) = mpsc::unbounded_channel();
        hub.page(1, Some("aa"), "u", true, &page_tx);
        hub.assign(1, "ecoder:2", true).unwrap();
        assert!(hub.wanted("ecoder:2") && !hub.wanted("ecoder:9"));
        assert_eq!(hub.ids(Kind::Ecoder), vec!["ecoder:2".to_string()]);
        // Opened: the footswitch keys; closed: let go.
        hub.keyer(1, pb::CtlKeyer { foot: 1, paddle: "iambicB".into(), wpm: 20.0, weight: 50, ..Default::default() });
        let (ktx, mut keys) = mpsc::unbounded_channel();
        hub.route("u", ktx);
        let (tx, _rx) = std::sync::mpsc::channel();
        hub.opened("ecoder:2", Some(tx));
        hub.input("ecoder:2", &rep(IDLE, 0, 0));
        hub.input("ecoder:2", &rep(FOOT, 0, 0));
        hub.opened("ecoder:2", None);
        assert_eq!(ptts(&mut keys), vec![true, false]);
        hub.assign(1, "ecoder:2", false).unwrap();
        assert!(!hub.wanted("ecoder:2"));
    }

    #[test]
    fn passes_the_rest_on_to_the_page_applying_it_with_the_keying_bits_cleared() {
        let mut r = rig(1);
        r.hub.input("ecoder:1", &rep(FOOT | DOT, 0x02, 5));
        let got = drain(&mut r.page_rx);
        assert_eq!(got.len(), 1);
        assert_eq!(
            ecoder::parse(&got[0].data),
            Some(ecoder::Report {
                word: 0x2,
                dial: 5,
                knobs: [0; 3]
            })
        );
        // Idle reports, and the footswitch alone, aren't passed on.
        r.hub.input("ecoder:1", &rep(FOOT | DOT, 0x02, 0));
        r.hub.input("ecoder:1", &rep(DOT, 0x02, 0));
        assert!(drain(&mut r.page_rx).is_empty());
        // The footswitch as the page's own binding (foot 0): passed on.
        r.hub.keyer(
            1,
            pb::CtlKeyer {
                foot: 0,
                ..Default::default()
            },
        );
        r.hub.input("ecoder:1", &rep(FOOT, 0x02, 0));
        assert_eq!(
            ecoder::parse(&drain(&mut r.page_rx)[0].data).unwrap().word,
            0x2 | ecoder::FOOT
        );
    }

    #[test]
    fn the_footswitch_holds_or_toggles_ptt() {
        let mut r = rig(1);
        r.hub.input("ecoder:1", &rep(FOOT, 0, 0));
        assert!(r.hub.renews_for("u") && !r.hub.renews_for("other"));
        r.hub.input("ecoder:1", &rep(IDLE, 0, 0));
        assert_eq!(ptts(&mut r.keys), vec![true, false]);
        assert!(!r.hub.renews_for("u"));
        r.hub.keyer(
            1,
            pb::CtlKeyer {
                foot: 2,
                ..Default::default()
            },
        );
        for b in [FOOT, IDLE, FOOT, IDLE] {
            r.hub.input("ecoder:1", &rep(b, 0, 0));
        }
        assert_eq!(ptts(&mut r.keys), vec![true, false]);
    }

    #[test]
    fn the_paddle_keys_cw_edges_through_the_keyer() {
        let mut r = rig(1);
        r.hub.input("ecoder:1", &rep(DOT, 0, 0));
        r.hub.input("ecoder:1", &rep(IDLE, 0, 0));
        let k = drain(&mut r.keys);
        assert!(
            matches!(k[..], [DevKey::Cw { down: true, at_ms: a }, DevKey::Cw { down: false, at_ms: b }] if (b - a - 60.0).abs() < 1e-9)
        );
        // Straight and swapped: the dash contact is the key.
        r.hub.keyer(
            1,
            pb::CtlKeyer {
                foot: 1,
                paddle: "straight".into(),
                swap: true,
                wpm: 20.0,
                weight: 50,
                ..Default::default()
            },
        );
        std::thread::sleep(std::time::Duration::from_millis(150));
        r.hub.poll("ecoder:1");
        drain(&mut r.keys);
        r.hub.input("ecoder:1", &rep(DOT, 0, 0));
        assert!(drain(&mut r.keys).is_empty());
        r.hub.input("ecoder:1", &rep(DASH, 0, 0));
        r.hub.input("ecoder:1", &rep(IDLE, 0, 0));
        let k = drain(&mut r.keys);
        assert!(
            matches!(k[..], [DevKey::Cw { down: true, .. }, DevKey::Cw { down: false, .. }]),
            "{k:?}"
        );
    }

    #[test]
    fn unplugging_lets_go_of_ptt_and_the_key() {
        let mut r = rig(1);
        r.hub.keyer(
            1,
            pb::CtlKeyer {
                foot: 1,
                paddle: "straight".into(),
                swap: false,
                wpm: 20.0,
                weight: 50,
                ..Default::default()
            },
        );
        r.hub.input("ecoder:1", &rep(FOOT | DOT, 0, 0));
        drain(&mut r.keys);
        r.hub.removed("ecoder:1");
        let k = drain(&mut r.keys);
        assert!(k.contains(&DevKey::Ptt {
            on: false,
            toggle: false
        }));
        assert!(k.iter().any(|x| matches!(x, DevKey::Cw { down: false, .. })));
        assert!(!r.hub.renews_for("u"));
    }

    #[test]
    fn no_page_to_apply_it_lets_go_and_nothing_keys_again_until_released() {
        let mut r = rig(1);
        r.hub.input("ecoder:1", &rep(FOOT, 0, 0));
        assert_eq!(ptts(&mut r.keys), vec![true]);
        r.hub.gone(1);
        assert_eq!(ptts(&mut r.keys), vec![false]);
        // Still held: a page coming back doesn't key it; let go and pressed again does.
        r.hub.page(2, Some("aa"), "u", true, &r.page_tx);
        r.hub.keyer(
            2,
            pb::CtlKeyer {
                foot: 1,
                ..Default::default()
            },
        );
        r.hub.input("ecoder:1", &rep(FOOT, 0, 0));
        r.hub.input("ecoder:1", &rep(FOOT, 0, 0));
        assert!(ptts(&mut r.keys).is_empty());
        r.hub.input("ecoder:1", &rep(IDLE, 0, 0));
        r.hub.input("ecoder:1", &rep(FOOT, 0, 0));
        assert_eq!(ptts(&mut r.keys), vec![true]);
    }

    #[test]
    fn the_radios_page_focused_last_applies_it_and_only_signed_in_pages() {
        let r = rig(1);
        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let (tx3, mut rx3) = mpsc::unbounded_channel();
        r.hub.page(2, Some("aa"), "u", true, &tx2);
        r.hub.page(3, Some("bb"), "v", true, &tx3);
        // The newest page of the radio applies it; another radio's never does.
        assert!(r.hub.view(2, |_| "HL2".into()).devices[0].applying);
        assert!(!r.hub.view(1, |_| "HL2".into()).devices[0].applying);
        r.hub.focus(1);
        assert!(r.hub.view(1, |_| "HL2".into()).devices[0].applying);
        r.hub.focus(3);
        let v = r.hub.view(3, |m| format!("radio {m}"));
        assert!(!v.devices[0].applying && !v.devices[0].here);
        assert_eq!(
            (v.devices[0].radio.as_str(), v.devices[0].radio_name.as_str()),
            ("aa", "radio aa")
        );
        r.hub.input("ecoder:1", &rep(IDLE, 0x02, 0));
        assert!(drain(&mut rx2).is_empty() && drain(&mut rx3).is_empty());
        // A listening page can't take it, nor apply it.
        let (tx4, _rx4) = mpsc::unbounded_channel();
        r.hub.page(4, Some("aa"), "w", false, &tx4);
        assert!(r.hub.assign(4, "ecoder:1", true).is_err());
        r.hub.focus(4);
        assert!(!r.hub.view(4, |_| String::new()).devices[0].applying);
        // Let go: it serves no radio.
        r.hub.assign(1, "ecoder:1", false).unwrap();
        assert_eq!(r.hub.view(1, |_| String::new()).devices[0].radio, "");
    }

    #[test]
    fn leds_only_from_the_page_applying_it() {
        let r = rig(1);
        r.hub.leds(1, "ecoder:1", 0x15);
        let (tx2, _rx2) = mpsc::unbounded_channel();
        r.hub.page(2, Some("bb"), "v", true, &tx2);
        r.hub.leds(2, "ecoder:1", 0x1f);
        assert_eq!(r.leds.try_iter().collect::<Vec<_>>(), vec![vec![0x15]]);
    }

    #[test]
    fn midi_goes_on_to_the_page_filtered() {
        let hub = CtlDevs::new(None, true);
        hub.added("midi:DJ", Kind::Midi, "DJ", None);
        let (tx, mut rx) = mpsc::unbounded_channel();
        hub.page(1, Some("aa"), "u", true, &tx);
        hub.input("midi:DJ", &[0xb0, 21, 1]);
        assert!(drain(&mut rx).is_empty(), "not taken for a radio yet");
        hub.assign(1, "midi:DJ", true).unwrap();
        hub.input("midi:DJ", &[0xb0, 21, 1]);
        hub.input("midi:DJ", &[0xf8]);
        let got = drain(&mut rx);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].device.as_str(), &got[0].data[..]),
            ("midi:DJ", &[0xb0u8, 21, 1][..])
        );
    }

    /// A device of `kind` on radio "aa", page 1 of session "u" applying it, these controls bound to PTT there.
    fn other(kind: Kind, id: &str, ptt: &[(&str, bool)]) -> Rig {
        let hub = CtlDevs::new(None, true);
        let (tx, rx) = std::sync::mpsc::channel();
        hub.added(id, kind, "dev", Some(tx));
        let (page_tx, page_rx) = mpsc::unbounded_channel();
        hub.page(1, Some("aa"), "u", true, &page_tx);
        hub.assign(1, id, true).unwrap();
        let ptt = ptt
            .iter()
            .map(|&(c, toggle)| pb::CtlPttInput {
                control: c.into(),
                toggle,
            })
            .collect();
        hub.keyer(
            1,
            pb::CtlKeyer {
                ptt,
                ..Default::default()
            },
        );
        let (ktx, keys) = mpsc::unbounded_channel();
        hub.route("u", ktx);
        Rig {
            hub,
            page_rx,
            page_tx,
            keys,
            leds: rx,
        }
    }

    fn rc(buttons: u8, speed: u8) -> Vec<u8> {
        let mut b = vec![0u8; 32];
        b[0] = 1;
        b[1] = speed;
        b[3] = if speed > 0 { 1 } else { 0 };
        b[5] = buttons;
        b
    }

    #[test]
    fn an_rc28s_tx_button_is_ptt_here_and_the_rest_goes_on() {
        let mut r = other(Kind::Rc28, "rc28:1", &[("rc28:ptt", false)]);
        r.hub.input("rc28:1", &rc(0x07, 0));
        r.hub.input("rc28:1", &rc(0x06, 0));
        assert!(r.hub.renews_for("u"));
        // (the dial turned while held: on to the page, TX shown released)
        r.hub.input("rc28:1", &rc(0x06, 3));
        r.hub.input("rc28:1", &rc(0x06, 3));
        r.hub.input("rc28:1", &rc(0x04, 0));
        r.hub.input("rc28:1", &rc(0x07, 0));
        assert_eq!(ptts(&mut r.keys), vec![true, false]);
        let got: Vec<Vec<u8>> = drain(&mut r.page_rx).into_iter().map(|m| m.data).collect();
        assert_eq!(
            got.iter().map(|d| (d[1], d[5])).collect::<Vec<_>>(),
            vec![(0, 7), (3, 7), (3, 7), (0, 5), (0, 7)]
        );
    }

    #[test]
    fn an_rc28_toggled_ptt_lets_go_when_it_goes() {
        let mut r = other(Kind::Rc28, "rc28:1", &[("rc28:f1", true)]);
        for b in [0x07, 0x05, 0x07] {
            r.hub.input("rc28:1", &rc(b, 0));
        }
        assert_eq!(ptts(&mut r.keys), vec![true]);
        r.hub.removed("rc28:1");
        assert_eq!(ptts(&mut r.keys), vec![false]);
        assert!(!r.hub.renews_for("u"));
    }

    #[test]
    fn a_tm2_key_held_at_a_release_keys_again_only_once_let_go() {
        let tm = |b: u32| {
            let mut v = vec![1u8, 0, 0, 0, 0, 0, 0, 0, 0];
            let w = !b & tm2::BUTTONS;
            v[7] = w as u8;
            v[8] = (w >> 8) as u8;
            v
        };
        let mut r = other(Kind::Tm2, "tm2:1", &[("tm2:f6", false)]);
        r.hub.input("tm2:1", &tm(0));
        r.hub.input("tm2:1", &tm(0x20));
        assert_eq!(ptts(&mut r.keys), vec![true]);
        r.hub.gone(1);
        assert_eq!(ptts(&mut r.keys), vec![false]);
        // (nobody applies it now: its display blanked)
        assert_eq!(r.leds.try_iter().last(), Some(tm2::blank()));
        r.hub.page(2, Some("aa"), "u", true, &r.page_tx);
        r.hub.keyer(
            2,
            pb::CtlKeyer {
                ptt: vec![pb::CtlPttInput {
                    control: "tm2:f6".into(),
                    toggle: false,
                }],
                ..Default::default()
            },
        );
        r.hub.input("tm2:1", &tm(0x20));
        assert!(ptts(&mut r.keys).is_empty());
        r.hub.input("tm2:1", &tm(0));
        r.hub.input("tm2:1", &tm(0x20));
        assert_eq!(ptts(&mut r.keys), vec![true]);
        // Its key never reaches the page; another does.
        let got = drain(&mut r.page_rx);
        assert!(got.iter().all(|m| tm2::pressed(&m.data) == Some(0)));
        r.hub.input("tm2:1", &tm(0x21));
        assert_eq!(tm2::pressed(&drain(&mut r.page_rx)[0].data), Some(1));
    }

    #[test]
    fn a_midi_note_or_cc_bound_to_ptt_keys_here_and_isnt_passed_on() {
        let mut r = other(
            Kind::Midi,
            "midi:DJ",
            &[("midi:DJ/note:1:36", false), ("midi:DJ/cc:2:64", true)],
        );
        r.hub.input("midi:DJ", &[0x90, 36, 100]);
        r.hub.input("midi:DJ", &[0x90, 37, 100]);
        r.hub.input("midi:DJ", &[0x80, 36, 0]);
        assert_eq!(ptts(&mut r.keys), vec![true, false]);
        for v in [127, 0, 127, 0] {
            r.hub.input("midi:DJ", &[0xb1, 64, v]);
        }
        assert_eq!(ptts(&mut r.keys), vec![true, false]);
        let got = drain(&mut r.page_rx);
        assert_eq!(got.len(), 1);
        assert_eq!(&got[0].data[..], &[0x90, 37, 100]);
        // Held as the device goes: let go, and not keyed again by the same press.
        r.hub.input("midi:DJ", &[0x90, 36, 100]);
        r.hub.gone(1);
        r.hub.page(2, Some("aa"), "u", true, &r.page_tx);
        r.hub.keyer(
            2,
            pb::CtlKeyer {
                ptt: vec![pb::CtlPttInput {
                    control: "midi:DJ/note:1:36".into(),
                    toggle: false,
                }],
                ..Default::default()
            },
        );
        r.hub.input("midi:DJ", &[0x90, 36, 90]);
        assert_eq!(ptts(&mut r.keys), vec![true, false]);
        r.hub.input("midi:DJ", &[0x80, 36, 0]);
        r.hub.input("midi:DJ", &[0x90, 36, 90]);
        assert_eq!(ptts(&mut r.keys), vec![true]);
    }

    #[test]
    fn output_only_from_the_page_applying_it_and_only_whole() {
        let r = other(Kind::Rc28, "rc28:1", &[]);
        r.hub.out(1, "rc28:1", &[1, 0x0e]);
        r.hub.out(1, "rc28:1", &[0; 40]);
        let (tx2, _rx2) = mpsc::unbounded_channel();
        r.hub.page(2, Some("bb"), "v", true, &tx2);
        r.hub.out(2, "rc28:1", &[1, 0]);
        let got: Vec<Vec<u8>> = r.leds.try_iter().collect();
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].len(), &got[0][..2]), (32, &[1u8, 0x0e][..]));
        assert_eq!(
            out_bytes(Kind::Midi, &[0x90, 1, 127, 0xb0, 2, 3]),
            Some(vec![0x90, 1, 127, 0xb0, 2, 3])
        );
        assert_eq!(out_bytes(Kind::Midi, &[0x90, 1]), None);
        assert_eq!(out_bytes(Kind::Midi, &[0xf0, 1, 2]), None);
        assert_eq!(out_bytes(Kind::Tm2, &[1]).map(|v| v.len()), Some(43));
        assert_eq!(out_bytes(Kind::Ecoder, &[1]), None);
    }

    #[test]
    fn the_assignment_is_kept() {
        let db = Arc::new(station::Db::memory());
        let hub = CtlDevs::new(Some(db.clone()), true);
        hub.added("midi:DJ", Kind::Midi, "DJ", None);
        let (tx, _rx) = mpsc::unbounded_channel();
        hub.page(1, Some("aa"), "u", true, &tx);
        hub.assign(1, "midi:DJ", true).unwrap();
        let again = CtlDevs::new(Some(db), true);
        again.added("midi:DJ", Kind::Midi, "DJ", None);
        assert_eq!(again.view(1, |_| String::new()).devices[0].radio, "aa");
    }
}
