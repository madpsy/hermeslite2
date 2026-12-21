//! The scan end to end: I/Q through the receivers' forward transform (or a plain 16k-style one) into the scanner, as
//! the windows feed it, with signals whose answers are known.

use super::synth::*;
use super::*;
use num_complex::Complex32;

/// A window at R2 = 8 (96 kHz): the forward transform's sizes at that rate, 25 Hz bins as at any.
const FS: f64 = 96_000.0;
const N: usize = 3840;
const L: usize = 1920;
const CENTER: f64 = 14_230_000.0;
const T0: i64 = 1_000_000;
/// Noise per sample, and so per cell of 50 Hz and in a 2.7 kHz voice channel.
const N0: f32 = 1e-9;

fn in_band(bw: f64) -> f32 {
    N0 * (bw / FS) as f32
}

/// Feed `iq` (centred on `center`) through the forward transform into a scanner, ticking every 100 ms of sample
/// time; `mute(t_ms)` and `gain_db(t_ms)` as the radio's would be. The scanner and its last report.
fn run_with(
    iq: &[Complex32],
    center: f64,
    mute: &dyn Fn(i64) -> bool,
    gain_db: &dyn Fn(i64) -> f32,
) -> (Scanner, Arc<Report>) {
    run_bands(iq, center, mute, gain_db, &[])
}

fn run_bands(
    iq: &[Complex32],
    center: f64,
    mute: &dyn Fn(i64) -> bool,
    gain_db: &dyn Fn(i64) -> f32,
    bands: &[(f64, f64)],
) -> (Scanner, Arc<Report>) {
    let mut sc = Scanner::new(1.0);
    let sink = ScanSink::new(Arc::new(Notify::new()));
    *sink.bands.lock() = bands.to_vec();
    sc.add(sink.clone());
    let mut fwd = Forward::new(FS, N, L);
    let mut next_tick = T0;
    for (k, chunk) in iq.chunks(L).enumerate() {
        let now = T0 + ((k * L) as f64 * 1000.0 / FS) as i64;
        // (the radio's LNA: the samples carry its gain, the scanner is told it to take it off)
        let g = gain_db(now - T0);
        let lin = 10f32.powf(g / 20.0);
        let c: Vec<Complex32> = chunk.iter().map(|v| v * lin).collect();
        let m = mute(now - T0);
        fwd.push(&c, |f| sc.forward(0, center, f, 10f32.powf(-g / 10.0), m, now));
        if now >= next_tick {
            sc.tick(now);
            next_tick += 100;
        }
    }
    let r = sink.report.lock().clone().unwrap_or_default();
    (sc, r)
}

fn run(iq: &[Complex32]) -> Arc<Report> {
    run_with(iq, CENTER, &|_| false, &|_| 0.0).1
}

fn secs(s: f64) -> usize {
    (s * FS) as usize
}

/// Speech as SSB at `carrier` (Hz from the centre), at `snr` dB (its talking power over the noise in 2.7 kHz).
fn voice(n: usize, carrier: f64, usb: bool, low: f64, high: f64, snr: f32, seed: u64) -> Vec<Complex32> {
    let audio = speech(n as f64 / FS, 8000.0, seed % 2 == 1, seed);
    let mut s = ssb(&audio, 8000.0, FS, carrier, usb, low, high);
    s.truncate(n);
    let p = talking_power(&s, FS);
    let g = (in_band(2700.0) * 10f32.powf(snr / 10.0) / p).sqrt();
    s.iter_mut().for_each(|v| *v *= g);
    s
}

fn voices(r: &Report) -> Vec<&Signal> {
    r.signals.iter().filter(|s| s.kind.is_voice()).collect()
}

#[test]
fn the_floor_is_the_noise() {
    let iq = noise(secs(8.0), N0, 1);
    let (sc, r) = run_with(&iq, CENTER, &|_| false, &|_| 0.0);
    assert!(r.signals.is_empty(), "{:?}", r.signals);
    let range = &sc.ranges[0];
    let floor = range.floor();
    let truth = detect::db(N0 * (range.cell_hz / FS) as f32);
    let mut f = floor.clone();
    let med = quantile(&mut f, 0.5);
    assert!((med - truth).abs() < 0.7, "floor {med} dB, noise {truth} dB");
    // Covered: the flat part, ±0.4 of the rate.
    assert_eq!(r.covered.len(), 1);
    let (a, b) = r.covered[0];
    assert!((a - (CENTER - 0.4 * FS)).abs() < 60.0 && (b - (CENTER + 0.4 * FS)).abs() < 60.0, "{a}..{b}");
}

