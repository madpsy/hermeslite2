//! Impulse noise blankers, on the raw I/Q ahead of the channel filters (which would smear an impulse out over
//! their length).
//!
//! Two, as the reference receivers have them:
//! - [`Kind::Nb`]: gates the impulse to zero with a raised-cosine slew either side;
//! - [`Kind::Nb2`]: scans ahead for the whole run of impulses and fills it with a [`Fill`] taken from the
//!   samples either side (better on impulses inside a wanted signal; worse on dense noise).
//!
//! Both trigger on a sample's magnitude against a running mean of it (`backtau` 50 ms) times a threshold, and
//! both delay the stream by their look-ahead ([`Blanker::delay`]).
//!
//! Ported from WDSP's `nob.c` and `nobII.c`: Copyright (C) 2013, 2014 Warren Pratt, NR0V, GPL-2.0-or-later.
//! The state machines are WDSP's, step for step; the times and the level-to-threshold mapping are the ones the
//! reference HL2 clients open them with.

use num_complex::Complex32 as C;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Nb,
    Nb2,
}

/// What [`Kind::Nb2`] puts in the window it blanks (WDSP's numbering).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Fill {
    #[default]
    Zero = 0,
    /// The (filtered) sample before the impulse, held.
    SampleHold = 1,
    /// The mean of the samples before and after.
    MeanHold = 2,
    /// The (filtered) sample after the impulse, held.
    HoldSample = 3,
    /// A straight line from the one before to the one after.
    Interpolate = 4,
}

impl Fill {
    pub fn from_index(i: u32) -> Fill {
        match i {
            1 => Fill::SampleHold,
            2 => Fill::MeanHold,
            3 => Fill::HoldSample,
            4 => Fill::Interpolate,
            _ => Fill::Zero,
        }
    }
}

/// The operator's level, 0..100 (more is more aggressive), as the trigger's multiple of the mean magnitude:
/// geometric from 100× down to 4×, 20× at the middle.
pub fn threshold_for_level(level: f32) -> f64 {
    100.0 * 0.04f64.powf((level.clamp(0.0, 100.0) / 100.0) as f64)
}

/// The detector's times (s): slew, hang and advance, and the mean's time constant.
const TAU: f64 = 0.0001;
const HANG: f64 = 0.0001;
const ADV: f64 = 0.0001;
const BACKTAU: f64 = 0.05;
/// The longest run of impulses NB2 fills; past it, it gates to zero.
const MAX_SEQ: f64 = 0.025;
const MAX_SAMPLERATE: f64 = 1_536_000.0;

pub struct Blanker {
    kind: Kind,
    inner: Inner,
    /// Samples output blanked (or filled), since creation.
    pub blanked: u64,
}

enum Inner {
    Nb(Anb),
    Nb2(Box<Nob>),
}

