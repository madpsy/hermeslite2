//! Text to the fewest frames: WSJT-X's lib/jtty/jtty_mod.f90 (pack_jtty with normalize_jtty_message,
//! normalize_serials and the dynamic program's consider, offer and try_compact), step for step.
//!
//! The text is folded into the source alphabet (upper case, single spaces, '#' for anything else); under the RTTY
//! Roundup profile a number after "599" is respelled as a serial. Then, from the end, each character offset takes
//! the cheapest of a TEXT5 frame (its next five characters) and, at a word's start, every structured atom whose
//! rendering is exactly the text there (and a following space, which it supplies): calls, control phrases, numbers,
//! grids, locations and class/section pairs. Ties go to a structured atom, then the longer span, then the lower
//! kind/subtype/role.

use crate::codec::*;

pub const MAX_FRAMES: usize = 16;
/// The message field's width (Fortran's character*80).
pub const MESSAGE_LENGTH: usize = 80;

/// The exchange profiles (JTTY_EXCHANGE_*, WSJT-X's NativeExchangeProfile).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Profile {
    #[default]
    Unknown = 0,
    FieldDay = 1,
    RttyRoundup = 2,
}

impl Profile {
    pub fn from_index(i: i32) -> Option<Profile> {
        match i {
            0 => Some(Profile::Unknown),
            1 => Some(Profile::FieldDay),
            2 => Some(Profile::RttyRoundup),
            _ => None,
        }
    }
}

/// A message packed: its frames, each frame's 1-based start column in `text`, and `text`, the normalised message the
/// frames carry (what genjtty_text_c writes back).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packed {
    pub frames: Vec<Frame>,
    pub starts: Vec<usize>,
    pub text: String,
}

fn jchar(c: u8) -> bool {
    ALPHABET.contains(&c)
}

/// normalize_jtty_message: NUL and '~' to space, a-z to upper case, anything outside the alphabet to '#', leading
/// and repeated spaces dropped (a single trailing one may stay: the caller trims). `raw` is the 80-column field.
pub fn normalize_message(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(MESSAGE_LENGTH);
    let mut last_space = true;
    for &c0 in raw.iter().take(MESSAGE_LENGTH) {
        let mut c = c0;
        if c == 0 || c == b'~' {
            c = b' ';
        }
        if c.is_ascii_lowercase() {
            c -= 32;
        }
        if !jchar(c) {
            c = b'#';
        }
        if c == b' ' {
            if last_space {
                continue;
            }
            out.push(b' ');
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    out
}

fn len_trim(s: &[u8]) -> usize {
    s.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1)
}

/// decimal_value: one to six decimal digits, 0..=131071.
fn decimal_value(text: &[u8]) -> Option<i32> {
    if text.is_empty() || text.len() > 6 || !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let v = text.iter().fold(0i32, |v, &c| 10 * v + (c - b'0') as i32);
    (v <= 131071).then_some(v)
}

/// The word of `msg[..length]` (0-based) starting at `first`: its last index (inclusive), as index(msg(first:length),' ').
fn word_end(msg: &[u8], first: usize, length: usize) -> usize {
    match msg[first..length].iter().position(|&c| c == b' ') {
        None => length - 1,
        Some(p) => first + p - 1,
    }
}

/// normalize_serials (RTTY Roundup): each number after a whole "599" respelled as a serial ("599 005"); None if the
/// result is longer than the field.
fn normalize_serials(msg: &[u8]) -> Option<Vec<u8>> {
    let length = len_trim(msg);
    let mut result: Vec<u8> = Vec::new();
    let mut first = 0usize;
    while first < length {
        let last = word_end(msg, first, length);
        let mut rendered: Vec<u8> = msg[first..=last].to_vec();
        let mut next = last + 2;
        if rendered == b"599" && next < length {
            let last_field = word_end(msg, next, length);
            if let Some(v) = decimal_value(&msg[next..=last_field]) {
                rendered = render(&exch_num_atom(ROLE_FULL, NUM_SERIAL, v))?.into_bytes();
                next = last_field + 2;
            }
        }
        if first == 0 {
            result = rendered[..len_trim(&rendered)].to_vec();
        } else {
            let n = len_trim(&result);
            result.truncate(n);
            result.push(b' ');
            result.extend_from_slice(&rendered[..len_trim(&rendered)]);
        }
        if len_trim(&result) > MESSAGE_LENGTH {
            return None;
        }
        first = next;
    }
    Some(result)
}

const INF: usize = 999;

struct Dp<'a> {
    msg: &'a [u8],
    n: usize,
    profile: Profile,
    /// 1-based as the reference's, index n+1 the end.
    dp: Vec<usize>,
    successor: Vec<usize>,
    choice: Vec<Atom>,
    ipos: usize,
}

