//! Everything from z onward: the tracker, the comb and the weights, on one complex stream. Audio feeds it an analytic
//! signal; IQ feeds it one radar's slice of the band, shifted to zero. Samples go in with `push` and the radar
//! estimate comes out of the last stage's ring at the same index, `latency` samples behind.
//!
//! ```text
//!   z ──comb──► e1 ──weights──► r1 ──comb──► e2 ──weights──► r2
//! ```
//!
//! A tracker watches z for something that repeats and nothing else does: autocorrelation high at one lag and its
//! multiples, low everywhere between (voiced speech and data modes fail the second half). While it is locked:
//!
//! - comb: the radar at sample n is estimated as the mean of z one, two, ... sweeps before and after n, each turned
//!   back by the Doppler phase. The sweep is not a whole number of samples, so each is read through a short
//!   windowed-sinc interpolator.
//! - weights: that estimate also carries a little of everything else. In each time-frequency cell it is scaled by
//!   how well it explains z there (a least-squares weight over about a second), so it is subtracted only where the
//!   radar actually is.
//! - again: r1 is nearly pure radar, so a comb over it is cleaner than one over z; the second pass is what is
//!   subtracted. r1 also gives the Doppler phase, free of the speech that biases it in z.
//!
//! `othr.cpp`'s `Core`, step for step.

use super::math::{CRing, Fft, PI, atan2, pow2_at_least, select_kth, sincos};

pub(super) const TAPS: i32 = 12; // interpolator length
const MAX_SWEEPS: usize = 16;
pub(super) const ZFRAMES: i64 = 64; // analysed frames of z kept for the second pass

const NBANDS: usize = 5; // the whole passband, then four slices of it
pub(super) const AUDIO_EDGES: [f64; 5] = [200.0, 850.0, 1500.0, 2150.0, 2800.0];
const RATE_MIN: f64 = 15.0;
const RATE_MAX: f64 = 100.0;
const ACQ_PEAK: f64 = 0.5;
const ACQ_BASE: f64 = 0.2;
const OFF_RATIO: f64 = 0.5;
const HOLD_SCORE: f64 = 0.15;
const CONFIRM: i32 = 3;
const RELEASE_STEPS: i32 = 12;
const BURST_RELEASE_STEPS: i32 = 32;
const WEIGHT_MAX: f32 = 1.0;
const FRAME_GATE: f64 = 0.2; // a frame's estimate explains this much of the frame, or is scaled down

#[derive(Clone, Copy, Default)]
pub(super) struct Tap {
    pub(super) off: i32, // first sample of the interpolator, relative to n
    pub(super) h: [f32; TAPS as usize],
    cr: f32, // Doppler turn, already divided by the number of taps
    ci: f32,
}

/// Windowed-sinc coefficients to read a signal at integer + mu.
fn frac_filter(mu: f64, h: &mut [f32; TAPS as usize]) {
    for (jj, hv) in h.iter_mut().enumerate() {
        let u = (jj as i32 - TAPS / 2 + 1) as f64 - mu;
        let v = if u.abs() < 1e-9 {
            1.0
        } else if u.abs() >= (TAPS / 2) as f64 {
            0.0
        } else {
            let (s, _c) = sincos(PI * u);
            let (_ws, wc) = sincos(PI * u / (TAPS / 2) as f64);
            s / (PI * u) * 0.5 * (1.0 + wc)
        };
        *hv = v as f32;
    }
}

#[inline]
pub(super) fn tap_read(t: &Tap, re: &[f32], im: &[f32]) -> (f32, f32) {
    let (mut a, mut b) = (0f32, 0f32);
    for j in 0..TAPS as usize {
        a += t.h[j] * re[j];
        b += t.h[j] * im[j];
    }
    (a, b)
}

/// The frames both stages share: their sizes, the window, the transform, scratch, and z's analysed frames.
struct Frames {
    n: i32,
    hop: i32,
    nb: i32,
    ls: i32,
    eframes: i32,
    weight_ahead: i32,
    win: Vec<f32>,
    fft: Fft,
    fr: Vec<f32>,
    fi: Vec<f32>,
    zr: Vec<f32>, // [ZFRAMES][n]
    zi: Vec<f32>,
    zid: Vec<i64>,
}

/// One weighting stage.
struct Stage {
    est: CRing,   // comb output going in
    est_n: i64,   // [0, est_n) written
    est_nz: i64,  // last index written non-zero, or -1
    out: CRing,   // weighted estimate coming out
    out_n: i64,   // [0, out_n) final
    frame: i64,   // next frame to analyse
    er: Vec<f32>, // [eframes][n]
    ei: Vec<f32>,
    eid: Vec<i64>, // frame number in each slot, -1 for an all-zero frame
    num: Vec<f32>, // [ls][nb] per-frame products
    den: Vec<f32>,
    pnz: Vec<u8>, // [ls]
    snum: Vec<f32>,
    sden: Vec<f32>,
    ppos: i32,
    live: i32, // frames in the window with anything in them
}

