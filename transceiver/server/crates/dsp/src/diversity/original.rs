//! The combining's functions as first written (f64, one sample at a time, a 4096-phase interpolator), kept step for
//! step so the tests can check the ports in this module against their output on the same input. Only the containers
//! differ: the spectra are passed in where they were fields.

use num_complex::{Complex32 as C32, Complex64 as C64};
use rustfft::{Fft, FftPlanner};
use std::collections::VecDeque;
use std::f64::consts::PI;
use std::sync::Arc;

const TWO_PI: f64 = 2.0 * PI;

fn wrap(x: f64) -> f64 {
    x - TWO_PI * (x / TWO_PI).round()
}

const TAPS: usize = 32;
const HALF: i64 = (TAPS / 2) as i64;
const PHASES: usize = 4096;

pub struct Interp {
    table: Vec<f32>,
}
impl Interp {
    pub fn new() -> Interp {
        fn bessel_i0(x: f64) -> f64 {
            let (mut s, mut t) = (1.0, 1.0);
            for k in 1..50 {
                t *= (x / 2.0 / k as f64).powi(2);
                s += t;
            }
            s
        }
        let beta = 8.0;
        let mut table = vec![0f32; PHASES * TAPS];
        for p in 0..PHASES {
            let frac = p as f64 / PHASES as f64;
            let mut h = [0f64; TAPS];
            for (j, hj) in h.iter_mut().enumerate() {
                let x = (j as i64 - (HALF - 1)) as f64 - frac;
                let sinc = if x.abs() < 1e-12 { 1.0 } else { (PI * x).sin() / (PI * x) };
                let r = x / HALF as f64;
                let win = if r.abs() >= 1.0 { 0.0 } else { bessel_i0(beta * (1.0 - r * r).sqrt()) / bessel_i0(beta) };
                *hj = sinc * win;
            }
            let sum: f64 = h.iter().sum();
            for j in 0..TAPS {
                table[p * TAPS + j] = (h[j] / sum) as f32;
            }
        }
        Interp { table }
    }
    pub fn at(&self, buf: &VecDeque<C32>, base: u64, pos: f64) -> Option<C32> {
        let i = pos.floor();
        let frac = pos - i;
        let first = i as i64 - (HALF - 1) - base as i64;
        if first < 0 || first as usize + TAPS > buf.len() {
            return None;
        }
        let p = ((frac * PHASES as f64).round() as usize).min(PHASES - 1);
        let (p, first) = if (frac * PHASES as f64).round() as usize >= PHASES { (0, first + 1) } else { (p, first) };
        if first as usize + TAPS > buf.len() {
            return None;
        }
        let h = &self.table[p * TAPS..(p + 1) * TAPS];
        let mut acc = C32::new(0.0, 0.0);
        for (j, &c) in h.iter().enumerate() {
            acc += buf[first as usize + j] * c;
        }
        Some(acc)
    }
}

