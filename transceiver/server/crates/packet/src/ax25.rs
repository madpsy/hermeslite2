//! AX.25 frames: addresses, the frame check, whether a frame's header makes sense, and a frame in words (the monitor).

const FCS_TABLE: [u16; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        let (mut c, mut k) = (i as u16, 0);
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0x8408 } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// The frame check sequence (CRC-16/X.25), sent low byte first.
pub fn fcs(data: &[u8]) -> u16 {
    !data.iter().fold(0xffff, |c, &b| c >> 8 ^ FCS_TABLE[(c as u8 ^ b) as usize])
}

/// Whether a frame with its FCS behind it has the right one.
pub fn fcs_ok(raw: &[u8]) -> bool {
    raw.split_last_chunk().is_some_and(|(frame, &sum)| fcs(frame) == u16::from_le_bytes(sum))
}

/// The frame with its FCS behind it.
pub fn with_fcs(frame: &[u8]) -> Vec<u8> {
    [frame, &fcs(frame).to_le_bytes()].concat()
}

/// The shortest frame there is (two addresses and a control byte), and the longest carried, without their FCS. (KISS
/// asks for at least 1024 bytes. IL2P, ARDOP and the 4×100 Bd modem take less, by their own formats.)
pub const MIN_FRAME: usize = 15;
pub const MAX_FRAME: usize = 2048;

/// Where a frame's (without its FCS) addresses end: 14 to 70, in steps of 7. None: it has no proper ones.
fn addresses(frame: &[u8]) -> Option<usize> {
    let end = 7 * (frame.as_chunks::<7>().0.iter().take(10).position(|a| a[6] & 1 == 1)? + 1);
    let shifted = frame[..end - 1].iter().all(|b| b & 1 == 0);
    (end >= 14 && shifted && frame.len() > end).then_some(end)
}

/// Whether a frame (without its FCS) is an AX.25 one: long enough, with proper addresses, and a protocol in use when it
/// says which. The original marks others as "NON-AX25", and gives them to its KISS programs all the same, as KISS
/// says to. (It also takes a frame whose addresses don't end for one.)
pub fn valid(frame: &[u8]) -> bool {
    const PIDS: [u8; 10] = [0, 6, 7, 8, 0xc4, 0xcc, 0xcd, 0xce, 0xcf, 0xf0];
    frame.len() >= MIN_FRAME
        && addresses(frame).is_some_and(|end| match (has_pid(frame[end]), frame.get(end + 1)) {
            (true, Some(pid)) => PIDS.contains(pid),
            (has_pid, _) => !has_pid,
        })
}

/// I and UI frames say what they carry.
fn has_pid(control: u8) -> bool {
    control & 1 == 0 || control & 0xef == 3
}

/// A frame (without its FCS) in words, as the monitor shows it: its header, and its text on the lines below. "" for
/// what has no proper header.
pub fn describe(frame: &[u8]) -> String {
    let said = monitor(frame).unwrap_or_default();
    String::from_utf8(said).unwrap_or_else(|e| e.as_bytes().iter().map(|&b| b as char).collect())
}

/// The original's line but for its time stamp; NET/ROM, IP, ARP and XID in words as its trace has them.
pub(crate) fn monitor(frame: &[u8]) -> Option<Vec<u8>> {
    let end = addresses(frame)?;
    let c = frame[end];
    let mut out = format!("Fm {} To {}", name(&frame[7..14]), name(&frame[..7]));
    for (i, a) in frame[14..end].as_chunks::<7>().0.iter().enumerate() {
        out += if i == 0 { " Via " } else { "," };
        out += &name(a);
        if a[6] & 0x80 != 0 {
            out.push('*');
        }
    }
    let command = frame[6] & 0x80 != 0 && frame[13] & 0x80 == 0;
    let kind = kind(c).unwrap_or("???");
    let cr = if command { 'C' } else { 'R' };
    let pf = match (c & 0x10 != 0, command) {
        (true, true) => " P",
        (true, false) => " F",
        _ => "",
    };
    // (its two ways of writing it)
    out += &if end > 14 { format!(" <{kind} {cr}{pf}") } else { format!(" <{kind} {cr} {pf}") };
    let rest = &frame[end + 1..];
    let mut text = Vec::new();
    if has_pid(c) {
        let (pid, info) = rest.split_first().map_or((None, rest), |(p, info)| (Some(*p), info));
        if c & 1 == 0 {
            out += &format!(" R{} S{}", c >> 5, c >> 1 & 7);
        }
        out += &pid.map_or(String::new(), |p| format!(" pid={p:X}"));
        out += &format!(" Len={}>", info.len());
        let words = match pid {
            Some(0xcf) => net_rom(info, c & 1 != 0),
            Some(0xcc) => ip(info),
            Some(0xcd) => arp(info),
            _ => None,
        };
        text = words.map_or_else(|| printable(info), String::into_bytes);
    } else if c & 3 == 1 {
        out += &format!(" R{}>", c >> 5);
    } else {
        out.push('>');
        match c & 0xef {
            0x87 => out += &rest.iter().take(3).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "),
            0xaf => text = xid(rest).unwrap_or_default().into_bytes(),
            0xe3 => text = printable(rest),
            _ => {}
        }
    }
    let mut out = out.into_bytes();
    if !text.is_empty() {
        out.push(b'\n');
        out.extend(text);
    }
    Some(out)
}

