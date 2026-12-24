//! What a SuperFox frame says: 329 bits, laid out as WSJT-X's lib/superfox/superfox_qpc_2.txt has them, to the messages
//! an operator reads ("W9XYZ KH7Z -12", "W9XYZ KH7Z RR73", "CQ KH7Z BL01", a line of free text).

use crate::code::K;

/// The message's own symbols, before its check.
pub const SYMBOLS: usize = K - 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Cq,
    /// To a hound: its report, or RR73.
    Hound,
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub fox: String,
    pub messages: Vec<(Kind, String)>,
    /// The digital signature as sent, six digits (0: none).
    pub signature: u32,
}

/// The 28-bit numbers a call may be: first the special words (CQ and the like), then 22-bit hashes of calls that don't fit,
/// then ordinary calls.
const WORDS: u32 = 2_063_592;
const HASHES: u32 = 1 << 22;
/// An empty place for a hound: 0, or the number of a call that can't be.
const NOBODY: u32 = 203_514_677;

/// Calls heard or known, for the hashes that stand for them.
#[derive(Default)]
pub struct Calls(Vec<(u32, String)>);

const MOST_CALLS: usize = 2000;
const CALL_CHARS: &[u8] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ/";
const TEXT_CHARS: &[u8] = b" 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ+-./?";

impl Calls {
    pub fn learn(&mut self, call: &str) {
        let call = call.trim_matches(['<', '>']).to_ascii_uppercase();
        let Some(h) = hash22(&call) else { return };
        self.0.retain(|(k, _)| *k != h);
        if self.0.len() >= MOST_CALLS {
            self.0.remove(0);
        }
        self.0.push((h, call));
    }

    fn find(&self, h: u32) -> String {
        self.0.iter().find(|(k, _)| *k == h).map_or("<...>".into(), |(_, c)| format!("<{c}>"))
    }
}

/// A call's 22-bit hash (as every 77-bit mode's), or None when it isn't one.
fn hash22(call: &str) -> Option<u32> {
    if !(3..=11).contains(&call.len()) {
        return None;
    }
    let mut n = 0u64;
    for i in 0..11 {
        let c = call.as_bytes().get(i).copied().unwrap_or(b' ');
        n = 38 * n + CALL_CHARS.iter().position(|&k| k == c)? as u64;
    }
    Some((n.wrapping_mul(47_055_833_459) >> 42) as u32)
}

/// `n` in as many characters of `set` as there are places, as text.
fn digits(mut n: u128, places: usize, set: &[u8]) -> String {
    let mut s = vec![b' '; places];
    for c in s.iter_mut().rev() {
        *c = set[(n % set.len() as u128) as usize];
        n /= set.len() as u128;
    }
    String::from_utf8(s).unwrap_or_default()
}

/// The call of a 28-bit number; None: not one that can be.
fn call28(n: u32, calls: &Calls) -> Option<String> {
    if n < WORDS {
        return None;
    }
    let Some(n) = (n - WORDS).checked_sub(HASHES) else { return Some(calls.find(n - WORDS)) };
    let (letters, n) = (n % 27u32.pow(3), n / 27u32.pow(3));
    let (area, n) = (n % 10, n / 10);
    let (second, first) = (n % 36, n / 36);
    if first > 36 {
        return None;
    }
    // (the last three: a blank, or a letter)
    let of = |i: u32| if i == 0 { ' ' } else { (b'A' + i as u8 - 1) as char };
    let prefix = format!("{}{}", CALL_CHARS[first as usize] as char, CALL_CHARS[second as usize + 1] as char);
    let suffix: String = [of(letters / 729), of(letters / 27 % 27), of(letters % 27)].iter().collect();
    let (prefix, suffix) = (prefix.trim_start(), suffix.trim_end());
    // (Eswatini's and Guinea's prefixes are too long, and go as others that can't be)
    if prefix == "3D" && area == 0 && !suffix.is_empty() {
        return Some(format!("3DA0{suffix}"));
    }
    if let Some(p) = prefix.strip_prefix('Q')
        && p.bytes().all(|c| c.is_ascii_uppercase())
        && !p.is_empty()
    {
        return Some(format!("3X{p}{area}{suffix}"));
    }
    let good = prefix.bytes().any(|c| c.is_ascii_uppercase())
        && !prefix.starts_with('Q')
        && !suffix.is_empty()
        && !suffix.contains(' ');
    good.then(|| format!("{prefix}{area}{suffix}"))
}

