//! An RSPduo's two tuners as a diversity pair, against the real thing (ignored unless asked for: `cargo test -p
//! sdrplay --test diversity_live -- --ignored --nocapture`): both on one window round an AM station (909 kHz
//! unless HL2TRX_DIV_HZ says), fixed gain, the broadcast notches off. Measured: whether their samples carry the same
//! numbers, the phase between them at the carrier (steady, drifting?), the delay between them from the station's
//! sidebands (the strongest few stations), and what a gain step on one and a retune of both do to the phase.
//! Receive only.

use num_complex::Complex32;
use sdrplay::{Agc, Block, Gain, Stream, Window};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const BUCKET: usize = 2000; // 1 ms at 2 MS/s
const N: usize = 4096;

struct Seg {
    name: &'static str,
    /// (time s, phase B against A at the carrier, degrees; B over A, dB)
    pts: Vec<(f64, f64, f64)>,
}

fn carrier(iq: &[Complex32], first: u64, fo: f64, fs: f64) -> Vec<(u64, Complex32)> {
    let mut out = Vec::new();
    let start = first.div_ceil(BUCKET as u64) * BUCKET as u64;
    let mut i = (start - first) as usize;
    while i + BUCKET <= iq.len() {
        let n0 = first + i as u64;
        let mut acc = num_complex::Complex64::new(0.0, 0.0);
        let cyc = (fo / fs * n0 as f64).rem_euclid(1.0);
        let mut ph = num_complex::Complex64::from_polar(1.0, -2.0 * std::f64::consts::PI * cyc);
        let step = num_complex::Complex64::from_polar(1.0, -2.0 * std::f64::consts::PI * fo / fs);
        for z in &iq[i..i + BUCKET] {
            acc += num_complex::Complex64::new(z.re as f64, z.im as f64) * ph;
            ph *= step;
        }
        out.push((n0 / BUCKET as u64, Complex32::new(acc.re as f32, acc.im as f32)));
        i += BUCKET;
    }
    out
}

fn wrap(d: f64) -> f64 {
    let mut d = d % 360.0;
    if d > 180.0 {
        d -= 360.0
    }
    if d < -180.0 {
        d += 360.0
    }
    d
}

