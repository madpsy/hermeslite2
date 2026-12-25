//! The receiver against the original, stage by stage and frame by frame.

use super::bank::{Bank, Detector};
use super::bits::How;
use super::*;
use crate::ax25;
use crate::tests::Gen;
use crate::tx::{self, Transmitter};
use std::collections::HashSet;

/// A hash of each stage over a whole recording: the band-pass's output, the discriminator's or the low-pass's, the
/// interpolator's (these of the last demodulator run), every demodulator's state after each block, and the DCD's.
struct Stages([u64; 5]);

impl Stages {
    fn number(&mut self, k: usize, v: u32) {
        self.0[k] = (self.0[k] ^ v as u64).wrapping_mul(0x100_0000_01B3);
    }

    fn floats(&mut self, k: usize, x: &[f32]) {
        x.iter().for_each(|x| self.number(k, x.to_bits()));
    }

    fn block(&mut self, b: &Bank, s: &Settings) {
        let end = b.mode.times * BLOCK;
        let fsk = b.mode.keying == modes::Keying::Fsk;
        if s.emphasis == Emphasis::None {
            self.floats(0, &b.w.band);
        }
        if fsk {
            self.floats(1, &b.w.turn);
            if b.mode.times > 1 {
                self.floats(2, &b.w.si[..end]);
            }
        } else if b.mode.times > 1 {
            self.floats(1, &b.w.fi);
            self.floats(1, &b.w.fq);
        }
        for o in &b.offsets {
            let mut demods: Vec<_> = o.demods.iter().collect();
            demods.sort_by_key(|d| d.emphasis);
            for d in demods {
                match &d.detector {
                    Detector::Fsk { read, .. } => read.trace(&mut |v| self.number(3, v)),
                    Detector::Psk { read, .. } => read.trace(&mut |v| self.number(3, v)),
                }
            }
        }
        b.dcd.trace(&mut |v| self.number(4, v));
    }
}

/// Recordings made here, and what the original (its Linux build) makes of them: a line each of what goes in, a hash of
/// each of its stages, and each frame's block, hash and way it was got (P: plain, M: by memory, S: a bit turned over,
/// X: FX.25, I: IL2P, with its quality; ?: it doesn't say, the calls being odd).
const GOLDEN: &str = include_str!("../../tests/data/rx.txt");

const FNV: u64 = 0xcbf2_9ce4_8422_2325;

fn hash(b: &[u8]) -> u64 {
    b.iter().fold(FNV, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01B3))
}

/// Transmissions of a frame or two (or of one frame, all of them), with noise of `noise` at its peaks.
struct Signal {
    x: Vec<f32>,
    frames: Vec<Vec<u8>>,
}

fn signal(modem: Modem, set: impl Fn(&mut tx::Settings), noise: f32, seed: u64) -> Signal {
    signal_by(modem, set, noise, seed, 0, |_| ())
}

fn signal_by(
    modem: Modem,
    set: impl Fn(&mut tx::Settings),
    noise: f32,
    seed: u64,
    repeats: usize,
    how: impl Fn(&mut Transmitter),
) -> Signal {
    let mut g = Gen::new(seed);
    let mut s = tx::Settings::new(modem);
    s.txdelay_ms = 150;
    set(&mut s);
    let mut tx = Transmitter::new(s);
    how(&mut tx);
    let mut x = vec![0.0; 700 + g.below(512)];
    let mut frames = Vec::new();
    for k in 0..repeats.max(4) {
        let count = if repeats > 0 { 1 } else { 1 + g.below(2) };
        for _ in 0..count {
            if repeats == 0 || k == 0 {
                let n = 15 + g.below(45);
                frames.push(g.frame(n));
            }
            tx.push(frames.last().unwrap()).unwrap();
        }
        let start = x.len();
        let mut n = BLOCK;
        while n == BLOCK {
            let at = x.len();
            x.resize(at + BLOCK, 0.0);
            n = tx.fill(&mut x[at..]);
            x.truncate(at + n);
        }
        x[start..].iter_mut().for_each(|x| *x *= 0.25);
        x.resize(x.len() + 1000 + g.below(3000), 0.0);
    }
    for x in &mut x {
        let sum: i64 = (0..4).map(|_| g.below(65_536) as i64 - 32_768).sum();
        *x = ((*x * 32768.0 + sum as f32 * noise / 131_072.0) as i16) as f32 / 32768.0;
    }
    Signal { x, frames }
}

