//! The signal scan's accuracy, measured: speech (16 kHz mono WAVs, from a directory) sent as single sideband at known
//! dials, through transmit filters of 100 to 300 Hz low cut and 2.4 to 3 kHz high, on either sideband, at known SNRs,
//! four stations to a window, in noise; and signals that aren't voice made by this project's own encoders (RADE V1 and
//! V2, FT8, RTTY) and by the scan's test generators (CW, carriers, FSK, OFDM). Each runs through the forward
//! transform into the scanner as the windows feed it, and is scored: stations found, how far the dial is off before
//! and after rounding, the sideband, how long until confirmed, and anything called voice that isn't.
//!
//! cargo run --release -p engine --example sigscan_eval -- DIR [scenarios per SNR]
//!
//! MISSES=1: each station missed and each false voice said; ONE=snr:k: only that scenario. BENCH=1: the scanner's own
//! time on a full-rate window (768 kHz, the forward transform's 30,720 points) instead.

use dsp::fastconv::Forward;
use engine::sigscan::synth::{self, Rng};
use engine::sigscan::{Report, ScanSink, Scanner};
use num_complex::Complex32;
use std::sync::Arc;
use tokio::sync::Notify;

const FS: f64 = 96_000.0;
const N: usize = 3840;
const L: usize = 1920;
const CENTER: f64 = 14_250_000.0;
const N0: f32 = 1e-9;
const SECS: f64 = 30.0;
const T0: i64 = 1_000_000;

fn wav16(path: &std::path::Path) -> Option<Vec<f32>> {
    let b = std::fs::read(path).ok()?;
    if b.len() < 44 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let mut i = 12;
    let (mut ch, mut bits, mut rate) = (1u16, 16u16, 0u32);
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let len = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &b[i + 8..(i + 8 + len).min(b.len())];
        if id == b"fmt " {
            ch = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            if bits != 16 || rate != 16_000 {
                eprintln!("{}: {} bits at {} Hz: 16-bit 16 kHz wanted", path.display(), bits, rate);
                return None;
            }
            return Some(
                body.chunks_exact(2 * ch as usize).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect(),
            );
        }
        i += 8 + len + (len & 1);
    }
    None
}

/// 16 kHz to 8 kHz: a sharp low-pass at 3.6 kHz by FFT, then every other sample.
fn to8k(x: &[f32]) -> Vec<f32> {
    let n = x.len() & !1;
    let mut s: Vec<Complex32> = x[..n].iter().map(|&v| Complex32::new(v, 0.0)).collect();
    let mut p = rustfft::FftPlanner::<f32>::new();
    p.plan_fft_forward(n).process(&mut s);
    for (k, v) in s.iter_mut().enumerate() {
        let f = if k <= n / 2 { k } else { n - k } as f64 * 16_000.0 / n as f64;
        if f > 3600.0 {
            *v = Complex32::new(0.0, 0.0);
        }
    }
    p.plan_fft_inverse(n).process(&mut s);
    s.iter().step_by(2).map(|v| v.re / n as f32).collect()
}

/// `len` samples of `v` from `start`, looping.
fn looped(v: &[f32], start: usize, len: usize) -> Vec<f32> {
    (0..len).map(|i| v[(start + i) % v.len()]).collect()
}

/// An analytic signal at `rate` (dividing `FS`) to `FS`, shifted by `hz`.
fn complex_up(x: &[Complex32], rate: f64, hz: f64) -> Vec<Complex32> {
    let up = (FS / rate).round() as usize;
    let l = x.len();
    let m = l * up;
    let mut p = rustfft::FftPlanner::<f32>::new();
    let mut a = x.to_vec();
    p.plan_fft_forward(l).process(&mut a);
    let mut s = vec![Complex32::new(0.0, 0.0); m];
    for k in 0..l {
        let kk = if k < l / 2 { k } else { m - (l - k) };
        s[kk] = a[k];
    }
    p.plan_fft_inverse(m).process(&mut s);
    synth::shift(&mut s, FS, hz, 1.0 / l as f32);
    s
}

fn scale_to(x: &mut [Complex32], snr_db: f32, bw: f64) {
    let p = synth::talking_power(x, FS);
    let g = (N0 * (bw / FS) as f32 * 10f32.powf(snr_db / 10.0) / p.max(1e-30)).sqrt();
    x.iter_mut().for_each(|v| *v *= g);
}

