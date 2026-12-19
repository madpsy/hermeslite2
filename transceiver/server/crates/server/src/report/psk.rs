//! PSK Reporter: spots sent to pskreporter.info as the receiver project sends its CW skimmer's (its
//! decoder_pskreporter.go), byte for byte: IPFIX over UDP to report.pskreporter.info:4739, a packet every 18–38 s
//! with what was queued, each call reported at most once a band and mode in 120 s. A port of the skimmer's
//! pskreporter.cpp, step for step; one reporter a station (its call, locator and antenna: the receiver record).

use std::collections::VecDeque;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SERVER_HOST: &str = "report.pskreporter.info";
pub const SERVER_PORT: u16 = 4739;
pub const MIN_SECONDS_BETWEEN_REPORTS: i64 = 120;
pub const MAX_UDP_PAYLOAD: usize = 1342;
pub const MAX_QUEUE: usize = 10000;

/// One spot, as reported: the sender's call and frequency, never the dial's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub call: String,
    /// The sender's, if known; "" sends none.
    pub locator: String,
    pub snr: i32,
    pub freq_hz: u64,
    /// Seconds since 1970.
    pub at: i64,
    pub mode: String,
}

/// The same band, as the skimmer judges it: the same MHz, or below 1 MHz the same 100 kHz.
pub fn same_band(a: u64, b: u64) -> bool {
    let mut divisor = 1_000_000; // 1 MHz for HF and above
    if a <= 1_000_000 || b <= 1_000_000 {
        divisor = 100_000; // 100 kHz on LF and MF
    }
    a / divisor == b / divisor
}

/// A locator PSK Reporter takes: AA00, AA00aa or AA00aa00 (either case).
pub fn valid_locator(s: &str) -> bool {
    let s = s.as_bytes();
    if s.len() != 4 && s.len() != 6 && s.len() != 8 {
        return false;
    }
    let up = |c: u8| c.to_ascii_uppercase();
    let lo = |c: u8| c.to_ascii_lowercase();
    let digit = |c: u8| c.is_ascii_digit();
    // FT8's RR73, which has a locator's shape.
    if up(s[0]) == b'R' && up(s[1]) == b'R' && s.len() == 4 && &s[2..] == b"73" {
        return false;
    }
    if !(b'A'..=b'R').contains(&up(s[0])) || !(b'A'..=b'R').contains(&up(s[1])) {
        return false;
    }
    if !digit(s[2]) || !digit(s[3]) {
        return false;
    }
    if s.len() >= 6 && (!(b'a'..=b'x').contains(&lo(s[4])) || !(b'a'..=b'x').contains(&lo(s[5]))) {
        return false;
    }
    if s.len() == 8 && (!digit(s[6]) || !digit(s[7])) {
        return false;
    }
    true
}

#[derive(Clone, Debug)]
pub struct Options {
    pub call: String,
    pub locator: String,
    pub program: String,
    pub antenna: String,
    pub host: String,
    pub port: u16,
}