#[test]
fn the_floor_from_a_plain_view_is_the_noise_too() {
    // A 4096-point Blackman–Harris transform hopping by half, normalised to a carrier's power as the views' is.
    let n = 4096;
    let win = dsp::window::blackman_harris(n);
    let sum: f64 = win.iter().map(|&x| x as f64).sum();
    let sum2: f64 = win.iter().map(|&x| (x as f64).powi(2)).sum();
    let norm = (1.0 / (sum * sum)) as f32;
    let enbw = (n as f64 * sum2 / (sum * sum)) as f32;
    let mut sc = Scanner::new(1.0 / enbw);
    sc.add(ScanSink::new(Arc::new(Notify::new())));
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(n);
    let iq = noise(secs(8.0), N0, 2);
    let mut p = vec![0f32; n];
    for (k, i) in (0..iq.len() - n).step_by(n / 2).enumerate() {
        let now = T0 + (i as f64 * 1000.0 / FS) as i64;
        let mut b: Vec<Complex32> = iq[i..i + n].iter().zip(&win).map(|(v, &w)| v * w).collect();
        fft.process(&mut b);
        for (j, x) in p.iter_mut().enumerate() {
            *x = b[(j + n / 2) % n].norm_sqr() * norm;
        }
        sc.view(0, CENTER, FS, &p, n / 2, 1.0, false, now);
        if k % 4 == 0 {
            sc.tick(now);
        }
    }
    let range = &sc.ranges[0];
    let mut f = range.floor();
    let med = quantile(&mut f, 0.5);
    let truth = detect::db(N0 * (range.cell_hz / FS) as f32);
    assert!((med - truth).abs() < 0.7, "floor {med} dB, noise {truth} dB");
}

#[test]
fn voice_on_either_sideband_is_found_at_its_dial() {
    for (usb, carrier, seed) in [(true, 10_000.0, 3), (false, -12_000.0, 4)] {
        let mut iq = noise(secs(12.0), N0, seed);
        {
            let n = iq.len();
            add(&mut iq, &voice(n, carrier, usb, 200.0, 2800.0, 15.0, seed));
        }
        let r = run(&iq);
        let v = voices(&r);
        assert_eq!(v.len(), 1, "{:?}", r.signals);
        let s = v[0];
        assert_eq!(s.usb, usb);
        assert!((s.raw_hz - (CENTER + carrier)).abs() <= 100.0, "dial {} for {}", s.raw_hz, CENTER + carrier);
        assert_eq!(s.hz, CENTER + carrier);
        assert!((s.snr_db - 15.0).abs() < 4.0, "snr {}", s.snr_db);
        assert!(r.signals.iter().all(|x| x.kind.is_voice()), "{:?}", r.signals);
    }
}

#[test]
fn weak_voice_is_found_and_no_noise_is_called_voice() {
    let mut iq = noise(secs(14.0), N0, 5);
    {
        let n = iq.len();
        add(&mut iq, &voice(n, 5_000.0, true, 150.0, 2700.0, 8.0, 6));
    }
    let r = run(&iq);
    let v = voices(&r);
    assert_eq!(v.len(), 1, "{:?}", r.signals);
    assert!((v[0].raw_hz - (CENTER + 5000.0)).abs() <= 150.0, "{:?}", v[0]);
}

#[test]
fn two_stations_three_kilohertz_apart_are_two() {
    let mut iq = noise(secs(12.0), N0, 7);
    {
        let n = iq.len();
        add(&mut iq, &voice(n, 0.0, true, 200.0, 2700.0, 20.0, 8));
    }
    {
        let n = iq.len();
        add(&mut iq, &voice(n, 3000.0, true, 200.0, 2700.0, 14.0, 9));
    }
    let r = run(&iq);
    let mut d: Vec<f64> = voices(&r).iter().map(|s| s.hz).collect();
    d.sort_by(|a, b| a.total_cmp(b));
    assert_eq!(d, vec![CENTER, CENTER + 3000.0], "{:?}", r.signals);
}