/// Run the I/Q through; every report kept with its time.
fn run(iq: &[Complex32]) -> Vec<Arc<Report>> {
    let mut sc = Scanner::new(1.0);
    let sink = ScanSink::new(Arc::new(Notify::new()));
    sc.add(sink.clone());
    let mut fwd = Forward::new(FS, N, L);
    let mut next = T0;
    let mut seen = 0;
    let mut out = Vec::new();
    for (k, c) in iq.chunks(L).enumerate() {
        let now = T0 + ((k * L) as f64 * 1000.0 / FS) as i64;
        fwd.push(c, |f| sc.forward(0, CENTER, f, 1.0, false, now));
        if now >= next {
            sc.tick(now);
            next += 100;
            let s = sink.seq.load(std::sync::atomic::Ordering::Acquire);
            if s != seen {
                seen = s;
                if let Some(r) = sink.report.lock().clone() {
                    out.push(r);
                }
            }
        }
    }
    out
}

struct Truth {
    dial: f64,
    usb: bool,
    what: String,
}

#[derive(Default)]
struct Score {
    stations: usize,
    found: usize,
    exact: usize,
    sideband: usize,
    errs: Vec<f64>,
    confirm_s: Vec<f64>,
    false_voice: usize,
}

fn score(reports: &[Arc<Report>], truth: &[Truth], s: &mut Score) {
    let Some(last) = reports.last() else {
        s.stations += truth.len();
        return;
    };
    let voice: Vec<_> = last.signals.iter().filter(|x| x.kind.is_voice()).collect();
    let mut used = vec![false; voice.len()];
    for t in truth {
        s.stations += 1;
        // (the nearest voice signal within 1.5 kHz of its dial on its side: a dial on the wrong edge is a miss)
        let best = voice
            .iter()
            .enumerate()
            .filter(|(i, v)| !used[*i] && (v.raw_hz - t.dial).abs() <= 1500.0)
            .min_by(|a, b| (a.1.raw_hz - t.dial).abs().total_cmp(&(b.1.raw_hz - t.dial).abs()));
        if best.is_none() && std::env::var_os("MISSES").is_some() {
            eprintln!("missed {:.0} {} {}", t.dial, if t.usb { "USB" } else { "LSB" }, t.what);
        }
        if let Some((i, v)) = best {
            used[i] = true;
            s.found += 1;
            s.errs.push(v.raw_hz - t.dial);
            s.exact += (v.hz == t.dial) as usize;
            s.sideband += (v.usb == t.usb) as usize;
            let id = v.id;
            if let Some(r) = reports.iter().find(|r| r.signals.iter().any(|x| x.id == id)) {
                s.confirm_s.push((r.now_ms - T0) as f64 / 1000.0);
            }
        }
    }
    s.false_voice += used.iter().filter(|u| !**u).count();
    if std::env::var_os("MISSES").is_some() {
        for (v, u) in voice.iter().zip(&used) {
            if !u {
                eprintln!(
                    "false {:.0} ({:.0}) {} snr {:.1} width {:.0}; truths {:?}",
                    v.hz,
                    v.raw_hz,
                    if v.usb { "USB" } else { "LSB" },
                    v.snr_db,
                    v.width_hz,
                    truth.iter().map(|t| (t.dial, t.usb, t.what.clone())).collect::<Vec<_>>()
                );
            }
        }
    }
}

/// DUMP=dir: each scenario written for another detector to read: `name.cf32` (complex float32 IQ, little-endian,
/// FS a second, centred on CENTER) and `name.json` (its truth).
fn dump(name: &str, iq: &[Complex32], truth: &[Truth], snr: f32) {
    let Some(dir) = std::env::var_os("DUMP") else { return };
    let dir = std::path::PathBuf::from(dir);
    let _ = std::fs::create_dir_all(&dir);
    let mut b = Vec::with_capacity(iq.len() * 8);
    for z in iq {
        b.extend_from_slice(&z.re.to_le_bytes());
        b.extend_from_slice(&z.im.to_le_bytes());
    }
    let _ = b;
    let t: Vec<String> = truth
        .iter()
        .map(|t| format!("{{\"dial_hz\":{},\"usb\":{},\"what\":\"{}\"}}", t.dial, t.usb, t.what.replace('"', "'")))
        .collect();
    let j = format!(
        "{{\"sample_rate\":{FS},\"center_hz\":{CENTER},\"format\":\"cf32le\",\"seconds\":{SECS},\"snr_db_talking_in_2700_hz\":{snr},\"stations\":[{}]}}\n",
        t.join(",")
    );
    std::fs::write(dir.join(format!("{name}.json")), j).unwrap();
    std::fs::write(dir.join(format!("{name}.bin")), spectra200(iq)).unwrap();
    std::fs::write(dir.join(format!("{name}.wav")), wav_f32(iq)).unwrap();
}