/// The type a control byte says; None: none there is.
fn kind(control: u8) -> Option<&'static str> {
    if control & 1 == 0 {
        return Some("I");
    }
    if control & 2 == 0 {
        return Some(["RR", "RNR", "REJ", "SREJ"][(control >> 2 & 3) as usize]);
    }
    Some(match control & 0xef {
        0x03 => "UI",
        0x2f => "SABM",
        0x6f => "SABME",
        0x43 => "DISC",
        0x0f => "DM",
        0x63 => "UA",
        0x87 => "FRMR",
        0xaf => "XID",
        0xe3 => "TEST",
        _ => return None,
    })
}

/// An address as it is shown, whatever is in it: "M0ABC-7".
fn name(a: &[u8]) -> String {
    let mut s: String = a[..6].iter().take_while(|&&b| b != 0x40).map(|b| shown(b >> 1)).collect();
    // (the original's marks for Winlink's two)
    match (a[6] & 0x7f, a[6] >> 1 & 15) {
        (0x42, _) => s += "-T",
        (0x44, _) => s += "-R",
        (_, 0) => {}
        (_, n) => s += &format!("-{n}"),
    }
    s
}

fn shown(b: u8) -> char {
    if (32..127).contains(&b) { b as char } else { '?' }
}

/// A frame's text as the monitor shows it: no control characters but the tab and the end of a line, empty lines left out.
fn printable(info: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(info.len());
    for &b in info.iter().filter(|&&b| b > 31 || b == 13 || b == 9) {
        let b = if b == 13 { b'\n' } else { b };
        if b != b'\n' || out.last() != Some(&b'\n') {
            out.push(b);
        }
    }
    if out.last() == Some(&b'\n') {
        out.pop();
    }
    out
}

/// A node's six-letter name.
fn alias(a: &[u8]) -> String {
    a.iter().map(|b| shown(b & 0x7f)).collect::<String>().trim_end().to_string()
}

fn dotted(a: &[u8]) -> String {
    a.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(".")
}

fn word(a: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([a[at], a[at + 1]])
}

