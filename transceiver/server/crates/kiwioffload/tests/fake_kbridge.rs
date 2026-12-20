//! The host connection against a stand-in kbridge in this process: the hellos and the probe, the preamble and the
//! standing slices, slice requests made, changed, deleted and refused, labels, time frames, info, a second host, a
//! dropped connection, and the data on TCP and as UDP datagrams (lost and reordered).
//!
//! The stand-in speaks kbridge's wire formats (`bridge/kbridge.c`) and decides slices as it does for what is tested
//! here (R from the width, the narrow DDCs, the budget, its refusals' words). Its samples are 12-bit groups whose
//! real part counts the sample number (n mod 4000 - 2000) and whose imaginary part is 100 x the DDC, so every
//! sample's place can be checked.

use kiwioffload::wire::*;
use kiwioffload::{Board, Error, Event, Host, Options, SliceSpec, SliceState, TimeSource, Transport};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAP_UTC: f64 = 1_797_710_131.5;
const MAP_TICKS: u64 = 5_000_000;
const ADC_HZ: f64 = 66_666_368.2;

#[derive(Clone, Default)]
struct Setup {
    /// Standing slices: (centre, R) each, ids 0..n on DDCs 0..n.
    standing: Vec<(f64, u32)>,
    ddcs: u32,
    narrow_ddcs: u32,
    total_max_bps: f64,
    /// Datagram sequence numbers never sent, and ones sent after the next.
    lose: Vec<u32>,
    swap: Vec<u32>,
    /// Close the connection after this many ticks of data.
    close_after: Option<u32>,
    /// Groups per active DDC per tick (a tick is 2 ms).
    groups_per_tick: u32,
    time_src: u32,
    /// UDP hellos not heard.
    deaf: bool,
}

#[derive(Default)]
struct Seen {
    attached: bool,
    label: String,
    host: String,
    /// (slice, op) of every request.
    requests: Vec<(u32, u32)>,
    slice_labels: BTreeMap<u32, String>,
}

