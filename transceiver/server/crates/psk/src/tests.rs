use crate::band::{Band, Heard};
use crate::dsp::{C, fft};
use crate::rx::{Event, Rx, RxSettings, Sense, Squelch, carrier};
use crate::text::{Reader, byte_of, sendable};
use crate::*;
use std::collections::BTreeMap;

const RATE: u32 = 12_000;

fn sent(mode: Mode, reverse: bool, hz: f64, text: &str, rate: u32) -> Vec<f32> {
    let mut tx = Tx::new(Settings { mode, reverse }, hz, rate);
    tx.push(text);
    tx.end();
    let mut x = Vec::new();
    let mut part = [0f32; 777];
    loop {
        let n = tx.fill(&mut part);
        x.extend_from_slice(&part[..n]);
        if n < part.len() {
            assert!(tx.is_finished());
            return x;
        }
    }
}

struct Noise(u64);
impl Noise {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        (-2.0 * (1.0 - self.uniform()).ln()).sqrt() * (2.0 * PI * self.uniform()).cos()
    }
}

/// White noise added: a signal of `power` is then `db` over it, in 2.5 kHz.
fn noisy(x: &mut [f32], power: f64, db: f64, seed: u64) {
    let sigma = (power / 10f64.powf(db / 10.0) * RATE as f64 / 5000.0).sqrt();
    let mut g = Noise(seed | 1);
    for v in x {
        *v += (sigma * g.gauss()) as f32;
    }
}

fn power(x: &[f32]) -> f64 {
    x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64
}

/// Characters wrong, missing or added.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let best = (diagonal + (x != *y) as usize).min(row[j] + 1).min(row[j + 1] + 1);
            diagonal = std::mem::replace(&mut row[j + 1], best);
        }
    }
    row[b.len()]
}

fn set(mode: Mode, hz: f64) -> RxSettings {
    RxSettings { mode, hz, sense: Sense::Auto, afc: true, squelch: Squelch::Normal }
}

fn text(e: &[Event]) -> String {
    e.iter()
        .filter_map(|e| match e {
            Event::Char(c, _) => Some(*c),
            _ => None,
        })
        .collect()
}

fn read(s: RxSettings, x: &[f32]) -> (String, Rx) {
    let mut rx = Rx::new(s, RATE);
    for c in x.chunks(960) {
        rx.process(c);
    }
    let e = rx.take_events();
    (text(&e), rx)
}

fn with_silence(mut x: Vec<f32>, before_s: f64, after_s: f64) -> Vec<f32> {
    let mut y = vec![0.0; (before_s * RATE as f64) as usize];
    y.append(&mut x);
    y.extend(vec![0.0; (after_s * RATE as f64) as usize]);
    y
}

const CALL: &str = "CQ CQ CQ de M0ABC M0ABC pse k";

// ---- the codes ----

#[test]
fn varicode_is_the_published_one() {
    // (as printed in PSK31's description: the commonest letters the shortest)
    let bits = |b: u8| format!("{:b}", varicode(b));
    let known =
        [(b' ', "1"), (b'e', "11"), (b't', "101"), (b'o', "111"), (b'a', "1011"), (b'i', "1101"), (b'n', "1111")];
    for (b, code) in known {
        assert_eq!(bits(b), code);
    }
    let more = [(b'\r', "11111"), (b'\n', "11101"), (b'E', "1110111"), (b'Q', "111011101"), (b'0', "10110111")];
    for (b, code) in more {
        assert_eq!(bits(b), code);
    }
    assert_eq!(bits(b'Z'), "1010101101");
    assert_eq!(bits(127), "1110110101");
    assert_eq!(bits(128), "1110111101");
    assert_eq!(bits(255), "101101011011");
}

#[test]
fn every_code_is_its_own_with_no_two_zeros() {
    for b in 0..=255u8 {
        let c = varicode(b);
        assert!(usable(c), "{b}: {c:b}");
        assert_eq!(unvaricode(c), Some(b));
    }
    assert_eq!(unvaricode(0), None);
    assert_eq!(unvaricode(0b1001), None);
}

/// The phase steps sent, in quarter turns, read at the symbols' middles from the audio itself.
fn steps(x: &[f32], hz: f64, baud: f64, rate: u32) -> Vec<u8> {
    let sps = rate as f64 / baud;
    let at = |k: usize| {
        // (a quarter of the symbol about its middle)
        let mid = (k as f64 + 1.0) * sps;
        let (a, b) = ((mid - sps / 8.0) as usize, (mid + sps / 8.0) as usize);
        (a..b.min(x.len())).fold(C::default(), |s, i| s + C::turn(-2.0 * PI * hz * i as f64 / rate as f64) * x[i])
    };
    let n = (x.len() as f64 / sps) as usize - 1;
    (1..n).map(|k| ((at(k) * at(k - 1).conj()).arg() / (PI as f32 / 2.0)).round().rem_euclid(4.0) as u8).collect()
}

