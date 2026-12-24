//! Text to and from the bytes Varicode carries. ASCII, and the accented letters of western Europe (Latin-1) as one byte
//! each, as PSK programs send them. Anything else goes as the nearest plain letters, or not at all. Received, a byte
//! over 127 is part of a UTF-8 character if it makes one with those after it (some programs send UTF-8), else it's
//! Windows' Latin-1.

/// The byte a character goes out as; None: it can't go. (A newline is [`crate::Tx`]'s to send.)
pub fn byte_of(c: char) -> Option<u8> {
    match c as u32 {
        n @ (0x20..=0x7e | 0xa1..=0xff) if n != 0xad => Some(n as u8),
        _ => None,
    }
}

/// Letters Latin-1 doesn't have, as the plain ones sent for them: `from`, each as the character in the same place.
const FROM: &str = "ĀāĂăĄąĆćĈĉĊċČčĎďĐđĒēĔĕĖėĘęĚěĜĝĞğĠġĢģĤĥĦħĨĩĪīĬĭĮįİıĴĵĶķĹĺĻļĽľŁłŃńŅņŇňŌōŎŏŐőŔŕŖŗŘřŚśŜŝŞşŠšŢţŤťŨũŪūŬŭŮůŰűŲųŴŵŶŷŸŹźŻżŽžȘșȚț‘’‚‛“”„–—−‐‑•";
const TO: &str = "AaAaAaCcCcCcCcDdDdEeEeEeEeEeGgGgGgGgHhHhIiIiIiIiIiJjKkLlLlLlLlNnNnNnOoOoOoRrRrRrSsSsSsSsTtTtUuUuUuUuUuUuWwYyYZzZzZzSsTt''''\"\"\"-----*";

/// The text as it will go out: a line end as a newline, letters no one could read as plain ones, what can't go at all
/// (emoji, other alphabets, control characters) left out.
pub fn sendable(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\n' => out.push('\n'),
            '\t' | '\u{a0}' | '\u{2009}' | '\u{202f}' => out.push(' '),
            '…' => out.push_str("..."),
            'Œ' => out.push_str("OE"),
            'œ' => out.push_str("oe"),
            '€' => out.push_str("EUR"),
            _ if byte_of(c).is_some() => out.push(c),
            _ => {
                if let Some(i) = FROM.chars().position(|f| f == c) {
                    out.extend(TO.chars().nth(i));
                }
            }
        }
    }
    out
}

/// Windows-1252's 128–159.
const CP1252: [char; 32] = [
    '€', '\0', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\0', 'Ž', '\0', '\0', '‘', '’', '“', '”', '•',
    '–', '—', '˜', '™', 'š', '›', 'œ', '\0', 'ž', 'Ÿ',
];

/// Bytes received, to characters as they're complete, each with what came with its first byte (how sure).
#[derive(Clone, Default)]
pub struct Reader {
    held: Vec<(u8, f32)>,
    cr: bool,
}

impl Reader {
    /// A byte read; the characters it completes. A newline for CR, LF or both; `\x08` for a backspace (typed live, it
    /// comes over the air); other control characters are dropped.
    pub fn push(&mut self, b: u8, q: f32, out: &mut Vec<(char, f32)>) {
        if b < 0x80 {
            self.flush(out);
            let cr = std::mem::replace(&mut self.cr, b == b'\r');
            match b {
                b'\n' if cr => {}
                b'\r' | b'\n' => out.push(('\n', q)),
                b'\t' => out.push((' ', q)),
                8 | 0x20..=0x7e => out.push((b as char, q)),
                _ => {}
            }
            return;
        }
        self.cr = false;
        self.held.push((b, q));
        loop {
            let bytes: Vec<u8> = self.held.iter().map(|h| h.0).collect();
            match std::str::from_utf8(&bytes) {
                Ok(s) => {
                    let q = self.held.iter().map(|h| h.1).fold(f32::MAX, f32::min);
                    out.extend(s.chars().filter(|c| !c.is_control()).map(|c| (c, q)));
                    self.held.clear();
                    return;
                }
                // (the start of one: the rest may come)
                Err(e) if e.error_len().is_none() => return,
                Err(_) => self.one(out),
            }
            if self.held.is_empty() {
                return;
            }
        }
    }

    /// The first byte held, on its own.
    fn one(&mut self, out: &mut Vec<(char, f32)>) {
        let (b, q) = self.held.remove(0);
        let c = if b < 0xa0 { CP1252[b as usize - 0x80] } else { b as char };
        if c != '\0' {
            out.push((c, q));
        }
    }

    /// Nothing more is coming just now: what's held, as it is.
    pub fn flush(&mut self, out: &mut Vec<(char, f32)>) {
        while !self.held.is_empty() {
            self.one(out);
        }
    }
}