pub struct Analyser {
    pub n: usize,
    fft: Arc<dyn Fft<f64>>,
    win: Vec<f64>,
    a: Vec<C64>,
    b: Vec<C64>,
    pub saa: Vec<f64>,
    pub sbb: Vec<f64>,
    pub sab: Vec<C64>,
    gab: Vec<C64>,
    gaa: Vec<f64>,
    gbb: Vec<f64>,
    pub g_frames: u32,
    norm: f64,
    pub frames: u64,
    leak_env: Vec<f64>,
}
impl Analyser {
    pub fn new(n: usize) -> Analyser {
        let mut pl = FftPlanner::<f64>::new();
        let win: Vec<f64> = (0..n)
            .map(|k| {
                let x = TWO_PI * k as f64 / n as f64;
                0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos()
            })
            .collect();
        let s: f64 = win.iter().sum();
        const OVER: usize = 8;
        let mut wz: Vec<C64> = (0..n * OVER).map(|k| C64::new(if k < n { win[k] } else { 0.0 }, 0.0)).collect();
        pl.plan_fft_forward(n * OVER).process(&mut wz);
        let p0 = wz[0].norm_sqr();
        let resp = |u: usize| wz[u % (n * OVER)].norm_sqr() / p0;
        let leak_env: Vec<f64> = (0..n / 2)
            .map(|m| (0..=OVER).map(|j| resp((m * OVER + j).saturating_sub(OVER / 2))).fold(0.0, f64::max))
            .collect();
        Analyser {
            leak_env,
            n,
            fft: pl.plan_fft_forward(n),
            win,
            a: Vec::with_capacity(n),
            b: Vec::with_capacity(n),
            saa: vec![0.0; n],
            sbb: vec![0.0; n],
            sab: vec![C64::new(0.0, 0.0); n],
            gab: vec![C64::new(0.0, 0.0); n],
            gaa: vec![0.0; n],
            gbb: vec![0.0; n],
            g_frames: 0,
            norm: 1.0 / (s * s * 2.0),
            frames: 0,
        }
    }
    pub fn push(&mut self, a: C32, b: C32, lambda: f64) -> bool {
        self.a.push(C64::new(a.re as f64, a.im as f64));
        self.b.push(C64::new(b.re as f64, b.im as f64));
        if self.a.len() < self.n {
            return false;
        }
        let mut fa: Vec<C64> = self.a.iter().zip(&self.win).map(|(x, w)| x * w).collect();
        let mut fb: Vec<C64> = self.b.iter().zip(&self.win).map(|(x, w)| x * w).collect();
        self.fft.process(&mut fa);
        self.fft.process(&mut fb);
        let first = self.frames == 0;
        let l = if first { 0.0 } else { lambda };
        for k in 0..self.n {
            let (x, y) = (fa[k], fb[k]);
            let (pa, pb, pab) = (x.norm_sqr() * self.norm, y.norm_sqr() * self.norm, x * y.conj() * self.norm);
            self.saa[k] = l * self.saa[k] + (1.0 - l) * pa;
            self.sbb[k] = l * self.sbb[k] + (1.0 - l) * pb;
            self.sab[k] = self.sab[k] * l + pab * (1.0 - l);
            self.gaa[k] += pa;
            self.gbb[k] += pb;
            self.gab[k] += pab;
        }
        self.g_frames += 1;
        self.frames += 1;
        let h = self.n / 2;
        self.a.drain(..h);
        self.b.drain(..h);
        true
    }
    pub fn delay(&self, usable: f64) -> Option<(f64, f64, f64)> {
        let n = self.n as i64;
        let f = self.g_frames.max(1) as f64 * 0.7;
        let kmax = (usable * self.n as f64) as i64;
        let at = |k: i64| self.gaa[k.rem_euclid(n) as usize];
        let mut sorted: Vec<f64> = (-kmax..=kmax).map(at).collect();
        sorted.sort_by(f64::total_cmp);
        let floor = sorted[sorted.len() / 2].max(1e-300);
        let peaks: Vec<(i64, f64)> = (-kmax..=kmax)
            .filter(|&k| at(k) > 1000.0 * floor && at(k) >= at(k - 1) && at(k) >= at(k + 1))
            .map(|k| (k, at(k)))
            .collect();
        let carriers: Vec<i64> = peaks
            .iter()
            .filter(|&&(j, pj)| {
                let mut around: Vec<f64> = (8..=24).flat_map(|m| [at(j - m), at(j + m)]).collect();
                around.sort_by(f64::total_cmp);
                pj > 100.0 * around[around.len() / 2]
            })
            .map(|&(j, _)| j)
            .collect();
        let leaky = |k: i64| -> bool {
            if carriers.iter().any(|&j| (k - j).abs() <= 4) {
                return true;
            }
            let mut l = 0.0;
            for &(j, pj) in &peaks {
                let m = (k - j).unsigned_abs() as usize;
                if m > 4 && m < self.leak_env.len() {
                    l += pj * self.leak_env[m];
                }
            }
            l > 0.1 * at(k)
        };
        let weight = |k: i64| -> Option<f64> {
            let i = k.rem_euclid(n) as usize;
            let den = self.gaa[i] * self.gbb[i];
            if den <= 0.0 || leaky(k) {
                return None;
            }
            let coh = (self.gab[i].norm_sqr() / den).min(0.99);
            (coh >= 10.0 / f).then(|| 1.0 / ((1.0 - coh) / (2.0 * f * coh) + 0.01))
        };
        let mut segs: Vec<Vec<(i64, f64)>> = Vec::new();
        let mut cur: Vec<(i64, f64)> = Vec::new();
        for k in -kmax..=kmax {
            if let Some(w) = weight(k) {
                if cur.last().is_some_and(|&(j, _)| k - j > 3) {
                    segs.push(std::mem::take(&mut cur));
                }
                cur.push((k, w));
            }
        }
        segs.push(cur);
        segs.retain(|s| s.len() >= 12 && s.last().unwrap().0 - s[0].0 + 1 >= 16);
        let used: usize = segs.iter().map(|s| s.len()).sum();
        let coverage = used as f64 / (2 * kmax + 1) as f64;
        if segs.is_empty() {
            return Some((0.0, f64::INFINITY, coverage));
        }
        let fit = |gross: i64| -> (f64, f64) {
            let mut data: Vec<Vec<(f64, f64, f64)>> = Vec::new();
            let (mut sxx, mut sxy) = (0.0, 0.0);
            for sg in &segs {
                let mut v = Vec::with_capacity(sg.len());
                let mut prev: Option<(f64, f64)> = None;
                for &(k, w) in sg {
                    let back = C64::from_polar(1.0, -TWO_PI * (k * gross).rem_euclid(n) as f64 / n as f64);
                    let q = (self.gab[k.rem_euclid(n) as usize] * back).arg();
                    let u = match prev {
                        Some((r, u)) => u + wrap(q - r),
                        None => q,
                    };
                    prev = Some((q, u));
                    v.push((k as f64, u, w));
                }
                let sw: f64 = v.iter().map(|x| x.2).sum();
                let mk = v.iter().map(|x| x.2 * x.0).sum::<f64>() / sw;
                let mu = v.iter().map(|x| x.2 * x.1).sum::<f64>() / sw;
                sxx += v.iter().map(|x| x.2 * (x.0 - mk).powi(2)).sum::<f64>();
                sxy += v.iter().map(|x| x.2 * (x.0 - mk) * (x.1 - mu)).sum::<f64>();
                data.push(v);
            }
            if sxx <= 0.0 {
                return (gross as f64, f64::INFINITY);
            }
            let slope = sxy / sxx;
            let (mut chi2, mut m) = (0.0, 0usize);
            for v in &data {
                let sw: f64 = v.iter().map(|x| x.2).sum();
                let c = v.iter().map(|x| x.2 * (x.1 - slope * x.0)).sum::<f64>() / sw;
                for x in v {
                    chi2 += x.2 * (x.1 - c - slope * x.0).powi(2);
                    m += 1;
                }
            }
            let dof = m.saturating_sub(data.len() + 1).max(1);
            let red = (chi2 / dof as f64).max(1.0);
            let sd = (2.0 * red / sxx).sqrt() * self.n as f64 / TWO_PI;
            let d = slope * self.n as f64 / TWO_PI + gross as f64;
            if red > 50.0 && sd > 0.25 {
                return (d, f64::INFINITY);
            }
            (d, sd)
        };
        let mut x = vec![C64::new(0.0, 0.0); self.n];
        for &(k, _) in segs.iter().flatten() {
            let i = k.rem_euclid(n) as usize;
            x[i] = self.gab[i] / self.gab[i].norm().max(1e-300);
        }
        self.fft.process(&mut x);
        let mag: Vec<f64> = x.iter().map(|c| c.norm()).collect();
        let (m, &pk) = mag.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        let mut sorted = mag.clone();
        sorted.sort_by(f64::total_cmp);
        let lag = if m as i64 >= n / 2 { m as i64 - n } else { m as i64 };
        let plain = fit(0);
        let (d, sd) = if lag != 0 && pk > 8.0 * sorted[sorted.len() / 2] {
            let turned = fit(lag);
            if turned.1 < plain.1 { turned } else { plain }
        } else {
            plain
        };
        Some((d, sd, coverage))
    }
}

