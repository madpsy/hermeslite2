//! The receiver (SSTV Next's rx.c): the VIS header (on the discriminator, robust against voice QRM, and on the tone
//! powers, for weak signals), MMSSTV's narrow FSK header, a damaged header's mode from the sync pulses, a mode
//! recognised from its sync pulses alone, sync tracking and a robust fit of the line period (slant correction), the
//! mistuning and signal-to-noise from the sync pulses, the picture drawn, and its QRM specks taken out.
//!
//! It works on the demodulated frequency stream, with prefix sums, so every window's average is O(1). Ported step for
//! step: the same windows, thresholds and order of arithmetic (C's truncating casts are `as i64`, its `lround`
//! `.round()`), so it gives the original's bits; the tests compare them.

use crate::demod::{FM_CENTER, FmDemod, NFM_CENTER, demod_buffer};
use crate::image::Image;
use crate::modes::{self, Ch, Mode, N_BLACK, N_SYNC, NARROW_VIS, SegType};
use crate::tones::{self, DF, F0, NB, ToneSpec};
use std::f64::consts::PI;

/// The demodulated frequency stream and what goes with it.
#[derive(Clone, Copy)]
pub struct FBuf<'a> {
    pub f: &'a [f32],
    pub fs: f64,
    /// The discriminator's centre (`FM_CENTER`; the narrow one `NFM_CENTER`).
    pub fc: f64,
    /// The same audio through the narrow-mode discriminator, its sample i at the same time as sample i here: the
    /// narrow modes are looked for and decoded on it (None: here).
    pub nb: Option<&'a FBuf<'a>>,
    /// Prefix sums of `f` (n + 1).
    pub p: &'a [f64],
    /// Tone powers (`tones`), NB a row, row r centred on sample t0f + r · tstep of `f` (empty: none).
    pub t: &'a [f32],
    pub tn: i64,
    /// The discriminator's complex baseband (re, im a sample; empty: none).
    pub y: &'a [f32],
    pub t0f: f64,
    pub tstep: f64,
}

impl FBuf<'_> {
    fn n(&self) -> i64 {
        self.f.len() as i64
    }
    fn has_y(&self) -> bool {
        !self.y.is_empty()
    }
}

/// Prefix sums of a stream (n + 1, from 0).
pub fn prefix(f: &[f32]) -> Vec<f64> {
    let mut p = Vec::with_capacity(f.len() + 1);
    p.push(0.0);
    let mut s = 0.0;
    for &x in f {
        s += x as f64;
        p.push(s);
    }
    p
}

/// The buffer modes of this kind are looked for in.
fn fb_for<'a>(b: &'a FBuf<'a>, narrow: bool) -> &'a FBuf<'a> {
    match b.nb {
        Some(n) if narrow => n,
        _ => b,
    }
}

/// The mean of f over [a, c).
fn mean_rng(b: &FBuf, a: f64, c: f64) -> f64 {
    let (mut i, mut j) = (a.floor() as i64, c.floor() as i64);
    if i < 0 {
        i = 0;
    }
    if j > b.n() {
        j = b.n();
    }
    if j <= i {
        return f64::NAN;
    }
    (b.p[j as usize] - b.p[i as usize]) / (j - i) as f64
}

/// The exact average of the piecewise-constant signal over [x0, x1) (fractional).
fn avg_frac(b: &FBuf, mut x0: f64, mut x1: f64) -> f64 {
    if x0 < 0.0 {
        x0 = 0.0;
    }
    if x1 > b.n() as f64 {
        x1 = b.n() as f64;
    }
    if x1 <= x0 {
        return f64::NAN;
    }
    let (i0, i1) = (x0 as i64, x1 as i64);
    let f0 = b.p[i0 as usize] + if i0 < b.n() { (x0 - i0 as f64) * b.f[i0 as usize] as f64 } else { 0.0 };
    let f1 = b.p[i1 as usize] + if i1 < b.n() { (x1 - i1 as f64) * b.f[i1 as usize] as f64 } else { 0.0 };
    (f1 - f0) / (x1 - x0)
}

/// The median of f over [a, c): a voice burst over part of the window doesn't move it.
fn median_rng(b: &FBuf, a: f64, c: f64, tmp: &mut Vec<f32>) -> f64 {
    let (mut i, mut j) = (a.floor() as i64, c.floor() as i64);
    if i < 0 {
        i = 0;
    }
    if j > b.n() {
        j = b.n();
    }
    if j <= i {
        return f64::NAN;
    }
    tmp.clear();
    tmp.extend_from_slice(&b.f[i as usize..j as usize]);
    let k = tmp.len() / 2;
    // (the k-th smallest: one value, whichever way it's found)
    *tmp.select_nth_unstable_by(k, |x, y| x.total_cmp(y)).1 as f64
}

fn popcount(x: u32) -> u32 {
    x.count_ones()
}

// ------------------------------------------------------------------------------------------------------- VIS ---

/// The header read at one place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vis {
    /// The VIS code; -1: some bits unreadable (QRM); narrow: `NARROW_VIS` | the mode byte; -3: misread.
    pub code: i32,
    /// MMSSTV's narrow FSK header, not a VIS.
    pub narrow: bool,
    /// Every bit read, parity right, the mode known.
    pub complete: bool,
    /// The modes the readable bits allow (bit i: mode index i).
    pub cand: u64,
    /// The mistuning measured, Hz (the leader - 1900).
    pub offset: f64,
    /// The sample just after the stop bit.
    pub img_start: f64,
}

/// `s`: where the start bit begins. The error (≥ 0), or None if it's no VIS. Medians for every window, so a burst
/// over part of a bit doesn't move it; one over whole bits makes them unknown (`known` bit i: bit i readable, bit 7
/// the parity) while the header, and so the picture's exact start, is still found.
fn vis_eval(b: &FBuf, s: f64, tmp: &mut Vec<f32>) -> Option<(f64, i32, u32, f64)> {
    let ms = b.fs / 1000.0;
    if s - 312.0 * ms < 0.0 || s + 300.0 * ms >= b.n() as f64 {
        return None;
    }
    // (a cheap look first: a leader about 1900 Hz, and at least one 1200 Hz framing bit)
    let ml = mean_rng(b, s - 250.0 * ms, s - 5.0 * ms);
    let m0 = mean_rng(b, s + 4.0 * ms, s + 26.0 * ms);
    let m9 = mean_rng(b, s + 274.0 * ms, s + 296.0 * ms);
    if !(ml > 1450.0 && ml < 2350.0) {
        return None;
    }
    if !((m0 > 900.0 && m0 < 1500.0) || (m9 > 900.0 && m9 < 1500.0)) {
        return None;
    }
    // (the short framing windows by median first: most places are turned down before the long leader's median)
    let mb = median_rng(b, s - 308.0 * ms, s - 302.0 * ms, tmp);
    let ms0 = median_rng(b, s + 4.0 * ms, s + 26.0 * ms, tmp);
    let ms9 = median_rng(b, s + 274.0 * ms, s + 296.0 * ms, tmp);
    if ((mb > 850.0 && mb < 1550.0) as i32)
        + ((ms0 > 870.0 && ms0 < 1530.0) as i32)
        + ((ms9 > 870.0 && ms9 < 1530.0) as i32)
        < 2
    {
        return None;
    }
    let l = median_rng(b, s - 250.0 * ms, s - 5.0 * ms, tmp);
    if !((l - 1900.0).abs() <= 250.0) {
        return None;
    }
    {
        // (the leader mostly one tone: half of it or more within ±120 Hz)
        let (i0, i1) = ((s - 250.0 * ms) as i64, (s - 5.0 * ms) as i64);
        let lf = l as f32;
        let inn = (i0..i1).filter(|&i| (b.f[i as usize] - lf).abs() <= 120.0f32).count() as i64;
        if inn * 2 < i1 - i0 {
            return None;
        }
    }
    let rf = l - 700.0; // (1200 Hz, mistuning allowed for)
    let mut e = 0.0;
    let mut frame = 0;
    let d = mb - rf;
    if d.abs() <= 100.0 {
        frame += 1;
    }
    let d = ms0 - rf;
    if d.abs() <= 80.0 {
        frame += 1;
        e += d * d;
    } else {
        e += 80.0 * 80.0;
    }
    let d = ms9 - rf;
    if d.abs() <= 80.0 {
        frame += 1;
        e += d * d;
    } else {
        e += 80.0 * 80.0;
    }
    if frame < 2 {
        return None;
    }
    let (mut c, mut kn) = (0i32, 0u32);
    for i in 0..8 {
        // (7 data bits and the parity: 1 is -100 Hz, 0 +100 Hz)
        let t0 = 30.0 * (i + 1) as f64;
        let t1 = t0 + 30.0;
        let d = median_rng(b, s + (t0 + 4.0) * ms, s + (t1 - 4.0) * ms, tmp) - rf;
        let dev = d.abs() - 100.0;
        if dev.abs() <= 70.0 {
            kn |= 1 << i;
            e += dev * dev;
            if d < 0.0 {
                c |= 1 << i;
            }
        } else {
            e += 70.0 * 70.0;
        }
    }
    Some((e, c, kn, l))
}

fn parity7(v: i32) -> i32 {
    let mut p = 0;
    for i in 0..7 {
        p ^= (v >> i) & 1;
    }
    p
}