/// What NET/ROM says in a UI frame (a node's list of others) or in an I frame.
fn net_rom(info: &[u8], ui: bool) -> Option<String> {
    if let Some((0xff, list)) = info.split_first() {
        if !ui {
            return rif(list);
        }
        let (node, entries) = list.split_at_checked(6)?;
        let mut s = format!("NODES broadcast from {}", alias(node));
        for e in entries.as_chunks::<21>().0 {
            s += &format!("\n  {}:{} via {} qlty={}", alias(&e[7..13]), name(&e[..7]), name(&e[13..20]), e[20]);
        }
        return Some(s);
    }
    let (head, data) = info.split_at_checked(20)?;
    let [ttl, index, id, tx, rx, op] = head[14..] else { return None };
    let flags: String = [(0x80, 'B'), (0x40, 'N'), (0x20, 'M')].iter().filter(|f| op & f.0 != 0).map(|f| f.1).collect();
    let mut s = format!("NET/ROM\n  {} to {} ttl {ttl} cct={index:02X}{id:02X} ", name(&head[..7]), name(&head[7..14]));
    match op & 15 {
        1 if data.len() >= 15 => {
            s += &format!("<CON REQ> w={} {} at {}", data[0], name(&data[1..8]), name(&data[8..15]));
            if let Some(t) = data.get(15..17) {
                s += &format!(" t/o {}", u16::from_le_bytes([t[0], t[1]]));
            }
        }
        2 if op & 0x80 != 0 => s += "<CON NAK> - BUSY",
        2 => {
            s += "<CON ACK>";
            s += &data.first().map_or(String::new(), |w| format!(" w={w}"));
            s += &format!(" my cct={tx:02X}{rx:02X}");
        }
        3 => s += "<DISC REQ>",
        4 => s += "<DISC ACK>",
        5 => {
            s += &format!("<INFO S{tx} R{rx}>{flags}:\n");
            s += &String::from_utf8_lossy(&printable(data));
        }
        6 => s += &format!("<INFO ACK R{rx}> {flags}"),
        0 if (index, id) == (12, 12) => {
            s.push('\n');
            s += &ip(data)?;
        }
        0 if (index, id) == (0, 1) => {
            s += "<Record Route>\n";
            for hop in data.as_chunks::<8>().0 {
                s += &format!("{}{} ", name(&hop[..7]), if hop[7] & 0x80 != 0 { "*" } else { "" });
            }
        }
        _ => s += "<???>",
    }
    Some(s.trim_end().to_string())
}

/// Routes between nodes (INP3): each a call, hops, time in 10 ms, then fields (length, type, value) up to a 0.
fn rif(mut list: &[u8]) -> Option<String> {
    let mut s = String::from("INP3 RIF:\n Alias  Call  Hops  RTT");
    while !list.is_empty() {
        let Some((route, mut rest)) = list.split_at_checked(10) else { return Some(s + "\n Corrupt RIF") };
        let (mut who, mut at) = (String::new(), String::new());
        while let Some(&len @ 1..) = rest.first() {
            let Some((field, more)) = rest.split_at_checked(len as usize).filter(|f| f.0.len() >= 2) else {
                return Some(s + "\n Corrupt RIF");
            };
            match field[1] {
                0 if len < 9 => who = alias(&field[2..]),
                1 if len >= 6 => at = format!(" {}", dotted(&field[2..6])),
                _ => {}
            }
            rest = more;
        }
        s += &format!("\n {who:>6}:{} {} {:02}{at}", name(&route[..7]), route[7], word(route, 8));
        list = rest.get(1..).unwrap_or_default();
    }
    Some(s)
}

fn ip(d: &[u8]) -> Option<String> {
    if d.len() < 20 {
        return None;
    }
    let mut s = format!("IP {}>{} LEN:{}", dotted(&d[12..16]), dotted(&d[16..20]), word(d, 2));
    let frag = word(d, 6);
    if frag & 0x4000 != 0 {
        s += " DF";
    }
    if frag & 0x2000 != 0 {
        s += " MF";
    }
    if frag & 0x1fff != 0 {
        return Some(s + &format!(" Offset {}", (frag & 0x1fff) as u32 * 8));
    }
    let data = d.get((d[0] & 15) as usize * 4..).unwrap_or_default();
    s += &match (d[9], data) {
        (p @ (6 | 17), [_, _, _, _, ..]) => {
            format!(" {} Src {} Dest {}", if p == 6 { "TCP" } else { "UDP" }, word(data, 0), word(data, 2))
        }
        (1, [8, ..]) => " ICMP Echo Request".into(),
        (1, [0, ..]) => " ICMP Echo Reply".into(),
        (1, [c, ..]) => format!(" ICMP Code {c}"),
        (p, _) => format!(" Protocol {p}"),
    };
    Some(s)
}

fn arp(d: &[u8]) -> Option<String> {
    if d.len() < 30 {
        return None;
    }
    let (from, to) = (dotted(&d[15..19]), dotted(&d[26..30]));
    Some(if word(d, 6) == 1 {
        format!("ARP Request who has {to}? Tell {from}")
    } else {
        format!("ARP Reply {from} is at {} Tell {to}", name(&d[8..15]))
    })
}

