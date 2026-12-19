//! JTTY's source atoms and their 34-bit frames: WSJT-X's lib/jtty/jtty_source_codec.f90 (pack_jtty_atom,
//! unpack_jtty_atom, render_jtty_atom and their helpers), field for field.
//!
//! A frame's 34 bits, the first the most significant: 32 of grammar, a reserved zero, the end-of-message flag. The
//! grammar's last two bits (i2) say what it is: 0 or 1 a call action (call28, n2), 2 a typed STRUCT30 exchange or
//! control (body27, family3), 3 five TEXT5 characters.

/// TEXT5's characters, by their six-bit values.
pub const ALPHABET: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ +-./?!\"#$%,&*()_'=[]{}<>|:;";

pub const ATOM_CALL: i32 = 0;
pub const ATOM_EXCH_NUM: i32 = 1;
pub const ATOM_EXCH_LOC: i32 = 2;
pub const ATOM_EXCH_PAIR: i32 = 3;
pub const ATOM_EXCH_NUM_TIME: i32 = 4;
pub const ATOM_CONTROL: i32 = 5;
pub const ATOM_GRID4: i32 = 6;
pub const ATOM_TEXT5: i32 = 7;

pub const CALL_CQ: i32 = 0;
pub const CALL_CALL: i32 = 1;
pub const CALL_TU_CQ: i32 = 2;
pub const CALL_CALL_TU: i32 = 3;
pub const CALL_CALL_AGN: i32 = 4;
pub const CALL_TU_NOW: i32 = 5;

pub const ROLE_FIELD_ONLY: i32 = 0;
pub const ROLE_FULL: i32 = 1;

pub const NUM_SERIAL: i32 = 0;
pub const NUM_CQ_ZONE: i32 = 1;
pub const NUM_ITU_ZONE: i32 = 2;
pub const NUM_AGE: i32 = 3;
pub const NUM_POWER: i32 = 4;
pub const NUM_CHECK: i32 = 5;
pub const NUM_LICENSE_YEAR: i32 = 6;
pub const NUM_GENERIC: i32 = 7;

pub const LOC_STATE_PROVINCE: i32 = 0;
pub const LOC_SECTION: i32 = 1;
pub const LOC_COUNTRY_PREFIX: i32 = 2;
pub const LOC_QTH: i32 = 3;
pub const LOC_ADMIN_CODE: i32 = 4;

pub const PAIR_ZONE_LOC3: i32 = 0;
pub const PAIR_CLASS_SECTION: i32 = 1;

const MISC_CONTROL: u64 = 0;
const MISC_GRID4: u64 = 1;

/// The CONTROL phrases, by id.
pub const CONTROL_TEXT: [&str; 18] = [
    "AGN?", "CALL?", "AGN CALL", "NR?", "AGN NR", "EXCH?", "STATE?", "SECTION?", "ZONE?", "GRID?", "RPRT?", "QSL TU",
    "TU", "QRZ?", "QSO B4", "WAIT", "NIL?", "OK?",
];

/// packjt77_grammar's PACK77_ARRL_SECTIONS (the ARRL/RAC sections, 1-based in the frames).
pub const ARRL_SECTIONS: [&str; 86] = [
    "AB", "AK", "AL", "AR", "AZ", "BC", "CO", "CT", "DE", "EB", "EMA", "ENY", "EPA", "EWA", "GA", "GH", "IA", "ID",
    "IL", "IN", "KS", "KY", "LA", "LAX", "NS", "MB", "MDC", "ME", "MI", "MN", "MO", "MS", "MT", "NC", "ND", "NE",
    "NFL", "NH", "NL", "NLI", "NM", "NNJ", "NNY", "TER", "NTX", "NV", "OH", "OK", "ONE", "ONN", "ONS", "OR", "ORG",
    "PAC", "PR", "QC", "RI", "SB", "SC", "SCV", "SD", "SDG", "SF", "SFL", "SJV", "SK", "SNJ", "STX", "SV", "TN", "UT",
    "VA", "VI", "VT", "WCF", "WI", "WMA", "WNY", "WPA", "WTX", "WV", "WWA", "WY", "DX", "PE", "NB",
];