/// The IQ as a stereo float32 WAV (L = I, R = Q) at FS.
fn wav_f32(iq: &[Complex32]) -> Vec<u8> {
    let data = (iq.len() * 8) as u32;
    let mut w = Vec::with_capacity(data as usize + 44);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&3u16.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&(FS as u32).to_le_bytes());
    w.extend_from_slice(&(FS as u32 * 8).to_le_bytes());
    w.extend_from_slice(&8u16.to_le_bytes());
    w.extend_from_slice(&32u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for z in iq {
        w.extend_from_slice(&z.re.to_le_bytes());
        w.extend_from_slice(&z.im.to_le_bytes());
    }
    w
}

/// DUMP=dir: what this detector reported at the end (native 25 Hz cells), beside the scenario's files.
fn dump_result(name: &str, r: &[Arc<Report>]) {
    let Some(dir) = std::env::var_os("DUMP") else { return };
    let sigs: Vec<String> = r
        .last()
        .iter()
        .flat_map(|r| r.signals.iter())
        .map(|s| {
            format!(
                "{{\"kind\":\"{:?}\",\"hz\":{},\"raw_hz\":{:.0},\"sideband\":\"{}\",\"snr_db\":{:.1},\"width_hz\":{:.0}}}",
                s.kind,
                s.hz,
                s.raw_hz,
                if s.usb { "USB" } else { "LSB" },
                s.snr_db,
                s.width_hz
            )
        })
        .collect();
    std::fs::write(
        std::path::PathBuf::from(dir).join(format!("{name}.sigscan25.json")),
        format!("{{\"file\":\"{name}.bin\",\"signals\":[{}]}}\n", sigs.join(",")),
    )
    .unwrap();
}

/// The IQ as 200 Hz bins at 10 frames a second, dB, in the other detector's file format: a header (u64 bin 0's
/// middle Hz, u64 the end Hz, f64 bin width, u32 bins, u32 frames), then each frame (u64 Unix ns, f32 dB per bin).
/// Bins centred on whole 200 Hz steps from CENTER (so on whole kHz): the 25 Hz bins (Hann) summed, 9 of them, the
/// two ends at half weight; each frame the mean power of five 20 ms blocks.
fn spectra200(iq: &[Complex32]) -> Vec<u8> {
    let half = (0.4 * FS / 200.0) as i64;
    let nb = (2 * half + 1) as usize;
    let mut fwd = Forward::new(FS, N, L);
    let mut acc = vec![0f64; nb];
    let mut blocks = 0;
    let mut frames: Vec<Vec<f32>> = Vec::new();
    for c in iq.chunks(L) {
        fwd.push(c, |f| {
            let n = f.n as i64;
            let at = |j: i64| f.spectrum[j.rem_euclid(n) as usize];
            let p = |j: i64| {
                (at(j) * 0.5 - (at(j - 1) + at(j + 1)) * 0.25).norm_sqr() as f64 * 8.0 / (3.0 * (n * n) as f64)
            };
            for (b, a) in acc.iter_mut().enumerate() {
                let m = (b as i64 - half) * 8;
                let mut s = 0.5 * (p(m - 4) + p(m + 4));
                for j in m - 3..=m + 3 {
                    s += p(j);
                }
                *a += s;
            }
            blocks += 1;
            if blocks == 5 {
                frames.push(acc.iter().map(|&a| (10.0 * (a / 5.0).max(1e-30).log10()) as f32).collect());
                acc.iter_mut().for_each(|a| *a = 0.0);
                blocks = 0;
            }
        });
    }
    let start = CENTER as u64 - half as u64 * 200;
    let mut b = Vec::new();
    b.extend_from_slice(&start.to_le_bytes());
    b.extend_from_slice(&(start + nb as u64 * 200).to_le_bytes());
    b.extend_from_slice(&200f64.to_le_bytes());
    b.extend_from_slice(&(nb as u32).to_le_bytes());
    b.extend_from_slice(&(frames.len() as u32).to_le_bytes());
    let t0: u64 = 1_797_000_000_000_000_000;
    for (i, f) in frames.iter().enumerate() {
        b.extend_from_slice(&(t0 + i as u64 * 100_000_000).to_le_bytes());
        for v in f {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    b
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * p).round() as usize]
}

