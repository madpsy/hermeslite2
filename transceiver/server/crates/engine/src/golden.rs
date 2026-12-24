//! The HL2's receive path, pinned: deterministic DDC windows (768 kS/s) through the bank and the receivers, in
//! every mode at every output rate with the chain's options, each receiver's frames hashed bit for bit (audio, levels,
//! SNR, carrier, squelch, ticks). The hashes in `golden.txt` were made by the receive path as it was before windows
//! could run at other rates; any change to what an HL2 receiver puts out fails this. `GOLDEN_WRITE=1` writes the file
//! afresh (only ever on purpose: a change to the HL2 path that is meant).

use crate::bank::{Bank, State};
use crate::receivers::{AudioFrame, AudioSink, DivLink, DivSpec, NbSpec, ReceiverSpec, Receivers, Stream};
use crate::windows::Windows;
use dsp::demod::{AgcSpeed, Mode};
use dsp::fastconv::Forward;
use dsp::nb::{Fill, Kind};
use hl2::proto::DdcCfg;
use hl2::stream::Epoch;
use num_complex::Complex32;
use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::Ordering;

const FS: f64 = 768_000.0;
const SECONDS: f64 = 3.2;
const MARKER: u64 = 123_456_789;

fn fnv(h: &mut u64, b: &[u8]) {
    for &x in b {
        *h ^= x as u64;
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

/// A frame into the hash: everything a receiver says.
pub(crate) fn hash_frame(h: &mut u64, f: &AudioFrame) {
    fnv(h, &f.tick.to_le_bytes());
    fnv(h, &f.utc_ns.unwrap_or(u64::MAX).to_le_bytes());
    fnv(h, &f.rate.to_le_bytes());
    fnv(h, &[f.channels, f.discontinuity as u8, f.open as u8, f.binaural as u8]);
    for s in &f.samples {
        fnv(h, &s.to_bits().to_le_bytes());
    }
    // (the NaN: where the speed of a CW decoder that was here went)
    for v in [f.signal_db, f.snr_db, f.carrier_hz, f.carrier_db, f32::NAN, f.nr_load] {
        fnv(h, &v.to_bits().to_le_bytes());
    }
    if let Some(a) = f.adaptive {
        fnv(h, &a.low_hz.to_le_bytes());
        fnv(h, &a.high_hz.to_le_bytes());
        fnv(h, &[a.active as u8]);
    }
}

pub(crate) fn spec(freq_hz: f64, mode: Mode, rate: u32) -> ReceiverSpec {
    let (low_hz, high_hz) = mode.default_passband();
    ReceiverSpec {
        freq_hz,
        mode,
        low_hz,
        high_hz,
        cw_pitch_hz: 600.0,
        agc: AgcSpeed::Medium,
        agc_tuning: Default::default(),
        eq_on: false,
        eq_graphic: false,
        eq: vec![],
        gain_db: 0.0,
        rate,
        nr: None,
        raw: false,
        squelch: None,
        squelch_hang_s: 0.5,
        nb: None,
        notches: vec![],
        anf: false,
        apf: None,
        sam_sideband: 0,
        binaural: false,
        ctcss_hz: 0.0,
        adaptive: None,
        diversity: None,
        othr: None,
    }
}

/// Every receiver of the window run, by name.
fn receivers() -> Vec<(&'static str, ReceiverSpec)> {
    let usb = 14.2e6;
    let lsb = 14.2085e6;
    let cw = 14.205e6;
    let am = 14.215e6;
    let fm = 14.225e6;
    let iq = 14.21e6;
    let mut v: Vec<(&'static str, ReceiverSpec)> = Vec::new();
    for (name, rate) in [("usb12", 12_000), ("usb24", 24_000), ("usb48", 48_000)] {
        v.push((name, spec(usb, Mode::Usb, rate)));
    }
    v.push(("usb48_agc_off", ReceiverSpec { agc: AgcSpeed::Off, gain_db: 12.0, ..spec(usb, Mode::Usb, 48_000) }));
    v.push(("usb12_fast", ReceiverSpec { agc: AgcSpeed::Fast, ..spec(usb, Mode::Usb, 12_000) }));
    v.push(("usb48_notch", ReceiverSpec { notches: vec![(14.2011e6, 50.0)], ..spec(usb, Mode::Usb, 48_000) }));
    v.push((
        "usb24_notches2",
        ReceiverSpec { notches: vec![(14.2011e6, 30.0), (14.2027e6, 80.0)], ..spec(usb, Mode::Usb, 24_000) },
    ));
    v.push(("usb48_squelch", ReceiverSpec { squelch: Some(10.0), ..spec(usb, Mode::Usb, 48_000) }));
    v.push((
        "usb12_squelch_shut",
        ReceiverSpec { squelch: Some(60.0), squelch_hang_s: 0.1, ..spec(usb, Mode::Usb, 12_000) },
    ));
    v.push((
        "usb48_nb1",
        ReceiverSpec {
            nb: Some(NbSpec { kind: Kind::Nb, fill: Fill::Zero, level: 50.0 }),
            ..spec(usb, Mode::Usb, 48_000)
        },
    ));
    v.push((
        "usb48_nb2",
        ReceiverSpec {
            nb: Some(NbSpec { kind: Kind::Nb2, fill: Fill::Interpolate, level: 70.0 }),
            ..spec(usb, Mode::Usb, 48_000)
        },
    ));
    v.push((
        "am12_nb1",
        ReceiverSpec {
            nb: Some(NbSpec { kind: Kind::Nb, fill: Fill::Zero, level: 50.0 }),
            ..spec(am, Mode::Am, 12_000)
        },
    ));
    v.push(("usb48_anf", ReceiverSpec { anf: true, ..spec(usb, Mode::Usb, 48_000) }));
    v.push(("usb48_adaptive", ReceiverSpec { adaptive: Some(Default::default()), ..spec(usb, Mode::Usb, 48_000) }));
    v.push((
        "usb48_eq",
        ReceiverSpec {
            eq_on: true,
            eq_graphic: true,
            eq: (0..10).map(|i| dsp::eq::EqBand::peak(0.0, i as f32 - 4.0, 1.0)).collect(),
            ..spec(usb, Mode::Usb, 48_000)
        },
    ));
    v.push(("usb48_binaural", ReceiverSpec { binaural: true, ..spec(usb, Mode::Usb, 48_000) }));
    v.push(("usb48_raw", ReceiverSpec { raw: true, agc: AgcSpeed::Off, ..spec(usb, Mode::Usb, 48_000) }));
    v.push(("lsb48", spec(lsb, Mode::Lsb, 48_000)));
    v.push(("lsb12", spec(lsb, Mode::Lsb, 12_000)));
    v.push(("cwu12", ReceiverSpec { ..spec(cw, Mode::Cwu, 12_000) }));
    v.push(("cwu48_apf", ReceiverSpec { apf: Some((100.0, 20.0)), ..spec(cw, Mode::Cwu, 48_000) }));
    v.push(("cwu24_narrow", ReceiverSpec { low_hz: -25.0, high_hz: 25.0, ..spec(cw, Mode::Cwu, 24_000) }));
    v.push(("cwl24", spec(cw, Mode::Cwl, 24_000)));
    v.push((
        "cwu48_squelch",
        ReceiverSpec { squelch: Some(20.0), squelch_hang_s: 0.05, agc: AgcSpeed::Fast, ..spec(cw, Mode::Cwu, 48_000) },
    ));
    v.push(("cwl48_binaural", ReceiverSpec { binaural: true, ..spec(cw, Mode::Cwl, 48_000) }));
    v.push(("am12", ReceiverSpec { agc: AgcSpeed::Slow, ..spec(am, Mode::Am, 12_000) }));
    v.push(("am48", spec(am, Mode::Am, 48_000)));
    v.push(("am24_anf", ReceiverSpec { anf: true, ..spec(am, Mode::Am, 24_000) }));
    v.push(("sam48", spec(am, Mode::Sam, 48_000)));
    v.push(("sam48_lower", ReceiverSpec { sam_sideband: -1, ..spec(am, Mode::Sam, 48_000) }));
    v.push(("sam24_upper", ReceiverSpec { sam_sideband: 1, ..spec(am, Mode::Sam, 24_000) }));
    v.push(("fm12", spec(fm, Mode::Fm, 12_000)));
    v.push(("fm48", spec(fm, Mode::Fm, 48_000)));
    v.push(("fm24_ctcss", ReceiverSpec { ctcss_hz: 88.5, ..spec(fm, Mode::Fm, 24_000) }));
    v.push(("fm48_squelch", ReceiverSpec { squelch: Some(15.0), ..spec(fm, Mode::Fm, 48_000) }));
    for (name, rate) in [("iq48", 48_000), ("iq96", 96_000), ("iq192", 192_000), ("iq384", 384_000)] {
        let edge = 0.46 * rate as f64;
        v.push((name, ReceiverSpec { low_hz: -edge, high_hz: edge, ..spec(iq, Mode::Iq, rate) }));
    }
    v.push(("iq48_default", spec(iq, Mode::Iq, 48_000)));
    v
}

fn code_of(c: char) -> &'static str {
    match c {
        'C' => "-.-.",
        'Q' => "--.-",
        'T' => "-",
        'E' => ".",
        'S' => "...",
        _ => unreachable!(),
    }
}

/// The CW keying: "CQ TEST " at 25 wpm, over and over, raised-cosine edges 5 ms wide.
fn keying() -> Vec<(f64, f64)> {
    let dit = 1.2 / 25.0;
    let mut edges = Vec::new();
    let mut t = 0.05;
    while t < SECONDS {
        for w in ["CQ", "TEST"] {
            for (ci, c) in w.chars().enumerate() {
                if ci > 0 {
                    t += 3.0 * dit;
                }
                for (i, e) in code_of(c).chars().enumerate() {
                    if i > 0 {
                        t += dit;
                    }
                    let d = if e == '.' { dit } else { 3.0 * dit };
                    edges.push((t, t + d));
                    t += d;
                }
            }
            t += 7.0 * dit;
        }
    }
    edges
}

/// The antenna: a noise floor, two SSB tones and a steady carrier for the notches, an LSB pair, keyed CW, an AM
/// station, an FM one with a CTCSS tone, and impulses every 10 ms for the blankers; as the DDC centred on `center`
/// gives it, from sample `from` for `n` samples.
struct Antenna {
    seed: u64,
    keying: Vec<(f64, f64)>,
    fm_phase: f64,
}

impl Antenna {
    fn new() -> Antenna {
        Antenna { seed: 0x5eed, keying: keying(), fm_phase: 0.0 }
    }

    fn u(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }

    fn samples(&mut self, center: f64, from: usize, n: usize) -> Vec<Complex32> {
        let at = |hz: f64, t: f64, a: f64| Complex32::from_polar(a as f32, (TAU * ((hz - center) * t).fract()) as f32);
        (from..from + n)
            .map(|i| {
                let t = i as f64 / FS;
                let mut z = Complex32::new(self.u(), self.u()) * 3.5e-4;
                z += at(14.2015e6, t, 0.01) + at(14.2027e6, t, 0.004) + at(14.2011e6, t, 0.005);
                z += at(14.2085e6 - 800.0, t, 0.006) + at(14.2085e6 - 1900.0, t, 0.003);
                let key = self
                    .keying
                    .iter()
                    .map(|&(a, b)| {
                        let rise = ((t - a) / 0.005 + 0.5).clamp(0.0, 1.0);
                        let fall = ((b - t) / 0.005 + 0.5).clamp(0.0, 1.0);
                        (0.5 - 0.5 * (std::f64::consts::PI * rise).cos())
                            .min(0.5 - 0.5 * (std::f64::consts::PI * fall).cos())
                    })
                    .fold(0.0, f64::max);
                z += at(14.205e6, t, 0.01 * key);
                let m = 1.0 + 0.5 * (TAU * 1000.0 * t).sin() + 0.2 * (TAU * 400.0 * t).sin();
                z += at(14.215e6, t, 0.03 * m);
                // FM: 2.5 kHz deviation at 1 kHz, the CTCSS tone at 300 Hz.
                let dev = 2500.0 * (TAU * 1000.0 * t).cos() + 300.0 * (TAU * 88.5 * t).cos();
                self.fm_phase = (self.fm_phase + (14.225e6 - center + dev) / FS).fract();
                z += Complex32::from_polar(0.02, (TAU * self.fm_phase) as f32);
                if i % 7680 < 4 {
                    z += Complex32::new(0.3, -0.2);
                }
                z
            })
            .collect()
    }
}

/// Every receiver through one window as the HL2's DDC delivers it (630-sample datagrams), with a retune, an LNA step
/// and a stretch of transmitting on the way: each receiver's hash, frame count and last frame's levels. `workers`: the
/// threads the window's work is given to (0: none).
fn run_window(workers: usize) -> BTreeMap<String, String> {
    let (wtx, _wrx) = crossbeam_channel::unbounded();
    let state = State {
        windows: Windows::new(wtx, 0.0),
        views: Default::default(),
        rxs: Default::default(),
        skim: Default::default(),
        scan: Default::default(),
    };
    let mut bank = Bank::with_workers(state, workers);
    let rxs = &mut bank.home().rxs;
    rxs.lna_db = 20.0;
    rxs.level_db = crate::receivers::LEVEL_DBM_REF;
    let notify = Arc::new(tokio::sync::Notify::new());
    let list = receivers();
    let sinks: Vec<Arc<AudioSink>> = list.iter().map(|_| AudioSink::new(notify.clone())).collect();
    for (i, ((_, s), k)) in list.iter().zip(&sinks).enumerate() {
        rxs.set(i as u32 + 1, s.clone(), k.clone());
    }
    bank.home().place(0);
    let info = bank.info();
    let w: Vec<_> = info.iter().filter(|w| w.tuning).collect();
    assert_eq!(w.len(), 1, "one window for every receiver: {info:?}");
    let (index, center) = (w[0].index, w[0].center_hz);
    bank.marker(index);
    let tuned = hl2::proto::tuned_hz(center, 0.0);
    let e = Epoch { ddc: index, epoch: 1, cfg: DdcCfg { r2: 1, bits: 16, enable: true }, tick: MARKER };
    let mut ant = Antenna::new();
    let total = (SECONDS * FS) as usize;
    let mut hashes: Vec<u64> = vec![0xcbf2_9ce4_8422_2325; list.len()];
    let mut counts = vec![0usize; list.len()];
    let mut last: Vec<Option<AudioFrame>> = vec![None; list.len()];
    let mut at = 0usize;
    const CHUNK: usize = 630;
    while at < total {
        let n = CHUNK.min(total - at);
        let x = ant.samples(tuned, at, n);
        bank.iq(&e, at as u64, &x);
        at += n;
        // Things happening: a retune at 1 s, an LNA step at 1.5 s, transmitting from 2.0 to 2.3 s.
        let t = at as f64 / FS;
        let was = (at - n) as f64 / FS;
        if was < 1.0 && t >= 1.0 {
            let mut s = list[0].1.clone();
            s.freq_hz += 300.0;
            bank.home().rxs.set(1, s, sinks[0].clone());
            bank.home().place(0);
        }
        if was < 1.5 && t >= 1.5 {
            bank.home().rxs.lna_db = 26.0;
        }
        if was < 2.0 && t >= 2.0 {
            bank.home().rxs.mute = true;
        }
        if was < 2.3 && t >= 2.3 {
            bank.home().rxs.mute = false;
        }
        if at == total {
            bank.home();
        }
        for (i, k) in sinks.iter().enumerate() {
            for f in k.frames.lock().drain(..) {
                hash_frame(&mut hashes[i], &f);
                counts[i] += 1;
                last[i] = Some(f);
            }
        }
    }
    let mut out = BTreeMap::new();
    for (i, (name, _)) in list.iter().enumerate() {
        let l = last[i].as_ref().expect("frames");
        out.insert(
            name.to_string(),
            format!(
                "{:016x} frames {} rate {} signal {:.4} snr {:.4} carrier {:.2}",
                hashes[i], counts[i], l.rate, l.signal_db, l.snr_db, l.carrier_hz
            ),
        );
    }
    out
}

/// Diversity (HL2 only): radio B's tap and radio A's receiver, two windows on one clock, through the link.
fn run_diversity() -> BTreeMap<String, String> {
    use dsp::diversity::{Settings, Source};
    let mut out = BTreeMap::new();
    for (name, source, mode) in [
        ("div_sum_usb", Source::Diversity, Mode::Usb),
        ("div_stereo_am", Source::Stereo, Mode::Am),
        ("div_a_cwu", Source::A, Mode::Cwu),
    ] {
        let link = DivLink::new();
        const K: u64 = 98_765_432_100;
        *link.coarse_k.lock() = Some(K as f64 + 38_400.0);
        link.clock_ok.store(true, Ordering::Relaxed);
        let (center_a, center_b, slice) = (900e3, 905e3, 909e3);
        let (mut a, mut b) = (Receivers::default(), Receivers::default());
        for r in [&mut a, &mut b] {
            r.lna_db = 20.0;
            r.level_db = crate::receivers::LEVEL_DBM_REF;
        }
        let sink_a = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        let settings = Settings { source, ..Default::default() };
        let s = ReceiverSpec {
            diversity: Some(DivSpec { link: link.clone(), slice_hz: slice, settings, target: None }),
            ..spec(909e3 + if mode == Mode::Am { 0.0 } else { 1000.0 }, mode, 48_000)
        };
        a.set(1, s, sink_a.clone());
        a.set_window(1, Some(0));
        let sink_b = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        *sink_b.iq_tap.lock() = Some(link.clone());
        let edge = crate::SLICE_PB;
        b.set(7, ReceiverSpec { low_hz: -edge, high_hz: edge, ..spec(slice, Mode::Iq, 48_000) }, sink_b);
        b.set_window(7, Some(0));
        let (mut fa, mut fb) = (Forward::new(FS, 30_720, 15_360), Forward::new(FS, 30_720, 15_360));
        let mut seed = 11u64;
        let mut u = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        let mut hist = std::collections::VecDeque::from(vec![Complex32::new(0.0, 0.0); 2]);
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut count = 0;
        let mut n = 0u64;
        for _ in 0..120 {
            let (mut xa, mut xb) = (Vec::with_capacity(15_360), Vec::with_capacity(15_360));
            for _ in 0..15_360 {
                let t = n as f64 / FS;
                let sig = Complex32::new(u(), u()) * 2e-3
                    + Complex32::from_polar(0.01, (TAU * (1000.0 * t).fract()) as f32)
                    + Complex32::from_polar(0.004, (TAU * (-2200.0 * t).fract()) as f32);
                let sh = sig * Complex32::from_polar(1.0, (TAU * (slice * t).fract()) as f32);
                hist.push_back(sh);
                let late = hist.pop_front().unwrap();
                let at = |c: f64| Complex32::from_polar(1.0, (-TAU * (c * t).fract()) as f32);
                xa.push(sh * at(center_a) + Complex32::new(u(), u()) * 3e-4);
                xb.push(late * Complex32::from_polar(0.7, 1.1) * at(center_b) + Complex32::new(u(), u()) * 3e-4);
                n += 1;
            }
            fb.push(&xb, |f| b.block(0, Stream::Raw(&[]), center_b, f, K + 1_000_000 + f.block * 1_536_000));
            fa.push(&xa, |f| a.block(0, Stream::Raw(&[]), center_a, f, 1_000_000 + f.block * 1_536_000));
            for f in sink_a.frames.lock().drain(..) {
                hash_frame(&mut h, &f);
                count += 1;
            }
            if let Some((st, _)) = link.take_state() {
                for v in [st.level_a_db, st.level_b_db, st.level_out_db] {
                    fnv(&mut h, &v.to_bits().to_le_bytes());
                }
            }
        }
        out.insert(name.to_string(), format!("{h:016x} frames {count}"));
    }
    out
}

#[test]
fn the_hl2_receive_path_is_unchanged() {
    dsp::flush_denormals();
    let mut got = run_window(0);
    assert_eq!(got, run_window(3), "the same on worker threads as in line");
    got.extend(run_diversity());
    let text: String = got.iter().map(|(k, v)| format!("{k} {v}\n")).collect();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/golden.txt");
    if std::env::var_os("GOLDEN_WRITE").is_some() {
        std::fs::write(path, &text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(path).expect("golden.txt (GOLDEN_WRITE=1 makes it)");
    let mut bad = Vec::new();
    let want: BTreeMap<&str, &str> = want.lines().filter_map(|l| l.split_once(' ')).collect();
    for (k, v) in &got {
        match want.get(k.as_str()) {
            Some(w) if *w == v => {}
            Some(w) => bad.push(format!("{k}: got {v}, want {w}")),
            None => bad.push(format!("{k}: not in golden.txt")),
        }
    }
    assert!(want.len() == got.len(), "{} cases in golden.txt, {} run", want.len(), got.len());
    assert!(bad.is_empty(), "the HL2 receive path changed:\n{}", bad.join("\n"));
}
