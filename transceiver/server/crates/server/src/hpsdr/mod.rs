//! The HPSDR server: a program that speaks openHPSDR Protocol 1 uses a radio here as if it were an HL2 of its own:
//! slices (each a receiver, at the rate it asks) and the transmitter (its I/Q, as it sends it).
//!
//! One radio at a time, on the server's port (`--hpsdr`, 1024 as programs expect): a session holding a radio
//! switches it on for that radio, and while it serves one, another radio can't have it. It uses the radio while a
//! page holds it (any page of the session: nothing to switch on in one, CAT or other): the slices come from it, and
//! the program may transmit only while a page is open on a radio that transmits (a human with the stop button).
//! The program's transmissions go through the engine's own rules (see `engine::TxCmd::ExtKey`): the operator stops
//! them, nothing automatic takes the transmitter from them, and they never take it from anyone.

pub mod p1;
pub mod session;

use crate::iqrx::{IqRx, Owner};
use crate::links::Links;
use num_complex::Complex32;
use session::{Out, Session};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::watch;
use wire::pb;

const SETTING: &str = "hpsdr.radio";
/// How often the slices' samples are gathered and sent (and the watchdogs run).
const TICK: Duration = Duration::from_millis(5);

/// The radio served: its MAC and name.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Served {
    pub mac: String,
    pub name: String,
}

/// What's happening, for the pages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    pub listening: bool,
    pub error: String,
    pub program: Option<SocketAddr>,
    pub slices: u32,
    pub rate: u32,
    pub transmitting: bool,
    pub can_transmit: bool,
}

pub struct Hpsdr {
    addr: Option<SocketAddr>,
    db: Arc<station::Db>,
    radio: watch::Sender<Option<Served>>,
    live: watch::Sender<Live>,
}

impl Hpsdr {
    /// Started (the radio it served last served again), unless there's no port (`addr` None).
    pub fn start(
        addr: Option<SocketAddr>,
        links: Arc<Links>,
        station: Arc<station::Station>,
        stopping: watch::Receiver<bool>,
    ) -> Arc<Hpsdr> {
        let db = station.db().clone();
        let kept = addr.and(db.setting(SETTING)).and_then(|j| serde_json::from_str::<Served>(&j).ok());
        let h = Arc::new(Hpsdr { addr, db, radio: watch::channel(kept).0, live: watch::channel(Live::default()).0 });
        if let Some(a) = addr {
            tokio::spawn(run(h.clone(), a, links, station, stopping));
        }
        h
    }

    /// The radio served, and what's happening: to watch.
    pub fn watch(&self) -> (watch::Receiver<Option<Served>>, watch::Receiver<Live>) {
        (self.radio.subscribe(), self.live.subscribe())
    }

    /// Serve `radio` (on), or stop serving it (off). Refused while another radio is served.
    pub fn set(&self, radio: &Served, on: bool) -> Result<(), String> {
        if self.addr.is_none() {
            return Err("the server has no HPSDR port (started with --hpsdr off)".into());
        }
        let now = self.radio.borrow().clone();
        let next = match (on, &now) {
            (true, Some(s)) if s.mac != radio.mac => {
                return Err(format!("HPSDR is serving {}: turn it off there first", s.name));
            }
            (true, _) => Some(radio.clone()),
            (false, Some(s)) if s.mac == radio.mac => None,
            (false, _) => return Ok(()),
        };
        self.db.set_setting(SETTING, next.as_ref().and_then(|s| serde_json::to_string(s).ok()).as_deref());
        tracing::info!("HPSDR: {}", next.as_ref().map_or("off".into(), |s| format!("serving {} ({})", s.name, s.mac)));
        self.radio.send_replace(next);
        Ok(())
    }

    /// A radio's MAC address changed: served still, if it was.
    pub fn mac_moved(&self, from: &str, to: &str) {
        self.radio.send_if_modified(|s| match s {
            Some(s) if s.mac == from => {
                s.mac = to.to_string();
                true
            }
            _ => false,
        });
    }

