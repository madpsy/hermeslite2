//! The signal scan run on a recorded IQ WAV (stereo int16, L = I, R = Q), as a DDC's forward transform would feed
//! it; and clips of what it finds, demodulated, for listening.
//!
//! cargo run --release -p engine --example sigscan_iq -- scan FILE.wav CENTER_HZ
//!     one JSON line: what the last report held (each signal's first and last time heard, seconds into the file)
//! cargo run --release -p engine --example sigscan_iq -- clip FILE.wav CENTER_HZ DIAL_HZ USB|LSB|AM START_S SECONDS OUT.wav

use dsp::fastconv::Forward;
use engine::sigscan::{Kind, ScanSink, Scanner};
use num_complex::Complex32;
use std::f64::consts::PI;
use std::sync::Arc;
use tokio::sync::Notify;

/// The WAV's samples and rate.
fn read_iq(path: &str) -> (Vec<Complex32>, f64) {
    let b = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    assert_eq!(&b[0..4], b"RIFF");
    let mut o = 12;
    let mut rate = 0u32;
    let mut chans = 0u16;
    while o + 8 <= b.len() {
        let id = &b[o..o + 4];
        let len = u32::from_le_bytes(b[o + 4..o + 8].try_into().unwrap()) as usize;
        if id == b"fmt " {
            chans = u16::from_le_bytes(b[o + 10..o + 12].try_into().unwrap());
            rate = u32::from_le_bytes(b[o + 12..o + 16].try_into().unwrap());
            assert_eq!(u16::from_le_bytes(b[o + 22..o + 24].try_into().unwrap()), 16, "16-bit samples");
        } else if id == b"data" {
            assert_eq!(chans, 2, "stereo: I and Q");
            let d = &b[o + 8..(o + 8 + len).min(b.len())];
            let s = |i: usize| i16::from_le_bytes([d[i], d[i + 1]]) as f32 / 32768.0;
            return ((0..d.len() / 4).map(|k| Complex32::new(s(4 * k), s(4 * k + 2))).collect(), rate as f64);
        }
        o += 8 + len + (len & 1);
    }
    panic!("{path}: no data");
}

fn scan(path: &str, center: f64) {
    let (iq, fs) = read_iq(path);
    let n = (fs / 25.0).round() as usize;
    let l = n / 2;
    let mut sc = Scanner::new(1.0);
    let sink = ScanSink::new(Arc::new(Notify::new()));
    sc.add(sink.clone());
    let mut fwd = Forward::new(fs, n, l);
    let t0: i64 = 1_000_000;
    let mut next = t0;
    for (k, c) in iq.chunks(l).enumerate() {
        let now = t0 + ((k * l) as f64 * 1000.0 / fs) as i64;
        fwd.push(c, |f| sc.forward(0, center, f, 1.0, false, now));
        if now >= next {
            sc.tick(now);
            next += 100;
            // TIMELINE=1: each second, the voice a page would show (confirmed, 6 dB, heard within 180 s), as
            // t id:dial/SNR
            if std::env::var("TIMELINE").is_ok() && (now - t0) % 1000 < 100 {
                if let Some(r) = sink.report.lock().as_ref() {
                    let v: Vec<String> = r
                        .signals
                        .iter()
                        .filter(|s| s.kind.is_voice() && s.snr_db >= 6.0 && now - s.last_ms <= 180_000)
                        .map(|s| format!("{}:{:.1}/{:.0}", s.id, s.hz / 1e3, s.snr_db))
                        .collect();
                    eprintln!("{:>4} {}", (now - t0) / 1000, v.join(" "));
                }
            }
        }
    }
    let r = sink.report.lock().clone();
    let sigs: Vec<String> = r
        .iter()
        .flat_map(|r| r.signals.iter())
        .map(|s| {
            format!(
                "{{\"kind\":\"{}\",\"hz\":{},\"raw_hz\":{:.0},\"sideband\":\"{}\",\"snr_db\":{:.1},\"width_hz\":{:.0},\"first_s\":{:.1},\"last_s\":{:.1},\"best_held_s\":{:.1}}}",
                match s.kind {
                    Kind::Voice => "voice",
                    Kind::Am => "am",
                    Kind::Carrier => "carrier",
                    Kind::Wideband => "wideband",
                    Kind::Steady => "steady",
                },
                s.hz,
                s.raw_hz,
                if s.kind == Kind::Voice { if s.usb { "USB" } else { "LSB" } } else { "" },
                s.snr_db,
                s.width_hz,
                (s.first_ms - t0) as f64 / 1000.0,
                (s.last_ms - t0) as f64 / 1000.0,
                s.best_held_ms as f64 / 1000.0
            )
        })
        .collect();
    let name = std::path::Path::new(path).file_name().unwrap().to_string_lossy();
    println!("{{\"file\":\"{name}\",\"signals\":[{}]}}", sigs.join(","));
}