impl Stage {
    fn new(f: &Frames, ring: i32) -> Stage {
        let (n, nb, ls, ef) = (f.n as usize, f.nb as usize, f.ls as usize, f.eframes as usize);
        Stage {
            est: CRing::new(ring),
            est_n: 0,
            est_nz: -1,
            out: CRing::new(ring),
            out_n: 0,
            frame: 0,
            er: vec![0.0; ef * n],
            ei: vec![0.0; ef * n],
            eid: vec![-1; ef],
            num: vec![0.0; ls * nb],
            den: vec![0.0; ls * nb],
            pnz: vec![0; ls],
            snum: vec![0.0; nb],
            sden: vec![0.0; nb],
            ppos: 0,
            live: 0,
        }
    }
}

/// The comb's taps, and the period and Doppler phase they were made for.
struct Comb {
    past: [Tap; MAX_SWEEPS],
    fut: [Tap; MAX_SWEEPS],
    n_past: i32,
    n_fut: i32,
    period: f64, // samples; what the comb uses
    phase: f64,
}

impl Comb {
    fn set_rotations(&mut self) {
        let nt = self.n_past + self.n_fut;
        if nt == 0 {
            return;
        }
        for k in 1..=self.n_past {
            let (s, c) = sincos(k as f64 * self.phase);
            self.past[k as usize - 1].cr = (c / nt as f64) as f32;
            self.past[k as usize - 1].ci = (s / nt as f64) as f32;
        }
        for k in 1..=self.n_fut {
            let (s, c) = sincos(-k as f64 * self.phase);
            self.fut[k as usize - 1].cr = (c / nt as f64) as f32;
            self.fut[k as usize - 1].ci = (s / nt as f64) as f32;
        }
    }

    fn set_period(&mut self, p: f64, k_past: i32, lookahead: i32) {
        self.period = p;
        self.n_past = k_past;
        let nf = ((lookahead as f64 / p) as i32).min(MAX_SWEEPS as i32);
        self.n_fut = nf;
        for k in 1..=self.n_past {
            let pos = -k as f64 * p;
            let fl = pos.floor();
            let t = &mut self.past[k as usize - 1];
            t.off = fl as i32 - TAPS / 2 + 1;
            frac_filter(pos - fl, &mut t.h);
        }
        for k in 1..=self.n_fut {
            let pos = k as f64 * p;
            let fl = pos.floor();
            let t = &mut self.fut[k as usize - 1];
            t.off = fl as i32 - TAPS / 2 + 1;
            frac_filter(pos - fl, &mut t.h);
        }
        self.set_rotations();
    }

    /// `past_only`: after a reset the sweeps ahead are another frequency's audio, so the estimate is made from those
    /// behind alone, and scaled up to match.
    #[inline]
    fn comb(&self, src: &CRing, i: i64, past_only: bool) -> (f32, f32) {
        let (mut ar, mut ai) = (0f32, 0f32);
        for t in &self.past[..self.n_past as usize] {
            let at = i + t.off as i64;
            let (sr, si) = tap_read(t, src.r(at), src.m(at));
            ar += sr * t.cr - si * t.ci;
            ai += sr * t.ci + si * t.cr;
        }
        if past_only {
            let up = if self.n_past != 0 { (self.n_past + self.n_fut) as f32 / self.n_past as f32 } else { 0.0 };
            return (ar * up, ai * up);
        }
        for t in &self.fut[..self.n_fut as usize] {
            let at = i + t.off as i64;
            let (sr, si) = tap_read(t, src.r(at), src.m(at));
            ar += sr * t.cr - si * t.ci;
            ai += sr * t.ci + si * t.cr;
        }
        (ar, ai)
    }
}

/// Value of a complex sequence at a fractional index.
fn interp(re: &[f32], im: &[f32], len: i32, pos: f64) -> (f64, f64) {
    let fl = pos.floor();
    let mut h = [0f32; TAPS as usize];
    frac_filter(pos - fl, &mut h);
    let base = fl as i32 - TAPS / 2 + 1;
    let (mut a, mut b) = (0f64, 0f64);
    for (j, &hj) in h.iter().enumerate() {
        let k = base + j as i32;
        if k < 0 || k >= len {
            continue;
        }
        a += (hj * re[k as usize]) as f64;
        b += (hj * im[k as usize]) as f64;
    }
    (a, b)
}

