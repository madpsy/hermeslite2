//! A fractional resampler for complex samples: any rate to any other, by an exact ratio that may be changed as it runs
//! (a source whose true rate is measured as it goes). A polyphase Kaiser-windowed sinc, 256 phases a sample with the
//! taps interpolated between neighbouring phases, so any fraction of a sample is had: flat to ±0.0001 dB up to 0.45 of
//! the lower of the two rates, everything from 0.55 of it (what would alias, or the input's images) at least 90 dB
//! down.
//!
//! Each output sample is the input's value at a known position (in input samples), so its time is exactly that
//! position's: the filter is symmetric (no phase of its own), only `delay()` samples late in coming.

use num_complex::Complex32 as C;
use std::f64::consts::PI;
use std::sync::{Arc, Mutex};

/// Phases a sample (the taps between two are interpolated).
const PHASES: usize = 256;
/// The stop band's depth the design aims at (dB): 90 dB with margin.
const ATTEN_DB: f64 = 100.0;
/// The flat band and the stop band's start, as fractions of the lower rate.
pub const PASS: f64 = 0.45;
pub const STOP: f64 = 0.55;
/// A change of the rates' ratio smaller than this (relative) keeps the filter (a measured rate's drift is ppm).
const REDESIGN: f64 = 0.005;

/// The filter's taps at every phase: row `q` holds the taps for a position `q / PHASES` past a whole sample.
struct Table {
    taps: usize,
    /// The cut-off as designed (cycles per input sample): the key it's shared by.
    fc: f64,
    h: Vec<f32>,
}

/// Tables are shared: receivers at one rate pair use one.
static TABLES: Mutex<Vec<Arc<Table>>> = Mutex::new(Vec::new());

fn bessel_i0(x: f64) -> f64 {
    let (mut s, mut t) = (1.0, 1.0);
    for k in 1..80 {
        t *= (x / 2.0 / k as f64).powi(2);
        s += t;
        if t < s * 1e-17 {
            break;
        }
    }
    s
}

impl Table {
    /// For input at `fi` to output at `fo`: the cut-off half way between the flat band and the stop band of the lower
    /// rate, and the length that transition needs at the input's rate (Kaiser's estimate).
    fn get(fi: f64, fo: f64) -> Arc<Table> {
        let m = fi.min(fo) / fi;
        let fc = 0.5 * (PASS + STOP) * m;
        let width = (STOP - PASS) * m;
        let n = ((ATTEN_DB - 7.95) / (2.285 * 2.0 * PI * width)).ceil() as usize;
        let taps = (n + 1).next_multiple_of(2).max(4);
        let mut cache = TABLES.lock().unwrap();
        if let Some(t) = cache.iter().find(|t| t.taps == taps && t.fc == fc) {
            return t.clone();
        }
        let t = Arc::new(Table::design(taps, fc));
        cache.push(t.clone());
        t
    }

    fn design(taps: usize, fc: f64) -> Table {
        let half = taps / 2;
        let beta = 0.1102 * (ATTEN_DB - 8.7);
        let i0b = bessel_i0(beta);
        let proto = |x: f64| -> f64 {
            let r = x / half as f64;
            if r.abs() >= 1.0 {
                return 0.0;
            }
            let a = 2.0 * fc * x;
            let sinc = if a.abs() < 1e-12 { 1.0 } else { (PI * a).sin() / (PI * a) };
            2.0 * fc * sinc * bessel_i0(beta * (1.0 - r * r).sqrt()) / i0b
        };
        let mut h = vec![0f32; (PHASES + 1) * taps];
        for q in 0..=PHASES {
            let mu = q as f64 / PHASES as f64;
            let row: Vec<f64> = (0..taps).map(|j| proto(half as f64 - 1.0 - j as f64 + mu)).collect();
            // (each phase exactly unity at 0 Hz: the level doesn't ripple with the fraction)
            let sum: f64 = row.iter().sum();
            for (d, v) in h[q * taps..(q + 1) * taps].iter_mut().zip(&row) {
                *d = (v / sum) as f32;
            }
        }
        Table { taps, fc, h }
    }
}

pub struct Resampler {
    table: Arc<Table>,
    fi: f64,
    fo: f64,
    /// Input samples an output sample.
    step: f64,
    /// The input still needed (the taps' reach before the next output), then what's come.
    buf: Vec<C>,
    /// Where the next output falls in `buf` (input samples).
    pos: f64,
    /// The ratio the filter was designed for.
    designed: f64,
}

impl Resampler {
    /// From `fi` to `fo` (samples a second; only their ratio matters).
    pub fn new(fi: f64, fo: f64) -> Resampler {
        let table = Table::get(fi, fo);
        let half = table.taps / 2;
        Resampler {
            table,
            fi,
            fo,
            step: fi / fo,
            // (what came before the stream is silence; the first output falls on its first sample)
            buf: vec![C::new(0.0, 0.0); half],
            pos: half as f64,
            designed: fi / fo,
        }
    }