#[test]
fn bpsk_sends_a_reversal_for_each_zero() {
    let x = sent(Mode::Psk31, false, 1000.0, "e t", 8000);
    let s = steps(&x, 1000.0, 31.25, 8000);
    // 32 zeros, then 11 00 1 00 101 00, then ones.
    let lead = 32;
    assert!(s[..lead].iter().all(|&v| v == 2), "{s:?}");
    assert_eq!(s[lead..lead + 12], [0, 0, 2, 2, 0, 2, 2, 0, 2, 0, 2, 2]);
    assert!(s[lead + 12..].iter().all(|&v| v == 0));
    assert_eq!(s.len(), lead + 12 + 32);
}

#[test]
fn qpsk_sends_a_space_as_published() {
    // (PSK31's description gives this one: zeros reverse, and a space among them turns as 2 1 3 3 0 1 2)
    let x = sent(Mode::Qpsk31, false, 1000.0, " ", 8000);
    let s = steps(&x, 1000.0, 31.25, 8000);
    let at = 32;
    assert!(s[..at].iter().all(|&v| v == 2));
    assert_eq!(s[at..at + 3], [1, 3, 3]);
    let all: Vec<u8> = (0..32).map(step_of).collect();
    assert_eq!(all, [2, 1, 3, 0, 3, 0, 2, 1, 0, 3, 1, 2, 1, 2, 0, 3, 1, 2, 0, 3, 0, 3, 1, 2, 3, 0, 2, 1, 2, 1, 3, 0]);
    let r = steps(&sent(Mode::Qpsk31, true, 1000.0, " ", 8000), 1000.0, 31.25, 8000);
    assert!(s.iter().zip(&r).all(|(a, b)| (a + b) % 4 == 0), "the other sense turns the other way");
}

#[test]
fn a_transmission_is_exactly_this() {
    // (golden: the samples' own sum, so any change to what's sent shows)
    let sum = |x: &[f32]| {
        x.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
            (h ^ ((v * 8192.0).round() as i64 as u64)).wrapping_mul(0x100_0000_01b3)
        })
    };
    let got: Vec<(usize, u64)> = Mode::ALL
        .iter()
        .map(|&m| {
            let x = sent(m, false, 1000.0, CALL, 48_000);
            (x.len(), sum(&x))
        })
        .collect();
    assert_eq!(got, GOLDEN);
}
const GOLDEN: [(usize, u64); 3] = [
    (443_904, 3_255_789_439_426_588_563),
    (271_104, 15_802_255_576_281_595_655),
    (493_056, 15_754_026_849_382_142_802),
];

// ---- the signal ----

/// The power within each hertz-wide bin about `hz`, over the whole signal.
fn spectrum(x: &[f32], hz: f64, rate: u32) -> impl Fn(f64, f64) -> f64 {
    let n = x.len().next_power_of_two();
    let mut z = vec![C::default(); n];
    for (i, v) in x.iter().enumerate() {
        z[i] = C::turn(-2.0 * PI * hz * i as f64 / rate as f64) * *v;
    }
    fft(&mut z);
    let per = rate as f64 / n as f64;
    move |a, b| {
        let (a, b) = ((a / per).round() as i64, (b / per).round() as i64);
        (a..b).map(|k| z[k.rem_euclid(n as i64) as usize].norm() as f64).sum()
    }
}

#[test]
fn it_stays_in_its_channel() {
    for mode in Mode::ALL {
        let line = "the quick brown fox jumps over the lazy dog 0123456789 ";
        let x = sent(mode, false, 1500.0, &line.repeat(4), 12_000);
        let p = spectrum(&x, 1500.0, 12_000);
        let baud = mode.baud();
        let all = p(-600.0, 600.0);
        // 99 % within a little more than twice the speed's width; the next channels clean.
        assert!(p(-1.1 * baud, 1.1 * baud) / all > 0.99, "{mode:?}");
        let out = |from: f64, to: f64| 10.0 * ((p(from, to) + p(-to, -from)) / all).log10();
        assert!(out(2.0 * baud, 4.0 * baud) < -38.0, "{mode:?} {}", out(2.0 * baud, 4.0 * baud));
        assert!(out(4.0 * baud, 9.0 * baud) < -55.0, "{mode:?} {}", out(4.0 * baud, 9.0 * baud));
    }
}