impl Dp<'_> {
    fn consider(&mut self, atom: Atom, next: usize) {
        let ipos = self.ipos;
        let cost = 1 + self.dp[next];
        if cost > MAX_FRAMES || cost > self.dp[ipos] {
            return;
        }
        let rank = (atom.kind == ATOM_TEXT5) as i32;
        let best = &self.choice[ipos];
        let best_rank = (best.kind == ATOM_TEXT5) as i32;
        let key = 100 * atom.kind + 2 * atom.subtype + atom.role;
        let best_key = 100 * best.kind + 2 * best.subtype + best.role;
        if cost == self.dp[ipos] {
            if rank > best_rank {
                return;
            }
            if rank == best_rank {
                if next < self.successor[ipos] {
                    return;
                }
                if next == self.successor[ipos] && key >= best_key {
                    return;
                }
            }
        }
        self.dp[ipos] = cost;
        self.successor[ipos] = next;
        self.choice[ipos] = atom;
    }

    fn offer(&mut self, atom: Atom) {
        let Some(frame) = pack_atom(&atom, false) else { return };
        let Some((decoded, _)) = unpack_atom(frame) else { return };
        let Some(rendered) = render(&decoded) else { return };
        let r = rendered.as_bytes();
        let length = len_trim(r);
        if length == 0 {
            return;
        }
        let ipos = self.ipos;
        let last = ipos + length - 1;
        if last > self.n {
            return;
        }
        if self.msg[ipos - 1..last] != r[..length] {
            return;
        }
        let mut next = self.n + 1;
        if last < self.n {
            if self.msg[last] != b' ' {
                return;
            }
            // Structured frames supply exactly one following separator column.
            next = last + 2;
        }
        self.consider(atom, next);
    }

    fn try_compact(&mut self) {
        let n = self.n;
        let msg = self.msg;
        let mut words: Vec<Vec<u8>> = Vec::new();
        let mut first = self.ipos; // 1-based
        for _ in 0..3 {
            if first > n {
                break;
            }
            let last = word_end(msg, first - 1, n) + 1; // 1-based inclusive
            words.push(msg[first - 1..last].to_vec());
            first = last + 2;
        }
        let nwords = words.len();
        let word = |j: usize| -> &[u8] { words.get(j).map_or(&[][..], |w| &w[..]) };
        let s = |b: &[u8]| String::from_utf8_lossy(b).into_owned();

        for j in 0..nwords {
            if len_trim(word(j)) > 13 {
                continue;
            }
            for action in CALL_CQ..=CALL_TU_NOW {
                self.offer(call_atom(action, &s(&word(j)[..len_trim(word(j))])));
            }
        }
        for j in 0..CONTROL_TEXT.len() as i32 {
            self.offer(control_atom(j));
        }

        for role in ROLE_FIELD_ONLY..=ROLE_FULL {
            let mut field = 0;
            if role == ROLE_FULL {
                if word(0) != b"599" || nwords < 2 {
                    continue;
                }
                field = 1;
            }
            let w = word(field);
            let length = len_trim(w);
            let numeric = decimal_value(&w[..length]);
            if let Some(v) = numeric {
                self.offer(exch_num_atom(role, NUM_GENERIC, v));
                if role == ROLE_FULL && self.profile == Profile::RttyRoundup {
                    self.offer(exch_num_atom(role, NUM_SERIAL, v));
                }
            }
            if length == 4 {
                self.offer(grid4_atom(role, &s(&w[..4])));
            }
            if role != ROLE_FULL || !(2..=3).contains(&length) {
                continue;
            }
            if !w[..length].iter().any(u8::is_ascii_uppercase) {
                continue;
            }
            self.offer(exch_loc_atom(role, LOC_QTH, &s(&w[..length])));
            if self.profile == Profile::RttyRoundup {
                self.offer(exch_loc_atom(role, LOC_STATE_PROVINCE, &s(&w[..length])));
            }
        }

        let w0 = word(0);
        let length = len_trim(w0);
        if nwords < 2 || !(2..=3).contains(&length) {
            return;
        }
        let Some(value) = decimal_value(&w0[..length - 1]) else { return };
        let section = arrl_section_index(&s(word(1)));
        self.offer(class_section_atom(value, &s(&w0[length - 1..length]), section));
    }
}