/// The largest value within w of c, and where a parabola through it peaks: (pos, val).
fn peak_near(mag: &[f32], len: i32, c: f64, w: f64) -> (f64, f64) {
    let mut lo = (c - w) as i32;
    let mut hi = (c + w) as i32 + 2;
    if lo < 1 {
        lo = 1;
    }
    if hi > len - 1 {
        hi = len - 1;
    }
    if hi <= lo {
        return (c, 0.0);
    }
    let mut j = lo;
    for i in lo..hi {
        if mag[i as usize] > mag[j as usize] {
            j = i;
        }
    }
    let mut off = 0.0;
    if j > lo && j < hi - 1 {
        let (p, q, s) = (mag[j as usize - 1] as f64, mag[j as usize] as f64, mag[j as usize + 1] as f64);
        let den = p - 2.0 * q + s;
        if den != 0.0 {
            off = 0.5 * (p - s) / den;
        }
    }
    (j as f64 + off, mag[j as usize] as f64)
}

/// How much autocorrelation there is away from the repeats. A radar has none; voiced speech whose pitch divides the
/// period, and data modes, have plenty.
fn off_level(fs: f64, scratch: &mut [f32], mag: &[f32], len: i32, l: f64) -> f64 {
    let g = (0.003 * fs) as i32;
    let hi = ((2.5 * l) as i32).min(len);
    let mut n = 0;
    for i in g..hi {
        let (d1, d2) = (i as f64 - l, i as f64 - 2.0 * l);
        let g = g as f64;
        if (d1 >= -g && d1 <= g) || (d2 >= -g && d2 <= g) {
            continue;
        }
        scratch[n as usize] = mag[i as usize];
        n += 1;
    }
    if n == 0 {
        return 1.0;
    }
    select_kth(scratch, n, (0.99 * (n - 1) as f64) as i32) as f64
}

/// Whether one band's autocorrelation shows a radar: (lag, peak).
fn acquire_band(fs: f64, scratch: &mut [f32], mag: &[f32], len: i32) -> Option<(f64, f64)> {
    let (a, b) = ((fs / RATE_MAX) as i32, (fs / RATE_MIN) as i32);
    if b >= len {
        return None;
    }
    let mut mx = 0f32;
    for i in a..b {
        scratch[(i - a) as usize] = mag[i as usize];
        if mag[i as usize] > mx {
            mx = mag[i as usize];
        }
    }
    let base = select_kth(scratch, b - a, (b - a) / 2) as f64;
    let mut i = a;
    while i < b && mag[i as usize] < 0.85f32 * mx {
        i += 1;
    }
    while i + 1 < b && mag[i as usize + 1] > mag[i as usize] {
        i += 1;
    }
    let (mut lag, mut pk) = peak_near(mag, len, i as f64, 1.0);
    // Locked on every second (third, fourth) sweep? Take the real one.
    for m in (2..=4).rev() {
        let c = lag / m as f64;
        if c < a as f64 {
            continue;
        }
        let (l2, p2) = peak_near(mag, len, c, 2.0);
        if p2 >= 0.6 * pk && p2 > 5.0 * base {
            lag = l2;
            pk = p2;
            break;
        }
    }
    let ok = pk >= ACQ_PEAK && base <= ACQ_BASE && off_level(fs, scratch, mag, len, lag) <= OFF_RATIO * pk;
    ok.then_some((lag, pk))
}

pub(super) struct Core {
    pub(super) fs: f64,
    passes: i32,
    k_past: i32,
    lookahead: i32,             // samples of future the comb may use
    comb_ahead: i32,            // that plus the interpolator's reach
    pub(super) latency: i32,    // samples from a z going in to its estimate being final
    pub(super) edges: [f64; 5], // the passband, and where it is cut in four, Hz

    z: CRing,
    pub(super) zn: i64, // samples pushed; also the core's clock

    fr: Frames,
    st: [Stage; 2],
    comb: Comb,

    // Doppler phase from r1
    fbr: f64,
    fbi: f64,
    fb_n: i64,
    fb_count: i64,

    // tracker
    pub(super) locked: i32,
    trk: f64, // the tracker's own period, samples
    cand: f64,
    last_p: f64, // the period of the last lock, for a burst radar coming back
    last_pt: i64,
    bursty: bool,    // this lock is a radar coming back: ride out its gaps
    comb_until: i64, // after a reset: samples before this still get the old radar's comb
    reset_z: i64,    // where the last reset fell
    count: i32,
    miss: i32,
    fine: i32,
    trk_phase: f64,
    pub(super) score: f64,
    pub(super) lock_t: i64,
    unlock_t: i64,
    pub(super) locks: i64,
    step: i32,
    since_step: i32,
    acq_w: i32,
    hold_w: i32,
    acq_n: i32,
    hold_n: i32,
    lneed: i32,
    fft_a: Fft,
    fft_h: Fft,
    jr: Vec<f32>,
    ji: Vec<f32>,
    p2: Vec<f32>,
    mag: [Vec<f32>; NBANDS],
    full_r: Vec<f32>,
    full_i: Vec<f32>,
    scratch: Vec<f32>,
    job_kind: i32,
    job_slice: i32,
    job_n: i32,
    job_l: i32,
    job_bin: [i32; 5],
    job_r0: [f64; NBANDS],
}