#[test]
fn a_reversal_passes_through_zero_and_nothing_peaks() {
    for mode in Mode::ALL {
        let x = sent(mode, false, 1500.0, CALL, 48_000);
        let peak = x.iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!(peak <= 1.0 + 1e-6 && peak > 0.99, "{mode:?} {peak}");
        // Idling: at the edge of each symbol, nothing; and it starts and ends from nothing.
        let sps = 48_000.0 / mode.baud();
        for k in 3..20 {
            let i = ((k as f64 + 0.5) * sps) as usize;
            let near = x[i - sps as usize / 96..i + sps as usize / 96].iter().fold(0f32, |a, v| a.max(v.abs()));
            assert!(near < 0.05, "{mode:?} {near}");
        }
        assert!(x[..20].iter().chain(&x[x.len() - 20..]).all(|v| v.abs() < 0.01));
    }
}

#[test]
fn idling_is_two_clean_tones() {
    let mut tx = Tx::new(Settings { mode: Mode::Psk31, reverse: false }, 1000.0, 8000);
    let mut x = vec![0f32; 8000 * 8];
    assert_eq!(tx.fill(&mut x), x.len());
    // (whole periods of the reversals, past the start)
    let x = &x[8000..8000 + 256 * 128];
    let line = |hz: f64| {
        x.iter().enumerate().fold(C::default(), |s, (i, &v)| s + C::turn(-2.0 * PI * hz * i as f64 / 8000.0) * v).norm()
    };
    let tones = line(1015.625) + line(984.375);
    let third = line(1046.875) + line(953.125);
    assert!(10.0 * (third / tones).log10() < -60.0);
}

// ---- sending ----

#[test]
fn text_held_idles_and_more_goes_on() {
    let mut tx = Tx::new(Settings { mode: Mode::Psk63, reverse: false }, 1000.0, RATE);
    assert_eq!(tx.push("ab"), "ab");
    let mut x = Vec::new();
    let mut part = vec![0f32; RATE as usize];
    let mut take = |tx: &mut Tx, x: &mut Vec<f32>, s: usize| {
        for _ in 0..s {
            assert_eq!(tx.fill(&mut part), part.len());
            x.extend_from_slice(&part);
        }
    };
    take(&mut tx, &mut x, 4);
    assert_eq!((tx.accepted(), tx.sent()), (2, 2));
    assert!(!tx.is_finished());
    assert_eq!(tx.push("cd"), "cd");
    take(&mut tx, &mut x, 3);
    tx.end();
    assert_eq!(tx.push("no"), "", "nothing after the end");
    let n = tx.fill(&mut vec![0f32; 100 * RATE as usize]);
    assert!(n < 2 * RATE as usize && tx.is_finished());
    assert_eq!(tx.fill(&mut [0f32; 10]), 0);
    assert_eq!(read(set(Mode::Psk63, 1000.0), &with_silence(x, 0.0, 1.0)).0, "abcd");
}

#[test]
fn left_idling_it_ends_itself() {
    let mut tx = Tx::new(Settings { mode: Mode::Psk31, reverse: false }, 1000.0, 8000);
    tx.push("a");
    let mut x = vec![0f32; 8000 * 60];
    let n = tx.fill(&mut x);
    let s = n as f64 / 8000.0;
    assert!(tx.is_finished() && (IDLE_LIMIT_S..IDLE_LIMIT_S + 4.0).contains(&s), "{s}");
}

#[test]
fn what_has_gone_is_counted_as_it_airs() {
    let mut tx = Tx::new(Settings { mode: Mode::Psk31, reverse: false }, 1000.0, 8000);
    tx.set_lag(4000);
    tx.push("eee");
    let mut part = [0f32; 80];
    let mut at = Vec::new();
    for i in 0..400 {
        tx.fill(&mut part);
        while (at.len() as u32) < tx.sent() {
            at.push(i as f64 * 0.01);
        }
    }
    // (each "e" is 4 symbols, 0.128 s; the first after the lead, and half a second late)
    assert_eq!(at.len(), 3, "{at:?}");
    assert!((at[0] - (LEAD_S + 0.128 + 0.5)).abs() < 0.08, "{at:?}");
    assert!((at[1] - at[0] - 0.128).abs() < 0.03);
}

#[test]
fn options() {
    let s = Settings::from_options([("mode", "qpsk31"), ("reverse", "1")]).unwrap();
    assert_eq!(s, Settings { mode: Mode::Qpsk31, reverse: true });
    assert_eq!(Settings::from_options([]).unwrap(), Settings { mode: Mode::Psk31, reverse: false });
    assert!(Settings::from_options([("mode", "psk1000")]).is_err());
    assert!(Settings::from_options([("mode", "")]).is_err());
    assert!(Settings::from_options([("baud", "31")]).is_err());
}

// ---- the text ----

