//! JS8's messages (varicode.cpp, decodedtext.cpp): typed text to frames ([`build`]), and a frame to what it says
//! ([`read`]).
//!
//! A frame's 72 bits are one of: a heartbeat or CQ (the sender's call in full and its grid square), a compound call
//! (one of more than the usual shape, in full, with a grid square or a command), a directed command (from, to, what,
//! and a number), or text, Huffman-coded or dense ([`crate::words`]). A line that starts with a call and a command goes
//! as a directed frame and its rest as text; to or from a compound call, as two compound frames.

use crate::{scan, words};

/// A frame as it goes to the code: 12 characters and the three type bits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub text: String,
    pub kind: u8,
}

/// The type bits: a message's first frame, its last; the whole of the frame is text (the speeds but Normal).
pub const FIRST: u8 = 1;
pub const LAST: u8 = 2;
pub const DATA: u8 = 4;

const HEARTBEAT: u64 = 0;
const COMPOUND: u64 = 1;
const COMPOUND_DIRECTED: u64 = 2;
const DIRECTED: u64 = 3;

/// The characters a call is written in, in full frames.
const ALNUM: &[u8; 39] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ /@";
/// The directed commands and their numbers, those said two ways as they're shown first.
const COMMANDS: [(&str, u8); 34] = [
    (" SNR?", 0),
    ("?", 0),
    (" DIT DIT", 1),
    (" NACK", 2),
    (" HEARING?", 3),
    (" GRID?", 4),
    (">", 5),
    (" STATUS?", 6),
    (" STATUS", 7),
    (" HEARING", 8),
    (" MSG", 9),
    (" MSG TO:", 10),
    (" QUERY", 11),
    (" QUERY MSGS", 12),
    (" QUERY MSGS?", 12),
    (" QUERY CALL", 13),
    (" ACK", 14),
    (" GRID", 15),
    (" INFO?", 16),
    (" INFO", 17),
    (" FB", 18),
    (" HW CPY?", 19),
    (" SK", 20),
    (" RR", 21),
    (" QSL?", 22),
    (" QSL", 23),
    (" CMD", 24),
    (" SNR", 25),
    (" NO", 26),
    (" YES", 27),
    (" 73", 28),
    (" HEARTBEAT SNR", 29),
    (" AGN?", 30),
    (" ", 31),
];
const SNR: u8 = 25;
const HEARTBEAT_SNR: u8 = 29;

/// The commands whose text ends with a checksum of it.
const CHECKSUMMED: [u8; 7] = [5, 9, 10, 11, 12, 13, 24];

const CQS: [&str; 8] = ["CQ CQ CQ", "CQ DX", "CQ QRP", "CQ CONTEST", "CQ FIELD", "CQ FD", "CQ CQ", "CQ"];

/// Calls of the usual shape are below this in 28 bits; the groups above it.
const CALLS: u32 = 37 * 36 * 10 * 27 * 27 * 27;
/// The groups with a number of their own, from [`CALLS`] + 1.
const GROUPS: [&str; 54] = [
    "<....>",
    "@ALLCALL",
    "@JS8NET",
    "@DX/NA",
    "@DX/SA",
    "@DX/EU",
    "@DX/AS",
    "@DX/AF",
    "@DX/OC",
    "@DX/AN",
    "@REGION/1",
    "@REGION/2",
    "@REGION/3",
    "@GROUP/0",
    "@GROUP/1",
    "@GROUP/2",
    "@GROUP/3",
    "@GROUP/4",
    "@GROUP/5",
    "@GROUP/6",
    "@GROUP/7",
    "@GROUP/8",
    "@GROUP/9",
    "@COMMAND",
    "@CONTROL",
    "@NET",
    "@NTS",
    "@RESERVE/0",
    "@RESERVE/1",
    "@RESERVE/2",
    "@RESERVE/3",
    "@RESERVE/4",
    "@APRSIS",
    "@RAGCHEW",
    "@JS8",
    "@EMCOMM",
    "@ARES",
    "@MARS",
    "@AMRRON",
    "@RACES",
    "@RAYNET",
    "@RADAR",
    "@SKYWARN",
    "@CQ",
    "@HB",
    "@QSO",
    "@QSOPARTY",
    "@CONTEST",
    "@FIELDDAY",
    "@SOTA",
    "@IOTA",
    "@POTA",
    "@QRP",
    "@QRO",
];
/// "a call that doesn't fit": the one in full is in the compound frame before or after.
pub const INCOMPLETE: &str = GROUPS[0];