impl Options {
    pub fn new(call: &str, locator: &str, program: &str, antenna: &str) -> Options {
        Options {
            call: call.into(),
            locator: locator.into(),
            program: program.into(),
            antenna: antenna.into(),
            host: SERVER_HOST.into(),
            port: SERVER_PORT,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    /// Spots given to submit().
    pub submitted: u64,
    /// A locator given to a queued spot instead.
    pub merged: u64,
    /// Dropped, the queue full.
    pub queue_full: u64,
    /// Dropped, sent within 120 s.
    pub duplicates: u64,
    /// Spots in packets sent.
    pub sent: u64,
    pub packets: u64,
    pub bytes: u64,
    pub send_errors: u64,
    pub queued: usize,
    /// 0: none yet.
    pub last_packet: i64,
    pub last_error: String,
}

struct State {
    sequence: u32,
    packets_with_descriptors: i32,
    descriptors_sent: i64,
    /// `at`: when it was sent.
    sent_reports: Vec<Report>,
    stats: Stats,
}

struct Shared {
    o: Options,
    packet_id: u32,
    queue: Mutex<VecDeque<Report>>,
    st: Mutex<State>,
    running: Mutex<bool>,
    cv: Condvar,
}

pub struct Reporter {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

fn now_s() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn random32() -> u32 {
    getrandom::u32().unwrap_or_else(|_| {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0x5eed, |d| d.subsec_nanos() ^ d.as_secs() as u32)
    })
}

fn put16(b: &mut [u8], v: u16) {
    b[..2].copy_from_slice(&v.to_be_bytes());
}

fn put32(b: &mut [u8], v: u32) {
    b[..4].copy_from_slice(&v.to_be_bytes());
}

/// A length-prefixed string, as IPFIX's variable-length fields are (all ours are under 255 bytes).
fn put_string(b: &mut [u8], s: &str) -> usize {
    let s = s.as_bytes();
    let n = s.len().min(254);
    b[0] = n as u8;
    b[1..1 + n].copy_from_slice(&s[..n]);
    n + 1
}

impl Reporter {
    pub fn new(o: Options) -> Reporter {
        let shared = Arc::new(Shared {
            o,
            packet_id: random32(),
            queue: Mutex::new(VecDeque::new()),
            st: Mutex::new(State {
                sequence: 0,
                packets_with_descriptors: 0,
                descriptors_sent: now_s() - 24 * 3600,
                sent_reports: Vec::new(),
                stats: Stats::default(),
            }),
            running: Mutex::new(false),
            cv: Condvar::new(),
        });
        Reporter { shared, thread: None }
    }

    /// Starts sending; false, and said, if it cannot (no call, locator or program). The server's address is looked up
    /// when a packet is due (and again until it is found: a server runs for months, its network may come later).
    pub fn start(&mut self) -> bool {
        let o = &self.shared.o;
        if o.call.is_empty() || o.locator.is_empty() || o.program.is_empty() {
            tracing::warn!("pskreporter: callsign, locator and program name are required");
            return false;
        }
        *self.shared.running.lock().unwrap() = true;
        let s = self.shared.clone();
        self.thread = std::thread::Builder::new().name("psk reporter".into()).spawn(move || s.run()).ok();
        tracing::info!("pskreporter: reporting to {}:{} as {} at {}", o.host, o.port, o.call, o.locator);
        self.thread.is_some()
    }

    pub fn stop(&mut self) {
        {
            let mut r = self.shared.running.lock().unwrap();
            if !*r {
                return;
            }
            *r = false;
        }
        self.shared.cv.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    /// Queues a spot. A spot with no call is dropped; one with a locator gives it to a queued spot of the same call,
    /// band and mode that has none, instead of being queued itself. False when the queue is full.
    pub fn submit(&self, r: &Report) -> bool {
        self.shared.submit(r)
    }

    /// The next packet from the queue as of `now`, and the spots in it; empty when nothing is left to send. Spots
    /// sent within MIN_SECONDS_BETWEEN_REPORTS (on the same band, in the same mode) are dropped. (The thread's own
    /// step, open for the tests.)
    #[cfg(test)]
    pub fn make_packet(&self, now: i64) -> (Vec<u8>, Vec<Report>) {
        self.shared.make_packet(now)
    }

    pub fn stats(&self) -> Stats {
        self.shared.stats()
    }

    /// Spots waiting to be sent.
    pub fn queued(&self) -> usize {
        self.shared.queued()
    }
}

impl Drop for Reporter {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Shared {
    fn submit(&self, r: &Report) -> bool {
        if r.call.is_empty() {
            return true;
        }
        self.st.lock().unwrap().stats.submitted += 1;
        // (the queue's lock never held while taking the state's: make_packet takes them the other way round)
        enum Done {
            Merged,
            Full,
            Queued,
        }
        let done = {
            let mut q = self.queue.lock().unwrap();
            // A locator improves a queued report that has none.
            let merged = !r.locator.is_empty()
                && q.iter_mut().any(|x| {
                    let hit =
                        x.call == r.call && same_band(x.freq_hz, r.freq_hz) && x.mode == r.mode && x.locator.is_empty();
                    if hit {
                        x.locator = r.locator.clone();
                        x.snr = r.snr;
                        x.at = r.at;
                    }
                    hit
                });
            if merged {
                Done::Merged
            } else if q.len() >= MAX_QUEUE {
                Done::Full
            } else {
                q.push_back(r.clone());
                Done::Queued
            }
        };
        match done {
            Done::Merged => self.st.lock().unwrap().stats.merged += 1,
            Done::Full => {
                self.st.lock().unwrap().stats.queue_full += 1;
                tracing::warn!("pskreporter: a spot lost: queue full");
                return false;
            }
            Done::Queued => {}
        }
        true
    }

    fn stats(&self) -> Stats {
        let mut s = self.st.lock().unwrap().stats.clone();
        s.queued = self.queue.lock().unwrap().len();
        s
    }

    fn queued(&self) -> usize {
        self.queue.lock().unwrap().len()
    }

    /// Waits up to `d`; true if told to stop.
    fn wait(&self, d: Duration) -> bool {
        let r = self.running.lock().unwrap();
        let (r, _) = self.cv.wait_timeout_while(r, d, |running| *running).unwrap();
        !*r
    }

    fn run(&self) {
        let mut sock: Option<UdpSocket> = None;
        loop {
            let wait = 18 + (random32() % 21) as u64; // 18..=38 s
            if self.wait(Duration::from_secs(wait)) {
                break;
            }
            if sock.is_none() {
                sock = self.connect();
                if sock.is_none() {
                    continue; // (the spots wait in the queue)
                }
            }
            let s = sock.as_ref().unwrap();
            self.cleanup_sent(now_s());
            loop {
                let (p, in_it) = self.make_packet(now_s());
                if in_it.is_empty() {
                    break;
                }
                if let Err(e) = s.send(&p) {
                    let err = format!("cannot send a packet: {e}");
                    {
                        let mut st = self.st.lock().unwrap();
                        st.stats.send_errors += 1;
                        st.stats.last_error = err.clone();
                    }
                    tracing::warn!("pskreporter: {err} ({} spots lost)", in_it.len());
                }
                // As the receiver project: 180 ms between packets.
                if self.wait(Duration::from_millis(180)) {
                    return;
                }
            }
        }
    }

    /// A UDP socket to the server (IPv4, as the skimmer's), or None, said.
    fn connect(&self) -> Option<UdpSocket> {
        let addr: Option<SocketAddr> =
            (self.o.host.as_str(), self.o.port).to_socket_addrs().ok().and_then(|mut a| a.find(|a| a.is_ipv4()));
        let Some(addr) = addr else {
            tracing::warn!("pskreporter: cannot resolve {}", self.o.host);
            return None;
        };
        match UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect(addr).map(|_| s)) {
            Ok(s) => Some(s),
            Err(e) => {
                tracing::warn!("pskreporter: cannot open a UDP socket to {}:{}: {e}", self.o.host, self.o.port);
                None
            }
        }
    }

    fn cleanup_sent(&self, now: i64) {
        // Kept for twice the window.
        self.st.lock().unwrap().sent_reports.retain(|r| {
            let age = now - r.at;
            (0..=MIN_SECONDS_BETWEEN_REPORTS * 2).contains(&age)
        });
    }

    fn should_skip(st: &State, r: &Report, now: i64) -> bool {
        st.sent_reports.iter().any(|s| {
            s.call == r.call
                && same_band(s.freq_hz, r.freq_hz)
                && s.mode == r.mode
                && now - s.at <= MIN_SECONDS_BETWEEN_REPORTS
        })
    }

    fn make_packet(&self, now: i64) -> (Vec<u8>, Vec<Report>) {
        if self.queue.lock().unwrap().is_empty() {
            return (vec![], vec![]);
        }
        let mut st = self.st.lock().unwrap();
        // Room past the limit for the record that crosses it, however long.
        let mut packet = vec![0u8; MAX_UDP_PAYLOAD + 2048];
        let mut offset = self.put_header(&mut packet, now, st.sequence);
        // The templates in the first packets, then every 500 s.
        let mut descriptors = false;
        if now - st.descriptors_sent >= 500 || st.packets_with_descriptors <= 3 {
            offset += put_descriptors(&mut packet[offset..]);
            descriptors = true;
        }
        offset += self.put_receiver(&mut packet[offset..]);

        let mut sent = Vec::new();
        while offset < MAX_UDP_PAYLOAD - 100 {
            let Some(mut r) = self.queue.lock().unwrap().pop_front() else { break };
            if Self::should_skip(&st, &r, now) {
                st.stats.duplicates += 1;
                continue;
            }
            let with_locator = !r.locator.is_empty() && valid_locator(&r.locator);
            offset += put_sender(&mut packet[offset..], &r, with_locator);
            sent.push(r.clone());
            // Remembered as sent now, for the duplicate window.
            r.at = now;
            st.sent_reports.push(r);
        }
        if sent.is_empty() {
            return (vec![], vec![]);
        }

        put16(&mut packet[2..], offset as u16);
        packet.truncate(offset);
        if descriptors {
            st.descriptors_sent = now;
            st.packets_with_descriptors += 1;
        }
        st.sequence = st.sequence.wrapping_add(1);
        st.stats.sent += sent.len() as u64;
        st.stats.packets += 1;
        st.stats.bytes += offset as u64;
        st.stats.last_packet = now;
        (packet, sent)
    }

    fn put_header(&self, b: &mut [u8], now: i64, sequence: u32) -> usize {
        put16(b, 0x000A); // IPFIX
        put16(&mut b[2..], 0); // the length, once known
        put32(&mut b[4..], now as u32);
        put32(&mut b[8..], sequence);
        put32(&mut b[12..], self.packet_id);
        16
    }

    fn put_receiver(&self, b: &mut [u8]) -> usize {
        let mut payload = [0u8; 1024];
        let mut n = 0;
        n += put_string(&mut payload[n..], &self.o.call);
        n += put_string(&mut payload[n..], &self.o.locator);
        n += put_string(&mut payload[n..], &self.o.program);
        n += put_string(&mut payload[n..], &self.o.antenna);
        while n % 4 != 0 {
            payload[n] = 0;
            n += 1;
        }
        b[0] = 0x99;
        b[1] = 0x92;
        put16(&mut b[2..], (n + 4) as u16);
        b[4..4 + n].copy_from_slice(&payload[..n]);
        n + 4
    }
}

/// Each sender record in a set of its own, as the skimmer sends them.
fn put_sender(b: &mut [u8], r: &Report, with_locator: bool) -> usize {
    let mut payload = [0u8; 1024];
    let mut n = 0;
    payload[n] = if with_locator { 0x64 } else { 0x62 };
    payload[n + 1] = if with_locator { 0xAF } else { 0xA7 };
    payload[n + 2] = 0;
    payload[n + 3] = 0;
    n += 4;
    n += put_string(&mut payload[n..], &r.call);
    put32(&mut payload[n..], r.freq_hz as u32);
    n += 4;
    payload[n] = (r.snr & 0xFF) as u8;
    n += 1;
    n += put_string(&mut payload[n..], &r.mode);
    if with_locator {
        n += put_string(&mut payload[n..], &r.locator);
    }
    payload[n] = 0x01; // informationSource: automatically extracted
    n += 1;
    put32(&mut payload[n..], r.at as u32);
    n += 4;
    while n % 4 != 0 {
        payload[n] = 0;
        n += 1;
    }
    put16(&mut payload[2..], n as u16);
    b[..n].copy_from_slice(&payload[..n]);
    n
}

/// The skimmer's templates, byte for byte. The one without a locator says it is 46 bytes long, though it is 52;
/// pskreporter.info reads it all the same, and these are the bytes known to work there, so they are kept.
fn put_descriptors(b: &mut [u8]) -> usize {
    const RECEIVER: [u8; 44] = [
        0x00, 0x03, 0x00, 0x2C, 0x99, 0x92, 0x00, 0x04, 0x00, 0x00, //
        0x80, 0x02, 0xFF, 0xFF, 0x00, 0x00, 0x76, 0x8F, // receiverCallsign
        0x80, 0x04, 0xFF, 0xFF, 0x00, 0x00, 0x76, 0x8F, // receiverLocator
        0x80, 0x08, 0xFF, 0xFF, 0x00, 0x00, 0x76, 0x8F, // decoderSoftware
        0x80, 0x09, 0xFF, 0xFF, 0x00, 0x00, 0x76, 0x8F, // antennaInformation
        0x00, 0x00,
    ];
    const SENDER_LOCATOR: [u8; 60] = [
        0x00, 0x02, 0x00, 0x3C, 0x64, 0xAF, 0x00, 0x07, //
        0x80, 0x01, 0xFF, 0xFF, 0x00, 0x00, 0x76, 0x8F, // senderCallsign
        0x80, 0x05, 0x00, 0x04, 0x00, 0x00, 0x76, 0x8F, // frequency
        0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x76, 0x8F, // sNR
        0x80, 0x0A, 0xFF, 0xFF, 0x00, 0x00, 0x76, 0x8F, // mode
        0x80, 0x03, 0xFF, 0xFF, 0x00, 0x00, 0x76, 0x8F, // senderLocator
        0x80, 0x0B, 0x00, 0x01, 0x00, 0x00, 0x76, 0x8F, // informationSource
        0x00, 0x96, 0x00, 0x04, // flowStartSeconds
    ];
    const SENDER: [u8; 52] = [
        0x00, 0x02, 0x00, 0x2E, 0x62, 0xA7, 0x00, 0x06, //
        0x80, 0x01, 0xFF, 0xFF, 0x00, 0x00, 0x76, 0x8F, //
        0x80, 0x05, 0x00, 0x04, 0x00, 0x00, 0x76, 0x8F, //
        0x80, 0x06, 0x00, 0x01, 0x00, 0x00, 0x76, 0x8F, //
        0x80, 0x0A, 0xFF, 0xFF, 0x00, 0x00, 0x76, 0x8F, //
        0x80, 0x0B, 0x00, 0x01, 0x00, 0x00, 0x76, 0x8F, //
        0x00, 0x96, 0x00, 0x04,
    ];
    let mut n = 0;
    for p in [&RECEIVER[..], &SENDER_LOCATOR[..], &SENDER[..]] {
        b[n..n + p.len()].copy_from_slice(p);
        n += p.len();
    }
    n
}

#[cfg(test)]
mod tests {
    //! The skimmer's tests/test_pskreporter.cpp, ported: the packets are the skimmer's, byte for byte (only the packet
    //! ID, random per run, not compared).
    use super::*;
    use crate::report::psk_golden::*;

    const T0: i64 = 1791150000;

    fn options() -> Options {
        Options::new("MM3NDH", "IO86ha", "UberSDR Skimmer", "Mini-Whip")
    }

    fn cw(call: &str, locator: &str, snr: i32, hz: u64, at: i64) -> Report {
        Report { call: call.into(), locator: locator.into(), snr, freq_hz: hz, at, mode: "CW".into() }
    }

    fn be32(p: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]])
    }