#[test]
fn what_can_be_sent() {
    assert_eq!(sendable("Grüße, José ½£"), "Grüße, José ½£");
    assert_eq!(sendable("“it’s” – Łódź… €5"), "\"it's\" - Lódz... EUR5");
    assert_eq!(sendable("73 😀 Привет 日本 ok"), "73    ok");
    assert_eq!(sendable("a\r\nb\tc\0\x07\x1b"), "a\nb c");
    assert_eq!(sendable(""), "");
    for c in sendable(&(0..0x3000).filter_map(char::from_u32).collect::<String>()).chars() {
        assert!(c == '\n' || byte_of(c).is_some(), "{c:?}");
    }
}

fn reads(bytes: &[u8]) -> String {
    let mut r = Reader::default();
    let mut out = Vec::new();
    for &b in bytes {
        r.push(b, 1.0, &mut out);
    }
    r.flush(&mut out);
    out.into_iter().map(|c| c.0).collect()
}

#[test]
fn bytes_read_as_whoever_sent_them_meant() {
    assert_eq!(reads("Grüße".as_bytes()), "Grüße", "UTF-8");
    assert_eq!(reads(b"Gr\xfc\xdfe"), "Grüße", "Latin-1");
    assert_eq!(reads(b"\x93hi\x94 \x80"), "“hi” €", "Windows");
    assert_eq!(reads(b"\xe2\x82"), "â‚", "half a character");
    assert_eq!(reads(b"\xe2\x82e"), "â‚e");
    assert_eq!(reads("日".as_bytes()), "日");
    assert_eq!(reads(b"a\r\nb\rc\nd\r\r"), "a\nb\nc\nd\n\n");
    assert_eq!(reads(b"ab\x08c\0\x07\x7f"), "ab\u{8}c");
    // Any bytes at all: no panic, nothing unprintable.
    let mut g = Noise(77);
    let junk: Vec<u8> = (0..20_000).map(|_| (g.uniform() * 256.0) as u8).collect();
    assert!(reads(&junk).chars().all(|c| !c.is_control() || c == '\n' || c == '\u{8}'));
}

// ---- reading ----

#[test]
fn each_mode_reads_back_whole() {
    for mode in Mode::ALL {
        for (hz, off) in [(1000.0, 0.0), (1500.3, 5.0), (612.5, -4.0), (2790.0, 2.0)] {
            let off = if mode.qpsk() { off * 0.6 } else { off };
            let x = with_silence(sent(mode, false, hz + off, CALL, RATE), 0.7, 1.0);
            let (got, rx) = read(set(mode, hz), &x);
            assert_eq!(got, CALL, "{mode:?} {hz} {off}");
            assert!((rx.hz() - hz - off).abs() < 1.5, "{mode:?} {}", rx.hz());
        }
    }
}

#[test]
fn accents_go_there_and_back() {
    let line = "Grüße aus Köln, José: ½ £5 ça va?\nÆØÅ ÿ";
    for mode in Mode::ALL {
        let x = with_silence(sent(mode, false, 1000.0, line, RATE), 0.3, 1.0);
        assert_eq!(read(set(mode, 1000.0), &x).0, line, "{mode:?}");
    }
}

#[test]
fn in_noise() {
    // PSK31's whole copy at −10 dB in 2.5 kHz (theory: one bit in 5000 wrong), and the others at theirs.
    let line = "the name is Ann, QTH Leeds, ur RST 599 ";
    for (mode, db, most) in [(Mode::Psk31, -10.0, 2), (Mode::Psk63, -7.0, 2), (Mode::Qpsk31, -8.0, 2)] {
        let text = line.repeat(8);
        let mut x = with_silence(sent(mode, false, 1002.0, &text, RATE), 1.0, 1.0);
        let p = power(&x[2 * RATE as usize..x.len() - 4 * RATE as usize]);
        noisy(&mut x, p, db, 4242);
        let (got, _) = read(set(mode, 1000.0), &x);
        let wrong = distance(&got, &text);
        assert!(wrong <= most, "{mode:?} {db}: {wrong} wrong\n{got}");
    }
}

#[test]
fn the_figures_are_right() {
    for mode in Mode::ALL {
        for db in [-5.0, 5.0, 15.0] {
            let mut x = sent(mode, false, 1000.0, &"the name is Ann and the QTH is Leeds ".repeat(6), RATE);
            let p = power(&x);
            noisy(&mut x, p, db, 99);
            x.truncate(x.len() - 5 * RATE as usize);
            let mut rx = Rx::new(set(mode, 1000.0), RATE);
            let (mut sum, mut n) = (0.0, 0);
            for c in x.chunks(RATE as usize / 2) {
                rx.process(c);
                if rx.state() == 2 {
                    sum += rx.snr_db();
                    n += 1;
                }
            }
            let got = sum / n as f64;
            assert!((got - db).abs() < 2.4, "{mode:?} {db} read as {got}");
        }
    }
}