impl Blanker {
    pub fn new(kind: Kind, fill: Fill, fs: f64, level: f32) -> Blanker {
        let th = threshold_for_level(level);
        let inner = match kind {
            Kind::Nb => Inner::Nb(Anb::new(fs, TAU, HANG, ADV, BACKTAU, th)),
            Kind::Nb2 => Inner::Nb2(Box::new(Nob::new(fs, fill, TAU, ADV, TAU, HANG, MAX_SEQ, BACKTAU, th))),
        };
        Blanker { kind, inner, blanked: 0 }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Live: the next sample uses it.
    pub fn set_level(&mut self, level: f32) {
        let th = threshold_for_level(level);
        match &mut self.inner {
            Inner::Nb(a) => a.threshold = th,
            Inner::Nb2(a) => a.threshold = th,
        }
    }

    pub fn set_fill(&mut self, fill: Fill) {
        if let Inner::Nb2(a) = &mut self.inner {
            a.mode = fill;
        }
    }

    /// The output's delay behind the input, in samples.
    pub fn delay(&self) -> usize {
        match &self.inner {
            Inner::Nb(a) => a.trans_count + a.adv_count,
            Inner::Nb2(a) => a.delay,
        }
    }

    /// Blank `x` into `out` (cleared first). `hold`: while transmitting, pass the stream through the delay without
    /// looking for impulses or moving the mean, so it is armed at the level it had when receive resumes.
    pub fn process(&mut self, x: &[C], out: &mut Vec<C>, hold: bool) {
        out.clear();
        out.reserve(x.len());
        let n = match &mut self.inner {
            Inner::Nb(a) => a.process(x, out, hold),
            Inner::Nb2(a) => a.process(x, out, hold),
        };
        self.blanked += n;
    }
}

/// WDSP's ANB (nob.c).
struct Anb {
    trans_count: usize,
    hang_count: i64,
    adv_count: usize,
    wave: Vec<f64>,
    dline: Vec<C>,
    in_idx: usize,
    out_idx: usize,
    count: usize,
    state: u8,
    dtime: usize,
    atime: usize,
    htime: i64,
    itime: usize,
    power: f64,
    avg: f64,
    backmult: f64,
    ombackmult: f64,
    threshold: f64,
}

impl Anb {
    fn new(fs: f64, tau: f64, hangtime: f64, advtime: f64, backtau: f64, threshold: f64) -> Anb {
        let trans_count = ((tau * fs) as usize).max(2);
        let adv_count = (advtime * fs) as usize;
        let coef = PI / trans_count as f64;
        let dline_size = ((0.002 + 0.002) * MAX_SAMPLERATE) as usize + 1;
        let backmult = (-1.0 / (fs * backtau)).exp();
        Anb {
            trans_count,
            hang_count: (hangtime * fs) as i64,
            adv_count,
            wave: (0..=trans_count).map(|i| 0.5 * (i as f64 * coef).cos()).collect(),
            dline: vec![C::new(0.0, 0.0); dline_size.max(trans_count + adv_count + 1)],
            in_idx: trans_count + adv_count,
            out_idx: 0,
            count: 0,
            state: 0,
            dtime: 0,
            atime: 0,
            htime: 0,
            itime: 0,
            power: 1.0,
            avg: 1.0,
            backmult,
            ombackmult: 1.0 - backmult,
            threshold,
        }
    }

