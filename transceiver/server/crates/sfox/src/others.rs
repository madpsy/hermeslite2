//! What else is on the Fox's frequencies, taken off the audio: steady carriers, and ordinary FT8 signals. No FT8 is decoded:
//! a strong one's sync gives its place, the loudest of the eight tones at each symbol what it sent, and that is enough to
//! make its wave again and subtract it. (A weak one, misread in places, does little harm where it is.)

use std::f32::consts::{PI, TAU};

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

use crate::rx::{RATE, median};

const SPS: usize = 1920;
const SYMBOLS: usize = 79;
const TONE_HZ: f32 = RATE as f32 / SPS as f32;
/// The sync: these tones, at symbols 0, 36 and 72.
const COSTAS: [usize; 7] = [3, 1, 4, 0, 6, 5, 2];
/// The search's steps: a quarter of a symbol, half a tone.
const HOP: usize = SPS / 4;
const BINS: usize = 2 * SPS;
/// The frequencies looked over (the Fox's whole width, and what leaks into it), Hz.
const FROM_HZ: f32 = 600.0;
const TO_HZ: f32 = 2350.0;
/// How early and late a signal may start, s after the period's.
const START: (f32, f32) = (-1.5, 3.0);
/// Of the 21 sync symbols, how many must be the loudest of the eight tones (noise: 3).
const SURE: usize = 11;
/// Signals taken off in a pass, and the passes (one under another shows when it has gone).
const MOST: usize = 12;
const PASSES: usize = 3;

/// The carriers' spectra: 0.7 s of audio each.
const PIECE: usize = 8192;

struct Found {
    hz: f32,
    start: i64,
    strength: f32,
}

/// `audio` (12 kHz) without them; None when there were none.
pub fn without(audio: &[f32]) -> Option<Vec<f32>> {
    let mut x = audio.to_vec();
    let mut any = false;
    for hz in carriers(&x) {
        let step = Complex32::from_polar(1.0, TAU * hz / RATE as f32);
        let mut w = Complex32::new(1.0, 0.0);
        let wave: Vec<Complex32> = (0..x.len())
            .map(|_| {
                w *= step;
                w /= w.norm();
                w
            })
            .collect();
        take_off(&mut x, 0, &wave);
        any = true;
    }
    for _ in 0..PASSES {
        let mut taken = 0;
        for f in find(&x) {
            if let Some(tones) = refine(&x, f) {
                subtract(&mut x, &tones);
                taken += 1;
            }
        }
        if taken == 0 {
            break;
        }
        any = true;
    }
    any.then_some(x)
}

/// The steady carriers: lines in the spectrum of nearly every piece of the audio, far over what's about them.
fn carriers(x: &[f32]) -> Vec<f32> {
    let fft = FftPlanner::new().plan_fft_forward(PIECE);
    let bin = RATE as f32 / PIECE as f32;
    let (lo, hi) = ((FROM_HZ / bin) as usize, (TO_HZ / bin) as usize);
    let pieces: Vec<Vec<f32>> = (x.as_chunks::<PIECE>().0.iter())
        .map(|c| {
            let hann = |i: usize| 0.5 - 0.5 * (TAU * i as f32 / PIECE as f32).cos();
            let mut b: Vec<Complex32> = c.iter().enumerate().map(|(i, &v)| Complex32::new(v * hann(i), 0.0)).collect();
            fft.process(&mut b);
            b[lo..hi].iter().map(|c| c.norm_sqr()).collect()
        })
        .collect();
    if pieces.len() < 3 {
        return Vec::new();
    }
    // (each line as strong as in its weaker quarter: an FT8 signal comes back to a tone every second or so)
    let line: Vec<f32> = (0..hi - lo)
        .map(|b| {
            let mut v: Vec<f32> = pieces.iter().map(|p| p[b]).collect();
            v.sort_unstable_by(f32::total_cmp);
            v[v.len() / 4]
        })
        .collect();
    let usual = median(&mut line.clone()).max(f32::MIN_POSITIVE);
    let mut found: Vec<(f32, f32)> = (1..line.len() - 1)
        .filter(|&b| line[b] > 30.0 * usual && line[b] >= line[b - 1] && line[b] > line[b + 1])
        // (sharp: not the skirts of something very strong)
        .filter(|&b| [b.saturating_sub(4), (b + 4).min(line.len() - 1)].iter().all(|&n| line[b] > 20.0 * line[n]))
        .map(|b| {
            // (between the bins: by the amplitudes beside, for this window)
            let (l, m, r) = (line[b - 1].sqrt(), line[b].sqrt(), line[b + 1].sqrt());
            let to = if r > l { (2.0 * r - m) / (r + m) } else { -(2.0 * l - m) / (l + m) };
            (((lo + b) as f32 + to) * bin, line[b])
        })
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.truncate(MOST);
    found.into_iter().map(|f| f.0).collect()
}

