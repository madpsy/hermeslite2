//! The IQ front end.
//!
//! In IQ the radar is seen whole: 10-20 kHz of it, where an SSB passband sees two or three. That is a steadier lock
//! and a better template, and it is ahead of any AGC. It also means there can be several radars in the band at once,
//! each with its own rate, so the band is cut up first:
//!
//! ```text
//!   x ──frames──► FFT ──┬─ bins of radar A ─► core A ─┐
//!                       ├─ bins of radar B ─► core B ─┼─► FFT⁻¹ ──(−)──► y
//!                       │                             │            ▲
//!                       └─ power spectrum ─► detector │   x, delayed
//! ```
//!
//! The frames overlap by half under the root of a Hann window at both ends, so taking a block of bins out,
//! inverse-transforming it at its own size, and overlap-adding gives that slice of the band as a stream at a lower
//! rate, centred on zero: the core's input. Its estimate goes back the same way, into the same bins, and the sum of
//! every radar's is subtracted from x. As in audio, x itself goes through nothing but a delay.
//!
//! The detector is a threshold on the smoothed power spectrum: anything 6 dB over the quiet part of the band and
//! more than 7 kHz wide gets a core. Whether it is a radar is the core's tracker's business, not the detector's: a
//! broadcast station gets a core too, which listens, finds nothing that repeats, and costs next to nothing.
//!
//! `othr.cpp`'s `Iq`, step for step.

use super::MAX_BLOCK;
use super::core::{Core, TAPS};
use super::math::{CRing, Fft, PI, pow2_at_least, select_kth, sincos};

pub(super) const NCH: usize = 3;
const REGION_MIN_HZ: f64 = 7000.0; // the narrowest radars are 10 kHz; data modes stop at about 6
/// Following a radar's skirts (`Iq::skirts`): down to where the spectrum is this much over the noise (1 dB), at most
/// `SKIRT_MAX_HZ` past the region, the slice then taking `SKIRT_MARGIN_HZ` more.
const SKIRT_STOP: f32 = 1.26;
const SKIRT_MAX_HZ: f64 = 3000.0;
const SKIRT_MARGIN_HZ: f64 = 750.0;
const SKIRT_SPAN: f64 = 0.42;

pub(super) struct Channel {
    pub(super) core: Option<Box<Core>>, // made the first time the slot is used
    active: bool,
    kc: i32, // centre bin of the slice, even (see analyse)
    d0: i32, // the bins it takes, from kc: the region and a margin, no more
    d1: i32,
    pub(super) lo: f64, // the region it was made for, Hz from the centre
    pub(super) hi: f64,
    pub(super) bw: f64,
    off: i64,      // the band's decimated index minus the core's
    gone: i32,     // detector passes since the region was last seen
    born: i64,     // frame it was (re)assigned
    or_: Vec<f32>, // second half of the last slice frame, waiting for the next
    oi: Vec<f32>,
}

pub(super) struct Iq {
    n: i32,
    nh: i32,
    m: i32,
    mh: i32,
    d: f64,   // N / M
    fsc: f64, // the cores' rate
    f_n: Fft,
    f_m: Fft,
    win_n: Vec<f32>,
    win_m: Vec<f32>,
    x: CRing,
    pub(super) t: i64,
    a_frame: i64,
    s_frame: i64,
    xr: Vec<f32>,
    xi: Vec<f32>,
    mr: Vec<f32>,
    mi: Vec<f32>,
    psd: Vec<f32>,
    sm: Vec<f32>,
    scratch: Vec<f32>,
    psd_frames: i32,
    det_every: i32,
    since_det: i32,
    pub(super) ch: [Channel; NCH],
    est: CRing,
    est_n: i64,
    delay: i32,  // samples before a frame of estimate can be made
    whole: bool, // the stream is narrower than a radar: one core, on all of it
    /// Not the reference's: each channel's slice reaches past its region (6 dB over the floor, and 1.5 kHz) to where
    /// the radar's skirts meet the floor. A strong radar is still well over the noise beyond its 6 dB edges (2-4 dB
    /// a kilohertz and more out, on a 40/s radar on 40 m), and the reference left that there. The tracker still
    /// listens to the region alone.
    pub(super) skirts: bool,
    passes: i32,
    lookahead: f32,
    weight_ahead: i32,
    past: i32,
    fs: f64,
}