#[test]
fn a_carrier_is_steady_qrm_not_voice() {
    let mut iq = noise(secs(10.0), N0, 10);
    {
        let n = iq.len();
        add(&mut iq, &tone(n, FS, 7_310.0, in_band(50.0) * 1000.0));
    }
    let r = run(&iq);
    assert!(voices(&r).is_empty(), "{:?}", r.signals);
    let c: Vec<&Signal> = r.signals.iter().filter(|s| s.kind == Kind::Carrier).collect();
    assert_eq!(c.len(), 1, "{:?}", r.signals);
    assert!((c[0].raw_hz - (CENTER + 7310.0)).abs() < 15.0, "{:?}", c[0]);
    assert!(c[0].held_ms >= 6000, "{:?}", c[0]);
}

#[test]
fn digital_signals_and_cw_are_not_voice() {
    let n = secs(16.0);
    let mut iq = noise(n, N0, 11);
    let p = in_band(2700.0) * 100.0;
    add(&mut iq, &rtty(n, FS, -30_000.0, p, 12));
    add(&mut iq, &ofdm(n, FS, -20_000.0, 16, 75.0, 50.0, p, 13));
    add(&mut iq, &ofdm(n, FS, -10_000.0, 30, 50.0, 31.25, p, 14));
    add(&mut iq, &ft8_crowd(n, FS, 0.0, 12, p / 4.0, 3.0, 15));
    add(&mut iq, &cw(n, FS, 12_000.0, 22.0, p, 16));
    add(&mut iq, &fsk(n, FS, 20_000.0, &[0.0, 600.0, 1200.0, 1800.0], 100.0, p, 17));
    let r = run(&iq);
    assert!(voices(&r).is_empty(), "{:?}", voices(&r));
}

#[test]
fn sstv_is_not_am_nor_voice() {
    // Its tones swing across 1500..2300 Hz either side of where they dwell: each side lively in turn, as an AM
    // station's sidebands would be together.
    let m = sstv::modes::MODES.iter().find(|m| m.id == "r36").unwrap();
    let mut img = sstv::Image::new(m.width, m.height);
    let mut r = Rng::new(32);
    img.px.iter_mut().for_each(|p| *p = (r.u64() & 0xff) as u8);
    let opts = sstv::tx::TxOpts { fs: 8000.0, lead_ms: 0.0, tail_ms: 0.0, ..Default::default() };
    let mut audio = sstv::tx::encode(m, &img, &opts);
    audio.resize(12 * 8000, 0.0);
    let n = secs(12.0);
    let mut x = ssb(&audio, 8000.0, FS, 10_000.0, true, 100.0, 3000.0);
    x.truncate(n);
    let mut iq = noise(n, N0, 33);
    let k = (in_band(2700.0) * 100.0 / talking_power(&x, FS)).sqrt();
    x.iter_mut().for_each(|v| *v *= k);
    add(&mut iq, &x);
    let r = run(&iq);
    assert!(voices(&r).is_empty(), "{:?}", r.signals);
}

#[test]
fn voice_over_a_sloped_floor() {
    // The noise falling 15 dB across the window (a filter's skirt), voice near the low end.
    let n = secs(12.0);
    let mut iq = noise(n, N0, 18);
    let mut planner = rustfft::FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(n);
    let inv = planner.plan_fft_inverse(n);
    fwd.process(&mut iq);
    for (k, v) in iq.iter_mut().enumerate() {
        let f = if k < n / 2 { k as f64 } else { k as f64 - n as f64 } * FS / n as f64;
        *v *= 10f32.powf((-(f + 48_000.0) / 96_000.0 * 15.0) as f32 / 20.0) / n as f32;
    }
    inv.process(&mut iq);
    add(&mut iq, &voice(n, -25_000.0, false, 250.0, 2900.0, 12.0, 19));
    let r = run(&iq);
    let v = voices(&r);
    assert_eq!(v.len(), 1, "{:?}", r.signals);
    // (a 250 Hz low cut where 200 is assumed: up to that much more off)
    assert!((v[0].raw_hz - (CENTER - 25_000.0)).abs() <= 150.0, "{:?}", v[0]);
    assert!(r.signals.len() == 1, "{:?}", r.signals);
}