    fn process(&mut self, x: &[C], out: &mut Vec<C>, hold: bool) -> u64 {
        let size = self.dline.len();
        let mut blanked = 0;
        for &v in x {
            self.dline[self.in_idx] = v;
            if !hold {
                let mag = v.norm() as f64;
                self.avg = self.backmult * self.avg + self.ombackmult * mag;
                if mag > self.avg * self.threshold {
                    self.count = self.trans_count + self.adv_count;
                }
            }
            let d = self.dline[self.out_idx];
            let y = match self.state {
                0 => {
                    if self.count > 0 {
                        self.state = 1;
                        self.dtime = 0;
                        self.power = 1.0;
                    }
                    d
                }
                1 => {
                    let scale = self.power * (0.5 + self.wave[self.dtime]);
                    self.dtime += 1;
                    if self.dtime > self.trans_count {
                        self.state = 2;
                        self.atime = 0;
                    }
                    d * scale as f32
                }
                2 => {
                    self.atime += 1;
                    if self.atime > self.adv_count {
                        self.state = 3;
                    }
                    C::new(0.0, 0.0)
                }
                3 => {
                    if self.count > 0 {
                        self.htime = -(self.count as i64);
                    }
                    self.htime += 1;
                    if self.htime > self.hang_count {
                        self.state = 4;
                        self.itime = 0;
                    }
                    C::new(0.0, 0.0)
                }
                _ => {
                    let scale = 0.5 - self.wave[self.itime];
                    if self.count > 0 {
                        self.state = 1;
                        self.dtime = 0;
                        self.power = scale;
                    } else {
                        self.itime += 1;
                        if self.itime > self.trans_count {
                            self.state = 0;
                        }
                    }
                    d * scale as f32
                }
            };
            if y != d {
                blanked += 1;
            }
            out.push(y);
            self.count = self.count.saturating_sub(1);
            self.in_idx = (self.in_idx + 1) % size;
            self.out_idx = (self.out_idx + 1) % size;
        }
        blanked
    }
}

/// WDSP's NOB (nobII.c).
struct Nob {
    mode: Fill,
    adv_slew_count: usize,
    adv_count: usize,
    hang_count: usize,
    hang_slew_count: usize,
    max_imp_seq: usize,
    backmult: f64,
    ombackmult: f64,
    threshold: f64,
    awave: Vec<f64>,
    hwave: Vec<f64>,
    dline: Vec<C>,
    imp: Vec<bool>,
    filterlen: usize,
    fcoefs: [f64; 10],
    bfbuff: Vec<C>,
    ffbuff: Vec<C>,
    bfb_in_idx: usize,
    ffb_in_idx: usize,
    in_idx: usize,
    scan_idx: usize,
    out_idx: usize,
    delay: usize,
    state: u8,
    overflow: bool,
    avg: f64,
    time: usize,
    blank_count: usize,
    last: C,
    next: C,
    v1: [f64; 2],
    v2: [f64; 2],
    val: [f64; 2],
    delta: [f64; 2],
}

impl Nob {
    #[allow(clippy::too_many_arguments)]
    fn new(
        fs: f64,
        mode: Fill,
        advslewtime: f64,
        advtime: f64,
        hangslewtime: f64,
        hangtime: f64,
        max_imp_seq_time: f64,
        backtau: f64,
        threshold: f64,
    ) -> Nob {
        let adv_slew_count = (advslewtime * fs) as usize;
        let adv_count = (advtime * fs) as usize;
        let hang_count = (hangtime * fs) as usize;
        let hang_slew_count = (hangslewtime * fs) as usize;
        let max_imp_seq = (max_imp_seq_time * fs) as usize;
        let backmult = (-1.0 / (fs * backtau)).exp();
        let awave = if adv_slew_count > 0 {
            let coef = PI / (adv_slew_count + 1) as f64;
            (0..adv_slew_count).map(|i| 0.5 * ((i + 1) as f64 * coef).cos()).collect()
        } else {
            Vec::new()
        };
        let hwave = if hang_slew_count > 0 {
            let coef = PI / hang_slew_count as f64;
            (0..hang_slew_count).map(|i| 0.5 * (i as f64 * coef).cos()).collect()
        } else {
            Vec::new()
        };
        let filterlen = 10;
        let delay = adv_slew_count + adv_count + 1 + max_imp_seq + hang_count + hang_slew_count + filterlen;
        let dline_size = ((0.002 * 4.0 + 0.025) * MAX_SAMPLERATE) as usize + 2;
        let dline_size = dline_size.max(delay + max_imp_seq + filterlen + 2);
        Nob {
            mode,
            adv_slew_count,
            adv_count,
            hang_count,
            hang_slew_count,
            max_imp_seq,
            backmult,
            ombackmult: 1.0 - backmult,
            threshold,
            awave,
            hwave,
            dline: vec![C::new(0.0, 0.0); dline_size],
            imp: vec![false; dline_size],
            filterlen,
            fcoefs: [
                0.308720593,
                0.216104415,
                0.151273090,
                0.105891163,
                0.074123814,
                0.051886670,
                0.036320669,
                0.025424468,
                0.017797128,
                0.012457989,
            ],
            bfbuff: vec![C::new(0.0, 0.0); filterlen],
            ffbuff: vec![C::new(0.0, 0.0); filterlen],
            bfb_in_idx: filterlen - 1,
            ffb_in_idx: filterlen - 1,
            out_idx: 0,
            scan_idx: adv_slew_count + adv_count + 1,
            in_idx: delay,
            delay,
            state: 0,
            overflow: false,
            avg: 1.0,
            time: 0,
            blank_count: 0,
            last: C::new(0.0, 0.0),
            next: C::new(0.0, 0.0),
            v1: [0.0; 2],
            v2: [0.0; 2],
            val: [0.0; 2],
            delta: [0.0; 2],
        }
    }