    /// Every packet the queue gives, each stamped with the golden one's time, checked against it.
    fn drain_and_check(r: &Reporter, golden: &[&[u8]]) {
        let mut i = 0;
        loop {
            let now = if i < golden.len() { be32(golden[i], 4) as i64 } else { T0 + 60 };
            let (p, _) = r.make_packet(now);
            if p.is_empty() {
                break;
            }
            assert!(i < golden.len());
            assert_eq!(p.len(), golden[i].len(), "packet {i}");
            assert_eq!(p[..12], golden[i][..12], "packet {i}'s header");
            assert_eq!(p[16..], golden[i][16..], "packet {i}'s sets");
            i += 1;
        }
        assert_eq!(i, golden.len());
    }

    #[test]
    fn packets_are_the_skimmers_byte_for_byte() {
        let r = Reporter::new(options());
        // Two spots, and the templates.
        r.submit(&cw("DL1ABC", "", 17, 14025300, T0));
        r.submit(&cw("K1TTT", "", -3, 7012100, T0));
        drain_and_check(&r, GOLDEN_TWO);

        // A repeat on the same band is dropped; the same call on another band is not; a locator goes in its own
        // template; one given later fills the queued spot's.
        r.submit(&cw("DL1ABC", "", 20, 14031000, T0));
        r.submit(&cw("DL1ABC", "", 9, 21025000, T0));
        r.submit(&cw("G4XYZ", "IO91vl", 5, 3525000, T0));
        r.submit(&cw("JA1ZZZ", "", 11, 10115000, T0));
        r.submit(&cw("JA1ZZZ", "PM95", 14, 10116000, T0 + 10));
        drain_and_check(&r, GOLDEN_MIXED);

        // More than a packet holds: split as the skimmer splits them, the templates in the first four packets only.
        for i in 0..120u64 {
            let call = format!("W{}AB{}", i % 10, (b'A' + (i / 10) as u8) as char);
            r.submit(&cw(&call, "", (i % 40) as i32 - 10, 28000000 + i * 500, T0));
        }
        drain_and_check(&r, GOLDEN_MANY);

        let s = r.stats();
        assert_eq!(s.packets, 5);
        assert_eq!(s.sent, 2 + 3 + 120);
        assert_eq!(s.duplicates, 1);
        assert_eq!(s.merged, 1);
        assert_eq!(s.queued, 0);
    }