const BASE36: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// A source atom, as jtty_source_atom: `text` is the call, the location token, the class letter, the grid or the five
/// characters (Fortran's character(len=13), its trailing blanks not kept).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atom {
    pub kind: i32,
    pub subtype: i32,
    pub role: i32,
    pub value: i32,
    pub value2: i32,
    pub text: String,
}

impl Default for Atom {
    fn default() -> Atom {
        Atom { kind: -1, subtype: 0, role: ROLE_FIELD_ONLY, value: 0, value2: 0, text: String::new() }
    }
}

/// A frame: the 34 bits, bit 1 the most significant of the low 34.
pub type Frame = u64;

/// The frame as WSJT-X writes it: 34 '0'/'1' characters.
pub fn frame_string(f: Frame) -> String {
    format!("{f:034b}")
}

/// Fortran's character(len=13) assignment: truncated to 13, trailing blanks dropped.
fn text13(s: &str) -> String {
    let s: String = s.chars().take(13).collect();
    s.trim_end_matches(' ').to_string()
}

pub fn call_atom(action: i32, call: &str) -> Atom {
    Atom { kind: ATOM_CALL, subtype: action, text: text13(call), ..Atom::default() }
}
pub fn exch_num_atom(role: i32, kind: i32, value: i32) -> Atom {
    Atom { kind: ATOM_EXCH_NUM, role, subtype: kind, value, ..Atom::default() }
}
pub fn exch_loc_atom(role: i32, kind: i32, token: &str) -> Atom {
    Atom { kind: ATOM_EXCH_LOC, role, subtype: kind, text: text13(token), ..Atom::default() }
}
pub fn zone_loc_atom(zone: i32, token: &str) -> Atom {
    Atom { kind: ATOM_EXCH_PAIR, subtype: PAIR_ZONE_LOC3, value: zone, text: text13(token), ..Atom::default() }
}
pub fn class_section_atom(count: i32, class: &str, section_index: i32) -> Atom {
    Atom {
        kind: ATOM_EXCH_PAIR,
        subtype: PAIR_CLASS_SECTION,
        value: count,
        value2: section_index,
        text: text13(class),
        ..Atom::default()
    }
}
pub fn exch_num_time_atom(role: i32, serial: i32, minute_of_day: i32) -> Atom {
    Atom { kind: ATOM_EXCH_NUM_TIME, role, value: serial, value2: minute_of_day, ..Atom::default() }
}
pub fn control_atom(phrase_id: i32) -> Atom {
    Atom { kind: ATOM_CONTROL, subtype: phrase_id, ..Atom::default() }
}
pub fn grid4_atom(role: i32, grid: &str) -> Atom {
    Atom { kind: ATOM_GRID4, role, text: text13(grid), ..Atom::default() }
}
/// jtty_text5_atom: the first five characters (fewer: blank-padded when packed).
pub fn text5_atom(text: &str) -> Atom {
    Atom {
        kind: ATOM_TEXT5,
        text: text.chars().take(5).collect::<String>().trim_end_matches(' ').to_string(),
        ..Atom::default()
    }
}

/// The atom's text as Fortran's blank-padded character(len=13), or as many characters as `n`.
fn padded(s: &str, n: usize) -> Vec<u8> {
    let mut v: Vec<u8> = s.bytes().take(n).collect();
    v.resize(n, b' ');
    v
}

fn source_index(c: u8) -> Option<u64> {
    ALPHABET.iter().position(|&a| a == c).map(|i| i as u64)
}

fn valid_role(role: i32) -> bool {
    role == ROLE_FIELD_ONLY || role == ROLE_FULL
}

pub fn valid_number(kind: i32, value: i32) -> bool {
    let mut ok = (0..=7).contains(&kind) && (0..=131071).contains(&value);
    if !ok {
        return false;
    }
    if kind == NUM_CQ_ZONE {
        ok = (1..=40).contains(&value);
    }
    if kind == NUM_ITU_ZONE {
        ok = (1..=90).contains(&value);
    }
    if kind == NUM_LICENSE_YEAR {
        ok = value <= 9999;
    }
    ok
}

