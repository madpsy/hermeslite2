//! The audio equaliser, receive and transmit alike: up to ten bands, each a low shelf, a peak or a high shelf with
//! its own frequency, gain and Q (RBJ cookbook biquads). Two ways to set it, as broadcast processors offer: a
//! parametric EQ (six bands by default, each fully adjustable) or a graphic one (ten constant-Q peaking bands at
//! fixed voice-band centres, gain only). Both are the same filter here; the mode is the user's view of it.

use crate::tx::Biquad;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EqKind {
    #[default]
    Peak,
    LowShelf,
    HighShelf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqBand {
    pub kind: EqKind,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl EqBand {
    pub const fn peak(freq: f32, gain_db: f32, q: f32) -> EqBand {
        EqBand { kind: EqKind::Peak, freq, gain_db, q }
    }
    pub const fn low_shelf(freq: f32, gain_db: f32, q: f32) -> EqBand {
        EqBand { kind: EqKind::LowShelf, freq, gain_db, q }
    }
    pub const fn high_shelf(freq: f32, gain_db: f32, q: f32) -> EqBand {
        EqBand { kind: EqKind::HighShelf, freq, gain_db, q }
    }
    /// Within the limits (frequency 20 Hz–12 kHz, gain ±18 dB, Q 0.3–8; NaN takes a neutral value).
    pub fn clamped(self) -> EqBand {
        let f = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        EqBand {
            kind: self.kind,
            freq: f(self.freq, 20.0, 12_000.0, 1_000.0),
            gain_db: f(self.gain_db, -MAX_GAIN_DB, MAX_GAIN_DB, 0.0),
            q: f(self.q, 0.3, 8.0, 0.7),
        }
    }
    /// The band's biquad at sample rate `fs`.
    pub fn biquad(&self, fs: f32) -> Biquad {
        match self.kind {
            EqKind::Peak => Biquad::peak_at(fs, self.freq, self.gain_db, self.q),
            EqKind::LowShelf => Biquad::low_shelf_at(fs, self.freq, self.gain_db, self.q),
            EqKind::HighShelf => Biquad::high_shelf_at(fs, self.freq, self.gain_db, self.q),
        }
    }
}

pub const MAX_BANDS: usize = 10;
pub const MAX_GAIN_DB: f32 = 18.0;

/// The graphic EQ's centres: ten bands across the voice and broadcast-audio range, roughly 2/3 octave apart.
pub const GRAPHIC_HZ: [f32; 10] = [63.0, 125.0, 250.0, 400.0, 630.0, 1_000.0, 1_600.0, 2_500.0, 4_000.0, 6_300.0];
/// Constant Q for the graphic bands: adjacent bands at equal gain sum to a smooth plateau.
pub const GRAPHIC_Q: f32 = 1.2;

/// The graphic EQ's faders (dB at each centre) as the bands that give that response. Neighbouring bands overlap, so
/// setting each band's gain to its fader would overshoot (ten at +6 dB read +11 in the middle): the gains are
/// solved, a few rounds of correcting each by what its centre still lacks, until the response at every centre is
/// its fader's ("true response", as broadcast graphic EQs do it).
pub fn graphic(faders: &[f32]) -> Vec<EqBand> {
    const FS: f32 = 48_000.0;
    const N: usize = 10;
    let t: Vec<f32> = (0..N)
        .map(|i| faders.get(i).copied().filter(|v| v.is_finite()).unwrap_or(0.0).clamp(-MAX_GAIN_DB, MAX_GAIN_DB))
        .collect();
    let mk =
        |g: &[f32]| -> Vec<EqBand> { GRAPHIC_HZ.iter().zip(g).map(|(&f, &g)| EqBand::peak(f, g, GRAPHIC_Q)).collect() };
    // The interaction matrix: band j's response at centre i per dB of its gain, taken at the gain it has (a
    // peaking filter's dB response is close to, not exactly, proportional to its gain), solved and refined.
    let mut g = t.clone();
    for _ in 0..4 {
        let mut a = [[0f64; N]; N];
        for j in 0..N {
            let gj = if g[j].abs() < 1.0 { if g[j] < 0.0 { -1.0 } else { 1.0 } } else { g[j] };
            let q = EqBand::peak(GRAPHIC_HZ[j], gj, GRAPHIC_Q).biquad(FS);
            for i in 0..N {
                a[i][j] = (q.response_db_at(GRAPHIC_HZ[i], FS) / gj) as f64;
            }
        }
        match solve(a, t.iter().map(|&v| v as f64).collect::<Vec<_>>().try_into().unwrap()) {
            Some(x) => g = x.iter().map(|&v| (v as f32).clamp(-HARD_GAIN_DB, HARD_GAIN_DB)).collect(),
            None => break,
        }
    }
    mk(&g)
}

/// Gaussian elimination with partial pivoting.
fn solve<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for c in 0..N {
        let p = (c..N).max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs()))?;
        if a[p][c].abs() < 1e-12 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in c + 1..N {
            let f = a[r][c] / a[c][c];
            for k in c..N {
                a[r][k] -= f * a[c][k];
            }
            b[r] -= f * b[c];
        }
    }
    let mut x = [0f64; N];
    for r in (0..N).rev() {
        let s: f64 = (r + 1..N).map(|k| a[r][k] * x[k]).sum();
        x[r] = (b[r] - s) / a[r][r];
    }
    Some(x)
}

