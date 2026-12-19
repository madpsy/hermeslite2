//! CAT in the Kenwood TS-2000 dialect, with the ZZ extensions for the modes TS-2000 lacks (data, SAM): for loggers
//! and contest programs that speak Kenwood over TCP. The same browser serves it as serves rigctld (`cat.rs`): this
//! only translates.

use crate::cat::Act;
use wire::pb;
use wire::pb::cat_command::Op;

/// The TS-2000's mode digits (MD): LSB 1, USB 2, CW 3, FM 4, AM 5, CW-R 7 (data reads as its sideband).
fn md_digit(hamlib: &str) -> char {
    match hamlib {
        "LSB" | "PKTLSB" => '1',
        "USB" | "PKTUSB" => '2',
        "CW" => '3',
        "FM" => '4',
        "AM" | "AMS" => '5',
        "CWR" => '7',
        _ => '2',
    }
}

fn md_mode(d: &str) -> Option<&'static str> {
    Some(match d {
        "1" => "LSB",
        "2" => "USB",
        "3" => "CW",
        "4" => "FM",
        "5" => "AM",
        "7" => "CWR",
        _ => return None,
    })
}

/// The ZZ modes (ZZMD, two digits).
const ZZ_MODES: &[(&str, &str)] = &[
    ("00", "LSB"),
    ("01", "USB"),
    ("03", "CWR"),
    ("04", "CW"),
    ("05", "FM"),
    ("06", "AM"),
    ("07", "PKTUSB"),
    ("09", "PKTLSB"),
    ("11", "AMS"),
];

/// The S-meter as the TS-2000 reads it: 0–30, S9 at 15.
fn s_reading(db_over_s9: f32) -> u32 {
    if !db_over_s9.is_finite() {
        return 0;
    }
    let v = if db_over_s9 <= 0.0 { 15.0 * (db_over_s9 + 54.0) / 54.0 } else { 15.0 + 15.0 * db_over_s9 / 60.0 };
    v.round().clamp(0.0, 30.0) as u32
}

/// A frequency field: 11 digits, Hz.
fn hz11(hz: u64) -> String {
    format!("{:011}", hz.min(99_999_999_999))
}

fn parse_hz(s: &str) -> Option<u64> {
    (s.len() == 11 && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse::<u64>().ok())
        .flatten()
        .filter(|&h| h as f64 <= crate::cat::MAX_HZ)
}

/// `IF`: the TS-2000's status, 38 characters: frequency, RIT/XIT offset and switches, TX, mode, VFO, split.
fn if_status(s: &pb::CatState) -> String {
    let off = if s.rit_hz != 0 { s.rit_hz } else { s.xit_hz };
    format!(
        "IF{}     {}{:04}{}{}000{}{}00{}0000;",
        hz11(s.rx_hz),
        if off < 0 { '-' } else { '+' },
        off.unsigned_abs().min(9999),
        u8::from(s.rit_hz != 0),
        u8::from(s.xit_hz != 0),
        u8::from(s.ptt),
        md_digit(&s.rx_mode),
        u8::from(s.split),
    )
}

const ERR: &str = "?;";

fn reply(s: String) -> Option<Act> {
    Some(Act::Reply(s))
}
fn change(op: Op) -> Option<Act> {
    Some(Act::Change { op, echo: None })
}