/// Grid squares are below this in 16 bits; the commands above it, from [`COMMANDS_AT`]; none is [`NO_GRID`].
const GRIDS: u16 = 180 * 180;
const COMMANDS_AT: u16 = GRIDS + 10;
const NO_GRID: u16 = (1 << 15) - 1;

/// Normal speed's text, when its own words are longer: each character's code.
const HUFFMAN: [(char, &str); 44] = [
    (' ', "01"),
    ('E', "100"),
    ('T', "1101"),
    ('A', "0011"),
    ('O', "11111"),
    ('I', "11100"),
    ('N', "10111"),
    ('S', "10100"),
    ('H', "00011"),
    ('R', "00000"),
    ('D', "111011"),
    ('L', "110011"),
    ('C', "110001"),
    ('U', "101101"),
    ('M', "101011"),
    ('W', "001011"),
    ('F', "001001"),
    ('G', "000101"),
    ('Y', "000011"),
    ('P', "1111011"),
    ('B', "1111001"),
    ('.', "1110100"),
    ('V', "1100101"),
    ('K', "1100100"),
    ('-', "1100001"),
    ('+', "1100000"),
    ('?', "1011001"),
    ('!', "1011000"),
    ('"', "1010101"),
    ('X', "1010100"),
    ('0', "0010101"),
    ('J', "0010100"),
    ('1', "0010001"),
    ('Q', "0010000"),
    ('2', "0001001"),
    ('Z', "0001000"),
    ('3', "0000101"),
    ('5', "0000100"),
    ('4', "11110101"),
    ('9', "11110100"),
    ('8', "11110001"),
    ('6', "11110000"),
    ('7', "11101011"),
    ('/', "11101010"),
];

fn command_number(c: &str) -> Option<u8> {
    // (two spaces: as one)
    let c = if c == "  " { " " } else { c };
    COMMANDS.iter().find(|(n, _)| *n == c).map(|(_, v)| *v)
}

fn command_name(v: u8) -> &'static str {
    COMMANDS.iter().find(|(_, n)| *n == v).map_or("", |(n, _)| n)
}

fn put(bits: &mut Vec<bool>, v: u64, n: u32) {
    bits.extend((0..n).rev().map(|k| v >> k & 1 == 1));
}

fn get(bits: &[bool]) -> u64 {
    bits.iter().fold(0, |v, &b| v << 1 | b as u64)
}

/// 72 bits as a frame's 12 characters.
fn letters(bits: &[bool]) -> String {
    bits.chunks(6).map(|c| crate::code::ALPHABET[get(c) as usize] as char).collect()
}

fn bits_of(text: &str) -> Option<Vec<bool>> {
    let mut out = Vec::with_capacity(72);
    for c in text.bytes() {
        put(&mut out, crate::code::ALPHABET.iter().position(|a| *a == c)? as u64, 6);
    }
    (out.len() == 72).then_some(out)
}

// ---- calls, grids and numbers ----

fn letter_by_figure(s: &str) -> bool {
    s.as_bytes().windows(2).any(|w| {
        w[0].is_ascii_digit() && w[1].is_ascii_uppercase() || w[0].is_ascii_uppercase() && w[1].is_ascii_digit()
    })
}

/// A call of the usual shape, /P allowed: one or two characters, a figure, up to three letters.
fn base_call(s: &str) -> bool {
    let b = s.strip_suffix("/P").unwrap_or(s).as_bytes();
    let up = |c: &u8| c.is_ascii_digit() || c.is_ascii_uppercase();
    [1, 2].into_iter().any(|n| {
        b.len() > n
            && b.len() <= n + 4
            && b[..n].iter().all(up)
            && b[n].is_ascii_digit()
            && b[n + 1..].iter().all(u8::is_ascii_uppercase)
    })
}

/// Whether text is a call or group that a frame can carry, and whether it takes a compound frame to.
pub fn valid_call(s: &str) -> Option<bool> {
    if GROUPS.contains(&s) {
        return Some(false);
    }
    if base_call(s) {
        return (s.len() > 2 && letter_by_figure(s)).then_some(false);
    }
    if scan::loose_call(s, 0) != Some(s.len()) || s.len() - s.matches('/').count() > 9 {
        return None;
    }
    let ok = match s.split_once('/') {
        Some((first, _)) => !GROUPS.contains(&first),
        None => s.starts_with('@') || s.len() > 2 && letter_by_figure(s),
    };
    ok.then_some(true)
}