/// Even parity; MMSSTV sends Robot 12 B/W as 0x86 (odd), taken too.
fn vis_parity_ok(code: i32) -> bool {
    parity7(code & 0x7F) == ((code >> 7) & 1) || (code & 0xFF) == 0x86
}

fn nmodes() -> usize {
    modes::count().min(64)
}

/// Every mode's bit.
fn all_modes() -> u64 {
    !0u64 >> (64 - nmodes())
}

/// The modes that agree with the readable bits.
fn vis_candidates(code: i32, known: u32) -> u64 {
    let mut m = 0u64;
    let full = (known & 0xFF) == 0xFF;
    let pok = full && vis_parity_ok(code);
    for i in 0..nmodes() {
        let md = &modes::MODES[i];
        if md.is_narrow() {
            continue; // (theirs is the FSK header)
        }
        let v = md.vis;
        let mut bad = 0;
        for k in 0..7 {
            if (known >> k & 1) != 0 && ((v ^ code) >> k & 1) != 0 {
                bad += 1;
            }
        }
        if (known >> 7 & 1) != 0 && !full && parity7(v) != ((code >> 7) & 1) {
            bad += 1;
        }
        // (a parity error: one bit may be wrong)
        if bad == 0 || (full && !pok && bad <= 1) {
            m |= 1u64 << i;
        }
    }
    m
}

fn vis_find_fm(b: &FBuf, from: i64, tmp: &mut Vec<f32>) -> Option<Vis> {
    let ms = b.fs / 1000.0;
    let n = b.n();
    let mut s = from + (312.0 * ms) as i64;
    while s + ((300.0 * ms) as i64) < n {
        let Some((_, mut code, mut known, mut l)) = vis_eval(b, s as f64, tmp) else {
            s += 1;
            continue;
        };
        // (the most readable bits first)
        for t in s + 1..=s + (20.0 * ms) as i64 {
            if let Some((_, c2, k2, l2)) = vis_eval(b, t as f64, tmp)
                && popcount(k2) > popcount(known)
            {
                code = c2;
                known = k2;
                l = l2;
            }
        }
        // (the exact place: the whole header's pattern slid over -15..+25 ms, its errors clipped, so voice bursts
        // can't pull it as they pull a single edge)
        let rf = l - 700.0;
        let mut tm = [0f64; 11];
        let mut use_ = 0u32;
        tm[0] = rf;
        use_ |= 1;
        for i in 0..8 {
            if known >> i & 1 != 0 {
                tm[i + 1] = rf + if (code >> i & 1) != 0 { -100.0 } else { 100.0 };
                use_ |= 1 << (i + 1);
            }
        }
        tm[9] = rf;
        use_ |= 1 << 9;
        let mut best = s;
        let mut bc = 1e300;
        let mut lo = s - (15.0 * ms) as i64;
        let hi = s + (25.0 * ms) as i64;
        if lo < (312.0 * ms) as i64 {
            lo = (312.0 * ms) as i64;
        }
        let mut t = lo;
        while t <= hi && t + ((300.0 * ms) as i64) < n {
            let mut cst = 0.0;
            let l0 = t - (30.0 * ms) as i64;
            for i in l0..t {
                cst += (b.f[i as usize] as f64 - l).abs().min(150.0);
            }
            for k in 0..10 {
                if use_ >> k & 1 == 0 {
                    continue;
                }
                let i0 = t + ((30 * k) as f64 * ms) as i64;
                let i1 = t + ((30 * (k + 1)) as f64 * ms) as i64;
                for i in i0..i1 {
                    cst += (b.f[i as usize] as f64 - tm[k]).abs().min(150.0);
                }
            }
            if cst < bc {
                bc = cst;
                best = t;
            }
            t += 1;
        }
        if let Some((_, c2, k2, l2)) = vis_eval(b, best as f64, tmp) {
            s = best;
            if popcount(k2) >= popcount(known) {
                code = c2;
                known = k2;
                l = l2;
            }
        }
        let complete = (known & 0xFF) == 0xFF && vis_parity_ok(code) && modes::by_vis(code & 0x7F).is_some();
        let mut cand = vis_candidates(code, known);
        if cand == 0 {
            cand = all_modes();
        }
        return Some(Vis {
            narrow: false,
            offset: l - 1900.0,
            img_start: s as f64 + 300.0 * ms,
            cand,
            complete,
            code: if complete { code & 0x7F } else { -1 },
        });
    }
    None
}

// ------------------------------------------------------------------------------- weak-signal VIS (tones) ---

/// Prefix sums of the tone rows: column NB the row's total.
struct TSum {
    r0: i64,
    nr: i64,
    s: Vec<f64>,
}

const TW: usize = NB + 1;

impl TSum {
    fn new(b: &FBuf, mut r0: i64, mut r1: i64) -> Option<TSum> {
        if r0 < 0 {
            r0 = 0;
        }
        if r1 > b.tn {
            r1 = b.tn;
        }
        let nr = r1 - r0;
        if nr <= 0 {
            return None;
        }
        let mut s = vec![0f64; (nr as usize + 1) * TW];
        for i in 0..nr as usize {
            let row = &b.t[(r0 as usize + i) * NB..(r0 as usize + i + 1) * NB];
            let mut tot = 0.0;
            for k in 0..NB {
                s[(i + 1) * TW + k] = s[i * TW + k] + row[k] as f64;
                tot += row[k] as f64;
            }
            s[(i + 1) * TW + NB] = s[i * TW + NB] + tot;
        }
        Some(TSum { r0, nr, s })
    }

    /// The energy of rows [a, b) within ±37.5 Hz of `f` (f < 0: the whole band).
    fn e(&self, a: i64, b: i64, f: f64) -> f64 {
        let (mut a, mut b) = (a - self.r0, b - self.r0);
        if a < 0 {
            a = 0;
        }
        if b > self.nr {
            b = self.nr;
        }
        if b <= a {
            return 0.0;
        }
        let (ra, rb) = (a as usize * TW, b as usize * TW);
        if f < 0.0 {
            return self.s[rb + NB] - self.s[ra + NB];
        }
        let mut k0 = ((f - 37.5 - F0) / DF - 1e-9).ceil() as i64;
        let mut k1 = ((f + 37.5 - F0) / DF + 1e-9).floor() as i64;
        if k0 < 0 {
            k0 = 0;
        }
        if k1 > NB as i64 - 1 {
            k1 = NB as i64 - 1;
        }
        let mut e = 0.0;
        for k in k0..=k1 {
            e += self.s[rb + k as usize] - self.s[ra + k as usize];
        }
        e
    }

    fn frac(&self, a: i64, b: i64, f: f64) -> f64 {
        let t = self.e(a, b, -1.0);
        if t > 0.0 { self.e(a, b, f) / t } else { 0.0 }
    }
}

/// A VIS with its start bit at row `s`, its leader `ob` bins off: the match's score, code and readable bits.
fn vis_tone_eval(q: &TSum, s: i64, ob: i32) -> Option<(f64, i32, u32)> {
    let off = DF * ob as f64;
    let rf = 1200.0 + off;
    let fl = q.frac(s - 250, s - 10, 1900.0 + off);
    if fl < 0.3 {
        return None;
    }
    let f0 = q.frac(s + 10, s + 20, rf);
    let f9 = q.frac(s + 280, s + 290, rf);
    let fb = q.frac(s - 306, s - 304, rf);
    if ((f0 > 0.25) as i32) + ((f9 > 0.25) as i32) + ((fb > 0.1) as i32) < 2 || (f0 <= 0.25 && f9 <= 0.25) {
        return None;
    }
    let mut sc = fl + f0 + f9;
    let (mut c, mut kn) = (0i32, 0u32);
    for i in 0..8i64 {
        let a = s + 30 * (i + 1) + 10;
        let e = s + 30 * (i + 2) - 10;
        let t = q.e(a, e, -1.0);
        if t <= 0.0 {
            continue;
        }
        let e1 = q.e(a, e, 1100.0 + off);
        let e0 = q.e(a, e, 1300.0 + off);
        sc += e1.max(e0) / t;
        if (e1 + e0) / t > 0.2 && (e1 - e0).abs() > 0.35 * (e1 + e0) {
            kn |= 1 << i;
            if e1 > e0 {
                c |= 1 << i;
            }
        }
    }
    Some((sc, c, kn))
}