/// Two 71-bit pieces of text, their padding (dots at the end) off.
fn text(b: &Bits, at: usize) -> String {
    let t = digits(b.get(at, 71), 13, TEXT_CHARS) + &digits(b.get(at + 71, 71), 13, TEXT_CHARS);
    t.trim_end().trim_end_matches('.').trim_end().to_string()
}

fn grid4(n: u32) -> Option<String> {
    // (counted from 180° east going west, and from the south pole)
    let (lon, lat) = (179u32.checked_sub(n / 180)?, n % 180);
    let ch = |a: u8, n: u32| (a + n as u8) as char;
    Some([ch(b'A', lon / 10), ch(b'A', lat / 10), ch(b'0', lon % 10), ch(b'0', lat % 10)].iter().collect())
}

struct Bits<'a>(&'a [u8]);

impl Bits<'_> {
    /// `n` bits from `at`, the first the most significant.
    fn get(&self, at: usize, n: usize) -> u128 {
        (at..at + n).fold(0, |v, i| v << 1 | (self.0[i / 7] >> (6 - i % 7) & 1) as u128)
    }
    fn n(&self, at: usize, n: usize) -> u32 {
        self.get(at, n) as u32
    }
}

/// A report of 5 bits: -18 to +12, or RR73.
fn report(r: u32) -> String {
    if r == 31 { "RR73".into() } else { format!("{:+03}", r as i32 - 18) }
}

/// The messages of a frame's 47 symbols; None when it's of a kind that isn't sent, or names a Fox or hound that can't be.
pub fn read(symbols: &[u8], calls: &mut Calls) -> Option<Frame> {
    let b = Bits(&symbols[..SYMBOLS]);
    let signature = b.n(306, 20);
    let mut messages = Vec::new();
    let kind = b.n(326, 3);
    if kind == 3 {
        // CQ, and perhaps text; the Fox's call in full, whatever it is
        let fox = digits(b.get(0, 58), 11, CALL_CHARS).trim().to_string();
        if fox.len() < 3 || fox.contains(' ') || !fox.bytes().any(|c| c.is_ascii_digit()) {
            return None;
        }
        let grid = grid4(b.n(58, 15))?;
        calls.learn(&fox);
        messages.push((Kind::Cq, format!("CQ {fox} {grid}")));
        let none = (0..7).all(|i| b.n(73 + 32 * i, 32) == NOBODY);
        let t = if none { String::new() } else { text(&b, 73) };
        if !t.is_empty() {
            messages.push((Kind::Text, t));
        }
        return Some(Frame { fox, messages, signature });
    }
    if kind != 0 && kind != 2 {
        return None;
    }
    let fox = call28(b.n(0, 28), calls)?;
    if kind == 2 {
        let t = text(&b, 160);
        if !t.is_empty() {
            messages.push((Kind::Text, t));
        }
    }
    // Ordinary: five places for RR73, then four with reports. With text: four, each with either.
    let (places, reports) = if kind == 2 { (4, 140) } else { (9, 280) };
    for i in 0..places {
        let n = b.n(28 * (i + 1), 28);
        if n == 0 || n == NOBODY {
            continue;
        }
        let hound = call28(n, calls)?;
        let says = match (kind, i) {
            (0, 0..5) => "RR73".into(),
            (0, _) => report(b.n(reports + 5 * (i - 5), 5)),
            _ => report(b.n(reports + 5 * i, 5)),
        };
        messages.push((Kind::Hound, format!("{hound} {fox} {says}")));
    }
    if b.n(305, 1) == 1 {
        messages.push((Kind::Cq, format!("CQ {fox}")));
    }
    Some(Frame { fox, messages, signature })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anything_at_all_in_a_frame_is_read_or_refused_without_a_panic() {
        let mut calls = Calls::default();
        let mut z = 7u64;
        for i in 0..200_000 {
            let mut said: [u8; K] = std::array::from_fn(|_| {
                z = z.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
                (z >> 57) as u8
            });
            if i < 3 {
                said = [[0; K], [127; K], [64; K]][i];
            }
            for m in read(&said, &mut calls).map(|f| f.messages).unwrap_or_default() {
                assert!(!m.1.is_empty() && !m.1.contains(['\n', '\t']), "{m:?}");
            }
        }
    }
}