    /// The status as it concerns a session's radio (its MAC; None: it holds none).
    pub fn status(&self, mac: Option<&str>) -> pb::HpsdrStatus {
        let Some(addr) = self.addr else { return pb::HpsdrStatus::default() };
        let served = self.radio.borrow().clone();
        let mine = served.as_ref().is_some_and(|s| Some(s.mac.as_str()) == mac);
        let l = self.live.borrow().clone();
        let mut st = pb::HpsdrStatus { available: true, on: mine, address: addr.to_string(), ..Default::default() };
        match served {
            Some(_) if mine => {
                st.listening = l.listening;
                st.error = l.error;
                st.program = l.program.map(|p| p.to_string()).unwrap_or_default();
                st.slices = l.slices;
                st.rate = l.rate;
                st.transmitting = l.transmitting;
                st.can_transmit = l.can_transmit;
            }
            Some(s) => st.other = s.name,
            None => {}
        }
        st
    }
}

/// A MAC string's bytes, made locally administered: the program sees this server, not the radio itself (which
/// answers discovery on the same network with its own).
fn our_mac(mac: &str) -> [u8; 6] {
    let mut m = [0u8; 6];
    for (b, p) in m.iter_mut().zip(mac.split(':')) {
        *b = u8::from_str_radix(p, 16).unwrap_or(0);
    }
    m[0] |= 0x02;
    m
}

/// Whether the radio of this engine may transmit (not receive only, by the radio or its settings).
fn may_transmit(station: &station::Station, e: &engine::Engine) -> bool {
    let mac = station::mac_string(&e.radio.mac);
    e.radio.can_transmit()
        && station.radios().into_iter().find(|r| station::mac_string(&r.mac) == mac).is_some_and(|r| !r.receive_only)
}

async fn run(
    h: Arc<Hpsdr>,
    addr: SocketAddr,
    links: Arc<Links>,
    station: Arc<station::Station>,
    mut stopping: watch::Receiver<bool>,
) {
    let mut radio = h.radio.subscribe();
    loop {
        let served = radio.borrow_and_update().clone();
        let Some(served) = served else {
            h.live.send_replace(Live::default());
            tokio::select! {
                _ = radio.changed() => continue,
                _ = stopping.changed() => return,
            }
        };
        let sock = match UdpSocket::bind(addr).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("HPSDR: can't listen on {addr}: {e}");
                h.live.send_replace(Live { error: format!("can't listen on {addr}: {e}"), ..Default::default() });
                tokio::select! {
                    _ = radio.changed() => continue,
                    _ = tokio::time::sleep(Duration::from_secs(5)) => continue,
                    _ = stopping.changed() => return,
                }
            }
        };
        let _ = sock.set_broadcast(true);
        tracing::info!("HPSDR: listening on {addr} for {} ({})", served.name, served.mac);
        h.live.send_replace(Live { listening: true, ..Default::default() });
        let link = links.radio(&served.mac);
        let mut s = Serve {
            session: Session::new(our_mac(&served.mac), Instant::now()),
            engine: None,
            slices: vec![],
            rate: 0,
            tx_ok: false,
            buf: vec![],
        };
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut b = vec![0u8; 2048];
        loop {
            tokio::select! {
                _ = radio.changed() => {
                    if radio.borrow().as_ref() != Some(&served) {
                        let o = s.session.close("HPSDR switched off or moved to another radio");
                        s.apply(o, &sock).await;
                        break;
                    }
                }
                _ = stopping.changed() => {
                    let o = s.session.close("the server is stopping");
                    s.apply(o, &sock).await;
                    return;
                }
                r = sock.recv_from(&mut b) => {
                    if let Ok((n, from)) = r {
                        let o = s.session.datagram(from, &b[..n], Instant::now());
                        s.apply(o, &sock).await;
                    }
                }
                _ = tick.tick() => {
                    s.tick(&link, &station, &sock).await;
                    let l = Live {
                        listening: true,
                        error: String::new(),
                        program: s.session.peer(),
                        slices: s.session.served() as u32,
                        rate: s.session.control().rate,
                        transmitting: s.engine.as_ref().is_some_and(|e| !e.tx.status.lock().ext.is_empty()),
                        can_transmit: s.tx_ok,
                    };
                    h.live.send_if_modified(|v| if *v != l { *v = l; true } else { false });
                }
            }
        }
    }
}

