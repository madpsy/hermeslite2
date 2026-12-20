//! The diversity receiver's tests: the ports against the originals, then the whole on made-up radios.

use super::fdc::{Emitted, Fdc, Path};
use super::interp::{HALF, Interp, TAPS};
use super::original;
use super::rig::*;
use super::select::{Rules, Selector};
use super::*;
use num_complex::{Complex32 as C32, Complex64 as C64};
use std::collections::VecDeque;

fn rms(v: &[C32]) -> f64 {
    (v.iter().map(|x| x.norm_sqr() as f64).sum::<f64>() / v.len().max(1) as f64).sqrt()
}

/// Runs a rig through a Diversity for `secs`, keeping every block out with the A sample each first output is.
fn run(rig: &Rig, d: &mut Diversity, f: &mut Feeder, secs: f64) -> Vec<(i64, Out)> {
    let mut v = Vec::new();
    f.run(rig, d, secs, |_, o, first| v.push((first, o.clone())));
    v
}

/// The outputs (a, b, y) of the blocks whose first sample is at or after `from` seconds, joined.
fn joined(outs: &[(i64, Out)], from: f64) -> (Vec<C32>, Vec<C32>, Vec<C32>) {
    let (mut a, mut b, mut y) = (Vec::new(), Vec::new(), Vec::new());
    for (first, o) in outs {
        if *first as f64 >= from * FS {
            a.extend_from_slice(&o.a);
            b.extend_from_slice(&o.b);
            y.extend_from_slice(&o.y);
        }
    }
    (a, b, y)
}

fn db(p: f64) -> f64 {
    10.0 * p.max(1e-30).log10()
}

// ---------------------------------------------------------------------------------------------------------------------
// the interpolator

/// Flat to 0.42 fs: the fractional delay's error under −60 dB at every fraction, exact at a whole sample.
#[test]
fn interpolator_is_flat_and_exact() {
    let mut worst: f64 = 0.0;
    for &frac in &[0.0, 0.013, 0.1, 0.25, 0.37, 0.5, 0.731, 0.99] {
        let h = Interp::taps(frac);
        let mut f = 0.0;
        while f <= 0.42 {
            // y = Σ h_j x[i − 15 + j] for x = e^{j2πfn}, against e^{j2πf(i + frac)}
            let mut v = C64::new(0.0, 0.0);
            for (j, &hj) in h.iter().enumerate() {
                v += C64::from_polar(hj, TAU * f * (j as f64 - (HALF as f64 - 1.0) - frac));
            }
            worst = worst.max((v - 1.0).norm());
            f += 0.0025;
        }
    }
    eprintln!("interpolator: worst error to 0.42 fs {:.1} dB", 20.0 * worst.log10());
    assert!(worst < 1e-3, "error {:.1} dB", 20.0 * worst.log10());
    // exactly the sample at a whole one (and through the f32 path)
    let mut it = Interp::new();
    it.set(0.0);
    let x: Vec<C32> = (0..TAPS).map(|i| C32::new(i as f32 * 0.37 - 1.1, 0.5 - i as f32 * 0.011)).collect();
    assert_eq!(it.apply(&x), x[HALF - 1]);
}

/// The interpolator against the original's 4096-phase table: the same taps at its phases.
#[test]
fn interpolator_matches_the_original() {
    let orig = original::Interp::new();
    let buf: VecDeque<C32> =
        (0..200).map(|k| C32::from_polar(1.0, k as f32 * 0.7) * (1.0 + 0.3 * (k as f32 * 0.05).sin())).collect();
    let v: Vec<C32> = buf.iter().copied().collect();
    let mut it = Interp::new();
    let mut worst = 0f32;
    for p in [0usize, 1, 77, 1024, 2048, 3001, 4095] {
        let frac = p as f64 / 4096.0;
        it.set(frac);
        for i in 40..150 {
            let want = orig.at(&buf, 0, i as f64 + frac).unwrap();
            let got = it.apply(&v[i - (HALF - 1)..]);
            worst = worst.max((want - got).norm());
        }
    }
    assert!(worst < 2e-6, "differs from the original by {worst}");
}

// ---------------------------------------------------------------------------------------------------------------------
// the ports against the originals

fn noise_pair(seed: u64, len: usize) -> (Vec<C32>, Vec<C32>) {
    let mut r = Rng::new(seed);
    let a: Vec<C32> = (0..len)
        .map(|_| {
            let z = r.cgauss(1.0);
            C32::new(z.re as f32, z.im as f32)
        })
        .collect();
    let b: Vec<C32> = (0..len)
        .map(|_| {
            let z = r.cgauss(1.0);
            C32::new(z.re as f32, z.im as f32)
        })
        .collect();
    (a, b)
}

/// The analyser's averages and delay against the original's on the same samples.
#[test]
fn analyser_matches_the_original() {
    let rig = Rig::new(Spec { log2n: 17, ..usual() });
    let mut mine = analyser::Analyser::new(4096);
    let mut orig = original::Analyser::new(4096);
    let lambda = 0.8;
    // A, and B lined up by whole samples (37), so the delay left is the fraction
    let len = 100_000;
    let a: Vec<C32> = rig.a[100..100 + len].to_vec();
    let b: Vec<C32> = rig.b[137..137 + len].to_vec();
    let m = vec![0u32; len];
    let mut i = 0;
    while i < len {
        let (used, _) = mine.feed(&a[i..], &b[i..], &a[i..], &m[i..], lambda);
        i += used;
    }
    for k in 0..len {
        orig.push(a[k], b[k], lambda);
    }
    assert_eq!(mine.frames, orig.frames);
    let mut worst: f64 = 0.0;
    for k in 0..4096 {
        let s = orig.saa[k] + orig.sbb[k];
        worst = worst.max((mine.saa[k] - orig.saa[k]).abs() / s);
        worst = worst.max((mine.sbb[k] - orig.sbb[k]).abs() / s);
        worst = worst.max((mine.sab[k] - orig.sab[k]).norm() / s);
    }
    let (dm, sm, cm) = mine.delay(0.4).unwrap();
    let (d0, s0, c0) = orig.delay(0.4).unwrap();
    eprintln!("analyser vs original: spectra within {worst:.1e}; delay {dm:.5} ± {sm:.5} against {d0:.5} ± {s0:.5}");
    // (the frames are transformed in f32 here, f64 there: the quietest bins, 80 dB under the carrier, differ by
    // parts in 10^4 of themselves; the delay comes out the same)
    assert!(worst < 1e-3, "spectra differ by {worst:.2e}");
    assert!((dm - d0).abs() < 1e-3 && (sm - s0).abs() < 1e-3 * s0.max(1e-3) + 1e-4 && (cm - c0).abs() < 0.01);
    let want = rig.spec.delta - 37.0;
    assert!((dm - want).abs() < 3.0 * sm, "the delay {dm} ± {sm} isn't the rig's {want}");
}

/// The combiner filter against the original: the same output for the same settled weights, a flat weight and
/// per-bin ones.
#[test]
fn combiner_matches_the_original() {
    let n = Fdc::size_for(FS);
    assert_eq!(n, 1024);
    assert_eq!(n, original::Fdc::size_for(FS));
    let (a, b) = noise_pair(5, 30_000);
    let bent: Vec<C64> = (0..n)
        .map(|k| {
            let x = if k >= n / 2 { k as f64 - n as f64 } else { k as f64 } / n as f64;
            C64::from_polar(0.7 + 0.5 * x, 1.0 + 6.0 * x * x + 3.0 * x)
        })
        .collect();
    for (ga, w) in [(1.0f32, vec![C64::from_polar(0.8, 0.6); n]), (0.6, bent)] {
        let mut mine = Fdc::new(n);
        mine.set_now(&Path::Gain(ga), &Path::Bins(w.clone()));
        let mut orig = original::Fdc::new(n);
        orig.set_now(ga, &w);
        let mut em = Emitted::default();
        let m = vec![0u32; a.len()];
        mine.push(&a, &b, &m, &mut em);
        let mut want = Vec::new();
        for i in 0..a.len() {
            orig.push(a[i], b[i], &mut |_, _, y| want.push(y));
        }
        assert_eq!(em.y.len(), want.len());
        // (past the start's padding, where this one marks the outputs as A)
        let worst = em.y.iter().zip(&want).skip(n).map(|(x, y)| (x - y).norm()).fold(0f32, f32::max);
        assert!(worst < 1e-5, "differs from the original by {worst}");
        let eff = mine.effective(&w);
        let eff0 = orig.effective(&w);
        let e = eff.iter().zip(&eff0).map(|(x, y)| (x - y).norm()).fold(0.0, f64::max);
        assert!(e < 1e-6, "effective weights differ by {e}");
    }
}

