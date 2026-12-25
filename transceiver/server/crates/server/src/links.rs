//! Each radio's CAT, TCI and KISS TNC: its own rigctld, Kenwood, TCI and KISS ports, served only by a browser whose
//! session holds that radio. A program on one radio's ports can never reach another radio: with sessions on different radios at
//! once, each radio's programs follow their own.
//!
//! Ports are numbered by the radio's slot: the first radio has the server's (`--cat`, `--cat-kenwood`, `--tci`,
//! `--kiss`, 4532, 4531, 40001 and 8100 unless set), each further radio the same plus 10 a slot (the second 4542, 4541,
//! 40011, 8110). A radio's slot is given the first time a session takes it and kept (the database), so its ports never
//! change. The ports open as before: CAT while a browser serves the radio's CAT, TCI and KISS while they're switched on
//! (each radio's own switches).

use crate::cat::{self, CatHub, TxRoutes};
use crate::packet::{Packet, Specs};
use crate::tci::Tci;
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use wire::pb;

/// The ports a slot adds to the server's.
pub const SLOT_STEP: u16 = 10;
/// Slots there may be (each radio one).
pub const MAX_SLOTS: u32 = 50;
const SLOTS_KEY: &str = "cat.slots";

/// The server's ports (slot 0's): None where switched off.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bases {
    pub rigctld: Option<SocketAddr>,
    pub kenwood: Option<SocketAddr>,
    pub tci: Option<SocketAddr>,
    pub kiss: Option<SocketAddr>,
}

impl Bases {
    /// A port's address in `slot`: None if off, or past the last port.
    pub fn at(base: Option<SocketAddr>, slot: u32) -> Option<SocketAddr> {
        let b = base?;
        let p = b.port() as u32 + slot * SLOT_STEP as u32;
        (p <= u16::MAX as u32).then(|| SocketAddr::new(b.ip(), p as u16))
    }
}

/// One radio's CAT, TCI and packet.
pub struct Link {
    pub mac: String,
    pub slot: u32,
    pub hub: Arc<CatHub>,
    pub tci: Arc<Tci>,
    /// Its packet modems and KISS port.
    pub packet: Arc<Packet>,
    pub rigctld: Option<SocketAddr>,
    pub kenwood: Option<SocketAddr>,
}

pub struct Links {
    bases: Bases,
    db: Arc<station::Db>,
    stopping: watch::Receiver<bool>,
    routes: TxRoutes,
    links: Mutex<HashMap<String, Arc<Link>>>,
    /// Each browser's radio (its MAC), while its session holds one.
    clients: Mutex<HashMap<u64, String>>,
    /// Each session's transmitter settings, for packet's transmissions.
    pub specs: Specs,
    /// Whether ports are opened (off in tests of the routing alone).
    listen: bool,
}

impl Links {
    pub fn new(bases: Bases, db: Arc<station::Db>, stopping: watch::Receiver<bool>) -> Arc<Links> {
        Arc::new(Links {
            bases,
            db,
            stopping,
            routes: TxRoutes::default(),
            links: Mutex::default(),
            clients: Mutex::default(),
            specs: Specs::default(),
            listen: true,
        })
    }

    #[cfg(test)]
    fn quiet(db: Arc<station::Db>) -> Arc<Links> {
        let b = Bases {
            rigctld: Some("127.0.0.1:4532".parse().unwrap()),
            kenwood: Some("127.0.0.1:4531".parse().unwrap()),
            tci: Some("127.0.0.1:40001".parse().unwrap()),
            kiss: Some("127.0.0.1:8100".parse().unwrap()),
        };
        Arc::new(Links {
            bases: b,
            db,
            stopping: watch::channel(false).1,
            routes: TxRoutes::default(),
            links: Mutex::default(),
            clients: Mutex::default(),
            specs: Specs::default(),
            listen: false,
        })
    }

