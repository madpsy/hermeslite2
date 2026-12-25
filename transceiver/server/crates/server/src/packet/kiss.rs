//! The KISS port: a radio's packet as a KISS TNC on the network (TCP), for terminal programs, APRS clients and nodes.
//! It's the packet decoder that transmits, on port 0, the only one: every program is sent every frame that one hears, and
//! a program's own go out by its modem.
//!
//! As the paper has it (Chepponis & Karn, 1987): data (0), TXDELAY, persistence, slot time, TXtail and full duplex (1 to
//! 5), and besides them data to be acknowledged (ACKMODE, 12). What a program sets holds in place of the page's while
//! it's connected and programs may transmit. (The original takes the settings and does nothing with them; the paper
//! says a TNC must have them.) SetHardware (6), "exit KISS" (0xFF: there's nothing to exit to), commands there aren't
//! and other ports are ignored, as it says to.
//!
//! Each program has a queue of its own, so one that doesn't read, or whose computer has gone, never holds the others
//! up: when its queue is full it's disconnected.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use packet::kiss::{ACKMODE, DATA, FULL_DUPLEX, TXDELAY};
use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use wire::pb;

use super::{Packet, Program};

/// Programs at once.
pub const MAX_CONNECTIONS: usize = 8;
/// Frames waiting to be taken by a program.
const QUEUE: usize = 256;
/// A write that takes a program longer than this: it has gone.
const WRITE_WITHIN: Duration = Duration::from_secs(20);
/// What a program may send before its first FEND (some switch a TNC to KISS first, "KISS ON" and the like).
const MAX_HEAD: usize = 4_096;

struct Client {
    conn: u64,
    to: mpsc::Sender<Arc<Vec<u8>>>,
    /// Closes it.
    close: Arc<tokio::sync::Notify>,
}

pub struct Kiss {
    addr: Option<SocketAddr>,
    on: watch::Sender<bool>,
    status: watch::Sender<pb::KissStatus>,
    db: Arc<station::Db>,
    /// The radio's MAC address: where its switches are kept.
    mac: Mutex<String>,
    clients: Mutex<Vec<Client>>,
    next: AtomicU64,
    /// The user whose session has the radio, and a count that goes up when another's does: the programs connected for
    /// the last one then go.
    user: Mutex<Option<String>>,
    holder: watch::Sender<u64>,
}

impl Kiss {
    pub fn new(addr: Option<SocketAddr>, mac: &str, db: Arc<station::Db>) -> Kiss {
        let kept = |k: &str| db.setting(&format!("kiss.{k}:{mac}")).is_some_and(|v| v == "1");
        let (on, transmit) = (kept("on"), kept("transmit"));
        let status = pb::KissStatus {
            available: addr.is_some(),
            on,
            transmit,
            address: addr.map(|a| a.to_string()).unwrap_or_default(),
            ..Default::default()
        };
        Kiss {
            addr,
            on: watch::channel(on).0,
            status: watch::channel(status).0,
            db,
            mac: Mutex::new(mac.to_string()),
            clients: Mutex::default(),
            next: AtomicU64::new(1),
            user: Mutex::new(None),
            holder: watch::channel(0).0,
        }
    }

    /// Its radio's MAC address changed: its switches are kept there from now on (moved with the rest of its settings).
    pub fn mac_moved(&self, mac: &str) {
        *self.mac.lock() = mac.to_string();
    }

    /// Its state, now and as it changes.
    pub fn watch(&self) -> watch::Receiver<pb::KissStatus> {
        self.status.subscribe()
    }

    pub fn update(&self, f: impl FnOnce(&mut pb::KissStatus)) {
        self.status.send_if_modified(|s| {
            let old = s.clone();
            f(s);
            *s != old
        });
    }

    /// What `Packet::status` says besides has changed.
    pub fn changed(&self) {
        self.status.send_modify(|_| {});
    }

    /// Whether programs may transmit: both switches.
    pub fn transmit(&self) -> bool {
        let s = self.status.borrow();
        s.on && s.transmit
    }