impl Core {
    /// `core_init`.
    pub(super) fn new(
        fs: f64,
        mut lookahead_s: f32,
        mut weight_ahead: i32,
        mut past: i32,
        passes: i32,
        edges: &[f64; 5],
        all_bins: bool,
    ) -> Box<Core> {
        past = past.clamp(1, MAX_SWEEPS as i32);
        weight_ahead = weight_ahead.clamp(0, 16);
        lookahead_s = lookahead_s.clamp(0.0, 0.4f32);
        let passes = if passes == 1 { 1 } else { 2 };
        let lookahead = (lookahead_s as f64 * fs) as i32;
        let comb_ahead = lookahead + TAPS / 2 + 1;

        let n = pow2_at_least(0.03 * fs); // 43 ms at 12 kHz
        let hop = n / 2;
        // An analytic signal has nothing below zero, so half the bins will do.
        let nb = if all_bins { n } else { n / 2 + 1 };
        let ls = (1.0 * fs / hop as f64 + 0.5) as i32;
        let eframes = weight_ahead + 2;
        let latency = passes * (comb_ahead + (2 + weight_ahead) * hop) + 1;

        let z = CRing::new(pow2_at_least(2.2 * fs));
        let small = pow2_at_least(0.9 * fs);

        let win = (0..n)
            .map(|i| {
                let (_s, c) = sincos(2.0 * PI * i as f64 / n as f64);
                (0.5 * (1.0 - c)).sqrt() as f32 // root of a periodic Hann: overlap-adds to one
            })
            .collect();
        let fr = Frames {
            n,
            hop,
            nb,
            ls,
            eframes,
            weight_ahead,
            win,
            fft: Fft::new(n),
            fr: vec![0.0; n as usize],
            fi: vec![0.0; n as usize],
            zr: vec![0.0; ZFRAMES as usize * n as usize],
            zi: vec![0.0; ZFRAMES as usize * n as usize],
            zid: vec![-1; ZFRAMES as usize],
        };
        let st = [Stage::new(&fr, small), Stage::new(&fr, small)];

        // tracker
        let step = (0.25 * fs) as i32;
        let acq_w = (0.5 * fs) as i32;
        let hold_w = (2.0 * fs) as i32;
        let lneed = (8.05 * fs / RATE_MIN) as i32 + 32;
        let acq_n = pow2_at_least(acq_w as f64 + 2.5 * fs / RATE_MIN + 16.0);
        let hold_n = pow2_at_least((hold_w + lneed) as f64);
        let (hn, ln) = (hold_n as usize, lneed as usize);
        Box::new(Core {
            fs,
            passes,
            k_past: past,
            lookahead,
            comb_ahead,
            latency,
            edges: *edges,
            z,
            zn: 0,
            fr,
            st,
            comb: Comb {
                past: [Tap::default(); MAX_SWEEPS],
                fut: [Tap::default(); MAX_SWEEPS],
                n_past: 0,
                n_fut: 0,
                period: 0.0,
                phase: 0.0,
            },
            fbr: 0.0,
            fbi: 0.0,
            fb_n: 0,
            fb_count: 0,
            locked: 0,
            trk: 0.0,
            cand: 0.0,
            last_p: 0.0,
            last_pt: 0,
            bursty: false,
            comb_until: 0,
            reset_z: 0,
            count: 0,
            miss: 0,
            fine: 0,
            trk_phase: 0.0,
            score: 0.0,
            lock_t: 0,
            unlock_t: -1,
            locks: 0,
            step,
            since_step: 0,
            acq_w,
            hold_w,
            acq_n,
            hold_n,
            lneed,
            fft_a: Fft::new(acq_n),
            fft_h: Fft::new(hold_n),
            jr: vec![0.0; hn],
            ji: vec![0.0; hn],
            p2: vec![0.0; hn],
            mag: std::array::from_fn(|_| vec![0.0; ln]),
            full_r: vec![0.0; ln],
            full_i: vec![0.0; ln],
            scratch: vec![0.0; ln],
            job_kind: 0,
            job_slice: 0,
            job_n: 0,
            job_l: 0,
            job_bin: [0; 5],
            job_r0: [0.0; NBANDS],
        })
    }

    pub(super) fn hop(&self) -> i32 {
        self.fr.hop
    }

    pub(super) fn period(&self) -> f64 {
        self.comb.period
    }