fn golden(what: &str) -> (Settings, Vec<f32>) {
    let mut w = what.split(' ');
    let modem = Modem::from_number(w.next().unwrap().parse().unwrap()).unwrap();
    let mut s = Settings::new(modem);
    let (mut noise, mut seed, mut framing, mut repeats) = (0.0, 0, 0, 0);
    for a in w {
        let (k, v) = a.split_once('=').unwrap();
        let v = v.parse().unwrap();
        match k {
            "noise" => noise = v as f32,
            "seed" => seed = v as u64,
            "tx" => framing = v,
            "repeats" => repeats = v as usize,
            _ => set(&mut s, k, v),
        }
    }
    let signal = signal_by(
        modem,
        |t| {
            t.hz = s.hz;
            t.fx25 = if framing == 1 { Fx25::Both } else { Fx25::Off };
            t.il2p = if framing >= 2 { Il2p::Both } else { Il2p::Off };
            t.il2p_crc = framing == 3;
        },
        noise,
        seed,
        repeats,
        |t| t.as_original(&[]),
    );
    (s, signal.x)
}

/// Every stage bit for bit, and every frame at its block. (`PACKET_GOLDEN`: a folder to write the recordings to, for
/// the original.)
#[test]
fn as_the_original() {
    for (k, line) in GOLDEN.lines().enumerate() {
        let mut part = line.split(" | ");
        let what = part.next().unwrap();
        let (s, x) = golden(what);
        if let Ok(dir) = std::env::var("PACKET_GOLDEN") {
            let b: Vec<u8> = x.iter().flat_map(|x| ((x * 32768.0) as i16).to_le_bytes()).collect();
            std::fs::write(format!("{dir}/{k}.s16"), b).unwrap();
            continue;
        }
        let (heard, stages) = run(&s, &x);
        assert_eq!(stages.0.map(|h| format!("{h:016x}")).join(" "), part.next().unwrap(), "{what}");
        let way = |how: &str| {
            let last = how.rsplit("][").next().unwrap();
            if let Some(q) = last.strip_prefix('Q') {
                return format!("I{}", q.split('-').next().unwrap());
            }
            last.replace("IL2P", "I").replace("FX25", "X").replace("AX25", "P")[..1].to_string()
        };
        let theirs: Vec<_> = part.next().unwrap().split_terminator(' ').collect();
        assert_eq!(heard.len(), theirs.len(), "{what}");
        for (h, t) in heard.iter().zip(theirs) {
            let way = if t.ends_with('?') { "?".into() } else { way(&h.how) };
            assert_eq!(format!("{}:{:016x}:{way}", h.at, hash(&h.data)), t, "{what}");
        }
    }
}

fn heard(s: Settings, x: &[f32]) -> Vec<Heard> {
    let mut rx = Receiver::new(s);
    rx.feed(x);
    rx.take()
}

/// How many of the signal's frames came, and that each came once, and nothing else.
fn got(s: Settings, signal: &Signal) -> usize {
    let mut left = signal.frames.clone();
    for h in heard(s, &signal.x) {
        let i = left.iter().position(|f| *f == h.data).unwrap_or_else(|| panic!("{:?} not sent, or not again", h));
        left.swap_remove(i);
    }
    signal.frames.len() - left.len()
}

const MODEMS: [u32; 17] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 17];

