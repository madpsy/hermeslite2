//! Waveforms against WSJT-X's (gen_ft8wave, gen_ft4wave, from the C++ translation of 567ad29ce): sampled values
//! of a few messages at 12 and 48 kHz (tests/data/waves.txt), and, set FT_WAVE_DIR to a directory of the
//! reference's whole files (msgs.txt and wave_<n>_ft8.f32, _ft4.f32, _ft8_48k.f32, _ft4_48k.f32), every sample.
//! Then checks that need no reference: 48 kHz follows 12 kHz's phase, the envelope is flat but for the ramps, and
//! each tone is at its frequency.

use ft::{FT4_TONE_SPACING, FT8_TONE_SPACING, Mode, Packer, ft4_tones, ft4_wave, ft8_tones, ft8_wave};

/// Agreement with the reference: its maths is glibc's single precision, ours rounds double precision.
const TOL: f32 = 1e-4;

fn wave(mode: Mode, msg: &str, rate: u32) -> Vec<f32> {
    let p = Packer::new().pack_for(mode, msg).unwrap();
    match mode {
        Mode::Ft8 => ft8_wave(&ft8_tones(&p.bits), 1500.0, rate),
        Mode::Ft4 => ft4_wave(&ft4_tones(&p.bits), 1500.0, rate),
    }
}

#[test]
fn sampled_reference() {
    let mut n = 0;
    for line in include_str!("data/waves.txt").lines() {
        let f: Vec<&str> = line.split('|').collect();
        let mode = if f[0] == "ft8" { Mode::Ft8 } else { Mode::Ft4 };
        let rate: u32 = f[1].parse().unwrap();
        let w = wave(mode, f[2], rate);
        assert_eq!(w.len(), f[3].parse::<usize>().unwrap(), "{line:.60}");
        for iv in f[4].split(' ') {
            let (i, v) = iv.split_once(':').unwrap();
            let (i, v): (usize, f32) = (i.parse().unwrap(), v.parse().unwrap());
            assert!(
                (w[i] - v).abs() < TOL,
                "{} {} {:?} [{i}]: {} (reference {v})",
                f[0],
                rate,
                f[2],
                w[i]
            );
            n += 1;
        }
    }
    assert!(n > 2000);
}

#[test]
fn reference_files() {
    let Ok(dir) = std::env::var("FT_WAVE_DIR") else { return };
    let msgs = std::fs::read_to_string(format!("{dir}/msgs.txt")).unwrap();
    for (k, msg) in msgs.lines().enumerate() {
        for (mode, name) in [(Mode::Ft8, "ft8"), (Mode::Ft4, "ft4")] {
            for (rate, suffix) in [(12000, ""), (48000, "_48k")] {
                let bytes = std::fs::read(format!("{dir}/wave_{k}_{name}{suffix}.f32")).unwrap();
                let r: Vec<f32> = bytes
                    .chunks(4)
                    .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                    .collect();
                let w = wave(mode, msg, rate);
                assert_eq!(w.len(), r.len());
                let (mut max, mut at, mut exact) = (0f32, 0, 0);
                for (i, (a, b)) in w.iter().zip(&r).enumerate() {
                    exact += (a == b) as usize;
                    if (a - b).abs() > max {
                        (max, at) = ((a - b).abs(), i);
                    }
                }
                eprintln!(
                    "{name} {rate} {msg:?}: max error {max:.2e} at {at}, {:.1}% bit-equal",
                    100.0 * exact as f64 / w.len() as f64
                );
                assert!(max < TOL);
            }
        }
    }
}

#[test]
fn rate_48k_follows_12k() {
    // The same signal: four times the samples, and at each 12 kHz instant the same value (the phase sums differ
    // by a few hundredths of a radian at most: the frequency is summed in 4x finer steps; nothing drifts).
    for mode in [Mode::Ft8, Mode::Ft4] {
        for msg in ["CQ K1ABC FN42", "<W9XYZ> PJ4/K1ABC RR73", "TNX BOB 73 GL"] {
            let (a, b) = (wave(mode, msg, 12000), wave(mode, msg, 48000));
            assert_eq!(b.len(), 4 * a.len());
            let max = a
                .iter()
                .enumerate()
                .map(|(k, &v)| (b[4 * k] - v).abs())
                .fold(0f32, f32::max);
            assert!(max < 0.03, "{mode:?} {msg}: {max}");
        }
    }
}

/// The mean square of each `win` samples from `from` to `to`: 0.5 for a sine of amplitude 1.
fn powers(w: &[f32], from: usize, to: usize, win: usize) -> impl Iterator<Item = f32> + '_ {
    w[from..to]
        .chunks_exact(win)
        .map(move |c| c.iter().map(|v| v * v).sum::<f32>() / win as f32)
}