    /// The period that makes the first sweeps line up best, to a fraction of a sample: the tracker's own figure is
    /// good to a part in a thousand, and at 2.5 kHz of audio eight sweeps of that is most of a cycle.
    fn refine(&self, p0: f64) -> f64 {
        let mut kmax = 8;
        while kmax > 1 && kmax as f64 * p0 * 1.003 + TAPS as f64 >= self.job_l as f64 {
            kmax -= 1;
        }
        const STEPS: usize = 41;
        let mut v = [0f64; STEPS];
        let mut best = 0;
        for s in 0..STEPS {
            let p = p0 * (1.0 + (-0.002 + 0.004 * s as f64 / (STEPS - 1) as f64));
            let mut sum = 0.0;
            for k in 1..=kmax {
                let (vr, vi) = interp(&self.full_r, &self.full_i, self.job_l, k as f64 * p);
                sum += (vr * vr + vi * vi).sqrt();
            }
            v[s] = sum;
            if sum > v[best] {
                best = s;
            }
        }
        let mut off = 0.0;
        if best > 0 && best < STEPS - 1 {
            let den = v[best - 1] - 2.0 * v[best] + v[best + 1];
            if den != 0.0 {
                off = 0.5 * (v[best - 1] - v[best + 1]) / den;
            }
        }
        p0 * (1.0 + (-0.002 + 0.004 * (best as f64 + off) / (STEPS - 1) as f64))
    }

    fn start_job(&mut self) {
        let kind = if self.locked != 0 { 2 } else { 1 };
        let mut w = if kind == 2 { self.hold_w } else { self.acq_w };
        if self.zn < w as i64 {
            if kind == 1 {
                return; // acquire only on a full window
            }
            w = self.zn as i32;
        }
        // ...and one that is all from after the last reset: what came before is another frequency's audio.
        if kind == 1 && self.zn - self.reset_z < w as i64 {
            return;
        }
        self.job_kind = kind;
        self.job_slice = 0;
        self.job_n = if kind == 2 { self.hold_n } else { self.acq_n };
        self.job_l = if self.job_n / 2 < self.lneed { self.job_n / 2 } else { self.lneed };
        if self.job_l > self.job_n - w {
            self.job_l = self.job_n - w; // lags the zero padding keeps clean
        }
        let w = w as usize;
        let zr = &self.z.r(self.zn - w as i64)[..w];
        let zi = &self.z.m(self.zn - w as i64)[..w];
        let (mut mr, mut mi) = (0f64, 0f64);
        for i in 0..w {
            mr += zr[i] as f64;
            mi += zi[i] as f64;
        }
        mr /= w as f64;
        mi /= w as f64;
        for i in 0..w {
            self.jr[i] = zr[i] - mr as f32;
            self.ji[i] = zi[i] - mi as f32;
        }
        for i in w..self.job_n as usize {
            self.jr[i] = 0.0;
            self.ji[i] = 0.0;
        }
        // Signed: a slice of IQ is centred on zero, so half of it is negative frequencies, which sit at the top of
        // the transform.
        for b in 0..5 {
            self.job_bin[b] = (self.edges[b] * self.job_n as f64 / self.fs + 0.5).floor() as i32;
        }
    }

    fn run_job_slice(&mut self) {
        if self.job_kind == 0 {
            return;
        }
        let (n, l) = (self.job_n, self.job_l as usize);
        let f = if self.job_kind == 2 { &self.fft_h } else { &self.fft_a };
        if self.job_slice == 0 {
            f.forward(&mut self.jr, &mut self.ji);
            for k in self.job_bin[0]..self.job_bin[4] {
                let i = (k & (n - 1)) as usize;
                self.p2[i] = self.jr[i] * self.jr[i] + self.ji[i] * self.ji[i];
            }
            self.full_r[..l].fill(0.0);
            self.full_i[..l].fill(0.0);
            self.job_r0[0] = 0.0;
            self.job_slice = 1;
            return;
        }
        if self.job_slice <= 4 {
            let b = self.job_slice as usize; // 1..4: the four slices of the passband
            self.jr[..n as usize].fill(0.0);
            self.ji[..n as usize].fill(0.0);
            for k in self.job_bin[b - 1]..self.job_bin[b] {
                let i = (k & (n - 1)) as usize;
                self.jr[i] = self.p2[i];
            }
            f.inverse(&mut self.jr, &mut self.ji);
            let r0 = self.jr[0] as f64;
            self.job_r0[b] = r0;
            self.job_r0[0] += r0;
            let inv = if r0 > 0.0 { (1.0 / r0) as f32 } else { 0.0 };
            let m = &mut self.mag[b];
            for li in 0..l {
                let (re, im) = (self.jr[li], self.ji[li]);
                m[li] = (re * re + im * im).sqrt() * inv;
                self.full_r[li] += re;
                self.full_i[li] += im;
            }
            self.job_slice += 1;
            return;
        }
        let inv = if self.job_r0[0] > 0.0 { (1.0 / self.job_r0[0]) as f32 } else { 0.0 };
        for li in 0..l {
            self.mag[0][li] = (self.full_r[li] * self.full_r[li] + self.full_i[li] * self.full_i[li]).sqrt() * inv;
        }
        self.job_decide();
        self.job_kind = 0;
    }