fn vis_find_tones(b: &FBuf, from: i64) -> Option<Vis> {
    if b.t.is_empty() || b.tn < 700 {
        return None;
    }
    let mut slo = ((from as f64 - b.t0f) / b.tstep).ceil() as i64 + 312;
    let shi = b.tn - 1 - 302;
    if slo < 330 {
        slo = 330;
    }
    if shi < slo {
        return None;
    }
    let q = TSum::new(b, slo - 330, shi + 302)?;
    for s in slo..=shi {
        let tl = q.e(s - 250, s - 10, -1.0);
        if tl <= 0.0 {
            continue;
        }
        let (mut ob, mut fl) = (0i32, 0.0);
        for o in -8..=8 {
            let e = q.e(s - 250, s - 10, 1900.0 + DF * o as f64) / tl;
            if e > fl {
                fl = e;
                ob = o;
            }
        }
        if fl < 0.3 {
            continue;
        }
        if vis_tone_eval(&q, s, ob).is_none() {
            continue;
        }
        // (the whole header's best alignment)
        let (mut best, mut bs) = (s, -1.0);
        let mut t = s - 3;
        while t <= s + 25 && t <= shi {
            if let Some((sc, _, _)) = vis_tone_eval(&q, t, ob)
                && sc > bs
            {
                bs = sc;
                best = t;
            }
            t += 1;
        }
        let Some((_, code, known)) = vis_tone_eval(&q, best, ob) else { continue };
        if (known & 0xFF) != 0xFF || !vis_parity_ok(code) || modes::by_vis(code & 0x7F).is_none() {
            continue;
        }
        // (the mistuning: a parabola through the leader's bins about the peak)
        let mut c0 = q.e(best - 250, best - 10, 1900.0 + DF * ob as f64);
        let (mut cl, mut cr) = (0.0, 0.0);
        {
            let (a, e) = (best - 250 - q.r0, best - 10 - q.r0);
            let k = ((1900.0 + DF * ob as f64 - F0) / DF).round() as i64;
            if k > 0 && k < NB as i64 - 1 && a >= 0 && e <= q.nr {
                let (a, e, k) = (a as usize, e as usize, k as usize);
                let m0 = q.s[e * TW + k] - q.s[a * TW + k];
                cl = q.s[e * TW + k - 1] - q.s[a * TW + k - 1];
                cr = q.s[e * TW + k + 1] - q.s[a * TW + k + 1];
                c0 = m0;
            }
        }
        let den = cl - 2.0 * c0 + cr;
        let mut d = if den < 0.0 { 0.5 * (cl - cr) / den } else { 0.0 };
        if d > 0.5 {
            d = 0.5;
        }
        if d < -0.5 {
            d = -0.5;
        }
        return Some(Vis {
            offset: DF * (ob as f64 + d),
            img_start: b.t0f + (best + 300) as f64 * b.tstep,
            code: code & 0x7F,
            narrow: false,
            complete: true,
            cand: vis_candidates(code, known),
        });
    }
    None
}

// ------------------------------------------------------------------------------- narrow VIS (MMSSTV FSK) ---

/// A narrow mode's FSK header: 1900 Hz 300 ms, 2100 Hz 100 ms, a 1900 Hz start bit of 22 ms, then four six-bit
/// characters, 22 ms a bit, least significant first, 1900 Hz = 1, 2100 Hz = 0: 0x2D, 0x15, the mode byte, the mode
/// byte ^ 0x15. The first line starts right after it.
const NV_BIT: f64 = 22.0;

/// `s`: where the start bit begins. The error, the 24 data bits, which could be read, the leader and the gap.
fn nvis_eval(b: &FBuf, s: f64, tmp: &mut Vec<f32>) -> Option<(f64, u32, u32, f64, f64)> {
    let ms = b.fs / 1000.0;
    if s - 402.0 * ms < 0.0 || s + (NV_BIT * 25.0 + 2.0) * ms >= b.n() as f64 {
        return None;
    }
    // (a cheap look at the means: a leader about 1900 Hz, then some 200 Hz higher for 100 ms)
    let ml = mean_rng(b, s - 380.0 * ms, s - 120.0 * ms);
    let mg = mean_rng(b, s - 85.0 * ms, s - 15.0 * ms);
    if !(ml > 1650.0 && ml < 2150.0) || !(mg - ml > 110.0 && mg - ml < 290.0) {
        return None;
    }
    let l = median_rng(b, s - 380.0 * ms, s - 110.0 * ms, tmp);
    let g = median_rng(b, s - 90.0 * ms, s - 8.0 * ms, tmp);
    if !((l - 1900.0).abs() <= 250.0) || (g - l - 200.0).abs() > 50.0 {
        return None;
    }
    {
        // (the leader mostly one tone)
        let (i0, i1) = ((s - 380.0 * ms) as i64, (s - 110.0 * ms) as i64);
        let lf = l as f32;
        let inn = (i0..i1).filter(|&i| (b.f[i as usize] - lf).abs() <= 80.0f32).count() as i64;
        if inn * 2 < i1 - i0 {
            return None;
        }
    }
    let one = 0.5 * (l + g - 200.0);
    let mid = one + 100.0;
    let mut e = 0.0;
    let d = median_rng(b, s + 4.0 * ms, s + 18.0 * ms, tmp) - one; // (the start bit)
    if d.abs() > 60.0 {
        return None;
    }
    e += d * d;
    let (mut bt, mut kn) = (0u32, 0u32);
    for i in 0..24 {
        let t0 = NV_BIT * (i + 1) as f64;
        let d = median_rng(b, s + (t0 + 5.0) * ms, s + (t0 + NV_BIT - 5.0) * ms, tmp) - mid;
        let dev = d.abs() - 100.0;
        if dev.abs() <= 60.0 {
            kn |= 1 << i;
            e += dev * dev;
            if d < 0.0 {
                bt |= 1 << i;
            }
        } else {
            e += 60.0 * 60.0;
        }
    }
    Some((e, bt, kn, l, g))
}

/// The first two characters must be 0x2D 0x15: 9 or more of their 12 bits readable, at most one wrong.
fn nvis_header_err(bits: u32, known: u32) -> u32 {
    popcount((bits ^ (0x2D | 0x15 << 6)) & known & 0xFFF)
}
fn nvis_header_ok(bits: u32, known: u32) -> bool {
    popcount(known & 0xFFF) >= 9 && nvis_header_err(bits, known) <= 1
}

fn vis_find_narrow(b0: &FBuf, from: i64, tmp: &mut Vec<f32>) -> Option<Vis> {
    let b = fb_for(b0, true);
    let ms = b.fs / 1000.0;
    let n = b.n();
    // (what lies past the buffer's end counts as nothing: the original read past it)
    let fat = |i: i64| -> Option<f64> { if i >= 0 && i < n { Some(b.f[i as usize] as f64) } else { None } };
    let mut s = from + (402.0 * ms) as i64;
    while s + ((NV_BIT * 25.0 + 2.0) * ms) as i64 + 0 < n {
        let Some((_, mut bits, mut known, mut l, mut g)) =
            nvis_eval(b, s as f64, tmp).filter(|r| nvis_header_ok(r.1, r.2))
        else {
            s += 1;
            continue;
        };
        // (the exact place: the 2100 -> 1900 Hz edge and the readable bits, the error clipped, over ±12 ms)
        let (mut best, mut bc) = (s, 1e300);
        for t in s - (12.0 * ms) as i64..=s + (12.0 * ms) as i64 {
            let one = 0.5 * (l + g - 200.0);
            let mut cst = 0.0;
            for i in t - (30.0 * ms) as i64..t {
                if let Some(v) = fat(i) {
                    cst += (v - g).abs().min(150.0);
                }
            }
            for i in t..t + (NV_BIT * ms) as i64 {
                if let Some(v) = fat(i) {
                    cst += (v - one).abs().min(150.0);
                }
            }
            for k in 0..24 {
                if known >> k & 1 == 0 {
                    continue;
                }
                let fk = if (bits >> k & 1) != 0 { one } else { one + 200.0 };
                let i0 = t + (NV_BIT * (k + 1) as f64 * ms) as i64;
                let i1 = t + (NV_BIT * (k + 2) as f64 * ms) as i64;
                for i in i0..i1 {
                    if let Some(v) = fat(i) {
                        cst += (v - fk).abs().min(150.0);
                    }
                }
            }
            if cst < bc {
                bc = cst;
                best = t;
            }
        }
        match nvis_eval(b, best as f64, tmp) {
            Some((_, b2, k2, l2, g2)) if popcount(k2) >= popcount(known) => {
                s = best;
                bits = b2;
                known = k2;
                l = l2;
                g = g2;
            }
            _ => {
                if best != s {
                    s = best; // (the edge's fit wins; the bits read at s kept)
                }
            }
        }
        let c2 = (bits >> 12 & 0x3F) as i32;
        let c3 = (bits >> 18 & 0x3F) as i32;
        if !nvis_header_ok(bits, known) {
            s += (12.0 * ms) as i64; // (not this header)
            s += 1;
            continue;
        }
        let herr = nvis_header_err(bits, known);
        let m = modes::by_vis(NARROW_VIS | c2);
        let full = known == 0xFFFFFF && herr == 0;
        let complete = full && c3 == (c2 ^ 0x15) && m.is_some_and(|m| m.is_narrow());
        let mut cand = 0u64;
        for i in 0..nmodes() {
            let q = &modes::MODES[i];
            if !q.is_narrow() {
                continue;
            }
            let mb = q.vis & 0x3F;
            let ok =
                ((mb ^ c2) as u32 & (known >> 12) & 0x3F) == 0 && ((mb ^ 0x15 ^ c3) as u32 & (known >> 18) & 0x3F) == 0;
            if ok || !complete {
                cand |= if ok { 1u64 << i } else { 0 };
            }
        }
        return Some(Vis {
            narrow: true,
            offset: 0.5 * ((l - 1900.0) + (g - 2100.0)),
            img_start: s as f64 + NV_BIT * 25.0 * ms,
            complete,
            code: if complete { NARROW_VIS | c2 } else { -1 },
            cand,
        });
    }
    None
}