pub struct Fdc {
    pub n: usize,
    l: usize,
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
    ha: VecDeque<C32>,
    hb: VecDeque<C32>,
    fresh: usize,
    fb: Vec<C32>,
    fb_target: Vec<C32>,
    fa: Vec<C32>,
    fa_target: Vec<C32>,
    taper: Vec<f32>,
}
impl Fdc {
    pub fn size_for(fs: f64) -> usize {
        (1usize << ((fs / 47.0).log2().round().max(8.0) as u32)).min(4096)
    }
    pub fn new(n: usize) -> Fdc {
        let mut pl = FftPlanner::<f32>::new();
        let l = n / 4;
        let taper: Vec<f32> = (0..=2 * l)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * (i as f32 + 0.5) / (2 * l + 1) as f32).cos())
            .collect();
        let mut f = Fdc {
            n,
            l,
            fwd: pl.plan_fft_forward(n),
            inv: pl.plan_fft_inverse(n),
            ha: std::iter::repeat_n(C32::new(0.0, 0.0), n / 2).collect(),
            hb: std::iter::repeat_n(C32::new(0.0, 0.0), n / 2).collect(),
            fresh: 0,
            fb: vec![C32::new(0.0, 0.0); n],
            fb_target: vec![C32::new(0.0, 0.0); n],
            fa: vec![C32::new(0.0, 0.0); n],
            fa_target: vec![C32::new(0.0, 0.0); n],
            taper,
        };
        f.set(1.0, &vec![C64::new(0.0, 0.0); n]);
        f.fa = f.fa_target.clone();
        f
    }
    fn delay(&self, g: f32) -> Vec<C32> {
        let n = self.n;
        (0..n).map(|k| C32::from_polar(g, -std::f32::consts::TAU * (k * self.l % n) as f32 / n as f32)).collect()
    }
    pub fn taps(&self, w: &[C64]) -> Vec<C32> {
        let n = self.n;
        let mut h: Vec<C32> = w.iter().map(|x| C32::new(x.re as f32, x.im as f32)).collect();
        self.inv.process(&mut h);
        let mut d = vec![C32::new(0.0, 0.0); n];
        for lag in -(self.l as i64)..=(self.l as i64) {
            let src = h[lag.rem_euclid(n as i64) as usize] / n as f32;
            d[(lag + self.l as i64) as usize] = src * self.taper[(lag + self.l as i64) as usize];
        }
        d
    }
    pub fn effective(&self, w: &[C64]) -> Vec<C64> {
        let n = self.n;
        let mut d = self.taps(w);
        self.fwd.process(&mut d);
        d.iter()
            .enumerate()
            .map(|(k, x)| {
                let undo = C32::from_polar(1.0, std::f32::consts::TAU * (k * self.l % n) as f32 / n as f32);
                let v = x * undo;
                C64::new(v.re as f64, v.im as f64)
            })
            .collect()
    }
    pub fn set(&mut self, ga: f32, target: &[C64]) {
        let mut d = self.taps(target);
        self.fwd.process(&mut d);
        self.fb_target = d;
        self.fa_target = self.delay(ga);
    }
    /// (as `set`, and the glide skipped: for comparing settled filters)
    pub fn set_now(&mut self, ga: f32, target: &[C64]) {
        self.set(ga, target);
        self.fa = self.fa_target.clone();
        self.fb = self.fb_target.clone();
    }
    pub fn push(&mut self, a: C32, b: C32, out: &mut dyn FnMut(C32, C32, C32)) {
        self.ha.push_back(a);
        self.hb.push_back(b);
        self.fresh += 1;
        if self.ha.len() < self.n || self.fresh < self.n / 2 {
            return;
        }
        self.fresh = 0;
        let n = self.n;
        let mut xa: Vec<C32> = self.ha.iter().copied().collect();
        let mut xb: Vec<C32> = self.hb.iter().copied().collect();
        self.fwd.process(&mut xa);
        self.fwd.process(&mut xb);
        for k in 0..n {
            let (da, db) = ((self.fa_target[k] - self.fa[k]) * 0.25, (self.fb_target[k] - self.fb[k]) * 0.25);
            self.fa[k] += da;
            self.fb[k] += db;
            xa[k] = xa[k] * self.fa[k] + xb[k] * self.fb[k];
        }
        self.inv.process(&mut xa);
        let scale = 1.0 / n as f32;
        for j in n / 2..n {
            out(self.ha[j - self.l], self.hb[j - self.l], xa[j] * scale);
        }
        self.ha.drain(..n / 2);
        self.hb.drain(..n / 2);
    }
}