/// The session and what it drives: the radio's engine (while a page holds it), a receiver a slice.
struct Serve {
    session: Session,
    engine: Option<Arc<engine::Engine>>,
    slices: Vec<Option<IqRx>>,
    rate: u32,
    tx_ok: bool,
    buf: Vec<Complex32>,
}

impl Serve {
    async fn apply(&mut self, out: Vec<Out>, sock: &UdpSocket) {
        for o in out {
            match o {
                Out::Send(to, d) => {
                    let _ = sock.send_to(&d, to).await;
                }
                Out::Slices { rate, freqs } => {
                    self.rate = rate;
                    self.slices.truncate(freqs.len());
                    self.slices.resize_with(freqs.len(), || None);
                    for (k, f) in freqs.iter().enumerate() {
                        match (f, self.slices[k].as_mut(), self.engine.as_ref()) {
                            (None, ..) | (_, _, None) => self.slices[k] = None,
                            (Some(f), Some(r), Some(_)) => r.retune(*f, rate),
                            (Some(f), None, Some(e)) => {
                                self.slices[k] = Some(IqRx::new(e.clone(), Owner::Hpsdr, *f, rate))
                            }
                        }
                    }
                    if !freqs.is_empty() {
                        tracing::info!("HPSDR: {} slice(s) at {} kHz", freqs.len(), rate / 1000);
                    }
                }
                Out::Tx(c) => {
                    if let Some(e) = &self.engine {
                        let _ = e.tx.cmd.send(c);
                    }
                }
                Out::Peer(p) => tracing::debug!("HPSDR: the program is now {p:?}"),
            }
        }
    }

    async fn tick(&mut self, link: &crate::links::Link, station: &station::Station, sock: &UdpSocket) {
        // The radio, while a page holds it: a new one (or none) takes the slices with it.
        let e = link.hub.radio_engine();
        let same = match (&e, &self.engine) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            if let Some(old) = &self.engine
                && self.session.keyed()
            {
                let _ = old.tx.cmd.send(engine::TxCmd::ExtKey(None));
            }
            self.slices.clear();
            self.engine = e;
            let o = self.session.set_tx_ok(false);
            self.apply(o, sock).await;
            self.tx_ok = false;
            // (asked again of the new one)
            let freqs: Vec<Option<f64>> = self.session.control().rx_hz[..self.session.served()]
                .iter()
                .map(|&f| (f > 0).then_some(f as f64))
                .collect();
            if self.session.peer().is_some() {
                let rate = self.session.control().rate;
                self.apply(vec![Out::Slices { rate, freqs }], sock).await;
            }
        }
        let ok = self.engine.as_ref().is_some_and(|e| may_transmit(station, e));
        if ok != self.tx_ok {
            self.tx_ok = ok;
            let o = self.session.set_tx_ok(ok);
            self.apply(o, sock).await;
        }
        let o = self.session.tick(Instant::now());
        self.apply(o, sock).await;
        // The slices' samples (at the stream's rate: a block at the old one, after a change, is passed over).
        for (k, r) in self.slices.iter().enumerate() {
            let Some(r) = r else { continue };
            let frames: Vec<engine::AudioFrame> = r.sink.frames.lock().drain(..).collect();
            for f in frames.into_iter().filter(|f| f.rate == self.rate && f.channels == 2) {
                self.buf.clear();
                self.buf.extend(f.samples.chunks_exact(2).map(|p| Complex32::new(p[0], p[1])));
                self.session.rx(k, &self.buf);
            }
        }
        if let Some(e) = &self.engine {
            let t = e.tx.status.lock();
            self.session.status.ptt = false;
            self.session.status.underrun = t.starved > 0;
        }
        let o = self.session.datagrams();
        self.apply(o, sock).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_discovery_reply_is_no_radio_to_take() {
        let r = hl2::proto::Reply::parse(&p1::discovery_reply(our_mac("00:1c:c0:a2:3f:15"), false)).unwrap();
        assert!(r.is_server() && r.radio_id == 6);
    }
}
