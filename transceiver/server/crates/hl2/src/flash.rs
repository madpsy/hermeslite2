//! Gateware update over the network: the repository's `hl2tool flash` (src/hl2tool.cpp), ported step for step: the
//! same packets, checks, timeouts and restart detection, with no retry where the tool has none.
//!
//! From the Hermes-Lite2 gateware (dsopenhpsdr1.v, usopenhpsdr1.v, asmi_interface.v, remote_update.v), UDP port
//! 1024, the radio not streaming:
//!   erase:   EF FE 03 02 + 56 x 00               -> reply type 0x03 when the erase is complete
//!   program: EF FE 03 01 <u32 BE block count> <256 data bytes>
//!                                                -> reply type 0x04 after each block
//! After the last block the FPGA reloads itself from flash (the application image at 0x100000). The factory image
//! at 0x000000 is never touched: the HL2 falls back to it if the application image is bad, or if both CW jack
//! contacts are grounded at power-up.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

pub const PORT_MAIN: u16 = 1024;
pub const REPLY_LEN: usize = 60;
pub const TYPE_IDLE: u8 = 0x02;
/// Streaming; during an update, "erase complete".
pub const TYPE_RUNNING: u8 = 0x03;
pub const TYPE_SEND_MORE: u8 = 0x04;
pub const RADIO_ID_HERMES_LITE: u8 = 0x06;
/// The update region is 0x100000-0x1FFFFF of the configuration flash (asmi_interface.v).
pub const MAX_IMAGE: usize = 0x100000;
pub const BLOCK: usize = 256;

pub const DISCOVER_ATTEMPTS: usize = 3;
pub const DISCOVER_WAIT: Duration = Duration::from_millis(1000);
pub const ERASE_WAIT: Duration = Duration::from_secs(30);
pub const BLOCK_WAIT: Duration = Duration::from_secs(10);
/// While it erases, how often the replies are claimed back (`claim_packet`).
pub const CLAIM_EVERY: Duration = Duration::from_millis(20);
/// A block's acknowledgement: waited for this long, then again after a claim, then taken as gone astray.
pub const ACK_WAIT: Duration = Duration::from_millis(250);
/// More acknowledgements than this gone astray: the radio isn't taking blocks, it stops.
pub const MAX_ASTRAY: u32 = 32;
pub const DOWN_TIMEOUT: Duration = Duration::from_secs(20);
pub const UP_TIMEOUT: Duration = Duration::from_secs(60);
const WINDOW: Duration = Duration::from_millis(300);
/// Windows of silence that mean the radio went down (~1 s; a restart measured ~6 s).
const SILENT_WINDOWS: u32 = 3;

pub const FACTORY_HINT: &str = "If it doesn't come back, power it up with both CW key contacts (tip and ring) grounded, like holding \
     both paddles: that starts the factory gateware and ignores the EEPROM IP/MAC settings. Then scan for it and flash again.";

/// A reply (60 bytes): a discovery reply, "erase complete" or "send more".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    pub from: Ipv4Addr,
    pub port: u16,
    pub kind: u8,
    pub mac: [u8; 6],
    pub gateware_major: u8,
    pub gateware_minor: u8,
    pub radio_id: u8,
    pub board_id: u8,
    pub receivers: u8,
    pub caps: u8,
    /// A command reply's data word (what an I2C read gave).
    pub response: u32,
}

/// hl2tool's `parse_reply`: types 2, 3 and 4 only.
pub fn parse(b: &[u8], from: SocketAddrV4) -> Option<Heard> {
    if b.len() < REPLY_LEN || b[0] != 0xef || b[1] != 0xfe {
        return None;
    }
    let kind = b[2];
    if kind != TYPE_IDLE && kind != TYPE_RUNNING && kind != TYPE_SEND_MORE {
        return None;
    }
    let mut mac = [0u8; 6];
    mac.copy_from_slice(&b[3..9]);
    Some(Heard {
        from: *from.ip(),
        port: from.port(),
        kind,
        mac,
        gateware_major: b[0x09],
        radio_id: b[0x0a],
        receivers: b[0x13],
        board_id: b[0x14] & 0x3f,
        gateware_minor: b[0x15],
        caps: b[0x16],
        response: u32::from_be_bytes([b[0x17], b[0x18], b[0x19], b[0x1a]]),
    })
}

pub fn discovery_packet() -> [u8; REPLY_LEN] {
    let mut p = [0u8; REPLY_LEN];
    p[..3].copy_from_slice(&[0xef, 0xfe, 0x02]);
    p
}

/// 60 zero bytes to port 1024. An HL2 that isn't streaming sends its replies to whoever sent it the last datagram on
/// that port (network.v, from the UDP header alone), so another host's discovery during an update takes the erase's
/// reply and the blocks' acknowledgements away; this takes them back. The gateware's parser ignores it (no EF FE).
pub fn claim_packet() -> [u8; REPLY_LEN] {
    [0u8; REPLY_LEN]
}

pub fn erase_packet() -> [u8; REPLY_LEN] {
    let mut p = [0u8; REPLY_LEN];
    p[..4].copy_from_slice(&[0xef, 0xfe, 0x03, 0x02]);
    p
}

pub fn blocks(len: usize) -> usize {
    len.div_ceil(BLOCK)
}

/// Block `b` of `image`: the header with the total block count (big-endian), the data, the last block padded with
/// 0xFF.
pub fn program_packet(image: &[u8], b: usize) -> [u8; 8 + BLOCK] {
    let n_blocks = blocks(image.len()) as u32;
    let mut p = [0xffu8; 8 + BLOCK];
    p[..4].copy_from_slice(&[0xef, 0xfe, 0x03, 0x01]);
    p[4..8].copy_from_slice(&n_blocks.to_be_bytes());
    let off = b * BLOCK;
    let n = BLOCK.min(image.len() - off);
    p[8..8 + n].copy_from_slice(&image[off..off + n]);
    p
}