#[test]
fn it_follows_a_drift() {
    // 12 Hz up in the over (0.3 Hz/s): a mixer's warming up.
    for (mode, rate_hz) in [(Mode::Psk31, 0.3), (Mode::Psk63, 0.6), (Mode::Qpsk31, 0.15)] {
        let text = "the quick brown fox jumps over the lazy dog ".repeat(4);
        let mut tx = Tx::new(Settings { mode, reverse: false }, 1000.0, RATE);
        tx.push(&text);
        tx.end();
        let mut x = Vec::new();
        loop {
            let mut b = [0f32; 1200];
            tx.hz += rate_hz * 0.1;
            let n = tx.fill(&mut b);
            x.extend_from_slice(&b[..n]);
            if n < b.len() {
                break;
            }
        }
        let p = power(&x);
        noisy(&mut x, p, 0.0, 5);
        let end = tx.hz;
        assert_eq!(
            read(set(mode, 1000.0), &with_silence(x, 0.5, 1.0)).0.trim_end(),
            text.trim_end(),
            "{mode:?}, to {end}"
        );
    }
}

#[test]
fn without_afc_it_stays_where_it_was_put() {
    let x = with_silence(sent(Mode::Psk31, false, 1002.0, CALL, RATE), 0.5, 1.0);
    let s = RxSettings { afc: false, ..set(Mode::Psk31, 1000.0) };
    let (got, rx) = read(s, &x);
    assert_eq!(rx.hz(), 1000.0);
    assert_eq!(got, CALL, "2 Hz off is still readable");
}

#[test]
fn qpsk_from_the_other_sideband() {
    let x = with_silence(sent(Mode::Qpsk31, true, 1000.0, CALL, RATE), 0.5, 1.0);
    let (got, rx) = read(set(Mode::Qpsk31, 1000.0), &x);
    assert_eq!(got, CALL, "Auto finds the sense");
    assert!(rx.reverse());
    let as_set = |sense| read(RxSettings { sense, ..set(Mode::Qpsk31, 1000.0) }, &x).0;
    assert_eq!(as_set(Sense::Reverse), CALL);
    assert_ne!(as_set(Sense::Normal), CALL, "the wrong one doesn't read");
    // BPSK is the same on both.
    let x = with_silence(sent(Mode::Psk31, true, 1000.0, CALL, RATE), 0.5, 1.0);
    assert_eq!(read(set(Mode::Psk31, 1000.0), &x).0, CALL);
}

/// Two stations at once, the second `gap` Hz up and `db` stronger.
fn two(mode: Mode, gap: f64, db: f64) -> (Vec<f32>, String, String) {
    let (a, b) = ("the first station is here, name Ann k".repeat(2), "another one calling CQ de M0XYZ M0XYZ".repeat(2));
    let x = sent(mode, false, 1000.0, &a, RATE);
    let y = sent(mode, false, 1000.0 + gap, &b, RATE);
    let g = 10f64.powf(db / 20.0) as f32;
    let n = x.len().max(y.len() + 5000);
    let mut out = vec![0f32; n];
    for (o, v) in out.iter_mut().zip(&x) {
        *o += v;
    }
    for (o, v) in out[5000..].iter_mut().zip(&y) {
        *o += v * g;
    }
    noisy(&mut out, 0.375, 5.0, 31);
    (with_silence(out, 0.5, 1.5), a, b)
}

#[test]
fn two_signals_60_hz_apart() {
    for db in [0.0, 10.0] {
        let (x, a, b) = two(Mode::Psk31, 60.0, db);
        assert!(read(set(Mode::Psk31, 1000.0), &x).0.contains(&a), "{db}");
        assert!(read(set(Mode::Psk31, 1060.0), &x).0.contains(&b), "{db}");
        let (x, a, b) = two(Mode::Qpsk31, 60.0, db);
        assert!(read(set(Mode::Qpsk31, 1000.0), &x).0.contains(&a), "QPSK {db}");
        assert!(read(set(Mode::Qpsk31, 1060.0), &x).0.contains(&b), "QPSK {db}");
    }
}

