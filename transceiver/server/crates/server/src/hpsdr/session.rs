//! A Protocol 1 program on one radio: who has the stream, the slices it wants, its transmissions, and the receive
//! datagrams back to it. No sockets or engine here: datagrams and the clock in, what to do out (`Out`), so every
//! rule is tested on its own.
//!
//! The rules:
//! - One program at a time: the first to start the stream has it until it stops it or goes quiet (`PEER_TIMEOUT`);
//!   another is told the radio is busy.
//! - It keys by raising MOX, only if transmitting is allowed here (`set_tx_ok`); its carrier and drive follow its
//!   registers while keyed. Its MOX falling, its datagrams stopping (`EP2_GAP`), the stream stopping or transmit
//!   becoming not allowed: let go. A key the transmitter refused or the operator stopped stays off until the program
//!   lets go of MOX and raises it again (the engine never keys on anything but `ExtKey`).
//! - Each slice is a receiver at its frequency and the stream's rate; the datagrams carry them in lockstep, paced
//!   by their samples (the radio's clock). A slice whose receiver falls behind (none to be had, or retuned) is
//!   padded with silence, so the others never wait on it.

use super::p1::{self, Control, Ep6, Packet};
use engine::ExtSpec;
use num_complex::Complex32;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// A program that sends nothing for this long has gone: the stream is stopped and the radio free.
pub const PEER_TIMEOUT: Duration = Duration::from_secs(3);
/// Keyed, the program's datagrams stopping for this long lets go (its transmit samples come ~380 a second).
pub const EP2_GAP: Duration = Duration::from_millis(250);
/// Slices served with receivers (the frequency registers reach seven; more asked are sent as silence).
pub const MAX_SLICES: usize = p1::MAX_RX;
/// A slice this far (s) behind the furthest ahead is padded with silence.
const LAG_S: f64 = 0.1;

/// What to do.
pub enum Out {
    /// Send this to that address.
    Send(SocketAddr, Vec<u8>),
    /// The receivers wanted now, a slice each (None: no frequency yet), all at `rate`; empty: none.
    Slices {
        rate: u32,
        freqs: Vec<Option<f64>>,
    },
    Tx(engine::TxCmd),
    /// The program streaming now (None: no one).
    Peer(Option<SocketAddr>),
}

pub struct Session {
    mac: [u8; 6],
    peer: Option<SocketAddr>,
    ctl: Control,
    last_seen: Instant,
    last_ep2: Instant,
    /// The MOX we last acted on (a rising edge keys), and what the engine was given for the over in hand.
    mox: bool,
    keyed: Option<(f64, u8)>,
    tx_ok: bool,
    /// The slices as last asked of the engine.
    asked: (u32, Vec<Option<f64>>),
    ep6: Ep6,
    queues: Vec<VecDeque<Complex32>>,
    pub status: p1::Status,
}

impl Session {
    pub fn new(mac: [u8; 6], now: Instant) -> Session {
        Session {
            mac,
            peer: None,
            ctl: Control::default(),
            last_seen: now,
            last_ep2: now,
            mox: false,
            keyed: None,
            tx_ok: false,
            asked: (0, vec![]),
            ep6: Ep6::default(),
            queues: vec![],
            status: Default::default(),
        }
    }

    pub fn peer(&self) -> Option<SocketAddr> {
        self.peer
    }

    /// Whether a program's transmission is in hand (as far as the session knows: the engine may have stopped it).
    pub fn keyed(&self) -> bool {
        self.keyed.is_some()
    }

    /// The program's settings (the slices it asks for, the rate).
    pub fn control(&self) -> &Control {
        &self.ctl
    }

    /// The slices served (with receivers asked for).
    pub fn served(&self) -> usize {
        self.asked.1.len()
    }