/// A windowed-sinc low-pass (Blackman), `cut` Hz at `fs`.
fn lowpass(taps: usize, cut: f64, fs: f64) -> Vec<f32> {
    let m = (taps - 1) as f64;
    (0..taps)
        .map(|i| {
            let x = i as f64 - m / 2.0;
            let s = if x == 0.0 { 2.0 * cut / fs } else { (2.0 * PI * cut / fs * x).sin() / (PI * x) };
            let w = 0.42 - 0.5 * (2.0 * PI * i as f64 / m).cos() + 0.08 * (4.0 * PI * i as f64 / m).cos();
            (s * w) as f32
        })
        .collect()
}

/// The clip demodulated: single sideband by the Weaver method (the passband's middle to zero, a low-pass either
/// side, back up), AM by its envelope; 12 kS/s, normalised.
fn clip(path: &str, center: f64, dial: f64, mode: &str, start: f64, secs: f64, out: &str) {
    let (iq, fs) = read_iq(path);
    let a = ((start * fs) as usize).min(iq.len());
    let b = (((start + secs) * fs) as usize).min(iq.len());
    let x = &iq[a..b];
    let dec = (fs / 12_000.0).round() as usize;
    let ofs = fs / dec as f64;
    let (mid, half) = match mode {
        "USB" => (1500.0, 1450.0),
        "LSB" => (-1500.0, 1450.0),
        _ => (0.0, 4500.0),
    };
    let h = lowpass(511, half, fs);
    let shift = dial - center + mid;
    let mixed: Vec<Complex32> = x
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let ph = -2.0 * PI * shift * (a + i) as f64 / fs;
            v * Complex32::new(ph.cos() as f32, ph.sin() as f32)
        })
        .collect();
    let mut audio = Vec::new();
    let mut i = h.len();
    while i < mixed.len() {
        let mut z = Complex32::new(0.0, 0.0);
        for (k, &c) in h.iter().enumerate() {
            z += mixed[i - k] * c;
        }
        let t = (a + i) as f64 / fs;
        let v = if mode == "AM" {
            z.norm()
        } else {
            let ph = 2.0 * PI * mid * t;
            (z * Complex32::new(ph.cos() as f32, ph.sin() as f32)).re
        };
        audio.push(v);
        i += dec;
    }
    if mode == "AM" {
        let m = audio.iter().sum::<f32>() / audio.len().max(1) as f32;
        audio.iter_mut().for_each(|v| *v -= m);
    }
    let mut s: Vec<f32> = audio.iter().map(|v| v.abs()).collect();
    s.sort_by(|p, q| p.total_cmp(q));
    let peak = s.get(s.len() * 999 / 1000).copied().unwrap_or(1.0).max(1e-12);
    let pcm: Vec<i16> = audio.iter().map(|v| (v / peak * 0.5 * 32767.0).clamp(-32767.0, 32767.0) as i16).collect();
    let mut w = Vec::new();
    let data = pcm.len() as u32 * 2;
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&(ofs as u32).to_le_bytes());
    w.extend_from_slice(&(ofs as u32 * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for p in pcm {
        w.extend_from_slice(&p.to_le_bytes());
    }
    std::fs::write(out, w).unwrap();
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = |i: usize| a[i].parse::<f64>().unwrap_or_else(|_| panic!("argument {i}: a number"));
    match a.get(1).map(String::as_str) {
        Some("scan") => scan(&a[2], f(3)),
        Some("clip") => clip(&a[2], f(3), f(4), &a[5], f(6), f(7), &a[8]),
        _ => eprintln!("scan FILE.wav CENTER_HZ | clip FILE.wav CENTER_HZ DIAL_HZ USB|LSB|AM START_S SECONDS OUT.wav"),
    }
}