fn sync_symbols() -> impl Iterator<Item = (usize, usize)> {
    [0, 36, 72].into_iter().flat_map(|s| COSTAS.iter().enumerate().map(move |(i, &t)| (s + i, t)))
}

/// Where the sync stands out, the strongest first.
fn find(x: &[f32]) -> Vec<Found> {
    let fft = FftPlanner::new().plan_fft_forward(BINS);
    let (lo, hi) = ((FROM_HZ / TONE_HZ * 2.0) as usize, (TO_HZ / TONE_HZ * 2.0) as usize);
    let wide = hi - lo + 16;
    let mut buf = vec![Complex32::default(); BINS];
    let rows: Vec<Vec<f32>> = (0..x.len().saturating_sub(SPS) / HOP + 1)
        .map(|r| {
            buf.fill(Complex32::default());
            for (b, &v) in buf.iter_mut().zip(x[(r * HOP).min(x.len())..].iter().take(SPS)) {
                b.re = v;
            }
            fft.process(&mut buf);
            buf[lo..lo + wide].iter().map(|c| c.norm_sqr()).collect()
        })
        .collect();
    let row = |start: i64, symbol: usize| usize::try_from(start + (4 * symbol) as i64).ok().and_then(|r| rows.get(r));
    let steps = |s: f32| (s * RATE as f32 / HOP as f32) as i64;
    let mut found: Vec<Found> = Vec::new();
    for b in 0..hi - lo {
        let mut best = Found { hz: 0.0, start: 0, strength: 0.0 };
        for start in steps(START.0)..=steps(START.1) {
            let (mut on, mut all) = (0.0, f32::MIN_POSITIVE);
            for (s, t) in sync_symbols() {
                if let Some(r) = row(start, s) {
                    on += r[b + 2 * t];
                    all += (0..7).map(|t| r[b + 2 * t]).sum::<f32>();
                }
            }
            let strength = 6.0 * on / (all - on).max(all * 1e-3);
            if strength > best.strength {
                best = Found { hz: (lo + b) as f32 * TONE_HZ / 2.0, start: start * HOP as i64, strength };
            }
        }
        if best.strength > 2.5 {
            found.push(best);
        }
    }
    found.sort_by(|a, b| b.strength.total_cmp(&a.strength));
    let mut kept: Vec<Found> = Vec::new();
    for f in found {
        if kept.len() < MOST && !kept.iter().any(|k| (k.hz - f.hz).abs() < 5.0) {
            kept.push(f);
        }
    }
    kept
}

/// The strength of a tone at `hz` over the symbol from `from`.
fn tone(x: &[f32], from: i64, hz: f32) -> f32 {
    let step = Complex32::from_polar(1.0, -TAU * hz / RATE as f32);
    let (mut w, mut s) = (Complex32::new(1.0, 0.0), Complex32::default());
    let (a, b) = (from.clamp(0, x.len() as i64) as usize, (from + SPS as i64).clamp(0, x.len() as i64) as usize);
    for &v in &x[a..b] {
        s += w * v;
        w *= step;
    }
    s.norm_sqr()
}

/// `tone` of four (from, hz) at once: the same sums, in lanes the compiler can put in a vector.
fn four_tones(x: &[f32], at: [(i64, f32); 4]) -> [f32; 4] {
    if at.iter().any(|&(from, _)| from < 0 || from + SPS as i64 > x.len() as i64) {
        return at.map(|(from, hz)| tone(x, from, hz));
    }
    let v: [&[f32; SPS]; 4] = at.map(|(from, _)| x[from as usize..][..SPS].as_array().unwrap());
    let step = at.map(|(_, hz)| Complex32::from_polar(1.0, -TAU * hz / RATE as f32));
    let (step_re, step_im) = (step.map(|s| s.re), step.map(|s| s.im));
    let (mut re, mut im, mut sum_re, mut sum_im) = ([1.0f32; 4], [0.0f32; 4], [0.0f32; 4], [0.0f32; 4]);
    for i in 0..SPS {
        let now = [v[0][i], v[1][i], v[2][i], v[3][i]];
        for l in 0..4 {
            sum_re[l] += re[l] * now[l];
            sum_im[l] += im[l] * now[l];
            (re[l], im[l]) = (re[l] * step_re[l] - im[l] * step_im[l], re[l] * step_im[l] + im[l] * step_re[l]);
        }
    }
    std::array::from_fn(|l| sum_re[l] * sum_re[l] + sum_im[l] * sum_im[l])
}

/// `tone` of each, in order.
fn each_tone<const N: usize>(x: &[f32], at: [(i64, f32); N]) -> [f32; N] {
    let mut out = [0.0; N];
    let (fours, rest) = at.as_chunks::<4>();
    for (o, &a) in out.as_chunks_mut::<4>().0.iter_mut().zip(fours) {
        *o = four_tones(x, a);
    }
    for (o, &(from, hz)) in out[N - rest.len()..].iter_mut().zip(rest) {
        *o = tone(x, from, hz);
    }
    out
}