/// The next header from sample `from`: the VIS on the discriminator (exact timing, robust against voice QRM) and on
/// the tone powers (far weaker signals), the earlier winning; and the narrow modes' FSK header.
pub fn vis_find(b: &FBuf, from: i64) -> Option<Vis> {
    let mut tmp = Vec::new();
    // (the FSK header is 952 ms long, the VIS 610 ms: the live receiver looks again from 650 ms before the newest
    // audio, so the narrow search starts that much earlier)
    let nfrom = from - (0.650 * b.fs) as i64;
    let w = vis_find_wide(b, from, &mut tmp);
    let nv = vis_find_narrow(b, nfrom.max(0), &mut tmp);
    match (w, nv) {
        (w, Some(n)) if w.is_none_or(|w| n.img_start < w.img_start) => Some(n),
        (w, _) => w,
    }
}

fn vis_find_wide(b: &FBuf, from: i64, tmp: &mut Vec<f32>) -> Option<Vis> {
    let a = vis_find_fm(b, from, tmp);
    let t = vis_find_tones(b, from);
    match (a, t) {
        (None, None) => None,
        (Some(mut a), Some(t)) => {
            let tol = 0.03 * b.fs;
            if (a.img_start - t.img_start).abs() < tol {
                // (the same header)
                if !a.complete {
                    a.code = t.code;
                    a.complete = true;
                    a.cand = t.cand;
                }
                return Some(a);
            }
            Some(if a.img_start < t.img_start { a } else { t })
        }
        (a, t) => a.or(t),
    }
}

// ------------------------------------------------------------------------------------------------------ sync ---

/// Prefix sums of a soft "is this sync" (1 at 1200 Hz, 0 at 1500 Hz), and the matched filter.
struct SyncBox {
    r0: i64,
    r1: i64,
    w: i64,
    s: Vec<f64>,
    v: Option<Vec<f32>>,
}

/// A matched filter for the sync tone on the discriminator's baseband: for every window of `w` samples from r0 + i,
/// |the baseband turned to the sync tone, summed|² / (w · its energy). 1 for a clean pulse, about 1/(w · 2 kHz) for
/// noise: it keeps working far below the FM threshold, where the discriminator gives only clicks.
fn tone_sync(b: &FBuf, r0: i64, r1: i64, w: i64, off: f64, fsync: f64) -> Option<Vec<f32>> {
    let nr = r1 - r0;
    if !b.has_y() || nr <= w || w < 1 {
        return None;
    }
    let nr = nr as usize;
    let mut zr = vec![0f32; nr];
    let mut zi = vec![0f32; nr];
    let wf = -2.0 * PI * (fsync + off - b.fc) / b.fs;
    let (mut pr, mut pi, cr, ci) = (1.0f64, 0.0f64, wf.cos(), wf.sin());
    for i in 0..nr {
        let yr = b.y[2 * (r0 as usize + i)] as f64;
        let yi = b.y[2 * (r0 as usize + i) + 1] as f64;
        zr[i] = (yr * pr - yi * pi) as f32;
        zi[i] = (yr * pi + yi * pr) as f32;
        let t = pr * cr - pi * ci;
        pi = pr * ci + pi * cr;
        pr = t;
        if (i & 1023) == 0 {
            let m = 1.0 / pr.hypot(pi);
            pr *= m;
            pi *= m;
        }
    }
    // (coherent over 5 ms at most: a 50 Hz mistuning then costs under 20 %; the rest of the window summed in power)
    let mut wc = (0.005 * b.fs).round() as i64;
    if wc > w {
        wc = w;
    }
    let wcu = wc as usize;
    let mut v = vec![0f32; nr];
    let (mut c_r, mut c_i, mut e) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..nr {
        c_r += zr[i] as f64;
        c_i += zi[i] as f64;
        e += zr[i] as f64 * zr[i] as f64 + zi[i] as f64 * zi[i] as f64;
        if i >= wcu {
            let j = i - wcu;
            c_r -= zr[j] as f64;
            c_i -= zi[j] as f64;
            e -= zr[j] as f64 * zr[j] as f64 + zi[j] as f64 * zi[j] as f64;
        }
        if i as i64 >= wc - 1 && e > 1e-20 {
            let x = (c_r * c_r + c_i * c_i) / (wc as f64 * e);
            v[i + 1 - wcu] = (if x > 1.0 { 1.0 } else { x }) as f32;
        }
    }
    if w > wc {
        // (v[p] = the coherent values' mean over [p, p + w - wc])
        let l = (w - wc + 1) as usize;
        let mut acc = 0.0f64;
        for i in 0..nr {
            acc += v[i] as f64;
            if i >= l {
                acc -= zr[i - l] as f64; // (zr reused: the coherent values that left)
            }
            zr[i] = v[i];
            if i + 1 >= l {
                v[i + 1 - l] = (acc / l as f64) as f32;
            }
        }
        for i in (nr as i64 - l as i64 + 1)..nr as i64 {
            if i >= 0 {
                v[i as usize] = 0.0;
            }
        }
    }
    Some(v)
}

/// |the baseband turned to the sync tone + off, summed|² / (len · energy) over [p, p + len): 1 for a clean tone;
/// None outside the buffer.
fn sync_purity(b: &FBuf, p: i64, len: i64, off: f64, fsync: f64) -> Option<f64> {
    if !b.has_y() || p < 0 || p + len > b.n() || len < 4 {
        return None;
    }
    let w = -2.0 * PI * (fsync + off - b.fc) / b.fs;
    let (mut cr, mut ci, mut e) = (0.0, 0.0, 0.0);
    for i in 0..len {
        let yr = b.y[2 * (p + i) as usize] as f64;
        let yi = b.y[2 * (p + i) as usize + 1] as f64;
        let (c, s) = ((w * i as f64).cos(), (w * i as f64).sin());
        cr += yr * c - yi * s;
        ci += yr * s + yi * c;
        e += yr * yr + yi * yi;
    }
    if e > 1e-20 { Some((cr * cr + ci * ci) / (len as f64 * e)) } else { None }
}

/// The mistuning from the sync pulses' spectrum: the power at the sync tone + f, summed over the pulses (from p[i],
/// `len` samples each), peaks at the true offset. Unlike the discriminator's mean it isn't pulled towards the band's
/// middle by noise. None: no baseband, or no clear peak.
fn sync_spectrum_offset(b: &FBuf, p: &[f64], len: i64, fsync: f64) -> Option<f64> {
    if !b.has_y() || p.len() < 8 || len < 8 {
        return None;
    }
    const NF: usize = 141; // (-350 .. +350 Hz in 5 Hz steps)
    let mut pw = [0f64; NF];
    for (k, pk) in pw.iter_mut().enumerate() {
        let f = -350.0 + 5.0 * k as f64;
        let w = -2.0 * PI * (fsync + f - b.fc) / b.fs;
        let (sr, si) = (w.cos(), w.sin());
        let mut acc = 0.0;
        for &pi_ in p {
            let q = pi_.round() as i64;
            if q < 0 || q + len > b.n() {
                continue;
            }
            let (mut cr, mut ci, mut er, mut ei) = (0.0, 0.0, 1.0f64, 0.0f64);
            let y = &b.y[2 * q as usize..];
            for j in 0..len as usize {
                let (yr, yi) = (y[2 * j] as f64, y[2 * j + 1] as f64);
                cr += yr * er - yi * ei;
                ci += yr * ei + yi * er;
                let t = er * sr - ei * si;
                ei = er * si + ei * sr;
                er = t;
            }
            acc += cr * cr + ci * ci;
        }
        *pk = acc;
    }
    let (mut m, mut mean) = (0usize, 0.0);
    for k in 0..NF {
        if pw[k] > pw[m] {
            m = k;
        }
        mean += pw[k] / NF as f64;
    }
    if m == 0 || m == NF - 1 || pw[m] < 2.0 * mean {
        return None; // (the edge, or no clear tone)
    }
    let d = pw[m - 1] - 2.0 * pw[m] + pw[m + 1];
    let frac = if d < 0.0 { 0.5 * (pw[m - 1] - pw[m + 1]) / d } else { 0.0 };
    Some(-350.0 + 5.0 * (m as f64 + frac))
}

/// The median (sorted; of an even count, the middle two's mean).
fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { 0.5 * (v[n / 2 - 1] + v[n / 2]) }
}

/// Purity to S/N in 2.5 kHz (dB). Noise alone gives about 1/(len · B), B the discriminator filter's noise bandwidth;
/// the rest is S/(S+N) over B (calibrated on simulated channels).
const PURITY_B: f64 = 2400.0;
fn purity_snr(v: f64, len: i64, fs: f64) -> f64 {
    let v0 = fs / (len as f64 * PURITY_B);
    let mut x = (v - v0) / (1.0 - v0);
    if x < 1e-3 {
        x = 1e-3;
    }
    if x > 0.999 {
        x = 0.999;
    }
    10.0 * (x / (1.0 - x) * PURITY_B / 2500.0).log10() - 2.0
}

const SB_TONE_GAIN: f64 = 2.5;

impl SyncBox {
    /// `fsync`, `fblack`: the mode's sync and black (wide 1200/1500, narrow 1900/2044).
    fn new(b: &FBuf, mut r0: i64, mut r1: i64, w: i64, off: f64, fsync: f64, fblack: f64) -> SyncBox {
        if r0 < 0 {
            r0 = 0;
        }
        if r1 > b.n() {
            r1 = b.n();
        }
        if r1 < r0 {
            r1 = r0;
        }
        let mut s = vec![0f64; (r1 - r0 + 1) as usize];
        for i in r0..r1 {
            let mut x = (fblack + off - b.f[i as usize] as f64) / (fblack - fsync);
            if x < 0.0 {
                x = 0.0;
            }
            if x > 1.0 {
                x = 1.0;
            }
            s[(i - r0 + 1) as usize] = s[(i - r0) as usize] + x;
        }
        let v = tone_sync(b, r0, r1, w, off, fsync);
        SyncBox { r0, r1, w, s, v }
    }