/// The spectra the weights are worked out from (the analyser's averages), and the sizes and band.
pub struct Spectra<'a> {
    pub saa: &'a [f64],
    pub sbb: &'a [f64],
    pub sab: &'a [C64],
    pub fdc_n: usize,
    pub fs: f64,
    /// The band, Hz from the centre.
    pub lo: f64,
    pub hi: f64,
}

impl Spectra<'_> {
    fn n(&self) -> usize {
        self.saa.len()
    }
    pub fn band(&self, lo: f64, hi: f64, fs: f64) -> (f64, f64, C64) {
        let n = self.n();
        let (k0, k1) = ((lo / fs * n as f64).round() as i64, (hi / fs * n as f64).round() as i64);
        let (mut aa, mut bb, mut ab) = (0.0, 0.0, C64::new(0.0, 0.0));
        for k in k0.min(k1)..=k0.max(k1) {
            let i = k.rem_euclid(n as i64) as usize;
            aa += self.saa[i];
            bb += self.sbb[i];
            ab += self.sab[i];
        }
        (aa, bb, ab)
    }
    pub fn floors(&self) -> (f64, f64) {
        let n = self.n() as i64;
        let kmax = (0.4 * self.n() as f64) as i64;
        let pct = |v: &[f64]| -> f64 {
            let mut all: Vec<f64> = (-kmax..=kmax).map(|k| v[k.rem_euclid(n) as usize]).collect();
            all.sort_by(f64::total_cmp);
            all[all.len() / 5].max(1e-30)
        };
        (pct(self.saa), pct(self.sbb))
    }
    pub fn noise_cov(&self) -> (f64, f64, C64) {
        let n = self.n() as i64;
        let kmax = (0.4 * self.n() as f64) as i64;
        let pct = |v: &[f64], q: f64| -> f64 {
            let mut all: Vec<f64> = (-kmax..=kmax).map(|k| v[k.rem_euclid(n) as usize]).collect();
            all.sort_by(f64::total_cmp);
            all[((all.len() as f64 * q) as usize).min(all.len() - 1)]
        };
        let (qa, qb) = (pct(self.saa, 0.3), pct(self.sbb, 0.3));
        let (mut a, mut b, mut c, mut m) = (0.0, 0.0, C64::new(0.0, 0.0), 0usize);
        for k in -kmax..=kmax {
            let i = k.rem_euclid(n) as usize;
            if self.saa[i] <= qa && self.sbb[i] <= qb {
                a += self.saa[i];
                b += self.sbb[i];
                c += self.sab[i];
                m += 1;
            }
        }
        if m == 0 {
            let (fa, fb) = self.floors();
            return (fa, fb, C64::new(0.0, 0.0));
        }
        (a / m as f64, b / m as f64, c / m as f64)
    }
    pub fn max_snr_of(aa: f64, bb: f64, ab: C64, na: f64, nb: f64, nab: C64) -> Option<(C64, f64)> {
        let det = na * nb - nab.norm_sqr();
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        if !(det > 0.0) || aa <= 0.0 || bb <= 0.0 {
            return None;
        }
        let (rx11, rx12, rx21, rx22) = (C64::new(aa, 0.0), ab, ab.conj(), C64::new(bb, 0.0));
        let (i11, i12, i21, i22) = (C64::new(nb / det, 0.0), -nab / det, -nab.conj() / det, C64::new(na / det, 0.0));
        let m11 = i11 * rx11 + i12 * rx21;
        let m12 = i11 * rx12 + i12 * rx22;
        let m21 = i21 * rx11 + i22 * rx21;
        let m22 = i21 * rx12 + i22 * rx22;
        let tr = m11 + m22;
        let disc = ((m11 - m22) * (m11 - m22) + m12 * m21 * 4.0).sqrt();
        let l1 = (tr + disc) * 0.5;
        let l2 = (tr - disc) * 0.5;
        let l = if l1.re >= l2.re { l1 } else { l2 };
        let v = if m12.norm() > (l - m11).norm() * 1e-12 && m12.norm() > 0.0 { (m12, l - m11) } else { (l - m22, m21) };
        if v.0.norm() <= 0.0 {
            return None;
        }
        let w = (v.1 / v.0).conj();
        w.is_finite().then_some((w, l.re))
    }
    pub fn cbin(&self, i: usize) -> usize {
        let na = self.n() as i64;
        let k = if i as i64 >= na / 2 { i as i64 - na } else { i as i64 };
        (2 * k * self.fdc_n as i64 + na).div_euclid(2 * na).rem_euclid(self.fdc_n as i64) as usize
    }
    pub fn null_of(_aa: f64, bb: f64, ab: C64) -> Option<C64> {
        (bb > 0.0).then(|| -ab / bb)
    }
    pub fn weights_for(&self, peak: bool) -> Option<(C64, Vec<C64>)> {
        let (fs, lo, hi) = (self.fs, self.lo, self.hi);
        if hi <= lo || fs <= 0.0 {
            return None;
        }
        let (aa, bb, ab) = self.band(lo, hi, fs);
        let width = ((hi - lo) / fs * self.n() as f64).round().max(1.0) + 1.0;
        let (nna, nnb, nnab) = self.noise_cov();
        let one = if peak {
            Self::max_snr_of(aa, bb, ab, nna * width, nnb * width, nnab * width)?.0
        } else {
            Self::null_of(aa, bb, ab)?
        };
        let nc = self.fdc_n;
        let mut sum = vec![(0.0f64, 0.0f64, C64::new(0.0, 0.0), 0usize); nc];
        for i in 0..self.n() {
            let j = self.cbin(i);
            sum[j].0 += self.saa[i];
            sum[j].1 += self.sbb[i];
            sum[j].2 += self.sab[i];
            sum[j].3 += 1;
        }
        let df = fs / nc as f64;
        let mut wk = vec![one; nc];
        let mut inside = vec![false; nc];
        for (j, w) in wk.iter_mut().enumerate() {
            let k = if j >= nc / 2 { j as f64 - nc as f64 } else { j as f64 };
            let f = k * df;
            if f < lo - df || f > hi + df {
                continue;
            }
            inside[j] = true;
            let (mut a, mut b, mut c, mut m) = (0.0, 0.0, C64::new(0.0, 0.0), 0usize);
            for d in [nc - 1, 0, 1] {
                let x = sum[(j + d) % nc];
                a += x.0;
                b += x.1;
                c += x.2;
                m += x.3;
            }
            let coh = (c.norm_sqr() / (a * b).max(1e-300)).clamp(0.0, 1.0);
            let got = if peak {
                Self::max_snr_of(a, b, c, nna * m as f64, nnb * m as f64, nnab * m as f64).map(|(v, l)| {
                    let r = (l - 1.0).max(0.0);
                    (v, r / (1.0 + r))
                })
            } else {
                Self::null_of(a, b, c).map(|v| (v, coh))
            };
            if let Some((v, g)) = got {
                *w = v * g + one * (1.0 - g);
            }
        }
        let ins: Vec<usize> = (0..nc).filter(|&j| inside[j]).collect();
        if let (Some(&first), Some(&last)) =
            (ins.iter().min_by_key(|&&j| (j + nc / 2) % nc), ins.iter().max_by_key(|&&j| (j + nc / 2) % nc))
        {
            let (w_hi, w_lo) = (wk[last], wk[first]);
            let gap = (first + nc - last) % nc;
            for step in 1..gap {
                let j = (last + step) % nc;
                let t = step as f64 / gap as f64;
                wk[j] = w_hi * (1.0 - t) + w_lo * t;
            }
        }
        Some((one, wk))
    }
}