#[test]
fn nothing_is_read_that_isnt_there() {
    let s = RATE as usize;
    // Noise: ten minutes of it.
    let mut noise = vec![0f32; 600 * s];
    noisy(&mut noise, 1.0, 0.0, 12345);
    for mode in Mode::ALL {
        let (got, _) = read(set(mode, 1000.0), &noise);
        assert!(got.len() <= 6, "{mode:?} noise: {got:?}");
        let tone: Vec<f32> = (0..20 * s).map(|i| (2.0 * PI * 1001.0 * i as f64 / s as f64).sin() as f32).collect();
        let (got, rx) = read(set(mode, 1000.0), &tone);
        assert_eq!((got.as_str(), rx.state()), ("", 1), "{mode:?} a carrier");
        assert_eq!(read(set(mode, 1000.0), &vec![0.0; 5 * s]).0, "", "silence");
    }
    // RTTY, and CW, on the frequency.
    let mut r = rtty::Tx::new(rtty::Settings::from_options([]).unwrap(), 1000.0, RATE);
    r.push("CQ CQ DE M0ABC RYRYRYRY ");
    r.end();
    let mut x = vec![0f32; 30 * s];
    r.fill(&mut x);
    let dot = s * 6 / 100;
    let cw: Vec<f32> = (0..30 * s)
        .map(|i| {
            let on = [1, 0, 1, 1, 1, 0, 1, 0, 0, 0][i / dot % 10] == 1;
            if on { (2.0 * PI * 1000.0 * i as f64 / s as f64).sin() as f32 } else { 0.0 }
        })
        .collect();
    for (name, x) in [("RTTY", x), ("CW", cw)] {
        for mode in Mode::ALL {
            let mut x = x.clone();
            noisy(&mut x, 0.5, 20.0, 3);
            let (got, _) = read(set(mode, 1000.0), &x);
            assert!(got.len() <= if mode.qpsk() { 20 } else { 8 }, "{name} {mode:?}: {got:?}");
        }
    }
}

#[test]
fn any_samples_at_all() {
    let mut g = Noise(9);
    let mut junk: Vec<f32> = (0..60_000)
        .map(|i| match i % 7 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 => 1e30,
            4 => -1e-30,
            _ => g.gauss() as f32,
        })
        .collect();
    for mode in Mode::ALL {
        let mut rx = Rx::new(set(mode, 1000.0), RATE);
        rx.process(&junk);
        rx.process(&[]);
        rx.process(&junk[..1]);
        rx.take_events();
    }
    let mut band = Band::new(RATE, 150.0, 3150.0);
    band.process(&junk);
    band.process(&[]);
    // And afterwards a station still reads.
    junk.iter_mut().for_each(|v| *v = 0.0);
    let mut rx = Rx::new(set(Mode::Psk31, 1000.0), RATE);
    rx.process(&[f32::NAN, f32::INFINITY]);
    rx.process(&with_silence(sent(Mode::Psk31, false, 1000.0, CALL, RATE), 0.2, 1.0));
    assert_eq!(text(&rx.take_events()), CALL);
}

#[test]
fn squelch_open_shows_the_noise_and_tight_only_the_solid() {
    let mut noise = vec![0f32; 60 * RATE as usize];
    noisy(&mut noise, 1.0, 0.0, 8);
    let at = |squelch, x: &[f32]| read(RxSettings { squelch, ..set(Mode::Psk31, 1000.0) }, x).0;
    assert!(at(Squelch::Open, &noise).len() > 50);
    assert_eq!(at(Squelch::Tight, &noise), "");
    let x = with_silence(sent(Mode::Psk31, false, 1000.0, CALL, RATE), 0.5, 1.0);
    assert_eq!(at(Squelch::Tight, &x), CALL);
}

/// An amplifier that flattens the peaks: the third-order products are what the readout is for.
#[test]
fn imd_is_measured_while_it_idles() {
    let idle = |drive: f32, db: f64| {
        let mut tx = Tx::new(Settings { mode: Mode::Psk31, reverse: false }, 1000.0, RATE);
        let mut x = vec![0f32; 8 * RATE as usize];
        tx.fill(&mut x);
        for v in &mut x {
            *v = (*v * drive).tanh() / drive;
        }
        noisy(&mut x, 0.375, db, 6);
        read(set(Mode::Psk31, 1000.0), &x).1.imd()
    };
    let clean = idle(0.05, 30.0).expect("measured");
    assert!(clean.db < -30.0, "{clean:?}");
    let driven = idle(1.0, 40.0).expect("measured");
    // (tanh at 1: the two tones' products, by the series, some 26 dB down)
    let over = idle(3.0, 40.0).expect("measured");
    assert!(!driven.at_best && (-32.0..-19.0).contains(&driven.db), "{driven:?}");
    assert!(!over.at_best && over.db > driven.db + 4.0, "{over:?}");
    let weak = idle(0.05, 0.0);
    assert!(weak.is_none_or(|i| i.at_best), "{weak:?}: noise isn't IMD");
}

// ---- the whole passband ----