    /// How much of the window of `w` from p looks like sync.
    fn at(&self, p: i64) -> f64 {
        if p < self.r0 || p + self.w > self.r1 {
            return 0.0;
        }
        let i = (p - self.r0) as usize;
        let mut v = (self.s[i + self.w as usize] - self.s[i]) / self.w as f64;
        if let Some(vv) = &self.v {
            // (the matched filter, lifted (monotonically: its peak stays put) so a weak pulse still reaches the FM
            // thresholds; under 1, so on a strong signal the FM measure still decides where the pulse is)
            let mut t = vv[i] as f64;
            let g = SB_TONE_GAIN;
            t = 0.95 * g * t / (1.0 + (g - 1.0) * t);
            if t > v {
                v = t;
            }
        }
        v
    }

    /// The best place in [lo, hi] and its value (-1 and -1: none).
    fn peak(&self, lo: i64, hi: i64) -> (i64, f64) {
        let (mut best, mut bv) = (-1i64, -1.0f64);
        let mut p = lo;
        while p <= hi {
            let v = self.at(p);
            if v > bv {
                bv = v;
                best = p;
            }
            p += 1;
        }
        (best, bv)
    }
}

/// Without a VIS: a periodic sync pattern of mode `m` from `from`; where its first line starts.
pub fn sync_find(b0: &FBuf, m: &Mode, from: i64, off: f64) -> Option<f64> {
    let b = fb_for(b0, m.is_narrow());
    let ms = b.fs / 1000.0;
    let ln = m.line_ms() * ms;
    let si = m.sync_seg();
    let mut w = (m.seg[si].ms * ms).round() as i64;
    if w < 1 {
        w = 1;
    }
    let sb = SyncBox::new(b, from, b.n(), w, off, m.f_sync(), m.f_black());
    let mut p = from;
    while p + ((3.0 * ln) as i64) < b.n() {
        if sb.at(p) < 0.7 {
            p += 1;
            continue;
        }
        let (q1, v1) = sb.peak(p + (0.99 * ln) as i64, p + (1.01 * ln) as i64);
        let (q2, v2) = sb.peak(p + (1.98 * ln) as i64, p + (2.02 * ln) as i64);
        if v1 < 0.7 || v2 < 0.7 || q1 < 0 || q2 < 0 {
            p += 1;
            continue;
        }
        let (pk, _) = sb.peak(p, p + w / 2);
        let mut t0 = pk as f64 - (m.pre_sync_ms + m.seg_start_ms(si)) * ms;
        while t0 < 0.0 {
            t0 += ln; // (before the recording: a whole line later)
        }
        return Some(t0);
    }
    None
}

// -------------------------------------------------------------------------------------- damaged VIS fixed ---

/// How well the sync pulses after t0 fit mode m over its first K lines: hits where they should be, less pulses half
/// way between.
fn sync_fit(sb: &SyncBox, m: &Mode, t0: f64, ms: f64, k_lines: usize) -> f64 {
    let ln = m.line_ms() * ms;
    let mut pos = [0f64; 64];
    let (mut np, mut hits, mut extra) = (0usize, 0i32, 0i32);
    for k in 0..k_lines {
        for j in 0..m.seg.len() {
            if np >= pos.len() {
                break;
            }
            if m.seg[j].kind == SegType::Sync {
                pos[np] = t0 + (m.pre_sync_ms + m.seg_start_ms(j)) * ms + k as f64 * ln;
                np += 1;
            }
        }
    }
    for i in 0..np {
        let w = 3.0 * ms + 0.002 * (pos[i] - t0);
        let (_, v) = sb.peak((pos[i] - w) as i64, (pos[i] + w) as i64);
        hits += (v >= 0.6) as i32;
        if i + 1 < np {
            let q = 0.5 * (pos[i] + pos[i + 1]);
            let (_, v) = sb.peak((q - 3.0 * ms) as i64, (q + 3.0 * ms) as i64);
            extra += (v >= 0.6) as i32;
        }
    }
    if np != 0 { (hits - extra) as f64 / np as f64 } else { -1.0 }
}

/// What resolving a header's mode came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resolved {
    Mode(&'static Mode),
    /// Not enough audio yet.
    Wait,
    /// No mode fits.
    None,
}

/// A damaged header: the mode from the sync pulses of the first lines (the readable bits only a bonus: a strong voice
/// burst can flip a bit, not only blur it). `final_`: decide with the audio there is.
pub fn vis_resolve(b0: &FBuf, v: &Vis, final_: bool) -> Resolved {
    let b = fb_for(b0, v.narrow);
    let ms = b.fs / 1000.0;
    let t0 = v.img_start;
    let mut need = 0.0;
    let nm = nmodes();
    let mut cls = 0u64;
    for i in 0..nm {
        if modes::MODES[i].is_narrow() == v.narrow {
            cls |= 1u64 << i;
        }
    }
    let all = (v.cand & cls) == cls;
    for i in 0..nm {
        let m = &modes::MODES[i];
        if cls >> i & 1 == 0 {
            continue;
        }
        let e = (m.pre_sync_ms + 6.0 * m.line_ms()) * ms + 20.0 * ms;
        if e > need {
            need = e;
        }
    }
    if b.n() < (t0 + need) as i64 {
        if !final_ {
            return Resolved::Wait; // (six lines of the slowest)
        }
        need = b.n() as f64 - t0;
    }
    // (the shortest sync: Martin's 4.86 ms; narrow: MC-N's 8 ms)
    let w = ((if v.narrow { 7.5 } else { 4.5 }) * ms).round() as i64;
    let sb = SyncBox::new(
        b,
        (t0 - 20.0 * ms) as i64,
        (t0 + need + 20.0 * ms) as i64,
        w,
        v.offset,
        if v.narrow { N_SYNC } else { modes::F_SYNC },
        if v.narrow { N_BLACK } else { modes::F_BLACK },
    );
    let mut best: Option<&'static Mode> = None;
    let (mut bs, mut bfit) = (-1e9, -1.0);
    for i in 0..nm {
        let m = &modes::MODES[i];
        if cls >> i & 1 == 0 {
            continue;
        }
        // (a VIS whose parity holds can be misread only into a code two bits away; the FSK header has no parity)
        if !v.narrow && v.complete && v.code >= 0 {
            let a = v.code | parity7(v.code) << 7;
            let c = m.vis | parity7(m.vis) << 7;
            if popcount((a ^ c) as u32) > 2 {
                continue;
            }
        }
        let mut k = 6usize;
        while k > 3 && (m.pre_sync_ms + k as f64 * m.line_ms()) * ms > need {
            k -= 1;
        }
        if (m.pre_sync_ms + k as f64 * m.line_ms()) * ms > need + 20.0 * ms {
            continue; // (too little audio for it)
        }
        let fit = sync_fit(&sb, m, t0, ms, k);
        let sc = fit + if !all && (v.cand >> i & 1) != 0 { 0.25 } else { 0.0 };
        if sc > bs + 1e-9 {
            // (the same timing (S1/S3 ...): the first)
            bs = sc;
            bfit = fit;
            best = Some(m);
        }
    }
    match best {
        Some(m) if bfit >= 0.5 => Resolved::Mode(m),
        _ => Resolved::None,
    }
}

// -------------------------------------------------------------------------------------------- auto detection ---

/// A sync pulse: where it starts and how long it is (samples).
#[derive(Clone, Copy, Debug)]
struct Pulse {
    s: i64,
    len: f64,
}

const MAXP: usize = 4096;

fn find_pulses(b: &FBuf, from: i64, off: f64, narrow: bool, p: &mut Vec<Pulse>) {
    // (wide: under 1350 Hz; narrow: the 1900 Hz sync between 1800 Hz and the 2044 Hz black)
    let ms = b.fs / 1000.0;
    let thr = (if narrow { 1972.0 } else { 1350.0 }) + off;
    let lo = if narrow { 1800.0 + off } else { -1e9 };
    let h = (0.5 * ms) as i64 + 1;
    let mut start = -1i64;
    let mut i = from + h;
    while i < b.n() - h && p.len() < MAXP {
        let a = (b.p[(i + h) as usize] - b.p[(i - h) as usize]) / (2 * h) as f64; // (a 1 ms mean)
        let inn = a < thr && a > lo;
        if inn && start < 0 {
            start = i;
        } else if !inn && start >= 0 {
            let len = (i - start) as f64;
            // (narrow: 8 or 9 ms syncs only; dark parts of a picture dip under 1972 Hz in noise)
            if if narrow { len >= 5.5 * ms && len <= 14.0 * ms } else { len >= 3.5 * ms && len <= 24.0 * ms } {
                p.push(Pulse { s: start, len });
            }
            start = -1;
        }
        i += 1;
    }
}