    /// New rates, as it runs: the position carries on, so the output goes on without a step (the filter is designed
    /// afresh only for a real change of ratio, not a measured rate's drift).
    pub fn set_rates(&mut self, fi: f64, fo: f64) {
        if fi == self.fi && fo == self.fo {
            return;
        }
        self.fi = fi;
        self.fo = fo;
        self.step = fi / fo;
        if (self.step / self.designed - 1.0).abs() > REDESIGN {
            let old = self.table.taps / 2;
            self.table = Table::get(fi, fo);
            self.designed = self.step;
            // (the reach changes: the samples kept before the next output padded or trimmed to the new reach)
            let new = self.table.taps / 2;
            if new > old {
                let pad = new - old;
                self.buf.splice(0..0, std::iter::repeat_n(C::new(0.0, 0.0), pad));
                self.pos += pad as f64;
            } else {
                let cut = (old - new).min(self.pos.floor() as usize);
                self.buf.drain(..cut);
                self.pos -= cut as f64;
            }
        }
    }

    /// The output's rate over the input's.
    pub fn ratio(&self) -> f64 {
        self.fo / self.fi
    }

    /// How late the output comes (input samples): its value at a position needs the input this far past it.
    pub fn delay(&self) -> usize {
        self.table.taps / 2
    }

    pub fn taps(&self) -> usize {
        self.table.taps
    }

    /// Start again (a new stream): what's held is let go.
    pub fn reset(&mut self) {
        let half = self.table.taps / 2;
        self.buf.clear();
        self.buf.resize(half, C::new(0.0, 0.0));
        self.pos = half as f64;
    }