fn modems() -> impl Iterator<Item = Modem> {
    MODEMS.into_iter().map(|m| Modem::from_number(m).unwrap())
}

/// Every modem, with one demodulator and with everything on: all that was sent, once, whatever size the pieces are.
#[test]
fn all_modems_in_any_pieces() {
    for modem in modems() {
        let sent = signal(modem, |_| (), 300.0, 5);
        let mut s = Settings::new(modem);
        // (the 4800 Bd 8PSK loses one now and then to its own filters, in the original too)
        let most = sent.frames.len() - (modem == Modem::from_number(13).unwrap()) as usize;
        assert!(got(s, &sent) >= most, "{modem:?}");
        s.pairs = 2;
        s.emphasis = Emphasis::All;
        s.il2p = Il2p::Both;
        assert!(got(s, &sent) >= most, "{modem:?}");

        let whole = heard(s, &sent.x);
        let mut rx = Receiver::new(s);
        let mut g = Gen::new(1);
        let mut x = &sent.x[..];
        while !x.is_empty() {
            let n = g.below(1500).min(x.len());
            rx.feed(&x[..n]);
            x = &x[n..];
        }
        assert_eq!(rx.take(), whole, "{modem:?}");
    }
}

/// KISS asks for packets of 1024 bytes and more: sent and read whole by those whose format takes them (with FX.25 set
/// too: such a frame goes without), refused in words by those whose doesn't.
#[test]
fn long_frames() {
    let frame = Gen::new(9).frame(ax25::MAX_FRAME + 1);
    for modem in Modem::ALL.iter().copied().filter(|m| !["ardop", "mpsk400"].contains(&m.id())) {
        for (fx25, n) in [(Fx25::Off, ax25::MAX_FRAME), (Fx25::Both, 1100)] {
            let mut t = tx::Settings::new(modem);
            t.fx25 = fx25;
            let mut tx = Transmitter::new(t);
            assert!(tx.push(&frame).unwrap_err().contains("too long"), "{modem:?}");
            // (the 4800 Bd 8PSK and QPSK lose some frames, short ones too, to their own filters, as the original's do:
            // more than one tried)
            let sent: Vec<_> = (0..4).map(|k| Gen::new(20 + k).frame(n)).collect();
            sent.iter().for_each(|f| tx.push(f).unwrap());
            let mut x = vec![0.0; 4 * modem.rate() as usize + 40 * n * modem.rate() as usize / 100];
            let k = tx.fill(&mut x[1000..]);
            x.truncate(1000 + k + 4000);
            x.iter_mut().for_each(|x| *x *= 0.25);
            let mut s = Settings::new(modem);
            s.fx25 = fx25;
            let heard = heard(s, &x);
            let got = sent.iter().filter(|f| heard.iter().any(|h| h.data == **f)).count();
            let most = if [Modem::Psk8_4800, Modem::Qpsk4800].contains(&modem) { 1 } else { 4 };
            assert!(got >= most, "{modem:?} {n}: {got}");
        }
        // IL2P's length has ten bits.
        let mut t = tx::Settings::new(modem);
        t.il2p = Il2p::Both;
        let mut tx = Transmitter::new(t);
        assert!(tx.push(&frame[..1100]).unwrap_err().contains("IL2P can't carry"), "{modem:?}");
        tx.push(&frame[..1000]).unwrap();
    }
}

/// FX.25 with BPSK, which the original sends but doesn't receive: more frames in the noise, none twice.
#[test]
fn fx25_with_bpsk() {
    for (m, noise) in [(4, 16_000.0), (5, 22_000.0), (6, 30_000.0), (7, 9_000.0)] {
        let modem = Modem::from_number(m).unwrap();
        let mut plain = 0;
        let mut fec = 0;
        for seed in 0..4 {
            let sent = signal(modem, |t| t.fx25 = Fx25::Both, noise, seed);
            let mut s = Settings::new(modem);
            s.pairs = 1;
            fec += got(s, &sent);
            s.fx25 = Fx25::Off;
            plain += got(s, &sent);
        }
        assert!(fec >= 20 && plain <= 16, "{modem:?}: {fec}, without {plain}");
    }
}