#[test]
fn am_is_found_at_its_carrier() {
    let n = secs(12.0);
    let mut iq = noise(n, N0, 20);
    let audio = speech(12.0, 8000.0, false, 21);
    add(&mut iq, &am(&audio, 8000.0, FS, 15_000.0, in_band(2700.0) * 300.0, 0.35, 3000.0));
    let r = run(&iq);
    let a: Vec<&Signal> = r.signals.iter().filter(|s| s.kind == Kind::Am).collect();
    assert_eq!(a.len(), 1, "{:?}", r.signals);
    assert!((a[0].raw_hz - (CENTER + 15_000.0)).abs() < 15.0, "{:?}", a[0]);
    assert!(r.signals.iter().all(|s| s.kind == Kind::Am), "{:?}", r.signals);
}

#[test]
fn one_sideband_with_a_carrier_at_its_dial_is_am() {
    // An AM station heard on one sideband (the other lost to a neighbour or a filter): its carrier gives it away.
    let n = secs(12.0);
    let mut iq = noise(n, N0, 22);
    add(&mut iq, &voice(n, 15_000.0, false, 100.0, 3000.0, 20.0, 23));
    add(&mut iq, &tone(n, FS, 15_000.0, in_band(2700.0) * 100.0));
    let r = run(&iq);
    assert!(voices(&r).iter().all(|s| s.kind == Kind::Am), "{:?}", r.signals);
    let a: Vec<&Signal> = r.signals.iter().filter(|s| s.kind == Kind::Am).collect();
    assert_eq!(a.len(), 1, "{:?}", r.signals);
    assert!((a[0].raw_hz - (CENTER + 15_000.0)).abs() < 15.0, "{:?}", a[0]);
}

#[test]
fn a_fading_broadcaster_heard_on_one_sideband_is_am() {
    // Skywave fading: the whole station rising and falling 16 dB every 2.5 s, its carrier no steadier than its voice.
    let n = secs(12.0);
    let mut x = voice(n, 15_000.0, true, 100.0, 4500.0, 24.0, 24);
    let c = tone(n, FS, 15_000.0, in_band(2700.0) * 100.0);
    for (i, (v, t)) in x.iter_mut().zip(&c).enumerate() {
        let g = 10f32.powf(8.0 * (2.0 * std::f32::consts::PI * 0.4 * i as f32 / FS as f32).sin() / 20.0);
        *v = (*v + *t) * g;
    }
    let mut iq = noise(n, N0, 25);
    add(&mut iq, &x);
    let r = run(&iq);
    assert!(voices(&r).iter().all(|s| s.kind == Kind::Am), "{:?}", r.signals);
    let a: Vec<&Signal> = r.signals.iter().filter(|s| s.kind == Kind::Am).collect();
    assert_eq!(a.len(), 1, "{:?}", r.signals);
    assert!((a[0].raw_hz - (CENTER + 15_000.0)).abs() < 15.0, "{:?}", a[0]);
}

#[test]
fn voice_is_looked_for_only_within_the_bands_asked_for() {
    // Two stations, one in the band asked for and one past its edge; a carrier past the edge is still QRM.
    let n = secs(10.0);
    let mut iq = noise(n, N0, 26);
    add(&mut iq, &voice(n, -20_000.0, true, 200.0, 2800.0, 20.0, 27));
    add(&mut iq, &voice(n, 20_000.0, true, 200.0, 2800.0, 20.0, 28));
    add(&mut iq, &tone(n, FS, 30_000.0, in_band(50.0) * 1000.0));
    let edge = CENTER + 10_000.0;
    let r = run_bands(&iq, CENTER, &|_| false, &|_| 0.0, &[(CENTER - 40_000.0, edge)]).1;
    let v = voices(&r);
    assert_eq!(v.len(), 1, "{:?}", r.signals);
    assert!((v[0].raw_hz - (CENTER - 20_000.0)).abs() <= 150.0, "{:?}", v[0]);
    assert!(r.signals.iter().any(|s| s.kind == Kind::Carrier && s.raw_hz > edge), "{:?}", r.signals);
    // (no bands asked for: everywhere)
    assert_eq!(voices(&run(&iq)).len(), 2);
}

