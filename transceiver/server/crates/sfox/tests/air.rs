//! SuperFox signals made here and read through the whole decoder: WSJT-X's own frames, noise, fading, other stations.

use std::f32::consts::TAU;

use sfox::abi;
use sfox::code;
use sfox::rx::{PERIOD, RATE, Rx};

/// Numbers that look random, the same each time.
struct Rand(u64);

impl Rand {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (((z ^ (z >> 31)) >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    }
    fn normal(&mut self) -> f32 {
        (-2.0 * self.next().ln()).sqrt() * (TAU * self.next()).cos()
    }
}

struct Golden {
    name: String,
    tones: Vec<u32>,
    /// The Fox and its signature, then the messages.
    fox: (String, u32),
    lines: Vec<String>,
}

fn golden() -> Vec<Golden> {
    let mut out: Vec<Golden> = Vec::new();
    for l in include_str!("golden.txt").lines().filter(|l| !l.starts_with('#')) {
        if let Some(name) = l.strip_prefix("> ") {
            out.push(Golden { name: name.into(), tones: vec![], fox: Default::default(), lines: vec![] });
            continue;
        }
        let g = out.last_mut().unwrap();
        if g.tones.is_empty() {
            g.tones = l.split(' ').map(|t| t.parse().unwrap()).collect();
        } else if let Some(v) = l.strip_prefix("$VERIFY$ ") {
            let (fox, n) = v.split_once(' ').unwrap();
            g.fox = (fox.into(), n.parse().unwrap());
        } else {
            g.lines.push(l.into());
        }
    }
    out
}

fn named(name: &str) -> Golden {
    golden().into_iter().find(|g| g.name == name).unwrap()
}

/// Tones one after another, each `sps` samples, `step` Hz apart from `hz`, from `start` s: added to `x` at amplitude `a`.
fn send(x: &mut [f32], tones: &[u32], sps: usize, step: f32, hz: f32, start: f32, a: f32) {
    let mut phase = 0.0f64;
    let from = (start * RATE as f32) as i64;
    for i in 0..tones.len() * sps {
        phase += (hz + step * tones[i / sps] as f32) as f64 / RATE as f64;
        if let Some(v) = usize::try_from(from + i as i64).ok().and_then(|n| x.get_mut(n)) {
            *v += a * (TAU * phase.fract() as f32).sin();
        }
    }
}

/// The amplitude `db` over noise of 1 rms, in 2500 Hz.
fn at(db: f32) -> f32 {
    (2.0 * 2500.0 / 6000.0 * 10f32.powf(db / 10.0)).sqrt()
}

fn noise(r: &mut Rand) -> Vec<f32> {
    (0..PERIOD).map(|_| r.normal()).collect()
}

/// The Fox as WSJT-X sends it: its first symbol 0.585 s in.
fn fox(x: &mut [f32], tones: &[u32], hz: f32, dt: f32, db: f32) {
    send(x, tones, 1024, 11.71875, 750.0 + hz, 0.585 + dt, at(db));
}

fn heard(rx: &mut Rx, x: &[f32]) -> Option<Vec<String>> {
    rx.decode(x, 50.0).map(|d| d.frame.messages.into_iter().map(|m| m.1).collect())
}

#[test]
fn every_kind_of_frame_reads_as_wsjtx_reads_it() {
    let mut r = Rand(1);
    let all = golden();
    assert_eq!(all.len(), 27);
    for g in all {
        assert_eq!(g.tones.len(), 151, "{}", g.name);
        let mut x = noise(&mut r);
        fox(&mut x, &g.tones, 0.0, 0.0, -10.0);
        let d = Rx::new().decode(&x, 50.0).unwrap_or_else(|| panic!("{}: nothing", g.name));
        let lines: Vec<&String> = d.frame.messages.iter().map(|m| &m.1).collect();
        assert_eq!(lines, g.lines.iter().collect::<Vec<_>>(), "{}", g.name);
        assert_eq!((d.frame.fox, d.frame.signature), g.fox, "{}", g.name);
        assert!(
            (d.snr + 10.0).abs() < 1.0 && d.hz > 749.0 && d.hz < 751.0 && (d.dt - 0.085).abs() < 0.01,
            "{}",
            g.name
        );
    }
}

#[test]
fn our_encoder_gives_the_tones_wsjtx_sent() {
    for g in golden() {
        // (the sync tones are the zeros; the rest are the code's symbols from the second, each one tone up)
        let y: Vec<u8> = g.tones.iter().filter(|&&t| t > 0).map(|&t| t as u8 - 1).collect();
        assert_eq!(y.len(), 127, "{}", g.name);
        let mut p = vec![[1e-6f32; 128]; 128];
        for (i, &v) in y.iter().enumerate() {
            p[i + 1][v as usize] = 1.0;
        }
        assert_eq!(code::encode(&code::decode(&p, 1)[0].info)[1..], y[..], "{}", g.name);
    }
}

/// Symbol by symbol, before the code corrects anything: a wrong place in the sync array or a slip in time would only cost
/// sensitivity, and not be seen by what's decoded.
#[test]
fn every_symbol_of_a_strong_one_is_right_uncorrected() {
    let g = named("nine, a report to me");
    let mut x = noise(&mut Rand(8));
    fox(&mut x, &g.tones, 7.0, 0.2, 5.0);
    let place = sfox::rx::places(&x, 50.0, 3)[0];
    assert!((place.hz - 757.0).abs() < 0.5 && (place.start - 0.785).abs() < 0.003, "{place:?}");
    let t = Rx::new().tones(&x, place.hz, place.start);
    let sent = g.tones.iter().filter(|&&t| t > 0).map(|&t| t as usize - 1);
    let loudest = t.x[1..].iter().map(|r| (0..128).max_by(|&a, &b| r[a].total_cmp(&r[b])).unwrap());
    assert!(sent.eq(loudest));
}

#[test]
fn weak_ones_off_frequency_and_early_or_late() {
    let g = named("nine, a report to me");
    let mut r = Rand(2);
    let mut rx = Rx::new();
    let mut read = 0;
    for i in 0..24 {
        let (hz, dt) = ([-45.0, 0.0, 45.0][i % 3] + r.next(), [-1.2, 0.0, 0.7, 1.2][i / 3 % 4]);
        let mut x = noise(&mut r);
        fox(&mut x, &g.tones, hz, dt, -15.5);
        if let Some(l) = heard(&mut rx, &x) {
            assert_eq!(l, g.lines);
            read += 1;
        }
    }
    // (WSJT-X reads 200 of 200 there)
    assert!(read >= 22, "{read} of 24");
    // past where it's looked for
    let mut x = noise(&mut r);
    fox(&mut x, &g.tones, 80.0, 0.0, 0.0);
    assert_eq!(heard(&mut rx, &x), None);
}

#[test]
fn noise_alone_and_other_stations_alone_say_nothing() {
    let mut r = Rand(3);
    let mut rx = Rx::new();
    for i in 0..15 {
        let mut x = noise(&mut r);
        for _ in 0..i % 3 * 5 {
            ft8(&mut x, &mut r, 0.0);
        }
        assert_eq!(heard(&mut rx, &x), None);
    }
}

/// Somebody's FT8: its sync arrays, and any tones between.
fn ft8(x: &mut [f32], r: &mut Rand, db: f32) {
    let sync = [3, 1, 4, 0, 6, 5, 2];
    let tones: Vec<u32> = (0..79).map(|s| if s % 36 < 7 { sync[s % 36] } else { (r.next() * 8.0) as u32 }).collect();
    let (hz, start) = (400.0 + 2000.0 * r.next(), 0.5 + 0.6 * r.next());
    send(x, &tones, 1920, 6.25, hz, start, at(db));
}

#[test]
fn under_ft8_stations_a_carrier_and_static() {
    let g = named("two, my RR73");
    let mut r = Rand(4);
    let mut rx = Rx::new();
    for i in 0..6 {
        let mut x = noise(&mut r);
        fox(&mut x, &g.tones, 0.0, 0.1, -13.0);
        match i % 3 {
            0 => (0..5).for_each(|_| ft8(&mut x, &mut r, 0.0)),
            1 => send(&mut x, &[0], PERIOD, 0.0, 900.0 + 1000.0 * r.next(), 0.0, at(15.0)),
            _ => {
                for _ in 0..5 {
                    let from = (r.next() * 170_000.0) as usize;
                    x[from..from + 2400].iter_mut().for_each(|v| *v += 5.0 * r.normal());
                }
            }
        }
        assert_eq!(heard(&mut rx, &x), Some(g.lines.clone()), "case {i}");
    }
}

/// Over the pole: many paths, each moving at its own speed, so each tone is spread over its neighbours and comes and goes
/// from symbol to symbol. Strong, but no symbol sure (WSJT-X reads 80 of 80 of such).
#[test]
fn strong_but_spread_by_the_ionosphere() {
    let g = named("nine, a report to me");
    let mut r = Rand(9);
    let mut rx = Rx::new();
    let mut read = 0;
    for _ in 0..16 {
        let mut x = noise(&mut r);
        for _ in 0..24 {
            let (hz, late) = (750.0 + 5.0 * r.normal(), 0.585 + 0.003 * r.next());
            send(&mut x, &g.tones, 1024, 11.71875, hz, late, at(-5.0) / 24f32.sqrt());
        }
        if let Some(l) = heard(&mut rx, &x) {
            assert_eq!(l, g.lines);
            read += 1;
        }
    }
    assert!(read >= 15, "{read} of 16");
}

#[test]
fn a_compound_fox_is_named_once_its_cq_is_heard_or_its_call_known() {
    let (cq, works) = (named("a compound Fox calls CQ"), named("a compound Fox works three"));
    let say = |rx: &mut Rx, g: &Golden| {
        let mut x = noise(&mut Rand(5));
        fox(&mut x, &g.tones, 0.0, 0.0, -5.0);
        heard(rx, &x).unwrap()
    };
    let known: Vec<String> = works.lines.iter().map(|l| l.replace("<...>", "<PJ4/K1ABC>")).collect();
    let mut rx = Rx::new();
    assert_eq!(say(&mut rx, &works), works.lines);
    say(&mut rx, &cq);
    assert_eq!(say(&mut rx, &works), known);
    let mut rx = Rx::new();
    rx.learn("PJ4/K1ABC");
    assert_eq!(say(&mut rx, &works), known);
}

#[test]
fn audio_cut_short_silent_clipped_or_nonsense() {
    let g = named("cq");
    let mut rx = Rx::new();
    for x in
        [vec![], vec![0.0; 5], vec![0.0; PERIOD], vec![1.0; PERIOD], vec![f32::NAN; PERIOD], vec![f32::MAX; PERIOD]]
    {
        assert_eq!(heard(&mut rx, &x), None);
    }
    let mut x = noise(&mut Rand(6));
    fox(&mut x, &g.tones, 0.0, 0.0, 0.0);
    // one bad sample, all of it far too loud, and its last 2 seconds missing
    let mut bad = x.clone();
    bad[50_000] = f32::NAN;
    heard(&mut rx, &bad);
    let loud: Vec<f32> = x.iter().map(|v| (v * 1e4).clamp(-1.0, 1.0)).collect();
    assert_eq!(heard(&mut rx, &loud), Some(g.lines.clone()));
    assert_eq!(heard(&mut rx, &x[..PERIOD - 3 * RATE]), Some(g.lines));
}

#[test]
fn the_browsers_way_in() {
    let g = named("signed");
    let mut x = noise(&mut Rand(7));
    fox(&mut x, &g.tones, 10.0, 0.0, 0.0);
    unsafe {
        let h = abi::sfox_new();
        std::slice::from_raw_parts_mut(abi::sfox_call(h, 9), 9).copy_from_slice(b"PJ4/K1ABC");
        abi::sfox_learn(h);
        std::slice::from_raw_parts_mut(abi::sfox_input(h, 100), 100).fill(0.0);
        assert_eq!(abi::sfox_decode(h, 50.0), 0);
        std::slice::from_raw_parts_mut(abi::sfox_input(h, x.len()), x.len()).copy_from_slice(&x);
        assert_eq!(abi::sfox_decode(h, 50.0), 1);
        let n = std::slice::from_raw_parts(abi::sfox_numbers(h), 5);
        let text = std::str::from_utf8(std::slice::from_raw_parts(abi::sfox_text(h), n[4] as usize)).unwrap();
        assert_eq!(text, "KH7Z\nH\tW9XYZ KH7Z RR73\nH\tG4ABC KH7Z -18");
        assert_eq!((n[3], n[1].round()), (123_456.0, 760.0));
        abi::sfox_free(h);
        abi::sfox_free(std::ptr::null_mut());
    }
}