/// The four-carrier modem, off tune and with as much noise as signal.
#[test]
fn four_carriers() {
    for (off, noise) in [(0.0, 14_000.0), (15.0, 13_000.0), (-15.0, 13_000.0)] {
        let sent = signal(Modem::Mpsk400, |t| t.hz += off, noise, 3);
        assert_eq!(got(Settings::new(Modem::Mpsk400), &sent), sent.frames.len(), "{off} Hz off");
    }
}

/// With all pre-emphases, whatever comes with none comes too. (Not so in the original, where each worked on what the
/// one before it had left.)
#[test]
fn every_emphasis_its_own() {
    let (mut chained, mut ours) = (0, 0);
    for (m, noise) in [(0, 24_000.0), (1, 10_000.0), (3, 7_000.0), (4, 11_000.0), (10, 6_000.0)] {
        for seed in 0..3 {
            let modem = Modem::from_number(m).unwrap();
            let sent = signal(modem, |_| (), noise, seed);
            let mut s = Settings::new(modem);
            let flat: Vec<_> = heard(s, &sent.x).into_iter().map(|h| h.data).collect();
            s.emphasis = Emphasis::All;
            let all: HashSet<_> = heard(s, &sent.x).into_iter().map(|h| h.data).collect();
            assert!(flat.iter().all(|f| all.contains(f)), "{modem:?} {seed}");
            ours += all.len();
            chained += run(&s, &sent.x).0.len();
        }
    }
    assert!(ours > chained + 15, "{ours} {chained}");
}

fn bank() -> Bank {
    let mut s = Settings::new(Modem::Afsk1200);
    s.pairs = 1;
    Bank::new(&s, modes::Mode::of(s.modem).unwrap())
}

/// A frame ended by one demodulator in this block and another in the next is one; by the same one again, another.
#[test]
fn ended_in_two_blocks() {
    let mut b = bank();
    let mut heard = Vec::new();
    let frame = [7; 20];
    let mut block = |by: u64, times: usize| {
        for _ in 0..times {
            b.found.by = by;
            b.found.add(&frame, found::Kind::Ax25(How::Plain));
            b.end(0, &mut heard);
        }
        heard.len()
    };
    assert_eq!(block(0b010, 1), 1);
    assert_eq!(block(0b101, 1), 1, "the others, a block later");
    assert_eq!(block(0b101, 1), 2, "sent again");
    b.end(0, &mut Vec::new());
    b.found.by = 1;
    b.found.add(&frame, found::Kind::Ax25(How::Plain));
    b.end(0, &mut heard);
    assert_eq!(heard.len(), 3, "sent again later");
    assert_eq!(heard[0].data, frame[..18], "without its FCS");
}

/// Copies of an IL2P frame from several demodulators, some with a wrong CRC.
#[test]
fn copies_of_il2p() {
    let kind = |corrected, bad| found::Kind::Il2p { corrected, quality: Some(corrected), bad };
    for (copies, best) in [
        (vec![(3, true), (5, false)], (5, false)),
        (vec![(5, false), (3, true)], (3, false)),
        (vec![(5, false), (3, true), (4, false)], (4, false)),
        (vec![(3, true), (2, true)], (2, true)),
        (vec![(2, false), (3, false), (4, true)], (2, false)),
        (vec![(3, false), (1, false)], (1, false)),
    ] {
        let mut b = bank();
        for &(n, bad) in &copies {
            b.found.add(&[9; 20], kind(n, bad));
        }
        assert_eq!(b.found.frames.len(), 1);
        assert_eq!(b.found.frames[0].kind(), kind(best.0, best.1), "{copies:?}");
    }
}