/// hl2tool's `read_rbf` checks: at most the update area, and a Cyclone IV .rbf's header.
pub fn check_rbf(data: &[u8], name: &str) -> Result<(), String> {
    if data.len() > MAX_IMAGE {
        return Err(format!("{name} is {} bytes; the update area holds at most {MAX_IMAGE}.", data.len()));
    }
    let ok = data.len() > 36 && data[..32].iter().all(|&b| b == 0xff) && data[32..36] == [0x6a, 0xf7, 0xf7, 0xf7];
    if !ok {
        return Err(format!("{name} doesn't look like a Cyclone IV .rbf file (unexpected header)."));
    }
    Ok(())
}

/// A file name's last part (either separator: a name from a Windows browser keeps its path).
fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// hl2tool's `check_board`: a name such as hl2b5up_cicrx.rbf or hl2b3to4_main.rbf suits the board.
pub fn check_board(path: &str, board_id: u8) -> Result<(), String> {
    let base = base_name(path).as_bytes();
    let name = base_name(path);
    let digit = |i: usize| i < base.len() && base[i].is_ascii_digit();
    let Some(pos) = name.find("hl2b") else {
        return Err(format!("Can't tell from the file name ({name}) which HL2 board it is for."));
    };
    if pos + 4 >= base.len() || !digit(pos + 4) {
        return Err(format!("Can't tell from the file name ({name}) which HL2 board it is for."));
    }
    let mut i = pos + 4;
    let mut lo: u32 = 0;
    while digit(i) && lo < 1000 {
        lo = lo * 10 + (base[i] - b'0') as u32;
        i += 1;
    }
    let mut hi = lo;
    let at = |s: &[u8]| base.len() >= i + 2 && &base[i..i + 2] == s;
    if at(b"up") {
        hi = 63;
    } else if at(b"to") && i + 2 < base.len() {
        i += 2;
        hi = 0;
        while digit(i) && hi < 1000 {
            hi = hi * 10 + (base[i] - b'0') as u32;
            i += 1;
        }
    }
    let id = board_id as u32;
    if id < lo || id > hi {
        let range = if hi == lo {
            String::new()
        } else if hi == 63 {
            " and up".into()
        } else {
            format!("-{hi}")
        };
        return Err(format!("File {name} is for board {lo}{range}, but this radio reports board id {board_id}."));
    }
    Ok(())
}

/// hl2tool's `release_image_name` for a NAME.rbf: letters, digits, `_`, `-` and `.`, ending .rbf.
pub fn image_name_ok(name: &str) -> bool {
    name.len() > 4
        && name.ends_with(".rbf")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

/// A release's SHA256SUMS entry for `image` ("<64 hex>  <name>", sha256sum or shasum; a `*` marks binary mode).
/// The last entry for it, as hl2tool reads it.
pub fn sums_entry(sums: &str, image: &str) -> Option<String> {
    let mut want = None;
    for line in sums.split('\n') {
        if line.len() < 66 || !line.is_char_boundary(64) {
            continue;
        }
        let name = line[64..].trim_start_matches([' ', '*']).trim_end_matches(['\r', ' ']);
        if name == image {
            want = Some(line[..64].to_string());
        }
    }
    want
}

/// hl2tool's `check_flashable`: idle, a Hermes-Lite, and a file for its board. With `force`, the last two only
/// warn (the warning returned).
pub fn check_flashable(r: &Heard, force: bool, name: &str) -> Result<Option<String>, String> {
    if r.kind == TYPE_RUNNING {
        return Err("The radio is streaming to a program: close it (or release the radio) and try again.".into());
    }
    if r.kind != TYPE_IDLE {
        return Err("Unexpected reply type from the radio.".into());
    }
    let mut warning = None;
    if r.radio_id != RADIO_ID_HERMES_LITE {
        if !force {
            return Err("This radio doesn't identify as a Hermes-Lite.".into());
        }
        warning = Some("This radio doesn't identify as a Hermes-Lite.".to_string());
    }
    if let Err(e) = check_board(name, r.board_id) {
        if !force {
            return Err(e);
        }
        warning = Some(e);
    }
    Ok(warning)
}

/// The network as the flasher uses it: one UDP socket (a test's simulated radio stands in for it, with its own
/// clock).
pub trait Link {
    fn send(&mut self, to: Ipv4Addr, port: u16, p: &[u8]) -> io::Result<()>;
    /// One datagram, waiting at most `wait` (zero: only one already queued).
    fn recv(&mut self, wait: Duration) -> Option<(SocketAddrV4, Vec<u8>)>;
    /// Discard anything already queued (stale or duplicate replies).
    fn drain(&mut self);
    /// Time since the link was made.
    fn now(&self) -> Duration;
}

/// The real socket, bound to any port, broadcast allowed.
pub struct UdpLink {
    sock: UdpSocket,
    t0: Instant,
}

impl UdpLink {
    pub fn new() -> io::Result<UdpLink> {
        let sock = UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))?;
        sock.set_broadcast(true)?;
        Ok(UdpLink { sock, t0: Instant::now() })
    }
}

impl Link for UdpLink {
    fn send(&mut self, to: Ipv4Addr, port: u16, p: &[u8]) -> io::Result<()> {
        let n = self.sock.send_to(p, SocketAddrV4::new(to, port))?;
        if n != p.len() {
            return Err(io::Error::other(format!("sendto {to}:{port}: short write")));
        }
        Ok(())
    }

