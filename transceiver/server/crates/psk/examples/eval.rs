//! How well the receivers copy in noise: each mode's errors a character against the signal to noise (in 2.5 kHz), with
//! the theory for the bits alone beside it. `cargo run --release -p psk --example eval [chars]`.
//! With ORACLE set to another receiver's program (its arguments: rx, the mode, the frequency, 0; 8 kHz f32 samples in,
//! text out), it reads the same signals.

use psk::rx::{Event, Rx, RxSettings, Sense, Squelch};
use psk::{Mode, Settings, Tx};
use std::io::Write;
use std::process::{Command, Stdio};

struct Noise(u64);
impl Noise {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        (-2.0 * (1.0 - self.uniform()).ln()).sqrt() * (2.0 * std::f64::consts::PI * self.uniform()).cos()
    }
}

/// Characters wrong, missing or added.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let best = (diagonal + (x != y) as usize).min(row[j] + 1).min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = best;
        }
    }
    row[b.len()]
}

/// Two paths 1 ms apart, each fading by itself with a `spread` Hz wide Doppler: an HF path (moderate: 0.5 Hz).
fn faded(x: &mut [f32], rate: f64, spread: f64, g: &mut Noise) {
    let n = 4096;
    // (the audio's quadrature, by a windowed Hilbert transformer)
    let half = 128i32;
    let h: Vec<f64> = (-half..=half)
        .map(|k| {
            let w = 0.5 + 0.5 * (std::f64::consts::PI * k as f64 / (half + 1) as f64).cos();
            if k % 2 == 0 { 0.0 } else { 2.0 / (std::f64::consts::PI * k as f64) * w }
        })
        .collect();
    let tones: Vec<Vec<(f64, f64, f64)>> =
        (0..2).map(|_| (0..64).map(|_| (g.gauss() * spread / 2.0, g.gauss(), g.gauss())).collect()).collect();
    let gain = |path: usize, t: f64| {
        let (mut re, mut im) = (0.0, 0.0);
        for &(f, a, b) in &tones[path] {
            let (s, c) = (2.0 * std::f64::consts::PI * f * t).sin_cos();
            re += a * c - b * s;
            im += a * s + b * c;
        }
        (re / 16.0, im / 16.0)
    };
    let src = x.to_vec();
    let late = (rate / 1000.0) as usize;
    let at = |i: i64| if i >= 0 && (i as usize) < src.len() { src[i as usize] as f64 } else { 0.0 };
    let quad: Vec<f64> = (0..src.len() as i64)
        .map(|j| h.iter().enumerate().skip(1).step_by(2).map(|(k, w)| w * at(j - (k as i64 - half as i64))).sum())
        .collect();
    let mut gains = [(0.0, 0.0); 2];
    for (i, o) in x.iter_mut().enumerate() {
        if i % (n / 64) == 0 {
            gains = [gain(0, i as f64 / rate), gain(1, i as f64 / rate)];
        }
        let mut y = 0.0;
        for (p, &(re, im)) in gains.iter().enumerate() {
            if let Some(j) = i.checked_sub(p * late) {
                y += re * src[j] as f64 - im * quad[j];
            }
        }
        *o = y as f32;
    }
}

fn main() {
    let fade: f64 = std::env::var("FADE").ok().and_then(|f| f.parse().ok()).unwrap_or(0.0);
    let chars: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(2000);
    let oracle = std::env::var("ORACLE").ok();
    let line = "CQ CQ de M0ABC M0ABC, the name is Ann and the QTH is Leeds. Ur RST 599 599, 73 es gd dx k ";
    let text: String = line.chars().cycle().take(chars).collect();
    let want: Vec<char> = text.chars().collect();
    let runs: usize = std::env::var("RUNS").ok().and_then(|r| r.parse().ok()).unwrap_or(1);
    println!("mode     dB   ours %  other %  ber %  snr read");
    let only = std::env::var("MODE").ok();
    for mode in Mode::ALL.into_iter().filter(|m| only.as_deref().is_none_or(|o| o == m.id())) {
        let levels: Vec<i32> = match std::env::var("DB") {
            Ok(v) => v.split(',').filter_map(|d| d.parse().ok()).collect(),
            Err(_) => (-17..=-6).collect(),
        };
        for db in levels {
            let rate = if oracle.is_some() { 8_000 } else { 12_000 };
            let (mut ours, mut other, mut snr) = (0, 0, 0.0);
            for run in 0..runs {
                let mut tx = Tx::new(Settings { mode, reverse: false }, 1_000.0, rate);
                tx.push(&text);
                tx.end();
                let mut x = vec![0f32; rate as usize * chars];
                let n = tx.fill(&mut x);
                x.truncate(n);
                let mut g = Noise(0x9E37_79B9_7F4A_7C15 ^ ((run as u64 + 1) << 32) ^ (db + 100) as u64);
                if fade > 0.0 {
                    faded(&mut x, rate as f64, fade, &mut g);
                }
                let power = x.iter().map(|v| (v * v) as f64).sum::<f64>() / n as f64;
                let sigma = (power / 10f64.powf(db as f64 / 10.0) * rate as f64 / 2.0 / 2500.0).sqrt();
                x.extend(vec![0.0; rate as usize]);
                for v in &mut x {
                    *v = ((*v as f64 + sigma * g.gauss()) * 0.1) as f32;
                }
                let set = RxSettings { mode, hz: 1_002.0, sense: Sense::Auto, afc: true, squelch: Squelch::Normal };
                let mut rx = Rx::new(set, rate);
                let mut got = Vec::new();
                for (i, c) in x.chunks(960).enumerate() {
                    rx.process(c);
                    if i == n / 960 / 2 {
                        snr += rx.snr_db() / runs as f64;
                    }
                    got.extend(rx.take_events().into_iter().filter_map(|e| match e {
                        Event::Char(c, _) => Some(c),
                        _ => None,
                    }));
                }
                if std::env::var("SHOW").is_ok() {
                    println!("{}", got.iter().collect::<String>());
                }
                ours += distance(&want, &got);
                if let Some(o) = &oracle {
                    let mut p = Command::new(o)
                        .args(["rx", mode.id(), "1002", "0"])
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                        .expect("the other receiver");
                    let bytes: Vec<u8> = x.iter().flat_map(|v| v.to_le_bytes()).collect();
                    let mut stdin = p.stdin.take().unwrap();
                    let feed = std::thread::spawn(move || stdin.write_all(&bytes));
                    let o = p.wait_with_output().unwrap();
                    let _ = feed.join();
                    let got: Vec<char> = String::from_utf8_lossy(&o.stdout).chars().collect();
                    other += distance(&want, &got);
                }
            }
            // (differential BPSK in white noise: half of e to the minus Eb/N0)
            let bit = 10f64.powf(db as f64 / 10.0) * 2500.0 / mode.baud();
            let ber = if mode.qpsk() { f64::NAN } else { 50.0 * (-bit).exp() };
            let pc = |n: usize| 100.0 * n as f64 / (chars * runs) as f64;
            println!(
                "{:7} {db:3} {:8.2} {:8.2} {ber:6.2} {snr:6.1}",
                mode.id(),
                pc(ours),
                if oracle.is_some() { pc(other) } else { f64::NAN }
            );
        }
    }
}
