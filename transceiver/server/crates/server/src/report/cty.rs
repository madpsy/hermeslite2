//! cty.dat (AD1C's country files) as the skimmer reads it (its cty.cpp, ported): what the reporters need of
//! it, whether a call is an entity it knows. The table is the one the pages use (web/public/cty/cty.dat, built into
//! the server with them).

use std::collections::HashMap;

pub struct CtyDat {
    entities: usize,
    exact: HashMap<String, usize>,
    prefixes: HashMap<String, usize>,
    longest_prefix: usize,
}

fn trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
}

/// An alias without its "(..)", "[..]", "<..>", "{..}" and "~..~" overrides: the bare prefix or call.
fn strip_overrides(alias: &str) -> String {
    let b = alias.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let close = match b[i] {
            b'(' => b')',
            b'[' => b']',
            b'<' => b'>',
            b'{' => b'}',
            b'~' => b'~',
            c => {
                out.push(c);
                i += 1;
                continue;
            }
        };
        match b[i + 1..].iter().position(|&c| c == close) {
            Some(n) => i += n + 2,
            None => break,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl CtyDat {
    pub fn parse(text: &str) -> CtyDat {
        let mut c = CtyDat { entities: 0, exact: HashMap::new(), prefixes: HashMap::new(), longest_prefix: 0 };
        let mut pos = 0;
        while pos < text.len() {
            // Header: eight colon-terminated fields.
            let mut at = pos;
            let mut ok = true;
            for _ in 0..8 {
                match text[at..].find(':') {
                    Some(n) => at += n + 1,
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                break;
            }
            let Some(semi) = text[at..].find(';').map(|n| at + n) else { break };
            let aliases = &text[at..semi];
            pos = semi + 1;
            let index = c.entities;
            c.entities += 1;
            for raw in aliases.split(',') {
                let raw = trim(raw);
                if raw.is_empty() {
                    continue;
                }
                let exact = raw.starts_with('=');
                let key = strip_overrides(if exact { &raw[1..] } else { raw });
                if key.is_empty() {
                    continue;
                }
                if exact {
                    c.exact.insert(key, index);
                } else {
                    c.longest_prefix = c.longest_prefix.max(key.len());
                    c.prefixes.insert(key, index);
                }
            }
        }
        c
    }

    pub fn entities(&self) -> usize {
        self.entities
    }

    fn lookup_plain(&self, call: &str) -> Option<usize> {
        let mut n = call.len().min(self.longest_prefix);
        while n > 0 {
            if let Some(e) = call.get(..n).and_then(|p| self.prefixes.get(p)) {
                return Some(*e);
            }
            n -= 1;
        }
        None
    }

    /// The entity (its index in the file) for `call`: an exact-call entry if there is one, else the longest matching
    /// prefix. For a portable call ("DL/G4ABC", "G4ABC/P") the part that names the location decides.
    pub fn lookup(&self, call: &str) -> Option<usize> {
        if call.is_empty() {
            return None;
        }
        if let Some(e) = self.exact.get(call) {
            return Some(*e);
        }
        let Some(slash) = call.find('/') else { return self.lookup_plain(call) };
        // Portable: the location is whichever part is not a plain suffix. A one-letter or "P"/"M"/"MM"/"AM"/"QRP"
        // suffix says nothing about where.
        let a = &call[..slash];
        let mut b = &call[slash + 1..];
        if let Some(more) = b.find('/') {
            b = &b[..more];
        }
        if ["P", "M", "MM", "AM", "QRP", "A", "B", "LH", "J"].contains(&b) {
            return self.lookup_plain(a);
        }
        // A bare digit moves the call area within the same country.
        if b.len() == 1 && b.as_bytes()[0].is_ascii_digit() {
            return self.lookup_plain(a);
        }
        // Otherwise the shorter part is the prefix ("DL/G4ABC", "G4ABC/DL").
        self.lookup_plain(if a.len() <= b.len() { a } else { b })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_found_as_the_skimmer_finds_them() {
        let text =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../web/public/cty/cty.dat")).unwrap();
        let c = CtyDat::parse(&text);
        assert!(c.entities() > 300);
        let name = |call: &str| c.lookup(call);
        assert!(name("G4ABC").is_some());
        assert_eq!(name("G4ABC"), name("G4ABC/P"));
        assert_eq!(name("DL/G4ABC"), name("DL1ABC"));
        assert_eq!(name("G4ABC/DL"), name("DL1ABC"));
        assert_eq!(name("W1AW/4"), name("W1AW"));
        assert_eq!(name("PJ4/K1ABC"), name("PJ4A"));
        assert_ne!(name("PJ4/K1ABC"), name("K1ABC"));
        assert!(name("QQ1QQQ").is_none());
        assert!(name("").is_none());
        // Overrides are no part of a prefix; an exact call is found whole.
        let small = CtyDat::parse(
            "Fake:5:8:NA:40.00:75.00:5.0:K:\n    K(4)[8],=W1AW<41/72>{SA}~5~,N~unclosed;\nOther:1:1:EU:0:0:0:G:\n    G;",
        );
        assert_eq!(small.entities(), 2);
        assert_eq!(small.lookup("K1ABC"), Some(0));
        assert_eq!(small.lookup("W1AW"), Some(0));
        assert_eq!(small.lookup("W1AX"), None);
        assert_eq!(small.lookup("N1ABC"), Some(0));
        assert_eq!(small.lookup("G4ABC"), Some(1));
    }
}