    fn recv(&mut self, wait: Duration) -> Option<(SocketAddrV4, Vec<u8>)> {
        let end = Instant::now() + wait;
        let mut buf = [0u8; 2048];
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let r = if left.is_zero() {
                let _ = self.sock.set_nonblocking(true);
                let r = self.sock.recv_from(&mut buf);
                let _ = self.sock.set_nonblocking(false);
                r
            } else {
                let _ = self.sock.set_read_timeout(Some(left));
                self.sock.recv_from(&mut buf)
            };
            match r {
                Ok((n, SocketAddr::V4(a))) => return Some((a, buf[..n].to_vec())),
                Ok(_) => {}
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return None,
                // (another error, an ICMP "port unreachable" reported on the socket: as hl2tool, keep waiting)
                Err(_) => {}
            }
            if left.is_zero() {
                return None;
            }
        }
    }

    fn drain(&mut self) {
        let mut buf = [0u8; 2048];
        let _ = self.sock.set_nonblocking(true);
        while self.sock.recv_from(&mut buf).is_ok() {}
        let _ = self.sock.set_nonblocking(false);
    }

    fn now(&self) -> Duration {
        self.t0.elapsed()
    }
}

/// hl2tool's `Udp::recv`: a valid reply, from `from` (if given), source port `port` (if not 0), of type `want` (if
/// not 0); anything else skipped, until `timeout`.
pub fn recv_match<L: Link>(
    link: &mut L,
    from: Option<Ipv4Addr>,
    port: u16,
    want: u8,
    timeout: Duration,
) -> Option<Heard> {
    let deadline = link.now() + timeout;
    loop {
        let now = link.now();
        if now > deadline {
            return None;
        }
        let (a, b) = link.recv(deadline - now)?;
        let Some(r) = parse(&b, a) else { continue };
        if from.is_some_and(|f| f != r.from) || (port != 0 && port != r.port) || (want != 0 && want != r.kind) {
            continue;
        }
        return Some(r);
    }
}