/// What a station offers when a connection is made (AX.25 2.2).
fn xid(d: &[u8]) -> Option<String> {
    let mut fields = d.strip_prefix(&[0x82, 0x80])?.get(2..)?;
    let mut said = Vec::new();
    while let [what, len, rest @ ..] = fields {
        let (value, more) = rest.split_at_checked(*len as usize)?;
        let n = value.iter().fold(0u32, |n, &b| n << 8 | b as u32);
        match what {
            2 | 3 => said.push(format!("{what}={n:x}")),
            6 => said.push(format!("RX Paclen={}", n / 8)),
            8 => said.push(format!("RX Window={n}")),
            _ => {}
        }
        fields = more;
    }
    Some(said.join(" "))
}

/// A frame's header in parts and its text, for a list ([`describe`]'s is the monitor's line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parts {
    pub from: String,
    pub to: String,
    /// The digipeaters on its way; "WIDE1-1*": it has repeated it.
    pub via: Vec<String>,
    /// What it is, its type first: "UI", "I S3 R4 P" (the poll or final bit), "RR R3 F".
    pub kind: String,
    /// I and UI frames: what the text is (F0: plain).
    pub pid: Option<u8>,
    pub info: Vec<u8>,
}

/// An address's call, and its SSID when it has one; None: not a callsign's characters.
fn call(a: &[u8]) -> Option<String> {
    let c: Vec<u8> = a[..6].iter().map(|b| b >> 1).collect();
    let name = std::str::from_utf8(&c).ok()?.trim_end_matches(' ');
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
        return None;
    }
    let ssid = (a[6] >> 1) & 15;
    Some(if ssid == 0 { name.to_string() } else { format!("{name}-{ssid}") })
}

/// A frame's (without its FCS) header in parts. None: it hasn't a valid one.
pub fn parts(frame: &[u8]) -> Option<Parts> {
    let end = addresses(frame)?;
    let n = end / 7;
    let at = |i: usize| &frame[7 * i..7 * i + 7];
    let (to, from) = (call(at(0))?, call(at(1))?);
    let mut via = Vec::new();
    for i in 2..n {
        via.push(format!("{}{}", call(at(i))?, if at(i)[6] & 0x80 != 0 { "*" } else { "" }));
    }
    let c = frame[end];
    let pf = if c & 0x10 == 0 {
        ""
    } else if at(0)[6] & 0x80 != 0 {
        " P"
    } else {
        " F"
    };
    let name = kind(c).unwrap_or("?");
    let kind = match c & 3 {
        0 | 2 => format!("I S{} R{}{pf}", c >> 1 & 7, c >> 5),
        1 => format!("{name} R{}{pf}", c >> 5),
        _ => format!("{name}{pf}"),
    };
    let rest = &frame[end + 1..];
    let (pid, info) = match rest.split_first() {
        Some((&p, info)) if has_pid(c) => (Some(p), info),
        _ => (None, rest),
    };
    Some(Parts { from, to, via, kind, pid, info: info.to_vec() })
}

/// An address of 7 bytes; `flags`: the SSID byte's other bits.
fn address(s: &str, flags: u8, what: &str) -> Result<[u8; 7], String> {
    let up = s.trim().to_ascii_uppercase();
    let (name, ssid) = up.split_once('-').unwrap_or((&up, "0"));
    if name.is_empty() {
        return Err(format!("{what} is empty"));
    }
    if name.len() > 6 || !name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
        return Err(format!(
            "{what} “{up}” isn’t a packet callsign: up to six letters and digits, then -1 to -15 if it has one"
        ));
    }
    let n = ssid.parse::<u8>().ok().filter(|n| *n <= 15 && ssid.bytes().all(|b| b.is_ascii_digit()));
    let n = n.ok_or_else(|| format!("{what} “{up}”: the number after the - goes from 0 to 15"))?;
    let mut a = [b' ' << 1; 7];
    for (x, b) in a.iter_mut().zip(name.bytes()) {
        *x = b << 1;
    }
    a[6] = 0x60 | flags | n << 1;
    Ok(a)
}

/// A UI frame (a command, plain text) without its FCS; Err in words for the operator.
pub fn ui(from: &str, to: &str, via: &[&str], info: &[u8]) -> Result<Vec<u8>, String> {
    if via.len() > 8 {
        return Err("a frame goes by eight digipeaters at most".into());
    }
    if info.len() > 256 {
        return Err(format!("{} bytes: a frame carries 256 at most", info.len()));
    }
    let mut f = Vec::with_capacity(7 * (2 + via.len()) + 2 + info.len());
    f.extend(address(to, 0x80, "To")?);
    f.extend(address(from, 0, "Your callsign")?);
    for v in via {
        f.extend(address(v, 0, "Via")?);
    }
    *f.last_mut().unwrap() |= 1;
    f.extend([0x03, 0xf0]);
    f.extend(info);
    Ok(f)
}

