//! Requests from the program a session's WSJT-X UDP messages go to: WSJT-X's own messages (Network/NetworkMessage.hpp)
//! as a listener sends them back, read as WSJT-X reads them: a field missing from the end has its default, anything
//! after the known fields is ignored, a type not known is no request. Nothing here trusts the datagram: a length past
//! its end, a wrong magic number, text that isn't UTF-8 make it no request at all.

/// What a listener asks.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// The decodes cleared: 0 Band Activity, 1 Rx Frequency, 2 both.
    Clear { window: u8 },
    /// A decode answered (the fields of the Decode it was sent), with the keys "held".
    Reply { time: u32, snr: i32, dt: f64, df: u32, mode: String, message: String, modifiers: u8 },
    /// Every decode again.
    Replay,
    /// Enable Tx off (`auto_only`), or transmitting cut at once.
    Halt { auto_only: bool },
    /// The free text message set, and chosen (`send`).
    FreeText { text: String, send: bool },
    /// This station's locator, for now.
    Location(String),
    /// A callsign's colours, "#rrggbb" ("" none; both none: not marked). `last`: in the last period only.
    Highlight { call: String, background: String, foreground: String, last: bool },
}

impl Request {
    /// It, in a few words (for the operator).
    pub fn said(&self) -> String {
        match self {
            Request::Clear { .. } => "clear the decodes".into(),
            Request::Reply { message, .. } => {
                format!("answer {}", message.chars().filter(|c| !c.is_control()).take(40).collect::<String>().trim())
            }
            Request::Replay => "the decodes again".into(),
            Request::Halt { .. } => "stop transmitting".into(),
            Request::FreeText { .. } => "a free text".into(),
            Request::Location(_) => "a new locator".into(),
            Request::Highlight { .. } => "a callsign marked".into(),
        }
    }
}

/// What a datagram says.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    Asked(Request),
    /// A heartbeat: the program's version.
    Hello(String),
    /// Nothing this station does.
    Other,
}

const HEARTBEAT: u32 = 0;
const REPLY: u32 = 4;
const CLEAR: u32 = 3;
const REPLAY: u32 = 7;
const HALT_TX: u32 = 8;
const FREE_TEXT: u32 = 9;
const LOCATION: u32 = 11;
const HIGHLIGHT: u32 = 13;

struct Rd<'a>(&'a [u8]);

impl Rd<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (a, b) = self.0.split_first_chunk::<N>()?;
        self.0 = b;
        Some(*a)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_be_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_be_bytes)
    }
    fn i32(&mut self) -> Option<i32> {
        self.take().map(i32::from_be_bytes)
    }
    fn f64(&mut self) -> Option<f64> {
        self.take().map(f64::from_be_bytes)
    }
    /// A bool, false when it isn't there (as an older program leaves it out).
    fn flag(&mut self) -> bool {
        self.u8().unwrap_or(0) != 0
    }
    /// utf8: its length, then its bytes (a length of all ones: null, as empty).
    fn str(&mut self) -> Option<String> {
        let n = self.u32()?;
        if n == u32::MAX {
            return Some(String::new());
        }
        let (a, b) = self.0.split_at_checked(usize::try_from(n).ok()?)?;
        let s = std::str::from_utf8(a).ok()?.to_string();
        self.0 = b;
        Some(s)
    }
    /// A QColor: its kind, then alpha, red, green, blue and padding, 16 bits each. "" for none given; None when it's
    /// cut short or of another kind than RGB.
    fn colour(&mut self) -> Option<String> {
        let kind = self.u8()?;
        let v = [self.u16()?, self.u16()?, self.u16()?, self.u16()?, self.u16()?];
        match kind {
            0 => Some(String::new()),
            1 => Some(format!("#{:02x}{:02x}{:02x}", v[1] >> 8, v[2] >> 8, v[3] >> 8)),
            _ => None,
        }
    }
}

/// A datagram read: the id it's for and what it says. None: not one of WSJT-X's messages, or cut short where it
/// matters.
pub fn read(datagram: &[u8]) -> Option<(String, Said)> {
    let mut r = Rd(datagram);
    if r.u32()? != super::wsjtx::MAGIC || r.u32()? > super::wsjtx::SCHEMA {
        return None;
    }
    let kind = r.u32()?;
    let id = r.str()?;
    let q = match kind {
        HEARTBEAT => {
            // (the highest schema it speaks, then its version)
            let _ = r.u32();
            return Some((id, Said::Hello(r.str().unwrap_or_default())));
        }
        CLEAR => Request::Clear { window: r.u8().unwrap_or(0) },
        REPLY => Request::Reply {
            time: r.u32()?,
            snr: r.i32()?,
            dt: r.f64()?,
            df: r.u32()?,
            mode: r.str()?,
            message: r.str()?,
            modifiers: {
                r.flag(); // (low confidence: no part of which decode it is)
                r.u8().unwrap_or(0)
            },
        },
        REPLAY => Request::Replay,
        HALT_TX => Request::Halt { auto_only: r.flag() },
        FREE_TEXT => Request::FreeText { text: r.str()?, send: r.flag() },
        LOCATION => Request::Location(r.str()?),
        HIGHLIGHT => {
            let call = r.str()?;
            // (WSJT-X's own word for forgetting them all: its colours aren't looked at)
            if call == CLEAR_ALL {
                return Some((
                    id,
                    Said::Asked(Request::Highlight { call, background: "".into(), foreground: "".into(), last: false }),
                ));
            }
            Request::Highlight { call, background: r.colour()?, foreground: r.colour()?, last: r.flag() }
        }
        _ => return Some((id, Said::Other)),
    };
    Some((id, Said::Asked(q)))
}