    fn wrap(&self, i: usize) -> usize {
        i % self.dline.len()
    }

    /// The fill's start and step, for a run of impulses beginning at the scan index (state 0's set-up).
    fn set_up(&mut self) {
        let size = self.dline.len();
        let mut tidx = self.scan_idx;
        self.blank_count = 0;
        loop {
            let mut hcount = 0usize;
            while (self.imp[tidx] || hcount > 0) && self.blank_count < self.max_imp_seq {
                self.blank_count += 1;
                hcount = hcount.saturating_sub(1);
                if self.imp[tidx] {
                    hcount = self.hang_count + self.hang_slew_count;
                }
                tidx = (tidx + 1) % size;
            }
            let mut j = 1;
            let mut len = 0;
            let mut lidx = tidx;
            while j <= self.adv_slew_count + self.adv_count && len == 0 {
                if self.imp[lidx] {
                    len = j;
                    tidx = lidx;
                }
                lidx = (lidx + 1) % size;
                j += 1;
            }
            self.blank_count += len;
            if self.blank_count > self.max_imp_seq {
                self.blank_count = self.max_imp_seq;
                self.overflow = true;
                break;
            }
            if len == 0 {
                break;
            }
        }
        if self.overflow {
            if self.adv_slew_count > 0 {
                self.state = 5;
            } else {
                self.state = 6;
                self.time = 0;
                self.blank_count += self.adv_count + self.filterlen;
            }
            return;
        }
        self.blank_count = self.blank_count.saturating_sub(self.hang_slew_count);
        self.next = self.dline[tidx];
        let fl = self.filterlen;
        if matches!(self.mode, Fill::SampleHold | Fill::MeanHold | Fill::Interpolate) {
            let mut idx = self.bfb_in_idx;
            self.v1 = [0.0; 2];
            for k in 0..fl {
                self.v1[0] += self.fcoefs[k] * self.bfbuff[idx].re as f64;
                self.v1[1] += self.fcoefs[k] * self.bfbuff[idx].im as f64;
                idx = (idx + fl - 1) % fl;
            }
        }
        if matches!(self.mode, Fill::MeanHold | Fill::HoldSample | Fill::Interpolate) {
            let mut ff_idx = self.wrap(self.scan_idx + self.blank_count);
            let mut ffcount = 0;
            // (Bounded: past the delay line the samples are stale, as WDSP's are; it looks no further than once round.)
            let mut guard = 0;
            while ffcount < fl && guard < size {
                if !self.imp[ff_idx] {
                    self.ffb_in_idx = (self.ffb_in_idx + 1) % fl;
                    self.ffbuff[self.ffb_in_idx] = self.dline[ff_idx];
                    ffcount += 1;
                }
                ff_idx = (ff_idx + 1) % size;
                guard += 1;
            }
            let mut idx = (self.ffb_in_idx + 1) % fl;
            self.v2 = [0.0; 2];
            for k in 0..fl {
                self.v2[0] += self.fcoefs[k] * self.ffbuff[idx].re as f64;
                self.v2[1] += self.fcoefs[k] * self.ffbuff[idx].im as f64;
                idx = (idx + 1) % fl;
            }
        }
        self.delta = [0.0; 2];
        self.val = match self.mode {
            Fill::Zero => [0.0; 2],
            Fill::SampleHold => self.v1,
            Fill::MeanHold => [0.5 * (self.v1[0] + self.v2[0]), 0.5 * (self.v1[1] + self.v2[1])],
            Fill::HoldSample => self.v2,
            Fill::Interpolate => {
                let n = (self.adv_count + self.blank_count).max(1) as f64;
                self.delta = [(self.v2[0] - self.v1[0]) / n, (self.v2[1] - self.v1[1]) / n];
                self.v1
            }
        };
    }

