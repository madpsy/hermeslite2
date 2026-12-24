//! From a period's audio to a frame: where the sync tone is, in frequency and time; each symbol's power in each of the
//! 128 tones, against the noise and whatever else is on that tone or in that moment; the code ([`crate::code`]); the
//! check.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::code::{self, K, N, Q};
use crate::crc;
use crate::msg::{self, Calls, Frame, SYMBOLS};
use crate::others;

pub const RATE: usize = 12_000;
/// A period's samples.
pub const PERIOD: usize = 15 * RATE;
/// The Fox's nominal frequency, that of its sync tone.
pub const FOX_HZ: f32 = 750.0;

const SPS: usize = 1024;
const SENT: usize = 151;
const TONE_HZ: f32 = RATE as f32 / SPS as f32;
/// Which of the 151 symbols are the sync tone, from 0.
const SYNC: [usize; 24] = [0, 1, 3, 6, 10, 15, 21, 28, 36, 38, 41, 42, 44, 47, 51, 56, 62, 69, 77, 79, 82, 83, 85, 88];

/// A symbol in the search for the sync tone: this many samples of 750 a second.
const STEP: usize = 64;
/// How far its start is looked for about the nominal one, s.
const MAX_DT: f32 = 1.5;
const NOMINAL_START: f32 = 0.5;

/// One period's reading.
#[derive(Clone, Debug)]
pub struct Decode {
    pub frame: Frame,
    /// Signal to noise in 2500 Hz, dB.
    pub snr: f32,
    /// Where its nominal 750 Hz was, Hz.
    pub hz: f32,
    pub dt: f32,
}

/// How a period is gone about (the defaults are what's used; the rest is for measuring).
#[derive(Clone, Debug)]
pub struct Effort {
    /// Continuations kept by the code's decoder.
    pub list: usize,
    /// Places the sync tone may be, tried once other signals are taken off (before that, only the likeliest). More of either
    /// reads hardly any more, and each wrong word is another chance to pass the check by luck (1 in 2 million).
    pub places: usize,
}

impl Default for Effort {
    fn default() -> Self {
        Effort { list: 8, places: 2 }
    }
}

pub struct Rx {
    fft: Arc<dyn Fft<f32>>,
    calls: Calls,
    pub effort: Effort,
    /// Words tried in the last period (for measuring).
    pub tried: usize,
}

impl Default for Rx {
    fn default() -> Self {
        Self::new()
    }
}

/// Somewhere the sync tone seems to be.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub hz: f32,
    /// Of the first symbol, s.
    pub start: f32,
    /// Its power over the noise's, over its spread.
    pub strength: f32,
}

impl Rx {
    pub fn new() -> Self {
        Rx {
            fft: FftPlanner::new().plan_fft_forward(SPS),
            calls: Calls::default(),
            effort: Effort::default(),
            tried: 0,
        }
    }

    /// A call that a hash may stand for from now on.
    pub fn learn(&mut self, call: &str) {
        self.calls.learn(call);
    }

    /// The SuperFox in `audio` (12 kHz, from the period's start), its frequency within `tolerance` Hz of 750.
    pub fn decode(&mut self, audio: &[f32], tolerance: f32) -> Option<Decode> {
        self.tried = 0;
        let d = self.look(audio, tolerance, 1);
        if d.is_some() {
            return d;
        }
        // (nothing: perhaps under something else, which may leave the sync tone's place less sure)
        self.look(&others::without(audio)?, tolerance, self.effort.places)
    }

    fn look(&mut self, audio: &[f32], tolerance: f32, most: usize) -> Option<Decode> {
        for p in places(audio, tolerance, most) {
            if let Some(d) = self.at(audio, p) {
                return Some(d);
            }
        }
        None
    }

    fn at(&mut self, audio: &[f32], p: Place) -> Option<Decode> {
        for (dh, ds) in TRIES {
            let (hz, start) = (p.hz + dh * TONE_HZ, p.start + ds * SPS as f32 / RATE as f32);
            let tones = self.tones(audio, hz, start);
            let smeared = smooth(&tones.x, 0.5);
            let found = (self.word(&tones, &likelihoods(&tones.x, tones.esno)))
                .or_else(|| self.word(&tones, &spread(&smeared)))
                .or_else(|| self.word(&tones, &likelihoods(&smeared, tones.esno)));
            if let Some((frame, sent)) = found {
                let (hz, start, snr) = self.settle(audio, &sent, (hz, start, tones.snr(&sent)));
                return Some(Decode { frame, snr, hz, dt: start - NOMINAL_START });
            }
        }
        None
    }

