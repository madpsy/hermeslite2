//! The SWR sweep: a steady carrier of about 50 mW stepped across a band, the forward and reflected power read at each
//! frequency. A band is one key-down with its own filter; the server does several one after another.
//!
//! The PA is on, as for any over (off, the RF leaves by another port, one with no power meter). What makes high SWR
//! safe is the power: the radio's drive register is at its lowest for the whole sweep, which at digital full scale
//! gives 0.5 W (measured on 40, 20, 15, 10 and 160 m, 2026-12-12), and the level runs about 8 dB under that. So SWR
//! neither stops a sweep nor turns it down; far more forward power than asked for does, and the radio has limits of
//! its own for each band (`tx.rs`: its reflected-power trip and key-down limit, set before it keys).

use crate::oc;
use crate::tx::TxConfig;
use crate::{bands, oc::BANDS};
use hl2::power;

/// The radio's 4-bit drive for a sweep: its lowest.
pub const DRIVE4: u8 = 0;
/// Forward power aimed for, W, and the reading at which more is a fault (twice in a row).
pub const TARGET_W: f32 = 0.05;
pub const MAX_FWD_W: f32 = 0.25;
/// The radio's own reflected-power trip during a sweep, W (or the settings', if lower).
pub const TRIP_W: f32 = 0.25;
/// The digital level it starts at and the most it asks for, dB.
pub const START_DB: f32 = -20.0;
pub const MAX_DB: f32 = 0.0;
/// Forward counts under which there's no carrier to measure by (about 13 mW).
pub const MIN_FWD: f32 = 100.0;
/// Readings at each frequency, and how long after a step they start (the meter is read every 4 ms, status comes every
/// 7.5 ms).
pub const READS: usize = 8;
pub const SETTLE_MS: u64 = 20;
/// A level change goes through the radio's buffer (30 ms) first.
pub const LEVEL_SETTLE_MS: u64 = 50;
/// What a frequency takes in all, for the time shown and the limits.
pub const POINT_MS: u64 = 90;
/// Keying, the zero reading and setting the level, with margin.
pub const LEAD_MS: u64 = 1_200;
/// Clear of a band's edge by this much.
pub const EDGE_HZ: f64 = 500.0;
pub const POINTS: usize = 31;
pub const MAX_POINTS: usize = 101;
/// The international beacons: not on their frequencies.
const BEACONS: [f64; 5] = [14.100e6, 18.110e6, 21.150e6, 24.930e6, 28.200e6];
const BEACON_HZ: f64 = 1_000.0;