    #[test]
    fn the_packet_id_stays_the_sequence_counts_packets() {
        let r = Reporter::new(options());
        let mut sent = vec![];
        for i in 0..3 {
            r.submit(&cw(&format!("DL{i}ABC"), "", 10, 14025000, T0));
            sent.push(r.make_packet(T0 + i).0);
            assert!(!sent.last().unwrap().is_empty());
            assert_eq!(be32(sent.last().unwrap(), 8), i as u32);
        }
        assert_eq!(be32(&sent[0], 12), be32(&sent[1], 12));
        assert_eq!(be32(&sent[1], 12), be32(&sent[2], 12));
    }

    #[test]
    fn a_call_is_reported_again_after_120_s() {
        let r = Reporter::new(options());
        r.submit(&cw("DL1ABC", "", 10, 14025000, T0));
        assert!(!r.make_packet(T0).0.is_empty());
        r.submit(&cw("DL1ABC", "", 10, 14025000, T0));
        assert!(r.make_packet(T0 + 120).0.is_empty());
        r.submit(&cw("DL1ABC", "", 10, 14025000, T0));
        let (p, n) = r.make_packet(T0 + 121);
        assert!(!p.is_empty());
        assert_eq!(n.len(), 1);
    }

    #[test]
    fn modes_are_reported_apart() {
        let r = Reporter::new(options());
        // The same call on the same band in both modes: each reported once.
        r.submit(&cw("DL1ABC", "", 10, 14025000, T0));
        let mut ft8 = cw("DL1ABC", "", 22, 14074000, T0);
        ft8.mode = "FT8".into();
        r.submit(&ft8);
        r.submit(&ft8);
        let (p, n) = r.make_packet(T0);
        assert_eq!(n.len(), 2);
        assert!(p.windows(3).any(|w| w == b"FT8"));
        assert!(p.windows(3).any(|w| w == b"\x02CW"), "as the skimmer's: length, then the mode");
    }