struct Fake {
    port: u16,
    seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn start(setup: Setup) -> Fake {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let udp = UdpSocket::bind(("127.0.0.1", port)).unwrap(); // (kbridge's datagrams come from its own port)
    let seen = Arc::new(Mutex::new(Seen::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let (seen2, stop2) = (seen.clone(), stop.clone());
    l.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        let udp = Arc::new(udp);
        while !stop2.load(Ordering::Relaxed) {
            match l.accept() {
                Ok((s, peer)) => {
                    s.set_nonblocking(false).unwrap();
                    let (seen, setup, udp, stop) = (seen2.clone(), setup.clone(), udp.clone(), stop2.clone());
                    std::thread::spawn(move || connection(s, peer, port, setup, seen, udp, stop));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    });
    Fake { port, seen, stop }
}

fn info_json(seen: &Seen, port: u16, setup: &Setup) -> String {
    format!(
        "{{\"kiwi_offload\":1,\"kbridge\":\"fake\",\"ddcs\":{},\"narrow_ddcs\":{},\"spi_max_bps\":39000000,\
         \"lanes_max_bps\":45000000,\"total_max_bps\":{},\"adc_hz\":{ADC_HZ},\"time_source\":\"gps\",\
         \"host_attached\":{},\"host\":\"{}\",\"host_label\":\"{}\",\"standing_slices\":{},\"port\":{port}}}\n",
        setup.ddcs,
        setup.narrow_ddcs,
        setup.total_max_bps,
        seen.attached,
        seen.host,
        seen.label,
        setup.standing.len()
    )
}

/// A DDC streaming a slice.
struct Ddc {
    slice: u32,
    r: u32,
    gain: u32,
    rel: u32,
    gnum: u64,
    n: u64,
    started: bool,
    freq: f64,
}

struct Out {
    tcp: TcpStream,
    udp: Option<(Arc<UdpSocket>, SocketAddr)>,
    /// The datagram stream: bytes waiting, and where frames start among them.
    pend: Vec<u8>,
    starts: Vec<usize>,
    seq: u32,
    held: Option<Vec<u8>>,
    lose: Vec<u32>,
    swap: Vec<u32>,
}

impl Out {
    fn frame(&mut self, f: &[u8]) {
        if self.udp.is_none() {
            let _ = self.tcp.write_all(f);
            return;
        }
        self.starts.push(self.pend.len());
        self.pend.extend_from_slice(f);
        while self.pend.len() >= 1460 {
            self.datagram(1460);
        }
    }
    fn flush(&mut self) {
        if self.udp.is_some() && !self.pend.is_empty() {
            self.datagram(self.pend.len());
        }
    }
    fn datagram(&mut self, n: usize) {
        let first = self.starts.iter().find(|&&s| s < n).map_or(0xffff, |&s| s as u16);
        let mut d = Vec::with_capacity(12 + n);
        d.extend_from_slice(&KOD1.to_le_bytes());
        d.extend_from_slice(&self.seq.to_le_bytes());
        d.extend_from_slice(&first.to_le_bytes());
        d.extend_from_slice(&(n as u16).to_le_bytes());
        d.extend_from_slice(&self.pend[..n]);
        self.pend.drain(..n);
        self.starts.retain(|&s| s >= n);
        self.starts.iter_mut().for_each(|s| *s -= n);
        let (u, to) = self.udp.clone().unwrap();
        let seq = self.seq;
        self.seq += 1;
        if self.lose.contains(&seq) {
            return;
        }
        if self.swap.contains(&seq) {
            self.held = Some(d);
            return;
        }
        let _ = u.send_to(&d, to);
        if let Some(h) = self.held.take() {
            let _ = u.send_to(&h, to);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn kos1(slice: u32, ddc: Option<u32>, rel: u32, status: u32, r: u32, gain: u32, freq: f64, msg: &str) -> Vec<u8> {
    let mut b = vec![0u8; KOS1_LEN];
    for (o, v) in [
        (0, KOS1),
        (4, slice),
        (8, ddc.unwrap_or(0xffff_ffff)),
        (12, rel),
        (16, status),
        (20, r),
        (24, gain),
        (28, 0),
        (32, 12),
    ] {
        b[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    b[36..44].copy_from_slice(&freq.to_le_bytes());
    let fs = if r > 0 { ADC_NOMINAL_HZ / (2.0 * r as f64) } else { 0.0 };
    b[44..52].copy_from_slice(&fs.to_le_bytes());
    b[52..52 + msg.len()].copy_from_slice(msg.as_bytes());
    b
}

fn kot1(src: u32, seq: u32) -> Vec<u8> {
    let mut b = vec![0u8; 48];
    b[0..4].copy_from_slice(&KOT1.to_le_bytes());
    b[4..8].copy_from_slice(&src.to_le_bytes());
    b[8..16].copy_from_slice(&MAP_TICKS.to_le_bytes());
    b[16..24].copy_from_slice(&MAP_UTC.to_le_bytes());
    b[24..32].copy_from_slice(&ADC_HZ.to_le_bytes());
    b[32..36].copy_from_slice(&0.25f32.to_le_bytes());
    b[36..40].copy_from_slice(&4.5f32.to_le_bytes());
    b[40..44].copy_from_slice(&(-32.5f32).to_le_bytes());
    b[44..48].copy_from_slice(&seq.to_le_bytes());
    b
}

/// A DDC's release tick: where its samples start.
fn rtick(ddc: u32, rel: u32) -> u64 {
    MAP_TICKS + 1_000_000 * ddc as u64 + 77 * rel as u64
}

fn marker(ddc: u32, epoch: u32, r: u32, gain: u32, rtick: u64) -> [u32; 16] {
    let shift = ((5.0 * (r as f64).log2()).floor() as u32).saturating_sub(5);
    let cfg = (r & 0x1ff) | (shift << 9) | (gain << 15) | (1 << 22);
    let mut g = [0u32; 16];
    g[0] = (((ddc << 4) | 15) << 24) | ((epoch & 0xff) << 16) | (cfg >> 8);
    g[1] = ((cfg & 0xff) << 24) | (((r >> 9) & 1) << 16) | ((rtick >> 32) as u32 & 0xffff);
    g[2] = rtick as u32;
    g
}

fn sync(ddc: u32, next: u64) -> [u32; 16] {
    let mut g = [0u32; 16];
    g[0] = (((ddc << 4) | 14) << 24) | (next as u32 & 0xffff);
    g
}

/// A 12-bit data group, exponent 0: (re, im) mantissas, field 2k = im, 2k+1 = re.
fn data_group(ddc: u32, first: u64) -> [u32; 16] {
    let mut bits: Vec<bool> = Vec::with_capacity(512);
    let hdr = ddc << 4;
    for k in (0..8).rev() {
        bits.push((hdr >> k) & 1 != 0);
    }
    for k in 0..21u64 {
        let re = ((first + k) % 4000) as i32 - 2000;
        let im = 100 * ddc as i32;
        for v in [im, re] {
            for b in (0..12).rev() {
                bits.push((v >> b) & 1 != 0);
            }
        }
    }
    let mut g = [0u32; 16];
    for (n, b) in bits.iter().enumerate() {
        if *b {
            g[n / 32] |= 1 << (31 - n % 32);
        }
    }
    g
}

fn connection(
    mut s: TcpStream,
    peer: SocketAddr,
    port: u16,
    setup: Setup,
    seen: Arc<Mutex<Seen>>,
    udp: Arc<UdpSocket>,
    stop: Arc<AtomicBool>,
) {
    let mut hello = [0u8; 17];
    if s.read_exact(&mut hello).is_err() {
        return;
    }
    if hello == *HELLO_INFO {
        let j = info_json(&seen.lock().unwrap(), port, &setup);
        let _ = s.write_all(j.as_bytes());
        return;
    }
    let udp_mode = match &hello[..] {
        h if h == HELLO_TCP => false,
        h if h == HELLO_WBU => true,
        _ => return,
    };
    {
        let mut st = seen.lock().unwrap();
        if st.attached {
            return; // kbridge: a second host is closed at once
        }
        st.attached = true;
        st.host = peer.to_string();
    }
    let detach = |seen: &Arc<Mutex<Seen>>| {
        let mut st = seen.lock().unwrap();
        st.attached = false;
        st.label.clear();
        st.host.clear();
    };
    // KOC2: the standing slices
    let mut koc2 = vec![0u8; KOC2_LEN];
    koc2[0..4].copy_from_slice(&KOC2.to_le_bytes());
    koc2[4..8].copy_from_slice(&((setup.standing.len() as u32) | 1 << 16).to_le_bytes());
    for (i, &(f, r)) in setup.standing.iter().enumerate() {
        koc2[8 + 4 * i..12 + 4 * i].copy_from_slice(&r.to_le_bytes());
        koc2[72 + 4 * i..76 + 4 * i].copy_from_slice(&2u32.to_le_bytes());
        koc2[136 + 8 * i..144 + 8 * i].copy_from_slice(&f.to_le_bytes());
    }
    if s.write_all(&koc2).is_err() {
        detach(&seen);
        return;
    }
    let mut out = Out {
        tcp: s.try_clone().unwrap(),
        udp: None,
        pend: Vec::new(),
        starts: Vec::new(),
        seq: 0,
        held: None,
        lose: setup.lose.clone(),
        swap: setup.swap.clone(),
    };
    if udp_mode {
        // the newest hello within 3 s, else closed ("no UDP hello")
        udp.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let t_end = Instant::now() + Duration::from_secs(3);
        let mut dest = None;
        let mut b = [0u8; 64];
        while Instant::now() < t_end && dest.is_none() {
            if let Ok((n, from)) = udp.recv_from(&mut b)
                && &b[..n] == HELLO_UDP
                && !setup.deaf
            {
                dest = Some(from);
            }
        }
        let Some(d) = dest else {
            detach(&seen);
            return;
        };
        out.udp = Some((udp.clone(), d));
    }
    let mut ddcs: BTreeMap<u32, Ddc> = BTreeMap::new();
    let mut rels = [0u32; 16];
    for (i, &(f, r)) in setup.standing.iter().enumerate() {
        let i = i as u32;
        rels[i as usize] += 1;
        out.frame(&kos1(i, Some(i), rels[i as usize], 0, r, 2, f, "current"));
        ddcs.insert(i, Ddc { slice: i, r, gain: 2, rel: rels[i as usize], gnum: 0, n: 0, started: false, freq: f });
    }
    s.set_read_timeout(Some(Duration::from_millis(2))).unwrap();
    let mut inb: Vec<u8> = Vec::new();
    let (mut spi_idx, mut ticks, mut time_on, mut kot_seq) = (7u32, 0u32, false, 0u32);
    let board = Board { narrow_ddcs: setup.narrow_ddcs, ..Board::KIWISDR };
    'conn: while !stop.load(Ordering::Relaxed) {
        let mut b = [0u8; 4096];
        match s.read(&mut b) {
            Ok(0) => break,
            Ok(n) => inb.extend_from_slice(&b[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
        // requests
        loop {
            if inb.len() >= KOQ1_LEN && inb[0..4] == KOQ1.to_le_bytes() {
                let q = inb.drain(..KOQ1_LEN).collect::<Vec<u8>>();
                let u = |o: usize| u32::from_le_bytes(q[o..o + 4].try_into().unwrap());
                let f = |o: usize| f64::from_le_bytes(q[o..o + 8].try_into().unwrap());
                let (slice, op, gain, bits, center, width) = (u(4), u(8), u(12), u(20), f(24), f(32));
                seen.lock().unwrap().requests.push((slice, op));
                match op {
                    1 => {
                        let gain = if gain == 0xff { None } else { Some(gain) };
                        let _ = bits;
                        if let Some(d) = ddcs.iter().find(|(_, d)| d.slice == slice).map(|(&k, _)| k) {
                            // a change: a retune keeps R
                            let x = ddcs.get_mut(&d).unwrap();
                            rels[d as usize] += 1;
                            x.rel = rels[d as usize];
                            x.freq = center;
                            x.gain = gain.unwrap_or(x.gain);
                            if width > 0.0 {
                                x.r = board.r_for_width(width).unwrap_or(x.r);
                            }
                            x.started = false;
                            x.gnum = 0;
                            x.n = 0;
                            out.frame(&kos1(slice, Some(d), x.rel, 0, x.r, x.gain, center, "changed"));
                            continue;
                        }
                        let plan = match board.plan(center, width) {
                            Ok(p) => p,
                            Err(e) => {
                                out.frame(&kos1(slice, None, 0, 2, 0, 0, center, &e.to_string()));
                                continue;
                            }
                        };
                        let used: f64 = ddcs.values().map(|d| kiwioffload::link_bps(ADC_NOMINAL_HZ, d.r, 12)).sum();
                        let need = kiwioffload::link_bps(ADC_NOMINAL_HZ, plan.r, 12);
                        if used + need > setup.total_max_bps {
                            let m = format!(
                                "over budget: {:.1} + {:.1} > {:.0} Mbit/s",
                                used / 1e6,
                                need / 1e6,
                                setup.total_max_bps / 1e6
                            );
                            out.frame(&kos1(slice, None, 0, 2, 0, 0, center, &m));
                            continue;
                        }
                        let top = if plan.narrow { setup.narrow_ddcs } else { setup.ddcs };
                        let Some(d) = (0..top).find(|d| !ddcs.contains_key(d)) else {
                            let m = if plan.narrow {
                                format!("no narrow-capable DDC (0..{}) free", setup.narrow_ddcs - 1)
                            } else {
                                "no DDC free".to_string()
                            };
                            out.frame(&kos1(slice, None, 0, 2, 0, 0, center, &m));
                            continue;
                        };
                        rels[d as usize] += 1;
                        let x = Ddc {
                            slice,
                            r: plan.r,
                            gain: gain.unwrap_or(4),
                            rel: rels[d as usize],
                            gnum: 0,
                            n: 0,
                            started: false,
                            freq: center,
                        };
                        out.frame(&kos1(slice, Some(d), x.rel, 0, x.r, x.gain, center, "created"));
                        ddcs.insert(d, x);
                    }
                    2 => {
                        if let Some(d) = ddcs.iter().find(|(_, d)| d.slice == slice).map(|(&k, _)| k) {
                            let x = ddcs.remove(&d).unwrap();
                            out.frame(&kos1(slice, Some(d), x.rel, 1, x.r, x.gain, x.freq, "deleted"));
                        }
                    }
                    9 => {
                        time_on = width != 0.0;
                        out.frame(&kos1(
                            255,
                            None,
                            0,
                            0,
                            0,
                            0,
                            0.0,
                            if time_on { "time frames on" } else { "time frames off" },
                        ));
                        if time_on {
                            kot_seq += 1;
                            out.frame(&kot1(setup.time_src, kot_seq));
                        }
                    }
                    10 => {
                        let j = info_json(&seen.lock().unwrap(), port, &setup);
                        let mut r = Vec::new();
                        r.extend_from_slice(&KOJ1.to_le_bytes());
                        r.extend_from_slice(&(j.len() as u32).to_le_bytes());
                        r.extend_from_slice(j.as_bytes());
                        let _ = s.write_all(&r);
                    }
                    _ => {}
                }
            } else if inb.len() >= KOL1_LEN && inb[0..4] == KOL1.to_le_bytes() {
                let q = inb.drain(..KOL1_LEN).collect::<Vec<u8>>();
                let slice = u32::from_le_bytes(q[4..8].try_into().unwrap());
                let t = &q[8..80];
                let t = String::from_utf8_lossy(&t[..t.iter().position(|&c| c == 0).unwrap_or(72)]).into_owned();
                let mut st = seen.lock().unwrap();
                if slice == 0xffff_ffff {
                    st.label = t;
                } else {
                    st.slice_labels.insert(slice, t);
                }
            } else {
                break;
            }
        }
        // data
        let mut words: Vec<u32> = Vec::new();
        for (&d, x) in ddcs.iter_mut() {
            if !x.started {
                words.extend(marker(d, x.rel, x.r, x.gain, rtick(d, x.rel)));
                words.extend(sync(d, 0));
                x.started = true;
            }
            for _ in 0..setup.groups_per_tick {
                words.extend(data_group(d, x.n));
                x.gnum += 1;
                x.n += 21;
                if x.gnum % 128 == 0 {
                    words.extend(sync(d, x.gnum));
                }
            }
        }
        if !words.is_empty() {
            let mut f = Vec::with_capacity(24 + 4 * words.len());
            for v in [KOW2, ticks] {
                f.extend_from_slice(&v.to_le_bytes());
            }
            f.extend_from_slice(&(ddcs.len() as u16).to_le_bytes());
            f.extend_from_slice(&0u16.to_le_bytes());
            f.extend_from_slice(&0u16.to_le_bytes());
            f.extend_from_slice(&0u16.to_le_bytes());
            f.extend_from_slice(&spi_idx.to_le_bytes());
            f.extend_from_slice(&(words.len() as u32).to_le_bytes());
            for w in &words {
                f.extend_from_slice(&w.to_le_bytes());
            }
            spi_idx = spi_idx.wrapping_add(words.len() as u32);
            out.frame(&f);
        }
        if time_on && ticks % 50 == 0 {
            kot_seq += 1;
            out.frame(&kot1(setup.time_src, kot_seq));
        }
        out.flush();
        ticks += 1;
        if setup.close_after.is_some_and(|n| ticks >= n) {
            let _ = s.shutdown(std::net::Shutdown::Both);
            break 'conn;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    detach(&seen);
}

fn setup() -> Setup {
    Setup { ddcs: 4, narrow_ddcs: 2, total_max_bps: 84e6, groups_per_tick: 4, time_src: 2, ..Default::default() }
}

fn opts(t: Transport) -> Options {
    Options { transport: t, label: "hl2trx test".into(), timeout: Duration::from_secs(2), ..Default::default() }
}

/// Events until `f` says stop (true), or panics after `secs`.
fn until(h: &Host, secs: f64, mut f: impl FnMut(Event) -> bool) {
    let rx = h.events();
    let t_end = Instant::now() + Duration::from_secs_f64(secs);
    loop {
        let left = t_end.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out");
        if let Ok(e) = rx.recv_timeout(left)
            && f(e)
        {
            return;
        }
    }
}

/// Every sample of a block where it should be: re counts the sample number, im is 100 x the DDC.
fn check_block(b: &kiwioffload::IqBlock) {
    for (k, z) in b.iq.iter().enumerate() {
        let n = b.index + k as u64;
        assert_eq!((z.re * 32768.0).round() as i64, (n % 4000) as i64 - 2000, "DDC {} sample {n}", b.ddc);
        assert_eq!((z.im * 32768.0).round() as i64, 100 * b.ddc as i64);
    }
}

#[test]
fn tcp_slices_end_to_end() {
    let f = start(Setup { standing: vec![(7.1e6, 87)], ..setup() });
    let h = Host::attach("127.0.0.1", f.port, opts(Transport::Tcp)).unwrap();
    assert_eq!(h.config().nch, 1);
    assert_eq!(h.foreign_slices(), vec![0]);
    assert_eq!(h.set_slice(0, &SliceSpec::new(1e6, 10e3)), Err(Error::NotOurs(0)));
    assert_eq!(h.delete_slice(0), Err(Error::NotOurs(0)));
    assert_eq!(h.set_slice(15, &SliceSpec::new(1e6, 10e3)), Err(Error::NotOurs(15)));
    assert_eq!(h.delete_slice(13), Err(Error::NotOurs(13))); // (never asked for)
    assert_eq!(h.free_slice(), Some(14));
    h.set_slice(14, &SliceSpec::new(909e3, 104e3)).unwrap();
    h.label_slice(14, "909").unwrap();
    // the standing slice's samples and ours, each counted from its marker
    let (mut ours, mut standing, mut created, mut end14) = (0u64, 0u64, false, 0u64);
    until(&h, 5.0, |e| {
        match e {
            Event::Slice(m) if m.slice == 14 => {
                assert_eq!((m.msg.as_str(), m.r, m.ddc), ("created", 256, Some(1)));
                created = true;
            }
            Event::Iq(b) => {
                check_block(&b);
                match b.slice {
                    Some(14) => {
                        assert_eq!((b.r, b.ddc, b.rtick, b.gain), (256, 1, rtick(1, 1), 4));
                        assert_eq!(b.index, end14, "continuous");
                        end14 = b.index + b.iq.len() as u64;
                        ours += b.iq.len() as u64;
                    }
                    Some(0) => standing += b.iq.len() as u64,
                    other => panic!("slice {other:?}"),
                }
            }
            Event::Gap(g) => panic!("{g:?}"),
            _ => {}
        }
        created && ours > 5000 && standing > 5000
    });
    assert!(matches!(h.slices()[&14], SliceState::Active { ddc: 1, r: 256, .. }));
    {
        let st = f.seen.lock().unwrap();
        assert_eq!(st.label, "hl2trx test");
        assert_eq!(st.slice_labels[&14], "909");
        assert!(st.requests.contains(&(255, 9)), "time frames asked for");
    }
    // a retune: a new marker, its samples from 0 again
    h.retune(14, 910e3).unwrap();
    let mut changed = false;
    until(&h, 5.0, |e| match e {
        Event::Slice(m) if m.slice == 14 => {
            assert_eq!(m.msg, "changed");
            changed = true;
            false
        }
        Event::Iq(b) if b.slice == Some(14) && changed && b.index == 0 => {
            assert_eq!(b.rtick, rtick(1, 2));
            true
        }
        _ => false,
    });
    // delete: its state follows
    h.delete_slice(14).unwrap();
    until(&h, 5.0, |e| matches!(e, Event::Slice(m) if m.slice == 14 && m.msg == "deleted"));
    assert_eq!(h.slices()[&14], SliceState::Deleted);
    // a slice left to detach: deleted by it, then closed
    h.set_slice(13, &SliceSpec::new(5e6, 20e3)).unwrap();
    until(&h, 5.0, |e| matches!(e, Event::Slice(m) if m.slice == 13 && m.msg == "created"));
    h.detach().unwrap();
    let t_end = Instant::now() + Duration::from_secs(2);
    while f.seen.lock().unwrap().attached && Instant::now() < t_end {
        std::thread::sleep(Duration::from_millis(5));
    }
    let st = f.seen.lock().unwrap();
    assert!(!st.attached);
    assert_eq!(st.requests.iter().filter(|r| **r == (13, 2)).count(), 1, "{:?}", st.requests);
    assert!(!st.requests.iter().any(|r| r.0 == 0), "the standing slice untouched");
}

#[test]
fn refusals() {
    let f = start(Setup { total_max_bps: 12e6, ..setup() });
    let h = Host::attach("127.0.0.1", f.port, opts(Transport::Tcp)).unwrap();
    let mut want: BTreeMap<u32, &str> = BTreeMap::new();
    h.set_slice(14, &SliceSpec::new(7e6, 2e6)).unwrap();
    want.insert(14, "too wide: max 1.48 MHz usable (R=18)");
    h.set_slice(13, &SliceSpec::new(34e6, 10e3)).unwrap();
    want.insert(13, "centre outside 0..33.3 MHz");
    // two narrow DDCs: the third R 511 slice has none
    for s in [12, 11] {
        h.set_slice(s, &SliceSpec::new(7e6, 48e3)).unwrap();
    }
    h.set_slice(10, &SliceSpec::new(7e6, 48e3)).unwrap();
    want.insert(10, "no narrow-capable DDC (0..1) free");
    // 2 x 1.6 Mbit/s used of 12: a 384 kHz slice (11.8) is over
    h.set_slice(9, &SliceSpec::new(7e6, 384e3)).unwrap();
    want.insert(9, "over budget: 3.2 + 11.8 > 12 Mbit/s");
    let mut got = BTreeMap::new();
    until(&h, 5.0, |e| {
        if let Event::Slice(m) = e
            && m.status == SliceStatus::Refused
        {
            got.insert(m.slice, m.msg);
        }
        got.len() == want.len()
    });
    for (s, m) in &want {
        assert_eq!(got[s], *m, "slice {s}");
        assert_eq!(h.slices()[s], SliceState::Refused(m.to_string()));
    }
    assert!(matches!(h.slices()[&12], SliceState::Active { .. }));
    h.detach().unwrap();
}

#[test]
fn second_host_refused() {
    let f = start(setup());
    let a = Host::attach("127.0.0.1", f.port, opts(Transport::Tcp)).unwrap();
    // let the label land
    let t_end = Instant::now() + Duration::from_secs(2);
    while f.seen.lock().unwrap().label.is_empty() && Instant::now() < t_end {
        std::thread::sleep(Duration::from_millis(5));
    }
    let host = f.seen.lock().unwrap().host.clone();
    let want = Error::InUse(format!("hl2trx test ({host})"));
    assert_eq!(Host::attach("127.0.0.1", f.port, opts(Transport::Tcp)).err(), Some(want.clone()));
    assert_eq!(want.to_string(), format!("in use by another host: hl2trx test ({host})"));
    // without the probe first: the hello closed at once, then told apart by the probe
    let o = Options { probe_first: false, ..opts(Transport::Udp) };
    assert_eq!(Host::attach("127.0.0.1", f.port, o).err(), Some(want));
    a.detach().unwrap();
    // free again
    let t_end = Instant::now() + Duration::from_secs(2);
    while f.seen.lock().unwrap().attached && Instant::now() < t_end {
        std::thread::sleep(Duration::from_millis(5));
    }
    Host::attach("127.0.0.1", f.port, opts(Transport::Tcp)).unwrap().detach().unwrap();
}

#[test]
fn dropped_connection() {
    let f = start(Setup { standing: vec![(7.1e6, 87)], close_after: Some(100), ..setup() });
    let h = Host::attach("127.0.0.1", f.port, opts(Transport::Tcp)).unwrap();
    let mut why = None;
    until(&h, 5.0, |e| match e {
        Event::Closed(e) => {
            why = Some(e);
            true
        }
        _ => false,
    });
    let why = why.unwrap();
    assert!(matches!(why, Error::Closed(_)), "{why:?}");
    assert_eq!(why.to_string(), "the KiwiSDR (Offload) closed the connection");
    assert_eq!(h.closed(), Some(why.clone()));
    assert_eq!(h.set_slice(14, &SliceSpec::new(1e6, 10e3)), Err(why));
    h.detach().unwrap();
}

#[test]
fn udp_with_loss_and_reordering() {
    // 8 groups a tick; datagrams 40-41 swapped (put back in order), 300 lost (a gap counted by the next SYNC)
    let f = start(Setup { groups_per_tick: 8, swap: vec![40, 120], lose: vec![300], ..setup() });
    let h = Host::attach("127.0.0.1", f.port, opts(Transport::Udp)).unwrap();
    h.set_slice(14, &SliceSpec::new(909e3, 104e3)).unwrap();
    let (mut end, mut gap, mut resync, mut got) = (0u64, 0u64, 0, 0u64);
    until(&h, 10.0, |e| {
        match e {
            Event::Iq(b) => {
                check_block(&b);
                assert_eq!(b.slice, Some(14));
                assert!(b.index >= end, "in order");
                if b.index > end {
                    assert_eq!(b.index, end + gap, "after the gap reported");
                }
                end = b.index + b.iq.len() as u64;
                got += b.iq.len() as u64;
            }
            Event::Gap(g) => {
                assert_eq!((g.slice, g.index), (Some(14), end));
                gap = g.samples;
            }
            Event::Resync(r) => {
                assert_eq!(r, kiwioffload::decode::Resync::Lost);
                resync += 1;
            }
            _ => {}
        }
        gap > 0 && got > 30_000
    });
    assert_eq!(resync, 1);
    let st = h.stats();
    assert_eq!(st.decoder.lost, 1);
    assert!(st.decoder.datagrams > 300);
    // info on the control connection
    h.request_info().unwrap();
    until(&h, 5.0, |e| matches!(e, Event::Info(i) if i.kbridge == "fake" && i.host_attached));
    h.detach().unwrap();
}

#[test]
fn udp_datagrams_never_arrive() {
    let f = start(Setup { deaf: true, ..setup() });
    let h = Host::attach("127.0.0.1", f.port, opts(Transport::Udp)).unwrap();
    let mut why = None;
    until(&h, 8.0, |e| match e {
        Event::Closed(e) => {
            why = Some(e);
            true
        }
        _ => false,
    });
    assert!(matches!(why, Some(Error::NoData(_))), "{why:?}");
}

#[test]
fn time_frames_and_sample_times() {
    for (src, want) in [(2u32, TimeSource::Gps), (1, TimeSource::SystemClock)] {
        let f = start(Setup { time_src: src, ..setup() });
        let h = Host::attach("127.0.0.1", f.port, opts(Transport::Tcp)).unwrap();
        h.set_slice(14, &SliceSpec::new(909e3, 104e3)).unwrap();
        let (mut map, mut ack, mut block) = (None, false, None);
        until(&h, 5.0, |e| {
            match e {
                Event::Time(t) => map = Some(t),
                Event::Slice(m) if m.slice == 255 => {
                    assert_eq!(m.msg, "time frames on");
                    ack = true;
                }
                Event::Iq(b) if b.slice == Some(14) && b.index > 0 => block = Some(b),
                _ => {}
            }
            map.is_some() && ack && block.is_some()
        });
        let (t, b) = (map.unwrap(), block.unwrap());
        assert_eq!(t.src, want);
        assert_eq!(t.adc_hz, ADC_HZ);
        // sample k at rtick + 2Rk + 4.5 - 32.5 R ticks; UTC from the map
        let k = b.index;
        assert_eq!(b.rtick, rtick(b.ddc as u32, 1));
        let ticks = (b.rtick - MAP_TICKS) as f64 + 512.0 * k as f64 + 4.5 - 32.5 * 256.0;
        let want_ns = MAP_UTC * 1e9 + ticks / ADC_HZ * 1e9;
        let got = t.sample_utc_ns(b.rtick, b.r, k).unwrap();
        assert!((got as f64 - want_ns).abs() < 300.0, "{got} {want_ns}"); // (f64 at 1.8e18 ns: 256 ns steps)
        assert!((t.rate(256) - ADC_HZ / 512.0).abs() < 1e-9);
        h.time_frames(false).unwrap();
        until(&h, 5.0, |e| matches!(e, Event::Slice(m) if m.slice == 255 && m.msg == "time frames off"));
        // info with the data on TCP: a probe on the side
        h.request_info().unwrap();
        until(&h, 5.0, |e| matches!(e, Event::Info(i) if i.kbridge == "fake" && i.host_attached));
        h.detach().unwrap();
    }
}

#[test]
fn not_a_kbridge() {
    // something that accepts and says nothing
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut keep = Vec::new();
        for s in l.incoming().take(2) {
            keep.push(s);
        }
        std::thread::sleep(Duration::from_secs(3));
    });
    let o = Options { timeout: Duration::from_millis(300), ..opts(Transport::Tcp) };
    assert!(matches!(Host::attach("127.0.0.1", port, o), Err(Error::NotKbridge(_))));
    // nothing listening
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert!(matches!(kiwioffload::probe("127.0.0.1", port, Duration::from_millis(300)), Err(Error::Unreachable(_))));
}
