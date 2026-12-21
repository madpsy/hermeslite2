//! The signal scan run on recorded spectra: files of dB frames (a header of u64 bin 0's middle Hz, u64 the end Hz, f64
//! the bin width, u32 bins, u32 frames; then each frame a u64 Unix ns time, its top bit a flag, and f32 dB per bin),
//! fed to the scanner as a view's transform would be. For each file, one JSON line: what the last report held.
//!
//! cargo run --release -p engine --example sigscan_replay -- FILE...

use engine::sigscan::{Kind, ScanSink, Scanner};
use std::sync::Arc;
use tokio::sync::Notify;

fn main() {
    for path in std::env::args().skip(1) {
        let b = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let u64_at = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let start = u64_at(0) as f64;
        let bin = f64::from_le_bytes(b[16..24].try_into().unwrap());
        let nb = u32_at(24) as usize;
        let nf = u32_at(28) as usize;
        // (the bins as a view's middle cells: n points, 2·⌊0.4 n⌋ of them read, the data in those from the first)
        let half = nb.div_ceil(2);
        let mut n = (half as f64 / 0.4).ceil() as usize;
        while (0.4 * n as f64).floor() as usize != half {
            n += 1;
        }
        let n = n + n % 2;
        let half = (0.4 * n as f64).floor() as usize;
        let first = n / 2 - half;
        let center = start + half as f64 * bin;
        let fs = n as f64 * bin;
        let mut sc = Scanner::new(1.0);
        let sink = ScanSink::new(Arc::new(Notify::new()));
        sc.add(sink.clone());
        let mut power = vec![0f32; n];
        let mut last_ns: Option<u64> = None;
        for k in 0..nf {
            let o = 32 + k * (8 + 4 * nb);
            let ns = u64_at(o) & !(1 << 63);
            let now = (ns / 1_000_000) as i64;
            let mut db: Vec<f32> =
                (0..nb).map(|i| f32::from_le_bytes(b[o + 8 + 4 * i..o + 12 + 4 * i].try_into().unwrap())).collect();
            for (i, &v) in db.iter().enumerate() {
                power[first + i] = 10f32.powf(v / 10.0);
            }
            // (cells past the data: the frame's median, as noise)
            db.sort_by(|a, c| a.total_cmp(c));
            let med = 10f32.powf(db[nb / 2] / 10.0);
            for p in &mut power[first + nb..first + 2 * half] {
                *p = med;
            }
            let hop = last_ns.map_or(0.1, |l| (ns.saturating_sub(l)) as f64 / 1e9).clamp(0.02, 1.0);
            last_ns = Some(ns);
            sc.view(0, center, fs, &power, (hop * fs).round() as usize, 1.0, false, now);
            sc.tick(now);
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
                    s.first_ms as f64 / 1000.0,
                    s.last_ms as f64 / 1000.0,
                    s.best_held_ms as f64 / 1000.0
                )
            })
            .collect();
        let name = std::path::Path::new(&path).file_name().unwrap().to_string_lossy();
        println!("{{\"file\":\"{name}\",\"signals\":[{}]}}", sigs.join(","));
    }
}