/// How well the tones of the line starting at `ls` match the mode (lower: better).
fn tone_error(b: &FBuf, m: &Mode, ls: f64, off: f64) -> f64 {
    let ms = b.fs / 1000.0;
    let (mut e, mut k) = (0.0, 0);
    for (j, g) in m.seg.iter().enumerate() {
        if g.kind == SegType::Scan || g.ms < 1.0 {
            continue;
        }
        let a = ls + m.seg_start_ms(j) * ms;
        let d = g.ms * ms;
        let v = mean_rng(b, a + 0.2 * d, a + 0.8 * d);
        if v.is_nan() {
            continue;
        }
        e += (v - (g.freq + off)).abs();
        k += 1;
    }
    if k != 0 { e / k as f64 } else { 1e9 }
}

/// Weak signals: sync pulses from the matched filter. Runs above half their peak give the pulse (a window of W is at
/// half power 0.29 W before the start and 0.71 W before the end). Where both finders saw a pulse the
/// discriminator's wins, unless it's only a fragment (clicks cut it).
fn find_pulses_tone(b: &FBuf, from: i64, off: f64, fsync: f64, p: &mut Vec<Pulse>) {
    let ms = b.fs / 1000.0;
    // (narrow: 7 ms, so the 2044 Hz black, only 144 Hz away, doesn't pass for sync)
    let nar = fsync == N_SYNC;
    let w = ((if nar { 7.0 } else { 4.0 }) * ms).round() as i64;
    let lmin = (if nar { 5.5 } else { 3.5 }) * ms;
    let lmax = (if nar { 14.0 } else { 24.0 }) * ms;
    let from = from.max(0);
    let Some(v) = tone_sync(b, from, b.n(), w, off, fsync) else { return };
    let nr = b.n() - from - w;
    let mut q: Vec<Pulse> = Vec::new();
    let mut i = 0i64;
    while i < nr && q.len() < MAXP {
        if v[i as usize] < 0.4f32 {
            i += 1;
            continue;
        }
        let mut e = i;
        let mut mx = 0f32;
        while e < nr && v[e as usize] >= 0.15f32 {
            if v[e as usize] > mx {
                mx = v[e as usize];
            }
            e += 1;
        }
        let (mut a, mut z) = (i, e);
        while a < e && v[a as usize] < 0.5f32 * mx {
            a += 1;
        }
        while z > a && v[(z - 1) as usize] < 0.5f32 * mx {
            z -= 1;
        }
        let st = (from + a) as f64 + 0.29 * w as f64;
        let len = (z - a) as f64 + 0.41 * w as f64;
        i = e + 1;
        if len < lmin || len > lmax {
            continue;
        }
        // (a pulse, not a carrier fluttering near the sync tone: little of it just before and after)
        let g = (3.0 * ms).round() as i64;
        let (b0, a1) = (a - w - g, z + w);
        if b0 < 0 || a1 + g > nr {
            continue;
        }
        let (mut sbf, mut saf) = (0.0f64, 0.0f64);
        for t in 0..g {
            sbf += v[(b0 + t) as usize] as f64;
            saf += v[(a1 + t) as usize] as f64;
        }
        if sbf / g as f64 > 0.5 * mx as f64 || saf / g as f64 > 0.5 * mx as f64 {
            continue;
        }
        q.push(Pulse { s: st.round() as i64, len });
    }
    // (the discriminator's fragments inside a longer tone pulse dropped, then tone pulses already there)
    let overlap = |x: &Pulse, y: &Pulse| (x.s as f64) < y.s as f64 + y.len && (y.s as f64) < x.s as f64 + x.len;
    p.retain(|pi| !q.iter().any(|qj| overlap(pi, qj) && pi.len < 0.8 * qj.len));
    let n0 = p.len();
    for qj in &q {
        if p.len() >= MAXP {
            break;
        }
        if !p[..n0].iter().any(|pi| overlap(pi, qj)) {
            p.push(*qj);
        }
    }
    // (back into time order: an insertion sort, stable)
    for i in 1..p.len() {
        let t = p[i];
        let mut j = i;
        while j > 0 && p[j - 1].s > t.s {
            p[j] = p[j - 1];
            j -= 1;
        }
        p[j] = t;
    }
}

/// Without a VIS and not knowing the mode: a regular train of sync pulses (ten or more) and the mode whose timing
/// matches it; where its first line starts.
pub fn auto_find(b: &FBuf, from: i64, off: f64) -> Option<(&'static Mode, f64)> {
    let mut pw = Vec::new();
    find_pulses(b, from, off, false, &mut pw);
    find_pulses_tone(b, from, off, modes::F_SYNC, &mut pw);
    let bn = fb_for(b, true);
    let mut pn = Vec::new();
    find_pulses(bn, from, off, true, &mut pn);
    find_pulses_tone(bn, from, off, N_SYNC, &mut pn);
    let ms = b.fs / 1000.0;
    let mut best: Option<(&'static Mode, usize, bool)> = None; // (mode, first pulse, narrow list)
    let mut bestn = 0;
    let mut bestscore = 7.0; // (some 8 clean periods at least)
    for mi in 0..modes::count() {
        let m = &modes::MODES[mi];
        let nar = m.is_narrow();
        // (the same timing as an earlier mode (S3 = S1 ...): no telling them apart without a VIS)
        let dup = (0..mi).any(|k| {
            let o = &modes::MODES[k];
            o.is_narrow() == nar
                && (o.line_ms() - m.line_ms()).abs() < 0.01
                && o.sync_count() == m.sync_count()
                && o.height >= m.height
        });
        if dup {
            continue;
        }
        let p = if nar { &pn } else { &pw };
        let np = p.len();
        let sp = m.line_ms() * ms / m.sync_count() as f64;
        let sl = m.seg[m.sync_seg()].ms * ms;
        // (narrow: the narrow discriminator's longer filter and the black close by make the pulses look some 3 ms
        // longer; the period tells MC (8 ms) from MP (9 ms) anyway)
        let ltol = if nar { 4.5 * ms } else { (1.5 * ms).max(0.35 * sl) };
        for i in 0..np {
            if (p[i].len - sl).abs() > ltol {
                continue;
            }
            let (mut cnt, mut last, mut miss) = (1usize, i, 0i32);
            for j in i + 1..np {
                let d = (p[j].s - p[last].s) as f64;
                if d > 3.5 * sp {
                    break;
                }
                let k = (d / sp + 0.5).floor();
                if k < 1.0 || (d - k * sp).abs() > 1.5 * ms + 0.003 * k * sp {
                    continue;
                }
                if (p[j].len - sl).abs() > ltol {
                    continue;
                }
                if nar && cnt == 1 && k != 1.0 {
                    break; // (narrow: a train starts with two neighbours (not in the FSK header))
                }
                cnt += 1;
                miss += k as i32 - 1;
                last = j;
            }
            // (missing pulses cost: a Robot 72 train mustn't pass for Robot 36 with every other pulse missing)
            let mut score = cnt as f64 - 0.7 * miss as f64;
            if nar && cnt >= 10 {
                // (narrow: MP110-N's lines are two of MC110-N's plus 1 ms; pulses half way between those of the train
                // say it's the faster mode)
                let mut extra = 0;
                for j in i + 1..last {
                    let d = (p[j].s - p[i].s) as f64;
                    let k = (d / sp).floor();
                    if (d - (k + 0.5) * sp).abs() < 1.5 * ms + 0.003 * k * sp {
                        extra += 1;
                    }
                }
                score -= extra as f64;
            }
            if cnt >= 10 && score > bestscore {
                bestscore = score;
                bestn = cnt;
                best = Some((m, i, nar));
            }
            if cnt >= 10 {
                break; // (this mode's first good train is enough)
            }
        }
    }
    let (m, first, nar) = best.filter(|_| bestn >= 10)?;
    let p = if nar { &pn } else { &pw };
    let ps = p[first].s as f64;
    let si = m.sync_seg();
    let ns = m.sync_count();
    let mut ls = ps - m.seg_start_ms(si) * ms; // (the pulse: a line's first sync)
    if ns > 1 {
        // (Robot 36: the even (R-Y) or the odd (B-Y) half?)
        let sp = m.line_ms() * ms / ns as f64;
        let (mut e0, mut e1) = (0.0, 0.0);
        for k in 0..4usize {
            e0 += tone_error(b, m, ls + (k * ns) as f64 * sp, off);
            e1 += tone_error(b, m, ls - sp + ((k + 1) * ns) as f64 * sp, off);
        }
        if e1 < e0 {
            ls += sp; // (from the next even line)
        }
    }
    let mut t0 = ls - m.pre_sync_ms * ms;
    // (before the recording's start: a whole line later; 0 put the line grid out of step)
    while t0 < 0.0 {
        t0 += m.line_ms() * ms;
    }
    Some((m, t0))
}

// ------------------------------------------------------------------------------------------------- line fit ---

/// A robust fit T = a + b·K: Theil-Sen to start, then least squares on the inliers. (inliers, a, b); None if there
/// were no pairs to start from.
fn fit_robust(k: &[i64], t: &[f64], tol: f64) -> Option<(usize, f64, f64)> {
    let n = k.len();
    if n < 2 {
        return None;
    }
    let mut tmp = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            if k[j] - k[i] >= 4 {
                tmp.push((t[j] - t[i]) / (k[j] - k[i]) as f64);
            }
        }
    }
    if tmp.is_empty() {
        return None;
    }
    let mut bb = median(&mut tmp);
    let mut r: Vec<f64> = (0..n).map(|i| t[i] - bb * k[i] as f64).collect();
    let mut aa = median(&mut r);
    let mut cnt = 0usize;
    for _ in 0..2 {
        let (mut sk, mut st, mut skk, mut skt) = (0.0, 0.0, 0.0, 0.0);
        cnt = 0;
        for i in 0..n {
            if (t[i] - (aa + bb * k[i] as f64)).abs() > tol {
                continue;
            }
            sk += k[i] as f64;
            st += t[i];
            skk += k[i] as f64 * k[i] as f64;
            skt += k[i] as f64 * t[i];
            cnt += 1;
        }
        let den = cnt as f64 * skk - sk * sk;
        if cnt < 2 || den <= 0.0 {
            break;
        }
        bb = (cnt as f64 * skt - sk * st) / den;
        aa = (st - bb * sk) / cnt as f64;
    }
    Some((cnt, aa, bb))
}

