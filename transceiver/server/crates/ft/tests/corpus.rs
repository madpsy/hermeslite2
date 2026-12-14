//! Packing and tones against WSJT-X's, message by message: every message type and its edges, a thousand random
//! messages (tests/data/corpus.txt) and a run through one packer, where calls sent in full fill the hash tables
//! (tests/data/sequence.txt). The expected values come from a line-for-line C++ translation of WSJT-X 567ad29ce
//! (genft8 and genft4 with fresh tables per line, or one set of tables for the sequence).
//!
//! A line: `msg|ok|i3|n3|sent|bits|ft8 tones|ft4 tones|ft4 sent`, bits as 20 hex digits (77 bits and three zeros),
//! tones as the FNV-1a 64 hash of their digit string, ft4 sent `=` when FT8's. Not ok: genft8's i3/n3 (-1 when
//! nothing packed), bits zero, no FT8 tones, FT4's all zero and "*** bad message ***". The reference's own output
//! (bits as 77 digits, tones as digits) is read too: set FT_REF (fresh tables per line) or FT_REF_SEQ (one set) to
//! files of it to check a larger corpus.

use ft::{Mode, PackError, Packer, ft4_tones, ft8_tones};

const BAD: &str = "*** bad message ***";

struct Expect<'a> {
    msg: &'a str,
    ok: bool,
    i3: i32,
    n3: i32,
    sent: &'a str,
    bits: [u8; 77],
    ft8: Tones<'a>,
    ft4: Tones<'a>,
    sent4: &'a str,
}

enum Tones<'a> {
    Digits(&'a str),
    Hash(&'a str),
}

impl Tones<'_> {
    fn check(&self, t: &[u8]) -> bool {
        let s: String = t.iter().map(|&d| (b'0' + d) as char).collect();
        match self {
            Tones::Digits(d) => *d == s,
            Tones::Hash(h) => {
                *h == if t.is_empty() {
                    String::new()
                } else {
                    format!("{:016x}", fnv(s.as_bytes()))
                }
            }
        }
    }
}

fn fnv(s: &[u8]) -> u64 {
    s.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

fn parse(line: &str) -> Expect<'_> {
    let f: Vec<&str> = line.split('|').collect();
    assert_eq!(f.len(), 9, "{line}");
    let mut bits = [0u8; 77];
    let full = f[5].len() == 77;
    if full {
        for (b, c) in bits.iter_mut().zip(f[5].bytes()) {
            *b = c - b'0';
        }
    } else {
        let v = u128::from_str_radix(f[5], 16).unwrap() >> 3;
        for (i, b) in bits.iter_mut().enumerate() {
            *b = ((v >> (76 - i)) & 1) as u8;
        }
    }
    let tones = |s| if full { Tones::Digits(s) } else { Tones::Hash(s) };
    Expect {
        msg: f[0],
        ok: f[1] == "1",
        i3: f[2].parse().unwrap(),
        n3: f[3].parse().unwrap(),
        sent: f[4],
        bits,
        ft8: tones(f[6]),
        ft4: tones(f[7]),
        sent4: if f[8] == "=" { f[4] } else { f[8] },
    }
}

/// Every line's disagreements (empty when all agree); one packer per mode for the whole run when `seq`.
fn check(text: &str, seq: bool) -> (usize, Vec<String>) {
    let (mut p8, mut p4) = (Packer::new(), Packer::new());
    let mut bad = Vec::new();
    let mut n = 0;
    for line in text.lines() {
        let e = parse(line);
        if !seq {
            (p8, p4) = (Packer::new(), Packer::new());
        }
        n += 1;
        let mut why = Vec::new();
        match p8.pack(e.msg) {
            Ok(p) => {
                if !e.ok || (p.i3 as i32, p.n3 as i32) != (e.i3, e.n3) {
                    why.push(format!("ok {}.{} (expected ok={} {}.{})", p.i3, p.n3, e.ok, e.i3, e.n3));
                }
                if p.sent != e.sent {
                    why.push(format!("sent {:?} (expected {:?})", p.sent, e.sent));
                }
                if p.bits != e.bits {
                    why.push("bits".into());
                }
                if !e.ft8.check(&ft8_tones(&p.bits)) {
                    why.push("FT8 tones".into());
                }
            }
            Err(err) => {
                let (i3, n3) = match err {
                    PackError::Unencodable => (-1, -1),
                    PackError::Unreadable { i3, n3 } => (i3 as i32, n3 as i32),
                };
                if e.ok || (i3, n3) != (e.i3, e.n3) || e.sent != BAD {
                    why.push(format!("{err:?} (expected ok={} {}.{} {:?})", e.ok, e.i3, e.n3, e.sent));
                }
            }
        }
        match p4.pack_ft4(e.msg) {
            Ok(p) => {
                if p.sent != e.sent4 {
                    why.push(format!("FT4 sent {:?} (expected {:?})", p.sent, e.sent4));
                }
                if !e.ft4.check(&ft4_tones(&p.bits)) {
                    why.push("FT4 tones".into());
                }
            }
            Err(err) => {
                if e.sent4 != BAD || !e.ft4.check(&[0; 103]) {
                    why.push(format!("FT4 {err:?} (expected {:?})", e.sent4));
                }
            }
        }
        if !why.is_empty() {
            bad.push(format!("{:?}: {}", e.msg, why.join("; ")));
        }
    }
    (n, bad)
}