/// chkcall.f90: whether `w` (Fortran's character(len=13)) could be a standard or compound call.
pub fn chkcall(w: &str) -> bool {
    let w = padded(w, 13);
    let n1 = w.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
    let has = |c: u8| w.contains(&c);
    if n1 > 11 || has(b'.') || has(b'+') || has(b'-') || has(b'?') {
        return false;
    }
    let i0 = w.iter().position(|&c| c == b'/').map_or(0, |i| i + 1); // 1-based, 0 none
    if n1 > 6 && i0 == 0 {
        return false;
    }
    if (i0 as i64 - 1).max(n1 as i64 - i0 as i64) > 6 {
        return false;
    }
    let mut bc: Vec<u8> = w[..6].to_vec();
    if i0 >= 2 && i0 < n1 {
        if i0 - 1 <= n1 - i0 {
            bc = w[i0..n1].to_vec();
        } else {
            bc = w[..i0 - 1].to_vec();
        }
        bc.resize(6.max(bc.len()), b' ');
    }
    let nbc = bc.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
    if nbc > 6 {
        return false;
    }
    let letter = |c: u8| c.is_ascii_uppercase();
    let digit = |c: u8| c.is_ascii_digit();
    if !letter(bc[0]) && !letter(bc[1]) {
        return false;
    }
    if bc[0] == b'Q' && &bc[..5] != b"QU1RK" {
        return false;
    }
    let mut i1 = 0;
    if digit(bc[1]) {
        i1 = 2;
    }
    if digit(bc[2]) {
        i1 = 3;
    }
    if i1 == 0 || i1 == nbc {
        return false;
    }
    let mut n = 0;
    for &c in &bc[i1..nbc] {
        if !c.is_ascii_uppercase() {
            return false;
        }
        n += 1;
    }
    (1..=3).contains(&n)
}

/// standard_call: a call a 28-bit call field carries exactly (chkcall's shape, no '/', not Q, letters and digits
/// only, and a pack28/unpack28 round trip).
pub fn standard_call(call: &str) -> bool {
    let work = text13(call);
    if !chkcall(&work) || work.contains('/') || work.starts_with('Q') {
        return false;
    }
    if !work.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
        return false;
    }
    let (ok, back) = ft::unpack28(ft::pack28(&work));
    ok && back == work
}

/// pack_base36: a two- or three-character token's value (a three-character one with a leading zero refused).
fn pack_base36(token: &[u8]) -> Option<u64> {
    if token.len() != 2 && token.len() != 3 {
        return None;
    }
    let mut v = 0u64;
    for &c in token {
        v = 36 * v + BASE36.iter().position(|&b| b == c)? as u64;
    }
    if token.len() == 3 && v < 36 * 36 {
        return None;
    }
    Some(v)
}

fn unpack_base36(value: u64, n: usize) -> String {
    let mut t = vec![b' '; n];
    let mut w = value;
    for i in (0..n).rev() {
        t[i] = BASE36[(w % 36) as usize];
        w /= 36;
    }
    String::from_utf8(t).unwrap()
}

/// grid4_to_index (its text Fortran's 13 characters: exactly four, AA00..RR99).
fn grid4_to_index(grid: &str) -> Option<u64> {
    let g = padded(grid, 13);
    let n = g.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
    if n != 4 {
        return None;
    }
    let a = g[0] as i32 - b'A' as i32;
    let b = g[1] as i32 - b'A' as i32;
    let c = g[2] as i32 - b'0' as i32;
    let d = g[3] as i32 - b'0' as i32;
    if (0..18).contains(&a) && (0..18).contains(&b) && (0..10).contains(&c) && (0..10).contains(&d) {
        Some((((a * 18 + b) * 10 + c) * 10 + d) as u64)
    } else {
        None
    }
}

fn index_to_grid4(index: u64) -> String {
    let mut w = index;
    let d = w % 10;
    w /= 10;
    let c = w % 10;
    w /= 10;
    let b = w % 18;
    let a = w / 18;
    String::from_utf8(vec![b'A' + a as u8, b'A' + b as u8, b'0' + c as u8, b'0' + d as u8]).unwrap()
}

/// The length of the atom's text, as len_trim of its 13 characters.
fn len_trim(s: &str) -> usize {
    padded(s, 13).iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1)
}

fn finish_struct(body: u64, family: u64) -> u64 {
    4 * (8 * body + family) + 2
}