/// Each signal's text (from when it was last found), mode and frequency.
fn band_read(x: &[f32]) -> (BTreeMap<u32, (Mode, String)>, Band) {
    let mut band = Band::new(RATE, 150.0, 3150.0);
    let mut all: BTreeMap<u32, (Mode, String)> = BTreeMap::new();
    for c in x.chunks(1200) {
        band.process(c);
        for (id, h) in band.take() {
            match h {
                Heard::Found(m) => {
                    all.insert(id, (m, String::new()));
                }
                Heard::Rx(Event::Char(c, _)) => all.get_mut(&id).expect("found first").1.push(c),
                Heard::Rx(_) | Heard::Gone => {}
            }
        }
    }
    (all, band)
}

fn crowd(stations: &[(Mode, f64, f64)], seconds: usize, db: f64) -> (Vec<f32>, Vec<String>) {
    let mut x = vec![0f32; seconds * RATE as usize];
    let mut texts = Vec::new();
    for (k, &(mode, hz, level)) in stations.iter().enumerate() {
        let text = format!("CQ CQ de M{k}ABC M{k}ABC the weather is fine, name Ann {k} pse k");
        let y = sent(mode, k % 2 == 1, hz, &text, RATE);
        let g = 10f64.powf(level / 20.0) as f32;
        let at = 6000 + k * 7001 % (3 * RATE as usize);
        for (o, v) in x[at..].iter_mut().zip(&y) {
            *o += v * g;
        }
        texts.push(text);
    }
    noisy(&mut x, 0.375, db, 71);
    (x, texts)
}

#[test]
fn everyone_in_the_passband_is_read_from_the_start() {
    let stations = [
        (Mode::Psk31, 400.0, 0.0),
        (Mode::Psk31, 460.0, 6.0),
        (Mode::Psk31, 1000.0, -6.0),
        (Mode::Psk63, 1300.0, 3.0),
        (Mode::Qpsk31, 1600.0, 0.0),
        (Mode::Psk31, 2203.7, 12.0),
        (Mode::Qpsk31, 2400.0, 3.0),
        (Mode::Psk31, 2950.0, 0.0),
    ];
    let (x, texts) = crowd(&stations, 30, 3.0);
    let (got, band) = band_read(&x);
    for (k, &(mode, hz, _)) in stations.iter().enumerate() {
        let hit = got.values().find(|g| g.1.contains(&texts[k]));
        assert_eq!(hit.map(|g| g.0), Some(mode), "{hz} Hz: {got:#?}");
    }
    assert_eq!(got.len(), stations.len(), "and no one else: {got:#?}");
    assert_eq!(band.signals().iter().filter(|s| s.read).count(), stations.len());
}

/// As the carrier after an over stops, the noise may for a moment look like four phases as much as two: no QPSK31.
#[test]
fn an_ended_over_is_not_taken_for_qpsk() {
    for seed in 1..=300 {
        let mut x = with_silence(sent(Mode::Psk31, false, 1000.0, "e", RATE), 0.0, 4.0);
        noisy(&mut x, 0.375, 11.0, seed);
        let mut rx = Rx::new(set(Mode::Psk31, 1000.0), RATE);
        for c in x.chunks(RATE as usize / 25) {
            rx.process(c);
            assert_eq!(rx.really(), None, "seed {seed}");
        }
    }
}

/// Without a noise to hide them, a signal's own skirts stand up too: they are no stations.
#[test]
fn a_strong_stations_skirts_are_no_ones() {
    for mode in Mode::ALL {
        let text = "a strong clean station with nothing else on ".repeat(3);
        let x = with_silence(sent(mode, false, 1500.0, &text, RATE), 1.0, 1.0);
        let (all, _) = band_read(&x);
        let got: Vec<_> = all.values().map(|(m, t)| (*m, t.as_str())).collect();
        assert_eq!(got, [(mode, text.as_str())]);
    }
}

/// An over ends, its carrier stops, and there's the noise again: what was read stays read, as it was.
#[test]
fn an_overs_end_changes_nothing() {
    for seed in 1..=90 {
        let mode = Mode::ALL[seed as usize % 3];
        let mut x = with_silence(sent(mode, false, 1655.0, CALL, RATE), 1.5, 9.0);
        noisy(&mut x, 0.375, [12.0, 6.0, 1.0][seed as usize / 3 % 3], seed);
        let (all, _) = band_read(&x);
        let got: Vec<_> = all.values().collect();
        // (a stray letter as it closes, now and then)
        let right = |(m, t): &(Mode, String)| *m == mode && t.starts_with(CALL) && t.len() <= CALL.len() + 2;
        assert!(got.len() == 1 && right(got[0]), "seed {seed}, {mode:?}: {got:?}");
    }
}