/// hl2tool's `Radio::discover`: three tries, a second each.
pub fn discover<L: Link>(link: &mut L, ip: Ipv4Addr) -> Option<Heard> {
    for _ in 0..DISCOVER_ATTEMPTS {
        link.drain();
        let _ = link.send(ip, PORT_MAIN, &discovery_packet());
        if let Some(r) = recv_match(link, Some(ip), PORT_MAIN, 0, DISCOVER_WAIT) {
            return Some(r);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    Ok,
    NeverWentDown,
    NotBack,
}

/// hl2tool's `wait_for_restart`: first the radio must stop answering at its address (a restart takes it off the
/// network for several seconds), then a reply `matches` accepts must come, unicast to the old address or by
/// broadcast (the address may change). Requiring the silence first means the old gateware can't be mistaken for
/// the new.
pub fn wait_for_restart<L: Link>(
    link: &mut L,
    ip: Ipv4Addr,
    matches: impl Fn(&Heard) -> bool,
    down_timeout: Duration,
    up_timeout: Duration,
) -> (Restart, Option<Heard>) {
    let start = link.now();
    let mut down_at = start;
    let mut down = false;
    let mut silent = 0;
    loop {
        let now = link.now();
        if !down && now - start > down_timeout {
            return (Restart::NeverWentDown, None);
        }
        if down && now - down_at > up_timeout {
            return (Restart::NotBack, None);
        }
        link.drain();
        // (send errors are expected while the radio is off the network, "host is down")
        if link.send(ip, PORT_MAIN, &discovery_packet()).is_ok() && down {
            let _ = link.send(Ipv4Addr::BROADCAST, PORT_MAIN, &discovery_packet());
        }
        let mut heard_old = false;
        let window = link.now() + WINDOW;
        loop {
            let now = link.now();
            if now >= window {
                break;
            }
            let Some(r) = recv_match(link, None, PORT_MAIN, 0, window - now) else { break };
            if r.from == ip {
                heard_old = true;
            }
            // While waiting for a DHCP lease the HL2 answers broadcasts from 0.0.0.0; it isn't usable until it has
            // an address, so keep waiting.
            if down && !r.from.is_unspecified() && matches(&r) {
                return (Restart::Ok, Some(r));
            }
        }
        if !down {
            silent = if heard_old { 0 } else { silent + 1 };
            if silent >= SILENT_WINDOWS {
                down = true;
                down_at = link.now();
            }
        }
    }
}

/// Where an update has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Checking,
    Erasing,
    Programming { done: usize, total: usize },
    Restarting,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Flashed {
    /// The radio before, and as it came back.
    pub before: Heard,
    pub after: Heard,
    /// What `force` let through.
    pub warning: Option<String>,
    pub secs: f64,
    /// Blocks whose acknowledgement never came (gone to another host): programming went on, the radio's own check of
    /// the image decides (a bad one starts the factory gateware).
    pub astray: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlashError {
    pub message: String,
    /// The radio's flash was changed (erased, or partly or wholly programmed).
    pub touched: bool,
}

fn refused(m: impl Into<String>) -> FlashError {
    FlashError { message: m.into(), touched: false }
}

fn failed(m: impl Into<String>) -> FlashError {
    FlashError { message: m.into(), touched: true }
}

/// hl2tool's `flash` (after its confirmation, which the caller has had): the radio at `ip` must be `mac`, idle,
/// a Hermes-Lite, and `name` for its board (`force`: those two only warn); then erase, every block acknowledged
/// (none resent: blocks carry no sequence number, so a resend after a lost acknowledgement would write a block
/// twice), and the restart awaited.
pub fn flash<L: Link>(
    link: &mut L,
    ip: Ipv4Addr,
    mac: [u8; 6],
    image: &[u8],
    name: &str,
    force: bool,
    progress: &mut dyn FnMut(Step),
) -> Result<Flashed, FlashError> {
    progress(Step::Checking);
    check_rbf(image, name).map_err(refused)?;
    let total = blocks(image.len());
    let r = discover(link, ip).ok_or_else(|| {
        refused(format!(
            "No reply from {ip} on UDP port 1024. Is the HL2 powered up and reachable? It also doesn't answer while a program is streaming from it: close that first."
        ))
    })?;
    if r.mac != mac {
        return Err(refused(format!("A different radio is answering at {ip} now. Nothing was changed.")));
    }
    let warning = check_flashable(&r, force, name).map_err(refused)?;

    progress(Step::Erasing);
    link.drain();
    link.send(ip, PORT_MAIN, &erase_packet()).map_err(|e| refused(format!("sending the erase to {ip}: {e}")))?;
    // (claimed back every 20 ms while it erases: another host's discovery would take the reply)
    let until = link.now() + ERASE_WAIT;
    loop {
        if recv_match(link, Some(ip), PORT_MAIN, TYPE_RUNNING, CLAIM_EVERY).is_some() {
            break;
        }
        if link.now() >= until {
            return Err(failed(format!(
                "No erase-complete reply from the radio. Power-cycle it, then flash again; if the update area was erased it will start its factory gateware, which can be flashed too. {FACTORY_HINT}"
            )));
        }
        let _ = link.send(ip, PORT_MAIN, &claim_packet());
    }

    let t0 = link.now();
    let mut astray = 0u32;
    progress(Step::Programming { done: 0, total });
    for b in 0..total {
        let pkt = program_packet(image, b);
        link.drain();
        // (no resend: blocks carry no number, the radio writes each where the last one ended. An acknowledgement that
        // doesn't come, after a claim, went to another host: the block was taken, so the next one goes)
        let why = match link.send(ip, PORT_MAIN, &pkt) {
            Err(e) => Some(e.to_string()),
            Ok(()) if recv_match(link, Some(ip), PORT_MAIN, TYPE_SEND_MORE, ACK_WAIT).is_some() => None,
            Ok(()) => {
                let _ = link.send(ip, PORT_MAIN, &claim_packet());
                if recv_match(link, Some(ip), PORT_MAIN, TYPE_SEND_MORE, ACK_WAIT).is_some() {
                    None
                } else {
                    astray += 1;
                    (astray > MAX_ASTRAY).then(|| format!("no acknowledgement for {astray} blocks"))
                }
            }
        };
        if let Some(why) = why {
            return Err(failed(format!(
                "Programming stopped at block {}/{total} ({why}). The radio is now waiting for the rest of the image and won't accept a new update. \
                 Power-cycle it: the incomplete image fails its check and the HL2 starts its factory gateware. Then flash again. {FACTORY_HINT}",
                b + 1
            )));
        }
        if b % 16 == 0 || b + 1 == total {
            progress(Step::Programming { done: b + 1, total });
        }
    }
    let secs = (link.now() - t0).as_secs_f64();

    progress(Step::Restarting);
    match wait_for_restart(link, ip, |x| x.mac == mac, DOWN_TIMEOUT, UP_TIMEOUT) {
        (Restart::Ok, Some(after)) => Ok(Flashed { before: r, after, warning, secs, astray }),
        (Restart::NeverWentDown, _) => {
            Err(failed("The radio is still running the old gateware. Power-cycle it to start the new one."))
        }
        _ => Err(failed(format!(
            "The radio restarted but hasn't answered within a minute. Wait a little, then scan. If the new image were bad the HL2 would start its factory gateware. {FACTORY_HINT}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const IP: Ipv4Addr = Ipv4Addr::new(192, 168, 9, 67);
    const MAC: [u8; 6] = [0x00, 0x1c, 0xc0, 0xa2, 0x3f, 0x15];
    const MS: Duration = Duration::from_millis(1);

    fn image(len: usize) -> Vec<u8> {
        let mut v: Vec<u8> = (0..len).map(|i| (i * 7 + 3) as u8).collect();
        v[..32].fill(0xff);
        v[32..36].copy_from_slice(&[0x6a, 0xf7, 0xf7, 0xf7]);
        v
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Phase {
        Up,
        Erasing,
        Programming,
        /// Off the network until then.
        Down(Duration),
    }

    /// A Hermes-Lite as its gateware behaves in an update, on a virtual clock; with faults to inject.
    struct Sim {
        now: Duration,
        queue: VecDeque<(Duration, SocketAddrV4, Vec<u8>)>,
        phase: Phase,
        ip: Ipv4Addr,
        streaming: bool,
        radio_id: u8,
        board: u8,
        mac: [u8; 6],
        minor: u8,
        flash: Vec<u8>,
        expected: u32,
        written: u32,
        /// Everything sent to it.
        sent: Vec<(Ipv4Addr, u16, Vec<u8>)>,
        // faults and timings
        erase_time: Duration,
        erase_never: bool,
        drop_acks: Vec<u32>,
        /// When another host's datagram reaches it (its replies go there until one of ours arrives).
        strays: Vec<Duration>,
        /// When ours did.
        claims: Vec<Duration>,
        lose_discoveries: usize,
        /// After the last block: keeps answering this long, then is off the network this long (None: never restarts).
        restart: Option<(Duration, Duration)>,
        never_back: bool,
        new_ip: Option<Ipv4Addr>,
        dhcp_first: bool,
        /// After the last block: when it goes down, and when it is back.
        restart_at: Option<(Duration, Duration)>,
    }

    impl Sim {
        fn new() -> Sim {
            Sim {
                now: Duration::ZERO,
                queue: VecDeque::new(),
                phase: Phase::Up,
                ip: IP,
                streaming: false,
                radio_id: 6,
                board: 5,
                mac: MAC,
                minor: 1,
                flash: Vec::new(),
                expected: 0,
                written: 0,
                sent: Vec::new(),
                erase_time: Duration::from_secs(4),
                erase_never: false,
                drop_acks: Vec::new(),
                strays: Vec::new(),
                claims: Vec::new(),
                lose_discoveries: 0,
                restart: Some((Duration::from_millis(200), Duration::from_secs(6))),
                never_back: false,
                new_ip: None,
                dhcp_first: false,
                restart_at: None,
            }
        }

        fn reply(&self, kind: u8, from: Ipv4Addr) -> Vec<u8> {
            let mut r = vec![0u8; REPLY_LEN];
            r[..3].copy_from_slice(&[0xef, 0xfe, kind]);
            r[3..9].copy_from_slice(&self.mac);
            r[0x09] = 74;
            r[0x0a] = self.radio_id;
            r[0x13] = 10;
            r[0x14] = self.board;
            r[0x15] = self.minor;
            let _ = from;
            r
        }

        fn push(&mut self, at: Duration, from: Ipv4Addr, b: Vec<u8>) {
            self.queue.push_back((at, SocketAddrV4::new(from, PORT_MAIN), b));
            self.queue.make_contiguous().sort_by_key(|q| q.0);
        }

        fn up(&mut self) -> bool {
            if let Phase::Down(until) = self.phase {
                if self.never_back || self.now < until {
                    return false;
                }
                self.phase = Phase::Up;
                if let Some(ip) = self.new_ip {
                    self.ip = ip;
                }
            }
            true
        }

        fn programs(&self) -> Vec<&Vec<u8>> {
            self.sent.iter().filter(|s| s.2.len() == 8 + BLOCK).map(|s| &s.2).collect()
        }

        fn erases(&self) -> usize {
            self.sent.iter().filter(|s| s.2[..4] == [0xef, 0xfe, 0x03, 0x02]).count()
        }
    }

    impl Link for Sim {
        fn send(&mut self, to: Ipv4Addr, port: u16, p: &[u8]) -> io::Result<()> {
            self.sent.push((to, port, p.to_vec()));
            if !self.up() {
                return Err(io::Error::other("host is down"));
            }
            let me = to == self.ip || to == Ipv4Addr::BROADCAST;
            if me && port == PORT_MAIN {
                self.claims.push(self.now);
            }
            if !me || port != PORT_MAIN || p.len() < 4 || p[..2] != [0xef, 0xfe] {
                return Ok(());
            }
            let now = self.now;
            match (p[2], p[3], self.phase) {
                (0x02, _, Phase::Up) if p.len() == REPLY_LEN => {
                    if self.lose_discoveries > 0 {
                        self.lose_discoveries -= 1;
                        return Ok(());
                    }
                    let kind = if self.streaming { TYPE_RUNNING } else { TYPE_IDLE };
                    if self.dhcp_first && to == Ipv4Addr::BROADCAST && self.minor == 2 {
                        self.dhcp_first = false;
                        let r = self.reply(kind, Ipv4Addr::UNSPECIFIED);
                        self.push(now + MS, Ipv4Addr::UNSPECIFIED, r);
                        return Ok(());
                    }
                    let (r, ip) = (self.reply(kind, self.ip), self.ip);
                    self.push(now + MS, ip, r);
                }
                (0x03, 0x02, Phase::Up) if !self.streaming => {
                    self.phase = Phase::Erasing;
                    self.flash = vec![0xff; MAX_IMAGE];
                    if !self.erase_never {
                        let (r, ip, t) = (self.reply(TYPE_RUNNING, self.ip), self.ip, self.erase_time);
                        self.push(now + t, ip, r);
                    }
                }
                (0x03, 0x01, Phase::Erasing | Phase::Programming) if p.len() == 8 + BLOCK => {
                    self.phase = Phase::Programming;
                    let n = u32::from_be_bytes([p[4], p[5], p[6], p[7]]);
                    self.expected = n;
                    let off = self.written as usize * BLOCK;
                    self.flash[off..off + BLOCK].copy_from_slice(&p[8..]);
                    self.written += 1;
                    if !self.drop_acks.contains(&(self.written - 1)) {
                        let (r, ip) = (self.reply(TYPE_SEND_MORE, self.ip), self.ip);
                        self.push(now + 2 * MS, ip, r);
                    }
                    if self.written == n {
                        match self.restart {
                            Some((answer, off)) => {
                                // (it answers a little longer as the old gateware, then reloads)
                                self.phase = Phase::Up;
                                let at = now + answer;
                                self.restart_at = Some((at, at + off));
                            }
                            None => self.phase = Phase::Up,
                        }
                    }
                }
                _ => {}
            }
            Ok(())
        }

        fn recv(&mut self, wait: Duration) -> Option<(SocketAddrV4, Vec<u8>)> {
            self.tick();
            let end = self.now + wait;
            while let Some(i) = self.queue.iter().position(|q| q.0 <= end) {
                let (at, a, b) = self.queue.remove(i).unwrap();
                self.now = self.now.max(at);
                self.tick();
                // (gone to another host: the last datagram to reach it before this reply wasn't ours)
                let ours = self.claims.iter().filter(|c| **c <= at).max();
                if self.strays.iter().any(|s| *s <= at && ours.is_none_or(|c| s > c)) {
                    continue;
                }
                return Some((a, b));
            }
            self.now = end;
            self.tick();
            None
        }

        fn drain(&mut self) {
            let now = self.now;
            self.queue.retain(|q| q.0 > now);
        }

        fn now(&self) -> Duration {
            self.now
        }
    }

    // (restart scheduling kept on the sim: going down drops what's queued, as the network would)
    impl Sim {
        fn tick(&mut self) {
            if let Some((down, up)) = self.restart_at
                && self.now >= down
            {
                self.restart_at = None;
                self.phase = Phase::Down(up);
                // (the new gateware's version, once it's back)
                self.minor = 2;
                self.queue.clear();
            }
        }
    }

    fn run(sim: &mut Sim, img: &[u8], name: &str, force: bool) -> (Result<Flashed, FlashError>, Vec<Step>) {
        let mut steps = Vec::new();
        let r = flash(sim, IP, MAC, img, name, force, &mut |s| steps.push(s));
        (r, steps)
    }

    #[test]
    fn packets_are_hl2tools() {
        let d = discovery_packet();
        assert_eq!(d.len(), 60);
        assert_eq!(&d[..3], &[0xef, 0xfe, 0x02]);
        assert!(d[3..].iter().all(|&b| b == 0));
        let e = erase_packet();
        assert_eq!(e.len(), 60);
        assert_eq!(&e[..4], &[0xef, 0xfe, 0x03, 0x02]);
        assert!(e[4..].iter().all(|&b| b == 0));
        // 600 bytes: 3 blocks, the last 88 bytes and 168 of padding.
        let img = image(600);
        assert_eq!(blocks(600), 3);
        assert_eq!(blocks(512), 2);
        assert_eq!(blocks(513), 3);
        for b in 0..3 {
            let p = program_packet(&img, b);
            assert_eq!(p.len(), 264);
            assert_eq!(&p[..8], &[0xef, 0xfe, 0x03, 0x01, 0, 0, 0, 3]);
            let n = 256.min(600 - b * 256);
            assert_eq!(&p[8..8 + n], &img[b * 256..b * 256 + n]);
            assert!(p[8 + n..].iter().all(|&x| x == 0xff));
        }
        assert_eq!(&program_packet(&image(0x100000), 0)[4..8], &[0, 0, 0x10, 0]);
    }

    #[test]
    fn replies_parse_as_hl2tool_does() {
        let from = SocketAddrV4::new(IP, 1024);
        let mut b = [0u8; 60];
        b[..3].copy_from_slice(&[0xef, 0xfe, 0x04]);
        b[3..9].copy_from_slice(&MAC);
        (b[0x09], b[0x0a], b[0x13], b[0x14], b[0x15], b[0x16]) = (74, 6, 10, 0xc5, 201, 1);
        let r = parse(&b, from).unwrap();
        assert_eq!(
            (r.kind, r.mac, r.gateware_major, r.radio_id, r.receivers, r.board_id, r.gateware_minor, r.caps),
            (4, MAC, 74, 6, 10, 5, 201, 1)
        );
        b[2] = 5;
        assert!(parse(&b, from).is_none());
        b[2] = 2;
        assert!(parse(&b[..59], from).is_none());
        b[1] = 0xff;
        assert!(parse(&b, from).is_none());
    }

    #[test]
    fn an_rbf_is_checked() {
        assert!(check_rbf(&image(600), "x.rbf").is_ok());
        assert!(check_rbf(&image(MAX_IMAGE), "x.rbf").is_ok());
        assert!(check_rbf(&image(MAX_IMAGE + 1), "x.rbf").unwrap_err().contains("holds at most 1048576"));
        assert!(check_rbf(&image(36), "x.rbf").is_err());
        assert!(check_rbf(&[], "x.rbf").is_err());
        let mut bad = image(600);
        bad[5] = 0;
        assert!(check_rbf(&bad, "x.rbf").unwrap_err().contains("unexpected header"));
        let mut bad = image(600);
        bad[35] = 0;
        assert!(check_rbf(&bad, "x.rbf").is_err());
    }

    #[test]
    fn a_file_name_names_its_boards() {
        let ok = |n: &str, b: u8| check_board(n, b).is_ok();
        assert!(ok("hl2b5up_ko.rbf", 5) && ok("hl2b5up_ko.rbf", 63) && !ok("hl2b5up_ko.rbf", 4));
        assert!(
            ok("hl2b3to4_main.rbf", 3)
                && ok("hl2b3to4_main.rbf", 4)
                && !ok("hl2b3to4_main.rbf", 5)
                && !ok("hl2b3to4_main.rbf", 2)
        );
        assert!(ok("hl2b5_main.rbf", 5) && !ok("hl2b5_main.rbf", 6));
        assert!(ok("dir/sub/hl2b5up_cicrx-883a338.rbf", 5) && ok("C:\\Users\\x\\hl2b5up_kotx.rbf", 5));
        assert!(ok("my-hl2b5up.rbf", 5));
        // (as hl2tool: "to" with no number after it is board lo to 0)
        assert!(!ok("hl2b3to_x.rbf", 3));
        // ("to" at the very end isn't a range, as hl2tool reads it)
        assert!(ok("hl2b3to", 3) && !ok("hl2b3to", 4) && ok("hl2b3", 3));
        for n in ["hermeslite.rbf", "hl2b.rbf", "hl2b", "hl2bx5up.rbf"] {
            assert!(check_board(n, 5).unwrap_err().contains("Can't tell from the file name"), "{n}");
        }
        assert_eq!(
            check_board("hl2b5up_ko.rbf", 4).unwrap_err(),
            "File hl2b5up_ko.rbf is for board 5 and up, but this radio reports board id 4."
        );
        assert_eq!(
            check_board("hl2b3to4_main.rbf", 5).unwrap_err(),
            "File hl2b3to4_main.rbf is for board 3-4, but this radio reports board id 5."
        );
        assert_eq!(
            check_board("hl2b5_main.rbf", 6).unwrap_err(),
            "File hl2b5_main.rbf is for board 5, but this radio reports board id 6."
        );
        // A huge number stops at 1000 or more, as hl2tool's loop does.
        assert!(!ok("hl2b99999up.rbf", 5));
    }

    #[test]
    fn image_names_and_sums() {
        assert!(image_name_ok("hl2b5up_kotx.rbf") && image_name_ok("a-b.c.rbf"));
        assert!(
            !image_name_ok(".rbf")
                && !image_name_ok("x.bin")
                && !image_name_ok("../x.rbf")
                && !image_name_ok("a b.rbf")
                && !image_name_ok("a/b.rbf")
        );
        let h1 = "a".repeat(64);
        let h2 = "b".repeat(64);
        let h3 = "c".repeat(64);
        let sums = format!("{h1}  hl2b5up_ko.rbf\r\n{h2} *hl2b5up_kotx.rbf \n{h3}  hl2b5up_kotx.rbf.sig\nshort line\n");
        assert_eq!(sums_entry(&sums, "hl2b5up_ko.rbf"), Some(h1.clone()));
        assert_eq!(sums_entry(&sums, "hl2b5up_kotx.rbf"), Some(h2.clone()));
        assert_eq!(sums_entry(&sums, "hl2b5up_cicrx.rbf"), None);
        // The last entry wins.
        assert_eq!(sums_entry(&format!("{h1}  x.rbf\n{h2}  x.rbf\n"), "x.rbf"), Some(h2));
        assert_eq!(sums_entry("é".repeat(40).as_str(), "x.rbf"), None);
    }

    #[test]
    fn flashes_every_block_and_waits_for_the_new_gateware() {
        let img = image(1000);
        let mut sim = Sim::new();
        let (r, steps) = run(&mut sim, &img, "hl2b5up_kotx.rbf", false);
        let f = r.unwrap();
        assert_eq!((f.before.gateware_minor, f.after.gateware_minor, f.after.from, f.warning), (1, 2, IP, None));
        assert_eq!(sim.erases(), 1);
        let progs = sim.programs();
        assert_eq!(progs.len(), 4);
        for (b, p) in progs.iter().enumerate() {
            assert_eq!(p.as_slice(), &program_packet(&img, b)[..]);
        }
        let mut want = img.clone();
        want.resize(1024, 0xff);
        assert_eq!(&sim.flash[..1024], &want[..]);
        assert!(sim.flash[1024..].iter().all(|&b| b == 0xff));
        assert_eq!(steps.first(), Some(&Step::Checking));
        assert!(steps.contains(&Step::Erasing) && steps.contains(&Step::Programming { done: 4, total: 4 }));
        assert_eq!(steps.last(), Some(&Step::Restarting));
        // Every packet went to the radio's port 1024 (broadcast only to find it again).
        assert!(sim.sent.iter().all(|s| s.1 == PORT_MAIN && (s.0 == IP || s.0 == Ipv4Addr::BROADCAST)));
        // The erase came only after a discovery reply said idle.
        let first_erase = sim.sent.iter().position(|s| s.2[..4] == [0xef, 0xfe, 0x03, 0x02]).unwrap();
        assert!(sim.sent[..first_erase].iter().all(|s| s.2 == discovery_packet()));
    }

    #[test]
    fn a_full_size_image() {
        let img = image(MAX_IMAGE);
        let mut sim = Sim::new();
        let (r, _) = run(&mut sim, &img, "hl2b5up_ko.rbf", false);
        assert!(r.is_ok());
        assert_eq!(sim.programs().len(), 4096);
        assert_eq!(sim.flash, img);
    }

    #[test]
    fn refusals_change_nothing() {
        let img = image(600);
        let cases: Vec<(Box<dyn Fn(&mut Sim)>, &str, &str)> = vec![
            (Box::new(|s| s.streaming = true), "hl2b5up_ko.rbf", "streaming"),
            (Box::new(|s| s.mac[5] = 0x14), "hl2b5up_ko.rbf", "A different radio"),
            (Box::new(|s| s.board = 4), "hl2b5up_ko.rbf", "board id 4"),
            (Box::new(|s| s.radio_id = 1), "hl2b5up_ko.rbf", "doesn't identify as a Hermes-Lite"),
            (Box::new(|s| s.lose_discoveries = 3), "hl2b5up_ko.rbf", "No reply from 192.168.9.67"),
            (Box::new(|_| {}), "hermeslite.rbf", "Can't tell"),
        ];
        for (setup, name, why) in cases {
            let mut sim = Sim::new();
            setup(&mut sim);
            let e = run(&mut sim, &img, name, false).0.unwrap_err();
            assert!(e.message.contains(why) && !e.touched, "{why}: {e:?}");
            assert!(sim.sent.iter().all(|s| s.2 == discovery_packet()), "{why}: only discovery sent");
        }
        // A bad image: nothing sent at all.
        let mut sim = Sim::new();
        let mut bad = img.clone();
        bad[0] = 0;
        assert!(!run(&mut sim, &bad, "hl2b5up_ko.rbf", false).0.unwrap_err().touched);
        assert!(sim.sent.is_empty());
    }

    #[test]
    fn force_flashes_another_board_with_a_warning() {
        let mut sim = Sim::new();
        sim.board = 4;
        let f = run(&mut sim, &image(600), "hl2b5up_ko.rbf", true).0.unwrap();
        assert!(f.warning.unwrap().contains("board id 4"));
        // Streaming is never forced.
        let mut sim = Sim::new();
        sim.streaming = true;
        assert!(run(&mut sim, &image(600), "hl2b5up_ko.rbf", true).0.is_err());
        assert_eq!(sim.erases(), 0);
    }

    #[test]
    fn discovery_is_tried_three_times() {
        let mut sim = Sim::new();
        sim.lose_discoveries = 2;
        assert!(run(&mut sim, &image(600), "hl2b5up_ko.rbf", false).0.is_ok());
        assert_eq!(sim.sent.iter().take(3).filter(|s| s.2 == discovery_packet()).count(), 3);
    }

    #[test]
    fn an_erase_that_never_completes() {
        let mut sim = Sim::new();
        sim.erase_never = true;
        let e = run(&mut sim, &image(600), "hl2b5up_ko.rbf", false).0.unwrap_err();
        assert!(e.touched && e.message.contains("No erase-complete reply") && e.message.contains("Power-cycle"));
        assert!(sim.programs().is_empty());
        assert!(sim.now >= ERASE_WAIT);
        // A slow erase (20 s) is waited for.
        let mut sim = Sim::new();
        sim.erase_time = Duration::from_secs(20);
        assert!(run(&mut sim, &image(600), "hl2b5up_ko.rbf", false).0.is_ok());
    }

    #[test]
    fn a_lost_acknowledgement_goes_on_without_resending() {
        let mut sim = Sim::new();
        sim.drop_acks = vec![2];
        let img = image(256 * 6);
        let f = run(&mut sim, &img, "hl2b5up_ko.rbf", false).0.unwrap();
        assert_eq!(f.astray, 1);
        assert_eq!(sim.programs().len(), 6, "each block once");
        assert_eq!(sim.erases(), 1);
        assert_eq!(&sim.flash[..img.len()], &img[..]);
    }

    #[test]
    fn a_radio_that_stops_acknowledging_stops_it() {
        let mut sim = Sim::new();
        sim.drop_acks = (2..60).collect();
        let e = run(&mut sim, &image(256 * 60), "hl2b5up_ko.rbf", false).0.unwrap_err();
        assert!(
            e.touched && e.message.contains("Programming stopped at block 35/60 (no acknowledgement for 33 blocks)"),
            "{e:?}"
        );
        assert_eq!(sim.programs().len(), 35);
    }

    #[test]
    fn another_hosts_discovery_during_the_erase_doesnt_take_its_reply() {
        // Another host's discovery 1 s into a 4 s erase: without claiming the replies back, the erase's reply
        // would go to it.
        let mut sim = Sim::new();
        sim.strays = vec![Duration::from_secs(1), Duration::from_millis(2500)];
        let img = image(256 * 6);
        let f = run(&mut sim, &img, "hl2b5up_ko.rbf", false).0.unwrap();
        assert_eq!((f.astray, sim.erases()), (0, 1));
        assert_eq!(&sim.flash[..img.len()], &img[..]);
        // (claimed every 20 ms while it erased)
        let claims = sim.sent.iter().filter(|s| s.2 == claim_packet()).count();
        assert!((180..=210).contains(&claims), "{claims}");
    }

    #[test]
    fn another_hosts_discovery_between_a_block_and_its_acknowledgement() {
        // A stray 1 ms after a block arrives (its acknowledgement is due at 2 ms): that one goes astray, the
        // flash goes on and finishes.
        let mut sim = Sim::new();
        // (the third block's send time, in a run with the same timings)
        let mut timing = Sim::new();
        let _ = run(&mut timing, &image(256 * 6), "hl2b5up_ko.rbf", false);
        let third = timing.claims.iter().filter(|c| **c > Duration::from_secs(4)).nth(2).copied().unwrap();
        sim.strays = vec![third + MS];
        let f = run(&mut sim, &image(256 * 6), "hl2b5up_ko.rbf", false).0.unwrap();
        assert_eq!(f.astray, 1);
        assert_eq!(sim.programs().len(), 6);
    }

    #[test]
    fn a_radio_that_never_restarts_or_never_comes_back() {
        let mut sim = Sim::new();
        sim.restart = None;
        let e = run(&mut sim, &image(600), "hl2b5up_ko.rbf", false).0.unwrap_err();
        assert!(e.touched && e.message.contains("still running the old gateware"));
        let mut sim = Sim::new();
        sim.never_back = true;
        let e = run(&mut sim, &image(600), "hl2b5up_ko.rbf", false).0.unwrap_err();
        assert!(e.touched && e.message.contains("hasn't answered within a minute"));
    }

    #[test]
    fn the_old_gateware_answering_after_the_last_block_isnt_the_new() {
        // It answers for 2 s after the last block as the old gateware (minor 1), then is off 6 s and comes back as
        // the new (minor 2): the old one's replies, the same MAC, mustn't end the wait.
        let mut sim = Sim::new();
        sim.restart = Some((Duration::from_secs(2), Duration::from_secs(6)));
        let f = run(&mut sim, &image(600), "hl2b5up_ko.rbf", false).0.unwrap();
        // Back only after being off the network: at least 2 + 6 s after programming.
        assert!(sim.now >= Duration::from_secs(4 + 8), "{:?}", sim.now);
        assert_eq!((f.after.mac, f.after.gateware_minor), (MAC, 2));
    }

    #[test]
    fn it_comes_back_at_a_new_address_after_dhcp() {
        let mut sim = Sim::new();
        sim.new_ip = Some(Ipv4Addr::new(192, 168, 9, 80));
        sim.dhcp_first = true;
        let f = run(&mut sim, &image(600), "hl2b5up_ko.rbf", false).0.unwrap();
        assert_eq!(f.after.from, Ipv4Addr::new(192, 168, 9, 80));
    }
}