struct Sent {
    hz: f32,
    start: i64,
    tones: [u8; SYMBOLS],
}

/// Its place more finely, and what it sent; None: not an FT8 signal after all.
fn refine(x: &[f32], f: Found) -> Option<Sent> {
    let sync = |hz: f32, start: i64| -> f32 {
        let mut symbols = sync_symbols();
        let at: [(i64, f32); 21] = std::array::from_fn(|_| {
            let (s, t) = symbols.next().unwrap();
            (start + (s * SPS) as i64, hz + t as f32 * TONE_HZ)
        });
        each_tone(x, at).into_iter().sum()
    };
    let (mut hz, mut start) = (f.hz, f.start);
    let (mut dh, mut ds) = (1.0, HOP as i64 / 2);
    while ds > 2 {
        let best = |a: (f32, f32), b: (f32, f32)| if b.1 > a.1 { b } else { a };
        hz = [-dh, 0.0, dh].map(|d| (hz + d, sync(hz + d, start))).into_iter().reduce(best)?.0;
        start = [-ds, 0, ds].map(|d| ((start + d) as f32, sync(hz, start + d))).into_iter().reduce(best)?.0 as i64;
        (dh, ds) = (dh / 2.0, ds / 2);
    }
    let mut tones = [0u8; SYMBOLS];
    for (s, out) in tones.iter_mut().enumerate() {
        let p: [f32; 8] = each_tone(x, std::array::from_fn(|t| (start + (s * SPS) as i64, hz + t as f32 * TONE_HZ)));
        *out = (0..8).max_by(|&a, &b| p[a].total_cmp(&p[b]))? as u8;
    }
    let right = sync_symbols().filter(|&(s, t)| tones[s] as usize == t).count();
    for (s, t) in sync_symbols() {
        tones[s] = t as u8;
    }
    (right >= SURE).then_some(Sent { hz, start, tones })
}

/// The error function, to a millionth (Abramowitz and Stegun 7.1.26).
fn erf(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let p = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152 + t * 1.061_405_4))));
    (1.0 - p * (-x * x).exp()).copysign(x)
}

fn subtract(x: &mut [f32], s: &Sent) {
    // Its tone moves from one symbol's to the next smoothly: a step through a Gaussian filter (BT 2).
    let k = PI * (2.0 / std::f32::consts::LN_2).sqrt() * 2.0;
    let edge: Vec<f32> = (0..SPS).map(|i| 0.5 * (1.0 + erf(k * (i as f32 / SPS as f32 - 0.5)))).collect();
    let half = SPS / 2;
    let len = SYMBOLS * SPS;
    let mut wave = Vec::with_capacity(len);
    let mut phase = 0.0f32;
    for i in 0..len {
        // (from the middle of one symbol to the middle of the next)
        let (c, j) = ((i + half) / SPS, (i + half) % SPS);
        let (a, b) = (s.tones[c.max(1) - 1] as f32, s.tones[c.min(SYMBOLS - 1)] as f32);
        phase = (phase + TAU / RATE as f32 * (s.hz + TONE_HZ * (a + (b - a) * edge[j]))) % TAU;
        wave.push(Complex32::from_polar(1.0, phase));
    }
    take_off(x, s.start, &wave);
}

/// `wave` (from sample `start`) subtracted, as strong as it was and in its phase, as they wandered: the audio against it,
/// averaged over a third of a second.
fn take_off(x: &mut [f32], start: i64, wave: &[Complex32]) {
    let len = wave.len();
    let at = |i: usize| usize::try_from(start + i as i64).ok().filter(|&n| n < x.len());
    let mut sums = Vec::with_capacity(len + 1);
    let mut sum = (Complex32::default(), 0u32);
    sums.push(sum);
    for (i, w) in wave.iter().enumerate() {
        if let Some(n) = at(i) {
            sum = (sum.0 + w.conj() * x[n], sum.1 + 1);
        }
        sums.push(sum);
    }
    let reach = RATE / 6;
    let taken: Vec<Option<(usize, f32)>> = (0..len)
        .map(|i| {
            let (a, b) = (sums[i.saturating_sub(reach)], sums[(i + reach).min(len)]);
            at(i).map(|n| (n, 2.0 * ((b.0 - a.0) / (b.1 - a.1).max(1) as f32 * wave[i]).re))
        })
        .collect();
    for (n, v) in taken.into_iter().flatten() {
        x[n] -= v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_at_once_are_the_same_sums() {
        let mut seed = 1u32;
        let x: Vec<f32> = (0..20_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / 256.0 - 32_768.0
            })
            .collect();
        // (some of them over the ends)
        let at: [(i64, f32); 23] = std::array::from_fn(|i| (i as i64 * 977 - 1200, 600.0 + 71.3 * i as f32));
        assert_eq!(each_tone(&x, at).map(f32::to_bits), at.map(|(from, hz)| tone(&x, from, hz).to_bits()));
    }
}