/// Whether one's own call must go in full in a compound frame.
pub fn compound_call(s: &str) -> bool {
    valid_call(s) == Some(true)
}

/// A call in 28 bits, and whether it's /P; 0: it doesn't fit.
fn pack_call(s: &str) -> (u32, bool) {
    if let Some(i) = GROUPS.iter().position(|g| *g == s) {
        return (CALLS + 1 + i as u32, false);
    }
    let (s, portable) = s.strip_suffix("/P").map_or((s, false), |s| (s, true));
    // (Eswatini's and Guinea's calls, whose figure isn't third)
    let s = match s.strip_prefix("3DA0") {
        Some(r) => format!("3D0{r}"),
        None if s.starts_with("3X") && s.as_bytes().get(2).is_some_and(u8::is_ascii_uppercase) => {
            format!("Q{}", &s[2..])
        }
        None => s.to_string(),
    };
    if !(2..=6).contains(&s.len()) {
        return (0, portable);
    }
    let fits = |s: &str| {
        let b = s.as_bytes();
        b.len() == 6
            && (b[0] == b' ' || b[0].is_ascii_digit() || b[0].is_ascii_uppercase())
            && (b[1].is_ascii_digit() || b[1].is_ascii_uppercase())
            && b[2].is_ascii_digit()
            && b[3..].iter().all(|c| *c == b' ' || c.is_ascii_uppercase())
    };
    // (the figure third: a space before a one-character prefix, and spaces to six)
    let Some(w) = [format!("{s:<6}"), format!(" {s:<5}")].into_iter().find(|w| fits(w)) else {
        return (0, portable);
    };
    let at = |c: u8| ALNUM.iter().position(|a| *a == c).expect("checked") as u32;
    let b = w.as_bytes();
    let mut v = at(b[0]);
    v = 36 * v + at(b[1]);
    v = 10 * v + at(b[2]);
    for c in &b[3..] {
        v = 27 * v + at(*c) - 10;
    }
    (v, portable)
}

fn unpack_call(v: u32, portable: bool) -> String {
    if v > CALLS && v <= CALLS + GROUPS.len() as u32 {
        return GROUPS[(v - CALLS - 1) as usize].into();
    }
    let mut w = [0u8; 6];
    let mut v = v;
    for i in (3..6).rev() {
        w[i] = ALNUM[(v % 27 + 10) as usize];
        v /= 27;
    }
    w[2] = ALNUM[(v % 10) as usize];
    v /= 10;
    w[1] = ALNUM[(v % 36) as usize];
    w[0] = ALNUM[(v / 36) as usize];
    let s: String = w.iter().map(|c| *c as char).collect();
    let s = match s.strip_prefix("3D0") {
        Some(r) => format!("3DA0{r}"),
        None if w[0] == b'Q' && w[1].is_ascii_uppercase() => format!("3X{}", &s[1..]),
        None => s,
    };
    format!("{}{}", s.trim(), if portable { "/P" } else { "" })
}

/// A call or group of up to 11 characters in 50 bits: "/" may only be the 4th and 8th (others are written with a
/// space there).
fn pack_call50(s: &str) -> u64 {
    let mut w: Vec<u8> = s.bytes().filter(|c| ALNUM.contains(c)).collect();
    for i in [3, 7] {
        if w.len() > i && w[i] != b'/' {
            w.insert(i, b' ');
        }
    }
    w.resize(w.len().max(11), b' ');
    let at = |c: u8| ALNUM.iter().position(|a| *a == c).expect("filtered") as u64;
    let mut v = 0u64;
    for (i, &c) in w.iter().take(11).enumerate() {
        v = if i == 3 || i == 7 { v * 2 + (c == b'/') as u64 } else { v * 38 + at(c) };
    }
    v
}

fn unpack_call50(mut v: u64) -> String {
    let mut w = [b' '; 11];
    for i in (0..11).rev() {
        let n = match i {
            3 | 7 => 2,
            0 => 39,
            _ => 38,
        };
        w[i] = if n == 2 { if v % 2 == 1 { b'/' } else { b' ' } } else { ALNUM[(v % n) as usize] };
        v /= n;
    }
    w.iter().filter(|c| **c != b' ').map(|c| *c as char).collect()
}

