//! What a line of typed text starts with: a call, a command, a grid, a number, a heartbeat or CQ. (varicode.cpp's
//! regular expressions, written out: each takes the start of the text and says how much of it it is.)

/// The commands as they may be typed, in the order they're tried; `true`: a space or the end must follow.
const COMMANDS: [(&str, bool); 28] = [
    ("AGN?", false),
    ("QSL?", false),
    ("HW CPY?", false),
    ("MSG TO:", false),
    ("SNR?", false),
    ("INFO?", false),
    ("GRID?", false),
    ("STATUS?", false),
    ("QUERY MSGS?", false),
    ("HEARING?", false),
    ("STATUS", true),
    ("HEARING", true),
    ("QUERY CALL", true),
    ("QUERY MSGS", true),
    ("QUERY", true),
    ("CMD", true),
    ("MSG", true),
    ("NACK", true),
    ("ACK", true),
    ("73", true),
    ("YES", true),
    ("NO", true),
    ("HEARTBEAT SNR", true),
    ("SNR", true),
    ("QSL", true),
    ("RR", true),
    ("SK", true),
    ("FB", true),
];
/// (and these, after them)
const COMMANDS2: [(&str, bool); 3] = [("INFO", true), ("GRID", true), ("DIT DIT", true)];

fn space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn call_char(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'/'
}

fn word_char(c: Option<&u8>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

/// A call (or a group: "@NAME") at the start: its length, 0 if none.
pub fn call(s: &str) -> usize {
    let b = s.as_bytes();
    let at = (b.first() == Some(&b'@')) as usize;
    let n = b[at..].iter().take_while(|c| call_char(**c)).count();
    if n == 0 { 0 } else { at + n }
}

/// A command at the start, the space before it included: its length, 0 if none. A space alone is one: "to this call".
pub fn command(s: &str) -> usize {
    let b = s.as_bytes();
    let try_at = |at: usize| -> Option<usize> {
        let r = &b[at..];
        for (c, ends) in COMMANDS.iter().chain(&COMMANDS2) {
            let after = &r[c.len().min(r.len())..];
            if r.starts_with(c.as_bytes()) && (!ends || after.first().is_none_or(|c| *c == b' ') || after == b"\n") {
                return Some(at + c.len());
            }
        }
        r.first().is_some_and(|c| b"?> ".contains(c)).then_some(at + 1)
    };
    let spaced = b.first().is_some_and(|c| space(*c));
    (if spaced { try_at(1) } else { None }).or_else(|| try_at(0)).unwrap_or(0)
}

/// A number of up to two figures at the start (−31 to 31, a sign and a space before it allowed): its length, 0 if none.
pub fn number(s: &str) -> usize {
    let b = s.as_bytes();
    let from = |at: usize| -> Option<usize> {
        let at = at + b.get(at).is_some_and(|c| b"+-".contains(c)) as usize;
        let d = |i: usize| b.get(i).copied().filter(u8::is_ascii_digit);
        match (d(at)?, d(at + 1)) {
            (b'3', Some(b'0' | b'1')) | (b'0'..=b'2', Some(_)) => Some(at + 2),
            _ => Some(at + 1),
        }
    };
    let spaced = b.first().is_some_and(|c| space(*c));
    (if spaced { from(1) } else { None }).or_else(|| from(0)).unwrap_or(0)
}

/// Four characters of a locator (AA00, fields A to R) at the start.
pub fn grid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 4 && b[..2].iter().all(|c| (b'A'..=b'R').contains(c)) && b[2..4].iter().all(u8::is_ascii_digit)
}

/// A heartbeat or CQ at the start ("HB IO91", "@ALLCALL CQ CQ CQ IO91").
pub struct Hail<'a> {
    pub kind: &'a str,
    pub grid: &'a str,
    /// How much of the text it is.
    pub len: usize,
}

/// The hails, in the order they're tried.
const HAILS: [&str; 10] =
    ["CQ CQ CQ", "CQ DX", "CQ QRP", "CQ CONTEST", "CQ FIELD", "CQ FD", "CQ CQ", "CQ", "HB", "HEARTBEAT"];

pub fn hail(s: &str) -> Option<Hail<'_>> {
    let b = s.as_bytes();
    let skip = |at: usize| at + b[at..].iter().take_while(|c| space(**c)).count();
    let mut at = skip(0);
    for g in ["@ALLCALL", "@HB"] {
        let e = at + g.len();
        if s[at..].starts_with(g) && skip(e) > e {
            at = skip(e);
            break;
        }
    }
    for h in HAILS {
        let e = at + h.len();
        if !s[at..].starts_with(h) {
            continue;
        }
        if h == "HEARTBEAT" && skip(e) > e && s[skip(e)..].starts_with("SNR") {
            continue;
        }
        if b.get(e).is_some_and(|c| space(*c)) && grid(&s[e + 1..]) && !word_char(b.get(e + 5)) {
            return Some(Hail { kind: h, grid: &s[e + 1..e + 5], len: e + 5 });
        }
        if !word_char(b.get(e)) {
            return Some(Hail { kind: h, grid: "", len: e });
        }
    }
    None
}

/// A call as it may stand anywhere in text, at `at`: where it ends. (compound_callsign_pattern, which takes as much as
/// it can and gives back until a word ends there.)
pub fn loose_call(s: &str, at: usize) -> Option<usize> {
    let b = s.as_bytes();
    let run = |from: usize, max: usize| b[from.min(b.len())..].iter().take(max).take_while(|c| call_char(**c)).count();
    let slash = |i: usize| (b.get(i) == Some(&b'/')) as usize;
    let ends = |i: usize| word_char(b.get(i)) != (i > 0 && word_char(b.get(i - 1)));
    let from = |at: usize| -> Option<usize> {
        let first = *b.get(at)?;
        if !call_char(first) && first != b'@' {
            return None;
        }
        let p = at + 1;
        for n1 in (0..=run(p, 2)).rev() {
            for s1 in (0..=slash(p + n1)).rev() {
                let p = p + n1 + s1;
                for n2 in (0..=run(p, 3)).rev() {
                    for s2 in (0..=slash(p + n2)).rev() {
                        let p = p + n2 + s2;
                        for n3 in (0..=run(p, 3)).rev() {
                            if ends(p + n3) {
                                return Some(p + n3);
                            }
                        }
                    }
                }
            }
        }
        None
    };
    (if b.get(at) == Some(&b'@') { from(at + 1) } else { None }).or_else(|| from(at))
}

/// The first locator (4, 6, 8 ... characters) in some text; "RR73" isn't one.
pub fn find_grid(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let field = |i: usize| b.get(i).is_some_and(|c| (b'A'..=b'X').contains(c));
    let fig = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let mut i = 0;
    while i + 4 <= b.len() {
        if !(field(i) && field(i + 1) && fig(i + 2) && fig(i + 3)) {
            i += 1;
            continue;
        }
        let mut e = i + 4;
        // (([A-X]{2}[0-9]{2}([A-X]{2}([0-9]{2})?)*)+)
        loop {
            if field(e) && field(e + 1) {
                e += 2;
                if fig(e) && fig(e + 1) {
                    e += 2;
                }
            } else {
                break;
            }
        }
        if &s[i..e] != "RR73" {
            return Some(&s[i..e]);
        }
        i = e;
    }
    None
}