// ------------------------------------------------------------------------------------------- noise removal ---

fn med3(mut a: i32, mut b: i32, c: i32) -> i32 {
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    if b > c {
        b = c;
    }
    if a > b { a } else { b }
}

/// Interference hits a picture along its lines (time runs along a line), so a damaged pixel stands out from those
/// above and below it, sent a whole line apart. A pixel takes the vertical median only if it's an outlier both
/// vertically and horizontally: thin vertical lines (equal up and down) and thin horizontal ones (equal left and
/// right) are left alone.
fn despeckle(pl: &mut [u8], w: usize, h: usize, thr: i32, rows_ok: &[bool]) {
    let mut src = vec![0u8; w * h];
    for _ in 0..2 {
        src.copy_from_slice(&pl[..w * h]);
        for y in 1..h.saturating_sub(1) {
            if !rows_ok[y - 1] || !rows_ok[y] || !rows_ok[y + 1] {
                continue;
            }
            let (u, c, d) = (&src[(y - 1) * w..y * w], &src[y * w..(y + 1) * w], &src[(y + 1) * w..(y + 2) * w]);
            for x in 1..w.saturating_sub(1) {
                let p = c[x] as i32;
                let mv = med3(u[x] as i32, p, d[x] as i32);
                let mh = med3(c[x - 1] as i32, p, c[x + 1] as i32);
                if (p - mv).abs() > thr && (p - mh).abs() > thr {
                    pl[y * w + x] = mv as u8;
                }
            }
        }
    }
}

// --------------------------------------------------------------------------------------------------- decode ---

/// What a decode measured.
#[derive(Clone, Debug, PartialEq)]
pub struct RxInfo {
    /// Sync pulses in the final fit.
    pub syncs: usize,
    /// The line period measured.
    pub line_ms: f64,
    /// The sender's clock against ours.
    pub clock_ppm: f64,
    /// The sample where the picture ends.
    pub end: f64,
    /// The last line a sync pulse was seen on (-1: none).
    pub last_sync: i64,
    /// The mistuning used (measured on the syncs when none was given).
    pub offset: f64,
    /// Signal to noise in 2.5 kHz, dB, from the sync pulses (NaN: not known).
    pub snr: f64,
    /// Each line's: its sync pulse's S/N, dB + 20 (1..80; 0 not known).
    pub lq: Vec<u8>,
}

/// QRM specks taken out.
pub const NR: u32 = 1;

/// One picture whose first line starts at sample `t0` (after the header); `off` the mistuning from the header, NaN:
/// measured on the sync pulses.
pub fn decode(b0: &FBuf, m: &Mode, t0: f64, off: f64, flags: u32) -> (Image, RxInfo) {
    let b = fb_for(b0, m.is_narrow());
    let ms = b.fs / 1000.0;
    let ln = m.line_ms() * ms; // (the nominal line, samples)
    let si = m.sync_seg();
    let hh = m.nlines(); // (lines transmitted)
    let wd = m.width;
    let sync_in_line = m.seg_start_ms(si);
    let mut w = (m.seg[si].ms * ms).round() as i64;
    if w < 1 {
        w = 1;
    }
    // (no VIS: the mistuning measured on the sync pulses; narrow modes always, as 1 Hz is a grey level there and noise
    // pulls their header's 1900 Hz leader towards the band's middle)
    let vis_off = !off.is_nan();
    let measure_off = !vis_off || m.is_narrow();
    let mut off = if vis_off { off } else { 0.0 };
    let (fsync, fblack, fwhite) = (m.f_sync(), m.f_black(), m.f_white());
    let sb = SyncBox::new(b, (t0 - 50.0 * ms) as i64, (t0 + (hh + 2) as f64 * ln * 1.02) as i64, w, off, fsync, fblack);

    // (the model: line k's sync starts at a + bb·k)
    let mut a = t0 + (m.pre_sync_ms + sync_in_line) * ms;
    let mut bb = ln;
    let mut win = 0.03 * ln;
    if win < 4.0 * ms {
        win = 4.0 * ms;
    }
    let mut kk: Vec<i64> = Vec::new();
    let mut tt: Vec<f64> = Vec::new();
    let mut last_sync = -1i64;
    let (mut sk, mut st, mut skk, mut skt) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);

    // Pass 1: the sync pulses tracked line by line.
    for k in 0..hh as i64 {
        let pred = a + bb * k as f64;
        let (p, v) = sb.peak((pred - win) as i64, (pred + win) as i64);
        if p < 0 || v < 0.6 {
            continue;
        }
        last_sync = k;
        kk.push(k);
        tt.push(p as f64);
        let np = kk.len() as f64;
        sk += k as f64;
        st += p as f64;
        skk += k as f64 * k as f64;
        skt += k as f64 * p as f64;
        if kk.len() >= 8 && kk[kk.len() - 1] - kk[0] >= 8 {
            let den = np * skk - sk * sk;
            let nb = (np * skt - sk * st) / den;
            if (nb / ln - 1.0).abs() < 0.01 {
                bb = nb;
                a = (st - bb * sk) / np;
            }
        } else {
            a = st / np - bb * sk / np; // (the nominal slope kept, the offset fixed)
        }
    }
    let np = kk.len();

    // Pass 2: a robust final fit: the slant corrected.
    let mut used = 0usize;
    if np >= 8 {
        match fit_robust(&kk, &tt, 1.5 * ms) {
            Some((u, fa, fb)) if u >= 8 && (fb / ln - 1.0).abs() < 0.01 => {
                used = u;
                a = fa;
                bb = fb;
            }
            _ => used = 0,
        }
    }
    let fits = |i: usize| (tt[i] - (a + bb * kk[i] as f64)).abs() <= 1.5 * ms;
    if used >= 8 {
        // (the last line whose sync fits the model: another station's pulses at another line rate mustn't keep a
        // finished picture going)
        let mut inn = vec![false; hh];
        for i in 0..np {
            if fits(i) {
                inn[kk[i] as usize] = true;
            }
        }
        let mut ls = -1i64;
        for k in 0..hh as i64 {
            if !inn[k as usize] {
                continue;
            }
            let mut run = 0;
            for j in k - 4..=k {
                if j >= 0 && inn[j as usize] {
                    run += 1;
                }
            }
            if run >= 3 || k < 4 {
                ls = k; // (odd coincidences don't count)
            }
        }
        last_sync = ls;
    }
    if measure_off && np >= 8 {
        // (from the spectrum of the sync pulses that fit; without the baseband, the mean frequency in their middle
        // (pulled towards the band's middle in heavy noise))
        let mut ps = Vec::new();
        let mut len = (0.8 * w as f64).round() as i64;
        let cap = (0.015 * b.fs).round() as i64;
        if len > cap {
            len = cap;
        }
        let (mut acc, mut cnt) = (0.0, 0);
        for i in 0..np {
            if (tt[i] - (a + bb * kk[i] as f64)).abs() > 1.5 * ms {
                continue;
            }
            ps.push(a + bb * kk[i] as f64 + 0.1 * w as f64);
            let v = mean_rng(b, tt[i] + 0.2 * w as f64, tt[i] + 0.8 * w as f64);
            if !v.is_nan() {
                acc += v;
                cnt += 1;
            }
        }
        match sync_spectrum_offset(b, &ps, len, fsync) {
            Some(so) => off = so,
            None if cnt >= 8 && !vis_off => off = acc / cnt as f64 - fsync,
            None => {}
        }
    }
    // (signal to noise: how pure the sync tone is in the middle of the fitted pulses)
    let mut snr = f64::NAN;
    let mut plen = (0.8 * w as f64).round() as i64;
    let pmax = (0.005 * b.fs).round() as i64;
    if plen > pmax {
        plen = pmax;
    }
    if b.has_y() && np >= 8 {
        let mut pv = Vec::new();
        for i in 0..np {
            if (tt[i] - (a + bb * kk[i] as f64)).abs() > 1.5 * ms {
                continue;
            }
            if let Some(v) = sync_purity(b, (a + bb * kk[i] as f64 + 0.1 * w as f64).round() as i64, plen, off, fsync) {
                pv.push(v);
            }
        }
        if pv.len() >= 8 {
            snr = purity_snr(median(&mut pv), plen, b.fs);
        }
    }
    // (the same for every line at its fitted sync: fades (QSB) line by line)
    let mut lq = Vec::new();
    if b.has_y() && np >= 8 {
        let nlq = hh.min(1024);
        lq = vec![0u8; nlq];
        for (k, q) in lq.iter_mut().enumerate() {
            let Some(v) = sync_purity(b, (a + bb * k as f64 + 0.1 * w as f64).round() as i64, plen, off, fsync) else {
                continue;
            };
            let d = purity_snr(v, plen, b.fs);
            *q = (d.round() as i64 + 20).clamp(1, 80) as u8;
        }
    }
    drop(sb);

    // Pass 3: drawn, every segment scaled by the line period measured; into per-channel planes (RGB, or Y/Cr/Cb).
    let r = bb / ln;
    let ycc = m.is_ycc();
    let plane = wd * m.height;
    let mut pl = vec![0u8; 3 * plane];
    if ycc {
        // (neutral chroma: lines not yet received stay black)
        pl[plane..].fill(128);
    }
    for k in 0..hh {
        let s = a + bb * k as f64;
        for (j, g) in m.seg.iter().enumerate() {
            if g.kind != SegType::Scan {
                continue;
            }
            let ch = if ycc { g.ch as usize - Ch::Y as usize } else { g.ch as usize };
            let st0 = s + (m.seg_start_ms(j) - sync_in_line) * ms * r;
            let pd = g.ms * ms * r / wd as f64;
            for x in 0..wd {
                let f = avg_frac(b, st0 + x as f64 * pd, st0 + (x + 1) as f64 * pd);
                if f.is_nan() {
                    continue; // (not received yet: black)
                }
                let v = (f - off - fblack) * 255.0 / (fwhite - fblack);
                let u = if v < 0.0 {
                    0
                } else if v > 255.0 {
                    255
                } else {
                    (v + 0.5) as u8
                };
                // (a luma or RGB scan is one row's; PD's chroma is every row's)
                for rr in 0..m.rows {
                    if ch == 0 && ycc && rr != g.row {
                        continue;
                    }
                    if !ycc && rr != g.row {
                        continue;
                    }
                    pl[ch * plane + (k * m.rows + rr) * wd + x] = u;
                }
            }
            // (the filter smears the next tone (sync, separator) into a scan's last pixels, a coloured column at the
            // right edge: the inner pixel repeated)
            if wd > 3 && !avg_frac(b, st0 + (wd - 1) as f64 * pd, st0 + wd as f64 * pd).is_nan() {
                for rr in 0..m.rows {
                    if (ch == 0 || !ycc) && rr != g.row {
                        continue;
                    }
                    let o = ch * plane + (k * m.rows + rr) * wd;
                    let row = &mut pl[o..o + wd];
                    if ycc && ch != 0 {
                        // (chroma: half-rate, 2 pixels)
                        row[wd - 2] = row[wd - 3];
                        row[wd - 1] = row[wd - 2];
                    } else {
                        row[wd - 1] = row[wd - 2];
                    }
                }
            }
        }
    }
    if flags & NR != 0 {
        // (only rows received: one not received reads as all 0)
        let mut ok = vec![false; m.height];
        for k in 0..hh {
            let s = a + bb * k as f64 + (m.line_ms() - m.seg_start_ms(si)) * ms * r; // (the line's end)
            if s <= b.n() as f64 {
                for rr in 0..m.rows {
                    ok[k * m.rows + rr] = true;
                }
            }
        }
        for ch in 0..3 {
            despeckle(&mut pl[ch * plane..(ch + 1) * plane], wd, m.height, if ycc && ch != 0 { 28 } else { 40 }, &ok);
        }
    }
    let mut img = Image::new(wd, m.height);
    for i in 0..plane {
        let px = if ycc {
            m.ycc_to_rgb(pl[i] as f64, pl[plane + i] as f64, pl[2 * plane + i] as f64)
        } else {
            [pl[i], pl[plane + i], pl[2 * plane + i]]
        };
        img.px[i * 3..i * 3 + 3].copy_from_slice(&px);
    }
    let info = RxInfo {
        syncs: used,
        line_ms: bb / ms,
        clock_ppm: (ln / bb - 1.0) * 1e6,
        end: a - sync_in_line * ms * r + bb * hh as f64,
        last_sync,
        offset: off,
        snr,
        lq,
    };
    (img, info)
}