/// A grid square ("IO91") in 15 bits.
fn pack_grid(g: &str) -> u16 {
    let b = g.as_bytes();
    let (lon, lat) =
        ((b[0] - b'A') as i32 * 20 + (b[2] - b'0') as i32 * 2, (b[1] - b'A') as i32 * 10 + (b[3] - b'0') as i32);
    // (its middle's longitude, west positive, toward zero to a whole degree)
    let west = 180.0 - lon as f64 - 62.5 / 60.0;
    ((west as i32 + 180) / 2 * 180 + lat) as u16
}

fn unpack_grid(v: u16) -> String {
    if v > GRIDS {
        return String::new();
    }
    let (lat, west) = ((v % 180) as i32, v as i32 / 180 * 2 + 2);
    // (west of 180° W: round the other side)
    let west = if west > 360 { west - 360 } else { west };
    let lon = 360 - west;
    let c = |base: u8, n: i32| (base + n as u8) as char;
    [c(b'A', lon / 20), c(b'A', lat / 10), c(b'0', lon % 20 / 2), c(b'0', lat % 10)].iter().collect()
}

/// A report as it's written: "+05", "-12".
pub fn snr_text(snr: i32) -> String {
    if !(-60..=60).contains(&snr) {
        String::new()
    } else {
        format!("{}{:02}", if snr < 0 { '-' } else { '+' }, snr.abs())
    }
}

/// A number in six bits (0: none).
fn pack_number(s: &str) -> u8 {
    s.trim().parse::<i32>().map_or(0, |n| (n.clamp(-30, 31) + 31) as u8)
}

// ---- checksums ----

/// A message's checksum, as its last word: a CRC-16 (Kermit's) of its UTF-8 in three characters.
pub fn checksum(text: &str) -> String {
    let mut r = 0u16;
    for b in text.bytes() {
        r ^= b as u16;
        for _ in 0..8 {
            r = if r & 1 == 1 { r >> 1 ^ 0x8408 } else { r >> 1 };
        }
    }
    const FIGURES: &[u8; 41] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?";
    [r / 1681, r % 1681 / 41, r % 41].iter().map(|&i| FIGURES[i as usize] as char).collect()
}

// ---- to frames ----

/// Text as JS8 can carry it: capitals, and what it has no code for as "#" (`true`: some was; not "?",
/// which at a message's start asks the other station for an SNR).
pub fn sendable(text: &str) -> (String, bool) {
    let mut replaced = false;
    let mut out = String::new();
    for c in text.chars() {
        let plain = match c {
            '\r' => continue,
            '\t' | '\u{a0}' => " ",
            '\u{2018}' | '\u{2019}' | '\u{b4}' => "'",
            '\u{201c}' | '\u{201d}' => "\"",
            '\u{2013}' | '\u{2014}' | '\u{2212}' => "-",
            '\u{2026}' => "...",
            _ => {
                let up: String = c.to_uppercase().collect();
                if up.chars().all(words::sendable) {
                    out += &up;
                } else {
                    out.push('#');
                    replaced = true;
                }
                continue;
            }
        };
        out += plain;
    }
    (out, replaced)
}

/// A frame of a call in full, with a number (a grid square or command) and three more bits.
fn compound_frame(call: &str, kind: u64, num: u16, more: u8) -> Option<String> {
    let c = pack_call50(call);
    if c == 0 {
        return None;
    }
    let mut b = Vec::with_capacity(72);
    put(&mut b, kind, 3);
    put(&mut b, c, 50);
    put(&mut b, num as u64, 16);
    put(&mut b, more as u64, 3);
    Some(letters(&b))
}

/// A heartbeat or CQ at the start of `line`, as a frame, and how much of the line it is.
fn hail_frame(line: &str, mycall: &str) -> Option<(String, usize)> {
    let h = scan::hail(line)?;
    let mut num = if h.grid.is_empty() { NO_GRID } else { pack_grid(h.grid) };
    let mut more = 0;
    if let Some(i) = CQS.iter().position(|c| *c == h.kind) {
        num |= 1 << 15;
        more = i as u8;
    }
    Some((compound_frame(mycall, HEARTBEAT, num, more)?, h.len))
}