/// The scanner's own cost on one full-rate window (the forward transform runs whether or not it reads it).
fn bench() {
    let fs = 768_000.0;
    let (n, l) = (30_720, 15_360);
    let secs = 20.0;
    let total = (secs * fs) as usize;
    let mut iq = synth::noise(total, N0, 1);
    let audio = synth::speech(secs, 8000.0, false, 2);
    for (k, off) in [-200_000.0, -50_000.0, 10_000.0, 150_000.0].iter().enumerate() {
        let mut x = synth::ssb(&audio, 8000.0, fs, *off, k % 2 == 0, 200.0, 2800.0);
        x.truncate(total);
        x.iter_mut().for_each(|v| *v *= 1e-3);
        synth::add(&mut iq, &x);
    }
    let mut sc = Scanner::new(1.0);
    sc.add(ScanSink::new(Arc::new(Notify::new())));
    let mut fwd = Forward::new(fs, n, l);
    let mut spent = std::time::Duration::ZERO;
    let mut next = T0;
    for (k, c) in iq.chunks(l).enumerate() {
        let now = T0 + ((k * l) as f64 * 1000.0 / fs) as i64;
        let mut t = std::time::Duration::ZERO;
        fwd.push(c, |f| {
            let t0 = std::time::Instant::now();
            sc.forward(0, CENTER, f, 1.0, false, now);
            t += t0.elapsed();
        });
        if now >= next {
            let t0 = std::time::Instant::now();
            sc.tick(now);
            t += t0.elapsed();
            next += 100;
        }
        spent += t;
    }
    println!(
        "scanner on a 768 kHz window: {:.2} % of one core ({:.1} ms a second)",
        100.0 * spent.as_secs_f64() / secs,
        1000.0 * spent.as_secs_f64() / secs
    );
}

