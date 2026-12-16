//! Hardware controllers plugged into the server computer: E-Coder panels (HID) and MIDI controllers, found as they
//! come and go (`io`). A device serves one radio at a time (kept: the radio of the page that took it), as CAT does,
//! and the page of that radio's session focused last applies it: its controls go to that page (`CtlInput`) to be
//! bound and carried out as the page's own devices' are. The E-Coder's footswitch and paddle key here instead,
//! through the transmitter's connection of that page's session (`DevKey`, carried out by tx.rs with its guards): the
//! paddle by the keyer here, the footswitch as PTT (CW: the key; a voice mode: the page's PTT, whose microphone it
//! is). Nothing keys again by itself after a release: the device going, its radio changing, no page to apply it.

pub mod ecoder;
pub mod io;
pub mod keyer;
pub mod midi;

use std::collections::{BTreeMap, HashMap};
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
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Ecoder => "ecoder",
            Kind::Midi => "midi",
        }
    }
}

/// What the transmitter's connection is to do for a device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DevKey {
    /// A CW key edge at a time on the server's clock (ms).
    Cw { down: bool, at_ms: f64 },
    /// The footswitch's PTT (`toggle`: toggled, which CW ignores).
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
    /// PTT on from the footswitch (held or toggled), and for whom.
    ptt: bool,
    toggled: bool,
    keyer: Keyer,
    /// The session the keying goes to (its transmitter's connection).
    user: Option<String>,
}

struct Dev {
    kind: Kind,
    name: String,
    /// The output report's byte, to the device's reader (E-Coder).
    out: Option<std::sync::mpsc::Sender<u8>>,
    key: Keying,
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

    pub fn added(&self, id: &str, kind: Kind, name: &str, out: Option<std::sync::mpsc::Sender<u8>>) {
        tracing::info!("controller on this computer: {name} ({id})");
        self.inner.lock().devs.insert(
            id.to_string(),
            Dev {
                kind,
                name: name.to_string(),
                out,
                key: Keying::default(),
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
    pub fn opened(&self, id: &str, out: Option<std::sync::mpsc::Sender<u8>>) {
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
            if let Some(r) = ecoder::parse(data).filter(|_| d.kind == Kind::Ecoder) {
                d.key.word = Some(r.word);
            }
            return;
        };
        let page = &i.pages[&c];
        match d.kind {
            Kind::Midi => {
                if midi::forward(data) {
                    let _ = page.tx.send(pb::CtlInput {
                        device: id.to_string(),
                        data: data.to_vec(),
                    });
                }
            }
            Kind::Ecoder => {
                let Some(r) = ecoder::parse(data) else { return };
                let k = &mut d.key;
                let was = k.word.unwrap_or(r.word);
                k.word = Some(r.word);
                if k.user.as_deref() != Some(page.user.as_str()) {
                    release(&i.routes, k, now);
                    k.user = Some(page.user.clone());
                }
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
            if let Some(d) = devs.get_mut(&id)
                && d.key.user != user
            {
                release(routes, &mut d.key, now);
            }
        }
    }

    pub fn keyer(&self, client: u64, k: pb::CtlKeyer) {
        let now = self.now_ms();
        let mut g = self.inner.lock();
        let i = &mut *g;
        let Some(p) = i.pages.get_mut(&client) else { return };
        let foot_changed = p.keyer.foot != k.foot;
        p.keyer = k;
        // (the footswitch's meaning changed under a press: let go)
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
        if let Some(out) = i.devs.get(id).and_then(|d| d.out.as_ref()) {
            let _ = out.send(bits as u8);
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
    k.blocked = k.word.unwrap_or(0) & (ecoder::FOOT | ecoder::DOT | ecoder::DASH);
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
        leds: std::sync::mpsc::Receiver<u8>,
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
        assert_eq!(r.leds.try_iter().collect::<Vec<_>>(), vec![0x15]);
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
