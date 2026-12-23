//! The radio's MAC address, changed over the network: the repository's `hl2tool mac set XX:YY --reboot`
//! (src/hl2tool.cpp), ported step for step.
//!
//! Hermes-Lites often ship with the same MAC address (00:1c:c0:a2:13:dd), so two on one network clash until one is
//! given another. The gateware takes the last two bytes from the MCP4662 EEPROM, read only as it starts:
//!   reg 0x06 config: 0x40 use the alternate MAC (0x80 a static IP, 0x20 DHCP first: left as they are)
//!   reg 0x0c, 0x0d   the last two bytes
//! They are read and written with I2C commands on UDP port 1025; every write is read back before the restart.
//!
//! Unlike the tool, a radio whose gateware can't answer the reads is refused: what was stored couldn't be checked.

use crate::flash::{self, Heard, Link, Restart, TYPE_IDLE, TYPE_RUNNING};
use crate::proto;
use std::net::Ipv4Addr;
use std::time::Duration;

/// A Hermes-Lite's first four bytes: the gateware's, never changed.
pub const PREFIX: [u8; 4] = [0x00, 0x1c, 0xc0, 0xa2];
/// The last two as shipped (the second with some I/O boards; hermeslite_core.v).
pub const SHIPPED: [[u8; 2]; 2] = [[0x13, 0xdd], [0x13, 0xdf]];

const CMD_I2C2: u8 = 0x3d;
const CMD_RESET: u8 = 0x3a;
const REG_CONFIG: u8 = 0x06;
const REG_MAC_HI: u8 = 0x0c;
const REG_MAC_LO: u8 = 0x0d;
const CFG_ALT_MAC: u8 = 0x40;

const COMMAND_TRIES: usize = 4;
const COMMAND_WAIT: Duration = Duration::from_millis(600);
/// The first read, which finds out whether this gateware answers them.
const PROBE_TRIES: usize = 3;
const PROBE_WAIT: Duration = Duration::from_millis(400);
/// The EEPROM's write cycle is up to 10 ms, and its acknowledgement doesn't wait for it.
const WRITE_SETTLE: Duration = Duration::from_millis(50);
pub const DOWN_TIMEOUT: Duration = Duration::from_secs(10);
pub const UP_TIMEOUT: Duration = Duration::from_secs(45);

/// The whole address for a last two bytes.
pub fn mac_of(tail: [u8; 2]) -> [u8; 6] {
    [PREFIX[0], PREFIX[1], PREFIX[2], PREFIX[3], tail[0], tail[1]]
}

/// An address as they ship: the one that clashes.
pub fn is_shipped(mac: &[u8; 6]) -> bool {
    SHIPPED.iter().any(|t| *mac == mac_of(*t))
}

/// hl2tool's `parse_mac_tail`: "xx:yy", or all of "00:1c:c0:a2:xx:yy" (`:` or `-` between).
pub fn parse_tail(s: &str) -> Result<[u8; 2], String> {
    let bad = || format!("\"{s}\" isn't a MAC address: use xx:yy or 00:1c:c0:a2:xx:yy.");
    let mut v = Vec::new();
    for p in s.trim().split([':', '-']) {
        if p.is_empty() || p.len() > 2 || !p.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        v.push(u8::from_str_radix(p, 16).map_err(|_| bad())?);
    }
    match v[..] {
        [a, b] => Ok([a, b]),
        [p0, p1, p2, p3, a, b] if [p0, p1, p2, p3] == PREFIX => Ok([a, b]),
        [_, _, _, _, _, _] => Err(
            "Only the last two bytes of a Hermes-Lite's MAC address can change: the first four are always 00:1c:c0:a2."
                .into(),
        ),
        _ => Err(bad()),
    }
}

/// An I2C read of an EEPROM register (the answer in the reply's data word).
fn read_word(reg: u8) -> u32 {
    u32::from_be_bytes([0x07, 0xac, (reg << 4) | 0x0c, 0x00])
}

fn write_word(reg: u8, value: u8) -> u32 {
    u32::from_be_bytes([0x06, 0xac, reg << 4, value])
}

/// Where a change has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Checking,
    Storing,
    Restarting,
}

/// What a change that didn't finish left in the radio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    /// Nothing was written.
    Unchanged,
    /// Something was, unchecked: the address it next starts with isn't known.
    Unsure,
    /// The new address is stored and read back; it's used from the next start.
    Stored,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacError {
    pub message: String,
    pub left: Left,
}