/// The weights (Null and Peak, the one figure and per bin), the floors and the noise against the originals, on the
/// spectra of a band with stations from several directions.
#[test]
fn weights_match_the_original() {
    let rig = Rig::new(Spec { log2n: 17, ..usual() });
    let mut an = analyser::Analyser::new(4096);
    let len = 120_000;
    let a: Vec<C32> = rig.a[100..100 + len].to_vec();
    let b: Vec<C32> = rig.b[137..137 + len].to_vec();
    let m = vec![0u32; len];
    let mut i = 0;
    while i < len {
        i += an.feed(&a[i..], &b[i..], &a[i..], &m[i..], 0.9).0;
    }
    for swap in [false, true] {
        let v = weights::View { an: &an, swap };
        // the original sees the spectra with the roles as the view has them
        let (xx, zz, xz): (Vec<f64>, Vec<f64>, Vec<C64>) =
            (0..4096).map(|i| (v.xx(i), v.zz(i), v.xz(i))).fold((vec![], vec![], vec![]), |mut acc, x| {
                acc.0.push(x.0);
                acc.1.push(x.1);
                acc.2.push(x.2);
                acc
            });
        for (lo, hi) in [(2_700.0, 5_300.0), (-19_000.0, -11_000.0)] {
            let o = original::Spectra { saa: &xx, sbb: &zz, sab: &xz, fdc_n: 1024, fs: FS, lo, hi };
            for peak in [false, true] {
                let (one, wk) = weights::weights_for(&v, 1024, FS, lo, hi, peak).unwrap();
                let (one0, wk0) = o.weights_for(peak).unwrap();
                assert!((one - one0).norm() <= 1e-12 * one0.norm().max(1.0), "{one} against {one0}");
                let e = wk.iter().zip(&wk0).map(|(x, y)| (x - y).norm()).fold(0.0, f64::max);
                assert!(e < 1e-12, "per-bin weights differ by {e}");
            }
            let (fx, fz) = weights::floors(&v);
            let (f0x, f0z) = o.floors();
            assert_eq!((fx, fz), (f0x, f0z));
            let (nx, nz, nxz) = weights::noise_cov(&v);
            let (n0x, n0z, n0xz) = o.noise_cov();
            assert!(
                (nx - n0x).abs() <= 1e-12 * n0x
                    && (nz - n0z).abs() <= 1e-12 * n0z
                    && (nxz - n0xz).norm() <= 1e-12 * n0x.max(n0z)
            );
        }
        for i in [0usize, 1, 2, 3, 2047, 2048, 2049, 4095] {
            let o = original::Spectra { saa: &xx, sbb: &zz, sab: &xz, fdc_n: 1024, fs: FS, lo: 0.0, hi: 1.0 };
            assert_eq!(weights::cbin(4096, 1024, i), o.cbin(i));
        }
    }
}

/// The maximum-SNR weight in the three cases: each receiver's own noise (maximal-ratio: B ten times noisier counts a
/// tenth), noise shared on one antenna (the cleaner one alone, nearly), an interferer reaching the antennas
/// differently from the signal (steered away from).
#[test]
fn max_snr_weights_in_the_three_cases() {
    let out_snr = |w: C64, s: f64, h: C64, na: f64, nb: f64, nab: C64| -> f64 {
        let g = C64::new(1.0, 0.0) + w * h;
        let sig = s * g.norm_sqr();
        let noise = na + w.norm_sqr() * nb + 2.0 * (w * nab.conj()).re;
        10.0 * (sig / noise).log10()
    };
    let cov = |s: f64, h: C64, na: f64, nb: f64, nab: C64| (s + na, s * h.norm_sqr() + nb, h.conj() * s + nab);
    let h = C64::from_polar(1.0, 0.7);
    let (na, nb, nab) = (1.0, 10.0, C64::new(0.0, 0.0));
    let (aa, bb, ab) = cov(100.0, h, na, nb, nab);
    let w = weights::max_snr_of(aa, bb, ab, na, nb, nab).unwrap().0;
    assert_eq!(Some((w, 0.0).0), original::Spectra::max_snr_of(aa, bb, ab, na, nb, nab).map(|x| x.0));
    let sy = out_snr(w, 100.0, h, na, nb, nab);
    assert!((20.0 - 0.01..20.5).contains(&sy), "own noises: {sy:.2} dB");
    let common = 10.0;
    let (na, nb, nab) = (common + 0.1, common + 1.0, h.conj() * common);
    let (aa, bb, ab) = cov(1000.0, h, na, nb, nab);
    let w = weights::max_snr_of(aa, bb, ab, na, nb, nab).unwrap().0;
    let sy = out_snr(w, 1000.0, h, na, nb, nab);
    let (sa, sb) = (10.0 * (1000.0 / na).log10(), 10.0 * (1000.0 * h.norm_sqr() / nb).log10());
    assert!(sy >= sa.max(sb) - 0.05, "worse than the better one: {sy:.2} against {:.2}", sa.max(sb));
    let gi = C64::from_polar(1.0, -2.0);
    let (na, nb, nab) = (101.0, 101.0, gi.conj() * 100.0);
    let (aa, bb, ab) = cov(10.0, h, na, nb, nab);
    let w = weights::max_snr_of(aa, bb, ab, na, nb, nab).unwrap().0;
    assert!(out_snr(w, 10.0, h, na, nb, nab) > 5.0);
}

// ---------------------------------------------------------------------------------------------------------------------
// lining up

/// From a coarse K off by up to 1 ms (and 20 ms, past the near search), K is found to within 16 ticks (0.01 sample),
/// for several whole-and-fractional offsets.
#[test]
fn acquisition_finds_k() {
    for (delta, err_ms, secs) in
        [(37.3127, 0.9, 8.0), (-12.61, -1.0, 8.0), (0.0, 0.3, 8.0), (250.5, 20.0, 14.0), (3.9, -20.0, 14.0)]
    {
        let rig = Rig::new(Spec { delta, ..usual() });
        let mut d = diversity(&rig, err_ms * 1e-3);
        d.set_band(3_000.0, 5_000.0);
        let mut f = Feeder::new();
        let mut at = None;
        f.run(&rig, &mut d, secs, |d, _, first| {
            if at.is_none() && d.state().align == AlignState::Aligned {
                at = Some(first as f64 / FS);
            }
        });
        let s = d.state();
        let err = s.k_ticks - rig.k;
        eprintln!(
            "δ {delta:+.4}, coarse {err_ms:+.1} ms: aligned at {:.1} s, K error {err:+.2} ticks ({:+.4} samples), sd {:.3} µs",
            at.unwrap_or(f64::NAN),
            err / TPS,
            s.sd_us
        );
        for l in d.take_log() {
            eprintln!("  {l}");
        }
        assert_eq!(s.align, AlignState::Aligned, "not lined up");
        assert!(err.abs() < 16.0, "K off by {err:.1} ticks");
    }
}

/// With only an AM station both hear, and with only band noise both hear.
#[test]
fn acquisition_with_am_alone_and_noise_alone() {
    let am = Spec {
        stations: vec![Station::am(6_000.0, 1e-2, Resp::flat(1.0, 0.0), Resp { tilt_db: 1.0, ..Resp::flat(0.8, 1.3) })],
        ..Spec::default()
    };
    let noise = Spec {
        stations: vec![Station::noise(
            0.0,
            40_000.0,
            1e-4,
            Resp::flat(1.0, 0.0),
            Resp { bend: 0.3, ..Resp::flat(1.2, -0.4) },
        )],
        ..Spec::default()
    };
    for (name, spec) in [("AM alone", am), ("band noise alone", noise)] {
        let rig = Rig::new(Spec { delta: -71.645, ..spec });
        let mut d = diversity(&rig, 0.7e-3);
        d.set_band(3_000.0, 5_000.0);
        let mut f = Feeder::new();
        run(&rig, &mut d, &mut f, 9.0);
        let s = d.state();
        let err = s.k_ticks - rig.k;
        eprintln!("{name}: {:?}, K error {err:+.2} ticks, lock {:?}", s.align, s.lock);
        for l in d.take_log() {
            eprintln!("  {l}");
        }
        assert_eq!(s.align, AlignState::Aligned, "{name}: not lined up");
        assert!(err.abs() < 16.0, "{name}: K off by {err:.1} ticks");
    }
}

/// A rig run through a Diversity with these settings and passband, from a coarse K 0.6 ms off.
fn scenario(spec: Spec, s: &Settings, band: (f64, f64), secs: f64) -> (Rig, Diversity, Feeder, Vec<(i64, Out)>) {
    let rig = Rig::new(spec);
    let mut d = diversity(&rig, 0.6e-3);
    d.set(s);
    d.set_band(band.0, band.1);
    let mut f = Feeder::new();
    let outs = run(&rig, &mut d, &mut f, secs);
    (rig, d, f, outs)
}