    /// A datagram from `from`.
    pub fn datagram(&mut self, from: SocketAddr, b: &[u8], now: Instant) -> Vec<Out> {
        let mut out = vec![];
        match p1::parse(b) {
            Packet::Discover => {
                let busy = self.peer.is_some_and(|p| p != from);
                out.push(Out::Send(from, p1::discovery_reply(self.mac, busy).to_vec()));
            }
            Packet::StartStop { run: true } => {
                if self.peer.is_some_and(|p| p != from) {
                    tracing::info!("HPSDR: {from} asked to start; {} has the radio", self.peer.unwrap());
                    return out;
                }
                self.last_seen = now;
                if self.peer != Some(from) {
                    tracing::info!("HPSDR: {from} streaming");
                    self.peer = Some(from);
                    self.ep6 = Ep6::default();
                    self.queues.clear();
                    out.push(Out::Peer(self.peer));
                }
                self.slices(&mut out);
            }
            Packet::StartStop { run: false } => {
                if self.peer == Some(from) {
                    self.stop("the program stopped the stream", &mut out);
                }
            }
            Packet::Data { frames, .. } => {
                // (before a start, from the program that will start: its settings, never its transmissions)
                if self.peer.is_some_and(|p| p != from) {
                    return out;
                }
                for f in &frames {
                    self.ctl.apply(f);
                }
                if self.peer.is_none() {
                    return out;
                }
                self.last_seen = now;
                self.last_ep2 = now;
                self.slices(&mut out);
                self.transmit(&frames, &mut out);
            }
            Packet::Other => {}
        }
        out
    }

    /// Time passing: a program gone quiet.
    pub fn tick(&mut self, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        if self.keyed.is_some() && now.duration_since(self.last_ep2) > EP2_GAP {
            tracing::info!("HPSDR: the program's transmit samples stopped: let go");
            self.unkey(&mut out);
            // (still MOX as far as we know: it must raise it again)
        }
        if self.peer.is_some() && now.duration_since(self.last_seen) > PEER_TIMEOUT {
            self.stop("the program went quiet", &mut out);
        }
        out
    }

    /// Whether transmitting is allowed (a session serving this radio, transmit on, the radio able to): not, and an
    /// over in hand is let go.
    pub fn set_tx_ok(&mut self, ok: bool) -> Vec<Out> {
        let mut out = vec![];
        self.tx_ok = ok;
        if !ok && self.keyed.is_some() {
            tracing::info!("HPSDR: transmit no longer allowed: let go");
            self.unkey(&mut out);
        }
        out
    }

    /// The stream ended from our side (the radio given up, HPSDR turned off): let go, slices gone.
    pub fn close(&mut self, why: &str) -> Vec<Out> {
        let mut out = vec![];
        if self.peer.is_some() {
            self.stop(why, &mut out);
        }
        out
    }

    fn stop(&mut self, why: &str, out: &mut Vec<Out>) {
        tracing::info!("HPSDR: {} stopped: {why}", self.peer.map_or("-".into(), |p| p.to_string()));
        self.unkey(out);
        self.mox = false;
        self.peer = None;
        self.queues.clear();
        self.asked = (0, vec![]);
        out.push(Out::Slices { rate: self.ctl.rate, freqs: vec![] });
        out.push(Out::Peer(None));
    }

    fn unkey(&mut self, out: &mut Vec<Out>) {
        if self.keyed.take().is_some() {
            out.push(Out::Tx(engine::TxCmd::ExtKey(None)));
        }
    }

    /// The receivers for the slices, when they differ from what was asked.
    fn slices(&mut self, out: &mut Vec<Out>) {
        let n = self.ctl.nrx.min(MAX_SLICES);
        let freqs: Vec<Option<f64>> = self.ctl.rx_hz[..n].iter().map(|&f| (f > 0).then_some(f as f64)).collect();
        if (self.ctl.rate, &freqs) != (self.asked.0, &self.asked.1) {
            // (a new rate or count: what's queued is the old stream's)
            if self.ctl.rate != self.asked.0 || freqs.len() != self.asked.1.len() {
                self.queues.clear();
            }
            self.asked = (self.ctl.rate, freqs.clone());
            out.push(Out::Slices { rate: self.ctl.rate, freqs });
        }
    }