    /// `user`'s session has the radio now: another's programs are disconnected.
    pub fn held_by(&self, user: &str) {
        let was = self.user.lock().replace(user.to_string());
        if was.is_some_and(|w| w != user) && !self.clients.lock().is_empty() {
            tracing::info!(
                "KISS: {user}'s session has the radio now: the programs connected for the last are disconnected"
            );
            self.holder.send_modify(|n| *n += 1);
        }
    }

    /// Bytes to every program.
    pub fn to_all(&self, b: Vec<u8>) {
        let b = Arc::new(b);
        for c in self.clients.lock().iter() {
            if c.to.try_send(b.clone()).is_err() {
                // (`notify_one` is kept for a task that isn't waiting yet)
                c.close.notify_one();
            }
        }
    }
}

impl Packet {
    /// The page's switches: the port open, programs allowed to transmit (kept both).
    pub fn set_kiss(&self, on: bool, transmit: bool) -> Result<(), &'static str> {
        let k = &self.kiss;
        if k.addr.is_none() {
            return Err("the server was started without KISS (--kiss off)");
        }
        let mac = k.mac.lock().clone();
        for (key, v) in [("on", on), ("transmit", transmit)] {
            k.db.set_setting(&format!("kiss.{key}:{mac}"), Some(if v { "1" } else { "0" }));
        }
        let was = k.status.borrow().clone();
        if (was.on, was.transmit) != (on, transmit) {
            tracing::info!(
                "KISS on {} switched {} from a page{}",
                was.address,
                if on { "on" } else { "off" },
                if transmit { ", programs may transmit" } else { "" }
            );
        }
        k.update(|s| (s.on, s.transmit) = (on, transmit));
        k.on.send_replace(on);
        self.programs(on && transmit);
        Ok(())
    }
}

/// Listen while switched on (and try again every few seconds while the port can't be had).
pub async fn supervise(p: Arc<Packet>, addr: SocketAddr, mut stopping: watch::Receiver<bool>) {
    let mut on = p.kiss.on.subscribe();
    loop {
        if *stopping.borrow() {
            return;
        }
        if !*on.borrow_and_update() {
            p.kiss.update(|s| {
                s.listening = false;
                s.error.clear();
            });
            tokio::select! {
                r = on.changed() => if r.is_err() { return },
                _ = stopping.changed() => return,
            }
            continue;
        }
        match TcpListener::bind(addr).await {
            Ok(l) => {
                if !addr.ip().is_loopback() {
                    tracing::warn!(
                        "KISS on {addr}: it has no sign-in, so anyone who reaches it hears the packet, and can transmit if programs may"
                    );
                }
                tracing::info!("KISS on {addr}");
                p.kiss.update(|s| {
                    s.listening = true;
                    s.error.clear();
                });
                let (close, closed) = watch::channel(false);
                loop {
                    tokio::select! {
                        a = l.accept() => match a {
                            Ok((sock, peer)) => take(&p, sock, peer, closed.clone()),
                            // (too many files open, say: not over and over at once)
                            Err(e) => {
                                tracing::debug!("KISS on {addr}: {e}");
                                tokio::time::sleep(Duration::from_millis(100)).await;
                            }
                        },
                        r = on.changed() => if r.is_err() || !*on.borrow_and_update() { break },
                        _ = stopping.changed() => break,
                    }
                }
                let _ = close.send(true);
                p.kiss.update(|s| s.listening = false);
                tracing::info!("KISS on {addr}: closed");
            }
            Err(e) => {
                tracing::warn!("KISS: can't listen on {addr} ({e}); is another TNC running?");
                p.kiss.update(|s| {
                    s.listening = false;
                    s.error = format!("can't listen on {addr}: {e}");
                });
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                    r = on.changed() => if r.is_err() { return },
                    _ = stopping.changed() => return,
                }
            }
        }
    }
}