#[test]
fn envelope_flat_but_for_ramps() {
    // Each symbol's power is a unit sine's (its frequency changes, its amplitude does not), but for the ramps:
    // FT8's in its first and last symbol, FT4's the symbols either side.
    for rate in [12000u32, 48000] {
        let r = (rate / 12000) as usize;
        for (mode, nsps, first) in [(Mode::Ft8, 1920 * r, 0), (Mode::Ft4, 576 * r, 1)] {
            let w = wave(mode, "CQ K1ABC FN42", rate);
            assert!(w.iter().all(|v| v.abs() <= 1.0));
            let (a, b) = ((first + 1) * nsps, w.len() - (first + 1) * nsps);
            assert!(
                powers(&w, a, b, nsps).all(|p| (p - 0.5).abs() < 0.005),
                "{mode:?} {rate}"
            );
            // Ramped: silent at the ends, and a raised cosine's 3/8 of full power over the ramp.
            let ramp = if mode == Mode::Ft8 { 240 * r } else { nsps };
            assert!(w[..4 * r].iter().all(|v| v.abs() < 1e-3) && w[w.len() - 4 * r..].iter().all(|v| v.abs() < 1e-3));
            assert!(
                powers(&w, 0, ramp, ramp).all(|p| (p - 0.1875).abs() < 0.01),
                "{mode:?} {rate}"
            );
        }
    }
}

/// The phase of `w` against a sine at `f`, and the largest difference from that sine (fitted phase), over [a, b).
fn fit(w: &[f32], f: f64, rate: u32, a: usize, b: usize) -> f32 {
    let wn = |n: usize| std::f64::consts::TAU * f * n as f64 / rate as f64;
    let (mut s, mut c) = (0.0, 0.0);
    for (n, &v) in w.iter().enumerate().take(b).skip(a) {
        s += v as f64 * wn(n).sin();
        c += v as f64 * wn(n).cos();
    }
    let th = c.atan2(s);
    (a..b)
        .map(|n| (w[n] as f64 - (wn(n) + th).sin()).abs() as f32)
        .fold(0f32, f32::max)
}

#[test]
fn tone_frequencies() {
    // One tone throughout is a sine at f0 + tone*spacing: within 0.03 rad over the whole transmission is within
    // 4e-4 Hz (what is left is single precision's phase step, the reference's own, a few 1e-8 rad a sample).
    for rate in [12000u32, 48000] {
        let r = (rate / 12000) as usize;
        for t in 0..8u8 {
            let w = ft8_wave(&[t; 79], 1000.0, rate);
            let f = 1000.0 + t as f64 * FT8_TONE_SPACING as f64;
            let err = fit(&w, f, rate, 240 * r, w.len() - 240 * r);
            assert!(err < 0.03, "FT8 tone {t} at {rate}: {err}");
        }
        for t in 0..4u8 {
            let w = ft4_wave(&[t; 103], 1000.0, rate);
            let f = 1000.0 + t as f64 * FT4_TONE_SPACING as f64;
            // (FT4's first and last symbols glide in from tone 0 and the ramps: its smoothing is wider than FT8's.)
            let err = fit(&w, f, rate, 2 * 576 * r, w.len() - 2 * 576 * r);
            assert!(err < 0.03, "FT4 tone {t} at {rate}: {err}");
        }
    }
    // And a real message's symbols: each symbol's strongest tone (a DFT over the symbol, where the tones are
    // orthogonal) is its own.
    for (mode, msg) in [(Mode::Ft8, "K1ABC W9XYZ R-15"), (Mode::Ft4, "K1ABC W9XYZ R-15")] {
        let p = Packer::new().pack_for(mode, msg).unwrap();
        let tones = mode.tones_for(&p.bits);
        let rate = 48000;
        let w = mode.wave(&p.bits, 1500.0, rate);
        let nsps = mode.samples_per_symbol(rate).unwrap();
        let skip = if mode == Mode::Ft4 { nsps } else { 0 };
        for (j, &t) in tones.iter().enumerate() {
            let s = &w[skip + j * nsps..skip + (j + 1) * nsps];
            let power = |k: usize| {
                let f = 1500.0 + k as f64 * mode.tone_spacing() as f64;
                let (mut a, mut b) = (0.0, 0.0);
                for (n, &v) in s.iter().enumerate() {
                    let ph = std::f64::consts::TAU * f * n as f64 / rate as f64;
                    a += v as f64 * ph.cos();
                    b += v as f64 * ph.sin();
                }
                a * a + b * b
            };
            let best = (0..mode.tones())
                .max_by(|&a, &b| power(a).total_cmp(&power(b)))
                .unwrap();
            assert_eq!(best, t as usize, "{mode:?} symbol {j}");
        }
    }
}

#[test]
fn rates() {
    assert_eq!(Mode::Ft8.samples_per_symbol(12000), Some(1920));
    assert_eq!(Mode::Ft8.samples_per_symbol(48000), Some(7680));
    assert_eq!(Mode::Ft4.samples_per_symbol(48000), Some(2304));
    assert_eq!(Mode::Ft4.samples_per_symbol(44100), None);
    assert_eq!(Mode::Ft8.samples_per_symbol(44100), Some(7056));
    let p = Packer::new().pack("CQ K1ABC FN42").unwrap();
    assert_eq!(
        Mode::Ft8.wave(&p.bits, 1500.0, 48000).len() as f32 / 48000.0,
        Mode::Ft8.duration()
    );
    assert_eq!(
        Mode::Ft4.wave(&p.bits, 1500.0, 48000).len() as f32 / 48000.0,
        Mode::Ft4.duration()
    );
}