    /// The radios' slots as kept.
    fn slots(&self) -> BTreeMap<String, u32> {
        self.db.setting(SLOTS_KEY).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
    }

    /// `mac`'s slot: kept, or the first free (and kept).
    fn slot(&self, mac: &str) -> u32 {
        let mut s = self.slots();
        if let Some(&n) = s.get(mac) {
            return n;
        }
        let n = (0..MAX_SLOTS).find(|n| !s.values().any(|v| v == n)).unwrap_or(MAX_SLOTS);
        s.insert(mac.to_string(), n);
        self.db.set_setting(SLOTS_KEY, serde_json::to_string(&s).ok().as_deref());
        tracing::info!("CAT/TCI: radio {mac} has slot {n}");
        n
    }

    /// `mac`'s link, made (its ports started) the first time.
    pub fn radio(&self, mac: &str) -> Arc<Link> {
        let mut m = self.links.lock();
        if let Some(l) = m.get(mac) {
            return l.clone();
        }
        let slot = self.slot(mac);
        let hub = CatHub::with_routes(self.routes.clone());
        let (rigctld, kenwood) = (Bases::at(self.bases.rigctld, slot), Bases::at(self.bases.kenwood, slot));
        let tci_addr = Bases::at(self.bases.tci, slot);
        if self.listen {
            for (a, d) in [(rigctld, cat::Dialect::Rigctl), (kenwood, cat::Dialect::Kenwood)] {
                if let Some(a) = a {
                    tokio::spawn(cat::port(a, hub.clone(), d, self.stopping.clone()));
                }
            }
        }
        let tci = if self.listen {
            Tci::start(tci_addr, format!("tci.on:{mac}"), hub.clone(), self.db.clone(), self.stopping.clone())
        } else {
            Tci::idle(tci_addr, self.db.clone())
        };
        let kiss = Bases::at(self.bases.kiss, slot);
        let packet = if self.listen {
            Packet::start(kiss, mac, self.db.clone(), self.stopping.clone())
        } else {
            Packet::idle(kiss, mac, self.db.clone())
        };
        tracing::info!(
            "radio {mac}: CAT on {} (rigctld) and {} (Kenwood), TCI on {}, KISS on {}, while its browser serves them",
            rigctld.map_or("off".into(), |a| a.to_string()),
            kenwood.map_or("off".into(), |a| a.to_string()),
            tci_addr.map_or("off".into(), |a| format!("ws://{a}")),
            kiss.map_or("off".into(), |a| a.to_string())
        );
        let l = Arc::new(Link { mac: mac.to_string(), slot, hub, tci, packet, rigctld, kenwood });
        m.insert(mac.to_string(), l.clone());
        l
    }

    /// A radio's MAC address changed (no browser holds it): its ports, open already, are its own still.
    pub fn mac_moved(&self, from: &str, to: &str) {
        let mut m = self.links.lock();
        let Some(l) = m.remove(from) else { return };
        l.tci.kept_as(format!("tci.on:{to}"));
        l.packet.kiss.mac_moved(to);
        let l = Link {
            mac: to.to_string(),
            slot: l.slot,
            hub: l.hub.clone(),
            tci: l.tci.clone(),
            packet: l.packet.clone(),
            rigctld: l.rigctld,
            kenwood: l.kenwood,
        };
        m.insert(to.to_string(), Arc::new(l));
    }

    /// `mac`'s link if it has one (never made here).
    pub fn existing(&self, mac: &str) -> Option<Arc<Link>> {
        self.links.lock().get(mac).cloned()
    }