    fn use_period(&mut self, fresh: f64) {
        // The radar's clock and ours do not drift on the scale of a dwell, so the fine period is averaged for as
        // long as the lock lasts.
        self.fine += 1;
        let g = if self.fine < 32 { 1.0 / self.fine as f64 } else { 1.0 / 32.0 };
        let p = if self.fine == 1 { fresh } else { self.comb.period + (fresh - self.comb.period) * g };
        let (vr, vi) = interp(&self.full_r, &self.full_i, self.job_l, p);
        self.trk_phase = atan2(vi, vr);
        if self.fb_count < (0.5 * self.fs) as i64 {
            self.comb.phase = self.trk_phase;
        }
        self.comb.set_period(p, self.k_past, self.lookahead);
    }

    fn job_decide(&mut self) {
        let l = self.job_l;
        if self.job_kind == 1 {
            let (mut best_lag, mut best_pk) = (0f64, 0f64);
            let mut ok = false;
            for b in 0..NBANDS {
                if self.job_r0[b] <= 0.0 {
                    continue;
                }
                if let Some((lag, pk)) = acquire_band(self.fs, &mut self.scratch, &self.mag[b], l)
                    && pk > best_pk
                {
                    best_lag = lag;
                    best_pk = pk;
                    ok = true;
                }
            }
            self.score = best_pk;
            if !ok {
                self.cand = 0.0;
                self.count = 0;
                return;
            }
            if self.cand > 0.0 && (best_lag - self.cand).abs() / self.cand < 0.01 {
                self.count += 1;
            } else {
                self.cand = best_lag;
                self.count = 1;
            }
            // A radar that was here a moment ago at this very rate (the Chinese ones come in bursts of a few
            // seconds) need not prove itself three times.
            let back = self.last_p > 0.0
                && (best_lag - self.last_p).abs() / self.last_p < 0.01
                && self.zn - self.last_pt < (300.0 * self.fs) as i64;
            if self.count >= if back { 1 } else { CONFIRM } {
                self.locked = 1;
                self.bursty = back;
                self.trk = best_lag;
                self.miss = 0;
                self.fine = 0;
                self.fbr = 0.0;
                self.fbi = 0.0;
                self.fb_count = 0;
                self.lock_t = self.zn;
                self.locks += 1;
                let p = self.refine(self.trk);
                self.use_period(p);
            }
            return;
        }
        // Holding: is it still there at the period we have?
        let p = self.trk;
        let mut best = -1.0;
        let mut bi = 0;
        for b in 0..NBANDS {
            if self.job_r0[b] <= 0.0 {
                continue;
            }
            let (_pos, c1) = peak_near(&self.mag[b], l, p, 2.0);
            let sc = c1 - off_level(self.fs, &mut self.scratch, &self.mag[b], l, p);
            if sc > best {
                best = sc;
                bi = b;
            }
        }
        self.score = if best < 0.0 { 0.0 } else { best };
        if best >= HOLD_SCORE {
            let mut m = 8;
            while m > 1 && m as f64 * p * 1.004 + 4.0 >= l as f64 {
                m -= 1;
            }
            let w = 0.004 * m as f64 * p;
            let (lag, _v) = peak_near(&self.mag[bi], l, m as f64 * p, if w < 2.0 { 2.0 } else { w });
            self.trk = 0.8 * self.trk + 0.2 * lag / m as f64;
            self.miss = 0;
            let fresh = self.refine(self.trk);
            self.use_period(fresh);
        } else {
            self.miss += 1;
            if self.miss >= if self.bursty { BURST_RELEASE_STEPS } else { RELEASE_STEPS } {
                self.locked = 0;
                self.cand = 0.0;
                self.count = 0;
                self.unlock_t = self.zn;
                self.last_p = self.comb.period;
                self.last_pt = self.zn;
            }
        }
    }