/// One command (its `;` taken off). None: nothing to say.
pub fn handle(raw: &str, st: Option<&pb::CatState>) -> Option<Act> {
    let c = raw.trim().trim_end_matches(';').trim();
    if c.is_empty() {
        return None;
    }
    let up = c.to_ascii_uppercase();
    let (cmd, arg) = if up.starts_with("ZZ") && up.len() >= 4 {
        up.split_at(4)
    } else if up.len() >= 2 {
        up.split_at(2)
    } else {
        return reply(ERR.into());
    };

    // Fixed answers and settings with nothing to do.
    match (cmd, arg) {
        ("ID", "") => return reply("ID019;".into()),
        ("AI", "") => return reply("AI0;".into()),
        ("AI", _) => return None,
        ("PS", "") => return reply("PS1;".into()),
        ("PS", "1") => return None,
        ("FR", "") => return reply("FR0;".into()),
        ("FR", "0") => return None,
        // The keyer speed (Hamlib's TS-2000 backend asks when it opens): CW is keyed here, not by the program.
        ("KS", "") => return reply("KS020;".into()),
        ("KS", a) if a.len() == 3 && a.bytes().all(|b| b.is_ascii_digit()) => return None,
        _ => {}
    }

    // Changes.
    match (cmd, arg) {
        ("FA" | "ZZFA", a) if !a.is_empty() => {
            return parse_hz(a).map_or(reply(ERR.into()), |hz| change(Op::Freq(pb::CatFreq { tx: false, hz })));
        }
        ("FB" | "ZZFB", a) if !a.is_empty() => {
            return parse_hz(a).map_or(reply(ERR.into()), |hz| change(Op::Freq(pb::CatFreq { tx: true, hz })));
        }
        ("MD", a) if !a.is_empty() => {
            return md_mode(a).map_or(reply(ERR.into()), |m| {
                change(Op::Mode(pb::CatMode { tx: false, mode: m.into(), passband: 0 }))
            });
        }
        ("ZZMD", a) if !a.is_empty() => {
            return ZZ_MODES.iter().find(|(d, _)| *d == a).map_or(reply(ERR.into()), |(_, m)| {
                change(Op::Mode(pb::CatMode { tx: false, mode: (*m).into(), passband: 0 }))
            });
        }
        ("TX", "" | "0" | "1" | "2") => return change(Op::Ptt(true)),
        ("RX", "") => return change(Op::Ptt(false)),
        ("ZZTX", "0" | "1") => return change(Op::Ptt(arg == "1")),
        ("FT", "0" | "1") => return change(Op::Split(arg == "1")),
        ("ZZSP", "0" | "1") => return change(Op::Split(arg == "1")),
        ("RT", "0") => return change(Op::RitHz(0)),
        ("XT", "0") => return change(Op::XitHz(0)),
        _ => {}
    }

    // Questions.
    let Some(s) = st else { return reply(ERR.into()) };
    match (cmd, arg) {
        ("FA", "") => reply(format!("FA{};", hz11(s.rx_hz))),
        ("FB", "") => reply(format!("FB{};", hz11(s.tx_hz))),
        ("ZZFA", "") => reply(format!("ZZFA{};", hz11(s.rx_hz))),
        ("ZZFB", "") => reply(format!("ZZFB{};", hz11(s.tx_hz))),
        ("MD", "") => reply(format!("MD{};", md_digit(&s.rx_mode))),
        ("ZZMD", "") => {
            reply(format!("ZZMD{};", ZZ_MODES.iter().find(|(_, m)| *m == s.rx_mode).map_or("01", |(d, _)| d)))
        }
        ("IF", "") => reply(if_status(s)),
        ("FT", "") => reply(format!("FT{};", u8::from(s.split))),
        ("ZZSP", "") => reply(format!("ZZSP{};", u8::from(s.split))),
        ("ZZTX", "") => reply(format!("ZZTX{};", u8::from(s.ptt))),
        ("SM", "0" | "") => reply(format!("SM0{:04};", s_reading(s.strength_db))),
        ("RT", "") => reply(format!("RT{};", u8::from(s.rit_hz != 0))),
        ("XT", "") => reply(format!("XT{};", u8::from(s.xit_hz != 0))),
        _ => reply(ERR.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st() -> pb::CatState {
        pb::CatState {
            on: true,
            rx_hz: 7_074_000,
            rx_mode: "PKTUSB".into(),
            rx_passband: 3000,
            tx_hz: 7_075_500,
            tx_mode: "PKTUSB".into(),
            split: true,
            ptt: false,
            rit_hz: -120,
            strength_db: 0.0,
            ..Default::default()
        }
    }
    fn r(c: &str, s: Option<&pb::CatState>) -> String {
        match handle(c, s) {
            Some(Act::Reply(x)) => x,
            None => String::new(),
            other => panic!("{c}: {other:?}"),
        }
    }

    #[test]
    fn the_keyer_speed_is_answered() {
        assert!(matches!(handle("KS;", None), Some(Act::Reply(r)) if r == "KS020;"));
        assert!(handle("KS025;", None).is_none());
        assert!(matches!(handle("KS2x;", None), Some(Act::Reply(r)) if r == "?;"));
    }

    #[test]
    fn questions() {
        let s = st();
        assert_eq!(r("ID;", None), "ID019;");
        assert_eq!(r("FA;", Some(&s)), "FA00007074000;");
        assert_eq!(r("fb", Some(&s)), "FB00007075500;");
        assert_eq!(r("MD;", Some(&s)), "MD2;");
        assert_eq!(r("ZZMD;", Some(&s)), "ZZMD07;");
        assert_eq!(r("FT;", Some(&s)), "FT1;");
        assert_eq!(r("SM0;", Some(&s)), "SM00015;");
        let i = r("IF;", Some(&s));
        assert_eq!(i.len(), 38, "{i}");
        // Hamlib's kenwood reads these places: frequency, TX, mode, VFO, split.
        assert_eq!(&i[2..13], "00007074000");
        assert_eq!(&i[18..23], "-0120");
        assert_eq!(&i[23..25], "10");
        assert_eq!(i.as_bytes()[28], b'0');
        assert_eq!(i.as_bytes()[29], b'2');
        assert_eq!(i.as_bytes()[30], b'0');
        assert_eq!(i.as_bytes()[32], b'1');
        // Nobody serving CAT; nonsense.
        assert_eq!(r("FA;", None), "?;");
        assert_eq!(r("QQ;", Some(&s)), "?;");
        assert_eq!(r(";", Some(&s)), "");
    }

    #[test]
    fn changes() {
        let ch = |c: &str| match handle(c, None) {
            Some(Act::Change { op, .. }) => op,
            other => panic!("{c}: {other:?}"),
        };
        assert_eq!(ch("FA00014074000;"), Op::Freq(pb::CatFreq { tx: false, hz: 14_074_000 }));
        assert_eq!(ch("ZZFB00014075000;"), Op::Freq(pb::CatFreq { tx: true, hz: 14_075_000 }));
        assert_eq!(ch("MD3;"), Op::Mode(pb::CatMode { tx: false, mode: "CW".into(), passband: 0 }));
        assert_eq!(ch("ZZMD09;"), Op::Mode(pb::CatMode { tx: false, mode: "PKTLSB".into(), passband: 0 }));
        assert_eq!(ch("TX;"), Op::Ptt(true));
        assert_eq!(ch("RX;"), Op::Ptt(false));
        assert_eq!(ch("FT1;"), Op::Split(true));
        for bad in ["FA123;", "FA0001407400X;", "FA99999999999;", "MD6;", "ZZMD02;", "TX5;"] {
            assert_eq!(r(bad, None), "?;", "{bad}");
        }
        // Accepted, nothing to do.
        assert_eq!(r("AI0;", None), "");
        assert_eq!(r("PS1;", None), "");
    }

    #[test]
    fn the_s_meter_scale() {
        assert_eq!(s_reading(-54.0), 0);
        assert_eq!(s_reading(0.0), 15);
        assert_eq!(s_reading(60.0), 30);
        assert_eq!(s_reading(f32::NAN), 0);
    }
}