/// A solved graphic band may need more than a fader gives.
const HARD_GAIN_DB: f32 = 30.0;

/// A flat parametric EQ: a low shelf, four peaks and a high shelf.
pub fn parametric_flat() -> Vec<EqBand> {
    vec![
        EqBand::low_shelf(100.0, 0.0, 0.7),
        EqBand::peak(250.0, 0.0, 1.0),
        EqBand::peak(700.0, 0.0, 1.0),
        EqBand::peak(1_500.0, 0.0, 1.0),
        EqBand::peak(3_000.0, 0.0, 1.0),
        EqBand::high_shelf(4_500.0, 0.0, 0.7),
    ]
}

/// What a client sent, as the EQ will run it: at most ten bands, each within limits.
pub fn clamp_bands(b: &[EqBand]) -> Vec<EqBand> {
    b.iter().take(MAX_BANDS).map(|x| x.clamped()).collect()
}

/// The EQ for one stream of interleaved audio (`channels` channels) at `fs`. Off or flat costs nothing; a change
/// of gains, frequencies or Q keeps the filters' state (no click), a change of shape rebuilds them.
pub struct ParamEq {
    fs: f32,
    on: bool,
    bands: Vec<EqBand>,
    ch: Vec<Vec<Biquad>>,
    channels: usize,
}

impl ParamEq {
    pub fn new(fs: f64, channels: usize) -> ParamEq {
        ParamEq {
            fs: fs as f32,
            on: false,
            bands: vec![],
            ch: vec![vec![]; channels.max(1)],
            channels: channels.max(1),
        }
    }

    /// The bands as given (a client's go through `clamp_bands` or `graphic` first).
    pub fn set(&mut self, on: bool, bands: &[EqBand]) {
        let bands: Vec<EqBand> = bands.iter().take(MAX_BANDS).copied().collect();
        self.on = on;
        if bands == self.bands {
            return;
        }
        let new: Vec<Biquad> = bands.iter().map(|b| b.biquad(self.fs)).collect();
        let same_shape =
            bands.len() == self.bands.len() && bands.iter().zip(&self.bands).all(|(a, b)| a.kind == b.kind);
        for c in self.ch.iter_mut() {
            if same_shape {
                for (b, n) in c.iter_mut().zip(&new) {
                    b.retune(*n);
                }
            } else {
                *c = new.clone();
            }
        }
        self.bands = bands;
    }

    pub fn bands(&self) -> &[EqBand] {
        &self.bands
    }

    /// Whether it changes anything.
    pub fn active(&self) -> bool {
        self.on && self.bands.iter().any(|b| b.gain_db != 0.0)
    }

    /// The response in dB at f (as set, on or not).
    pub fn response_db(&self, f: f32) -> f32 {
        self.bands.iter().map(|b| b.biquad(self.fs).response_db_at(f, self.fs)).sum()
    }