    fn advance(&mut self) {
        let h = self.fr.hop as i64;
        let active =
            self.locked != 0 || (self.unlock_t >= 0 && self.zn - self.unlock_t < (self.fr.ls as i64 + ZFRAMES) * h);
        let locked = self.locked != 0;
        for p in 0..self.passes as usize {
            let (s0, s1) = self.st.split_at_mut(1);
            let (src, src_n, s) =
                if p == 0 { (&self.z, self.zn, &mut s0[0]) } else { (&s0[0].out, s0[0].out_n, &mut s1[0]) };
            // Locked: every sample gets an estimate. After a reset: only the samples that were already in hand, in
            // both passes - the second pass's comb reaches back into the first's estimate, and left running it
            // would go on predicting the old radar into the new frequency's audio for as many sweeps as it has
            // taps.
            let on = locked || s.est_n < self.comb_until;
            while s.est_n + (self.comb_ahead as i64) < src_n {
                let (mut er, mut ei) = (0f32, 0f32);
                if on && s.est_n > 0 {
                    (er, ei) = self.comb.comb(src, s.est_n, !locked);
                    if er != 0.0 || ei != 0.0 {
                        s.est_nz = s.est_n;
                    }
                }
                s.est.put(s.est_n, er, ei);
                s.est_n += 1;
            }
            while s.est_n >= (s.frame + 1) * h {
                stage_frame(&mut self.fr, &self.z, s, p == 0, active);
            }

            if p == 0 {
                // The Doppler phase, from the first estimate: one sweep against the one before it.
                let a = 1.0 / (2.0 * self.fs);
                let s = &self.st[0];
                while self.fb_n < s.out_n {
                    if locked && self.fb_n > 0 {
                        let t = &self.comb.past[0];
                        let at = self.fb_n + t.off as i64;
                        let (br, bi) = tap_read(t, s.out.r(at), s.out.m(at));
                        let (ar, ai) = s.out.at(self.fb_n);
                        self.fbr += ((ar * br + ai * bi) as f64 - self.fbr) * a;
                        self.fbi += ((ai * br - ar * bi) as f64 - self.fbi) * a;
                        self.fb_count += 1;
                    }
                    self.fb_n += 1;
                }
                if locked && self.fb_count >= (0.5 * self.fs) as i64 && (self.fbr != 0.0 || self.fbi != 0.0) {
                    self.comb.phase = atan2(self.fbi, self.fbr);
                    self.comb.set_rotations();
                }
            }
        }
    }

    #[inline]
    pub(super) fn push(&mut self, re: f32, im: f32) {
        self.z.put(self.zn, re, im);
        self.zn += 1;
    }

    /// After pushing c samples (at most a hop): move the stages on, and give the tracker its turn.
    pub(super) fn run(&mut self, c: i32) {
        self.advance();
        self.since_step += c;
        if self.since_step >= self.step && self.job_kind == 0 {
            self.since_step = 0;
            self.start_job();
            // Looking for a radar is five small transforms: do them now, and the answer is a fifth of a second
            // sooner. Holding one is five large ones, a slice at a time.
            while self.job_kind == 1 {
                self.run_job_slice();
            }
        } else {
            self.run_job_slice();
        }
    }

    /// A retune. The tracker starts again, but two things are kept.
    ///
    /// The audio already in the delay line is the old frequency's, radar and all, and it has yet to come out: it
    /// goes on being combed with the radar it was locked to, or the listener hears half a second of bare radar on
    /// arriving somewhere quiet.
    ///
    /// And the rate is remembered, as for a burst radar: a retune within a radar's 10-20 kHz lands on the same
    /// radar, and it need not prove itself three times over to be taken back.
    pub(super) fn reset(&mut self) {
        if self.locked != 0 {
            self.unlock_t = self.zn;
            self.comb_until = self.zn;
            self.last_p = self.comb.period;
            self.last_pt = self.zn;
        }
        self.reset_z = self.zn;
        self.locked = 0;
        self.cand = 0.0;
        self.count = 0;
        self.miss = 0;
        self.job_kind = 0;
        self.score = 0.0;
    }

    /// Still putting out an estimate (locked, or the tail of one just released)?
    #[inline]
    pub(super) fn busy(&self) -> bool {
        self.locked != 0
            || (self.unlock_t >= 0
                && self.zn - self.unlock_t
                    < (self.fr.ls as i64 + ZFRAMES + 8) * self.fr.hop as i64 + self.latency as i64)
    }

    #[inline]
    pub(super) fn estimate(&self, i: i64) -> (f32, f32) {
        let last = &self.st[self.passes as usize - 1];
        if i >= 0 && i < last.out_n { last.out.at(i) } else { (0.0, 0.0) }
    }
}