    fn transmit(&mut self, frames: &[p1::Frame; 2], out: &mut Vec<Out>) {
        // (in the transmit log: the program by its address)
        let label = self.peer.map_or(String::new(), |p| format!("HPSDR program at {}", p.ip()));
        let spec = || ExtSpec {
            freq_hz: self.ctl.tx_hz as f64,
            drive4: self.ctl.drive4(),
            mode: "HPSDR".into(),
            label: label.clone(),
        };
        let rising = self.ctl.mox && !self.mox;
        self.mox = self.ctl.mox;
        if !self.ctl.mox {
            self.unkey(out);
            return;
        }
        let now = (self.ctl.tx_hz as f64, self.ctl.drive4());
        if rising && self.tx_ok && self.ctl.tx_hz > 0 {
            out.push(Out::Tx(engine::TxCmd::ExtKey(Some(spec()))));
            self.keyed = Some(now);
        } else if self.keyed.is_some_and(|k| k != now) {
            out.push(Out::Tx(engine::TxCmd::ExtSet(spec())));
            self.keyed = Some(now);
        }
        if self.keyed.is_some() {
            out.push(Out::Tx(engine::TxCmd::ExtIq(frames.iter().flat_map(|f| f.tx_iq()).collect())));
        }
    }

    /// A slice's receive samples (at the stream's rate).
    pub fn rx(&mut self, slice: usize, samples: &[Complex32]) {
        if self.peer.is_none() || slice >= self.asked.1.len() {
            return;
        }
        if self.queues.len() < self.asked.1.len() {
            self.queues.resize_with(self.asked.1.len(), VecDeque::new);
        }
        self.queues[slice].extend(samples);
    }