#[test]
fn our_transmission_and_the_lna_leave_no_marks() {
    // Keyed from 3 to 5 s: the receivers muted, the samples full of our own signal meanwhile.
    let n = secs(12.0);
    let mut iq = noise(n, N0, 22);
    let tx = tone(n, FS, 1000.0, N0 * 1e6);
    for i in secs(3.0)..secs(5.0) {
        iq[i] += tx[i];
    }
    let (_, r) = run_with(&iq, CENTER, &|t| (3000..5000).contains(&t), &|t| if t < 6000 { 10.0 } else { 25.0 });
    assert!(r.signals.is_empty(), "{:?}", r.signals);
}

#[test]
fn a_retuned_window_starts_again() {
    let mut iq = noise(secs(10.0), N0, 23);
    {
        let n = iq.len();
        add(&mut iq, &voice(n, 10_000.0, true, 200.0, 2800.0, 15.0, 24));
    }
    let mut sc = Scanner::new(1.0);
    sc.add(ScanSink::new(Arc::new(Notify::new())));
    let mut fwd = Forward::new(FS, N, L);
    for (k, chunk) in iq.chunks(L).enumerate() {
        let now = T0 + ((k * L) as f64 * 1000.0 / FS) as i64;
        // (moved 1 kHz at 5 s: the signal's place in the window moves too, its dial on the air doesn't)
        let center = if now - T0 < 5000 { CENTER } else { CENTER + 1000.0 };
        let mut c = chunk.to_vec();
        if center != CENTER {
            shift(&mut c, FS, -1000.0, 1.0);
        }
        fwd.push(&c, |f| sc.forward(0, center, f, 1.0, false, now));
        sc.tick(now);
    }
    assert_eq!(sc.ranges.len(), 1);
    assert_eq!(sc.ranges[0].center, CENTER + 1000.0);
    let v: Vec<Signal> = sc.tracker.signals().into_iter().filter(|s| s.kind.is_voice()).collect();
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(v[0].hz, CENTER + 10_000.0);
}

#[test]
fn the_floor_across_frequency_ignores_carriers_and_busy_channels() {
    // 50 Hz cells over 40 kHz at −120, a carrier and a 3 kHz channel never quiet.
    let mut raw = vec![-120.0f32; 800];
    raw[100] = -60.0;
    for c in raw.iter_mut().take(460).skip(400) {
        *c = -100.0;
    }
    let f = across(&raw, 50.0);
    assert!(f.iter().all(|&x| (x + 120.0).abs() < 0.01), "{:?}", &f[390..470]);
    // A slope is followed.
    let raw: Vec<f32> = (0..800).map(|c| -120.0 + c as f32 * 0.02).collect();
    let f = across(&raw, 50.0);
    assert!((f[400] - raw[400]).abs() < 0.3 && (f[100] - raw[100]).abs() < 0.3, "{} {}", f[400], f[100]);
    // A wideband signal 12 kHz wide over the floor doesn't lift it.
    let mut raw = vec![-120.0f32; 800];
    for c in raw.iter_mut().take(520).skip(280) {
        *c = -110.0;
    }
    let f = across(&raw, 50.0);
    assert!((f[400] + 120.0).abs() < 0.5, "{}", f[400]);
}

#[test]
fn nothing_runs_until_asked() {
    let mut sc = Scanner::new(1.0);
    let mut fwd = Forward::new(FS, N, L);
    let iq = noise(secs(1.0), N0, 25);
    fwd.push(&iq, |f| sc.forward(0, CENTER, f, 1.0, false, T0));
    assert!(sc.ranges.is_empty());
    let s = ScanSink::new(Arc::new(Notify::new()));
    sc.add(s.clone());
    fwd.push(&iq, |f| sc.forward(0, CENTER, f, 1.0, false, T0));
    assert_eq!(sc.ranges.len(), 1);
    sc.remove(&s);
    assert!(sc.ranges.is_empty() && !sc.on());
}