/// "`CALL GRID" or "`CALL COMMAND NUMBER" at the start of `line`, as a compound frame, and how much of the line it is.
fn compound_message(line: &str) -> Option<(String, usize)> {
    let start = line.len() - line.trim_start_matches([' ', '\t', '\n', '\r']).len();
    let rest = line[start..].strip_prefix('`')?;
    let n = scan::call(rest);
    if n == 0 {
        return None;
    }
    let (call, mut rest) = rest.split_at(n);
    let mut grid = "";
    for skip in [1, 0] {
        if rest.len() > skip
            && (skip == 0 || rest.starts_with([' ', '\t', '\n', '\r']))
            && rest.is_char_boundary(skip)
            && scan::grid(&rest[skip..])
        {
            grid = &rest[skip..skip + 4];
            rest = &rest[skip + 4..];
            break;
        }
    }
    let (cmd, after) = rest.split_at(scan::command(rest));
    let num = if cmd.ends_with("SNR") { &after[..scan::number(after)] } else { "" };
    let (kind, extra) = match command_number(cmd) {
        Some(v) => {
            let v = if v == SNR || v == HEARTBEAT_SNR {
                0x80 | ((v == HEARTBEAT_SNR) as u8) << 6 | pack_number(num) & 63
            } else {
                v
            };
            (COMPOUND_DIRECTED, COMMANDS_AT + v as u16)
        }
        None if !grid.is_empty() => (COMPOUND, pack_grid(grid)),
        None => (COMPOUND, NO_GRID),
    };
    Some((compound_frame(call, kind, extra, 0)?, line.len() - after.len() + num.len()))
}

/// A call and a command at the start of a line.
struct Directed<'a> {
    /// The frame, the calls that don't fit it as [`INCOMPLETE`].
    frame: String,
    to: &'a str,
    to_compound: bool,
    cmd: &'a str,
    num: &'a str,
    len: usize,
}

fn directed_message<'a>(line: &'a str, mycall: &str) -> Option<Directed<'a>> {
    let n = scan::call(line);
    let (to, rest) = line.split_at(n);
    let (cmd, after) = rest.split_at(scan::command(rest));
    if to.is_empty() || cmd.is_empty() || to == mycall {
        return None;
    }
    let num = if cmd.ends_with("SNR") { &after[..scan::number(after)] } else { "" };
    let to_compound = valid_call(to)?;
    // (" ?" and " >" are "?" and ">")
    let (cmd, v) = [cmd.trim(), cmd].into_iter().find_map(|c| command_number(c).map(|v| (c, v)))?;
    let (from, from_p) = pack_call(if compound_call(mycall) { INCOMPLETE } else { mycall });
    let (packed_to, to_p) = pack_call(if to_compound { INCOMPLETE } else { to });
    if from == 0 || packed_to == 0 {
        return None;
    }
    let mut b = Vec::with_capacity(72);
    put(&mut b, DIRECTED, 3);
    put(&mut b, from as u64, 28);
    put(&mut b, packed_to as u64, 28);
    put(&mut b, v as u64 & 31, 5);
    put(&mut b, from_p as u64, 1);
    put(&mut b, to_p as u64, 1);
    put(&mut b, pack_number(num) as u64 & 63, 6);
    Some(Directed { frame: letters(&b), to, to_compound, cmd, num, len: n + rest.len() - after.len() + num.len() })
}

/// The start of a line as a text frame, and how many characters of it that is.
fn text_frame(line: &str, normal: bool) -> (String, usize) {
    // (72 bits, at least one of padding: a 0 and then 1s; Normal's begin with two saying what they are)
    let pad = |mut b: Vec<bool>| {
        let n = b.len();
        b.resize(72, true);
        b[n] = false;
        letters(&b)
    };
    if !normal {
        let (bits, n) = words::compress(line, 71);
        return (pad(bits), n);
    }
    let (dense, n) = words::compress(line, 69);
    let code = |c: char| HUFFMAN.iter().find(|(k, _)| *k == c).map(|(_, v)| *v);
    let (mut huff, mut nh) = (vec![true, false], 0);
    if line.chars().all(|c| code(c).is_some()) {
        for c in line.chars().map_while(code) {
            if huff.len() + c.len() >= 72 {
                break;
            }
            huff.extend(c.bytes().map(|b| b == b'1'));
            nh += 1;
        }
    }
    if nh > n { (pad(huff), nh) } else { (pad([vec![true, true], dense].concat()), n) }
}