impl Iq {
    /// `iq_init`: the front end, and the stage's latency.
    pub(super) fn new(fs: f64, lookahead_s: f32, weight_ahead: i32, past: i32, passes: i32) -> (Box<Iq>, i32) {
        let n = pow2_at_least(0.03 * fs);
        let nh = n / 2;
        // The cores run at 24-48 kHz: room for a 30 kHz radar, and for the comb's interpolator, which wants the
        // signal clear of the band's edges. A 12 kHz stream is therefore interpolated, not decimated.
        let mut m = n;
        while fs * m as f64 / n as f64 > 48000.0 {
            m /= 2;
        }
        while fs * m as f64 / (n as f64) < 24000.0 {
            m *= 2;
        }
        let mh = m / 2;
        let d = n as f64 / m as f64;
        let fsc = fs / d;
        let big = n.max(m) as usize;
        let hann = |len: i32| -> Vec<f32> {
            (0..len)
                .map(|i| {
                    let (_s, c) = sincos(2.0 * PI * i as f64 / len as f64);
                    (0.5 * (1.0 - c)).sqrt() as f32
                })
                .collect()
        };
        let chan = || Channel {
            core: None,
            active: false,
            kc: 0,
            d0: 0,
            d1: 0,
            lo: 0.0,
            hi: 0.0,
            bw: 0.0,
            off: 0,
            gone: 0,
            born: 0,
            or_: vec![0.0; mh as usize],
            oi: vec![0.0; mh as usize],
        };
        // A 12 kHz stream is narrower than any radar. One that is there fills it edge to edge, so there is no quiet
        // part of the band to measure it against and the detector would never see it. Such a stream gets one core
        // on the whole of it, always, and the core's tracker says whether what is in it repeats.
        let whole = fs <= 24000.0;
        let det_every = ((0.5 * fs / nh as f64 + 0.5) as i32).max(1);

        // What a core's latency will be, without making one: Core::new's sum.
        let cn = pow2_at_least(0.03 * fsc);
        let c_ahead = (lookahead_s as f64 * fsc) as i32 + TAPS / 2 + 1;
        let core_lat = (if passes == 1 { 1 } else { 2 }) * (c_ahead + (2 + weight_ahead) * (cn / 2)) + 1;
        let delay = 2 * nh + (d * (core_lat + 2) as f64) as i32 + 1;
        let latency = delay + 2 * nh + 1;
        let q = Box::new(Iq {
            n,
            nh,
            m,
            mh,
            d,
            fsc,
            f_n: Fft::new(n),
            f_m: Fft::new(m),
            win_n: hann(n),
            win_m: hann(m),
            x: CRing::new(pow2_at_least((latency + 2 * n + MAX_BLOCK as i32) as f64)),
            t: 0,
            a_frame: 0,
            s_frame: 0,
            xr: vec![0.0; n as usize],
            xi: vec![0.0; n as usize],
            mr: vec![0.0; big],
            mi: vec![0.0; big],
            psd: vec![0.0; n as usize],
            sm: vec![0.0; n as usize],
            scratch: vec![0.0; n as usize],
            psd_frames: 0,
            det_every,
            since_det: 0,
            ch: [chan(), chan(), chan()],
            est: CRing::new(pow2_at_least((4 * n + MAX_BLOCK as i32) as f64)),
            est_n: 0,
            delay,
            whole,
            skirts: false,
            passes,
            lookahead: lookahead_s,
            weight_ahead,
            past,
            fs,
        });
        (q, latency)
    }