fn print_log(d: &mut Diversity) {
    for l in d.take_log() {
        eprintln!("  {l}");
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// holding, and the lock

/// One radio's RF gain hunting as an AGC does on a busy band (a dB up every 2 s, four times, then 3 dB down), each
/// step moving its phase a little (+8° up, −32° down: each under what the check takes for a break by itself), the
/// radio applying each about 60 ms after its engine set it. Unreported, the steps add up to a turn (0.01 Hz) and the
/// check says they aren't on one clock; reported, the frames over each step are left out, the clock check holds
/// locked throughout, and each step's jump is measured.
#[test]
fn rf_gain_steps_are_not_a_turning_phase() {
    for report in [false, true] {
        let rig = Rig::new(usual());
        let mut d = diversity(&rig, 0.5e-3);
        d.set_band(3_000.0, 5_000.0);
        let mut f = Feeder::new();
        let blk_s = f.blk as f64 / FS;
        let mut gain = 40.0f32;
        let mut pending: Option<(usize, f64)> = None; // (block it shows in, the phase step)
        let mut applied = Vec::new();
        let mut not_locked = false;
        let mut locked_at = None;
        let blocks = (40.0 / blk_s) as usize;
        let (mut next, mut step_no) = (4.0, 0);
        for b in 0..blocks {
            let t = b as f64 * blk_s;
            // every 2 s from 4 s on: four rises, then a drop
            if t >= next {
                next += 2.0;
                let up = step_no % 5 != 4;
                step_no += 1;
                let (to, jump) = if up { (gain + 1.0, 8f64.to_radians()) } else { (gain - 4.0, -32f64.to_radians()) };
                if report {
                    let tick = rig.a0 + (f.i as f64 * TPS) as u64;
                    d.gain_step('A', tick, gain, to);
                }
                gain = to;
                pending = Some((b + 3, jump));
            }
            if let Some((at, j)) = pending
                && b == at
            {
                f.a_rot += j;
                applied.push(j.to_degrees());
                pending = None;
            }
            f.step(&rig, &mut d, false);
            let s = d.state();
            if locked_at.is_none() && s.lock == LockState::Locked {
                locked_at = Some(t);
            }
            not_locked |= s.lock == LockState::NotLocked;
        }
        let s = d.state();
        let log = d.take_log();
        let jumps: Vec<f64> = d.step_jumps.iter().copied().collect();
        eprintln!(
            "gain hunting, reported {report}: {} steps, lock {:?} (ever not locked: {not_locked}), turn {:+.5} Hz; jumps measured {:?}",
            applied.len(),
            s.lock,
            s.turn_hz,
            jumps.iter().map(|j| format!("{j:+.1}")).collect::<Vec<_>>()
        );
        assert!(applied.len() >= 15, "{} steps", applied.len());
        if !report {
            assert!(
                not_locked,
                "the steps unreported should read as a turn (this is the fault): turn {:+.5}",
                s.turn_hz
            );
            continue;
        }
        assert!(!not_locked, "not on one clock with every gain step reported: turn {:+.5} Hz", s.turn_hz);
        assert_eq!(s.lock, LockState::Locked);
        assert!(s.turn_hz.abs() < 0.002, "turn {:+.5} Hz", s.turn_hz);
        assert!(d.gain_steps as usize >= applied.len());
        // each step's jump as applied (the last ten measured; the first ones after locking)
        assert!(jumps.len() >= 8, "{jumps:?}");
        let tail = &applied[applied.len() - jumps.len()..];
        for (m, a) in jumps.iter().zip(tail) {
            assert!((m - a).abs() < 3.0, "measured {m:+.1}° for {a:+.1}°: {jumps:?} vs {tail:?}");
        }
        assert!(log.iter().any(|l| l.contains("A's RF gain") && l.contains("its phase moved +8.0°")), "{log:?}");
    }
}

/// On one clock K stays where it was found over a long run (past the rig's 21.8 s, round again), and the lock says so.
#[test]
fn k_holds_on_one_clock() {
    let rig = Rig::new(usual());
    let mut d = diversity(&rig, 0.8e-3);
    d.set_band(3_000.0, 5_000.0);
    let mut f = Feeder::new();
    let mut worst: f64 = 0.0;
    let mut locked_at = None;
    f.run(&rig, &mut d, 40.0, |d, _, first| {
        let s = d.state();
        if s.align == AlignState::Aligned {
            worst = worst.max((s.k_ticks - rig.k).abs());
        }
        if locked_at.is_none() && s.lock == LockState::Locked {
            locked_at = Some(first as f64 / FS);
        }
    });
    let s = d.state();
    eprintln!(
        "40 s on one clock: K within {worst:.2} ticks of the truth throughout; locked at {:.1} s; turn {:+.5} Hz, scatter {:.2}°",
        locked_at.unwrap_or(f64::NAN),
        s.turn_hz,
        s.scatter_deg
    );
    let log = d.take_log();
    log.iter().for_each(|l| eprintln!("  {l}"));
    assert!(worst < 16.0, "K strayed {worst:.1} ticks");
    assert_eq!(log.iter().filter(|l| l.contains("lined A and B up")).count(), 1);
    assert!(!log.iter().any(|l| l.contains("afresh")));
    assert_eq!(s.lock, LockState::Locked);
    assert!(locked_at.unwrap() < 10.0);
}

/// Not on one clock: B's mixer 0.01 Hz (and 1 Hz) off A's. Not locked within ten seconds, with the turn measured;
/// nothing combined meanwhile.
#[test]
fn a_turning_phase_is_not_locked() {
    for f_off in [0.01, 1.0, -0.3] {
        let rig = Rig::new(Spec { f_off, ..usual() });
        let mut d = diversity(&rig, 0.5e-3);
        d.set_band(3_000.0, 5_000.0);
        let mut f = Feeder::new();
        let mut at = None;
        let mut combined = false;
        f.run(&rig, &mut d, 12.0, |d, o, first| {
            let s = d.state();
            if at.is_none() && s.lock == LockState::NotLocked {
                at = Some(first as f64 / FS);
            }
            combined |= s.combining || o.y != o.a;
        });
        let s = d.state();
        eprintln!(
            "B {f_off:+} Hz off: not locked at {:.1} s, turn {:+.5} Hz (scatter {:.2}°), {:?}",
            at.unwrap_or(f64::NAN),
            s.turn_hz,
            s.scatter_deg,
            s.align
        );
        assert_eq!(s.lock, LockState::NotLocked);
        assert!(at.unwrap() <= 10.0, "took {:.1} s", at.unwrap());
        assert!((s.turn_hz - f_off).abs() < 0.05 * f_off.abs(), "turn {} for {f_off}", s.turn_hz);
        assert!(!combined, "combined while not locked");
    }
}

/// A retune turns the phase between A and B at a stroke: not taken for a turning phase.
#[test]
fn a_retune_is_not_a_lost_lock() {
    let rig = Rig::new(usual());
    let mut d = diversity(&rig, 0.5e-3);
    d.set_band(3_000.0, 5_000.0);
    let mut f = Feeder::new();
    let jump_at = (8.0 * FS) as usize;
    f.b_phase = Some((jump_at + rig.spec.delta as usize, 1.7));
    let mut worst = LockState::Checking;
    let mut retuned = false;
    for _ in 0..(18.0 * FS / f.blk as f64) as usize {
        if !retuned && f.i >= jump_at {
            d.retuned();
            retuned = true;
        }
        f.step(&rig, &mut d, false);
        let l = d.state().lock;
        if l == LockState::NotLocked {
            worst = l;
        }
    }
    let s = d.state();
    eprintln!("retuned at 8 s (B's phase +1.7 rad): lock {:?} at the end, turn {:+.5} Hz", s.lock, s.turn_hz);
    assert_ne!(worst, LockState::NotLocked);
    assert_eq!(s.lock, LockState::Locked);
}

// ---------------------------------------------------------------------------------------------------------------------
// Null and Peak

/// A band where an interferer 7 kHz wide reaches A and B through responses that differ across it, each radio's own
/// noise 50 dB under it, a local AM station elsewhere; `bend` bends the responses' phase across it.
fn interferer(bend: f64) -> Spec {
    let ip = 1e-3;
    let noise = ip / 7_000.0 * FS * 1e-5;
    Spec {
        stations: vec![
            Station::am(-15_000.0, 1e-2, Resp::flat(1.0, 0.0), Resp { tilt_db: 1.0, ..Resp::flat(0.8, 1.3) }),
            Station::noise(
                6_000.0,
                7_000.0,
                ip,
                Resp { tilt_db: 3.0, bend: bend * 0.5, ripple: 0.05, ..Resp::flat(1.0, 0.0) },
                Resp { tilt_db: -2.0, bend: -bend * 0.4, ..Resp::flat(0.6, 2.2) },
            ),
        ],
        noise_a: noise,
        noise_b: noise,
        ..Spec::default()
    }
}

/// What is heard against A in 200 Hz steps across a band (dB).
fn depth_profile(a: &[C32], y: &[C32], lo: f64, hi: f64) -> Vec<f64> {
    let mut v = Vec::new();
    let mut f = lo;
    while f + 200.0 <= hi + 1.0 {
        v.push(db(band_power(y, f, f + 200.0) / band_power(a, f, f + 200.0)));
        f += 200.0;
    }
    v
}

/// Null of a common interferer through responses that differ across the passband, the radios' own noise 50 dB down:
/// what is heard at least 40 dB under A everywhere in it; per-bin weights well beyond the one weight.
#[test]
fn null_holds_across_the_passband() {
    for avg in [0.2, 1.0] {
        let s = Settings { auto: Auto::Null, averaging_s: avg, ..Settings::default() };
        let (_, mut d, _, outs) = scenario(interferer(1.0), &s, (2_800.0, 9_200.0), 15.0);
        let st = d.state();
        let (a, b, y) = joined(&outs, 10.0);
        let per_bin = depth_profile(&a, &y, 2_800.0, 9_200.0);
        // one weight: Null's figure for the passband
        let w1 = st.null_point.unwrap();
        let w1f = C32::new(w1.re as f32, w1.im as f32);
        let y1: Vec<C32> = a.iter().zip(&b).map(|(a, b)| a + w1f * b).collect();
        let single = depth_profile(&a, &y1, 2_800.0, 9_200.0);
        let worst = |v: &[f64]| v.iter().copied().fold(f64::MIN, f64::max);
        let mut med = per_bin.clone();
        med.sort_by(f64::total_cmp);
        eprintln!(
            "Null, averaging {avg} s: per-bin worst {:.1} dB, median {:.1} dB (meters {:.1} dB); one weight worst {:.1} dB",
            worst(&per_bin),
            med[med.len() / 2],
            st.level_out_db - st.level_a_db,
            worst(&single)
        );
        print_log(&mut d);
        assert!(st.combining);
        assert!(worst(&per_bin) < -40.0, "per-bin null only {:.1} dB at its worst", worst(&per_bin));
        assert!(worst(&single) > worst(&per_bin) + 10.0, "one weight did as well?");
    }
}

/// A null set once (no automatic weight) holds across an RF gain step that moves A's phase 8°: the measured jump turns
/// the weight with it. Unreported, the same step leaves the null 8° out (no deeper than about −17 dB).
#[test]
fn a_null_holds_across_a_gain_step() {
    let mut depth = Vec::new();
    for report in [false, true] {
        let s = Settings { auto: Auto::Off, ..Settings::default() };
        let (rig, mut d, mut f, _) = scenario(interferer(1.0), &s, (2_800.0, 9_200.0), 9.0);
        d.null_now();
        run(&rig, &mut d, &mut f, 2.0);
        if report {
            let tick = rig.a0 + (f.i as f64 * TPS) as u64;
            d.gain_step('A', tick, 40.0, 41.0);
        }
        let three = 3.0 * f.blk as f64 / FS;
        run(&rig, &mut d, &mut f, three);
        f.a_rot += 8f64.to_radians();
        let outs = run(&rig, &mut d, &mut f, 4.0);
        let (a, _, y) = joined(&outs, 13.0);
        let mut per_bin = depth_profile(&a, &y, 2_800.0, 9_200.0);
        per_bin.sort_by(f64::total_cmp);
        let med = per_bin[per_bin.len() / 2];
        eprintln!("a null across an 8° gain step, reported {report}: median depth {med:.1} dB");
        print_log(&mut d);
        depth.push(med);
    }
    assert!(depth[0] > -25.0, "unreported, the step should spoil the null: {:.1} dB", depth[0]);
    assert!(depth[1] < -35.0, "reported, the null should hold: {:.1} dB", depth[1]);
}

/// The SNRs in a passband, measured exactly: the combiner's weights as Peak left them, run on the signal alone and on
/// the noise alone (lined up): (A, B, what is heard), dB.
fn true_snrs(rig: &Rig, d: &Diversity, lo: f64, hi: f64) -> (f64, f64, f64) {
    let (g, w) = d.combiner_weights();
    let n = d.fdc.n;
    let len = 300_000;
    let through = |a: &[C32], b: &[C32]| -> Vec<C32> {
        let mut f = Fdc::new(n);
        f.set_now(&Path::Gain(g), &Path::Bins(w.clone()));
        let mut em = Emitted::default();
        f.push(&a[..len], &b[..len], &vec![0u32; len], &mut em);
        em.y.split_off(n)
    };
    let ys = through(&rig.a_sig, &rig.b_lined);
    let yn = through(&rig.a_noise, &rig.b_noise);
    let p = |x: &[C32]| band_power(x, lo, hi);
    let sa = db(p(&rig.a_sig[..len]) / p(&rig.a_noise[..len]));
    let sb = db(p(&rig.b_lined[..len]) / p(&rig.b_noise[..len]));
    (sa, sb, db(p(&ys) / p(&yn)))
}

/// A signal 3 kHz wide both receivers hear, each with its own noise; a local AM station elsewhere.
fn peak_band(noise_a: f64, noise_b: f64) -> Spec {
    Spec {
        stations: vec![
            Station::am(-15_000.0, 1e-3, Resp::flat(1.0, 0.0), Resp { tilt_db: 1.0, ..Resp::flat(0.8, 1.3) }),
            Station::noise(
                5_000.0,
                3_000.0,
                6.25e-7,
                Resp::flat(1.0, 0.0),
                Resp { tilt_db: 1.0, ..Resp::flat(1.0, 1.1) },
            ),
        ],
        noise_a,
        noise_b,
        gain_b: 1.0,
        ..Spec::default()
    }
}

/// Peak (maximal-ratio, kept adjusting: the default): equal SNRs give 3 dB more; one ten times noisier, never worse
/// than the better alone.
#[test]
fn peak_gains_and_never_loses() {
    for (na, nb, what) in
        [(1e-6, 1e-6, "equal"), (1e-6, 1e-5, "B ten times noisier"), (1e-5, 1e-6, "A ten times noisier")]
    {
        let (rig, d, _, _) = scenario(peak_band(na, nb), &Settings::default(), (3_500.0, 6_500.0), 12.0);
        let st = d.state();
        assert!(st.combining, "{what}: not combining");
        let (sa, sb, sy) = true_snrs(&rig, &d, 3_700.0, 6_300.0);
        eprintln!(
            "Peak, {what}: SNR A {sa:.2}, B {sb:.2}, out {sy:.2} dB ({:+.2} on the better); meters A {:.1} B {:.1} out {:.1}",
            sy - sa.max(sb),
            st.snr_a_db,
            st.snr_b_db,
            st.snr_out_db
        );
        if what == "equal" {
            assert!((sy - sa.max(sb) - 3.01).abs() < 0.5, "gain {:.2} dB", sy - sa.max(sb));
        }
        assert!(sy >= sa.max(sb) - 0.5, "{what}: worse than the better one");
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// the weight by hand, the glide, stale, muted

/// A weight set by hand is applied exactly: y = A + w·B′; B′ weighted louder than A, the sum scaled down by as much.
#[test]
fn manual_weight_is_exact() {
    for w in [C64::from_polar(0.6, 0.9), C64::from_polar(2.5, -1.0)] {
        let s = Settings { auto: Auto::Off, manual: Some(w), ..Settings::default() };
        let (_, d, _, outs) = scenario(usual(), &s, (3_000.0, 5_000.0), 12.0);
        assert!(d.state().combining);
        // (the glide to it done)
        let (a, b, y) = joined(&outs, 10.5);
        let g = d.out_scale();
        let st = d.state();
        let bal = 10f64.powf((st.level_b_db - st.level_a_db) / 20.0);
        assert!((g - 1.0 / (w.norm() * bal).max(1.0)).abs() < 0.12 * g, "scale {g:.3}, B′ against A {bal:.3}");
        let wf = C32::new((w.re * g) as f32, (w.im * g) as f32);
        let err = a.iter().zip(&b).zip(&y).map(|((a, b), y)| (y - (a * g as f32 + wf * b)).norm()).fold(0f32, f32::max);
        let rel = err as f64 / rms(&y);
        eprintln!(
            "manual weight {:.2}∠{:.2}: y against (A + wB′)·{g:.2}: {:.1} dB",
            w.norm(),
            w.arg(),
            20.0 * rel.log10()
        );
        assert!(rel < 1e-4, "error {rel:.2e}");
    }
}

/// A new weight glides in: no sample-to-sample step beyond the signals' own (the frames crossfade); the original's
/// stepped glide does step.
#[test]
fn weights_glide_without_clicks() {
    let n = 1024;
    let len = 40_000;
    let a: Vec<C32> = (0..len).map(|i| C32::from_polar(1.0, (TAU * 300.0 * i as f64 / FS) as f32)).collect();
    let b: Vec<C32> = (0..len).map(|i| C32::from_polar(0.8, (TAU * 700.0 * i as f64 / FS + 1.0) as f32)).collect();
    let (w1, w2) = (C64::new(0.3, 0.0), C64::from_polar(0.9, 2.0));
    let mut f = Fdc::new(n);
    f.set_now(&Path::Gain(1.0), &Path::Bins(vec![w1; n]));
    let mut orig = original::Fdc::new(n);
    orig.set_now(1.0, &vec![w1; n]);
    let mut em = Emitted::default();
    let mut y0 = Vec::new();
    let half = len / 2;
    let m = vec![0u32; len];
    f.push(&a[..half], &b[..half], &m[..half], &mut em);
    for i in 0..half {
        orig.push(a[i], b[i], &mut |_, _, y| y0.push(y));
    }
    f.set(&Path::Gain(1.0), &Path::Bins(vec![w2; n]));
    orig.set(1.0, &vec![w2; n]);
    f.push(&a[half..], &b[half..], &m[half..], &mut em);
    for i in half..len {
        orig.push(a[i], b[i], &mut |_, _, y| y0.push(y));
    }
    let step = |v: &[C32]| v.windows(2).skip(n).map(|x| (x[1] - x[0]).norm() as f64).fold(0.0, f64::max);
    let own = |x: &[C32]| x.windows(2).map(|x| (x[1] - x[0]).norm() as f64).fold(0.0, f64::max);
    let bound = own(&a) + w2.norm().max(w1.norm()) * own(&b);
    let (mine, theirs) = (step(&em.y), step(&y0));
    eprintln!("glide: largest step {mine:.4} (the signals' own up to {bound:.4}); stepped glide {theirs:.4}");
    // (the crossfade itself adds |ΔW·B| / 512 a sample at most)
    assert!(mine <= bound * 1.01 + 0.01, "a click: {mine:.4}");
    assert!(theirs > bound * 1.5);
}

/// A weight set once goes stale on a retune; one kept adjusted follows.
#[test]
fn stale_after_a_retune_unless_kept_adjusted() {
    let s = Settings { auto: Auto::Off, ..Settings::default() };
    let (rig, mut d, mut f, _) = scenario(usual(), &s, (3_000.0, 5_000.0), 9.0);
    d.null_now();
    assert!(!d.state().stale);
    d.retuned();
    assert!(d.state().stale);
    run(&rig, &mut d, &mut f, 1.0);
    assert!(d.state().stale, "a weight set once stays stale until pressed again");
    d.null_now();
    assert!(!d.state().stale);
    let s = Settings { auto: Auto::Null, ..Settings::default() };
    let (rig, mut d, mut f, _) = scenario(usual(), &s, (3_000.0, 5_000.0), 9.0);
    let g0 = d.wgen;
    d.retuned();
    assert!(!d.state().stale);
    run(&rig, &mut d, &mut f, 1.0);
    assert!(!d.state().stale && d.wgen > g0, "the weights didn't follow");
}

/// While A transmits: the weights, the averages and the lock watch hold, and A alone comes out (exactly).
#[test]
fn muted_holds_and_gives_a() {
    let (rig, mut d, mut f, _) = scenario(usual(), &Settings::default(), (3_000.0, 5_000.0), 9.0);
    let blocks = (1.0 * FS / f.blk as f64) as usize;
    let mute_from = f.i as i64;
    let mut snap = None;
    let mut outs = Vec::new();
    for k in 0..blocks {
        let first = f.i as i64 - d.delay() as i64;
        let o = f.step(&rig, &mut d, true);
        outs.push((first, o));
        // (past the samples still on their way from before)
        if k == blocks / 3 {
            let s = d.state();
            snap = Some((d.w_target, s.pad, d.an.frames, s.lock, d.lock.turn_hz));
        }
    }
    let mute_to = f.i as i64;
    let s = d.state();
    assert_eq!(snap.unwrap(), (d.w_target, s.pad, d.an.frames, s.lock, d.lock.turn_hz));
    assert!(!s.combining);
    let mut checked = 0;
    for (first, o) in &outs {
        for (k, (y, a)) in o.y.iter().zip(&o.a).enumerate() {
            let src = first + k as i64;
            if src >= mute_from && src < mute_to {
                assert_eq!(y, a);
                checked += 1;
            }
        }
    }
    assert!(checked > 30_000);
    // and after: combining again
    run(&rig, &mut d, &mut f, 1.0);
    assert!(d.state().combining);
}

// ---------------------------------------------------------------------------------------------------------------------
// B late, missing, gaps

/// The samples whose B′ was missing (b exactly zero): y is A there.
fn y_is_a_where_b_missing(outs: &[(i64, Out)]) -> usize {
    let mut n = 0;
    for (_, o) in outs {
        assert_eq!(o.y.len(), o.a.len());
        for ((y, a), b) in o.y.iter().zip(&o.a).zip(&o.b) {
            if *b == C32::new(0.0, 0.0) && *a != C32::new(0.0, 0.0) {
                assert_eq!(y, a);
                n += 1;
            }
        }
    }
    n
}

#[test]
fn b_late_missing_and_gaps() {
    // late: B's samples 300 ms late for a while, then all at once
    let (rig, mut d, mut f, _) = scenario(usual(), &Settings::default(), (3_000.0, 5_000.0), 9.0);
    assert!(d.state().combining);
    let mut outs = Vec::new();
    for k in 0..(4.0 * FS / f.blk as f64) as usize {
        f.b_lag = if (10..25).contains(&k) { 0.3 * FS } else { 0.0 };
        let first = f.i as i64 - d.delay() as i64;
        outs.push((first, f.step(&rig, &mut d, false)));
    }
    let missing = y_is_a_where_b_missing(&outs);
    let s = d.state();
    eprintln!("B late: {missing} samples heard as A, {} blocks counted late", s.b_late);
    assert!(missing > 5_000 && s.b_late > 0);
    assert!(s.combining && outs.last().unwrap().1.y != outs.last().unwrap().1.a, "didn't recover");
    // a gap: 2000 of B's samples never sent
    let (rig, mut d, mut f, _) = scenario(usual(), &Settings::default(), (3_000.0, 5_000.0), 9.0);
    f.skip = Some((f.j + 4_800, 2_000));
    let outs = run(&rig, &mut d, &mut f, 3.0);
    let missing = y_is_a_where_b_missing(&outs);
    let s = d.state();
    eprintln!("B gap: {missing} samples heard as A, gaps {}", s.b_gaps);
    assert_eq!(s.b_gaps, 1);
    assert!(missing >= 2_000);
    assert_eq!(s.align, AlignState::Aligned);
    assert!(s.combining);
    // B stops
    let (rig, mut d, mut f, _) = scenario(usual(), &Settings::default(), (3_000.0, 5_000.0), 9.0);
    f.b_stop = Some(f.j);
    let outs = run(&rig, &mut d, &mut f, 2.0);
    let missing = y_is_a_where_b_missing(&outs);
    assert!(missing > 80_000);
    assert!(outs.iter().all(|(_, o)| o.y.len() == f.blk));
}

// ---------------------------------------------------------------------------------------------------------------------
// the sources

/// Source A is A delayed exactly; B is B′ (close to B's own signal lined up); Stereo gives A, with A and B′ beside it.
#[test]
fn sources_a_b_and_stereo() {
    let s = Settings { source: Source::A, ..Settings::default() };
    let (rig, d, _, outs) = scenario(usual(), &s, (3_000.0, 5_000.0), 6.0);
    let delay = d.delay() as i64;
    assert_eq!(delay, 2880 + 768);
    for (first, o) in &outs {
        assert_eq!(o.tick, rig.a0.wrapping_add((*first as f64 * TPS) as i64 as u64));
        for (k, (y, a)) in o.y.iter().zip(&o.a).enumerate() {
            assert_eq!(y, a);
            let src = first + k as i64;
            if src >= 0 {
                assert_eq!(*a, rig.a[src as usize]);
            }
        }
    }
    // B′ against B's signal lined up (radios without noise of their own)
    for source in [Source::B, Source::Stereo] {
        let quiet = Spec { noise_a: 1e-14, noise_b: 1e-14, ..usual() };
        let s = Settings { source, ..Settings::default() };
        let (rig, d, _, outs) = scenario(quiet, &s, (3_000.0, 5_000.0), 8.0);
        assert_eq!(d.state().align, AlignState::Aligned);
        let (mut err, mut pow) = (0.0, 0.0);
        for (first, o) in outs.iter().filter(|x| x.0 as f64 >= 6.0 * FS) {
            for (k, (&y, (&a, &b))) in o.y.iter().zip(o.a.iter().zip(&o.b)).enumerate() {
                assert_eq!(y, if source == Source::B { b } else { a });
                let want = rig.b_lined[(*first + k as i64) as usize];
                err += (b - want).norm_sqr() as f64;
                pow += want.norm_sqr() as f64;
            }
        }
        eprintln!("{source:?}: B′ against B's signal lined up: {:.1} dB", db(err / pow));
        assert!(db(err / pow) < -40.0);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// starting again

/// `restart` finds K again; a jump in B's tick count (its counter started again) is seen and K found anew, with or
/// without the radios' clocks giving the new coarse figure.
#[test]
fn restart_and_counter_jumps() {
    let (rig, mut d, mut f, _) = scenario(usual(), &Settings::default(), (3_000.0, 5_000.0), 7.0);
    assert_eq!(d.state().align, AlignState::Aligned);
    d.restart();
    assert_ne!(d.state().align, AlignState::Aligned);
    run(&rig, &mut d, &mut f, 7.0);
    let s = d.state();
    assert_eq!(s.align, AlignState::Aligned);
    assert!((s.k_ticks - rig.k).abs() < 16.0);
    for tell in [false, true] {
        let (rig, mut d, mut f, _) = scenario(usual(), &Settings::default(), (3_000.0, 5_000.0), 7.0);
        let jump: i64 = -5_000_000_123;
        f.b_jump = Some((f.j + 1000, jump));
        let new_k = rig.k + jump as f64;
        let mut told = false;
        for _ in 0..(9.0 * FS / f.blk as f64) as usize {
            f.step(&rig, &mut d, false);
            if tell && !told && f.j > f.b_jump.unwrap().0 {
                // (the clocks' coarse figure, 0.7 ms off)
                d.set_coarse(new_k + 0.7e-3 * FS * TPS);
                told = true;
            }
        }
        let s = d.state();
        let log = d.take_log();
        eprintln!("B's count jumped (coarse told: {tell}): K error {:+.2} ticks", s.k_ticks - new_k);
        log.iter().for_each(|l| eprintln!("  {l}"));
        assert!(log.iter().any(|l| l.contains("jumped")));
        assert_eq!(s.align, AlignState::Aligned);
        assert!((s.k_ticks - new_k).abs() < 16.0);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// the pad

/// `Pad::level` for a flat weight matches the power measured in what is heard.
#[test]
fn pad_level_matches_the_output() {
    let w = C64::from_polar(0.5, 0.4);
    let s = Settings { auto: Auto::Off, manual: Some(w), averaging_s: 1.0, ..Settings::default() };
    let (_, d, _, outs) = scenario(usual(), &s, (3_000.0, 5_000.0), 12.0);
    let st = d.state();
    let (_, _, y) = joined(&outs, 9.0);
    let measured = band_power(&y, 3_000.0, 5_000.0);
    let said = st.pad.level(w);
    eprintln!("pad: level {:.2} dB, measured {:.2} dB, meters {:.2} dB", db(said), db(measured), st.level_out_db);
    assert!((db(said) - db(measured)).abs() < 0.3);
    assert!((st.level_out_db - db(said)).abs() < 0.01);
    assert!((st.pad.heard(w) - said).abs() < 1e-12 * said);
}

// ---------------------------------------------------------------------------------------------------------------------
// Select

const DT: f64 = 2048.0 / FS;

/// Feeds the rules SNRs from `snr(t)` (A's, B's) every frame until `until` (s), the clock `t` carried on: the switch
/// times.
fn rules_run(sel: &mut Selector, rules: &Rules, t: &mut f64, until: f64, snr: &dyn Fn(f64) -> (f64, f64)) -> Vec<f64> {
    let mut v = Vec::new();
    while *t + DT <= until + 1e-9 {
        *t += DT;
        let t = *t;
        let (a, b) = snr(t);
        if sel.decide(a, b, DT, rules, t) {
            v.push(t);
        }
    }
    v
}

/// The rules against flapping, each on its own: a lead under the margin never switches; one over it must last the
/// hold time; no switch within the dwell after one; a dropout switches at once; fades alternating every half second
/// switch at most once a dwell.
#[test]
fn select_rules() {
    let r = Rules { margin_db: 3.0, hold_s: 0.5, dwell_s: 2.0 };
    let mut clk = 0.0;
    // a 2 dB lead, for ever
    let mut s = Selector::default();
    assert!(rules_run(&mut s, &r, &mut clk, 30.0, &|_| (10.0, 12.0)).is_empty());
    // 4 dB for 0.3 s: no; for 0.6 s: yes, once the 0.5 s are up
    let mut s = Selector::default();
    clk = 0.0;
    assert!(
        rules_run(&mut s, &r, &mut clk, 5.0, &|t| (10.0, if (1.0..1.3).contains(&t) { 14.0 } else { 10.0 })).is_empty()
    );
    let mut s = Selector::default();
    clk = 0.0;
    let sw = rules_run(&mut s, &r, &mut clk, 5.0, &|t| (10.0, if (1.0..1.6).contains(&t) { 14.0 } else { 10.0 }));
    assert_eq!(sw.len(), 1);
    assert!((sw[0] - 1.5).abs() < DT + 1e-9, "switched at {}", sw[0]);
    assert!(s.selected_b);
    // a break in the lead starts the hold again
    let mut s = Selector::default();
    clk = 0.0;
    let lead = |t: f64| (1.0..1.4).contains(&t) || (1.45..1.85).contains(&t);
    assert!(rules_run(&mut s, &r, &mut clk, 4.0, &|t| (10.0, if lead(t) { 14.0 } else { 10.0 })).is_empty());
    // a second fade inside the dwell: no; the same after it: yes
    let mut s = Selector::default();
    clk = 0.0;
    let sw = rules_run(&mut s, &r, &mut clk, 2.0, &|t| (10.0, if t > 1.0 { 14.0 } else { 10.0 }));
    assert_eq!(sw.len(), 1);
    let t1 = sw[0];
    let back = rules_run(&mut s, &r, &mut clk, 3.0, &|_| (14.0, 10.0));
    assert!(back.is_empty() && s.selected_b, "switched back within the dwell");
    let back = rules_run(&mut s, &r, &mut clk, 5.0, &|_| (14.0, 10.0));
    assert_eq!(back.len(), 1);
    assert!(back[0] - t1 >= 2.0 - 1e-9);
    // a dropout: at once, dwell or not
    let mut s = Selector::default();
    clk = 0.0;
    rules_run(&mut s, &r, &mut clk, 2.0, &|_| (10.0, 15.0));
    assert!(s.selected_b);
    assert!(s.dropout(clk));
    assert!(!s.selected_b);
    assert!(!s.dropout(clk), "A doesn't drop out");
    // alternating ±4 dB every half second (1 Hz), 60 s: at most once a dwell
    let mut s = Selector::default();
    clk = 0.0;
    let sw = rules_run(&mut s, &r, &mut clk, 60.0, &|t| if (t % 1.0) < 0.5 { (12.0, 8.0) } else { (8.0, 12.0) });
    assert!(sw.windows(2).all(|x| x[1] - x[0] >= 2.0 - 1e-9));
    // (and the same fades lasting past the hold: every one switches, a dwell apart)
    let mut s = Selector::default();
    clk = 0.0;
    let sw = rules_run(&mut s, &r, &mut clk, 60.0, &|t| if (t % 6.0) < 3.0 { (12.0, 8.0) } else { (8.0, 12.0) });
    eprintln!("select rules: 3 s fades over 60 s: {} switches", sw.len());
    assert!(sw.len() >= 15 && sw.windows(2).all(|x| x[1] - x[0] >= 2.0 - 1e-9));
}

/// Select on made-up radios: the better SNR is taken (after the smoothing and the hold), alternating quick fades
/// don't flap it, the crossfade has no step beyond the signals' own, and B dropping out goes to A at once.
#[test]
fn select_follows_snr_without_flapping() {
    let mut spec = usual();
    // (the station listened to as strong at both, and the same noise: the fades decide)
    spec.stations[1] = Station::noise(4_000.0, 2_700.0, 1e-4, Resp::flat(1.0, 0.0), Resp::flat(1.0, -2.1));
    spec.gain_b = 1.0;
    let mut rig = Rig::new(spec);
    // B 8 dB down until 10 s, then A 8 dB down until 16 s; then quick ±4 dB fades every half second
    let lo = 10f64.powf(-8.0 / 20.0);
    let quick = |t: f64, which: f64| if ((t * 2.0).floor() as i64 + which as i64) % 2 == 0 { 1.26 } else { 0.79 };
    rig.fade(
        &|t| {
            if (10.0..16.0).contains(&t) {
                lo
            } else if t >= 16.0 {
                quick(t, 0.0)
            } else {
                1.0
            }
        },
        &|t| {
            if t < 10.0 {
                lo
            } else if t >= 16.0 {
                quick(t, 1.0)
            } else {
                1.0
            }
        },
    );
    let mut d = diversity(&rig, 0.6e-3);
    d.set(&Settings { source: Source::Select, ..Settings::default() });
    d.set_band(2_700.0, 5_300.0);
    let mut f = Feeder::new();
    let mut switch_at = None;
    let mut outs = Vec::new();
    let mut cs = Vec::new();
    for _ in 0..(21.0 * FS / f.blk as f64) as usize {
        let first = f.i as i64 - d.delay() as i64;
        let o = f.step(&rig, &mut d, false);
        if first < (10.0 * FS) as i64 {
            assert!(!d.state().selected_b, "B taken while A was better");
        }
        if switch_at.is_none() && d.state().selected_b {
            switch_at = Some(first as f64 / FS);
        }
        cs.push(d.sel_c);
        outs.push((first, o));
    }
    let s = d.state();
    eprintln!(
        "select: B taken at {:.2} s (its 8 dB lead from 10 s); switches {} by 21 s; SNRs now A {:.1} B {:.1} dB",
        switch_at.unwrap_or(f64::NAN),
        s.switches,
        d.sel.snr_db.0,
        d.sel.snr_db.1
    );
    let t = switch_at.unwrap();
    assert!(t > 10.0 && t < 12.0);
    // 16 s to 21 s of half-second fades: no more than once a dwell (and the 4 dB fades, smoothed, don't lead 3 dB)
    assert!(s.switches <= 1 + 3, "{} switches", s.switches);
    // the crossfade: no step beyond the signals' own and the fade's own share
    let (mut worst, mut bound) = (0.0f64, 0.0f64);
    for (k, (first, o)) in outs.iter().enumerate() {
        if (*first as f64) < (t - 0.1) * FS || (*first as f64) > (t + 0.2) * FS {
            continue;
        }
        let c = cs[k].norm() as f32;
        for i in 1..o.y.len() {
            worst = worst.max((o.y[i] - o.y[i - 1]).norm() as f64);
            let own = (o.a[i] - o.a[i - 1]).norm().max(c * (o.b[i] - o.b[i - 1]).norm());
            let mix = (o.b[i] * c - o.a[i]).norm() / 480.0;
            bound = bound.max((own + mix) as f64);
        }
    }
    eprintln!("select crossfade: largest step {worst:.5}, the signals' own up to {bound:.5}");
    assert!(worst <= bound * 1.05);
    // B drops out while taken: A at once
    let mut d2 = diversity(&rig, 0.6e-3);
    d2.set(&Settings { source: Source::Select, ..Settings::default() });
    d2.set_band(2_700.0, 5_300.0);
    let mut f2 = Feeder::new();
    run(&rig, &mut d2, &mut f2, 13.0);
    assert!(d2.state().selected_b);
    let n0 = d2.state().switches;
    f2.b_stop = Some(f2.j);
    let outs = run(&rig, &mut d2, &mut f2, 0.5);
    assert!(!d2.state().selected_b);
    assert_eq!(d2.state().switches, n0 + 1);
    assert!(y_is_a_where_b_missing(&outs) > 10_000);
}

// ---------------------------------------------------------------------------------------------------------------------
// B as the reference, the target band

/// A rig with a wanted station and an interferer, and the same rig with the wanted station alone (the interferer is
/// made last, so the rest is the same): the interferer's part is their difference.
fn with_and_without(stations: Vec<Station>, interferer: Station) -> (Rig, Rig) {
    let noise = 1e-9;
    let mut all = stations.clone();
    all.push(interferer);
    let base = Spec { noise_a: noise, noise_b: noise, gain_b: 1.0, ..Spec::default() };
    (Rig::new(Spec { stations: all, ..base.clone() }), Rig::new(Spec { stations, ..base }))
}

/// The combiner as it is set now run on given parts: what comes out of A's and B's (lined up), and the parts'
/// band powers: (out, A's, B's).
fn parts_through(d: &Diversity, a: &[C32], b: &[C32], lo: f64, hi: f64) -> (f64, f64, f64) {
    let (g, w) = d.combiner_weights();
    let n = d.fdc.n;
    let len = 300_000;
    let mut f = Fdc::new(n);
    if d.settings.reference == Ref::B {
        f.set_now(&Path::Bins(w), &Path::Gain(g));
    } else {
        f.set_now(&Path::Gain(g), &Path::Bins(w));
    }
    let mut em = Emitted::default();
    f.push(&a[..len], &b[..len], &vec![0u32; len], &mut em);
    let y = em.y.split_off(n);
    (band_power(&y, lo, hi), band_power(&a[..len], lo, hi), band_power(&b[..len], lo, hi))
}

fn diff(x: &[C32], y: &[C32]) -> Vec<C32> {
    x.iter().zip(y).map(|(a, b)| a - b).collect()
}

/// B the reference: not combining, B′ is heard; Null keeps B's own wanted station (A, a noise antenna, hears it 34 dB
/// down) and cancels the interferer under it.
#[test]
fn reference_b() {
    let am = Station::am(-15_000.0, 1e-2, Resp::flat(1.0, 0.0), Resp { tilt_db: 1.0, ..Resp::flat(0.8, 1.3) });
    // (the Wiener weight cancels whatever A shares with B: the wanted station's share of what A hears biases it, so a
    // noise antenna that hears the station 26 dB down under an interferer of the same power left −16.6 dB of it;
    // 34 dB down under one ten times stronger, as here, leaves the receivers' noise)
    let wanted = Station::noise(4_000.0, 2_700.0, 1e-5, Resp::flat(0.02, 0.4), Resp::flat(1.0, 0.0));
    let int =
        Station::noise(4_500.0, 6_000.0, 1e-4, Resp { tilt_db: 2.0, ..Resp::flat(1.0, 0.0) }, Resp::flat(0.7, -1.9));
    let (full, w_only) = with_and_without(vec![am, wanted], int);
    // the fallback
    let mut d = diversity(&full, 0.6e-3);
    d.set(&Settings { reference: Ref::B, ..Settings::default() });
    d.set_band(2_700.0, 5_300.0);
    let mut f = Feeder::new();
    run(&full, &mut d, &mut f, 8.0);
    d.set_clock_ok(false);
    let outs = run(&full, &mut d, &mut f, 1.0);
    assert!(!d.state().combining);
    for (_, o) in outs.iter().skip(10) {
        assert_eq!(o.y, o.b);
    }
    // Null with B the reference
    let s = Settings { reference: Ref::B, auto: Auto::Null, ..Settings::default() };
    let (_, d, _, _) = scenario(full.spec.clone(), &s, (2_700.0, 5_300.0), 12.0);
    assert!(d.state().combining);
    let (wo, _, wb) = parts_through(&d, &w_only.a_sig, &w_only.b_lined, 2_800.0, 5_200.0);
    let (ia, ib) = (diff(&full.a_sig, &w_only.a_sig), diff(&full.b_lined, &w_only.b_lined));
    let (io, _, ibp) = parts_through(&d, &ia, &ib, 2_800.0, 5_200.0);
    eprintln!(
        "reference B, Null: the wanted station {:+.2} dB against B's, the interferer {:.1} dB under B's",
        db(wo / wb),
        db(io / ibp)
    );
    assert!(db(wo / wb).abs() < 1.0);
    assert!(db(io / ibp) < -20.0);
}

/// Null over a target band beside the passband: the interferer there cancelled, the station listened to (which the
/// other antenna hears 26 dB down) kept within 1 dB.
#[test]
fn target_band_nulls_beside_the_passband() {
    let am = Station::am(-15_000.0, 1e-2, Resp::flat(1.0, 0.0), Resp { tilt_db: 1.0, ..Resp::flat(0.8, 1.3) });
    let wanted = Station::noise(2_000.0, 2_400.0, 1e-5, Resp::flat(1.0, 0.0), Resp::flat(0.05, 2.0));
    let int =
        Station::noise(5_000.0, 2_400.0, 1e-4, Resp { tilt_db: 1.5, ..Resp::flat(1.0, 0.0) }, Resp::flat(1.2, -0.8));
    let (full, w_only) = with_and_without(vec![am, wanted], int);
    let s = Settings { auto: Auto::Null, target: Some((3_800.0, 6_200.0)), ..Settings::default() };
    let (_, d, _, _) = scenario(full.spec.clone(), &s, (800.0, 3_200.0), 12.0);
    let st = d.state();
    assert!(st.combining);
    assert_eq!(st.target, (3_800.0, 6_200.0));
    let (wo, wa, _) = parts_through(&d, &w_only.a_sig, &w_only.b_lined, 900.0, 3_100.0);
    let (ia, ib) = (diff(&full.a_sig, &w_only.a_sig), diff(&full.b_lined, &w_only.b_lined));
    let (io, iap, _) = parts_through(&d, &ia, &ib, 3_900.0, 6_100.0);
    eprintln!(
        "target band: the interferer {:.1} dB under A's; the passband's station {:+.2} dB against A's",
        db(io / iap),
        db(wo / wa)
    );
    assert!(db(io / iap) < -25.0);
    assert!(db(wo / wa).abs() < 1.0);
}

// ---------------------------------------------------------------------------------------------------------------------
// the display, hold, the cost

/// The slice's spectra: 256 points across ±0.45 fs, the AM carrier and the noise floor where they should be.
#[test]
fn spectrum_is_sane() {
    let (rig, d, _, _) = scenario(usual(), &Settings::default(), (3_000.0, 5_000.0), 8.0);
    let sp = d.state().spectrum;
    assert!(sp.hz.len() == 256 && sp.a_db.len() == 256 && sp.b_db.len() == 256 && sp.out_db.len() == 256);
    assert!((sp.hz[0] + 0.45 * FS).abs() < 100.0 && (sp.hz[255] - 0.45 * FS).abs() < 100.0);
    assert!(sp.hz.windows(2).all(|x| x[1] > x[0]));
    let at = |hz: f64| sp.hz.iter().enumerate().min_by(|a, b| (a.1 - hz).abs().total_cmp(&(b.1 - hz).abs())).unwrap().0;
    let per = 3687.0 / 256.0;
    // the carrier (power 0.01) in its point's bins (its sidebands add a little)
    let c = sp.a_db[at(-15_000.0)] as f64;
    let want_c = db(1e-2 / per);
    // the noise floor where nothing is: each analyser bin holds a 4096th of the noise
    let nf = sp.a_db[at(-6_000.0)] as f64;
    let want_nf = db(rig.spec.noise_a / 4096.0);
    eprintln!("spectrum: carrier {c:.1} dB (expected {want_c:.1}), floor {nf:.1} dB (expected {want_nf:.1})");
    assert!((c - want_c).abs() < 1.5);
    assert!((nf - want_nf).abs() < 1.5);
    assert!(sp.out_db.iter().all(|x| x.is_finite()) && sp.b_db.iter().all(|x| x.is_finite()));
}

/// Hold: the weights stay as they are (the automatic one paused), and follow again when let go.
#[test]
fn hold_freezes_the_weights() {
    let s = Settings { auto: Auto::Null, ..Settings::default() };
    let (rig, mut d, mut f, _) = scenario(usual(), &s, (3_000.0, 5_000.0), 9.0);
    let g0 = d.wgen;
    run(&rig, &mut d, &mut f, 0.5);
    assert!(d.wgen > g0, "the weights weren't following");
    d.set(&Settings { hold: true, ..s.clone() });
    let (w, g) = (d.w_target, d.wgen);
    run(&rig, &mut d, &mut f, 2.0);
    assert_eq!((d.w_target, d.wgen), (w, g));
    assert!(d.state().combining);
    d.set(&s);
    run(&rig, &mut d, &mut f, 0.5);
    assert!(d.wgen > g);
}

/// The cost: ten seconds of signal (lining up, the lock, Peak kept adjusted, combining) and the time it took.
#[test]
fn cost_of_ten_seconds() {
    let rig = Rig::new(usual());
    let mut d = diversity(&rig, 0.6e-3);
    d.set_band(3_000.0, 5_000.0);
    let mut f = Feeder::new();
    // (B's blocks made beforehand: only the receiver is timed)
    let blocks = (10.0 * FS / f.blk as f64) as usize;
    // (A's tick and block, B's blocks with their ticks)
    type Block = (u64, Vec<C32>);
    let mut work: Vec<(Block, Vec<Block>)> = Vec::new();
    for _ in 0..blocks {
        let upto = ((f.i + f.blk) as f64 + rig.spec.delta) as usize;
        let mut bs = Vec::new();
        while f.j < upto {
            let end = (f.j + 512).min(upto);
            bs.push((f.tick_b(&rig, f.j), (f.j..end).map(|j| rig.b[j % rig.n]).collect()));
            f.j = end;
        }
        work.push(((rig.a0 + (f.i as f64 * TPS) as u64, (f.i..f.i + f.blk).map(|i| rig.a[i % rig.n]).collect()), bs));
        f.i += f.blk;
    }
    let t = std::time::Instant::now();
    let mut states = 0;
    for (k, ((tick, a), bs)) in work.iter().enumerate() {
        for (bt, b) in bs {
            d.push_b(*bt, b);
        }
        let _ = d.process_a(*tick, a, false);
        // (the page's state, five times a second)
        if k % 9 == 0 {
            let _ = d.state();
            states += 1;
        }
    }
    let el = t.elapsed().as_secs_f64();
    let s = d.state();
    eprintln!(
        "cost: 10 s of signal in {:.1} ms ({:.2} % of one core), {states} states; {:?}, {:?}, combining {}",
        el * 1e3,
        el / 10.0 * 100.0,
        s.align,
        s.lock,
        s.combining
    );
    assert!(s.combining);
    if !cfg!(debug_assertions) {
        assert!(el < 1.0, "{el:.2} s for 10 s of signal");
    }
}

/// A recording of the engine's inputs to the DSP (HL2TRX_DIV_RECORD), played through it again: DIV_REPLAY names the
/// file, DIV_AUTO peak (default), null or off. Prints each second's lock, SNRs, level against A, coherence, the
/// weight and how much of the slice's noise the two share.
#[test]
#[ignore]
fn replay_a_recording() {
    let Some(path) = std::env::var_os("DIV_REPLAY") else { return };
    let auto = match std::env::var("DIV_AUTO").as_deref() {
        Ok("null") => Auto::Null,
        Ok("off") => Auto::Off,
        _ => Auto::Peak,
    };
    let bytes = std::fs::read(path).unwrap();
    let mut d = Diversity::new(48_000.0, 1600.0);
    d.set(&Settings { auto, ..Default::default() });
    d.set_clock_ok(true);
    let (mut i, mut blocks) = (0usize, 0u64);
    let u64_at = |i: usize| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
    let f64_at = |i: usize| f64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
    let iq_at = |i: usize, n: usize| -> Vec<C32> {
        (0..n)
            .map(|k| {
                let j = i + k * 8;
                C32::new(
                    f32::from_le_bytes(bytes[j..j + 4].try_into().unwrap()),
                    f32::from_le_bytes(bytes[j + 4..j + 8].try_into().unwrap()),
                )
            })
            .collect()
    };
    while i < bytes.len() {
        let kind = bytes[i];
        i += 1;
        match kind {
            b'A' | b'B' => {
                let tick = u64_at(i);
                let n = u32::from_le_bytes(bytes[i + 8..i + 12].try_into().unwrap()) as usize;
                let iq = iq_at(i + 12, n);
                i += 12 + n * 8;
                if kind == b'B' {
                    d.push_b(tick, &iq);
                    continue;
                }
                d.process_a(tick, &iq, false);
                blocks += 1;
                if blocks % 50 == 0 {
                    let s = d.state();
                    let v = d.view();
                    let (nx, nz, nxz) = weights::noise_cov(&v);
                    eprintln!(
                        "REPLAY {:3} s {:?} turn {:+.4} Hz sc {:4.1}° snr A {:5.1} B {:5.1} out {:5.1} (gain {:+5.2}) out-A {:+6.1} dB coh {:.4} w {:+5.1} dB {:+6.1}° noise alike {:.3}",
                        blocks / 50,
                        s.lock,
                        s.turn_hz,
                        s.scatter_deg,
                        s.snr_a_db,
                        s.snr_b_db,
                        s.snr_out_db,
                        s.snr_out_db - s.snr_a_db.max(s.snr_b_db),
                        s.level_out_db - s.level_a_db,
                        s.coherence,
                        20.0 * s.weight.norm().log10(),
                        s.weight.arg().to_degrees(),
                        nxz.norm_sqr() / (nx * nz).max(1e-300)
                    );
                }
            }
            b'K' => {
                d.set_coarse(f64_at(i));
                i += 16;
            }
            b'P' => {
                d.set_band(f64_at(i), f64_at(i + 8));
                i += 16;
            }
            k => panic!("unknown record {k} at {i}"),
        }
    }
}

/// Holding on one clock: B measured a few tenths of a sample off K, again and again, as two antennas' measurements
/// wander on air (live: ±0.3–0.4 sample, a signal's apparent delay differing between the antennas): never found
/// afresh, K only refined (by half the median); a real move of 3 samples is found afresh.
#[test]
fn a_wandering_delay_is_held_and_a_move_found_afresh() {
    let rig = Rig::new(usual());
    let mut d = diversity(&rig, 0.8e-3);
    d.set_band(3_000.0, 5_000.0);
    let mut f = Feeder::new();
    f.run(&rig, &mut d, 12.0, |_, _, _| {});
    assert_eq!(d.state().align, AlignState::Aligned);
    d.take_log();
    let k0 = d.state().k_ticks;
    for x in [0.33, 0.38, 0.29, 0.41, 0.35, -0.31, 0.36, 0.39, 0.30, 0.37, 0.34, 0.40] {
        d.measured_delay((x, 0.03, 10_000.0));
    }
    let log = d.take_log();
    assert!(!log.iter().any(|l| l.contains("afresh")), "{log:?}");
    assert_eq!(d.state().align, AlignState::Aligned);
    let moved = (d.state().k_ticks - k0) / TPS;
    assert!(moved > 0.1 && moved < 0.4, "K refined by {moved:.3} samples");
    for _ in 0..5 {
        d.measured_delay((3.0, 0.03, 10_000.0));
    }
    let log = d.take_log();
    assert!(log.iter().any(|l| l.contains("afresh")), "{log:?}");
    assert_ne!(d.state().align, AlignState::Aligned);
}

/// The radios show their clocks are one (`set_clocks_verified`): combining starts once A and B are lined up, before
/// the lock check has seen the phase hold (on air at dusk that took 48 s). Without it, combining waits for Locked.
#[test]
fn verified_clocks_combine_once_lined_up() {
    let first = |verified: bool| {
        let rig = Rig::new(usual());
        let mut d = diversity(&rig, 0.8e-3);
        d.set_band(3_000.0, 5_000.0);
        d.set_clocks_verified(verified);
        let mut f = Feeder::new();
        let (mut combining, mut locked) = (None, None);
        f.run(&rig, &mut d, 14.0, |d, _, at| {
            let s = d.state();
            let t = at as f64 / FS;
            if combining.is_none() && s.combining {
                combining = Some((t, s.lock));
            }
            if locked.is_none() && s.lock == LockState::Locked {
                locked = Some(t);
            }
        });
        (combining.expect("combining"), locked.expect("locked"))
    };
    let ((t, lock), locked) = first(true);
    eprintln!("verified: combining at {t:.1} s ({lock:?}), locked at {locked:.1} s");
    assert!(t < 5.0, "combining only at {t:.1} s");
    assert_eq!(lock, LockState::Checking);
    assert!(t < locked);
    let ((t, lock), _) = first(false);
    eprintln!("not verified: combining at {t:.1} s ({lock:?})");
    assert_eq!(lock, LockState::Locked);
}

/// Verified, but B's mixer turning against A's (1 Hz: a radio off the clock in fact): combining stops once the lock
/// check sees the turn, and stays stopped.
#[test]
fn verified_clocks_still_stop_on_a_turning_phase() {
    let rig = Rig::new(Spec { f_off: 1.0, ..usual() });
    let mut d = diversity(&rig, 0.5e-3);
    d.set_band(3_000.0, 5_000.0);
    d.set_clocks_verified(true);
    let mut f = Feeder::new();
    let mut last_combining = 0.0;
    f.run(&rig, &mut d, 25.0, |d, _, at| {
        if d.state().combining {
            last_combining = at as f64 / FS;
        }
    });
    let s = d.state();
    eprintln!("1 Hz off, verified: {:?}, last combining at {last_combining:.1} s", s.lock);
    assert_eq!(s.lock, LockState::NotLocked);
    assert!(!s.combining);
    assert!(last_combining < 15.0);
}

/// Null pressed before A and B are lined up: said so, and done once they are (not dropped).
#[test]
fn null_pressed_early_is_done_once_lined_up() {
    let rig = Rig::new(usual());
    let mut d = diversity(&rig, 0.8e-3);
    d.set(&Settings { auto: Auto::Off, ..Default::default() });
    d.set_band(3_000.0, 5_000.0);
    d.set_clocks_verified(true);
    let mut f = Feeder::new();
    f.run(&rig, &mut d, 0.5, |_, _, _| {});
    assert_ne!(d.state().align, AlignState::Aligned);
    d.null_now();
    assert!(d.take_log().iter().any(|l| l.contains("Null: done once A and B are lined up")));
    let w0 = d.state().weight;
    f.run(&rig, &mut d, 8.0, |_, _, _| {});
    let s = d.state();
    assert_eq!(s.align, AlignState::Aligned);
    assert!((s.weight - w0).norm() > 0.1, "the null set: {} (was {w0})", s.weight);
}

/// Peak with B's radio 17 dB less sensitive than A's (as on air: B's -70.8 dBm to A's -53.5): B is weighted up
/// (+6 dB there), and what's heard stays at A's level or above, the SNR gained as heard. (Scaled down by the weight
/// alone, it was 6 dB under A: quieter than either.) The same with B's level matching A's: nothing turned down.
#[test]
fn peak_on_a_weaker_radio_is_not_turned_down() {
    for (gain_db, what) in [(-17.0, "B 17 dB weaker"), (0.0, "level")] {
        let g = 10f64.powf(gain_db / 20.0);
        let spec = Spec { gain_b: g, ..peak_band(1e-6, 1e-6 * g * g) };
        let (rig, d, _, _) = scenario(spec, &Settings::default(), (3_500.0, 6_500.0), 12.0);
        let st = d.state();
        assert!(st.combining, "{what}: not combining");
        let (sa, sb, sy) = true_snrs(&rig, &d, 3_700.0, 6_300.0);
        let out_vs_a = st.level_out_db - st.level_a_db;
        eprintln!(
            "Peak, {what}: weight {:.1} dB, B {:+.1} dB against A, out {out_vs_a:+.2} dB against A; SNR A {sa:.2} B {sb:.2} out {sy:.2}",
            20.0 * st.weight.norm().log10(),
            st.level_b_db - st.level_a_db
        );
        assert!(out_vs_a > -0.5, "{what}: what's heard {out_vs_a:.2} dB under A");
        assert!(out_vs_a < 6.5, "{what}: {out_vs_a:.2} dB over A");
        assert!(sy >= sa.max(sb) + 1.5, "{what}: gained only {:.2} dB", sy - sa.max(sb));
    }
}

/// K known to the sample (two radios numbering their samples in one count: an RSPduo's tuners): lined up there at
/// once with nothing to search on (a carrier alone, which a search can't place), held, and Null as deep as anywhere;
/// after a restart, held there again as soon as B's samples come.
#[test]
fn an_exact_k_lines_up_a_carrier_alone() {
    let spec = Spec {
        stations: vec![Station {
            kind: Kind::Carrier,
            f0: 4_000.0,
            width: 0.0,
            power: 1e-2,
            ha: Resp::flat(1.0, 0.0),
            hb: Resp::flat(0.6, 1.1),
        }],
        delta: 0.0,
        ..Spec::default()
    };
    let rig = Rig::new(spec);
    let mut d = Diversity::new(FS, TPS);
    d.set_exact(rig.k);
    // (one device's clock: shown so, combining starts once lined up)
    d.set_clocks_verified(true);
    d.set(&Settings { auto: Auto::Null, ..Default::default() });
    d.set_band(3_000.0, 5_000.0);
    let mut f = Feeder::new();
    let outs = run(&rig, &mut d, &mut f, 8.0);
    let s = d.state();
    let log = d.take_log();
    assert_eq!(s.align, AlignState::Aligned, "{log:#?}");
    assert_eq!(s.k_ticks, rig.k);
    assert!(log.iter().any(|l| l.contains("sample count they share")), "{log:#?}");
    assert!(!log.iter().any(|l| l.contains("correlation")), "no search: {log:#?}");
    let (a, _, y) = joined(&outs, 6.0);
    let depth = db(band_power(&y, 3_000.0, 5_000.0)) - db(band_power(&a, 3_000.0, 5_000.0));
    assert!(
        depth < -40.0,
        "Null {depth:.1} dB: {:?} combining {} out {:.1} A {:.1}\n{log:#?}",
        s.lock,
        s.combining,
        s.level_out_db,
        s.level_a_db
    );
    d.restart();
    run(&rig, &mut d, &mut f, 1.0);
    let s = d.state();
    assert_eq!((s.align, s.k_ticks), (AlignState::Aligned, rig.k));
}
