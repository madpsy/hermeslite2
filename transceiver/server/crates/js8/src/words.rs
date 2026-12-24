//! JS8's dense text: a word list of 262,144 (whole words, common prefixes, every letter, figure and sign it can carry),
//! the commonest first, a word sent as its place in the list in nibbles, so that the commonest take one (jsc.cpp's
//! (s,c)-dense code: a nibble under 7 ends a word, one of 7 to 15 goes on), each word followed by a bit for "and a
//! space".
//!
//! data/words.txt: JS8Call's jsc_map.cpp, one word a line in its order ("\n" and "\\" escaped).

use std::sync::LazyLock;

static TEXT: &str = include_str!("../data/words.txt");

/// The words in the list.
pub const SIZE: usize = 262_144;
/// Nibbles under this end a word; [`C`] others carry on.
const S: u32 = 7;
const C: u32 = 9;
/// "@ALLCALL" is in the list, but JS8Call never finds it there: groups go as directed frames.
const ALLCALL: u32 = 81;

/// Where each word starts in [`TEXT`], and past the last.
static STARTS: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let mut v = Vec::with_capacity(SIZE + 1);
    v.push(0);
    v.extend(TEXT.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i as u32 + 1));
    v.push(TEXT.len() as u32 + 1);
    v
});

/// The word at `i` as its line has it (escaped).
fn line(i: u32) -> &'static str {
    let s = &*STARTS;
    &TEXT[s[i as usize] as usize..s[i as usize + 1] as usize - 1]
}

/// The word at `i`.
pub fn word(i: u32) -> &'static str {
    match line(i) {
        "\\n" => "\n",
        "\\\\" => "\\",
        w => w,
    }
}

/// The list's places in its words' order, for finding one.
static SORTED: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let mut v: Vec<u32> = (0..SIZE as u32).filter(|&i| i != ALLCALL).collect();
    v.sort_unstable_by(|&a, &b| word(a).as_bytes().cmp(word(b).as_bytes()));
    v
});

fn find(w: &str) -> Option<u32> {
    SORTED.binary_search_by(|&i| word(i).as_bytes().cmp(w.as_bytes())).ok().map(|k| SORTED[k])
}

/// The longest word of the list that `s` starts with.
fn longest(s: &str) -> Option<u32> {
    const LONGEST: usize = 26;
    let ends: Vec<usize> = s.char_indices().map(|(i, c)| i + c.len_utf8()).take(LONGEST).collect();
    ends.into_iter().rev().find_map(|e| find(&s[..e]))
}

/// Whether a character can go in dense text (every one that can is a word by itself).
pub fn sendable(c: char) -> bool {
    find(c.encode_utf8(&mut [0; 4])).is_some()
}

/// A word's code: its nibbles, then the bit for a space after it.
fn code(i: u32, space: bool, out: &mut Vec<bool>) {
    let mut nibbles = vec![i % S];
    let mut x = i / S;
    while x > 0 {
        x -= 1;
        nibbles.push(x % C + S);
        x /= C;
    }
    for n in nibbles.iter().rev() {
        out.extend((0..4).rev().map(|k| n >> k & 1 == 1));
    }
    out.push(space);
}

/// The start of `text` that fits in `room` bits: its code, and how many characters it is. (`text` of characters that
/// can go: [`sendable`].)
pub fn compress(text: &str, room: usize) -> (Vec<bool>, usize) {
    let (mut bits, mut chars) = (Vec::new(), 0);
    let mut words = text.split(' ').peekable();
    while let Some(w) = words.next() {
        let last = words.peek().is_none();
        // (two spaces together: the second is a word of its own)
        let (mut w, blank) = if w.is_empty() && !last { (" ", true) } else { (w, false) };
        while !w.is_empty() {
            let Some(i) = longest(w) else { return (bits, chars) };
            let n = word(i).len();
            let space = n == w.len() && !blank && !last;
            let mut c = Vec::new();
            code(i, space, &mut c);
            if bits.len() + c.len() > room {
                return (bits, chars);
            }
            bits.extend(c);
            chars += word(i).chars().count() + space as usize;
            w = &w[n..];
        }
    }
    (bits, chars)
}

/// The text of a code, as much as makes sense.
pub fn decompress(bits: &[bool]) -> String {
    /// The first place of the words of each length of code.
    const BASE: [u32; 7] = {
        let mut b = [0; 7];
        let (mut k, mut n) = (1, S);
        while k < 7 {
            b[k] = b[k - 1] + n;
            n *= C;
            k += 1;
        }
        b
    };
    let mut out = String::new();
    let (mut i, mut j, mut k) = (0, 0u32, 0);
    while i + 4 <= bits.len() {
        let n = bits[i..i + 4].iter().fold(0, |v, &b| v << 1 | b as u32);
        i += 4;
        if n >= S {
            j = j * C + n - S;
            k += 1;
            if j >= SIZE as u32 || k >= BASE.len() {
                break;
            }
            continue;
        }
        let at = j * S + n + BASE[k];
        if at >= SIZE as u32 {
            break;
        }
        out.push_str(word(at));
        if bits.get(i) == Some(&true) {
            out.push(' ');
        }
        i += 1;
        (j, k) = (0, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_whole() {
        assert_eq!(STARTS.len(), SIZE + 1);
        assert_eq!((word(0), word(69), word(68), word(ALLCALL)), ("E", "\n", "\\", "@ALLCALL"));
        assert_eq!(word(SIZE as u32 - 1), "ROSIDS");
        assert!("ABCXYZ 0189.,?!-+/@#$%&*()=:;\"'<>[]{}|\\^_~`\nÅÉÑÜØÞ¡¿".chars().all(sendable));
        assert!(!"abcß€£×ÿŁ中\t\u{7f}".chars().any(sendable));
    }

    #[test]
    fn text_comes_back_as_it_went() {
        for t in
            ["HELLO WORLD", " A  B ", "", " ", "QTH IS NEAR ÅRHUS", "ROSIDS XQZJK 599", "LINE\nTWO \\ END", "@ALLCALL"]
        {
            let (bits, n) = compress(t, usize::MAX);
            assert_eq!((decompress(&bits).as_str(), n), (t, t.chars().count()));
            // (cut short: a start of it, and never more)
            for room in 0..bits.len() {
                let (b, n) = compress(t, room);
                assert!(b.len() <= room);
                assert_eq!(decompress(&b), t.chars().take(n).collect::<String>());
            }
        }
        assert_eq!(compress("AbC", 99).1, 1);
    }

    #[test]
    fn nonsense_ends_the_text_and_nothing_worse() {
        assert_eq!(decompress(&[true; 72]), "");
        assert_eq!(decompress(&[false; 3]), "");
        assert_eq!(decompress(&[false, true, true, true].repeat(18)), "");
    }
}