#[test]
#[ignore]
fn an_rspduos_tuners_as_a_diversity_pair() {
    let f0: f64 = std::env::var("HL2TRX_DIV_HZ").ok().and_then(|s| s.parse().ok()).unwrap_or(909_000.0);
    let center = 1_200_000.0;
    let devs = sdrplay::devices().unwrap();
    let t1 = devs.iter().find(|d| d.tuner == Some(1)).expect("an RSPduo's tuner 1").clone();
    let g = Gain {
        agc: Agc::Off,
        gr_db: 50,
        lna_state: Some(3),
        notch_broadcast: false,
        notch_am: false,
        notch_dab: false,
        ..Gain::default()
    };
    let w = Window::new(&sdrplay::LOW_IF, center);
    let away = Window::new(&sdrplay::LOW_IF, 1_500_000.0);
    let a = Stream::open(&t1, &w, &g).unwrap();
    let t2 = sdrplay::devices().unwrap().into_iter().find(|d| d.serial == t1.serial && d.tuner == Some(2)).unwrap();
    let b = Stream::open(&t2, &w, &g).unwrap();
    let (ra, rb) = (a.blocks(), b.blocks());
    let fs = w.rate;
    let fo = f0 - center;
    println!(
        "window {:.3} MHz ±{:.0} kHz at {} S/s; {:.0} Hz at {:+.0} Hz off its centre",
        center / 1e6,
        w.usable_hi_hz / 1e3 - center / 1e3,
        fs,
        f0,
        fo
    );

    let t0 = Instant::now();
    let (mut ca, mut cb): (BTreeMap<u64, Complex32>, BTreeMap<u64, Complex32>) = Default::default();
    let mut blocks_a: BTreeMap<u64, Block> = BTreeMap::new();
    let mut blocks_b: BTreeMap<u64, Block> = BTreeMap::new();
    let mut seg_of: Vec<(u64, &'static str)> = Vec::new(); // (first bucket, segment)
    let mut events = vec![
        (2.0, "steady"),
        (8.0, "B's IF gain 50 → 52 dB down"),
        (12.0, "retune away"),
        (13.0, "retune back (1)"),
        (17.0, "retune away"),
        (18.0, "retune back (2)"),
        (22.0, "end"),
    ];
    events.reverse();
    let mut cur: &'static str = "start";
    let (mut gaps_a, mut gaps_b) = (0, 0);
    let (mut next_a, mut next_b) = (None::<u64>, None::<u64>);
    // (each stream's own count to the one the tuners share: its first block's shared number less its first_sample)
    let (mut off_a, mut off_b) = (None::<i64>, None::<i64>);
    let (mut api0_a, mut api0_b) = (None::<u64>, None::<u64>);
    let mut last_bucket = 0u64;
    loop {
        let t = t0.elapsed().as_secs_f64();
        if let Some(&(at, what)) = events.last()
            && t >= at
        {
            events.pop();
            match what {
                "B's IF gain 50 → 52 dB down" => b.set_gain(&Gain { gr_db: 52, ..g.clone() }).unwrap(),
                "retune away" => {
                    a.retune(&away).unwrap();
                    b.retune(&away).unwrap();
                }
                w2 if w2.starts_with("retune back") => {
                    a.retune(&w).unwrap();
                    b.retune(&w).unwrap();
                }
                _ => {}
            }
            if what == "end" {
                break;
            }
            println!("{t:6.2} s  {what}");
            cur = what;
            seg_of.push((last_bucket, what));
        }
        for (rx, cs, bl, next, gaps, off, api0) in [
            (&ra, &mut ca, &mut blocks_a, &mut next_a, &mut gaps_a, &mut off_a, &mut api0_a),
            (&rb, &mut cb, &mut blocks_b, &mut next_b, &mut gaps_b, &mut off_b, &mut api0_b),
        ] {
            while let Ok(mut blk) = rx.try_recv() {
                let o = *off.get_or_insert(blk.shared as i64 - blk.first_sample as i64);
                api0.get_or_insert(blk.shared);
                let own = blk.first_sample;
                blk.first_sample = (own as i64 + o) as u64;
                if blk.shared != blk.first_sample {
                    println!(
                        "  a block's shared number {} where its count says {} (a restart?)",
                        blk.shared, blk.first_sample
                    );
                    *off = Some(blk.shared as i64 - own as i64);
                    blk.first_sample = blk.shared;
                }
                if next.is_some_and(|x| x != blk.first_sample) {
                    *gaps += 1;
                }
                *next = Some(blk.first_sample + blk.iq.len() as u64);
                if (blk.center_hz - center).abs() > 1.0 {
                    continue;
                }
                for (k, z) in carrier(&blk.iq, blk.first_sample, fo, fs) {
                    cs.insert(k, z);
                    last_bucket = last_bucket.max(k);
                }
                if cur == "steady" && t > 4.0 && t < 6.5 {
                    bl.insert(blk.first_sample, blk);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let (sa, sb) = (a.status(), b.status());
    drop(a);
    drop(b);
    println!(
        "A: {} ({}), gain {:.1} dB, ADC {:.1} dBFS, {} overloads, {} gaps here, {} dropped; B: {} ({}), gain {:.1} dB, ADC {:.1} dBFS, {} overloads, {} gaps here, {} dropped",
        sa.mode,
        sa.antenna,
        sa.gain_db,
        sa.adc_level_dbfs,
        sa.overloads,
        gaps_a,
        sa.samples_dropped,
        sb.mode,
        sb.antenna,
        sb.gain_db,
        sb.adc_level_dbfs,
        sb.overloads,
        gaps_b,
        sb.samples_dropped
    );

    // Sample numbers: the blocks' first samples the same on both?
    let fa: Vec<u64> = blocks_a.keys().copied().collect();
    let fb: Vec<u64> = blocks_b.keys().copied().collect();
    let common = fa.iter().filter(|x| blocks_b.contains_key(x)).count();
    println!(
        "Shared numbers: A's first block {:?}, B's {:?}; steady blocks: A {} B {}, starting at the same number {common}; A's first {:?}, B's first {:?}",
        api0_a,
        api0_b,
        fa.len(),
        fb.len(),
        fa.first(),
        fb.first()
    );

    // The carrier's phase, B against A, per 100 ms, in each stretch.
    let mut segs: Vec<Seg> = Vec::new();
    let bucket_s = BUCKET as f64 / fs;
    let first_bucket = *ca.keys().next().unwrap();
    for (k, za) in &ca {
        let Some(zb) = cb.get(k) else { continue };
        let name = seg_of.iter().rev().find(|(b0, _)| b0 <= k).map_or("start", |s| s.1);
        if segs.last().is_none_or(|s| s.name != name) {
            segs.push(Seg { name, pts: Vec::new() });
        }
        let t = (*k - first_bucket) as f64 * bucket_s;
        let th = (za * zb.conj()).arg() as f64;
        let db = 20.0 * (zb.norm() / za.norm()).log10() as f64;
        segs.last_mut().unwrap().pts.push((t, th.to_degrees(), db));
    }
    println!(
        "carrier at {:.0} kHz: A {:.1} dBFS",
        f0 / 1e3,
        20.0 * (ca.values().map(|z| z.norm()).sum::<f32>() / ca.len() as f32 / BUCKET as f32).log10()
    );
    let mut prev_end: Option<f64> = None;
    for s in &segs {
        // (the first 300 ms of each stretch left out: the change settling)
        let pts: Vec<_> = s.pts.iter().filter(|p| p.0 >= s.pts[0].0 + 0.3).collect();
        if pts.len() < 50 {
            continue;
        }
        let ref0 = pts[0].1;
        let rel: Vec<f64> = pts.iter().map(|p| wrap(p.1 - ref0)).collect();
        let n = rel.len() as f64;
        let mean_rel = rel.iter().sum::<f64>() / n;
        let mean = wrap(ref0 + mean_rel);
        let sd = (rel.iter().map(|r| (r - mean_rel).powi(2)).sum::<f64>() / n).sqrt();
        let ts: Vec<f64> = pts.iter().map(|p| p.0).collect();
        let tm = ts.iter().sum::<f64>() / n;
        let slope = ts.iter().zip(&rel).map(|(t, r)| (t - tm) * (r - mean_rel)).sum::<f64>()
            / ts.iter().map(|t| (t - tm).powi(2)).sum::<f64>();
        let db = pts.iter().map(|p| p.2).sum::<f64>() / n;
        println!(
            "{:28} {:5.1}–{:5.1} s  phase {:+7.2}° (sd {:.2}°, drift {:+.3}°/s = {:+.5} Hz)  B/A {:+.2} dB{}",
            s.name,
            ts[0],
            ts[ts.len() - 1],
            mean,
            sd,
            slope,
            slope / 360.0,
            db,
            prev_end.map_or(String::new(), |p| format!("  (moved {:+.2}° from the stretch before)", wrap(mean - p)))
        );
        prev_end = Some(mean);
    }

    // The delay between the tuners: the phase across each strong station's sidebands, from the cross-spectrum of the
    // steady stretch's frames (taken from the blocks both have, at the same sample numbers).
    let plan = rustfft::FftPlanner::<f32>::new().plan_fft_forward(N);
    let win: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N as f32).cos()).collect();
    let mut sab = vec![num_complex::Complex64::new(0.0, 0.0); N];
    let mut paa = vec![0f64; N];
    let mut pbb = vec![0f64; N];
    let mut frames = 0;
    let take = |m: &BTreeMap<u64, Block>, at: u64| -> Option<Vec<Complex32>> {
        let mut out = Vec::with_capacity(N);
        let mut n = at;
        while out.len() < N {
            let (f, b) = m.range(..=n).next_back()?;
            let i = (n - f) as usize;
            if i >= b.iq.len() {
                return None;
            }
            let k = (N - out.len()).min(b.iq.len() - i);
            out.extend_from_slice(&b.iq[i..i + k]);
            n += k as u64;
        }
        Some(out)
    };
    for (first, ba) in &blocks_a {
        let len = ba.iq.len();
        let mut i = 0;
        while i + N <= len {
            let Some(bb) = take(&blocks_b, first + i as u64) else {
                i += N;
                continue;
            };
            let mut xa: Vec<Complex32> = ba.iq[i..i + N].iter().zip(&win).map(|(z, w)| z * *w).collect();
            let mut xb: Vec<Complex32> = bb.iter().zip(&win).map(|(z, w)| z * *w).collect();
            plan.process(&mut xa);
            plan.process(&mut xb);
            for k in 0..N {
                let (p, q) = (xa[k], xb[k]);
                sab[k] += num_complex::Complex64::new((p * q.conj()).re as f64, (p * q.conj()).im as f64);
                paa[k] += p.norm_sqr() as f64;
                pbb[k] += q.norm_sqr() as f64;
            }
            frames += 1;
            i += N;
        }
    }
    let bin = fs / N as f64;
    let freq = |k: usize| center + if k < N / 2 { k as f64 } else { k as f64 - N as f64 } * bin;
    // the strongest carriers inside the usable part, 9 kHz apart at least
    let mut ks: Vec<usize> = (0..N).filter(|&k| (freq(k) - center).abs() < 650e3).collect();
    ks.sort_by(|&x, &y| paa[y].total_cmp(&paa[x]));
    let mut picked: Vec<usize> = Vec::new();
    for k in ks {
        if picked.iter().all(|&p| (freq(p) - freq(k)).abs() > 9_000.0) {
            picked.push(k);
        }
        if picked.len() == 6 {
            break;
        }
    }
    println!("cross-spectrum: {frames} frames of {N} ({:.0} Hz bins)", bin);
    for &kc in &picked {
        let phc = sab[kc].arg();
        let (mut sw, mut swx, mut swy, mut swxx, mut swxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for d in -9i64..=9 {
            if d.abs() < 2 {
                continue;
            }
            let k = ((kc as i64 + d).rem_euclid(N as i64)) as usize;
            let mut ph = sab[k].arg() - phc;
            while ph > std::f64::consts::PI {
                ph -= 2.0 * std::f64::consts::PI;
            }
            while ph < -std::f64::consts::PI {
                ph += 2.0 * std::f64::consts::PI;
            }
            let x = d as f64 * bin;
            let wgt = sab[k].norm();
            sw += wgt;
            swx += wgt * x;
            swy += wgt * ph;
            swxx += wgt * x * x;
            swxy += wgt * x * ph;
        }
        let slope = (sw * swxy - swx * swy) / (sw * swxx - swx * swx); // rad per Hz
        let tau = -slope / (2.0 * std::f64::consts::PI); // s: B later than A when positive
        let coh = sab[kc].norm() / (paa[kc] * pbb[kc]).sqrt().max(1e-30);
        println!(
            "  {:7.1} kHz  {:+6.1} dB  phase B·A {:+7.2}°  coherence {:.3}  delay B after A {:+.4} samples ({:+.1} ns)",
            freq(kc) / 1e3,
            10.0 * (paa[kc] / frames as f64).log10(),
            (-phc).to_degrees(),
            coh,
            tau * fs,
            tau * 1e9
        );
    }
}

/// Each of an RSPduo's inputs alone at 909 kHz (single-tuner mode): its ADC level and the carrier's, to see which
/// inputs have an antenna.
#[test]
#[ignore]
fn each_rspduo_input_alone() {
    let f0 = 909_000.0;
    let center = 1_200_000.0;
    let w = Window::new(&sdrplay::LOW_IF, center);
    for (tuner, antenna) in [(1u8, Some(sdrplay::Antenna::A)), (1, Some(sdrplay::Antenna::HiZ)), (2, None)] {
        let d = sdrplay::devices().unwrap().into_iter().find(|d| d.tuner == Some(tuner)).unwrap();
        let g = Gain {
            agc: Agc::Off,
            gr_db: 50,
            lna_state: Some(3),
            antenna,
            notch_broadcast: false,
            notch_am: false,
            notch_dab: false,
            ..Gain::default()
        };
        let s = match Stream::open(&d, &w, &g) {
            Ok(s) => s,
            Err(e) => {
                println!("tuner {tuner} {antenna:?}: {e}");
                continue;
            }
        };
        let rx = s.blocks();
        let t0 = Instant::now();
        let mut acc = num_complex::Complex64::new(0.0, 0.0);
        let (mut n, mut pw) = (0u64, 0f64);
        let mut carr = Vec::new();
        while t0.elapsed() < Duration::from_millis(2500) {
            let Ok(b) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
            if t0.elapsed() < Duration::from_millis(700) {
                continue;
            }
            for (_, z) in carrier(&b.iq, b.first_sample, f0 - center, w.rate) {
                carr.push(z.norm() as f64 / BUCKET as f64);
            }
            for z in &b.iq {
                pw += z.norm_sqr() as f64;
                acc += num_complex::Complex64::new(z.re as f64, z.im as f64);
            }
            n += b.iq.len() as u64;
        }
        let st = s.status();
        let c = carr.iter().sum::<f64>() / carr.len().max(1) as f64;
        println!(
            "tuner {tuner} {:8}: ADC {:6.1} dBFS, 909 kHz carrier {:6.1} dBFS, gain {:.1} dB, mode {}",
            st.antenna,
            10.0 * (pw / n.max(1) as f64).log10(),
            20.0 * c.log10(),
            st.gain_db,
            st.mode
        );
        drop(s);
        std::thread::sleep(Duration::from_millis(500));
    }
}