    /// Give a region a channel.
    fn assign(&mut self, c: usize, lo: f64, hi: f64, bw: f64, reach: (f64, f64)) {
        let (fs, n) = (self.fs, self.n);
        let wmax = 0.6 * self.fsc;
        let mid = 0.5 * (lo + hi);
        let mut w = hi - lo;
        if w > wmax {
            w = wmax; // wider than a core can take: its middle
        }
        let a_frame = self.a_frame;
        let room = self.m.min(self.n) / 2;
        let (fsc, lookahead, weight_ahead, past, passes, mh) =
            (self.fsc, self.lookahead, self.weight_ahead, self.past, self.passes, self.mh);
        let ch = &mut self.ch[c];
        ch.lo = mid - w / 2.0;
        ch.hi = mid + w / 2.0;
        ch.bw = if bw < w { bw } else { w };
        let kc = ((mid * n as f64 / fs + 0.5).floor() as i32) & !1;
        ch.kc = kc;
        // Only its own region goes to the core and comes back: another radar a few kHz away is somebody else's, and
        // to this core's comb it is noise that half lines up (40 Hz and 50 Hz sweeps agree every tenth of a second).
        // (followed to its skirts, `reach`: as far as they go, when that's further)
        // (and within 0.42 of the core's rate of its middle, clear of its interpolator's edges)
        let (s0, s1) = (
            (ch.lo - 1500.0).min((reach.0 - SKIRT_MARGIN_HZ).max(mid - SKIRT_SPAN * fsc)),
            (ch.hi + 1500.0).max((reach.1 + SKIRT_MARGIN_HZ).min(mid + SKIRT_SPAN * fsc)),
        );
        ch.d0 = (s0 * n as f64 / fs).floor() as i32 - kc;
        ch.d1 = (s1 * n as f64 / fs).floor() as i32 + 1 - kc;
        if ch.d0 < -room {
            ch.d0 = -room;
        }
        if ch.d1 > room {
            ch.d1 = room;
        }
        let fc = kc as f64 * fs / n as f64;
        let (a, b) = (ch.lo - fc - 750.0, ch.hi - fc + 750.0);
        let edges = [a, a + (b - a) / 4.0, a + (b - a) / 2.0, a + 3.0 * (b - a) / 4.0, b];
        match ch.core.as_mut() {
            None => ch.core = Some(Core::new(fsc, lookahead, weight_ahead, past, passes, &edges, true)),
            Some(core) => {
                core.reset();
                core.edges = edges;
            }
        }
        ch.or_[..mh as usize].fill(0.0);
        ch.oi[..mh as usize].fill(0.0);
        // The slice frame about to be made is band frame a_frame, whose first finished sample is band index
        // (a_frame - 1) * Mh.
        ch.off = (a_frame - 1) * mh as i64 - ch.core.as_ref().unwrap().zn;
        ch.active = true;
        ch.gone = 0;
        ch.born = a_frame;
    }

    fn detect(&mut self) {
        let fs = self.fs;
        if self.whole {
            if !self.ch[0].active {
                self.assign(0, -0.425 * fs, 0.425 * fs, 0.0, (0.0, 0.0));
            }
            return;
        }
        let n = self.n;
        let df = fs / n as f64;
        // In order of frequency, smoothed over about 1 kHz.
        let k = ((1000.0 / df) as i32).max(1);
        let half = k / 2;
        let mut run = 0f64;
        for s in 0..n {
            self.scratch[s as usize] = self.psd[((s + n / 2) & (n - 1)) as usize];
        }
        for s in -half..n {
            if s + half < n {
                run += self.scratch[(s + half) as usize] as f64;
            }
            if s - half > 0 {
                run -= self.scratch[(s - half - 1) as usize] as f64;
            }
            if s >= 0 {
                self.sm[s as usize] = (run / (2 * half + 1) as f64) as f32;
            }
        }
        // The stream's own filter rolls off at the edges: look inside it.
        let e0 = (n as f64 * 0.075) as i32;
        let e1 = n - e0;
        let mut cnt = 0;
        for s in e0..e1 {
            self.scratch[cnt as usize] = self.sm[s as usize];
            cnt += 1;
        }
        let floor = select_kth(&mut self.scratch, cnt, cnt / 5);
        // (the noise itself, for the skirts: the 20th percentile is over it on a busy band, a decibel and more)
        let noise = if self.skirts { select_kth(&mut self.scratch, cnt, cnt / 20) } else { floor };
        let thr = 4.0f32 * floor;
        let gap = (1500.0 / df) as i32;

        for ch in self.ch.iter_mut().filter(|c| c.active) {
            ch.gone += 1;
        }

        let mut s = e0;
        while s < e1 {
            if self.sm[s as usize] <= thr {
                s += 1;
                continue;
            }
            let (a, mut b) = (s, s);
            loop {
                while b < e1 && self.sm[b as usize] > thr {
                    b += 1;
                }
                let mut g = b;
                while g < e1 && g - b < gap && self.sm[g as usize] <= thr {
                    g += 1;
                }
                if g < e1 && g - b < gap && self.sm[g as usize] > thr {
                    b = g;
                    continue;
                }
                break;
            }
            s = b;
            let lo = (a - n / 2) as f64 * df;
            let hi = (b - n / 2) as f64 * df;
            if hi - lo < REGION_MIN_HZ {
                continue;
            }
            // its width 6 dB down from its own plateau: what names the radar
            let mut cnt = 0;
            for i in a..b {
                self.scratch[cnt as usize] = self.sm[i as usize];
                cnt += 1;
            }
            let plateau = select_kth(&mut self.scratch, cnt, cnt / 2);
            let (mut w0, mut w1) = (a, b - 1);
            while w0 < b && self.sm[w0 as usize] < plateau / 4.0 {
                w0 += 1;
            }
            while w1 > w0 && self.sm[w1 as usize] < plateau / 4.0 {
                w1 -= 1;
            }
            let bw = (w1 - w0 + 1) as f64 * df;
            // Its skirts: outwards from the region while over the floor (by SKIRT_STOP) and under the threshold
            // (another region begins there).
            let reach = if self.skirts {
                // (as far as it shows over the noise, or half its width past its edges: a sawtooth sweep's tails go
                // as its width, and under the noise they still buzz; never into another region)
                let (lim, half) = ((SKIRT_MAX_HZ / df) as i32, (b - a) / 2);
                let shows = |s: i32| self.sm[s as usize] > SKIRT_STOP * noise;
                let (mut r0, mut r1) = (a, b);
                while r0 > e0 && self.sm[(r0 - 1) as usize] <= thr && ((a - r0 < lim && shows(r0 - 1)) || a - r0 < half)
                {
                    r0 -= 1;
                }
                while r1 < e1 && self.sm[r1 as usize] <= thr && ((r1 - b < lim && shows(r1)) || r1 - b < half) {
                    r1 += 1;
                }
                ((r0 - n / 2) as f64 * df, (r1 - n / 2) as f64 * df)
            } else {
                (lo, hi)
            };

            // Somebody's already?
            let mut mine = None;
            for (c, ch) in self.ch.iter().enumerate() {
                if !ch.active {
                    continue;
                }
                let ov = (if hi < ch.hi { hi } else { ch.hi }) - (if lo > ch.lo { lo } else { ch.lo });
                let smaller = if hi - lo < ch.hi - ch.lo { hi - lo } else { ch.hi - ch.lo };
                if ov > 0.5 * smaller {
                    mine = Some(c);
                    break;
                }
            }
            if let Some(c) = mine {
                let ch = &mut self.ch[c];
                ch.gone = 0;
                ch.bw = if bw < ch.hi - ch.lo { bw } else { ch.hi - ch.lo };
                continue;
            }
            // A free slot, or failing that one that has listened for five seconds and found nothing. Never one still
            // putting out an estimate.
            let mut slot = self.ch.iter().position(|c| !c.active);
            if slot.is_none() {
                slot = self.ch.iter().position(|c| {
                    !c.core.as_ref().unwrap().busy() && ((self.a_frame - c.born) * self.nh as i64) as f64 > 5.0 * fs
                });
            }
            if let Some(c) = slot {
                self.assign(c, lo, hi, bw, reach);
            }
        }
        // A region that has been gone ten seconds gives its channel up.
        for ch in self.ch.iter_mut() {
            if ch.active && ch.gone > 20 && !ch.core.as_ref().unwrap().busy() {
                ch.active = false;
            }
        }
    }

