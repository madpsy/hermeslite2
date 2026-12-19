//! Our transmitter's overs, made at 48 kHz as they go on the air, brought down to 12 kHz under a noise floor and
//! decoded by the page's own JTTY receiver (web/public/jtty/jtty.wasm, WSJT-X's decoder; fetched by
//! web/scripts/fetch-ft.mjs) under node: what it reads must be what we sent. Skipped, saying so, without node or the
//! decoder.

use jtty::Profile;
use jtty::tx::Tx;
use std::path::PathBuf;
use std::process::Command;

const RATE: u32 = 48_000;

fn decoder() -> Option<PathBuf> {
    let mjs = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../web/public/jtty/jtty.mjs");
    let node = Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success());
    if !node || !mjs.exists() {
        eprintln!("skipped: needs node and {} (npm run fetch-ft in web/)", mjs.display());
        return None;
    }
    Some(mjs.canonicalize().unwrap())
}

/// 48 kHz to 12 kHz: a windowed-sinc low-pass (5 kHz) and every fourth sample.
fn to_12k(x: &[f32]) -> Vec<f32> {
    const TAPS: usize = 191;
    let fc = 5000.0 / RATE as f64;
    let h: Vec<f64> = (0..TAPS)
        .map(|i| {
            let m = i as f64 - (TAPS - 1) as f64 / 2.0;
            let sinc = if m == 0.0 {
                2.0 * fc
            } else {
                (2.0 * std::f64::consts::PI * fc * m).sin() / (std::f64::consts::PI * m)
            };
            let w = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (TAPS - 1) as f64).cos()
                + 0.08 * (4.0 * std::f64::consts::PI * i as f64 / (TAPS - 1) as f64).cos();
            sinc * w
        })
        .collect();
    (0..x.len() / 4)
        .map(|k| {
            let c = 4 * k;
            let mut s = 0.0;
            for (j, hj) in h.iter().enumerate() {
                let i = c as isize + j as isize - (TAPS / 2) as isize;
                if i >= 0 && (i as usize) < x.len() {
                    s += hj * x[i as usize] as f64;
                }
            }
            s as f32
        })
        .collect()
}