/// pack_jtty's failure: the message needs more than 16 frames, or RTTY Roundup's respelling made it longer than 80.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoesNotFit;

/// pack_jtty: `message` (at most 80 columns used) as frames under `profile`, the end-of-message flag on the last if
/// `is_final`. Ok(None): nothing to send (the normalised message is empty). Err: it doesn't fit in 16 frames, or
/// the RTTY Roundup respelling made it longer than 80.
pub fn pack(message: &[u8], profile: Profile, is_final: bool) -> Result<Option<Packed>, DoesNotFit> {
    let mut msg = normalize_message(message);
    if profile == Profile::RttyRoundup {
        msg = normalize_serials(&msg).ok_or(DoesNotFit)?;
    }
    let n = len_trim(&msg);
    msg.truncate(n);
    if n == 0 {
        return Ok(None);
    }
    let mut d = Dp {
        msg: &msg,
        n,
        profile,
        dp: vec![INF; n + 2],
        successor: vec![0; n + 2],
        choice: vec![Atom::default(); n + 2],
        ipos: 0,
    };
    d.dp[n + 1] = 0;
    for ipos in (1..=n).rev() {
        d.ipos = ipos;
        let inext = (n + 1).min(ipos + 5);
        let five = String::from_utf8_lossy(&msg[ipos - 1..inext - 1]).into_owned();
        d.consider(text5_atom(&five), inext);
        if ipos > 1 && msg[ipos - 2] != b' ' {
            continue;
        }
        d.try_compact();
    }
    if d.dp[1] > MAX_FRAMES {
        return Err(DoesNotFit);
    }
    let mut atoms = Vec::new();
    let mut starts = Vec::new();
    let mut ipos = 1;
    while ipos <= n {
        atoms.push(d.choice[ipos].clone());
        starts.push(ipos);
        ipos = d.successor[ipos];
    }
    let frames = pack_atoms(&atoms, is_final).ok_or(DoesNotFit)?;
    Ok(Some(Packed { frames, starts, text: String::from_utf8(msg).unwrap() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(t: &str, p: Profile) -> usize {
        pack(t.as_bytes(), p, true).unwrap().unwrap().frames.len()
    }

    /// jtty_design.md's frame counts.
    #[test]
    fn the_design_s_examples() {
        use Profile::*;
        for (t, n) in [
            ("CQ K1ABC CQ", 1),
            ("CQ KA1ABC CQ", 1),
            ("WB9XYZ", 1),
            ("WB9XYZ TU CQ KA1ABC CQ", 2),
            ("WB9XYZ 599 123", 2),
            ("599 123", 1),
            ("599 MA", 1),
            ("599 FN42", 1),
            ("1D EMA", 1),
            ("599 001", 2),
            ("599 05", 2),
            ("599 BRUCE", 2),
        ] {
            assert_eq!(frames(t, Unknown), n, "{t}");
        }
        assert_eq!(frames("599 001", RttyRoundup), 1);
        assert_eq!(frames("K1ABC 599 001", RttyRoundup), 2);
        let p = pack(b"599 05", RttyRoundup, true).unwrap().unwrap();
        assert_eq!((p.text.as_str(), p.frames.len()), ("599 005", 1));
        assert_eq!(pack(b"599 0123", RttyRoundup, true).unwrap().unwrap().text, "599 123");
    }

    #[test]
    fn limits() {
        assert_eq!(pack(b"   ", Profile::Unknown, true), Ok(None));
        assert_eq!(frames(&"X".repeat(80), Profile::Unknown), 16);
        // the eom flag only on the last frame, and only when final
        let p = pack(b"HELLO WORLD", Profile::Unknown, false).unwrap().unwrap();
        assert!(p.frames.iter().all(|f| f & 1 == 0));
        let p = pack(b"HELLO WORLD", Profile::Unknown, true).unwrap().unwrap();
        assert_eq!(p.frames.iter().map(|f| f & 1).collect::<Vec<_>>(), [0, 0, 1]);
        assert_eq!(normalize_message(b"  a~b\0c  d!\xe9"), b"A B C D!#");
    }
}