    /// Band frame j: transform it, feed each channel its slice, and keep the spectrum's running power for the
    /// detector.
    fn analyse(&mut self) {
        let (n, m, mh) = (self.n as usize, self.m as usize, self.mh as usize);
        let start = (self.a_frame - 1) * self.nh as i64;
        {
            let (xr, xi) = (self.x.r(start), self.x.m(start));
            for i in 0..n {
                self.xr[i] = xr[i] * self.win_n[i];
                self.xi[i] = xi[i] * self.win_n[i];
            }
        }
        self.f_n.forward(&mut self.xr, &mut self.xi);

        let a = if self.psd_frames < 2 * self.det_every {
            1.0f32 / (self.psd_frames + 1) as f32
        } else {
            1.0f32 / (2 * self.det_every) as f32
        };
        for i in 0..n {
            let p = self.xr[i] * self.xr[i] + self.xi[i] * self.xi[i];
            self.psd[i] += (p - self.psd[i]) * a;
        }
        self.psd_frames += 1;

        // The slice is M bins about kc, moved to zero. Moving it is a turn of e^(-j 2 pi kc n / N) counted from the
        // start of each frame, and frames start N/2 apart: with kc even every frame starts on the same phase.
        let sc = 1.0f32 / n as f32;
        let (nn, mm) = (self.n, self.m);
        for ch in self.ch.iter_mut() {
            if !ch.active {
                continue;
            }
            self.mr[..m].fill(0.0);
            self.mi[..m].fill(0.0);
            for d in ch.d0..ch.d1 {
                let src = ((ch.kc + d) & (nn - 1)) as usize;
                let dst = (d & (mm - 1)) as usize;
                self.mr[dst] = self.xr[src];
                self.mi[dst] = self.xi[src];
            }
            self.f_m.inverse(&mut self.mr, &mut self.mi);
            let core = ch.core.as_mut().unwrap();
            for i in 0..mh {
                core.push(ch.or_[i] + self.mr[i] * self.win_m[i] * sc, ch.oi[i] + self.mi[i] * self.win_m[i] * sc);
            }
            for i in 0..mh {
                ch.or_[i] = self.mr[mh + i] * self.win_m[mh + i] * sc;
                ch.oi[i] = self.mi[mh + i] * self.win_m[mh + i] * sc;
            }
            // The core takes its samples a hop at a time.
            let hop = core.hop();
            let mut done = 0;
            while done < self.mh {
                core.run(if self.mh - done < hop { self.mh - done } else { hop });
                done += hop;
            }
        }
        self.a_frame += 1;
        self.since_det += 1;
        if self.since_det >= self.det_every || (self.whole && !self.ch[0].active) {
            self.since_det = 0;
            self.detect();
        }
    }

