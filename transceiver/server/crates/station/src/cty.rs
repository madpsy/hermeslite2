//! Callsigns to their country, continent and zones, from cty.dat (the country file the pages use, web/public/cty): for
//! the logbook's filters, which have to answer in SQL as the page's own lookup (web/src/engine/cty.ts) does. The same
//! reading, step for step: exact calls first, then the longest prefix, each with its own zones and continent.

use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entity {
    /// cty.dat's name for it ("England").
    pub name: String,
    pub continent: String,
    pub cq: i64,
    pub itu: i64,
}

#[derive(Debug, Default)]
pub struct Countries {
    exact: HashMap<String, Entity>,
    prefix: HashMap<String, Entity>,
    longest: usize,
}

/// cty.dat's entities that only the WAE award counts: the DXCC entity each is part of.
const WAE_PARENT: &[(&str, &str)] = &[
    ("Vienna Intl Ctr", "Austria"),
    ("Shetland Islands", "Scotland"),
    ("African Italy", "Italy"),
    ("Sicily", "Italy"),
    ("Bear Island", "Svalbard"),
    ("European Turkey", "Asiatic Turkey"),
];

/// What follows a '/' that doesn't change the country.
const SUFFIXES: &[&str] =
    &["P", "M", "MM", "AM", "QRP", "QRPP", "A", "B", "LH", "LGT", "J", "R", "T", "X", "BCN", "PM"];

/// The text between the first `open` and the `close` after it, taken out of `p`.
fn take(p: &mut String, open: char, close: char) -> Option<String> {
    let i = p.find(open)?;
    let j = i + 1 + p[i + 1..].find(close)?;
    let v = p[i + 1..j].to_string();
    p.replace_range(i..=j, "");
    Some(v)
}

impl Countries {
    pub fn parse(text: &str) -> Countries {
        let mut out = Countries::default();
        let mut base: Option<Entity> = None;
        let mut list = String::new();
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if !line.starts_with([' ', '\t']) {
                let f: Vec<&str> = line.split(':').collect();
                base = (f.len() >= 8).then(|| Entity {
                    name: f[0].trim().into(),
                    continent: f[3].trim().into(),
                    cq: f[1].trim().parse().unwrap_or(0),
                    itu: f[2].trim().parse().unwrap_or(0),
                });
                list.clear();
                continue;
            }
            match line.split_once(';') {
                Some((last, _)) => {
                    list.push_str(last);
                    if let Some(b) = base.take() {
                        out.add(&b, &list);
                    }
                    list.clear();
                }
                None => list.push_str(line),
            }
        }
        out
    }

    fn add(&mut self, base: &Entity, list: &str) {
        for raw in list.split(',') {
            let mut p = raw.trim().to_string();
            let exact = p.starts_with('=');
            if exact {
                p.remove(0);
            }
            let mut e = base.clone();
            // (its own CQ zone, ITU zone, place, continent, time)
            if let Some(v) = take(&mut p, '(', ')').and_then(|v| v.parse().ok()) {
                e.cq = v;
            }
            if let Some(v) = take(&mut p, '[', ']').and_then(|v| v.parse().ok()) {
                e.itu = v;
            }
            take(&mut p, '<', '>');
            if let Some(v) = take(&mut p, '{', '}') {
                e.continent = v;
            }
            take(&mut p, '~', '~');
            let p = p.trim().to_ascii_uppercase();
            if p.is_empty() {
                continue;
            }
            if exact {
                self.exact.insert(p, e);
            } else {
                self.longest = self.longest.max(p.len());
                self.prefix.insert(p, e);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.prefix.is_empty()
    }

    pub fn find(&self, call: &str) -> Option<&Entity> {
        let c = call.replace(['<', '>'], "").trim().to_ascii_uppercase();
        if c.is_empty() || !c.is_ascii() {
            return None;
        }
        if let Some(e) = self.exact.get(&c) {
            return Some(e);
        }
        let p = country_part(&c);
        self.exact.get(p).or_else(|| (1..=p.len().min(self.longest)).rev().find_map(|i| self.prefix.get(&p[..i])))
    }

    /// The DXCC entity's name for a call (a WAE-only one's as the entity it is part of).
    pub fn dxcc(&self, call: &str) -> Option<&str> {
        let n = self.find(call)?.name.as_str();
        Some(WAE_PARENT.iter().find(|(w, _)| *w == n).map_or(n, |(_, d)| *d))
    }
}

/// The part of a call (in capitals) that names its country: "PJ4" of "PJ4/K1ABC", "K1ABC" of "K1ABC/P".
fn country_part(c: &str) -> &str {
    let parts: Vec<&str> = c.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 1 {
        return parts.first().copied().unwrap_or("");
    }
    let digit = |p: &str| p.len() == 1 && p.as_bytes()[0].is_ascii_digit();
    let mut keep = parts.iter().copied().filter(|p| !SUFFIXES.contains(p) && !digit(p));
    let Some(first) = keep.next() else { return parts[0] };
    // (a prefix and a call: the shorter, the first when they're as long)
    keep.fold(first, |a, b| if b.len() < a.len() { b } else { a })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTY: &str = include_str!("../../../../web/public/cty/cty.dat");

    /// Each call's entity as the page's own lookup gives it (made with web/src/engine/cty.ts from this cty.dat).
    #[test]
    fn calls_found_as_the_page_finds_them() {
        let c = Countries::parse(CTY);
        let want: Vec<(String, String, String, i64, i64)> =
            serde_json::from_str(include_str!("../tests/data/cty-calls.json")).unwrap();
        assert!(want.len() > 200);
        for (call, name, cont, cq, itu) in want {
            let e = c.find(&call).cloned().unwrap_or_default();
            assert_eq!((e.name, e.continent, e.cq, e.itu), (name, cont, cq, itu), "{call}");
        }
        assert_eq!(c.dxcc("IT9ABC"), Some("Italy"));
        assert_eq!(c.dxcc("GM4AAA"), Some("Scotland"));
        assert_eq!(c.dxcc(""), None);
        assert_eq!(c.dxcc("Ω1ABC"), None);
        assert!(Countries::parse("<html>not a table</html>").is_empty());
    }
}