    /// Its message, with each symbol's likelihoods `p`; and its symbols as sent.
    fn word(&mut self, tones: &Tones, p: &[[f32; Q]]) -> Option<(Frame, [u8; N])> {
        for w in code::decode(p, self.effort.list) {
            self.tried += 1;
            // (the information goes last symbol first)
            let said: [u8; K] = std::array::from_fn(|i| w.info[K - 1 - i]);
            let sent = code::encode(&w.info);
            if crc::check(&said[..SYMBOLS]) == said[SYMBOLS..]
                && tones.evened(&sent) > LEAST
                && let Some(f) = msg::read(&said, &mut self.calls)
            {
                return Some((f, sent));
            }
        }
        None
    }

    /// Exactly where a signal is (its frequency, start and strength), now that what it sent is known: where it's strongest.
    fn settle(&self, audio: &[f32], sent: &[u8; N], found: (f32, f32, f32)) -> (f32, f32, f32) {
        let mut best = found;
        for (dh, ds) in [(0.06, 0.0), (0.0, 0.03), (0.03, 0.0), (0.0, 0.015)] {
            let (hz, start, _) = best;
            for side in [-1.0, 1.0] {
                let (h, s) = (hz + side * dh * TONE_HZ, start + side * ds * SPS as f32 / RATE as f32);
                let snr = self.tones(audio, h, s).snr(sent);
                if snr > best.2 {
                    best = (h, s, snr);
                }
            }
        }
        best
    }

    /// Each symbol's power in each tone, the sync tone at `hz` and the first symbol at `start` s.
    pub fn tones(&self, audio: &[f32], hz: f32, start: f32) -> Tones {
        let first = (start * RATE as f32).round() as i64;
        let step = Complex32::from_polar(1.0, -std::f32::consts::TAU * hz / RATE as f32);
        let mut raw = vec![[0.0f32; Q + 1]; SENT];
        let mut buf = vec![Complex32::default(); SPS];
        for (n, out) in raw.iter_mut().enumerate() {
            let from = first + (n * SPS) as i64;
            let mut turn = Complex32::new(1.0, 0.0);
            for (i, b) in buf.iter_mut().enumerate() {
                let x = usize::try_from(from + i as i64).ok().and_then(|i| audio.get(i)).copied().unwrap_or(0.0);
                *b = turn * x;
                turn *= step;
            }
            self.fft.process(&mut buf);
            for (o, b) in out.iter_mut().zip(&buf) {
                *o = b.norm_sqr();
            }
        }
        Tones::new(raw)
    }
}

/// About a place found: exactly there, then a little off in frequency (tones) and time (symbols).
const TRIES: [(f32, f32); 5] = [(0.0, 0.0), (0.2, 0.0), (-0.2, 0.0), (0.0, 0.1), (0.0, -0.1)];

/// The power in each tone, 1 the noise's.
pub struct Tones {
    /// By code position (the first isn't sent: all 1).
    pub x: Vec<[f32; Q]>,
    raw: Vec<[f32; Q]>,
    /// The noise's median power before any of it was evened out.
    middle: f32,
    /// A symbol's energy to the noise's density, from the sync tone.
    pub esno: f32,
}

/// The median of an exponential spread, to its mean.
const MEDIAN: f32 = std::f32::consts::LN_2;

pub(crate) fn median(v: &mut [f32]) -> f32 {
    let m = v.len() / 2;
    *v.select_nth_unstable_by(m, f32::total_cmp).1
}

impl Tones {
    fn new(raw: Vec<[f32; Q + 1]>) -> Tones {
        let mut all: Vec<f32> = raw.iter().flat_map(|r| r[1..].iter().copied()).collect();
        let middle = median(&mut all).max(f32::MIN_POSITIVE);
        // A tone with something else on it all the time (a carrier) is loud beside its neighbours: brought down to them.
        let loud: Vec<f32> =
            (0..=Q).map(|t| median(&mut raw.iter().map(|r| r[t]).collect::<Vec<f32>>()) / MEDIAN).collect();
        let level: Vec<f32> = (0..=Q)
            .map(|t| {
                let base = median(&mut loud[t.max(9) - 8..(t + 9).min(Q + 1)].to_vec());
                (if t > 0 && loud[t] > 1.4 * base { loud[t] } else { base }).max(f32::MIN_POSITIVE)
            })
            .collect();
        let mut even: Vec<[f32; Q + 1]> = raw.clone();
        for r in even.iter_mut() {
            for (v, l) in r.iter_mut().zip(&level) {
                *v /= l;
            }
            // (and a moment that's loud all over, a crash of static)
            let k = MEDIAN / median(&mut r[1..].to_vec()).max(f32::MIN_POSITIVE);
            for v in r.iter_mut() {
                *v *= k;
            }
        }
        let sync = SYNC.iter().map(|&s| even[s][0]).sum::<f32>() / SYNC.len() as f32;
        let mut data = vec![[1.0; Q]];
        let mut unevened = vec![[1.0; Q]];
        for (s, r) in even.iter().enumerate().filter(|(s, _)| !SYNC.contains(s)) {
            data.push(r[1..].try_into().unwrap_or([1.0; Q]));
            unevened.push(raw[s][1..].try_into().unwrap_or([1.0; Q]));
        }
        Tones { x: data, raw: unevened, middle, esno: (sync - 1.0).max(0.5) }
    }