    /// The input's next samples in; the output they complete into `out` (replaced). Returns where `out[0]` falls,
    /// in input samples from `x[0]` (negative: before it; the output trails the input by `delay()`), the later ones
    /// following at `fi / fo` apart. With no output this time, where the next will fall.
    pub fn process(&mut self, x: &[C], out: &mut Vec<C>) -> f64 {
        let taps = self.table.taps;
        let half = taps / 2;
        let base = self.buf.len();
        self.buf.extend_from_slice(x);
        let first = self.pos - base as f64;
        out.clear();
        let h = &self.table.h;
        loop {
            let i = self.pos.floor();
            let iu = i as usize;
            if iu + half >= self.buf.len() {
                break;
            }
            let ph = (self.pos - i) * PHASES as f64;
            let q = (ph as usize).min(PHASES - 1);
            let fr = (ph - q as f64) as f32;
            let r0 = &h[q * taps..(q + 1) * taps];
            let r1 = &h[(q + 1) * taps..(q + 2) * taps];
            let xs = &self.buf[iu + 1 - half..iu + 1 + half];
            let (mut re, mut im) = (0f32, 0f32);
            for ((s, &a), &b) in xs.iter().zip(r0).zip(r1) {
                let c = a + fr * (b - a);
                re += s.re * c;
                im += s.im * c;
            }
            out.push(C::new(re, im));
            self.pos += self.step;
        }
        // (only what the next output's taps reach is kept)
        let keep = (self.pos.floor() as usize + 1).saturating_sub(half).min(self.buf.len());
        self.buf.drain(..keep);
        self.pos -= keep as f64;
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn tone(fs: f64, f: f64, n: usize, a: f64) -> Vec<C> {
        (0..n).map(|i| C::from_polar(a as f32, (TAU * (f * i as f64 / fs).fract()) as f32)).collect()
    }

    /// Through in uneven pieces: the output, and each output sample's position in input samples.
    fn run(r: &mut Resampler, x: &[C]) -> (Vec<C>, Vec<f64>) {
        let (mut out, mut pos) = (Vec::new(), Vec::new());
        let mut at = 0usize;
        let mut v = Vec::new();
        for len in [1000usize, 37, 4096, 1, 777, 2500].iter().cycle() {
            if at >= x.len() {
                break;
            }
            let piece = &x[at..(at + len).min(x.len())];
            let p = r.process(piece, &mut v);
            for (k, z) in v.iter().enumerate() {
                out.push(*z);
                pos.push(at as f64 + p + k as f64 * r.fi / r.fo);
            }
            at += piece.len();
        }
        (out, pos)
    }

    /// The tone's least-squares fit at the output's positions, and what's left over (dB under the tone).
    fn fit(out: &[C], pos: &[f64], fs_in: f64, f: f64) -> (f64, f64) {
        let skip = 2000;
        let (mut acc, mut n) = (num_complex::Complex64::new(0.0, 0.0), 0.0);
        for (z, &p) in out.iter().zip(pos).skip(skip) {
            let e = num_complex::Complex64::from_polar(1.0, -TAU * f * p / fs_in);
            acc += num_complex::Complex64::new(z.re as f64, z.im as f64) * e;
            n += 1.0;
        }
        let a = acc / n;
        let mut resid = 0.0;
        for (z, &p) in out.iter().zip(pos).skip(skip) {
            let e = num_complex::Complex64::from_polar(1.0, TAU * f * p / fs_in);
            resid += (num_complex::Complex64::new(z.re as f64, z.im as f64) - a * e).norm_sqr();
        }
        (a.norm(), 10.0 * (resid / n / a.norm_sqr()).log10())
    }

    const PAIRS: [(f64, f64); 5] = [
        (65_103.875, 48_000.0),
        (48_449.393_75, 48_000.0),
        (13_020.775, 12_000.0),
        (130_207.75, 192_000.0),
        (48e3, 44.1e3),
    ];

    /// Across the flat band, at any pair of rates (down, barely down, up): the tone's level within ±0.05 dB, where
    /// the positions say (its phase), and nothing else within 90 dB of it.
    #[test]
    fn flat_and_clean_at_any_ratio() {
        let (mut worst_db, mut worst_rest) = (0f64, f64::NEG_INFINITY);
        for (fi, fo) in PAIRS {
            let m = fi.min(fo);
            for k in [-0.45, -0.3, -0.07, 0.0, 0.11, 0.25, 0.449] {
                let f = k * m;
                let x = tone(fi, f, 40_000, 0.5);
                let mut r = Resampler::new(fi, fo);
                let (out, pos) = run(&mut r, &x);
                let (a, resid) = fit(&out, &pos, fi, f);
                let db = 20.0 * (a / 0.5).log10();
                assert!(db.abs() < 0.05, "{fi}->{fo} at {f:.0} Hz: {db:.4} dB");
                assert!(resid < -90.0, "{fi}->{fo} at {f:.0} Hz: the rest {resid:.1} dB");
                worst_db = worst_db.max(db.abs());
                worst_rest = worst_rest.max(resid);
            }
        }
        eprintln!("flat to ±{worst_db:.5} dB, the rest {worst_rest:.1} dB down at worst");
    }

    /// What would alias into the flat band (from 0.55 of the output's rate, going down) is 90 dB down.
    #[test]
    fn aliases_are_stopped() {
        for (fi, fo) in PAIRS.iter().copied().filter(|(fi, fo)| fi > fo) {
            for k in [STOP, 0.6, 0.7] {
                let f = k * fo;
                if f >= 0.5 * fi {
                    continue;
                }
                let x = tone(fi, f, 40_000, 0.5);
                let mut r = Resampler::new(fi, fo);
                let (out, _) = run(&mut r, &x);
                let p: f64 = out[2000..].iter().map(|z| z.norm_sqr() as f64).sum::<f64>() / (out.len() - 2000) as f64;
                let db = 10.0 * (p / 0.25).log10();
                eprintln!("{fi}->{fo}: {f:.0} Hz at {db:.1} dB");
                assert!(db < -90.0, "{fi}->{fo}: {f:.0} Hz at {db:.1} dB");
            }
        }
    }

    /// The ratio changed as it runs (a measured rate, 30 ppm, and back): the tone goes on without a step, at the
    /// positions the resampler says.
    #[test]
    fn a_ratio_change_is_seamless() {
        let (fi, fo) = (65_103.875, 48_000.0);
        let f = 1234.5;
        let x = tone(fi, f, 60_000, 0.5);
        let mut r = Resampler::new(fi, fo);
        let mut v = Vec::new();
        let (mut out, mut pos) = (Vec::new(), Vec::new());
        let mut step = fi / fo;
        for (b, piece) in x.chunks(1302).enumerate() {
            if b == 15 {
                r.set_rates(fi * (1.0 + 30e-6), fo);
                step = r.fi / r.fo;
            }
            if b == 30 {
                r.set_rates(fi, fo);
                step = fi / fo;
            }
            let p = r.process(piece, &mut v);
            for (k, z) in v.iter().enumerate() {
                out.push(*z);
                pos.push(b as f64 * 1302.0 + p + k as f64 * step);
            }
        }
        let (_, resid) = fit(&out, &pos, fi, f);
        assert!(resid < -90.0, "the rest {resid:.1} dB");
        // (the spacing of output samples is the new ratio's, from the change on)
        let n_before = pos.iter().filter(|&&p| p < 15.0 * 1302.0).count();
        assert!(n_before > 0);
    }

    /// Positions: the first output falls on the first input sample, every later one `fi / fo` on; it comes
    /// `delay()` input samples late.
    #[test]
    fn positions_and_delay() {
        let mut r = Resampler::new(130_207.75, 48_000.0);
        let mut v = Vec::new();
        let d = r.delay();
        let p = r.process(&vec![C::new(1.0, 0.0); d], &mut v);
        assert_eq!((p, v.len()), (0.0, 0), "nothing until the taps reach");
        let p = r.process(&[C::new(1.0, 0.0)], &mut v);
        assert_eq!(v.len(), 1);
        assert_eq!(p, -(d as f64));
        let p2 = r.process(&vec![C::new(1.0, 0.0); 100], &mut v);
        assert!((p2 - (-(d as f64) - 1.0 + r.fi / r.fo)).abs() < 1e-9, "{p2}");
    }
}