// ------------------------------------------------------------------------------------------------ recordings ---

/// A whole recording demodulated, as the offline decoder has it: both discriminators, their baseband, the tone rows.
pub struct Signal {
    pub fs: f64,
    pub f: Vec<f32>,
    pub y: Vec<f32>,
    pub p: Vec<f64>,
    pub nf: Vec<f32>,
    pub ny: Vec<f32>,
    pub np: Vec<f64>,
    pub t: Vec<f32>,
    pub tn: i64,
}

impl Signal {
    pub fn new(x: &[f32], fs: f64) -> Signal {
        let (f, y) = demod_buffer(FmDemod::new(fs), x);
        let (nf, ny) = demod_buffer(FmDemod::narrow(fs), x);
        let (p, np) = (prefix(&f), prefix(&nf));
        let nrow = (x.len() as f64 * 1000.0 / fs) as usize + 2;
        let mut t = vec![0f32; nrow * NB];
        let mut tn = 0i64;
        let mut ts = ToneSpec::new(fs, 0);
        let mut row = [0f32; tones::NB];
        for &s in x {
            if let Some(j) = ts.process(s, &mut row)
                && j >= 0
                && (j as usize) < nrow
            {
                t[j as usize * NB..(j as usize + 1) * NB].copy_from_slice(&row);
                tn = j + 1;
            }
        }
        Signal { fs, f, y, p, nf, ny, np, t, tn }
    }

    pub fn narrow(&self) -> FBuf<'_> {
        FBuf {
            f: &self.nf,
            fs: self.fs,
            fc: NFM_CENTER,
            nb: None,
            p: &self.np,
            t: &[],
            tn: 0,
            y: &self.ny,
            t0f: 0.0,
            tstep: self.fs / 1000.0,
        }
    }

    pub fn wide<'a>(&'a self, nb: Option<&'a FBuf<'a>>) -> FBuf<'a> {
        FBuf {
            f: &self.f,
            fs: self.fs,
            fc: FM_CENTER,
            nb,
            p: &self.p,
            t: &self.t,
            tn: self.tn,
            y: &self.y,
            t0f: 0.0,
            tstep: self.fs / 1000.0,
        }
    }
}

/// How a picture in a recording was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// Its VIS (or narrow header).
    Vis,
    /// Its VIS, its mode corrected by the sync pulses (two bits flipped).
    VisFixed,
    /// The mode asked for, from its sync pulses.
    Sync,
    /// Recognised from its sync pulses.
    Auto,
}

/// A picture decoded from a recording.
#[derive(Clone, Debug)]
pub struct Decoded {
    pub mode: &'static Mode,
    pub how: Found,
    pub t0: f64,
    /// The header read (None: none found).
    pub vis: Option<Vis>,
    pub image: Image,
    pub info: RxInfo,
}

/// Every picture in a recording (SSTV Next's sstv_dec): `forced` a mode for one without a VIS.
pub fn decode_recording(x: &[f32], fs: f64, forced: Option<&'static Mode>, flags: u32) -> Vec<Decoded> {
    let sig = Signal::new(x, fs);
    let nb = sig.narrow();
    let b = sig.wide(Some(&nb));
    let n = x.len() as i64;
    let mut out = Vec::new();
    let mut from = 0i64;
    loop {
        let vis = vis_find(&b, from);
        // (the sync pulses win only if they start well before the header (a picture whose header was missed); the
        // narrow header is 0.95 s long)
        let hdr = if vis.is_some_and(|v| v.narrow) { 0.952 * fs } else { 0.0 };
        let before = |ts: f64| vis.is_none_or(|v| ts < v.img_start - hdr - fs);
        let mut shown = vis;
        let (m, t0, off, how);
        if let Some(fm) = forced
            && let Some(ts) = sync_find(&b, fm, from, 0.0).filter(|&ts| before(ts))
        {
            (m, t0, off, how) = (fm, ts, f64::NAN, Found::Sync);
        } else if let Some((am, ts)) =
            if forced.is_none() { auto_find(&b, from, 0.0).filter(|&(_, ts)| before(ts)) } else { None }
        {
            (m, t0, off, how) = (am, ts, f64::NAN, Found::Auto);
        } else if let Some(mut v) = vis {
            let mut found = Found::Vis;
            let mm = if let Some(fm) = forced {
                Some(fm)
            } else if v.complete {
                let mut mm = modes::by_vis(v.code);
                // (two flipped bits pass the parity: the sync pulses confirm it)
                if let Resolved::Mode(chk) = vis_resolve(&b, &v, true)
                    && mm.is_some_and(|x| !std::ptr::eq(x, chk))
                {
                    mm = Some(chk);
                    found = Found::VisFixed;
                    v.complete = false;
                    v.code = -3;
                }
                mm
            } else if let Resolved::Mode(r) = vis_resolve(&b, &v, true) {
                Some(r)
            } else {
                None
            };
            let Some(mm) = mm else {
                from = v.img_start as i64;
                continue;
            };
            (m, t0, off, how) = (mm, v.img_start, v.offset, found);
            shown = Some(v);
        } else {
            break;
        }
        let (image, info) = decode(&b, m, t0, off, flags);
        from = info.end as i64;
        out.push(Decoded { mode: m, how, t0, vis: shown, image, info });
        if from >= n {
            break;
        }
    }
    out
}