    /// A browser's session took a radio (Some: its MAC and engine) or holds none: it leaves the radio it had (which
    /// it served no longer), and joins this one's. The radio's link.
    pub fn bind(&self, client: u64, radio: Option<(&str, Option<Arc<engine::Engine>>)>) -> Option<Arc<Link>> {
        let was = self.clients.lock().remove(&client);
        let now = radio.as_ref().map(|(m, _)| m.to_string());
        if let Some(w) = was.filter(|w| Some(w) != now.as_ref())
            && let Some(l) = self.links.lock().get(&w).cloned()
        {
            l.hub.gone(client);
            l.packet.gone(client);
        }
        let (mac, engine) = radio?;
        let l = self.radio(mac);
        if let Some(e) = engine {
            l.hub.bind(client, Some(e));
        }
        self.clients.lock().insert(client, mac.to_string());
        Some(l)
    }

    /// The browser's link (its session's radio's), if it holds one.
    pub fn of(&self, client: u64) -> Option<Arc<Link>> {
        let mac = self.clients.lock().get(&client).cloned()?;
        self.links.lock().get(&mac).cloned()
    }

    /// A browser's CAT state: to its own radio's hub only (none held: nothing to serve).
    pub fn update(&self, client: u64, user: &str, state: pb::CatState, tx: &mpsc::UnboundedSender<pb::CatCommand>) {
        if let Some(l) = self.of(client) {
            l.hub.update(client, user, state, tx);
        }
    }

    pub fn result(&self, client: u64, id: u32, code: i32, why: String) {
        if let Some(l) = self.of(client) {
            l.hub.result(client, id, code, why);
        }
    }

    /// The browser's session ended.
    pub fn gone(&self, client: u64) {
        if let Some(mac) = self.clients.lock().remove(&client)
            && let Some(l) = self.links.lock().get(&mac).cloned()
        {
            l.hub.gone(client);
            l.packet.gone(client);
        }
    }

    /// Whether `user`'s transmitter lease is to be renewed for CAT: a program holds PTT on a radio whose CAT
    /// `user`'s browser serves.
    pub fn renews_for(&self, user: &str) -> bool {
        self.links.lock().values().any(|l| l.hub.renews_for(user))
    }

    /// A user's transmitter takes its programs' audio (TCI) through `tx`; its session ended.
    pub fn tx_audio_route(&self, user: &str, tx: mpsc::UnboundedSender<Vec<f32>>) {
        self.routes.lock().insert(user.to_string(), tx);
    }
    pub fn tx_audio_unroute(&self, user: &str, tx: &mpsc::UnboundedSender<Vec<f32>>) {
        let mut m = self.routes.lock();
        if m.get(user).is_some_and(|t| t.same_channel(tx)) {
            m.remove(user);
        }
    }