fn err(left: Left, m: impl Into<String>) -> MacError {
    MacError { message: m.into(), left }
}

/// A command on port 1025 and its reply. The gateware sends none while its I2C bus is busy, so it's asked again
/// (every command here may be repeated).
fn command<L: Link>(link: &mut L, ip: Ipv4Addr, word: u32, tries: usize, wait: Duration) -> Option<Heard> {
    for _ in 0..tries {
        link.drain();
        let _ = link.send(ip, proto::PORT_CMD, &proto::command(CMD_I2C2, word));
        if let Some(r) = flash::recv_match(link, Some(ip), proto::PORT_CMD, 0, wait) {
            return Some(r);
        }
    }
    None
}

fn read<L: Link>(link: &mut L, ip: Ipv4Addr, reg: u8, tries: usize, wait: Duration) -> Option<u8> {
    command(link, ip, read_word(reg), tries, wait).map(|r| (r.response >> 8) as u8)
}

fn pause<L: Link>(link: &mut L, d: Duration) {
    let end = link.now() + d;
    while link.now() < end {
        let left = end - link.now();
        let _ = link.recv(left);
    }
}

/// Give the radio at `ip`, which must be `mac` and idle, the address `to`: stored, read back, and the radio
/// restarted and found again with it (its IP address may have changed with it).
pub fn set_mac<L: Link>(
    link: &mut L,
    ip: Ipv4Addr,
    mac: [u8; 6],
    to: [u8; 6],
    progress: &mut dyn FnMut(Step),
) -> Result<Heard, MacError> {
    use Left::*;
    progress(Step::Checking);
    if to[..4] != PREFIX {
        return Err(err(Unchanged, "Only the last two bytes of a Hermes-Lite's MAC address can change."));
    }
    let r = flash::discover(link, ip).ok_or_else(|| {
        err(Unchanged, format!("No reply from {ip}. Is the radio powered up and reachable? Nothing was changed."))
    })?;
    if r.mac != mac {
        return Err(err(Unchanged, format!("A different radio is answering at {ip} now. Nothing was changed.")));
    }
    if r.kind == TYPE_RUNNING {
        return Err(err(
            Unchanged,
            "The radio is streaming to a program: close it (or release the radio) and try again. Nothing was changed.",
        ));
    }
    if r.kind != TYPE_IDLE || r.radio_id != flash::RADIO_ID_HERMES_LITE {
        return Err(err(Unchanged, "This radio doesn't identify as a Hermes-Lite. Nothing was changed."));
    }
    let Some(config) = read(link, ip, REG_CONFIG, PROBE_TRIES, PROBE_WAIT) else {
        return Err(err(
            Unchanged,
            format!(
                "Its gateware ({}.{}) doesn't let its stored settings be read, so the change couldn't be checked. Update its gateware first. Nothing was changed.",
                r.gateware_major, r.gateware_minor
            ),
        ));
    };

    progress(Step::Storing);
    // (the address first, then its use: cut off between the two, a radio on its shipped address keeps it)
    let mut writes = vec![(REG_MAC_HI, to[4]), (REG_MAC_LO, to[5])];
    if config & CFG_ALT_MAC == 0 {
        writes.push((REG_CONFIG, config | CFG_ALT_MAC));
    }
    let unsure = |what: String| {
        err(
            Unsure,
            format!(
                "{what} Try again now, before the radio is switched off: it may have stored only part of the new address."
            ),
        )
    };
    for &(reg, v) in &writes {
        if command(link, ip, write_word(reg, v), COMMAND_TRIES, COMMAND_WAIT).is_none() {
            return Err(unsure("The radio stopped answering while the address was being stored.".into()));
        }
        pause(link, WRITE_SETTLE);
    }
    for &(reg, v) in &writes {
        match read(link, ip, reg, COMMAND_TRIES, COMMAND_WAIT) {
            Some(got) if got == v => {}
            Some(got) => {
                return Err(unsure(format!(
                    "What was stored didn't read back right (register 0x{reg:02x}: 0x{got:02x}, not 0x{v:02x})."
                )));
            }
            None => return Err(unsure("The radio stopped answering before what was stored could be checked.".into())),
        }
    }

    progress(Step::Restarting);
    link.drain();
    let _ = link.send(ip, proto::PORT_CMD, &proto::command(CMD_RESET, 1));
    match flash::wait_for_restart(link, ip, |x| x.mac == to, DOWN_TIMEOUT, UP_TIMEOUT) {
        (Restart::Ok, Some(after)) => Ok(after),
        (Restart::NeverWentDown, _) => Err(err(
            Stored,
            "The new address is stored, but the radio didn't restart: switch it off and on, and it comes back with it.",
        )),
        _ => Err(err(
            Stored,
            "The new address is stored, but the radio hasn't answered since it restarted. Wait a little, then scan; if it isn't found, switch it off and on.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash::{PORT_MAIN, REPLY_LEN};
    use std::collections::VecDeque;
    use std::io;
    use std::net::SocketAddrV4;

    const IP: Ipv4Addr = Ipv4Addr::new(192, 168, 9, 70);
    const OLD: [u8; 6] = [0x00, 0x1c, 0xc0, 0xa2, 0x13, 0xdd];
    const NEW: [u8; 6] = [0x00, 0x1c, 0xc0, 0xa2, 0x3f, 0x16];
    const MS: Duration = Duration::from_millis(1);

    /// A radio with its EEPROM, on a virtual clock: its MAC is what the EEPROM said when it last started.
    struct Sim {
        now: Duration,
        queue: VecDeque<(Duration, SocketAddrV4, Vec<u8>)>,
        ip: Ipv4Addr,
        after_ip: Ipv4Addr,
        eeprom: [u8; 16],
        /// As it started: (config, hi, lo).
        started: (u8, u8, u8),
        shipped: [u8; 6],
        kind: u8,
        radio_id: u8,
        reads: bool,
        /// Commands to leave unanswered (the I2C bus busy), and writes that don't take.
        busy: usize,
        stuck: Option<u8>,
        /// Dead to commands after this many.
        dies_after: Option<usize>,
        restarts: bool,
        comes_back: bool,
        down: Option<(Duration, Duration)>,
        commands: Vec<(u8, u32)>,
    }

    impl Sim {
        fn new() -> Sim {
            let mut eeprom = [0u8; 16];
            eeprom[6] = 0x05; // (bits the gateware doesn't use: kept)
            Sim {
                now: Duration::ZERO,
                queue: VecDeque::new(),
                ip: IP,
                after_ip: IP,
                eeprom,
                started: (0x05, 0, 0),
                shipped: OLD,
                kind: TYPE_IDLE,
                radio_id: 6,
                reads: true,
                busy: 0,
                stuck: None,
                dies_after: None,
                restarts: true,
                comes_back: true,
                down: None,
                commands: Vec::new(),
            }
        }

        fn mac(&self) -> [u8; 6] {
            let (c, hi, lo) = self.started;
            if c & CFG_ALT_MAC != 0 { mac_of([hi, lo]) } else { self.shipped }
        }

        /// Whether it's on the network now (its start-up read of the EEPROM done as it comes back).
        fn up(&mut self) -> bool {
            let Some((from, to)) = self.down else { return true };
            if self.now < from {
                return true;
            }
            if !self.comes_back || self.now < to {
                return false;
            }
            self.down = None;
            self.started = (self.eeprom[6], self.eeprom[12], self.eeprom[13]);
            self.ip = self.after_ip;
            true
        }

        fn answer(&mut self, port: u16, word: u32) {
            let mut r = vec![0u8; REPLY_LEN];
            r[..3].copy_from_slice(&[0xef, 0xfe, self.kind]);
            r[3..9].copy_from_slice(&self.mac());
            (r[0x09], r[0x0a], r[0x13], r[0x14], r[0x15]) = (74, self.radio_id, 10, 5, 204);
            r[0x17..0x1b].copy_from_slice(&word.to_be_bytes());
            self.queue.push_back((self.now + MS, SocketAddrV4::new(self.ip, port), r));
        }

        fn writes(&self) -> Vec<(u8, u8)> {
            let w = self.commands.iter().filter(|(a, d)| *a == CMD_I2C2 && d >> 24 == 6);
            w.map(|(_, d)| ((d >> 12) as u8 & 0x0f, *d as u8)).collect()
        }

        fn run(&mut self, to: [u8; 6]) -> (Result<Heard, MacError>, Vec<Step>) {
            let mut steps = Vec::new();
            let mac = self.mac();
            let r = set_mac(self, IP, mac, to, &mut |s| steps.push(s));
            (r, steps)
        }
    }

    impl Link for Sim {
        fn send(&mut self, to: Ipv4Addr, port: u16, p: &[u8]) -> io::Result<()> {
            if !self.up() {
                return Err(io::Error::other("host is down"));
            }
            if (to != self.ip && to != Ipv4Addr::BROADCAST) || p.len() < REPLY_LEN || p[..2] != [0xef, 0xfe] {
                return Ok(());
            }
            if port == PORT_MAIN && p[2] == 2 {
                self.answer(PORT_MAIN, 0);
            }
            if port != proto::PORT_CMD || p[2..4] != [0x05, 0x7f] {
                return Ok(());
            }
            let (addr, word) = (p[4] >> 1, u32::from_be_bytes([p[5], p[6], p[7], p[8]]));
            self.commands.push((addr, word));
            if self.dies_after.is_some_and(|n| self.commands.len() > n) {
                return Ok(());
            }
            if self.busy > 0 {
                self.busy -= 1;
                return Ok(());
            }
            let b = word.to_be_bytes();
            match (addr, b[0]) {
                (CMD_I2C2, 7) if self.reads && b[1] == 0xac && b[2] & 0x0f == 0x0c => {
                    let v = self.eeprom[(b[2] >> 4) as usize];
                    self.answer(proto::PORT_CMD, 0x0100_0000 | (v as u32) << 8 | 0x5a);
                }
                (CMD_I2C2, 6) if b[1] == 0xac && b[2] & 0x0f == 0 => {
                    if self.stuck != Some(b[2] >> 4) {
                        self.eeprom[(b[2] >> 4) as usize] = b[3];
                    }
                    self.answer(proto::PORT_CMD, 0);
                }
                (CMD_RESET, _) if word == 1 && self.restarts => {
                    self.down = Some((self.now + 100 * MS, self.now + Duration::from_secs(6)));
                }
                _ => {}
            }
            Ok(())
        }

        fn recv(&mut self, wait: Duration) -> Option<(SocketAddrV4, Vec<u8>)> {
            let end = self.now + wait;
            if let Some(i) = self.queue.iter().position(|q| q.0 <= end) {
                let (at, a, b) = self.queue.remove(i).unwrap();
                self.now = self.now.max(at);
                return Some((a, b));
            }
            self.now = end;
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

    /// The bytes hl2tool sends (`command_packet` with `eeprom_read`'s, `eeprom_write`'s and `reboot`'s words).
    #[test]
    fn packets_are_hl2tools() {
        let p = proto::command(CMD_I2C2, read_word(REG_CONFIG));
        assert_eq!((p.len(), &p[..10]), (60, &[0xef, 0xfe, 0x05, 0x7f, 0x7a, 0x07, 0xac, 0x6c, 0x00, 0x00][..]));
        assert_eq!(proto::command(CMD_I2C2, read_word(REG_MAC_LO))[5..9], [0x07, 0xac, 0xdc, 0x00]);
        assert_eq!(proto::command(CMD_I2C2, write_word(REG_MAC_HI, 0x3f))[5..9], [0x06, 0xac, 0xc0, 0x3f]);
        assert_eq!(proto::command(CMD_I2C2, write_word(REG_CONFIG, 0x45))[5..9], [0x06, 0xac, 0x60, 0x45]);
        assert_eq!(proto::command(CMD_RESET, 1)[4..9], [0x74, 0, 0, 0, 1]);
    }

    #[test]
    fn an_address_is_read_as_hl2tool_reads_it() {
        for ok in ["3f:16", "3F-16", " 3f:16 ", "00:1c:c0:a2:3f:16", "0:1C:c0:a2:3f:16"] {
            assert_eq!(parse_tail(ok), Ok([0x3f, 0x16]), "{ok}");
        }
        assert_eq!(parse_tail("1:2"), Ok([1, 2]));
        for bad in ["", ":", "3f", "3f16", "3f:", "3f:1g", "3f:116", "3f:16:17", "+1:2", "00:1c:c0:a2:3f"] {
            assert!(parse_tail(bad).unwrap_err().contains("isn't a MAC address"), "{bad}");
        }
        assert!(parse_tail("00:1c:c0:a3:3f:16").unwrap_err().contains("Only the last two bytes"));
        assert!(is_shipped(&OLD) && is_shipped(&mac_of([0x13, 0xdf])) && !is_shipped(&NEW));
    }

    #[test]
    fn a_radio_as_shipped_gets_its_own_address() {
        let mut sim = Sim::new();
        let (r, steps) = sim.run(NEW);
        let r = r.unwrap();
        assert_eq!((r.mac, r.from), (NEW, IP));
        assert_eq!(steps, [Step::Checking, Step::Storing, Step::Restarting]);
        // The address, then its use; the config's other bits kept.
        assert_eq!(sim.writes(), [(0x0c, 0x3f), (0x0d, 0x16), (0x06, 0x45)]);
        assert_eq!(sim.mac(), NEW);
    }

    #[test]
    fn one_already_changed_is_changed_again_its_other_settings_kept() {
        let mut sim = Sim::new();
        (sim.eeprom[6], sim.eeprom[12], sim.eeprom[13]) = (0xe5, 0x3f, 0x14);
        sim.eeprom[8..12].copy_from_slice(&[192, 168, 9, 70]);
        sim.started = (0xe5, 0x3f, 0x14);
        assert_eq!(sim.run(NEW).0.unwrap().mac, NEW);
        assert_eq!(sim.writes(), [(0x0c, 0x3f), (0x0d, 0x16)], "its use is on already");
        assert_eq!((sim.eeprom[6], &sim.eeprom[8..12]), (0xe5, &[192, 168, 9, 70][..]), "its static address stays");
    }

    #[test]
    fn it_may_come_back_at_another_ip_address() {
        let mut sim = Sim::new();
        sim.after_ip = Ipv4Addr::new(192, 168, 9, 123);
        assert_eq!(sim.run(NEW).0.unwrap().from, Ipv4Addr::new(192, 168, 9, 123));
    }

    #[test]
    fn refused_with_nothing_written() {
        type Setup = Box<dyn Fn(&mut Sim)>;
        let cases: Vec<(Setup, &str)> = vec![
            (Box::new(|s| s.kind = TYPE_RUNNING), "streaming"),
            (Box::new(|s| s.radio_id = 1), "doesn't identify as a Hermes-Lite"),
            (Box::new(|s| s.reads = false), "Update its gateware first"),
            (Box::new(|s| s.ip = Ipv4Addr::new(10, 0, 0, 1)), "No reply"),
        ];
        for (setup, why) in cases {
            let mut sim = Sim::new();
            setup(&mut sim);
            let e = sim.run(NEW).0.unwrap_err();
            assert!(e.message.contains(why) && e.message.contains("Nothing was changed"), "{why}: {e:?}");
            assert_eq!((e.left, sim.writes().len(), sim.eeprom[12]), (Left::Unchanged, 0, 0), "{why}");
        }
        // Another radio there now; an address that isn't a Hermes-Lite's.
        let mut sim = Sim::new();
        let e = set_mac(&mut sim, IP, NEW, mac_of([1, 2]), &mut |_| {}).unwrap_err();
        assert!(e.message.contains("A different radio") && sim.commands.is_empty());
        let e = set_mac(&mut sim, IP, OLD, [2, 0, 0, 0, 1, 2], &mut |_| {}).unwrap_err();
        assert!(e.left == Left::Unchanged && sim.commands.is_empty());
    }

    #[test]
    fn a_busy_bus_is_asked_again() {
        let mut sim = Sim::new();
        sim.busy = 2;
        assert!(sim.run(NEW).0.is_ok());
    }

    #[test]
    fn a_write_that_didnt_take_stops_before_the_restart() {
        for reg in [0x0c, 0x0d, 0x06] {
            let mut sim = Sim::new();
            sim.stuck = Some(reg);
            let e = sim.run(NEW).0.unwrap_err();
            assert!(e.left == Left::Unsure && e.message.contains("didn't read back right"), "{e:?}");
            assert!(!sim.commands.iter().any(|c| c.0 == CMD_RESET), "never restarted on a bad address");
        }
        // Gone quiet while writing, and before the check (1 read, then 3 writes).
        for (n, why) in [(2, "while the address was being stored"), (4, "before what was stored could be checked")] {
            let mut sim = Sim::new();
            sim.dies_after = Some(n);
            let e = sim.run(NEW).0.unwrap_err();
            assert!(e.left == Left::Unsure && e.message.contains(why), "{e:?}");
        }
    }

    #[test]
    fn stored_but_not_restarted_or_not_back() {
        let mut sim = Sim::new();
        sim.restarts = false;
        let e = sim.run(NEW).0.unwrap_err();
        assert!(e.left == Left::Stored && e.message.contains("switch it off and on"), "{e:?}");
        assert_eq!(sim.mac(), OLD, "still on its old address until then");
        let mut sim = Sim::new();
        sim.comes_back = false;
        let e = sim.run(NEW).0.unwrap_err();
        assert!(e.left == Left::Stored && e.message.contains("hasn't answered"), "{e:?}");
    }
}