#[test]
fn an_empty_passband_lists_no_one() {
    let mut x = vec![0f32; 300 * RATE as usize];
    noisy(&mut x, 1.0, 0.0, 555);
    // (with a carrier, a CW station and an RTTY one in it)
    let mut r = rtty::Tx::new(rtty::Settings::from_options([]).unwrap(), 2200.0, RATE);
    r.push(&"CQ CQ DE M0ABC M0ABC RYRYRYRY ".repeat(40));
    let mut fsk = vec![0f32; x.len()];
    r.fill(&mut fsk);
    for (i, v) in x.iter_mut().enumerate() {
        let t = i as f64 / RATE as f64;
        *v += (2.0 * PI * 700.0 * t).sin() as f32 + fsk[i];
        if [1, 0, 1, 1, 1, 0, 1, 0, 0, 0][(t / 0.06) as usize % 10] == 1 {
            *v += (2.0 * PI * 1700.0 * t).sin() as f32;
        }
    }
    let (got, _) = band_read(&x);
    assert!(got.values().all(|g| g.1.len() < 4) && got.len() <= 2, "{got:#?}");
}

#[test]
fn a_click_near_a_signal_finds_it() {
    let (x, _) = crowd(&[(Mode::Psk31, 1000.0, 0.0), (Mode::Psk63, 1500.0, 0.0)], 9, 5.0);
    let (_, mut band) = band_read(&x);
    let near = |band: &mut Band, hz| band.find(hz, 50.0);
    let (hz, mode) = near(&mut band, 1018.0).unwrap();
    assert!((hz - 1000.0).abs() < 1.5 && mode == Some(Mode::Psk31), "{hz} {mode:?}");
    let (hz, mode) = near(&mut band, 1470.0).unwrap();
    assert!((hz - 1500.0).abs() < 2.5 && mode == Some(Mode::Psk63), "{hz} {mode:?}");
    assert_eq!(near(&mut band, 2500.0), None);
}

#[test]
fn a_station_that_stops_goes_after_a_while_and_a_reset_forgets_them() {
    let (mut x, _) = crowd(&[(Mode::Psk31, 1000.0, 0.0)], 20, 5.0);
    let mut quiet = vec![0f32; 100 * RATE as usize];
    noisy(&mut quiet, 0.375, 5.0, 4);
    let mut band = Band::new(RATE, 150.0, 3150.0);
    band.process(&x);
    assert_eq!(band.signals().iter().filter(|s| s.read).count(), 1);
    band.process(&quiet);
    assert!(band.take().iter().any(|(_, h)| *h == Heard::Gone));
    assert!(band.signals().iter().all(|s| !s.read));
    x.truncate(15 * RATE as usize);
    band.process(&x);
    band.take();
    band.reset();
    assert!(band.signals().is_empty() && band.take().iter().any(|(_, h)| *h == Heard::Gone));
}

/// Overs with noise between them, as a contest's come: each read, not taken half a symbol rate off its frequency (as
/// likely a place as its own while it idles, but every bit the other way there).
#[test]
fn overs_after_noise_are_read() {
    for mode in Mode::ALL {
        const N: u64 = 80;
        let said = "TU OH5VT TEST ";
        let mut missed = Vec::new();
        for n in 0..N {
            let mut x = Vec::new();
            for _ in 0..4 {
                x.extend(with_silence(sent(mode, false, 1000.0, said, 12000), 1.0 + (n % 13) as f64 * 0.9, 1.5));
            }
            let p = power(&sent(mode, false, 1000.0, said, 12000));
            noisy(&mut x, p, 20.0, n + 1);
            let (got, rx) = read(set(mode, 1000.0), &x);
            let times = got.matches("OH5VT").count();
            if times < 4 {
                missed.push((n, times, rx.hz(), got));
            }
        }
        assert!(missed.is_empty(), "{mode:?}: {} of {N}: {:?}", missed.len(), &missed[..missed.len().min(4)]);
    }
}

/// An idling signal heard half a symbol rate off, where the receiver may stray in noise: its carrier is found, not its
/// keying's line, which stands where the receiver is.
#[test]
fn an_idling_carrier_is_found_from_half_a_rate_off() {
    for (n, from) in [-0.5, 0.0, 0.5].into_iter().cycle().take(300).enumerate() {
        let mut g = Noise(n as u64 * 7919 + 1);
        let (phase, start) = (g.uniform(), g.uniform());
        let x: Vec<C> = (0..1024)
            .map(|i| {
                let t = i as f64 / 16.0;
                let v = C::turn(2.0 * PI * (from * t + phase)) * (PI * (t + start)).cos() as f32;
                C { re: v.re + 0.3 * g.gauss() as f32, im: v.im + 0.3 * g.gauss() as f32 }
            })
            .collect();
        let found = carrier(&x, false, 0.38, true).expect("a carrier").offset;
        assert!((found - from).abs() < 0.02, "{n}: {found}, not {from}");
    }
}