/// Who and where one is, for frames that say so.
#[derive(Clone, Copy, Debug, Default)]
pub struct Me<'a> {
    pub call: &'a str,
    pub grid: &'a str,
}

fn starts_with_call(line: &str) -> bool {
    // (the first call anywhere in it, if it's at the start and more than three characters)
    let mut i = 0;
    while i < line.len() {
        if !line.is_char_boundary(i) {
            i += 1;
            continue;
        }
        match scan::loose_call(line, i) {
            Some(e) => {
                let c = &line[i..e];
                if valid_call(c).is_some() && scan::find_grid(c).is_none() && !c.contains("RR73") {
                    return c.len() > 3 && line.starts_with(c);
                }
                i = e;
            }
            None => i += 1,
        }
    }
    false
}

/// A typed line's frames. `to`: the station it's to (empty: none), put in front if the line doesn't start with a call,
/// a CQ or a heartbeat; `identify`: with nobody it's to, one's own call put in front. The text as [`sendable`] gives it.
pub fn build(me: Me, to: &str, text: &str, identify: bool, normal: bool) -> Vec<Frame> {
    let mut line = text.to_string();
    let mut out: Vec<Frame> = Vec::new();
    // (one's own call in front: it goes without saying)
    if !me.call.is_empty()
        && let Some(r) = line.strip_prefix(me.call)
        && r.starts_with([':', ' '])
    {
        line = r[1..].trim_start().to_string();
    }
    if !to.is_empty() && !line.starts_with(to) && !line.starts_with('`') {
        let hails = line.starts_with("@ALLCALL") || line.starts_with("HB") || CQS.iter().any(|c| line.starts_with(c));
        if !hails && !starts_with_call(&line) {
            line = format!("{to}{}{line}", if line.starts_with(' ') { "" } else { " " });
        }
    }
    let (mut directed, mut data) = (false, false);
    while !line.is_empty() {
        let mut push = |text: String, kind: u8| out.push(Frame { text, kind });
        if !directed && !data {
            if let Some((f, n)) = hail_frame(&line, me.call).or_else(|| compound_message(&line)) {
                push(f, 0);
                line.drain(..n);
                continue;
            }
            if let Some(d) = directed_message(&line, me.call) {
                directed = true;
                if compound_call(me.call) || d.to_compound {
                    // (a call that doesn't fit: both in full, a frame each)
                    let mine = format!("`{} {}", me.call, me.grid);
                    for m in [mine.trim_end(), &format!("`{}{}{}", d.to, d.cmd, d.num)] {
                        if let Some((f, _)) = compound_message(m) {
                            push(f, 0);
                        }
                    }
                } else {
                    push(d.frame, 0);
                }
                let v = command_number(d.cmd).unwrap_or(31);
                // ("?" alone isn't a command that text goes with; the rest are)
                let takes_text = d.cmd.contains(' ') || v == 5;
                let mut rest = line[d.len..].to_string();
                if takes_text && !rest.is_empty() {
                    rest = rest.trim_start().to_string();
                    if CHECKSUMMED.contains(&v) {
                        rest = format!("{rest} {}", checksum(&rest));
                    }
                }
                line = rest;
                continue;
            }
        }
        if identify && out.is_empty() && to.is_empty() && !me.call.is_empty() && !line.contains(me.call) {
            line = format!("{}: {line}", me.call);
        }
        data = true;
        let (f, n) = text_frame(&line, normal);
        out.push(Frame { text: f, kind: if normal { 0 } else { DATA } });
        // (a character no code has can't be here; dropped if it were, not sent for ever)
        let at = line.char_indices().nth(n.max(1)).map_or(line.len(), |(i, _)| i);
        line.drain(..at);
    }
    if let Some(f) = out.first_mut() {
        f.kind |= FIRST;
    }
    if let Some(f) = out.last_mut() {
        f.kind |= LAST;
    }
    out
}

// ---- from frames ----

/// What a frame is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// Nothing known.
    Unknown,
    Heartbeat,
    Cq,
    /// A call in full (its grid square with it): the sender of the frames that follow.
    Compound,
    /// A call in full and a command: who a message is to (its sender in the compound frame before).
    CompoundDirected,
    Directed,
    Text,
}