/// Analyse frame j of the stage's estimate against z, then put out the frame `weight_ahead` behind it.
fn stage_frame(o: &mut Frames, z: &CRing, s: &mut Stage, first: bool, active: bool) {
    let (n, hh, nb) = (o.n as usize, o.hop as i64, o.nb as usize);
    let j = s.frame;
    let start = (j - 1) * hh;

    // z's frame: made by the first stage, read back by the second.
    let zs = (j & (ZFRAMES - 1)) as usize;
    if first {
        if active {
            let (zr, zi) = (z.r(start), z.m(start));
            let (fzr, fzi) = (&mut o.zr[zs * n..(zs + 1) * n], &mut o.zi[zs * n..(zs + 1) * n]);
            for i in 0..n {
                fzr[i] = zr[i] * o.win[i];
                fzi[i] = zi[i] * o.win[i];
            }
            o.fft.forward(fzr, fzi);
            o.zid[zs] = j;
        } else {
            o.zid[zs] = -1;
        }
    }
    let have_z = o.zid[zs] == j;

    // The estimate's frame. Nothing in it: nothing to transform.
    let es = (j % o.eframes as i64) as usize;
    let nz = have_z && s.est_nz >= start;
    if nz {
        let (er, ei) = (s.est.r(start), s.est.m(start));
        let (fer, fei) = (&mut s.er[es * n..(es + 1) * n], &mut s.ei[es * n..(es + 1) * n]);
        for i in 0..n {
            fer[i] = er[i] * o.win[i];
            fei[i] = ei[i] * o.win[i];
        }
        o.fft.forward(fer, fei);
        s.eid[es] = j;
    } else {
        s.eid[es] = -1;
    }

    // Slide the window of products along by one frame.
    let pp = s.ppos as usize;
    if s.pnz[pp] != 0 {
        for b in 0..nb {
            s.snum[b] -= s.num[pp * nb + b];
            s.sden[b] -= s.den[pp * nb + b];
        }
        s.live -= 1;
    }
    if nz {
        let (zr, zi) = (&o.zr[zs * n..], &o.zi[zs * n..]);
        let (er, ei) = (&s.er[es * n..], &s.ei[es * n..]);
        for b in 0..nb {
            let pn = zr[b] * er[b] + zi[b] * ei[b];
            let pd = er[b] * er[b] + ei[b] * ei[b];
            s.num[pp * nb + b] = pn;
            s.den[pp * nb + b] = pd;
            s.snum[b] += pn;
            s.sden[b] += pd;
        }
        s.live += 1;
    }
    s.pnz[pp] = nz as u8;
    s.ppos = (s.ppos + 1) % o.ls;
    if s.live == 0 {
        // no drift carried over
        s.snum.fill(0.0);
        s.sden.fill(0.0);
    }

    // Put out frame jw.
    let jw = j - o.weight_ahead as i64;
    if jw >= 0 {
        let ws = (jw % o.eframes as i64) as usize;
        let ostart = (jw - 1) * hh;
        if s.eid[ws] == jw && s.live != 0 {
            let (wr, wi) = (&s.er[ws * n..(ws + 1) * n], &s.ei[ws * n..(ws + 1) * n]);
            // The weights are a second's worth of evidence, so for a while after the radar goes - it stopped, or
            // the dial left it - they still say "subtract"; and the comb, built from the sweeps just past, still has
            // a radar to offer. Subtracting it from audio with no radar in it *adds* one. This frame's own
            // agreement with its estimate has no such memory: an estimate that explains nothing of this frame is
            // not used on it.
            let mut gate = 1f32;
            let zj = (jw & (ZFRAMES - 1)) as usize;
            if o.zid[zj] == jw {
                let (yr, yi) = (&o.zr[zj * n..], &o.zi[zj * n..]);
                let (mut num, mut den) = (0f64, 0f64);
                for b in 0..nb {
                    num += (yr[b] * wr[b] + yi[b] * wi[b]) as f64;
                    den += (wr[b] * wr[b] + wi[b] * wi[b]) as f64;
                }
                let rho = if den > 0.0 { num / den } else { 0.0 };
                gate = (if rho <= 0.0 {
                    0.0
                } else if rho >= FRAME_GATE {
                    1.0
                } else {
                    rho / FRAME_GATE
                }) as f32;
            }
            for b in 0..nb {
                let lo = if b > 0 { b - 1 } else { b };
                let hi = if b < nb - 1 { b + 1 } else { b };
                let (mut num, mut den) = (0f32, 0f32);
                for k in lo..=hi {
                    num += s.snum[k];
                    den += s.sden[k];
                }
                let w = (if den > 0.0 { num / den } else { 0.0 }).clamp(0.0, WEIGHT_MAX);
                o.fr[b] = gate * w * wr[b];
                o.fi[b] = gate * w * wi[b];
            }
            o.fr[nb..n].fill(0.0);
            o.fi[nb..n].fill(0.0);
            o.fft.inverse(&mut o.fr, &mut o.fi);
            let sc = 1.0f32 / n as f32;
            let h = hh as usize;
            for i in 0..h {
                let a = o.fr[i] * o.win[i] * sc;
                let b2 = o.fi[i] * o.win[i] * sc;
                let (pr, pi) = s.out.at(ostart + i as i64);
                s.out.put(ostart + i as i64, pr + a, pi + b2);
            }
            for i in h..n {
                s.out.put(ostart + i as i64, o.fr[i] * o.win[i] * sc, o.fi[i] * o.win[i] * sc);
            }
        } else {
            for i in hh as usize..n {
                s.out.put(ostart + i as i64, 0.0, 0.0);
            }
        }
        s.out_n = jw * hh;
    }
    s.frame += 1;
}