    #[test]
    fn spots_with_no_call_are_not_queued() {
        let r = Reporter::new(options());
        assert!(r.submit(&cw("", "", 10, 14025000, T0)));
        assert_eq!(r.stats().queued, 0);
        assert!(r.make_packet(T0).0.is_empty());
    }

    #[test]
    fn spots_dropped_with_the_queue_full_are_counted() {
        let r = Reporter::new(options());
        let mut queued = 0;
        for i in 0..MAX_QUEUE {
            queued += r.submit(&cw(&format!("K1{i}"), "", 10, 14025000, T0)) as usize;
        }
        assert_eq!(queued, MAX_QUEUE);
        assert!(!r.submit(&cw("K1X", "", 10, 14025000, T0)));
        assert_eq!(r.stats().queue_full, 1);
    }

    #[test]
    fn bands_and_locators_as_the_skimmer_judges_them() {
        assert!(same_band(14000000, 14350000));
        assert!(!same_band(14999999, 15000000));
        assert!(!same_band(7025000, 14025000));
        // Below 1 MHz, 100 kHz.
        assert!(same_band(475000, 479000));
        assert!(!same_band(137000, 475000));

        assert!(valid_locator("IO86"));
        assert!(valid_locator("IO86ha"));
        assert!(valid_locator("io86HA"));
        assert!(valid_locator("IO86ha12"));
        assert!(!valid_locator("IO8"));
        assert!(!valid_locator("SO86"));
        assert!(!valid_locator("IO86hy"));
        assert!(!valid_locator("IO86ha1"));
        assert!(!valid_locator("RR73"));
    }