    /// The page's CAT button: its radio's ports, and whether this browser (or another of its session) serves them.
    pub fn status(l: &Link, info: cat::CatInfo, client: u64) -> pb::CatStatus {
        pb::CatStatus {
            rigctld: l.rigctld.map(|a| a.to_string()).unwrap_or_default(),
            kenwood: l.kenwood.map(|a| a.to_string()).unwrap_or_default(),
            slot: l.slot,
            serving: info.serving == Some(client),
            served: info.serving.is_some(),
            programs: info.programs,
            clients: l.hub.peers().iter().map(|p| p.to_string()).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(hz: u64) -> pb::CatState {
        pb::CatState { on: true, rx_hz: hz, can_ptt: true, ..Default::default() }
    }

    #[test]
    fn each_radio_has_its_own_ports_and_only_its_browsers_serve_them() {
        let db = Arc::new(station::Db::memory());
        let links = Links::quiet(db.clone());
        let (tx, _rx) = mpsc::unbounded_channel();
        // Slots: the first radio the server's ports, the next +10, kept.
        let a = links.bind(1, Some(("aa", None))).unwrap();
        let b = links.bind(2, Some(("bb", None))).unwrap();
        assert_eq!((a.slot, a.rigctld.unwrap().port(), a.kenwood.unwrap().port()), (0, 4532, 4531));
        assert_eq!((b.slot, b.rigctld.unwrap().port(), b.kenwood.unwrap().port()), (1, 4542, 4541));
        assert_eq!(Links::quiet(db.clone()).radio("bb").slot, 1, "kept");
        assert_eq!(Links::quiet(db.clone()).radio("cc").slot, 2);
        // Each browser serves its own radio's CAT; neither takes the other's.
        links.update(1, "u1", state(14_074_000), &tx);
        links.update(2, "u2", state(7_074_000), &tx);
        assert_eq!(a.hub.state().unwrap().rx_hz, 14_074_000);
        assert_eq!(b.hub.state().unwrap().rx_hz, 7_074_000);
        assert_eq!(*a.hub.info().borrow(), cat::CatInfo { serving: Some(1), programs: 0 });
        // A browser that moves to the other radio leaves its old one unserved; one holding none serves nothing.
        links.bind(1, Some(("bb", None)));
        assert!(a.hub.state().is_none() && a.hub.info().borrow().serving.is_none());
        assert_eq!(b.hub.state().unwrap().rx_hz, 7_074_000, "still the browser already serving it");
        links.bind(3, None);
        links.update(3, "u3", state(3_573_000), &tx);
        assert!(a.hub.state().is_none());
        // The session ending: its radio's CAT unserved.
        links.gone(2);
        assert!(b.hub.info().borrow().serving.is_none());
        let st = Links::status(&a, *a.hub.info().borrow(), 1);
        assert_eq!((st.rigctld.as_str(), st.serving, st.served), ("127.0.0.1:4532", false, false));
    }

    /// A radio's MAC address changed: the same ports and the same hub, under the new address.
    #[test]
    fn a_changed_mac_keeps_its_ports() {
        let db = Arc::new(station::Db::memory());
        let links = Links::quiet(db.clone());
        links.radio("00:1c:c0:a2:3f:15");
        let a = links.radio("00:1c:c0:a2:13:dd");
        db.move_mac("00:1c:c0:a2:13:dd", "00:1c:c0:a2:3f:16", &[]);
        links.mac_moved("00:1c:c0:a2:13:dd", "00:1c:c0:a2:3f:16");
        let b = links.radio("00:1c:c0:a2:3f:16");
        assert!(Arc::ptr_eq(&a.hub, &b.hub) && a.slot == 1 && b.slot == 1 && b.mac == "00:1c:c0:a2:3f:16");
        assert!(links.existing("00:1c:c0:a2:13:dd").is_none());
        assert_eq!(Links::quiet(db.clone()).radio("00:1c:c0:a2:3f:16").slot, 1, "kept");
        assert_eq!(links.radio("00:1c:c0:a2:13:dd").slot, 2, "another radio as shipped is a new one");
    }

    #[test]
    fn a_radio_changing_hands_disconnects_its_programs() {
        let links = Links::quiet(Arc::new(station::Db::memory()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let a = links.bind(1, Some(("aa", None))).unwrap();
        let mut holder = a.hub.holder();
        links.update(1, "u1", state(14_074_000), &tx);
        // The same session again (a page reloading, its second browser): its programs stay.
        links.gone(1);
        links.bind(2, Some(("aa", None)));
        links.update(2, "u1", state(14_074_000), &tx);
        assert!(!holder.has_changed().unwrap());
        // Another session takes the radio: they go.
        links.gone(2);
        links.bind(3, Some(("aa", None)));
        links.update(3, "u2", state(14_074_000), &tx);
        assert!(holder.has_changed().unwrap());
        holder.mark_unchanged();
        assert!(!a.hub.renews_for("u2") && !links.renews_for("u1"));
    }

    #[test]
    fn ports_step_by_slot_and_stop_at_the_last() {
        let base = Some("127.0.0.1:40001".parse().unwrap());
        assert_eq!(Bases::at(base, 3).unwrap().port(), 40031);
        assert!(Bases::at(Some("127.0.0.1:65530".parse().unwrap()), 1).is_none());
        assert!(Bases::at(None, 0).is_none());
    }
}