    /// Band frame j of the estimate: every channel's slice back into its bins.
    fn synthesise(&mut self) {
        let (n, m, nh) = (self.n as usize, self.m as usize, self.nh as usize);
        let (nn, mm) = (self.n, self.m);
        let j = self.s_frame;
        let mut any = false;
        for ch in self.ch.iter() {
            let Some(core) = ch.core.as_ref() else { continue };
            if !core.busy() {
                continue;
            }
            let first = (j - 1) * self.mh as i64 - ch.off;
            let mut nz = false;
            for i in 0..m {
                let (re, im) = core.estimate(first + i as i64);
                self.mr[i] = re * self.win_m[i];
                self.mi[i] = im * self.win_m[i];
                if re != 0.0 || im != 0.0 {
                    nz = true;
                }
            }
            if !nz {
                continue;
            }
            self.f_m.forward(&mut self.mr, &mut self.mi);
            if !any {
                self.xr[..n].fill(0.0);
                self.xi[..n].fill(0.0);
                any = true;
            }
            for d in ch.d0..ch.d1 {
                let dst = ((ch.kc + d) & (nn - 1)) as usize;
                let src = (d & (mm - 1)) as usize;
                self.xr[dst] += self.mr[src];
                self.xi[dst] += self.mi[src];
            }
        }
        let start = (j - 1) * nh as i64;
        if any {
            self.f_n.inverse(&mut self.xr, &mut self.xi);
            let sc = (self.d / n as f64) as f32;
            for i in 0..nh {
                let (pr, pi) = self.est.at(start + i as i64);
                self.est.put(
                    start + i as i64,
                    pr + self.xr[i] * self.win_n[i] * sc,
                    pi + self.xi[i] * self.win_n[i] * sc,
                );
            }
            for i in nh..n {
                self.est.put(start + i as i64, self.xr[i] * self.win_n[i] * sc, self.xi[i] * self.win_n[i] * sc);
            }
        } else {
            for i in nh..n {
                self.est.put(start + i as i64, 0.0, 0.0);
            }
        }
        self.est_n = j * nh as i64;
        self.s_frame += 1;
    }

    /// `iq_process`: n (at most `MAX_BLOCK`) samples; the levels' smoothing in `pin` and `pout`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn process(
        &mut self,
        latency: i32,
        in_i: &[f32],
        in_q: &[f32],
        out_i: &mut [f32],
        out_q: &mut [f32],
        pin: &mut f64,
        pout: &mut f64,
    ) {
        let n = in_i.len();
        let a = 1.0 / self.fs;
        let mut done = 0;
        while done < n {
            let c = (n - done).min(self.nh as usize);
            for i in 0..c {
                self.x.put(self.t, in_i[done + i], in_q[done + i]);
                self.t += 1;
            }
            while self.t >= (self.a_frame + 1) * self.nh as i64 {
                self.analyse();
            }
            while self.t >= (self.s_frame + 1) * self.nh as i64 + self.delay as i64 {
                self.synthesise();
            }
            for i in 0..c {
                let idx = self.t - c as i64 + i as i64 - latency as i64;
                let (mut dr, mut di, mut yr, mut yi) = (0f32, 0f32, 0f32, 0f32);
                if idx >= 0 {
                    (dr, di) = self.x.at(idx);
                    yr = dr;
                    yi = di;
                    if idx < self.est_n {
                        let (er, ei) = self.est.at(idx);
                        yr -= er;
                        yi -= ei;
                    }
                }
                *pin += (dr as f64 * dr as f64 + di as f64 * di as f64 - *pin) * a;
                *pout += (yr as f64 * yr as f64 + yi as f64 * yi as f64 - *pout) * a;
                out_i[done + i] = yr;
                out_q[done + i] = yi;
            }
            done += c;
        }
    }
}