/// Less than the original hands on: noise that happened to check.
#[test]
fn too_short() {
    let mut b = bank();
    let mut heard = Vec::new();
    for n in [8, 14, 15] {
        b.found.add(&vec![1; n], found::Kind::Ax25(How::Plain));
    }
    for n in [12, 13] {
        b.found.add(&vec![2; n], found::Kind::Il2p { corrected: 0, quality: None, bad: false });
    }
    b.end(0, &mut heard);
    assert_eq!(heard.iter().map(|h| h.data.len()).collect::<Vec<_>>(), [13, 13]);
}

#[test]
fn how_its_put() {
    use found::{FEC, Kind, Marks, PLAIN, report};
    let m = |b: [u8; 3]| b.map(|best| Marks { best }).to_vec();
    let one = vec![vec![Marks { best: PLAIN }]];
    assert_eq!(report(&one, Kind::Ax25(How::Plain), None), "+][AX25");
    let three = vec![m([0, PLAIN, FEC])];
    assert_eq!(report(&three, Kind::Fx25, Some(1715.4)), "-+F][FX25 1715");
    let all = vec![m([0, 1, 0]), m([0, 0, 2]), m([0, 0, 0])];
    assert_eq!(report(&all, Kind::Ax25(How::Single), None), "$#-][-$#][SINGLE AX25");
    let il2p = Kind::Il2p { corrected: 3, quality: Some(97), bad: false };
    assert_eq!(report(&one, il2p, None), "+][IL2P][Q97-3");
    assert_eq!(report(&one, Kind::Il2p { corrected: 3, quality: None, bad: false }, None), "+][IL2P-3");
    let bad = Kind::Il2p { corrected: 0, quality: Some(80), bad: true };
    assert_eq!(report(&three, bad, Some(1700.0)), "-+F][IL2P 1700 BADCRC][Q80");
    assert_eq!(report(&one, Kind::Mpsk { corrected: 2, off: -4.26 }, None), "+][MPSK][Err: 2 dF: -4.3");
}

/// The channel is busy while there's a signal, and not in silence or noise.
#[test]
fn channel_busy() {
    for modem in modems() {
        let share = |x: &[f32]| {
            let mut rx = Receiver::new(Settings::new(modem));
            let blocks = x.as_chunks::<BLOCK>().0;
            let busy = blocks.iter().filter(|x| {
                rx.feed(*x);
                rx.busy()
            });
            busy.count() as f32 / blocks.len() as f32
        };
        let sent = signal(modem, |t| t.txdelay_ms = 1000, 100.0, 2);
        let noise: Vec<f32> = {
            let mut g = Gen::new(9);
            (0..240_000).map(|_| g.below(8000) as f32 / 32768.0 - 0.122).collect()
        };
        let (signal, noise) = (share(&sent.x), share(&noise));
        assert!(signal > 0.85 && noise < 0.22, "{modem:?}: {signal} {noise}");
    }
}

/// Nothing upsets it: not numbers, huge ones, full-scale noise, any settings.
#[test]
fn rubbish() {
    let mut g = Gen::new(77);
    for k in 0..68 {
        let modem = Modem::from_number(MODEMS[k % 17]).unwrap();
        let s = Settings {
            hz: [1700.0, 0.0, -5e9, f32::NAN, f32::INFINITY, 6000.0, 300.0][g.below(7)],
            pairs: [0, 1, 8, 255][g.below(4)],
            pair_hz: [0, 30, 1000, 65535][g.below(4)],
            emphasis: [Emphasis::None, Emphasis::Db6, Emphasis::Db12, Emphasis::All][g.below(4)],
            bit_recovery: g.below(2) == 0,
            memory: [0, 1, 200, 65535][g.below(4)],
            fx25: Fx25::Both,
            il2p: [Il2p::Off, Il2p::Both, Il2p::Only][g.below(3)],
            il2p_crc: g.below(2) == 0,
            il2p_keep: g.below(2) == 0,
            dcd_threshold: [0, 40, 65535][g.below(3)],
            ..Settings::new(modem)
        };
        let mut rx = Receiver::new(s);
        rx.feed(&[]);
        for _ in 0..12 {
            let kind = g.below(6);
            let n = g.below(3000);
            let x: Vec<f32> = (0..n)
                .map(|i| match kind {
                    0 => f32::from_bits(g.next() as u32),
                    1 => [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e38, -1e38, 1e-42][g.below(6)],
                    2 => 0.0,
                    3 => 1.0,
                    4 => (i as f32 * 0.9).sin() * 2.0,
                    _ => g.below(65_536) as f32 / 32768.0 - 1.0,
                })
                .collect();
            rx.feed(&x);
            rx.take();
            rx.busy();
        }
        assert_eq!(rx.points().iter().filter(|p| !p.phase.is_finite()).count(), 0, "{s:?}");
    }
}