fn assert_all(name: &str, text: &str, seq: bool) {
    let (n, bad) = check(text, seq);
    assert!(n > 0, "{name}: no lines");
    assert!(
        bad.is_empty(),
        "{name}: {} of {n} differ:\n{}",
        bad.len(),
        bad[..bad.len().min(40)].join("\n")
    );
}

#[test]
fn corpus() {
    assert_all("corpus", include_str!("data/corpus.txt"), false);
}

#[test]
fn sequence_through_one_packer() {
    assert_all("sequence", include_str!("data/sequence.txt"), true);
}

#[test]
fn reference_files() {
    for (var, seq) in [("FT_REF", false), ("FT_REF_SEQ", true)] {
        if let Ok(paths) = std::env::var(var) {
            for path in paths.split(':') {
                let bytes = std::fs::read(path).unwrap();
                assert_all(path, &String::from_utf8_lossy(&bytes), seq);
                eprintln!("{path}: {} lines agree", bytes.iter().filter(|&&b| b == b'\n').count());
            }
        }
    }
}

#[test]
fn hash_tables_carry_over() {
    // A typed <CALL> is remembered, so it shows in what is sent; but a call sent before that shares its hash is
    // what the other station's tables would name, so WSJT-X will not send the message: K1AAT and K1AQJ share a
    // 10-bit hash, and the DXpedition message falls back to free text, which cannot carry its ';'.
    let mut p = Packer::new();
    let dx = "K1ABC RR73; W9XYZ <K1AQJ> -08";
    assert_eq!(p.pack(dx).unwrap().sent, dx);
    assert_eq!(p.pack("W9XYZ <K1AAT> RR73").unwrap().sent, "W9XYZ <K1AAT> RR73");
    assert_eq!(p.pack(dx), Err(PackError::Unencodable));
    p.clear();
    assert_eq!(p.pack(dx).unwrap().sent, dx);
    // Type 5 compares its 12-bit hash with WSJT-X's unset my-call hash, 0, and shows it as "<>" (K1EYX hashes to 0).
    let a = p.pack("<K1EYX> <G4ABC/P> R 590003 IO91NP").unwrap();
    assert_eq!((a.i3, a.sent.as_str()), (5, "<> <G4ABC/P> R 590003 IO91NP"));
}

#[test]
fn check_learns_nothing() {
    // check gives what pack_for would, and leaves the tables as they were: after checking the message that sends
    // K1AAT, the DXpedition message hashing K1AQJ (the same 10 bits) still packs, where after sending it it would not.
    let mut p = Packer::new();
    let dx = "K1ABC RR73; W9XYZ <K1AQJ> -08";
    for mode in [Mode::Ft8, Mode::Ft4] {
        let c = p.check(mode, "W9XYZ <K1AAT> RR73");
        assert_eq!(c, p.clone().pack_for(mode, "W9XYZ <K1AAT> RR73"));
        assert_eq!(c.unwrap().kind(), "standard");
        assert_eq!(p.check(mode, dx).unwrap().kind(), "DXpedition");
        assert_eq!(p.check(mode, dx), p.clone().pack_for(mode, dx));
    }
    assert!(p.pack(dx).is_ok());
    p.pack("W9XYZ <K1AAT> RR73").unwrap();
    assert_eq!(p.check(Mode::Ft8, dx), Err(PackError::Unencodable));
    assert_eq!(p.check(Mode::Ft8, dx), p.pack(dx));
}

#[test]
fn kinds() {
    let mut p = Packer::new();
    for (msg, kind) in [
        ("TNX BOB 73 GL", "free text"),
        ("K1ABC RR73; W9XYZ <KH1/KH7Z> -08", "DXpedition"),
        ("WA9XYZ KA1ABC R 16A EMA", "Field Day"),
        ("W9XYZ K1ABC 17B NB", "Field Day"),
        ("123456789ABCDEF012", "telemetry"),
        ("K1ABC FN42 37", "WSPR"),
        ("CQ K1ABC FN42", "standard"),
        ("K1ABC/P W9XYZ/P RR73", "/P"),
        ("TU; W9XYZ K1ABC R 579 MA", "RTTY contest"),
        ("<W9XYZ> PJ4/K1ABC RR73", "nonstandard call"),
        ("<PA3XYZ> <G4ABC/P> R 590003 IO91NP", "EU VHF contest"),
    ] {
        assert_eq!(p.pack(msg).unwrap().kind(), kind, "{msg}");
    }
}