    /// The datagrams the samples in hand make: every slice the program asked for (beyond those served: silence),
    /// sent to it.
    pub fn datagrams(&mut self) -> Vec<Out> {
        let Some(peer) = self.peer else { return vec![] };
        if self.queues.is_empty() {
            return vec![];
        }
        let nrx = self.ctl.nrx.max(1);
        let per = p1::per_dgram(nrx);
        let most = self.queues.iter().map(|q| q.len()).max().unwrap_or(0);
        let lag = (LAG_S * self.ctl.rate as f64) as usize;
        for q in &mut self.queues {
            if q.len() + lag < most {
                q.resize(most, Complex32::default());
            }
        }
        let silence = vec![Complex32::default(); per];
        let mut out = vec![];
        let mut bufs: Vec<Vec<Complex32>> = vec![Vec::with_capacity(per); self.queues.len()];
        while self.queues.iter().all(|q| q.len() >= per) {
            for (b, q) in bufs.iter_mut().zip(&mut self.queues) {
                b.clear();
                b.extend(q.drain(..per));
            }
            let views: Vec<&[Complex32]> = (0..nrx).map(|k| bufs.get(k).map_or(&silence[..], |b| &b[..])).collect();
            out.push(Out::Send(peer, self.ep6.dgram(&views, &self.status).to_vec()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::p1::host::*;
    use super::*;
    use engine::TxCmd;

    const MAC: [u8; 6] = [0, 0x1C, 0xC0, 1, 2, 3];

    fn addr(port: u16) -> SocketAddr {
        SocketAddr::from(([192, 168, 9, 10], port))
    }

    fn start(run: bool) -> Vec<u8> {
        let mut s = vec![0u8; 64];
        s[..4].copy_from_slice(&[0xEF, 0xFE, 0x04, u8::from(run)]);
        s
    }

    /// The commands for the transmitter, by kind: "key <MHz> <drive>", "set ...", "unkey", "iq <n>".
    fn tx(out: &[Out]) -> Vec<String> {
        out.iter()
            .filter_map(|o| match o {
                Out::Tx(TxCmd::ExtKey(Some(e))) => Some(format!("key {} {}", e.freq_hz / 1e6, e.drive4)),
                Out::Tx(TxCmd::ExtKey(None)) => Some("unkey".into()),
                Out::Tx(TxCmd::ExtSet(e)) => Some(format!("set {} {}", e.freq_hz / 1e6, e.drive4)),
                Out::Tx(TxCmd::ExtIq(v)) => Some(format!("iq {}", v.len())),
                Out::Tx(_) => Some("other".into()),
                _ => None,
            })
            .collect()
    }

    fn has_peer(out: &[Out], p: Option<SocketAddr>) -> bool {
        out.iter().any(|o| matches!(o, Out::Peer(x) if *x == p))
    }

    fn slices(out: &[Out]) -> Option<(u32, Vec<Option<f64>>)> {
        out.iter().rev().find_map(|o| match o {
            Out::Slices { rate, freqs } => Some((*rate, freqs.clone())),
            _ => None,
        })
    }

    /// A program's datagram with MOX as given: config, then the TX frequency and the drive by turns.
    fn data(seq: u32, mox: bool, tx_hz: u32, drive: u8) -> Vec<u8> {
        let second = if seq % 2 == 0 { reg(mox, 0x02, tx_hz) } else { (0x12 | u8::from(mox), [drive, 0, 0, 0]) };
        ep2(seq, [config(mox, 48_000, 2), second], &[Complex32::new(0.25, 0.0); 126])
    }

    #[test]
    fn discovery_and_one_program_at_a_time() {
        let t = Instant::now();
        let mut s = Session::new(MAC, t);
        let mut q = vec![0u8; 63];
        q[..3].copy_from_slice(&[0xEF, 0xFE, 0x02]);
        let free = s.datagram(addr(5000), &q, t);
        assert!(matches!(&free[..], [Out::Send(a, r)] if *a == addr(5000) && r[2] == 2 && r[3..9] == MAC[..]));

        let out = s.datagram(addr(5000), &start(true), t);
        assert!(has_peer(&out, Some(addr(5000))));
        assert_eq!(s.peer(), Some(addr(5000)));
        // Another program: told busy; its start and its datagrams ignored.
        let busy = s.datagram(addr(6000), &q, t);
        assert!(matches!(&busy[..], [Out::Send(_, r)] if r[2] == 3));
        assert!(s.datagram(addr(6000), &start(true), t).is_empty());
        s.set_tx_ok(true);
        assert!(tx(&s.datagram(addr(6000), &data(0, true, 7_074_000, 0xF0), t)).is_empty(), "another program keyed");
        assert_eq!(s.peer(), Some(addr(5000)));
        // (its own discovery: still free to it)
        assert!(matches!(&s.datagram(addr(5000), &q, t)[..], [Out::Send(_, r)] if r[2] == 2));

        // Stopped by its program: free for the other.
        let out = s.datagram(addr(5000), &start(false), t);
        assert!(has_peer(&out, None));
        assert_eq!(slices(&out), Some((48_000, vec![])));
        assert!(has_peer(&s.datagram(addr(6000), &start(true), t), Some(addr(6000))));

        // Gone quiet: stopped, free again.
        assert!(s.tick(t + PEER_TIMEOUT / 2).is_empty());
        let out = s.tick(t + PEER_TIMEOUT + Duration::from_millis(1));
        assert!(has_peer(&out, None));
        assert_eq!(s.peer(), None);
    }

    #[test]
    fn slices_follow_the_registers() {
        let t = Instant::now();
        let mut s = Session::new(MAC, t);
        let a = addr(5000);
        // (settings before the start are kept: programs send some first)
        s.datagram(a, &ep2(0, [config(false, 192_000, 3), reg(false, 0x04, 7_074_000)], &[]), t);
        let out = s.datagram(a, &start(true), t);
        assert_eq!(slices(&out), Some((192_000, vec![Some(7.074e6), None, None])));
        let out = s.datagram(a, &ep2(1, [reg(false, 0x06, 14_074_000), reg(false, 0x08, 21_074_000)], &[]), t);
        assert_eq!(slices(&out), Some((192_000, vec![Some(7.074e6), Some(14.074e6), Some(21.074e6)])));
        // (unchanged: not asked again)
        assert_eq!(
            slices(&s.datagram(a, &ep2(2, [reg(false, 0x06, 14_074_000), config(false, 192_000, 3)], &[]), t)),
            None
        );
        // Twelve asked: seven served.
        let out = s.datagram(a, &ep2(3, [config(false, 48_000, 12), reg(false, 0x10, 28_074_000)], &[]), t);
        let (rate, f) = slices(&out).unwrap();
        assert_eq!((rate, f.len(), f[6]), (48_000, 7, Some(28.074e6)));
    }

    #[test]
    fn transmitting() {
        let t = Instant::now();
        let mut s = Session::new(MAC, t);
        let a = addr(5000);
        s.datagram(a, &start(true), t);
        s.datagram(a, &data(1, false, 0, 0xA0), t);

        // Not allowed: MOX does nothing.
        assert!(tx(&s.datagram(a, &data(2, true, 14_074_000, 0xA0), t)).is_empty());
        assert!(!s.keyed());
        // Allowed now, MOX held: still nothing (it keys on its rising edge only).
        s.set_tx_ok(true);
        assert!(tx(&s.datagram(a, &data(3, true, 14_074_000, 0xA0), t)).is_empty());
        s.datagram(a, &data(4, false, 14_074_000, 0xA0), t);

        // MOX: keyed at its carrier and drive, its samples after.
        assert_eq!(tx(&s.datagram(a, &data(6, true, 14_074_000, 0xA0), t)), ["key 14.074 10", "iq 126"]);
        assert_eq!(tx(&s.datagram(a, &data(7, true, 14_074_000, 0xA0), t)), ["iq 126"]);
        // Its VFO and drive move: set, not keyed again.
        assert_eq!(tx(&s.datagram(a, &data(8, true, 14_075_000, 0xA0), t)), ["set 14.075 10", "iq 126"]);
        assert_eq!(tx(&s.datagram(a, &data(9, true, 14_075_000, 0x30), t)), ["set 14.075 3", "iq 126"]);
        // MOX off: let go.
        assert_eq!(tx(&s.datagram(a, &data(11, false, 14_075_000, 0x30), t)), ["unkey"]);
        assert_eq!(tx(&s.datagram(a, &data(12, false, 14_075_000, 0x30), t)), Vec::<String>::new());

        // Its datagrams stop while keyed: let go after EP2_GAP; coming back with MOX still up doesn't key again.
        s.datagram(a, &data(14, true, 14_075_000, 0x30), t);
        assert!(s.keyed());
        assert!(tx(&s.tick(t + EP2_GAP / 2)).is_empty());
        assert_eq!(tx(&s.tick(t + EP2_GAP + Duration::from_millis(1))), ["unkey"]);
        let t2 = t + Duration::from_secs(1);
        assert!(tx(&s.datagram(a, &data(16, true, 14_075_000, 0x30), t2)).is_empty());
        s.datagram(a, &data(17, false, 14_075_000, 0x30), t2);
        assert_eq!(tx(&s.datagram(a, &data(18, true, 14_075_000, 0x30), t2))[0], "key 14.075 3");

        // Transmit no longer allowed while keyed: let go at once.
        assert_eq!(tx(&s.set_tx_ok(false)), ["unkey"]);
        assert!(tx(&s.datagram(a, &data(19, true, 14_075_000, 0x30), t2)).is_empty());
        s.set_tx_ok(true);

        // No TX frequency yet: never keyed (a carrier at 0 Hz).
        let mut s2 = Session::new(MAC, t);
        s2.datagram(a, &start(true), t);
        s2.set_tx_ok(true);
        s2.datagram(a, &ep2(0, [config(false, 48_000, 1), config(false, 48_000, 1)], &[]), t);
        assert!(tx(&s2.datagram(a, &ep2(1, [config(true, 48_000, 1), config(true, 48_000, 1)], &[]), t)).is_empty());

        // The stream stopped while keyed: let go.
        s.datagram(a, &data(20, false, 14_075_000, 0x30), t2);
        s.datagram(a, &data(21, true, 14_075_000, 0x30), t2);
        assert!(s.keyed());
        assert_eq!(tx(&s.datagram(a, &start(false), t2)), ["unkey"]);
        // ... and our side closing it.
        s.datagram(a, &start(true), t2);
        s.datagram(a, &data(22, false, 14_075_000, 0x30), t2);
        s.datagram(a, &data(23, true, 14_075_000, 0x30), t2);
        assert_eq!(tx(&s.close("HPSDR off")), ["unkey"]);
        assert_eq!(s.peer(), None);
    }

    #[test]
    fn transmit_samples_reach_the_transmitter_as_sent() {
        let t = Instant::now();
        let mut s = Session::new(MAC, t);
        let a = addr(5000);
        s.datagram(a, &start(true), t);
        s.set_tx_ok(true);
        let iq: Vec<Complex32> = (0..126).map(|k| Complex32::from_polar(0.7, k as f32 * 0.1)).collect();
        let out = s.datagram(a, &ep2(0, [reg(true, 0x02, 7_074_000), (0x12 | 1, [0xF0, 0, 0, 0])], &iq), t);
        let got =
            out.iter().find_map(|o| if let Out::Tx(TxCmd::ExtIq(v)) = o { Some(v.clone()) } else { None }).unwrap();
        assert_eq!(got.len(), 126);
        for (x, y) in got.iter().zip(&iq) {
            assert!((x - y).norm() < 1e-4);
        }
    }

    #[test]
    fn receive_datagrams_in_lockstep() {
        let t = Instant::now();
        let mut s = Session::new(MAC, t);
        let a = addr(5000);
        s.datagram(a, &ep2(0, [config(false, 96_000, 3), reg(false, 0x04, 7_074_000)], &[]), t);
        s.datagram(a, &start(true), t);
        let per = p1::per_dgram(3);
        assert_eq!(per, 50);
        // Each slice its own ramp; one datagram's worth and a bit: one datagram, the rest kept.
        let ramp = |k: usize, n: usize, from: usize| -> Vec<Complex32> {
            (from..from + n).map(|i| Complex32::new(i as f32 / 1e4, k as f32 / 10.0)).collect()
        };
        for k in 0..3 {
            s.rx(k, &ramp(k, 70, 0));
        }
        let out = s.datagrams();
        assert_eq!(out.len(), 1);
        let Out::Send(to, d) = &out[0] else { panic!() };
        assert_eq!(*to, a);
        let (_, _, rx) = read_ep6(d, 3);
        for (k, v) in rx.iter().enumerate() {
            assert_eq!(v.len(), per);
            for (i, z) in v.iter().enumerate() {
                assert!(
                    (z - Complex32::new(i as f32 / 1e4, k as f32 / 10.0)).norm() < 1e-5,
                    "slice {k} sample {i}: {z}"
                );
            }
        }
        // One slice short: nothing until it catches up (the radio's clock is theirs alike) ...
        s.rx(0, &ramp(0, 100, 70));
        s.rx(1, &ramp(1, 100, 70));
        s.rx(2, &ramp(2, 10, 70));
        let n = s.datagrams().len();
        assert_eq!(n, 0, "sent without slice 2's samples");
        // ... unless it falls LAG_S behind: silence in its place, the others don't wait.
        let lag = (LAG_S * 96_000.0) as usize;
        s.rx(0, &ramp(0, lag + 100, 170));
        s.rx(1, &ramp(1, lag + 100, 170));
        let out = s.datagrams();
        assert!(out.len() >= lag / per, "{} datagrams", out.len());
        let Out::Send(_, d) = out.last().unwrap() else { panic!() };
        let (_, _, rx) = read_ep6(d, 3);
        assert!(rx[2].iter().all(|z| z.norm() == 0.0), "slice 2 not silent");
        assert!(rx[0].iter().all(|z| z.norm() > 0.0));

        // More slices asked than served: those sent as silence (a frequency register reaches seven).
        let mut s = Session::new(MAC, t);
        s.datagram(a, &ep2(0, [config(false, 48_000, 8), reg(false, 0x04, 7_074_000)], &[]), t);
        s.datagram(a, &start(true), t);
        let per = p1::per_dgram(8);
        for k in 0..7 {
            s.rx(k, &ramp(k, per, 1));
        }
        let out = s.datagrams();
        let Out::Send(_, d) = &out[0] else { panic!() };
        let (_, _, rx) = read_ep6(d, 8);
        assert_eq!(rx.len(), 8);
        assert!(rx[6].iter().all(|z| z.norm() > 0.0) && rx[7].iter().all(|z| z.norm() == 0.0));

        // A new rate: what was queued at the old one is dropped.
        let mut s = Session::new(MAC, t);
        s.datagram(a, &ep2(0, [config(false, 48_000, 1), reg(false, 0x04, 7_074_000)], &[]), t);
        s.datagram(a, &start(true), t);
        s.rx(0, &ramp(0, 100, 1));
        s.datagram(a, &ep2(1, [config(false, 192_000, 1), reg(false, 0x04, 7_074_000)], &[]), t);
        assert!(s.datagrams().is_empty());
        // (and nothing is sent to no one)
        s.close("off");
        s.rx(0, &ramp(0, 500, 1));
        assert!(s.datagrams().is_empty());
    }
}