fn main() {
    if std::env::var_os("BENCH").is_some() {
        bench();
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    let dir = args.get(1).expect("a directory of 16 kHz WAVs");
    let per: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(8);
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    let speech16: Vec<Vec<f32>> = files.iter().filter_map(|p| wav16(p)).collect();
    assert!(!speech16.is_empty(), "no speech");
    let speech8: Vec<Vec<f32>> = speech16.iter().map(|s| to8k(s)).collect();
    eprintln!("{} speech files", speech8.len());
    let n = (SECS * FS) as usize;
    let lows = [100.0, 150.0, 200.0, 250.0, 300.0];
    let highs = [2400.0, 2700.0, 3000.0];
    let slots = [-36_000.0, -15_000.0, 6_000.0, 27_000.0];
    let mut rng = Rng::new(1);
    let mut all = Score::default();
    println!("SNR  found  dial |err| p50 p90 p99 (Hz)  exact  sideband  confirmed p50/p90 (s)  false");
    for snr in [3.0f32, 6.0, 10.0, 15.0, 20.0, 30.0] {
        let mut s = Score::default();
        for k in 0..per {
            let mut iq = synth::noise(n, N0, rng.u64());
            let mut truth = Vec::new();
            let mut errs_by_low = Vec::new();
            for &slot in &slots {
                // (dials on the kHz, the half kHz, or anywhere to 100 Hz, as operators set them)
                let base = CENTER + slot;
                let dial = match rng.u64() % 3 {
                    0 => (base / 1000.0).round() * 1000.0,
                    1 => (base / 1000.0).round() * 1000.0 + 500.0,
                    _ => (base / 1000.0).round() * 1000.0 + 100.0 * (1 + rng.u64() % 9) as f64,
                };
                // (as operators use them: the band's custom, USB on 20 m, four times in five)
                let usb = rng.u64() % 5 != 0;
                let low = lows[(rng.u64() % lows.len() as u64) as usize];
                let high = highs[(rng.u64() % highs.len() as u64) as usize];
                let sp = &speech8[(rng.u64() % speech8.len() as u64) as usize];
                let audio = looped(sp, (rng.u64() % sp.len() as u64) as usize, (SECS * 8000.0) as usize);
                let mut x = synth::ssb(&audio, 8000.0, FS, dial - CENTER, usb, low, high);
                x.truncate(n);
                scale_to(&mut x, snr, 2700.0);
                synth::add(&mut iq, &x);
                truth.push(Truth { dial, usb, what: format!("{low}-{high} Hz, ONE={snr}:{k}") });
                errs_by_low.push(low);
            }
            if let Ok(one) = std::env::var("ONE")
                && one != format!("{snr}:{k}")
            {
                continue;
            }
            dump(&format!("voice_snr{snr:02}_{k:02}"), &iq, &truth, snr as f32);
            let r = run(&iq);
            dump_result(&format!("voice_snr{snr:02}_{k:02}"), &r);
            score(&r, &truth, &mut s);
            if k == 0 && (snr == 10.0 || std::env::var_os("ONE").is_some()) {
                // (one window's detail)
                if let Some(l) = r.last() {
                    for t in &truth {
                        eprintln!("  truth {:.0} {}", t.dial, if t.usb { "USB" } else { "LSB" });
                    }
                    for x in &l.signals {
                        eprintln!(
                            "  found {:.0} ({:.0}) {:?} {} snr {:.1}",
                            x.hz,
                            x.raw_hz,
                            x.kind,
                            if x.usb { "USB" } else { "LSB" },
                            x.snr_db
                        );
                    }
                }
            }
        }
        let mut abs: Vec<f64> = s.errs.iter().map(|e| e.abs()).collect();
        let mut cs = s.confirm_s.clone();
        println!(
            "{:>3}  {:>4.0}%  {:>6.0} {:>4.0} {:>4.0}            {:>4.0}%  {:>6.0}%      {:>4.1} / {:>4.1}          {}",
            snr,
            100.0 * s.found as f64 / s.stations as f64,
            pct(&mut abs, 0.5),
            pct(&mut abs, 0.9),
            pct(&mut abs, 0.99),
            100.0 * s.exact as f64 / s.found.max(1) as f64,
            100.0 * s.sideband as f64 / s.found.max(1) as f64,
            pct(&mut cs, 0.5),
            pct(&mut cs, 0.9),
            s.false_voice
        );
        let mut e = s.errs.clone();
        println!(
            "     signed dial error p10/p50/p90: {:.0} / {:.0} / {:.0} Hz",
            pct(&mut e, 0.1),
            pct(&mut e, 0.5),
            pct(&mut e, 0.9)
        );
        all.false_voice += s.false_voice;
        all.errs.extend(s.errs);
    }

    if std::env::var_os("ONE").is_some() {
        return;
    }
    // Not voice: each alone in a window, strong, and anything called voice counted.
    println!("\nnot voice (strong, 16 s): signals called voice");
    let strong = 25.0;
    let mut cases: Vec<(&str, Vec<Complex32>)> = Vec::new();
    for v in [rade::Version::V1, rade::Version::V2] {
        let mut tx = rade::Tx::new(v).expect("RADE");
        let sp = &speech16[0];
        let pcm: Vec<i16> = looped(sp, 0, (SECS * 16_000.0) as usize).iter().map(|&x| (x * 20000.0) as i16).collect();
        let mut out = Vec::new();
        tx.push(&pcm, &mut out);
        tx.finish(&mut out);
        let c: Vec<Complex32> = out.iter().map(|&[i, q]| Complex32::new(i, q)).collect();
        let mut x = complex_up(&c, 8000.0, 7_000.0 - CENTER + CENTER);
        x.resize(n, Complex32::new(0.0, 0.0));
        scale_to(&mut x, strong, 1500.0);
        cases.push((if v == rade::Version::V1 { "RADE V1" } else { "RADE V2" }, x));
    }
    {
        let mut p = ft::Packer::new();
        let msgs = [
            "CQ G4ABC IO91",
            "EA7XYZ G4ABC -12",
            "G4ABC EA7XYZ R-08",
            "CQ DX K1ABC FN42",
            "K1ABC DL2XX JO62",
            "DL2XX K1ABC RR73",
            "CQ JA1ZZZ PM95",
            "VK2ABC JA1ZZZ -15",
        ];
        let mut audio = vec![0f32; (SECS * 12_000.0) as usize];
        for (i, m) in msgs.iter().enumerate() {
            let bits = p.pack(m).expect("pack").bits;
            let w = ft::Mode::Ft8.wave(&bits, 300.0 + 290.0 * i as f32, 12_000);
            for rep in 0..2 {
                let start = ((0.5 + 15.0 * rep as f64 - 3.0).max(0.0) * 12_000.0) as usize;
                for (j, &v) in w.iter().enumerate() {
                    if let Some(a) = audio.get_mut(start + j) {
                        *a += v;
                    }
                }
            }
        }
        let mut x = synth::ssb(&audio, 12_000.0, FS, 0.0, true, 100.0, 3000.0);
        x.truncate(n);
        scale_to(&mut x, strong, 2700.0);
        cases.push(("FT8 (eight)", x));
    }
    {
        let settings = rtty::Settings::default();
        let mut tx = rtty::Tx::new(settings, 2125.0, 8000);
        tx.push(&"CQ CQ CQ DE G4ABC G4ABC G4ABC PSE K ".repeat(20));
        let mut audio = vec![0f32; (SECS * 8000.0) as usize];
        tx.fill(&mut audio);
        let mut x = synth::ssb(&audio, 8000.0, FS, -2000.0, false, 100.0, 3000.0);
        x.truncate(n);
        scale_to(&mut x, strong, 500.0);
        cases.push(("RTTY", x));
    }
    for (name, mode) in [("SSTV Robot 36", "r36"), ("SSTV Scottie S1", "s1")] {
        // (a picture of noise: the tones swing across the whole range, line after line)
        let m = sstv::modes::MODES.iter().find(|m| m.id == mode).unwrap();
        let mut img = sstv::Image::new(m.width, m.height);
        let mut r = Rng::new(31);
        img.px.iter_mut().for_each(|p| *p = (r.u64() & 0xff) as u8);
        let opts = sstv::tx::TxOpts { fs: 8000.0, lead_ms: 0.0, tail_ms: 0.0, ..Default::default() };
        let mut audio = sstv::tx::encode(m, &img, &opts);
        audio.resize((SECS * 8000.0) as usize, 0.0);
        let mut x = synth::ssb(&audio, 8000.0, FS, 0.0, true, 100.0, 3000.0);
        x.truncate(n);
        scale_to(&mut x, strong, 2700.0);
        cases.push((name, x));
    }
    let p = N0 * (2700.0 / FS) as f32 * 10f32.powf(strong / 10.0);
    cases.push(("CW 25 wpm", synth::cw(n, FS, 3000.0, 25.0, p, 3)));
    cases.push(("carrier", synth::tone(n, FS, 1234.0, p)));
    cases.push(("4-FSK 100 Bd", synth::fsk(n, FS, 0.0, &[0.0, 600.0, 1200.0, 1800.0], 100.0, p, 4)));
    cases.push((
        "8-FSK 125 Bd",
        synth::fsk(n, FS, 0.0, &[0.0, 250.0, 500.0, 750.0, 1000.0, 1250.0, 1500.0, 1750.0], 125.0, p, 5),
    ));
    cases.push(("OFDM 30 x 50 Hz", synth::ofdm(n, FS, 0.0, 30, 50.0, 31.25, p, 6)));
    cases.push(("FT8 crowd (synthetic)", synth::ft8_crowd(n, FS, 0.0, 15, p / 6.0, 4.0, 7)));
    cases.push(("noise only", vec![Complex32::new(0.0, 0.0); n]));
    for (name, x) in cases {
        let mut iq = synth::noise(n, N0, 99);
        synth::add(&mut iq, &x);
        let file = format!("notvoice_{}", name.to_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
        dump(&file, &iq, &[], strong as f32);
        let r = run(&iq);
        dump_result(&file, &r);
        let v: Vec<String> = r
            .last()
            .map(|l| {
                l.signals.iter().filter(|s| s.kind.is_voice()).map(|s| format!("{:.0} {:?}", s.hz, s.kind)).collect()
            })
            .unwrap_or_default();
        let others: Vec<String> = r
            .last()
            .map(|l| {
                l.signals.iter().filter(|s| !s.kind.is_voice()).map(|s| format!("{:?} {:.0}", s.kind, s.hz)).collect()
            })
            .unwrap_or_default();
        println!(
            "  {name:<24} {}   (steady: {})",
            if v.is_empty() { "none".to_string() } else { v.join(", ") },
            others.join(", ")
        );
        all.false_voice += v.len();
    }
    let mut e = all.errs.clone();
    println!("\nall SNRs: signed dial error median {:.0} Hz; false voice {}", pct(&mut e, 0.5), all.false_voice);
}