    fn step_val(&mut self) -> C {
        let y = C::new(self.val[0] as f32, self.val[1] as f32);
        self.val[0] += self.delta[0];
        self.val[1] += self.delta[1];
        y
    }

    fn process(&mut self, x: &[C], out: &mut Vec<C>, hold: bool) -> u64 {
        let size = self.dline.len();
        let mut blanked = 0;
        for &v in x {
            self.dline[self.in_idx] = v;
            self.imp[self.in_idx] = if hold {
                false
            } else {
                let mag = v.norm() as f64;
                self.avg = self.backmult * self.avg + self.ombackmult * mag;
                mag > self.avg * self.threshold
            };
            let bf_idx = self.wrap(self.out_idx + self.adv_slew_count);
            if !self.imp[bf_idx] {
                self.bfb_in_idx = (self.bfb_in_idx + 1) % self.filterlen;
                self.bfbuff[self.bfb_in_idx] = self.dline[bf_idx];
            }
            let zero = C::new(0.0, 0.0);
            let was = self.state;
            let y = match self.state {
                0 => {
                    let y = self.dline[self.out_idx];
                    self.last = y;
                    if self.imp[self.scan_idx] {
                        self.time = 0;
                        self.state = if self.adv_slew_count > 0 {
                            1
                        } else if self.adv_count > 0 {
                            2
                        } else {
                            3
                        };
                        self.set_up();
                    }
                    y
                }
                1 => {
                    let scale = (0.5 + self.awave[self.time]) as f32;
                    let y = self.last * scale + C::new(self.val[0] as f32, self.val[1] as f32) * (1.0 - scale);
                    self.time += 1;
                    if self.time == self.adv_slew_count {
                        self.time = 0;
                        self.state = if self.adv_count > 0 { 2 } else { 3 };
                    }
                    y
                }
                2 => {
                    let y = self.step_val();
                    self.time += 1;
                    if self.time == self.adv_count {
                        self.state = 3;
                        self.time = 0;
                    }
                    y
                }
                3 => {
                    let y = self.step_val();
                    self.time += 1;
                    if self.time >= self.blank_count {
                        if self.hang_slew_count > 0 {
                            self.state = 4;
                            self.time = 0;
                        } else {
                            self.state = 0;
                        }
                    }
                    y
                }
                4 => {
                    let scale = (0.5 - self.hwave[self.time]) as f32;
                    let y = self.next * scale + C::new(self.val[0] as f32, self.val[1] as f32) * (1.0 - scale);
                    self.time += 1;
                    if self.time == self.hang_slew_count {
                        self.state = 0;
                    }
                    y
                }
                5 => {
                    let scale = (0.5 + self.awave[self.time]) as f32;
                    let y = self.last * scale;
                    self.time += 1;
                    if self.time == self.adv_slew_count {
                        self.state = 6;
                        self.time = 0;
                        self.blank_count += self.adv_count + self.filterlen;
                    }
                    y
                }
                6 => {
                    self.time += 1;
                    if self.time >= self.blank_count {
                        self.state = 7;
                    }
                    zero
                }
                7 => {
                    // Stay down while impulses are still in the look-back.
                    let mut staydown = false;
                    let mut tidx = self.wrap(self.scan_idx + self.hang_slew_count + self.hang_count);
                    for _ in 0..=(self.adv_count + self.adv_slew_count + self.hang_slew_count + self.hang_count) {
                        if self.imp[tidx] {
                            staydown = true;
                        }
                        tidx = (tidx + size - 1) % size;
                    }
                    if !staydown {
                        self.time = 0;
                        if self.hang_count > 0 {
                            self.state = 8;
                        } else if self.hang_slew_count > 0 {
                            self.state = 9;
                            let t = (self.scan_idx + size + self.hang_slew_count + self.hang_count
                                - self.adv_count
                                - self.adv_slew_count)
                                % size;
                            self.next = self.dline[t];
                        } else {
                            self.state = 0;
                            self.overflow = false;
                        }
                    }
                    zero
                }
                8 => {
                    self.time += 1;
                    if self.time == self.hang_count {
                        if self.hang_slew_count > 0 {
                            self.state = 9;
                            self.time = 0;
                            let t =
                                (self.scan_idx + size + self.hang_slew_count - self.adv_count - self.adv_slew_count)
                                    % size;
                            self.next = self.dline[t];
                        } else {
                            self.state = 0;
                            self.overflow = false;
                        }
                    }
                    zero
                }
                _ => {
                    let scale = (0.5 - self.hwave[self.time]) as f32;
                    self.time += 1;
                    if self.time >= self.hang_slew_count {
                        self.state = 0;
                        self.overflow = false;
                    }
                    self.next * scale
                }
            };
            if was != 0 {
                blanked += 1;
            }
            out.push(y);
            self.in_idx = (self.in_idx + 1) % size;
            self.scan_idx = (self.scan_idx + 1) % size;
            self.out_idx = (self.out_idx + 1) % size;
        }
        blanked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 768_000.0;

    fn noise(n: usize, sigma: f32, mut seed: u64) -> Vec<C> {
        let mut u = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        (0..n)
            .map(|_| {
                let (a, b, c, d) = (u(), u(), u(), u());
                let g = |x: f64, y: f64| ((-2.0 * x.ln()).sqrt() * (std::f64::consts::TAU * y).cos()) as f32;
                C::new(g(a, b), g(c, d)) * (sigma / std::f32::consts::SQRT_2)
            })
            .collect()
    }

    /// Impulses: 4 samples at 300σ every 10 ms (the shape of ignition or power-line clicks at this rate).
    fn impulses(x: &mut [C], at: impl Iterator<Item = usize>) -> Vec<usize> {
        let mut v = Vec::new();
        for i in at {
            for k in 0..4 {
                if i + k < x.len() {
                    x[i + k] += C::new(300.0, -200.0);
                }
            }
            v.push(i);
        }
        v
    }

    fn run(kind: Kind, fill: Fill, x: &[C], hold: bool) -> (Vec<C>, usize, u64) {
        let mut b = Blanker::new(kind, fill, FS, 50.0);
        let mut out = Vec::new();
        let mut all = Vec::new();
        // In blocks of an odd size, so state crosses calls.
        for c in x.chunks(7_777) {
            b.process(c, &mut out, hold);
            all.extend_from_slice(&out);
        }
        (all, b.delay(), b.blanked)
    }

    fn energy(x: &[C]) -> f32 {
        x.iter().map(|z| z.norm_sqr()).sum()
    }

    #[test]
    fn levels_map_as_the_reference() {
        assert!((threshold_for_level(0.0) - 100.0).abs() < 1e-9);
        assert!((threshold_for_level(50.0) - 20.0).abs() < 1e-9);
        assert!((threshold_for_level(100.0) - 4.0).abs() < 1e-9);
    }

    #[test]
    fn noise_alone_passes_untouched_but_delayed() {
        let x = noise(200_000, 1.0, 3);
        for kind in [Kind::Nb, Kind::Nb2] {
            let (y, d, blanked) = run(kind, Fill::Interpolate, &x, false);
            assert_eq!(y.len(), x.len());
            // (The mean starts at 1, so the first moments may blank: skip the start-up.)
            let s = 50_000;
            assert!(y[s..].iter().zip(&x[s - d..]).all(|(a, b)| a == b), "{kind:?}: changed noise");
            assert!(blanked < 200, "{kind:?}: blanked {blanked} of noise");
        }
    }

    #[test]
    fn impulses_are_removed() {
        let mut x = noise(400_000, 1.0, 5);
        let clean = x.clone();
        let at = impulses(&mut x, (100_000..400_000).step_by(7_680));
        for (kind, fill) in [
            (Kind::Nb, Fill::Zero),
            (Kind::Nb2, Fill::Zero),
            (Kind::Nb2, Fill::Interpolate),
            (Kind::Nb2, Fill::MeanHold),
        ] {
            let (y, d, _) = run(kind, fill, &x, false);
            let s = 100_000;
            let e_in = energy(&x[s - d..x.len() - d]);
            let e_out = energy(&y[s..]);
            let e_clean = energy(&clean[s - d..x.len() - d]);
            // The impulses carry ~80 times the noise's energy here; what's left is within a few % of the noise.
            assert!(e_in > 50.0 * e_clean);
            // (A zero fill takes the noise in each ~0.4 ms window with it: a few %.)
            let k = e_out / e_clean;
            assert!(k > 0.9 && k < 1.02, "{kind:?}/{fill:?}: {k} of the clean energy");
            // And each impulse's own samples are gone.
            for &i in at.iter().filter(|&&i| i + d + 4 < y.len()) {
                for k in 0..4 {
                    assert!(
                        y[i + d + k].norm() < 10.0,
                        "{kind:?}/{fill:?}: impulse at {i} left {}",
                        y[i + d + k].norm()
                    );
                }
            }
        }
    }

    #[test]
    fn nb2_fills_a_carrier_better_than_a_gate() {
        // A strong carrier near the window's centre, noise and impulses: interpolation keeps the carrier
        // going through each gap, which a zero gate (NB) punches holes in.
        let mut x = noise(300_000, 0.01, 9);
        for (i, z) in x.iter_mut().enumerate() {
            *z += C::from_polar(1.0, (std::f64::consts::TAU * 300.0 * i as f64 / FS) as f32);
        }
        let carrier: Vec<C> = x.clone();
        impulses(&mut x, (100_000..300_000).step_by(7_680));
        let err = |y: &[C], d: usize| -> f32 {
            let s = 100_000;
            y[s..].iter().zip(&carrier[s - d..]).map(|(a, b)| (a - b).norm_sqr()).sum()
        };
        let (y1, d1, _) = run(Kind::Nb, Fill::Zero, &x, false);
        let (y2, d2, _) = run(Kind::Nb2, Fill::Interpolate, &x, false);
        let (e1, e2) = (err(&y1, d1), err(&y2, d2));
        assert!(e2 < 0.05 * e1, "interpolated {e2} vs gated {e1}");
    }

    #[test]
    fn a_long_burst_gates_and_recovers() {
        // 40 ms of clicks 0.13 ms apart, closer than the hang: one run, past NB2's 25 ms reach. It gates to zero,
        // then comes back to the signal. (A solid carrier would raise the mean until it stopped triggering.)
        let mut x = noise(400_000, 1.0, 11);
        let clean = x.clone();
        for i in (150_000..150_000 + 30_720).step_by(100) {
            for z in &mut x[i..i + 4] {
                *z += C::new(1e5, 0.0);
            }
        }
        for kind in [Kind::Nb, Kind::Nb2] {
            let (y, d, _) = run(kind, Fill::Interpolate, &x, false);
            assert!(
                y[150_000 + d + 1_000..150_000 + d + 30_000].iter().all(|z| z.norm() < 1e-6),
                "{kind:?}: burst passed"
            );
            let after = 150_000 + 30_720 + d + 20_000;
            assert!(y[after..].iter().zip(&clean[after - d..]).all(|(a, b)| a == b), "{kind:?}: didn't recover");
        }
    }

    #[test]
    fn hold_passes_everything() {
        let mut x = noise(100_000, 1.0, 13);
        impulses(&mut x, (20_000..100_000).step_by(7_680));
        for kind in [Kind::Nb, Kind::Nb2] {
            let (y, d, blanked) = run(kind, Fill::Zero, &x, true);
            assert!(y[d..].iter().zip(&x).all(|(a, b)| a == b), "{kind:?}");
            assert_eq!(blanked, 0);
        }
    }
}