/// A frequency's measurement: the powers (the band's meter calibration in them), the SWR worked out from them, and
/// the meter's own counts (the reflected one's with nothing sent taken off).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub freq_hz: f64,
    pub fwd_w: f32,
    pub rev_w: f32,
    /// None: too little forward power to say.
    pub swr: Option<f32>,
    pub fwd_raw: f32,
    pub rev_raw: f32,
    pub zero_raw: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Req {
    pub id: u32,
    /// The band's name, for the log.
    pub band: String,
    pub freqs: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum How {
    /// All of it measured.
    Done,
    /// This band can't be (its filter, no forward power): others may.
    Band(String),
    /// Stopped: by the operator, or by the transmitter.
    Stopped(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Point { id: u32, point: Point },
    Ended { id: u32, how: How, level_db: f32 },
}

/// The parts of a band transmitting is allowed in, joined where they meet, each in from its edges.
pub fn segments(cfg: &TxConfig, band: &str) -> Vec<(f64, f64)> {
    let Some(&(_, lo, hi)) = BANDS.iter().find(|b| b.0 == band) else { return vec![] };
    // (each allowed piece by itself: a signal has to fit inside one, so pieces that overlap aren't one wide piece,
    // but the sweep's carrier is narrow and fits in either)
    let mut v: Vec<(f64, f64)> = bands::bands(cfg.region)
        .iter()
        .chain(bands::national(&cfg.country))
        .map(|&(a, b)| (a.max(lo) + EDGE_HZ, b.min(hi) - EDGE_HZ))
        .filter(|(a, b)| a < b)
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn beacon(f: f64) -> bool {
    BEACONS.iter().any(|b| (f - b).abs() < BEACON_HZ)
}

/// The frequencies to measure a band at: `n` evenly across it, those where transmitting is allowed, and each allowed
/// part's two ends; off the beacons. Why it can't be, otherwise.
pub fn plan(cfg: &TxConfig, band: &str, n: usize) -> Result<Vec<f64>, String> {
    if !BANDS.iter().any(|b| b.0 == band) {
        return Err(format!("no band \"{band}\""));
    }
    let seg = segments(cfg, band);
    let (Some(first), Some(last)) = (seg.first(), seg.last()) else {
        return Err("transmitting isn't allowed there (Radios: region and country)".into());
    };
    let (lo, hi) = (first.0, last.1);
    let n = n.clamp(2, MAX_POINTS);
    let step = (hi - lo) / (n - 1) as f64;
    let mut f: Vec<f64> =
        (0..n).map(|i| lo + step * i as f64).filter(|f| seg.iter().any(|s| *f >= s.0 && *f <= s.1)).collect();
    f.extend(seg.iter().flat_map(|s| [s.0, s.1]));
    f.sort_by(f64::total_cmp);
    f.dedup_by(|b, a| *b - *a < (step / 4.0).min(1_000.0));
    for x in &mut f {
        if let Some(b) = BEACONS.iter().find(|b| (*x - **b).abs() < BEACON_HZ) {
            *x = if *x < *b { b - BEACON_HZ } else { b + BEACON_HZ };
        }
    }
    if let Some(x) = f.iter().find(|x| oc::tx_code(cfg.filter_board, &cfg.oc, **x, None).is_none()) {
        return Err(format!("no TX filter covers {:.3} MHz", x / 1e6));
    }
    // (one filter for all of it: no relay moves while it's on the air)
    let code = |x: f64| oc::tx_code(cfg.filter_board, &cfg.oc, x, None);
    if f.iter().any(|&x| code(x) != code(f[0])) {
        return Err("more than one TX filter".into());
    }
    f.iter_mut().for_each(|x| *x = x.round());
    Ok(f)
}

/// How far over the band's noise something must be for a frequency to count as in use.
const BUSY_DB: f32 = 12.0;

/// Each frequency moved, by less than half the way to the next one, to the nearest clear spot (± `CLEAR_HZ`) of the
/// band as heard (`db` from `first_hz`, `hz_per` apart). One with nothing clear about it goes to the quietest. The
/// second result: how many of them that was.
pub fn clear(cfg: &TxConfig, band: &str, freqs: &[f64], first_hz: f64, hz_per: f64, db: &[f32]) -> (Vec<f64>, usize) {
    const CLEAR_HZ: f64 = 400.0;
    let seg = segments(cfg, band);
    if db.is_empty() || hz_per <= 0.0 {
        return (freqs.to_vec(), 0);
    }
    let mut s: Vec<f32> = db.iter().copied().filter(|v| v.is_finite()).collect();
    if s.is_empty() {
        return (freqs.to_vec(), 0);
    }
    s.sort_by(f32::total_cmp);
    let floor = s[s.len() / 3];
    // (the loudest within CLEAR_HZ; nothing known: not clear)
    let at = |f: f64| -> Option<f32> {
        let a = ((f - CLEAR_HZ - first_hz) / hz_per).floor();
        let b = ((f + CLEAR_HZ - first_hz) / hz_per).ceil();
        if a < 0.0 || b as usize >= db.len() {
            return None;
        }
        Some(db[a as usize..=b as usize].iter().copied().fold(f32::NEG_INFINITY, f32::max))
    };
    let mut busy = 0;
    let out = freqs
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            let left = if i > 0 { (f - freqs[i - 1]) * 0.45 } else { 0.0 };
            let right = if i + 1 < freqs.len() { (freqs[i + 1] - f) * 0.45 } else { 0.0 };
            let mut best = (f, at(f).unwrap_or(f32::NEG_INFINITY));
            if best.1 < floor + BUSY_DB {
                return f;
            }
            // (outwards from where it is: the nearest clear one wins)
            let step = hz_per.max(100.0);
            for k in 1..=(left.max(right) / step) as i32 {
                for x in [f - k as f64 * step, f + k as f64 * step] {
                    let inside =
                        x >= f - left && x <= f + right && !beacon(x) && seg.iter().any(|s| x >= s.0 && x <= s.1);
                    let Some(v) = inside.then(|| at(x)).flatten() else { continue };
                    if v < floor + BUSY_DB {
                        return x.round();
                    }
                    if v < best.1 {
                        best = (x, v);
                    }
                }
            }
            busy += 1;
            best.0.round()
        })
        .collect();
    (out, busy)
}

/// The RF seconds a band takes, about.
pub fn seconds(points: usize) -> f32 {
    (points as u64 * (SETTLE_MS + READS as u64 * 8) + 500) as f32 / 1e3
}

/// The most a band may take (the transmitter's time-out for it; the radio's own is a second over).
pub fn limit_ms(points: usize) -> u64 {
    LEAD_MS + points as u64 * POINT_MS * 2
}

/// A frequency's readings (raw forward, reflected) as a measurement: the median forward, the average reflected less
/// `zero` (what the meter says with nothing sent), both as power; `cal`: the band's meter calibration, × power.
pub fn measure(freq_hz: f64, reads: &[(u16, u16)], zero: f32, cal: f32) -> Point {
    if reads.is_empty() {
        return Point { freq_hz, zero_raw: zero, ..Default::default() };
    }
    let mut f: Vec<u16> = reads.iter().map(|r| r.0).collect();
    f.sort_unstable();
    let n = f.len();
    let fwd = (f[(n - 1) / 2] as f32 + f[n / 2] as f32) / 2.0;
    let rev = (reads.iter().map(|r| r.1 as f32).sum::<f32>() / n as f32 - zero).max(0.0);
    let (pf, pr) = (power::watts_at(fwd), power::watts_at(rev));
    Point {
        freq_hz,
        fwd_w: pf * cal,
        rev_w: pr * cal,
        swr: (fwd >= MIN_FWD).then(|| power::swr_of(pf, pr)),
        fwd_raw: fwd,
        rev_raw: rev,
        zero_raw: zero,
    }
}

/// Levels tried, at most (then the last, if it can be measured with).
pub const LEVELS: usize = 12;

/// The level to try next from what `level_db` gave, or None: this one will do.
pub fn next_level(level_db: f32, fwd_raw: f32) -> Option<f32> {
    let w = power::watts_at(fwd_raw);
    if w > TARGET_W * 1.3 {
        // (a step up went past it: the meter reads low at the bottom of its range)
        return Some(level_db - (10.0 * (w / (TARGET_W * 1.15)).log10()).clamp(0.5, 6.0));
    }
    if w >= TARGET_W || level_db >= MAX_DB {
        return None;
    }
    // (what's missing, and 6 dB at most at a time: the meter says little at the bottom of its range)
    let miss = if fwd_raw >= 15.0 { 10.0 * (TARGET_W * 1.15 / w).log10() } else { 6.0 };
    Some((level_db + miss.clamp(0.5, 6.0)).min(MAX_DB))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bands::FilterBoard;

    fn cfg(region: u8, country: &str) -> TxConfig {
        TxConfig { filter_board: FilterBoard::N2adr, region, country: country.into(), ..Default::default() }
    }

    #[test]
    fn every_frequency_is_one_transmitting_is_allowed_on_with_one_filter() {
        for (r, c) in [(1, ""), (1, "GB"), (2, "US"), (3, "")] {
            let cfg = cfg(r, c);
            for (b, lo, hi) in BANDS {
                let f = match plan(&cfg, b, 31) {
                    Ok(f) => f,
                    Err(e) => {
                        assert!(*b == "11m" && r != 1, "{b} in region {r}: {e}");
                        continue;
                    }
                };
                assert!(f.len() >= 20 && f.len() <= 60, "{b}: {}", f.len());
                assert!(f.windows(2).all(|w| w[0] < w[1]), "{b}: {f:?}");
                for x in &f {
                    assert!(x >= lo && x <= hi);
                    assert!(bands::allowed(r, c, x - EDGE_HZ + 1.0, x + EDGE_HZ - 1.0), "{b}: {x}");
                    assert!(!beacon(*x), "{b}: {x}");
                }
                let code: std::collections::BTreeSet<_> =
                    f.iter().map(|&x| oc::tx_code(cfg.filter_board, &cfg.oc, x, None)).collect();
                assert_eq!(code.len(), 1, "{b}");
            }
        }
        // The whole of a band in one piece: its two ends measured, evenly between.
        let f = plan(&cfg(1, ""), "40m", 31).unwrap();
        assert_eq!((f.len(), f[0], *f.last().unwrap()), (31, 7.0005e6, 7.1995e6));
        // The UK's 60 m: every one of its pieces, nothing in the gaps.
        let uk = plan(&cfg(1, "GB"), "60m", 31).unwrap();
        for (a, b) in bands::national("GB") {
            assert!(uk.iter().any(|f| f > a && f < b), "{a}–{b}: {uk:?}");
        }
        assert!(plan(&cfg(1, ""), "4m", 31).is_err());
        assert!(plan(&cfg(2, ""), "11m", 31).unwrap_err().contains("isn't allowed"));
        // (a silly number of points is put in range)
        assert_eq!(plan(&cfg(1, ""), "40m", 0).unwrap().len(), 2);
        assert_eq!(plan(&cfg(1, ""), "40m", 100_000).unwrap().len(), MAX_POINTS);
    }

    #[test]
    fn clear_of_signals() {
        let c = cfg(1, "");
        let f = plan(&c, "40m", 31).unwrap();
        // Quiet: nothing moves.
        let quiet = vec![-120.0f32; 2_100];
        assert_eq!(clear(&c, "40m", &f, 6.99e6, 100.0, &quiet), (f.clone(), 0));
        // A signal on one of them: that one moves just off it, the rest stay.
        let mut db = quiet.clone();
        let i = ((f[10] - 6.99e6) / 100.0) as usize;
        db[i - 3..i + 4].fill(-60.0);
        let (g, busy) = clear(&c, "40m", &f, 6.99e6, 100.0, &db);
        assert_eq!(busy, 0);
        assert!((g[10] - f[10]).abs() >= 600.0 && (g[10] - f[10]).abs() < 1_000.0, "{}", g[10] - f[10]);
        assert!(g.iter().zip(&f).enumerate().all(|(k, (a, b))| k == 10 || a == b));
        // Signals all round it: counted, and still in order and in its own place.
        db[i - 40..i + 41].fill(-60.0);
        let (g, busy) = clear(&c, "40m", &f, 6.99e6, 100.0, &db);
        assert!(busy == 1 && g.windows(2).all(|w| w[0] < w[1]));
        // Nothing heard, or not all of the band: as planned.
        assert_eq!(clear(&c, "40m", &f, 6.99e6, 100.0, &[]).0, f);
        assert_eq!(clear(&c, "40m", &f, 7.1e6, 100.0, &quiet[..100]).0, f);
    }

    #[test]
    fn swr_is_worked_out_from_the_powers() {
        // 2:1 is a ninth of the power back, 3:1 a quarter.
        for (swr, part) in [(1.5f32, 0.04f32), (2.0, 1.0 / 9.0), (3.0, 0.25), (10.0, (9.0f32 / 11.0).powi(2))] {
            let fwd = 280u16;
            let rev = (0..4096u16)
                .min_by(|a, b| {
                    (power::watts(*a) - power::watts(fwd) * part)
                        .abs()
                        .total_cmp(&(power::watts(*b) - power::watts(fwd) * part).abs())
                })
                .unwrap();
            let p = measure(7e6, &[(fwd, rev + 3); 8], 3.0, 1.0);
            assert!((p.swr.unwrap() / swr - 1.0).abs() < 0.04, "{swr}: {p:?}");
            assert!((p.rev_w / p.fwd_w - part).abs() < 0.02);
            let rho = (p.rev_w / p.fwd_w).sqrt();
            assert!((p.swr.unwrap() - (1.0 + rho) / (1.0 - rho)).abs() < 1e-3);
            // The band's calibration is in the powers, not in the SWR.
            let q = measure(7e6, &[(fwd, rev + 3); 8], 3.0, 1.6);
            assert!((q.fwd_w / p.fwd_w - 1.6).abs() < 1e-4 && q.swr == p.swr);
        }
        // Nothing back: 1. All of it back: high, but a number. One odd reading doesn't move the forward power.
        assert_eq!(measure(7e6, &[(280, 2); 8], 3.0, 1.0).swr, Some(1.0));
        assert!(measure(7e6, &[(280, 290); 8], 3.0, 1.0).swr.unwrap() > 100.0);
        assert_eq!(measure(7e6, &[(280, 2), (280, 2), (3_900, 2), (281, 2), (280, 2)], 2.0, 1.0).fwd_raw, 280.0);
        // No carrier: no SWR.
        assert_eq!(measure(7e6, &[(40, 2); 8], 3.0, 1.0).swr, None);
        assert_eq!(measure(7e6, &[], 3.0, 1.0).swr, None);
    }

    #[test]
    fn the_level_comes_up_to_the_target_and_no_further() {
        // A transmitter as measured on 40 m: 0.5 W at full scale.
        let raw = |db: f32| {
            let w = 0.45 * 10f32.powf(db / 10.0);
            (0..4096u16).find(|&r| power::watts(r) >= w).unwrap() as f32
        };
        let (mut l, mut n) = (START_DB, 0);
        while let Some(x) = next_level(l, raw(l)) {
            assert!((x - l).abs() <= 6.0);
            (l, n) = (x, n + 1);
            assert!(n < 12);
        }
        let w = power::watts_at(raw(l));
        assert!((TARGET_W..=TARGET_W * 1.3).contains(&w), "{w} W at {l} dB");
        // A meter that reads low when there's little of it (a quarter at -14 dB, as it is): past it, and back down.
        let raw = |l: f32| power::raw_for_watts(0.6 * 10f32.powf(l / 10.0) * if l < -13.0 { 0.25 } else { 1.0 }) as f32;
        let (mut l, mut n, mut down) = (START_DB, 0, false);
        while let Some(x) = next_level(l, raw(l)) {
            down |= x < l;
            (l, n) = (x, n + 1);
            assert!(n < LEVELS);
        }
        let w = power::watts_at(raw(l));
        assert!(down && (TARGET_W..=TARGET_W * 1.3).contains(&w), "{w} W at {l} dB");
        // Nothing comes out: up to the most, then no more.
        let mut l = START_DB;
        while let Some(x) = next_level(l, 0.0) {
            l = x;
        }
        assert_eq!(l, MAX_DB);
    }
}