    /// Apply in place to interleaved audio.
    pub fn process(&mut self, x: &mut [f32]) {
        if !self.active() {
            return;
        }
        let n = self.channels;
        for (i, v) in x.iter_mut().enumerate() {
            let mut y = *v;
            for b in self.ch[i % n].iter_mut() {
                y = b.run(y);
            }
            *v = y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn gain_db(eq: &mut ParamEq, fs: f32, f: f32) -> f32 {
        let x: Vec<f32> = (0..(fs as usize)).map(|i| (TAU * f * i as f32 / fs).sin() * 0.1).collect();
        let mut y = x.clone();
        eq.process(&mut y);
        let rms = |v: &[f32]| (v.iter().map(|a| a * a).sum::<f32>() / v.len() as f32).sqrt();
        let n = y.len() / 2;
        20.0 * (rms(&y[n..]) / rms(&x[n..])).log10()
    }

    #[test]
    fn parametric_bands_do_what_they_say() {
        for fs in [12_000.0f32, 24_000.0, 48_000.0] {
            let mut eq = ParamEq::new(fs as f64, 1);
            let mut b = parametric_flat();
            eq.set(true, &b);
            assert!(!eq.active(), "flat does nothing");
            b[0].gain_db = 12.0; // low shelf at 100 Hz
            b[3].gain_db = -9.0; // peak at 1.5 kHz
            eq.set(true, &b);
            assert!((gain_db(&mut eq, fs, 30.0) - 12.0).abs() < 1.0, "shelf at {fs}");
            assert!((gain_db(&mut eq, fs, 1_500.0) + 9.0).abs() < 0.5, "peak at {fs}");
            assert!((eq.response_db(1_500.0) + 9.0).abs() < 0.3);
            eq.set(false, &b);
            assert!(gain_db(&mut eq, fs, 1_500.0).abs() < 0.01, "off passes untouched");
        }
    }

    #[test]
    fn graphic_bands_sit_on_their_centres() {
        let mut gains = [0.0f32; 10];
        gains[5] = 10.0; // 1 kHz
        let mut eq = ParamEq::new(48e3, 1);
        eq.set(true, &graphic(&gains));
        let at = gain_db(&mut eq, 48e3, 1_000.0);
        assert!((at - 10.0).abs() < 0.3, "{at}");
        // An octave away it has fallen well off (constant Q).
        assert!(eq.response_db(250.0) < 2.0 && eq.response_db(4_000.0) < 2.0);
        // Each centre reads its fader, whatever its neighbours do.
        for (i, &f) in GRAPHIC_HZ.iter().enumerate() {
            let want = if i == 5 { 10.0 } else { 0.0 };
            assert!((eq.response_db(f) - want).abs() < 0.15, "{f} Hz: {}", eq.response_db(f));
        }
        // All ten at +6: a plateau through the voice band, +6 at the centres and close to it between them.
        let mut eq = ParamEq::new(48e3, 1);
        eq.set(true, &graphic(&[6.0; 10]));
        for f in [125.0, 400.0, 1_000.0, 2_500.0, 4_000.0] {
            assert!((eq.response_db(f) - 6.0).abs() < 0.15, "{f}: {}", eq.response_db(f));
        }
        for f in [180.0, 500.0, 1_250.0, 2_000.0, 3_200.0] {
            assert!((eq.response_db(f) - 6.0).abs() < 1.5, "between centres, {f}: {}", eq.response_db(f));
        }
        // A tilt: the solve converges at the fader limits too.
        let tilt: Vec<f32> = (0..10).map(|i| -18.0 + 4.0 * i as f32).collect();
        let mut eq = ParamEq::new(48e3, 1);
        eq.set(true, &graphic(&tilt));
        for (i, &f) in GRAPHIC_HZ.iter().enumerate() {
            assert!((eq.response_db(f) - tilt[i]).abs() < 0.3, "{f}: {} want {}", eq.response_db(f), tilt[i]);
        }
    }

    #[test]
    fn limits_and_stereo() {
        let b = clamp_bands(&[EqBand::peak(f32::NAN, 40.0, 0.0); 14]);
        assert_eq!(b.len(), MAX_BANDS);
        assert_eq!(b[0], EqBand::peak(1_000.0, 18.0, 0.3));
        let mut eq = ParamEq::new(48e3, 2);
        eq.set(true, &[EqBand::peak(1_000.0, 10.0, 1.0)]);
        let mut x: Vec<f32> = (0..9600).flat_map(|i| [(TAU * 1_000.0 * i as f32 / 48e3).sin() * 0.1, 0.0]).collect();
        eq.process(&mut x);
        assert!(x.iter().skip(1).step_by(2).all(|v| *v == 0.0), "the right channel is its own");
    }

    #[test]
    fn retuning_keeps_shape_and_state() {
        let mut eq = ParamEq::new(48e3, 1);
        let mut b = parametric_flat();
        b[2].gain_db = 6.0;
        eq.set(true, &b);
        let mut x = vec![0.1f32; 100];
        eq.process(&mut x);
        b[2].freq = 800.0;
        eq.set(true, &b);
        assert_eq!(eq.bands()[2].freq, 800.0);
        b.pop();
        eq.set(true, &b);
        assert_eq!(eq.bands().len(), 5);
    }
}