/// The "callsign" that forgets every highlight.
pub const CLEAR_ALL: &str = "CLEARALL!";

/// A free text's characters (WSJT-X's message alphabet).
pub fn text_ok(t: &str) -> bool {
    t.len() <= 60 && t.bytes().all(|c| c.is_ascii_alphanumeric() || b"- @+./?#<>;$".contains(&c))
}

/// A callsign as a highlight may name one.
pub fn call_ok(c: &str) -> bool {
    (2..=32).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'<' | b'>'))
}

/// A location as a program gives it: a Maidenhead locator of 4, 6 or 8 characters, "GRID:" before it or not.
pub fn locator(l: &str) -> Option<String> {
    let l = l.trim();
    let l = match l.get(..5) {
        Some(p) if p.eq_ignore_ascii_case("GRID:") => l[5..].trim(),
        _ => l,
    };
    let b = l.as_bytes();
    let letters = |i: usize, top: u8| b[i..i + 2].iter().all(|c| (b'A'..=top).contains(&c.to_ascii_uppercase()));
    let digits = |i: usize| b[i..i + 2].iter().all(u8::is_ascii_digit);
    let ok = matches!(b.len(), 4 | 6 | 8)
        && letters(0, b'R')
        && digits(2)
        && (b.len() < 6 || letters(4, b'X'))
        && (b.len() < 8 || digits(6));
    ok.then(|| format!("{}{}", l[..4].to_ascii_uppercase(), l[4..].to_ascii_lowercase()))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// Each request as Qt's own QDataStream writes it (Qt_5_4), for the id "HL2TRX-t".
    pub const REAL: [(&str, &str); 11] = [
        ("clear", "adbccbda000000030000000300000008484c325452582d7402"),
        (
            "reply",
            "adbccbda000000030000000400000008484c325452582d7402936898fffffff43fd3333340000000000004d3000000017e0000000e435120444c31414243204a4f36320004",
        ),
        ("replay", "adbccbda000000030000000700000008484c325452582d74"),
        ("halt_auto", "adbccbda000000030000000800000008484c325452582d7401"),
        ("halt_now", "adbccbda000000030000000800000008484c325452582d7400"),
        ("free", "adbccbda000000030000000900000008484c325452582d740000000d544e5820424f4220373320474c01"),
        ("free_null", "adbccbda000000030000000900000008484c325452582d74ffffffff01"),
        ("location", "adbccbda000000030000000b00000008484c325452582d7400000006494f3931776d"),
        (
            "highlight",
            "adbccbda000000030000000d00000008484c325452582d74000000054b3141424301ffffffff00001010000000ffff000000000000000001",
        ),
        (
            "unhighlight",
            "adbccbda000000030000000d00000008484c325452582d74000000054b3141424300ffff000000000000000000ffff000000000000000000",
        ),
        ("heartbeat", "adbccbda000000030000000000000008484c325452582d740000000300000005322e372e3000000003616263"),
    ];

    pub fn real(name: &str) -> Vec<u8> {
        hex(REAL.iter().find(|r| r.0 == name).unwrap().1)
    }

    fn asked(name: &str) -> Request {
        match read(&real(name)) {
            Some((id, Said::Asked(q))) if id == "HL2TRX-t" => q,
            r => panic!("{name}: {r:?}"),
        }
    }

    #[test]
    fn requests_as_qt_writes_them() {
        assert_eq!(asked("clear"), Request::Clear { window: 2 });
        assert_eq!(
            asked("reply"),
            Request::Reply {
                time: 43_215_000,
                snr: -12,
                dt: 0.3f32 as f64,
                df: 1235,
                mode: "~".into(),
                message: "CQ DL1ABC JO62".into(),
                modifiers: 4
            }
        );
        assert_eq!(asked("replay"), Request::Replay);
        assert_eq!(asked("halt_auto"), Request::Halt { auto_only: true });
        assert_eq!(asked("halt_now"), Request::Halt { auto_only: false });
        assert_eq!(asked("free"), Request::FreeText { text: "TNX BOB 73 GL".into(), send: true });
        assert_eq!(asked("free_null"), Request::FreeText { text: "".into(), send: true });
        assert_eq!(asked("location"), Request::Location("IO91wm".into()));
        let q = |background: &str, last| Request::Highlight {
            call: "K1ABC".into(),
            background: background.into(),
            foreground: "".into(),
            last,
        };
        assert_eq!(asked("highlight"), q("#ff0010", true));
        assert_eq!(asked("unhighlight"), q("", false));
        assert_eq!(read(&real("heartbeat")), Some(("HL2TRX-t".into(), Said::Hello("2.7.0".into()))));
    }

    #[test]
    fn what_an_older_program_leaves_off_the_end_has_its_default() {
        let cut = |name: &str, n: usize| {
            let b = real(name);
            read(&b[..b.len() - n]).map(|(_, s)| s)
        };
        assert_eq!(cut("clear", 1), Some(Said::Asked(Request::Clear { window: 0 })));
        // (no flag: the whole halt, the safe one)
        assert_eq!(cut("halt_auto", 1), Some(Said::Asked(Request::Halt { auto_only: false })));
        assert!(matches!(cut("free", 1), Some(Said::Asked(Request::FreeText { send: false, .. }))));
        assert!(matches!(cut("reply", 2), Some(Said::Asked(Request::Reply { modifiers: 0, .. }))));
        assert!(matches!(cut("highlight", 1), Some(Said::Asked(Request::Highlight { last: false, .. }))));
        // (cut into a field that matters: nothing)
        for (name, n) in [("free", 2), ("reply", 3), ("highlight", 2), ("location", 1)] {
            assert_eq!(cut(name, n), None, "{name}");
        }
        // (more than is known at the end: not minded)
        let mut b = real("free");
        b.extend([1, 2, 3]);
        assert_eq!(read(&b), read(&real("free")));
    }

    #[test]
    fn nothing_made_of_rubbish() {
        for (name, _) in REAL {
            let b = real(name);
            for n in 0..b.len() {
                let _ = read(&b[..n]);
            }
            for n in 0..20.min(b.len()) {
                assert_eq!(read(&b[..n]), None, "{name} cut at {n}");
            }
            // (each byte wrong in turn, every value of the lengths' top bytes)
            for i in 0..b.len() {
                for v in [0, 1, 0x7f, 0x80, 0xff] {
                    let mut c = b.clone();
                    c[i] = v;
                    let _ = read(&c);
                }
            }
        }
        // (random bytes, bare and behind a true header)
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..50_000 {
            let n = (rnd() % 120) as usize;
            let junk: Vec<u8> = (0..n).map(|_| rnd() as u8).collect();
            assert_eq!(read(&junk), None);
            let mut b = real("replay");
            b[11] = (rnd() % 20) as u8;
            b.extend(junk);
            let _ = read(&b);
        }
        let mut b = real("replay");
        b[0] = 0;
        assert_eq!(read(&b), None, "another program's magic number");
        let mut b = real("replay");
        b[7] = 4;
        assert_eq!(read(&b), None, "a schema newer than this one");
        let mut b = real("location");
        let n = b.len();
        b[n - 1] = 0xff;
        assert_eq!(read(&b), None, "not UTF-8");
        let mut b = real("highlight");
        b[33] = 2;
        assert_eq!(read(&b), None, "a colour of another kind");
        let mut b = real("replay");
        b[11] = 15;
        assert_eq!(read(&b), Some(("HL2TRX-t".into(), Said::Other)), "SwitchConfiguration and the like");
    }

    #[test]
    fn texts_calls_and_locators() {
        assert!(text_ok("TNX BOB 73 GL") && text_ok("") && text_ok("a+b.c/d?#<e>;$@"));
        assert!(!text_ok("é") && !text_ok("a\nb") && !text_ok("a%b") && !text_ok(&"x".repeat(61)));
        assert!(call_ok("K1ABC") && call_ok("PJ4/K1ABC") && call_ok("<K1ABC>"));
        assert!(!call_ok("") && !call_ok("0") && !call_ok("K1 ABC") && !call_ok(&"K".repeat(33)));
        assert_eq!(locator(" io91WM ").as_deref(), Some("IO91wm"));
        assert_eq!(locator("GRID:FN42").as_deref(), Some("FN42"));
        assert_eq!(locator("grid:FN42ab12").as_deref(), Some("FN42ab12"));
        for l in ["", "IO9", "IO91w", "ZZ91", "IO91zz", "IO91wm1", "IO91wmab", "GRID:", "é91wm", "IO91wm12ab"] {
            assert_eq!(locator(l), None, "{l}");
        }
    }
}