    /// The signal's strength as WSJT-X reckons it, from the power where it's known to have been.
    fn snr(&self, sent: &[u8; N]) -> f32 {
        snr(&self.raw, self.middle, sent)
    }

    /// The same with the noise and the rest evened out: what tells a signal from noise that happened to pass the check.
    fn evened(&self, sent: &[u8; N]) -> f32 {
        snr(&self.x, MEDIAN, sent)
    }
}

fn snr(x: &[[f32; Q]], middle: f32, sent: &[u8; N]) -> f32 {
    let p = (1..N).map(|i| x[i][sent[i] as usize] / middle).sum::<f32>() / (N - 1) as f32;
    10.0 * (p.max(1e-9) / (N - 1) as f32).log10() - 4.0
}

/// A word weaker than this is noise (the best of 200 words found in noise alone is under it 99 times in 100; WSJT-X stops
/// at -16.5).
const LEAST: f32 = -17.2;

/// A tone smeared over its neighbours by the ionosphere: each with some of the next ones'.
fn smooth(x: &[[f32; Q]], b: f32) -> Vec<[f32; Q]> {
    let k = 1.0 / (1.0 + 2.0 * b);
    (x.iter())
        .map(|r| {
            std::array::from_fn(|i| {
                let (l, h) = (if i > 0 { r[i - 1] } else { 1.0 }, if i + 1 < Q { r[i + 1] } else { 1.0 });
                k * (r[i] + b * (l + h))
            })
        })
        .collect()
}

/// ln of the modified Bessel function I0.
fn ln_i0(x: f32) -> f32 {
    if x < 3.75 {
        let t = (x / 3.75).powi(2);
        (1.0 + t * (3.515_623 + t * (3.089_942_4 + t * (1.206_749_2 + t * (0.265_973_2 + t * 0.036_076_8))))).ln()
    } else {
        x - 0.5 * (std::f32::consts::TAU * x).ln() + 1.0 / (8.0 * x)
    }
}

/// How likely each symbol is each value, for a tone `esno` over the noise: for each cell, the odds of its power with the
/// signal there to without. Now and then what's there is something else (another station's FT8), as strong as you like,
/// which says nothing either way: so a cell far too loud to be this signal counts for little.
pub fn likelihoods(x: &[[f32; Q]], esno: f32) -> Vec<[f32; Q]> {
    let e = esno.max(2.0);
    (x.iter())
        .map(|r| {
            r.map(|x| {
                let other = OTHERS / (1.0 + x).powi(2);
                let steady = (ln_i0(2.0 * (e * x).sqrt()) - x - e).exp();
                let fading = (-x / (1.0 + 1.5 * e)).exp() / (1.0 + 1.5 * e);
                (0.5 * (steady + fading) + other) / ((-x).exp() + other)
            })
        })
        .collect()
}

/// The same for a signal the ionosphere spreads fast over several tones, every symbol of its own strength: its tone is
/// often not the loudest, and one that's loud beside it says little, however strong the signal is as a whole. So nothing
/// is taken from the strength, and a tone counts as its power squared, not by an exponential of it.
fn spread(x: &[[f32; Q]]) -> Vec<[f32; Q]> {
    x.iter().map(|r| r.map(|x| (1.0 + x).powi(2))).collect()
}

/// How often a cell has something else in it.
const OTHERS: f32 = 0.01;