/// pack_jtty_atom: the atom's frame, its end-of-message flag `eom`; None if the atom is not valid.
pub fn pack_atom(atom: &Atom, eom: bool) -> Option<Frame> {
    let n32: u64 = match atom.kind {
        ATOM_CALL => {
            if !(0..=5).contains(&atom.subtype) {
                return None;
            }
            let call = text13(&atom.text);
            if !standard_call(&call) {
                return None;
            }
            let n28 = ft::pack28(&call);
            let (ok, back) = ft::unpack28(n28);
            if !ok || back != call {
                return None;
            }
            let (i2, n2) = if atom.subtype <= 3 { (0u64, atom.subtype as u64) } else { (1, atom.subtype as u64 - 4) };
            ((n28 as u64) << 4) + 4 * n2 + i2
        }
        ATOM_EXCH_NUM => {
            if !valid_role(atom.role) || !valid_number(atom.subtype, atom.value) {
                return None;
            }
            let body = ((atom.role as u64) << 26) + ((atom.subtype as u64) << 22) + ((atom.value as u64) << 5);
            finish_struct(body, 0)
        }
        ATOM_EXCH_LOC => {
            if !valid_role(atom.role) || !(0..=4).contains(&atom.subtype) {
                return None;
            }
            let n = len_trim(&atom.text);
            if n != 2 && n != 3 {
                return None;
            }
            let token = pack_base36(&padded(&atom.text, n))?;
            let body =
                ((atom.role as u64) << 26) + ((atom.subtype as u64) << 22) + (((n - 2) as u64) << 21) + (token << 5);
            finish_struct(body, 1)
        }
        ATOM_EXCH_PAIR => {
            let pair_data = match atom.subtype {
                PAIR_ZONE_LOC3 => {
                    if !(1..=40).contains(&atom.value) {
                        return None;
                    }
                    let n = len_trim(&atom.text);
                    if n != 2 && n != 3 {
                        return None;
                    }
                    let token = pack_base36(&padded(&atom.text, n))?;
                    ((atom.value as u64) << 17) + (((n - 2) as u64) << 16) + token
                }
                PAIR_CLASS_SECTION => {
                    if !(1..=32).contains(&atom.value) {
                        return None;
                    }
                    if !(1..=86).contains(&atom.value2) || len_trim(&atom.text) != 1 {
                        return None;
                    }
                    let class = padded(&atom.text, 1)[0] as i32 - b'A' as i32;
                    if !(0..=5).contains(&class) {
                        return None;
                    }
                    ((atom.value as u64) << 17) + ((class as u64) << 14) + ((atom.value2 as u64) << 7)
                }
                _ => return None,
            };
            let body = ((atom.subtype as u64) << 24) + (pair_data << 1);
            finish_struct(body, 2)
        }
        ATOM_EXCH_NUM_TIME => {
            if !valid_role(atom.role) || !(0..=16383).contains(&atom.value) || !(0..=1439).contains(&atom.value2) {
                return None;
            }
            let body = ((atom.role as u64) << 26) + ((atom.value as u64) << 12) + ((atom.value2 as u64) << 1);
            finish_struct(body, 3)
        }
        ATOM_CONTROL => {
            if !(0..=17).contains(&atom.subtype) {
                return None;
            }
            let body = (MISC_CONTROL << 23) + ((atom.subtype as u64) << 16);
            finish_struct(body, 4)
        }
        ATOM_GRID4 => {
            if !valid_role(atom.role) {
                return None;
            }
            let g = grid4_to_index(&atom.text)?;
            let data = ((atom.role as u64) << 22) + (g << 7);
            finish_struct((MISC_GRID4 << 23) + data, 4)
        }
        ATOM_TEXT5 => {
            let t = padded(&atom.text, 5);
            let mut top30 = 0u64;
            for &c in &t {
                top30 = 64 * top30 + source_index(c)?;
            }
            4 * top30 + 3
        }
        _ => return None,
    };
    Some((n32 << 2) | eom as u64)
}

fn bits(v: u64, pos: u32, len: u32) -> u64 {
    (v >> pos) & ((1u64 << len) - 1)
}