/// A frame read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub what: What,
    /// Who sent it ([`INCOMPLETE`]: in full in the frame before; empty: it doesn't say).
    pub from: String,
    /// Who it's to (directed frames).
    pub to: String,
    /// The command, its space with it (" SNR", ">"); a hail's kind ("CQ DX", "HB").
    pub cmd: String,
    /// The command's number ("+05").
    pub num: String,
    pub grid: String,
    /// As it's shown (DecodedText's message).
    pub text: String,
}

fn huffman_text(mut b: &[bool]) -> String {
    let mut out = String::new();
    while let Some((c, code)) =
        HUFFMAN.iter().find(|(_, v)| v.len() <= b.len() && v.bytes().zip(b).all(|(v, b)| (v == b'1') == *b))
    {
        out.push(*c);
        b = &b[code.len()..];
    }
    out
}

/// A frame's 12 characters and type, read.
pub fn read(text: &str, kind: u8) -> Read {
    let r = Read {
        what: What::Unknown,
        from: String::new(),
        to: String::new(),
        cmd: String::new(),
        num: String::new(),
        grid: String::new(),
        text: text.into(),
    };
    let Some(b) = bits_of(text) else { return r };
    // (the padding: the last 0 and the 1s after it)
    let end = b.iter().rposition(|b| !b);
    if kind & DATA != 0 {
        let s = words::decompress(&b[..end.unwrap_or(72)]);
        return if s.is_empty() { r } else { Read { what: What::Text, text: s, ..r } };
    }
    if b[0] {
        // (all 1s after the first two: nothing to trim)
        let body = &b[2..end.filter(|e| *e > 1).unwrap_or(72)];
        let s = if b[1] { words::decompress(body) } else { huffman_text(body) };
        if !s.is_empty() {
            return Read { what: What::Text, text: s, ..r };
        }
    }
    let flag = get(&b[..3]);
    if flag == DIRECTED {
        let from = unpack_call(get(&b[3..31]) as u32, b[64]);
        let to = unpack_call(get(&b[31..59]) as u32, b[65]);
        let v = get(&b[59..64]) as u8;
        let cmd = command_name(v).to_string();
        let n = get(&b[66..]) as i32;
        let num = match n {
            0 => String::new(),
            n if v == SNR || v == HEARTBEAT_SNR => snr_text(n - 31),
            n => (n - 31).to_string(),
        };
        let shown = format!("{from}: {to}{cmd}{}{num} ", if n == 0 { "" } else { " " });
        return Read { what: What::Directed, from, to, cmd, num, text: shown, ..r };
    }
    if flag > COMPOUND_DIRECTED {
        return r;
    }
    let call = unpack_call50(get(&b[3..53]));
    let num = get(&b[53..69]) as u16;
    let more = get(&b[69..]) as usize;
    if flag == HEARTBEAT {
        let grid = unpack_grid(num & NO_GRID);
        let cq = num & 1 << 15 != 0;
        let (what, cmd, said) = if cq {
            (What::Cq, CQS[more], format!("@ALLCALL {}", CQS[more]))
        } else {
            (What::Heartbeat, "HB", "@HB HEARTBEAT".into())
        };
        return Read { what, text: format!("{call}: {said} {grid} "), from: call, cmd: cmd.into(), grid, ..r };
    }
    let (mut grid, mut cmd, mut n) = (String::new(), String::new(), String::new());
    let mut extra = String::new();
    if num <= GRIDS {
        grid = unpack_grid(num);
        extra = format!(" {grid}");
    } else if (COMMANDS_AT..NO_GRID).contains(&num) {
        let v = (num - COMMANDS_AT) as u8;
        let (v, k) = match v {
            0x80.. => (if v & 0x40 != 0 { HEARTBEAT_SNR } else { SNR }, Some(v & 63)),
            v => (v, None),
        };
        cmd = command_name(v).into();
        extra = cmd.clone();
        if let Some(k) = k {
            n = snr_text(k as i32 - 31);
            extra = format!("{cmd} {n}");
        }
    }
    if flag == COMPOUND {
        // (who sends what follows)
        return Read { what: What::Compound, text: format!("{call}: "), from: call, grid, cmd, num: n, ..r };
    }
    Read {
        what: What::CompoundDirected,
        from: INCOMPLETE.into(),
        text: format!("{call}{extra} "),
        to: call,
        cmd,
        num: n,
        grid,
    }
}