/// Where the sync tone may be: the best few places, best first.
pub fn places(audio: &[f32], tolerance: f32, most: usize) -> Vec<Place> {
    let rate = (RATE / STEP) as f32;
    // Mixed to 0 Hz and averaged down.
    let turn = Complex32::from_polar(1.0, -std::f32::consts::TAU * FOX_HZ / RATE as f32);
    let mut w = Complex32::new(1.0, 0.0);
    let mut low = Vec::with_capacity(audio.len() / STEP + 1);
    for c in audio.as_chunks::<STEP>().0 {
        let mut s = Complex32::default();
        for &x in c {
            s += w * x;
            w *= turn;
        }
        w /= w.norm();
        low.push(s);
    }
    let per = SPS / STEP;
    let lags = (MAX_DT * rate) as i64;
    let from = (NOMINAL_START * rate) as i64;
    let fine = TONE_HZ / 8.0;
    let steps = (tolerance / fine).ceil() as i64;
    let mut found: Vec<Place> = Vec::new();
    let mut sums = vec![Complex32::default(); low.len() + 1];
    let mut grid: Vec<(f32, f32, f32)> = Vec::new();
    for f in -steps..=steps {
        let hz = f as f32 * fine;
        let turn = Complex32::from_polar(1.0, -std::f32::consts::TAU * hz / rate);
        let mut w = Complex32::new(1.0, 0.0);
        for (i, &x) in low.iter().enumerate() {
            sums[i + 1] = sums[i] + w * x;
            w *= turn;
        }
        // (each symbol's power against the usual at this frequency, and less than in proportion: one crash or a passing FT8
        // signal isn't to outweigh the rest)
        let mut each: Vec<f32> =
            (0..low.len().saturating_sub(per)).map(|a| (sums[a + per] - sums[a]).norm_sqr()).collect();
        if each.is_empty() {
            return found;
        }
        let usual = 1.0 / (4.0 * median(&mut each.clone())).max(f32::MIN_POSITIVE);
        for p in each.iter_mut() {
            *p = (*p * usual).ln_1p();
        }
        for lag in -lags..=lags {
            let mut p = 0.0;
            for s in SYNC {
                let a = from + lag + (s * per) as i64;
                p += usize::try_from(a).ok().and_then(|a| each.get(a)).copied().unwrap_or(0.0);
            }
            grid.push((p, hz, lag as f32 / rate));
        }
    }
    let mut v: Vec<f32> = grid.iter().map(|g| g.0).collect();
    let mid = median(&mut v);
    if !(mid > 0.0 && mid.is_finite()) {
        return found;
    }
    for x in v.iter_mut() {
        *x = (*x - mid).abs();
    }
    let spread = (1.48 * median(&mut v)).max(mid * 1e-3);
    grid.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    for (p, hz, dt) in grid {
        if found.len() >= most {
            break;
        }
        let own = |q: &Place| (q.hz - FOX_HZ - hz).abs() < 0.8 * TONE_HZ && (q.start - NOMINAL_START - dt).abs() < 0.09;
        if !found.iter().any(own) {
            found.push(Place { hz: FOX_HZ + hz, start: NOMINAL_START + dt, strength: (p - mid) / spread });
        }
    }
    found.retain(|p| p.strength > 4.0);
    for p in found.iter_mut() {
        sharpen(audio, p);
    }
    found
}

/// A place found on the grid, moved between its steps to where the sync tone is strongest.
fn sharpen(audio: &[f32], p: &mut Place) {
    let powers = |hz: f32, start: f32| -> [f32; 24] {
        let step = Complex32::from_polar(1.0, -std::f32::consts::TAU * hz / RATE as f32);
        let first = (start * RATE as f32).round() as i64;
        SYNC.map(|s| {
            let (mut w, mut sum) = (Complex32::new(1.0, 0.0), Complex32::default());
            for i in 0..SPS {
                let at = usize::try_from(first + (s * SPS + i) as i64).ok();
                sum += w * at.and_then(|a| audio.get(a)).copied().unwrap_or(0.0);
                w *= step;
            }
            sum.norm_sqr()
        })
    };
    // (as on the grid: one symbol with a crash on it doesn't decide)
    let usual = 1.0 / median(&mut powers(p.hz, p.start)).max(f32::MIN_POSITIVE);
    let (grid_t, grid_f) = (STEP as f32 / RATE as f32, TONE_HZ / 8.0);
    for part in [0.5, 0.25] {
        let (hz, start) = (p.hz, p.start);
        let mut best = f32::MIN;
        for f in [-1.0, 0.0, 1.0] {
            for t in [-1.0, 0.0, 1.0] {
                let (h, s) = (hz + f * part * grid_f, start + t * part * grid_t);
                let at = powers(h, s).iter().map(|e| (e * usual).ln_1p()).sum::<f32>();
                if at > best {
                    (best, p.hz, p.start) = (at, h, s);
                }
            }
        }
    }
}
