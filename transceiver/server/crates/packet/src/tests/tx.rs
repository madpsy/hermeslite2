use super::{CALL, Gen, hashes, unhex};
use crate::tx::{Settings, Transmitter};
use crate::{Fx25, Il2p, Modem, ax25};

const VECTORS: &str = include_str!("../../tests/data/tx.txt");

/// An everyday UI frame, `n` bytes of text.
fn tidy(g: &mut Gen, n: usize) -> Vec<u8> {
    let mut f = Vec::new();
    for a in 0..2 {
        let k = 1 + g.below(6);
        f.extend((0..6).map(|i| if i < k { CALL[g.below(36)] << 1 } else { b' ' << 1 }));
        f.push(0x60 | (g.below(16) << 1) as u8 | if a == 0 { 0x80 } else { 1 });
    }
    f.extend([3, 0xf0]);
    f.extend(g.info(n));
    f
}

struct Case {
    settings: Settings,
    frames: Vec<Vec<u8>>,
}

fn case(g: &mut Gen, modem: usize, framing: usize) -> Case {
    let mut s = Settings::new(Modem::ALL[modem]);
    s.hz = if g.below(3) == 0 { 1700.0 } else { (100 + g.below(5000)) as f32 };
    s.txdelay_ms = [0, 1, 13, 40, 100, 250, 507, 250][g.below(8)];
    s.txtail_ms = [0, 5, 50, 111][g.below(4)];
    s.hi_tone_db = if g.below(2) != 0 { g.below(13) as u8 } else { 0 };
    s.fx25 = if framing == 1 { Fx25::Both } else { Fx25::Receive };
    s.il2p = if framing >= 2 { Il2p::Both } else { Il2p::Off };
    s.il2p_crc = framing == 3;
    let count = if g.below(2) != 0 { 1 } else { 1 + g.below(4) };
    let mut frames = Vec::new();
    for _ in 0..count {
        let n = if g.below(4) == 0 { g.below(256) } else { g.below(60) };
        frames.push(if framing >= 2 { tidy(g, n) } else { g.frame(15 + n) });
        let f = frames.last_mut().unwrap();
        while modem == 11 && (f.len() + 2) % 8 != 0 {
            f.push(g.below(256) as u8);
        }
    }
    Case { settings: s, frames }
}

fn run(t: &mut Transmitter, g: &mut Gen) -> Vec<i16> {
    let mut all = Vec::new();
    loop {
        // (asked for in pieces of any size)
        let mut out = vec![0.0; 1 + g.below(1500)];
        let n = t.fill(&mut out);
        all.extend(out[..n].iter().map(|x| {
            let v = x * 32768.0;
            assert!(v == v.trunc() && (-32768.0..=32767.0).contains(&v));
            v as i16
        }));
        if n < out.len() {
            return all;
        }
    }
}

fn hash(samples: &[i16]) -> u64 {
    let mut g = Gen::new(0);
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    g.data(&bytes);
    g.hash
}

/// Every sample the original's, over all the modems, framings and settings.
#[test]
fn samples() {
    let framed: Vec<Vec<Vec<u8>>> =
        VECTORS.lines().filter_map(|l| l.strip_prefix("framed ")).map(|l| l.split(' ').map(unhex).collect()).collect();
    let mut framed = framed.into_iter();
    let cases: Vec<_> = hashes(VECTORS, "tx").collect();
    assert_eq!(cases.len(), 17 * 4 * 12);
    let jobs: Vec<_> = cases
        .into_iter()
        .map(|(a, k, h)| (a / 10, a % 10, k, h, if a / 10 == 11 { framed.next().unwrap() } else { Vec::new() }))
        .collect();
    std::thread::scope(|scope| {
        for part in 0..4 {
            let jobs = &jobs;
            scope.spawn(move || {
                for (modem, framing, k, want, framed) in jobs.iter().skip(part).step_by(4) {
                    let mut g = Gen::new((modem * 1000 + framing * 100 + k) as u64);
                    let c = case(&mut g, *modem, *framing);
                    let mut t = Transmitter::new(c.settings);
                    c.frames.iter().for_each(|f| t.push(f).unwrap());
                    t.as_original(framed);
                    let got = run(&mut t, &mut g);
                    assert_eq!(hash(&got), *want, "modem {modem} framing {framing} case {k}: {} samples", got.len());
                    assert_eq!(t.sent(), c.frames.len());
                }
            });
        }
    });
}