/// A program connected: its own task, if there's room.
fn take(p: &Arc<Packet>, sock: TcpStream, peer: SocketAddr, closed: watch::Receiver<bool>) {
    let conn = p.kiss.next.fetch_add(1, Ordering::Relaxed);
    let (to, rx) = mpsc::channel(QUEUE);
    let close = Arc::new(tokio::sync::Notify::new());
    {
        let mut c = p.kiss.clients.lock();
        if c.len() >= MAX_CONNECTIONS {
            tracing::warn!("KISS: {peer} refused: {MAX_CONNECTIONS} programs already connected");
            return;
        }
        c.push(Client { conn, to: to.clone(), close: close.clone() });
    }
    // (from here, so a radio that changes hands before its task runs ends it too)
    let holder = p.kiss.holder.subscribe();
    let p = p.clone();
    p.kiss.update(|s| {
        s.programs += 1;
        s.clients.push(peer.to_string());
    });
    tokio::spawn(async move {
        tracing::info!("KISS: {peer} connected");
        let why = connection(sock, &p, &Program { conn, addr: peer, reply: to }, rx, &close, closed, holder).await;
        p.kiss.clients.lock().retain(|c| c.conn != conn);
        p.forget(conn);
        p.kiss.update(|s| {
            s.programs = s.programs.saturating_sub(1);
            let peer = peer.to_string();
            if let Some(k) = s.clients.iter().position(|c| *c == peer) {
                s.clients.remove(k);
            }
        });
        tracing::info!("KISS: {peer} disconnected ({why})");
    });
}

/// One program, until it goes: why it did.
async fn connection(
    sock: TcpStream,
    p: &Packet,
    me: &Program,
    mut rx: mpsc::Receiver<Arc<Vec<u8>>>,
    close: &tokio::sync::Notify,
    mut closed: watch::Receiver<bool>,
    mut holder: watch::Receiver<u64>,
) -> &'static str {
    let _ = sock.set_nodelay(true);
    // (one whose computer went without a word: found out, and what it had set goes with it)
    let alive = socket2::TcpKeepalive::new().with_time(Duration::from_secs(60)).with_interval(Duration::from_secs(10));
    let _ = socket2::SockRef::from(&sock).set_tcp_keepalive(&alive);
    let (mut r, mut w) = sock.into_split();
    // (reading goes on while a write waits: a program that sends without reading isn't held up by its own echo)
    let writing = async {
        while let Some(b) = rx.recv().await {
            match tokio::time::timeout(WRITE_WITHIN, w.write_all(&b)).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => return "gone",
                Err(_) => return "it doesn't read",
            }
        }
        "closed"
    };
    let reading = async {
        let mut d = packet::kiss::Decoder::default();
        let mut head = Some(Vec::new());
        let mut buf = [0u8; 4_096];
        loop {
            let n = match r.read(&mut buf).await {
                Ok(0) | Err(_) => return "gone",
                Ok(n) => n,
            };
            let mut from = 0;
            // A web page can't open a raw connection, but it can send an HTTP request here, and what's in its body
            // would be frames to transmit: a connection that starts as HTTP is dropped.
            if let Some(h) = &mut head {
                let k = buf[..n].iter().position(|&b| b == packet::kiss::FEND);
                h.extend_from_slice(&buf[..k.unwrap_or(n)]);
                if crate::cat::looks_like_http(&String::from_utf8_lossy(h)) {
                    return "an HTTP request (a web page?) refused";
                }
                if h.len() > MAX_HEAD {
                    return "not KISS";
                }
                if let Some(k) = k {
                    // (what came before it is no frame: the paper has a FEND in front of each. The original takes
                    // it for one, and text that puts a TNC in KISS could go out)
                    (head, from) = (None, k);
                }
            }
            if head.is_none() {
                for f in d.push(&buf[from..n]) {
                    frame(p, me, f);
                }
            }
        }
    };
    tokio::select! {
        why = writing => why,
        why = reading => why,
        _ = close.notified() => "it doesn't read what it's sent",
        _ = closed.wait_for(|c| *c) => "the port was closed",
        _ = holder.changed() => "the radio changed hands",
    }
}

/// A KISS frame from a program.
fn frame(p: &Packet, me: &Program, f: packet::kiss::Frame) {
    if f.port != 0 {
        return;
    }
    match f.command {
        DATA => p.program(me, f.data, None, Instant::now()),
        // (one too short to hold its two bytes and a frame is nothing to send, nor to acknowledge)
        ACKMODE if f.data.len() > 2 => {
            p.program(me, f.data[2..].to_vec(), Some([f.data[0], f.data[1]]), Instant::now())
        }
        TXDELAY..=FULL_DUPLEX if !f.data.is_empty() => p.ask(me, f.command, f.data[0]),
        _ => {}
    }
}