/// Gaussian noise (a fixed seed), `snr_db` in 2500 Hz against a signal of amplitude `a` (power a²/2).
fn add_noise(x: &mut [f32], a: f32, snr_db: f64, seed: u64) {
    let mut s = seed;
    let mut uniform = || {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((s >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let signal = (a as f64).powi(2) / 2.0;
    // noise power in 2500 Hz of a 12 kHz white noise of variance v: v·2500/6000
    let v = signal / 10f64.powf(snr_db / 10.0) * 6000.0 / 2500.0;
    for y in x.iter_mut() {
        let g = (-2.0 * uniform().ln()).sqrt() * (2.0 * std::f64::consts::PI * uniform()).cos();
        *y += (g * v.sqrt()) as f32;
    }
}

/// An over: `requests` pushed as live typing does (back to back), ended, pulled as the transmitter pulls; a second of
/// silence either side; at 12 kHz with noise at `snr_db`.
fn over(requests: &[(&str, bool)], f0: f32, profile: Profile, snr_db: f64) -> Vec<f32> {
    let mut tx = Tx::new(f0, RATE, profile);
    for (t, f) in requests {
        tx.push(t, *f).unwrap();
    }
    tx.end();
    let mut x = vec![0f32; RATE as usize];
    loop {
        let mut b = vec![0f32; 4800];
        let n = tx.fill(&mut b);
        x.extend_from_slice(&b[..n]);
        if n < b.len() {
            break;
        }
    }
    x.extend(std::iter::repeat_n(0.0, RATE as usize));
    let a = 0.3;
    let mut y: Vec<f32> = to_12k(&x).into_iter().map(|v| v * a).collect();
    add_noise(&mut y, a, snr_db, 20261218 + f0 as u64);
    y
}

#[derive(Debug)]
struct Heard {
    freq: f64,
    state: String,
    text: String,
}

fn decode(mjs: &PathBuf, x: &[f32], f0: f32) -> Vec<Heard> {
    let dir = std::env::temp_dir().join(format!("jtty-loopback-{}-{f0}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("x.f32");
    std::fs::write(&file, x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/decode.mjs");
    let out = Command::new("node").arg(script).arg(mjs).arg(&file).arg(f0.to_string()).arg("20").output().unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| {
            let field = |k: &str| {
                let at = l.find(&format!("\"{k}\":")).unwrap() + k.len() + 3;
                l[at..].to_string()
            };
            let text = field("text");
            let state = field("state");
            Heard {
                freq: field("freq").split(',').next().unwrap().parse().unwrap(),
                state: state[1..state[1..].find('"').unwrap() + 1].to_string(),
                text: serde_like_unquote(&text),
            }
        })
        .collect()
}

/// The JSON string at the start of `s` (the decoder's text is the alphabet's characters: only \" and \\ escaped).
fn serde_like_unquote(s: &str) -> String {
    let mut out = String::new();
    let mut it = s[1..].chars();
    while let Some(c) = it.next() {
        match c {
            '"' => break,
            '\\' => out.push(it.next().unwrap()),
            c => out.push(c),
        }
    }
    out
}

#[test]
fn the_decoder_reads_what_we_send() {
    let Some(mjs) = decoder() else { return };
    let long = "THE QUICK BROWN FOXES JUMPS OVER THE LAZY DOGGY WHILE ABCDE FGHIJ KLMNO PQRST UVWXY ZABCD EFGHI JKLMN OPQRS TUVWX YZABC DEFGH";
    // (requests, Tx frequency, profile, SNR in 2500 Hz, the messages heard)
    type Case<'a> = (&'a [(&'a str, bool)], f32, Profile, f64, &'a [&'a str]);
    let cases: [Case; 9] = [
        // one request, its line longer than the 80 columns a receiver keeps of a message: two messages, all of it there
        (&[(long, true)], 1500.0, Profile::Unknown, 0.0, &[&long[..77], &long[78..]]),
        (&[("CQ K1ABC CQ", true)], 1500.0, Profile::Unknown, 0.0, &["CQ K1ABC CQ"]),
        (&[("M9PSY 599 005 TU", true)], 1234.0, Profile::Unknown, -5.0, &["M9PSY 599 005 TU"]),
        // live typing: words committed as they're typed, one message until the last carries its end
        (
            &[("HELLO ", false), ("WORLD ", false), ("THIS IS JTTY", true)],
            1800.0,
            Profile::Unknown,
            -5.0,
            &["HELLO WORLD THIS IS JTTY"],
        ),
        (
            &[("HI ", false), ("THERE ", false), ("ABCD ", false), ("FGHIJ ", false), ("KLMNO", true)],
            1600.0,
            Profile::Unknown,
            -3.0,
            &["HI THERE ABCD FGHIJ KLMNO"],
        ),
        // a word flushed half typed (a pause), the rest after it; then a slice starting with its space
        (
            &[("WORL", false), ("D", false), (" HELLO", false), (" AGAIN", true)],
            1700.0,
            Profile::Unknown,
            -3.0,
            &["WORLD HELLO AGAIN"],
        ),
        // the filler between slices, collapsed by the receiver's display as WSJT-X's is
        (
            &[("QRZ ", false), ("<<<<<", false), ("DE M9PSY", true)],
            1400.0,
            Profile::Unknown,
            -3.0,
            &["QRZ <<<<<DE M9PSY"],
        ),
        // two lines: two messages
        (&[("CQ CQ DE M9PSY\nPSE K", true)], 900.0, Profile::Unknown, 0.0, &["CQ CQ DE M9PSY", "PSE K"]),
        (&[("K1ABC 599 MA", true)], 2400.0, Profile::RttyRoundup, -8.0, &["K1ABC 599 MA"]),
    ];
    for (requests, f0, profile, snr, want) in cases {
        let heard = decode(&mjs, &over(requests, f0, profile, snr), f0);
        let complete: Vec<&Heard> = heard.iter().filter(|h| h.state == "complete").collect();
        // (as WSJT-X shows them: blanks collapsed, a frame's padding with them)
        let texts: Vec<String> =
            complete.iter().map(|h| h.text.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
        assert_eq!(texts, want, "{requests:?}: heard {heard:?}");
        for h in complete {
            assert!((h.freq - f0 as f64).abs() < 3.0, "{requests:?} at {} Hz, sent at {f0}", h.freq);
        }
    }
}