/// It is as loud as it can be, with next to nothing cut off; and but for its level it is what the original sends.
#[test]
fn level() {
    let (mut samples, mut cut) = (0, 0);
    for modem in (0..18).filter(|&m| m != 15) {
        for framing in 0..4 {
            let mut g = Gen::new((31 * modem + framing) as u64);
            let mut c = case(&mut g, modem, framing);
            for _ in 0..3 {
                c.frames.push(tidy(&mut g, 200));
            }
            let mut two = [(); 2].map(|_| Transmitter::new(c.settings));
            if modem != 11 {
                two[1].as_original(&[]);
            }
            c.frames.iter().for_each(|f| two.iter_mut().for_each(|t| t.push(f).unwrap()));
            let [ours, theirs] = two.map(|mut t| run(&mut t, &mut g));
            samples += ours.len();
            let over = ours.iter().filter(|&&v| v == i16::MIN || v == i16::MAX).count();
            assert!(over <= ours.len() / 1000 && ours.iter().any(|v| v.saturating_abs() > 31_000), "{modem} {framing}");
            cut += over;
            assert_eq!(ours.len(), theirs.len());
            let whole = |v: i16| (8000..32767).contains(&v.saturating_abs());
            // (its level only falls, its clicks aside)
            let mut level = f32::MAX;
            for (&a, &b) in ours.iter().zip(&theirs).filter(|(a, b)| whole(**a) && whole(**b) && (**a > 0) == (**b > 0))
            {
                let l = b as f32 / a as f32;
                assert!(l < level * 1.001 && (0.88..1.45).contains(&l), "{modem} {framing}: {l} after {level}");
                level = level.min(l);
            }
        }
    }
    assert!(cut * 20_000 < samples, "{cut} of {samples}");
}

/// `open` says rightly whether a frame pushed then still joins, block by block.
#[test]
fn open() {
    let mut g = Gen::new(37);
    for (modem, framing) in [(0, 0), (6, 0), (0, 0), (1, 1), (4, 2), (13, 0)] {
        let mut s = case(&mut g, modem, framing).settings;
        (s.txdelay_ms, s.txtail_ms) = (50, 20);
        let (a, b) = (tidy(&mut g, 20), tidy(&mut g, 20));
        let mut answers = [0; 2];
        for blocks in 0.. {
            let mut t = Transmitter::new(s);
            t.push(&a).unwrap();
            let mut head = vec![0.0; 512 * blocks];
            if t.fill(&mut head) < head.len() {
                break;
            }
            let open = t.open();
            t.push(&b).unwrap();
            run(&mut t, &mut g);
            assert_eq!(t.sent(), if open { 2 } else { 1 }, "{modem} {framing} {blocks}");
            answers[open as usize] += 1;
        }
        assert!(answers.iter().all(|&n| n > 0), "{answers:?}");
    }
}

/// A frame pushed while the first still goes out joins it, as if both had been there; one pushed too late makes a
/// transmission of its own; nothing pushed, nothing comes.
#[test]
fn joining() {
    let mut g = Gen::new(19);
    for (modem, framing) in [(1, 0), (4, 1), (10, 2), (13, 0), (11, 0), (17, 3)] {
        let mut s = case(&mut g, modem, framing).settings;
        (s.txdelay_ms, s.txtail_ms) = (100, 50);
        let (a, b) = (tidy(&mut g, 50), tidy(&mut g, 30));
        let mut t = Transmitter::new(s);
        assert_eq!(t.fill(&mut [0.0; 10]), 0);
        t.push(&a).unwrap();
        let alone = run(&mut t, &mut g);
        assert_eq!(t.sent(), 1);
        assert_eq!(t.fill(&mut [0.0; 10]), 0);
        t.push(&b).unwrap();
        assert!(run(&mut t, &mut g).len() > 1000 && t.sent() == 2);

        let both = {
            let mut t = Transmitter::new(s);
            t.push(&a).unwrap();
            t.push(&b).unwrap();
            run(&mut t, &mut g)
        };
        let mut t = Transmitter::new(s);
        t.push(&a).unwrap();
        let mut first = vec![0.0; alone.len() / 2];
        assert_eq!(t.fill(&mut first), first.len());
        assert_eq!(t.sent(), 0);
        t.push(&b).unwrap();
        // the first is out some way before the second, which comes with the tail behind it
        let (mut n, mut at) = (first.len(), [0; 2]);
        loop {
            let mut x = [0.0];
            let sent = t.sent();
            if t.fill(&mut x) == 0 {
                break;
            }
            assert_eq!((x[0] * 32768.0) as i16, both[n]);
            n += 1;
            if t.sent() != sent {
                at[sent] = n;
            }
        }
        assert!(n == both.len() && at[0] > alone.len() / 2 && at[0] < alone.len() && at[1] > at[0] && at[1] <= n);
    }
}

#[test]
fn refuses() {
    for modem in Modem::ALL {
        let mut t = Transmitter::new(Settings::new(modem));
        assert!(t.push(&[]).is_err() && t.push(&[0; 14]).is_err() && t.push(&[0; ax25::MAX_FRAME + 1]).is_err());
        assert_eq!(t.fill(&mut [0.0; 100]), 0);
    }
    assert!(Transmitter::new(Settings::new(Modem::Mpsk400)).push(&[0; 503]).is_err());
}

/// Whatever the settings and frames, it comes to an end.
#[test]
fn fuzz() {
    let mut g = Gen::new(23);
    let levels = [f32::NAN, f32::INFINITY, -1e30, 0.0, 6000.0, 1e9, 700.5];
    for i in 0..68 {
        let mut s = case(&mut g, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 17][i % 17], i % 4).settings;
        s.hz = levels[i % 7];
        s.hi_tone_db = g.below(256) as u8;
        s.txdelay_ms = [0, 700, 9000][i % 3];
        let mut t = Transmitter::new(s);
        let n = 15 + g.below(300);
        t.push(&g.bytes(n)).unwrap();
        let out = run(&mut t, &mut g);
        assert!(t.sent() == 1 && out.len() > 256 && out.len().is_multiple_of(512));
    }
}