    #[test]
    fn a_packet_holds_at_most_what_the_skimmers_does() {
        let r = Reporter::new(options());
        for i in 0..400u64 {
            r.submit(&cw(&format!("K{i}XX"), "", 0, 7000000 + i * 100, T0));
        }
        let mut total = 0;
        for _ in 0..100 {
            let (p, n) = r.make_packet(T0);
            if p.is_empty() {
                break;
            }
            assert!(p.len() <= MAX_UDP_PAYLOAD);
            assert_eq!(p.len() % 4, 0);
            assert_eq!((p[2] as usize) << 8 | p[3] as usize, p.len());
            total += n.len();
        }
        assert_eq!(total, 400);
    }

    /// Sent through a socket: a local listener gets the packet the queue made.
    #[test]
    fn a_running_reporter_sends_to_its_server() {
        let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut o = options();
        o.host = "127.0.0.1".into();
        o.port = listener.local_addr().unwrap().port();
        let s = Reporter::new(o).shared.clone();
        s.submit(&cw("DL1ABC", "", 17, 14025300, T0));
        let sock = s.connect().unwrap();
        let (p, _) = s.make_packet(T0);
        sock.send(&p).unwrap();
        let mut buf = [0u8; 2048];
        listener.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let n = listener.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], &p[..]);
    }
}