/// unpack_jtty_atom: the frame's atom and its end-of-message flag; None if it is not a valid source word.
pub fn unpack_atom(frame: Frame) -> Option<(Atom, bool)> {
    if frame >> 34 != 0 || frame & 2 != 0 {
        return None;
    }
    let n32 = frame >> 2;
    if n32 == 0 {
        return None;
    }
    let top30 = n32 >> 2;
    let i2 = n32 & 3;
    let mut atom = Atom::default();
    match i2 {
        0 | 1 => {
            let n28 = (n32 >> 4) as i32;
            let n2 = ((n32 >> 2) & 3) as i32;
            if i2 == 1 && n2 > 1 {
                return None;
            }
            let (ok, call) = ft::unpack28(n28);
            if !ok || !standard_call(&call) {
                return None;
            }
            atom = call_atom(if i2 == 0 { n2 } else { n2 + 4 }, &call);
        }
        2 => {
            let family = top30 & 7;
            let body = top30 >> 3;
            match family {
                0 => {
                    atom.kind = ATOM_EXCH_NUM;
                    atom.role = bits(body, 26, 1) as i32;
                    atom.subtype = bits(body, 22, 4) as i32;
                    atom.value = bits(body, 5, 17) as i32;
                    if bits(body, 0, 5) != 0 || !valid_number(atom.subtype, atom.value) {
                        return None;
                    }
                }
                1 => {
                    atom.kind = ATOM_EXCH_LOC;
                    atom.role = bits(body, 26, 1) as i32;
                    atom.subtype = bits(body, 22, 4) as i32;
                    let n = bits(body, 21, 1) as u32 + 2;
                    let token = bits(body, 5, 16);
                    if bits(body, 0, 5) != 0 || atom.subtype > 4 || token >= 36u64.pow(n) {
                        return None;
                    }
                    if n == 3 && token < 36 * 36 {
                        return None;
                    }
                    atom.text = unpack_base36(token, n as usize);
                }
                2 => {
                    atom.kind = ATOM_EXCH_PAIR;
                    atom.subtype = bits(body, 24, 3) as i32;
                    let pair = bits(body, 1, 23);
                    if bits(body, 0, 1) != 0 {
                        return None;
                    }
                    match atom.subtype {
                        PAIR_ZONE_LOC3 => {
                            atom.value = bits(pair, 17, 6) as i32;
                            let n = bits(pair, 16, 1) as u32 + 2;
                            let token = bits(pair, 0, 16);
                            if !(1..=40).contains(&atom.value) || token >= 36u64.pow(n) {
                                return None;
                            }
                            if n == 3 && token < 36 * 36 {
                                return None;
                            }
                            atom.text = unpack_base36(token, n as usize);
                        }
                        PAIR_CLASS_SECTION => {
                            atom.value = bits(pair, 17, 6) as i32;
                            let class = bits(pair, 14, 3) as u8;
                            atom.value2 = bits(pair, 7, 7) as i32;
                            if !(1..=32).contains(&atom.value) || class > 5 {
                                return None;
                            }
                            if !(1..=86).contains(&atom.value2) || bits(pair, 0, 7) != 0 {
                                return None;
                            }
                            atom.text = ((b'A' + class) as char).to_string();
                        }
                        _ => return None,
                    }
                }
                3 => {
                    atom.kind = ATOM_EXCH_NUM_TIME;
                    atom.role = bits(body, 26, 1) as i32;
                    atom.value = bits(body, 12, 14) as i32;
                    atom.value2 = bits(body, 1, 11) as i32;
                    if bits(body, 0, 1) != 0 || atom.value2 > 1439 {
                        return None;
                    }
                }
                4 => {
                    let sub = bits(body, 23, 4);
                    let data = bits(body, 0, 23);
                    match sub {
                        MISC_CONTROL => {
                            atom.kind = ATOM_CONTROL;
                            atom.subtype = bits(data, 16, 7) as i32;
                            if bits(data, 0, 16) != 0 || atom.subtype > 17 {
                                return None;
                            }
                        }
                        MISC_GRID4 => {
                            atom.kind = ATOM_GRID4;
                            atom.role = bits(data, 22, 1) as i32;
                            let g = bits(data, 7, 15);
                            if bits(data, 0, 7) != 0 || g >= 32400 {
                                return None;
                            }
                            atom.text = index_to_grid4(g);
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        _ => {
            atom.kind = ATOM_TEXT5;
            let t: Vec<u8> = (0..5).map(|i| ALPHABET[((top30 >> (6 * (4 - i))) & 63) as usize]).collect();
            atom.text = String::from_utf8(t).unwrap().trim_end_matches(' ').to_string();
        }
    }
    Some((atom, frame & 1 == 1))
}

fn render_role(role: i32, field: &str) -> String {
    if role == ROLE_FULL { format!("599 {field}") } else { field.to_string() }
}

fn render_number(kind: i32, value: i32) -> String {
    match kind {
        NUM_SERIAL => format!("{value:03}"),
        NUM_CQ_ZONE | NUM_ITU_ZONE | NUM_CHECK => format!("{value:02}"),
        NUM_LICENSE_YEAR => format!("{value:04}"),
        _ => value.to_string(),
    }
}

/// render_jtty_atom: the atom as a receiver shows it (a TEXT5 atom its five characters, blanks kept: the caller
/// trims), or None if it can't be rendered.
pub fn render(atom: &Atom) -> Option<String> {
    let t = text13(&atom.text);
    Some(match atom.kind {
        ATOM_CALL => match atom.subtype {
            CALL_CQ => format!("CQ {t} CQ"),
            CALL_CALL => t,
            CALL_TU_CQ => format!("TU {t} CQ"),
            CALL_CALL_TU => format!("{t} TU"),
            CALL_CALL_AGN => format!("{t} AGN?"),
            CALL_TU_NOW => format!("TU NOW {t}"),
            _ => return None,
        },
        ATOM_EXCH_NUM => {
            if !valid_role(atom.role) || !valid_number(atom.subtype, atom.value) {
                return None;
            }
            render_role(atom.role, &render_number(atom.subtype, atom.value))
        }
        ATOM_EXCH_LOC => {
            if !(0..=4).contains(&atom.subtype) {
                return None;
            }
            render_role(atom.role, &t)
        }
        ATOM_EXCH_PAIR => match atom.subtype {
            PAIR_ZONE_LOC3 => format!("599 {:02} {t}", atom.value),
            PAIR_CLASS_SECTION => {
                if !(1..=86).contains(&atom.value2) {
                    return None;
                }
                let class = padded(&atom.text, 1)[0] as char;
                format!("{}{} {}", atom.value, class, ARRL_SECTIONS[atom.value2 as usize - 1])
            }
            _ => return None,
        },
        ATOM_EXCH_NUM_TIME => {
            if !valid_role(atom.role) || !(0..=16383).contains(&atom.value) || !(0..=1439).contains(&atom.value2) {
                return None;
            }
            let time = format!("{:02}{:02}", atom.value2 / 60, atom.value2 % 60);
            render_role(atom.role, &format!("{} {time}", render_number(NUM_SERIAL, atom.value)))
        }
        ATOM_CONTROL => {
            if !(0..=17).contains(&atom.subtype) {
                return None;
            }
            CONTROL_TEXT[atom.subtype as usize].to_string()
        }
        ATOM_GRID4 => render_role(atom.role, &String::from_utf8(padded(&atom.text, 4)).unwrap()),
        ATOM_TEXT5 => String::from_utf8(padded(&atom.text, 5)).unwrap(),
        _ => return None,
    })
}

/// pack77_arrl_section_index: a section's index by its first three characters (a shorter word blank-padded, as
/// Fortran's words(2) is), -1 if none.
pub fn arrl_section_index(word: &str) -> i32 {
    let w = padded(word, 3);
    ARRL_SECTIONS.iter().position(|s| padded(s, 3) == w).map_or(-1, |i| i as i32 + 1)
}

/// pack_jtty_atoms: each atom's frame, the end-of-message flag on the last if `is_final`; None if there are none,
/// more than 16, or one is invalid.
pub fn pack_atoms(atoms: &[Atom], is_final: bool) -> Option<Vec<Frame>> {
    if atoms.is_empty() || atoms.len() > 16 {
        return None;
    }
    let n = atoms.len();
    atoms.iter().enumerate().map(|(i, a)| pack_atom(a, i + 1 == n && is_final)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// jtty_source_encoding.txt's representative vectors (bits 1-34).
    #[test]
    fn the_specification_s_vectors() {
        let v: [(Atom, bool, &str); 10] = [
            (call_atom(CALL_CQ, "K1ABC"), true, "0000100110111101111000110101000001"),
            (exch_num_atom(ROLE_FULL, NUM_SERIAL, 123), false, "1000000000000001111011000000001000"),
            (exch_num_atom(ROLE_FULL, NUM_SERIAL, 123), true, "1000000000000001111011000000001001"),
            (exch_loc_atom(ROLE_FULL, LOC_STATE_PROVINCE, "CA"), true, "1000000000000110111010000000011001"),
            (zone_loc_atom(5, "NWT"), true, "0000001011011110010000110100101001"),
            (class_section_atom(1, "D", arrl_section_index("EMA")), true, "0010000010110001011000000000101001"),
            (exch_num_time_atom(ROLE_FULL, 156, 17 * 60 + 49), true, "1000000100111001000010110100111001"),
            (control_atom(0), true, "0000000000000000000000000001001001"),
            (grid4_atom(ROLE_FIELD_ONLY, "FN42"), true, "0001001010000110011000000001001001"),
            (text5_atom("HELLO"), true, "0100010011100101010101010110001101"),
        ];
        let renders = [
            "CQ K1ABC CQ",
            "599 123",
            "599 123",
            "599 CA",
            "599 05 NWT",
            "1D EMA",
            "599 156 1749",
            "AGN?",
            "FN42",
            "HELLO",
        ];
        for ((a, eom, bits), r) in v.iter().zip(renders) {
            let f = pack_atom(a, *eom).unwrap_or_else(|| panic!("{a:?} packs"));
            assert_eq!(frame_string(f), *bits, "{a:?}");
            let (back, e) = unpack_atom(f).unwrap();
            assert_eq!(e, *eom);
            assert_eq!(render(&back).unwrap(), r);
        }
    }

    #[test]
    fn invalid_words_refused() {
        // all-zero grammar, the reserved bit, reserved families, out-of-range fields
        assert!(unpack_atom(0).is_none() && unpack_atom(1).is_none());
        assert!(unpack_atom(pack_atom(&control_atom(0), false).unwrap() | 2).is_none());
        assert!(unpack_atom(finish_struct(0, 5) << 2).is_none());
        assert!(unpack_atom(((finish_struct(18 << 16, 4)) << 2) as Frame).is_none());
        assert!(pack_atom(&control_atom(18), false).is_none());
        assert!(pack_atom(&exch_num_atom(0, NUM_CQ_ZONE, 41), false).is_none());
        assert!(pack_atom(&exch_num_atom(0, NUM_LICENSE_YEAR, 10000), false).is_none());
        assert!(pack_atom(&exch_loc_atom(1, LOC_QTH, "0AB"), false).is_none());
        assert!(pack_atom(&grid4_atom(0, "SS00"), false).is_none());
        assert!(pack_atom(&class_section_atom(33, "A", 11), false).is_none());
        assert!(pack_atom(&class_section_atom(1, "G", 11), false).is_none());
        assert!(pack_atom(&call_atom(CALL_CQ, "K1ABC/P"), false).is_none());
        assert!(pack_atom(&call_atom(CALL_CQ, "QA1ABC"), false).is_none());
        assert!(pack_atom(&text5_atom("ab"), false).is_none());
    }

    #[test]
    fn calls() {
        for c in ["K1ABC", "W9XYZ", "M9PSY", "JA6DEF", "9A1A", "G4XYZ", "VE3ABC", "KA1ABC"] {
            assert!(standard_call(c), "{c}");
        }
        for c in ["K1ABC/P", "QU1RK", "ABCDEF", "1ABC", "K1ABCDE", "", "K1"] {
            assert!(!standard_call(c), "{c}");
        }
        assert!(chkcall("VP2/KF2GHI") && !standard_call("VP2/KF2GHI"));
        assert_eq!(arrl_section_index("EMA"), 11);
        assert_eq!(arrl_section_index("NB"), 86);
        assert_eq!(arrl_section_index("EMAX"), 11);
        assert_eq!(arrl_section_index("XX"), -1);
    }
}