#[cfg(test)]
mod parts_tests {
    use super::*;

    #[test]
    fn a_ui_frame_built_and_read_back() {
        let f = ui("m0abc-7", "APRS", &["wide1-1", "WIDE2-2"], b">hello").unwrap();
        // (as a TNC sends it: the command bit on the destination, the end bit on the last address alone)
        assert_eq!(
            f,
            [
                &[0x82, 0xa0, 0xa4, 0xa6, 0x40, 0x40, 0xe0][..],
                &[0x9a, 0x60, 0x82, 0x84, 0x86, 0x40, 0x6e],
                &[0xae, 0x92, 0x88, 0x8a, 0x62, 0x40, 0x62],
                &[0xae, 0x92, 0x88, 0x8a, 0x64, 0x40, 0x65],
                &[0x03, 0xf0],
                b">hello",
            ]
            .concat()
        );
        let p = parts(&f).unwrap();
        assert_eq!((p.from.as_str(), p.to.as_str(), p.kind.as_str(), p.pid), ("M0ABC-7", "APRS", "UI", Some(0xf0)));
        assert_eq!((p.via, p.info), (vec!["WIDE1-1".to_string(), "WIDE2-2".into()], b">hello".to_vec()));
    }

    #[test]
    fn what_can_t_be_an_address_is_refused_in_words() {
        for (from, to, via) in [
            ("", "CQ", vec![]),
            ("M0ABC/P", "CQ", vec![]),
            ("M0ABC", "TOOLONG", vec![]),
            ("M0ABC-16", "CQ", vec![]),
            ("M0ABC-", "CQ", vec![]),
            ("M0ABC-+1", "CQ", vec![]),
            ("M0ABC", "É", vec![]),
            ("M0ABC", "CQ", vec!["A B"]),
            ("M0ABC", "CQ", vec!["A"; 9]),
        ] {
            assert!(ui(from, to, &via, b"").is_err(), "{from} {to} {via:?}");
        }
        assert!(ui("M0ABC", "CQ", &[], &[0; 257]).is_err());
        assert!(ui("M0ABC-15", "CQ", &["A"; 8], &[0; 256]).is_ok());
    }

    #[test]
    fn the_other_types_and_what_isn_t_a_frame() {
        let head = |c: u8, cmd: u8| {
            let mut f = [address("K1ABC", cmd, "").unwrap(), address("W2DEF-1", 0x81, "").unwrap()].concat();
            f.push(c);
            f
        };
        let kind = |f: &[u8]| parts(f).unwrap().kind;
        assert_eq!(kind(&[head(0x96, 0x80), vec![0xcf, 1, 2]].concat()), "I S3 R4 P");
        assert_eq!(kind(&head(0x71, 0)), "RR R3 F");
        assert_eq!(kind(&head(0x25, 0)), "RNR R1");
        assert_eq!(kind(&head(0x3f, 0x80)), "SABM P");
        assert_eq!(kind(&head(0x63, 0)), "UA");
        assert_eq!(kind(&head(0x0b, 0)), "?");
        let p = parts(&[head(0x00, 0x80), vec![0xcf, 1, 2]].concat()).unwrap();
        assert_eq!((p.pid, p.info), (Some(0xcf), vec![1, 2]));
        // (a UI frame cut before its PID: nothing made up)
        assert_eq!(parts(&head(0x03, 0x80)).unwrap().pid, None);
        // one repeated by its digipeater
        let mut f = ui("M0ABC", "CQ", &["G1XYZ"], b"").unwrap();
        f[20] |= 0x80;
        assert_eq!(parts(&f).unwrap().via, ["G1XYZ*"]);
        for bad in [&[][..], &[0xff; 6], &[0xff; 7], &[0; 100], &head(3, 0)[..14], b"not a frame at all, this"] {
            assert_eq!(parts(bad), None);
        }
    }

    #[test]
    fn nothing_panics() {
        let mut s = 1u32;
        for n in 0..4000 {
            let f: Vec<u8> = (0..n % 90)
                .map(|_| {
                    s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                    (s >> 24) as u8
                })
                .collect();
            parts(&f);
        }
    }
}