/// `PACKET_FILES`: a file of lines "modem option=value… file.s16", answered as the harness's `rx -S` does, with a line
/// "S …" after each. (Not a test unless it's set.)
#[test]
fn files() {
    let Ok(list) = std::env::var("PACKET_FILES") else { return };
    for line in std::fs::read_to_string(list).unwrap().lines() {
        let mut w = line.split(' ');
        let mut s = Settings::new(Modem::from_number(w.next().unwrap().parse().unwrap()).unwrap());
        let mut file = "";
        for a in w {
            match a.split_once('=') {
                Some((k, v)) => set(&mut s, k, v.parse().unwrap()),
                None => file = a,
            }
        }
        let bytes = std::fs::read(file).unwrap();
        let x: Vec<f32> = bytes.as_chunks().0.iter().map(|&b| i16::from_le_bytes(b) as f32 / 32768.0).collect();
        println!("== {line}");
        let (h, stages) = run(&s, &x);
        for h in h {
            println!("F {} {}", h.at, h.data.iter().map(|b| format!("{b:02x}")).collect::<String>());
        }
        println!("S {}", stages.0.map(|h| format!("{h:016x}")).join(" "));
    }
}

fn set(s: &mut Settings, k: &str, n: u16) {
    match k {
        "hz" => s.hz = n as f32,
        "pairs" => s.pairs = n as u8,
        "pair_hz" => s.pair_hz = n,
        "emphasis" => s.emphasis = [Emphasis::None, Emphasis::Db6, Emphasis::Db12, Emphasis::All][n as usize],
        "recovery" => s.bit_recovery = n != 0,
        "memory" => s.memory = n,
        "fx25" => s.fx25 = [Fx25::Off, Fx25::Receive, Fx25::Both][n as usize],
        "il2p" => s.il2p = [Il2p::Off, Il2p::Receive, Il2p::Both, Il2p::Only][n as usize],
        "crc" => s.il2p_crc = n != 0,
        "keep" => s.il2p_keep = n != 0,
        "dcd" => s.dcd_threshold = n,
        _ => panic!("{k}"),
    }
}

/// All of it in, and what came of it, the original's way: the pre-emphases chained, no FX.25 with BPSK, a frame twice
/// when two demodulators end it in different blocks.
fn run(s: &Settings, x: &[f32]) -> (Vec<Heard>, Stages) {
    let mut s = *s;
    if modes::Mode::of(s.modem).unwrap().keying == modes::Keying::Bpsk {
        s.fx25 = Fx25::Off;
    }
    let s = &s;
    let mut rx = Receiver::new(*s);
    let Kind::Bank(b) = &mut rx.kind else { panic!() };
    b.chained = true;
    let mut stages = Stages([FNV; 5]);
    let mut heard = Vec::new();
    for x in x.as_chunks::<BLOCK>().0 {
        rx.feed(x);
        heard.extend(rx.take());
        let Kind::Bank(b) = &rx.kind else { panic!() };
        stages.block(b, s);
    }
    (heard, stages)
}
