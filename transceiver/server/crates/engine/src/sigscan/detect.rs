//! One range's signals, from its last few seconds of frames (antenna mW per cell) and its noise floor.
//!
//! Everything is judged over the whole window, never from one frame: a region is where the window's mean spectrum
//! stands over the floor, its edges, level and SNR are measured from that window each time, and whether it is voice
//! is decided from how its power moves frame to frame (speech's syllables, against the noise's own scatter), how it
//! fills its width and which edge is the strong one (voice is loudest near its suppressed carrier, which also gives
//! the sideband). A signal that holds without that movement is a steady one (a carrier, wideband noise or a digital
//! signal of voice width), for the QRM markers.

/// How much of the past a detection looks at, ms.
pub const WINDOW_MS: i64 = 4000;

/// A region starts where the window's mean spectrum is this far over the floor and goes on while it is `KEEP_DB` over.
const START_DB: f32 = 3.0;
const KEEP_DB: f32 = 1.5;
/// Gaps narrower than this bridged (inside one signal's spectrum).
const BRIDGE_HZ: f64 = 150.0;
/// The mean spectrum smoothed over this width before the regions are found.
const SMOOTH_HZ: f64 = 150.0;
/// Two signals in one region: a valley this deep under the lower of the peaks either side and down to this near the
/// floor (two stations' spectra leave a gap; one voice's own dips don't reach the noise), each part at least so wide.
const SPLIT_DB: f32 = 6.0;
const SPLIT_FLOOR_DB: f32 = 3.0;
const MIN_PART_HZ: f64 = 1500.0;
/// Widths: a carrier at most; voice; AM (a carrier between two sidebands); wideband noise at least.
const CARRIER_MAX_HZ: f64 = 300.0;
const VOICE_MIN_HZ: f64 = 1000.0;
/// ...and wider the stronger it is: only a weak voice's loudest kilohertz stands over the noise, a strong one's whole
/// passband does (a narrow strong region is a crowd of CW or data signals). From `VOICE_MIN_HZ` at this SNR, this
/// much a dB more, to at most `VOICE_STRONG_HZ`.
const VOICE_WIDEN_FROM_DB: f32 = 12.0;
const VOICE_WIDEN_HZ_PER_DB: f64 = 75.0;
const VOICE_STRONG_HZ: f64 = 1800.0;
const ESSB_MAX_HZ: f64 = 8000.0;
const AM_MIN_HZ: f64 = 2000.0;
const AM_MAX_HZ: f64 = 12000.0;
const WIDE_MIN_HZ: f64 = 8000.0;
/// Voice: its frame-to-frame movement at least this many times the noise's own; this share of its cells over the
/// floor (`FILL_DB`); no cell standing this far over its neighbours (a carrier: voice's spectrum, over seconds, is
/// smooth however it falls).
pub(crate) const VOICE_MOVE: f32 = 3.0;
pub(crate) const VOICE_FILL: f32 = 0.7;
const FILL_DB: f32 = 1.0;
const VOICE_TONAL_DB: f32 = 10.0;
/// Speech pauses: its frames' spread (90th less 10th percentile) at least its SNR less this, and at least
/// `VOICE_SPREAD_DB` (noise lifted over a low floor, or a wideband data signal, stays up)...
const VOICE_PAUSE_DB: f32 = 4.0;
const VOICE_SPREAD_DB: f32 = 6.0;
/// ...and its lower and upper halves rise and fall together (words), as noise's cells don't.
const VOICE_TOGETHER: f32 = 0.2;
/// A cell's neighbours, for the tonal test: from this far to twice as far either side. Only a steady cell counts
/// (its frames within this, dB RMS): a carrier or a data tone holds, voice's harmonics come and go with its syllables.
const TONAL_NEAR_HZ: f64 = 100.0;
const TONAL_STEADY_DB: f32 = 1.5;
/// The least SNR anything is reported at (a page asks for more).
const MIN_SNR_DB: f32 = 3.0;
/// Steady: there in this share of the frames, moving no more than this many times the noise.
const STEADY_PRESENCE: f32 = 0.9;
const STEADY_MOVE: f32 = 2.0;
/// The sideband is told from the tilt when the thirds nearest the edges differ by this much, the band's custom's way;
/// against the custom (USB on 40 m), only by this much: the custom is what almost everyone uses.
const TILT_DB: f32 = 3.0;
const TILT_AGAINST_DB: f32 = 8.0;
/// Where the strong edge is found: this far under the level just inside it.
const EDGE_DB: f32 = 6.0;
/// The dial below (USB) or above (LSB) the strong edge: the transmit filter's low cut and voice's own roll-off below
/// it, measured on speech through 100 to 300 Hz low cuts (`tests`).
pub(crate) const LOW_CUT_HZ: f64 = 200.0;
/// An AM carrier: this far over its sidebands' median, within this share of the region's width of its middle; its
/// sidebands within this of each other.
const AM_CARRIER_DB: f32 = 10.0;
const AM_CENTRE: f64 = 0.15;
const AM_SYMMETRY_DB: f32 = 6.0;
/// ...the carrier itself steady (its cell's frames within this, dB RMS: an FSK tone keys on and off).
const AM_CARRIER_SD_DB: f32 = 3.0;
/// ...or fading, but this far over its neighbours in this share of the frames.
const AM_PROMINENT_DB: f32 = 10.0;
const AM_PROMINENT_SHARE: f32 = 0.85;
const AM_PAUSE_SHARE: f32 = 0.8;
/// ...and its two sidebands' powers moving together this much (correlation) from frame to frame.
const AM_TOGETHER: f32 = 0.5;
/// A voice region with a carrier this near its dial is an AM station (single sideband voice has none).
const CARRIER_AT_DIAL_HZ: f64 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Voice,
    Am,
    Carrier,
    Wideband,
    /// Voice-width, but holding without voice's movement (a digital signal, a noise source).
    Steady,
}

impl Kind {
    pub fn is_voice(self) -> bool {
        matches!(self, Kind::Voice | Kind::Am)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    pub kind: Kind,
    /// Voice: its dial (unrounded); AM and a carrier: the carrier; wideband and steady: the middle.
    pub hz: f64,
    pub usb: bool,
    /// The sideband was told from the signal (not the band's custom).
    pub tilt_sure: bool,
    pub lo_hz: f64,
    pub hi_hz: f64,
    /// Voice and AM: the speaking level (the region's power less the noise, at the 80th percentile of its frames);
    /// others: their mean power. dBm.
    pub level_dbm: f32,
    pub snr_db: f32,
    pub steady: bool,
}

/// What a region's frames say, for the tests (and to tune them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    pub snr_db: f32,
    pub level_dbm: f32,
    pub mean_dbm: f32,
    /// Frame-to-frame movement over the noise's.
    pub movement: f32,
    /// The share of its cells over the floor.
    pub fill: f32,
    /// The most any steady cell stands over its neighbours, dB.
    pub tonal_db: f32,
    pub presence: f32,
    /// The lower third's excess over the upper third's, dB.
    pub tilt_db: f32,
    /// Its lower half against its upper half: their frame powers' correlation.
    pub together: f32,
    /// Its frame powers' spread: the 90th less the 10th percentile, dB.
    pub spread_db: f32,
}

pub struct Input<'a> {
    /// The window's frames, oldest first: antenna mW per cell.
    pub frames: &'a [&'a [f32]],
    /// The floor per cell, dBm.
    pub floor: &'a [f32],
    /// Cell 0's middle, Hz on the air.
    pub f0: f64,
    pub cell_hz: f64,
}

#[inline]
pub(crate) fn lin(db: f32) -> f32 {
    10f32.powf(db * 0.1)
}

#[inline]
pub(crate) fn db(x: f32) -> f32 {
    10.0 * x.max(1e-30).log10()
}

/// The sideband a band's custom gives voice: lower below 10 MHz, but upper on 60 m (channels and the band alike).
pub fn custom_usb(hz: f64) -> bool {
    hz >= 10e6 || (5.25e6..=5.45e6).contains(&hz)
}

/// The `p` quantile (0..1) of `v` (reordered).
pub(crate) fn quantile(v: &mut [f32], p: f32) -> f32 {
    if v.is_empty() {
        return f32::NAN;
    }
    let k = ((v.len() - 1) as f32 * p).round() as usize;
    *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1
}

/// The region's analysis, kept between the steps that need it.
struct Ctx<'a> {
    inp: &'a Input<'a>,
    /// The window's mean power per cell (linear), and smoothed.
    avg: Vec<f32>,
    /// The smoothed mean's excess over the floor, dB.
    excess: Vec<f32>,
    /// One cell's frame-to-frame scatter in noise, dB.
    sigma_cell: f32,
}

pub fn detect(inp: &Input) -> Vec<Detection> {
    let n = inp.floor.len();
    let t = inp.frames.len();
    if n < 8 || t < 8 || inp.frames.iter().any(|f| f.len() != n) {
        return Vec::new();
    }
    let mut avg = vec![0f32; n];
    for f in inp.frames {
        for (a, &x) in avg.iter_mut().zip(f.iter()) {
            *a += x;
        }
    }
    let inv = 1.0 / t as f32;
    avg.iter_mut().for_each(|a| *a *= inv);
    let k = ((SMOOTH_HZ / inp.cell_hz).round() as usize / 2).max(0);
    let smooth = moving_mean(&avg, k);
    let excess: Vec<f32> = smooth.iter().zip(inp.floor).map(|(&a, &f)| db(a) - f).collect();
    let regions = regions(&excess, inp.cell_hz);
    let sigma_cell = noise_scatter(inp, &excess, &regions);
    let cx = Ctx { inp, avg, excess, sigma_cell };
    let mut out = Vec::new();
    for (lo, hi) in regions {
        cx.classify(lo, hi, &mut out);
    }
    out.sort_by(|a, b| a.hz.total_cmp(&b.hz));
    out
}

/// Each value the mean of those within `k` either side.
fn moving_mean(v: &[f32], k: usize) -> Vec<f32> {
    if k == 0 {
        return v.to_vec();
    }
    let n = v.len();
    let mut pre = vec![0f64; n + 1];
    for i in 0..n {
        pre[i + 1] = pre[i] + v[i] as f64;
    }
    (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(k), (i + k + 1).min(n));
            ((pre[b] - pre[a]) / (b - a) as f64) as f32
        })
        .collect()
}

/// Regions over the floor: from `START_DB` on, while `KEEP_DB` over, gaps up to `BRIDGE_HZ` bridged.
fn regions(excess: &[f32], cell_hz: f64) -> Vec<(usize, usize)> {
    let bridge = (BRIDGE_HZ / cell_hz).floor() as usize;
    let n = excess.len();
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < n {
        if excess[i] < START_DB {
            i += 1;
            continue;
        }
        // (back to where it rose over KEEP_DB)
        let mut lo = i;
        while lo > 0 && excess[lo - 1] >= KEEP_DB {
            lo -= 1;
        }
        let mut hi = i;
        let mut j = i + 1;
        let mut gap = 0;
        while j < n {
            if excess[j] >= KEEP_DB {
                hi = j;
                gap = 0;
            } else {
                gap += 1;
                if gap > bridge {
                    break;
                }
            }
            j += 1;
        }
        match out.last_mut() {
            Some(last) if lo <= last.1 + bridge + 1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
        i = hi + 1;
    }
    out
}

/// One cell's frame-to-frame scatter (dB) where there is only noise: the median over cells well away from any region
/// of each cell's standard deviation over the window. Every few cells is enough.
fn noise_scatter(inp: &Input, excess: &[f32], regions: &[(usize, usize)]) -> f32 {
    let n = excess.len();
    let mut away = vec![true; n];
    for &(lo, hi) in regions {
        for a in away.iter_mut().take((hi + 4).min(n)).skip(lo.saturating_sub(3)) {
            *a = false;
        }
    }
    let t = inp.frames.len() as f32;
    let mut sds: Vec<f32> =
        (0..n).step_by(10).filter(|&c| away[c] && excess[c] < 1.0).map(|c| sd_db(inp.frames, c, t)).collect();
    if sds.len() < 10 {
        return 2.0;
    }
    quantile(&mut sds, 0.5).max(0.05)
}

impl Ctx<'_> {
    fn hz(&self, cell: f64) -> f64 {
        self.inp.f0 + cell * self.inp.cell_hz
    }

    fn width(&self, lo: usize, hi: usize) -> f64 {
        (hi - lo + 1) as f64 * self.inp.cell_hz
    }

    fn classify(&self, lo: usize, hi: usize, out: &mut Vec<Detection>) {
        let w = self.width(lo, hi);
        if (AM_MIN_HZ..=AM_MAX_HZ).contains(&w)
            && let Some(d) = self.am(lo, hi)
        {
            out.push(d);
            return;
        }
        if w >= 2.0 * MIN_PART_HZ
            && let Some(v) = self.valley(lo, hi)
        {
            self.classify(lo, v - 1, out);
            self.classify(v + 1, hi, out);
            return;
        }
        let m = self.metrics(lo, hi);
        if m.snr_db < MIN_SNR_DB {
            return;
        }
        let steady = m.presence >= STEADY_PRESENCE && m.movement < STEADY_MOVE;
        let base = Detection {
            kind: Kind::Steady,
            hz: self.hz((lo + hi) as f64 / 2.0),
            usb: true,
            tilt_sure: false,
            lo_hz: self.hz(lo as f64 - 0.5),
            hi_hz: self.hz(hi as f64 + 0.5),
            level_dbm: m.mean_dbm,
            snr_db: m.snr_db,
            steady,
        };
        if w <= CARRIER_MAX_HZ {
            if steady {
                out.push(Detection { kind: Kind::Carrier, hz: self.peak_hz(lo, hi), ..base });
            }
        } else if (voice_min_hz(m.snr_db)..=ESSB_MAX_HZ).contains(&w) && self.is_voice(&m) {
            let custom = custom_usb(self.hz((lo + hi) as f64 / 2.0));
            let tilt_usb = m.tilt_db > 0.0;
            let (usb, sure) = match m.tilt_db.abs() {
                t if t >= TILT_DB && tilt_usb == custom => (custom, true),
                t if t >= TILT_AGAINST_DB => (tilt_usb, true),
                _ => (custom, false),
            };
            let dial = self.dial(lo, hi, usb);
            // (a steady carrier where the dial would be: one sideband of an AM station, the other lost or weak)
            if let Some(c) = self.carrier_near(dial, lo, hi) {
                out.push(Detection {
                    kind: Kind::Am,
                    hz: c,
                    usb: true,
                    tilt_sure: true,
                    level_dbm: m.level_dbm,
                    steady: false,
                    ..base
                });
                return;
            }
            out.push(Detection {
                kind: Kind::Voice,
                hz: dial,
                usb,
                tilt_sure: sure,
                level_dbm: m.level_dbm,
                steady: false,
                ..base
            });
        } else if steady && (w >= WIDE_MIN_HZ) {
            out.push(Detection { kind: Kind::Wideband, ..base });
        } else if steady && w >= VOICE_MIN_HZ {
            out.push(base);
        }
    }

    fn is_voice(&self, m: &Metrics) -> bool {
        m.movement >= VOICE_MOVE
            && m.fill >= VOICE_FILL
            && m.tonal_db <= VOICE_TONAL_DB
            && m.spread_db >= (m.snr_db - VOICE_PAUSE_DB).max(VOICE_SPREAD_DB)
            && m.together >= VOICE_TOGETHER
    }

    /// The region's measures over the window.
    pub(crate) fn metrics(&self, lo: usize, hi: usize) -> Metrics {
        let inp = self.inp;
        let k = hi - lo + 1;
        let noise: f32 = inp.floor[lo..=hi].iter().map(|&f| lin(f)).sum();
        let mut e: Vec<f32> = inp.frames.iter().map(|f| f[lo..=hi].iter().sum::<f32>()).collect();
        let edb: Vec<f32> = e.iter().map(|&x| db(x)).collect();
        let mean = e.iter().sum::<f32>() / e.len() as f32;
        let p80 = quantile(&mut e, 0.8);
        let speaking = (p80 - noise).max(noise * 1e-3);
        let presence = edb.iter().filter(|&&x| x - db(noise) >= 3.0).count() as f32 / edb.len() as f32;
        // (frame-to-frame changes against the noise's: a cell's scatter over √k cells, √2 for a difference; their
        // 70th percentile, which a single step (a data signal starting or stopping) doesn't move, as speech's many do;
        // for Gaussian changes it is 1.036 σ)
        let mut d: Vec<f32> = edb.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
        let movement = quantile(&mut d, 0.7) / (1.036 * std::f32::consts::SQRT_2 * self.sigma_cell / (k as f32).sqrt());
        // (excess as power over the floor's, cell by cell, from the unsmoothed mean)
        let ex: Vec<f32> = (lo..=hi).map(|c| (self.avg[c] / lin(inp.floor[c]) - 1.0).max(1e-3)).collect();
        let fill = ex.iter().filter(|&&x| x >= lin(FILL_DB) - 1.0).count() as f32 / k as f32;
        let near = ((TONAL_NEAR_HZ / inp.cell_hz).round() as usize).max(1);
        let n = self.avg.len();
        let tf = inp.frames.len() as f32;
        let steady = |c: usize| sd_db(inp.frames, c, tf) <= TONAL_STEADY_DB;
        let tonal_db = (lo..=hi)
            .filter(|&c| steady(c))
            .filter_map(|c| {
                let around: Vec<f32> = (c.saturating_sub(2 * near)..c.saturating_sub(near - 1).min(c))
                    .chain((c + near).min(n)..(c + 2 * near + 1).min(n))
                    .map(|j| self.avg[j])
                    .collect();
                (!around.is_empty()).then(|| db(self.avg[c]) - db(around.iter().sum::<f32>() / around.len() as f32))
            })
            .fold(0f32, f32::max);
        let third = (k / 3).max(1);
        let lower = ex[..third].iter().sum::<f32>() / third as f32;
        let upper = ex[k - third..].iter().sum::<f32>() / third as f32;
        Metrics {
            snr_db: db(speaking) - db(noise),
            level_dbm: db(speaking),
            mean_dbm: db((mean - noise).max(noise * 1e-3)),
            movement,
            fill,
            tonal_db,
            presence,
            tilt_db: db(lower) - db(upper),
            together: if k >= 4 { self.together(lo..lo + k / 2, lo + k / 2..hi + 1) } else { 0.0 },
            spread_db: {
                let mut x = edb.clone();
                quantile(&mut x, 0.9) - quantile(&mut x, 0.1)
            },
        }
    }

    /// The deepest valley that splits the region in two (each part at least `MIN_PART_HZ`), if any.
    fn valley(&self, lo: usize, hi: usize) -> Option<usize> {
        let m = (MIN_PART_HZ / self.inp.cell_hz).ceil() as usize;
        if hi < lo + 2 * m {
            return None;
        }
        let ex = &self.excess;
        let (mut best, mut depth) = (None, SPLIT_DB);
        // (the most to the right of each cell found once, and to its left as it goes: a region may be the whole
        // window, 12,288 cells, and looking both ways from every cell of that took the Pi 4 over 100 ms)
        let mut right = vec![f32::MIN; hi - lo + 2];
        for c in (lo..=hi).rev() {
            right[c - lo] = right[c - lo + 1].max(ex[c]);
        }
        let mut l = ex[lo..lo + m - 1].iter().copied().fold(f32::MIN, f32::max);
        for v in lo + m..=hi - m {
            l = l.max(ex[v - 1]);
            let r = right[v + 1 - lo];
            let d = l.min(r) - ex[v];
            if d >= depth && ex[v] <= SPLIT_FLOOR_DB {
                (best, depth) = (Some(v), d);
            }
        }
        best
    }

    /// The strongest cell's frequency, between cells by a parabola through its neighbours (in dB).
    fn peak_hz(&self, lo: usize, hi: usize) -> f64 {
        let a = &self.avg;
        let k = (lo..=hi).max_by(|&x, &y| a[x].total_cmp(&a[y])).unwrap_or(lo);
        let off = if k > 0 && k + 1 < a.len() {
            let (l, c, r) = (db(a[k - 1]), db(a[k]), db(a[k + 1]));
            let den = l - 2.0 * c + r;
            if den < 0.0 { (0.5 * (l - r) / den).clamp(-0.5, 0.5) as f64 } else { 0.0 }
        } else {
            0.0
        };
        self.hz(k as f64 + off)
    }

    /// The dial: the strong edge (where the smoothed mean rises to `EDGE_DB` under the level in the kHz inside it,
    /// between cells by interpolation), less (USB) or plus (LSB) `LOW_CUT_HZ`.
    fn dial(&self, lo: usize, hi: usize, usb: bool) -> f64 {
        let ex = &self.excess;
        let n = ex.len();
        let span = ((1000.0 / self.inp.cell_hz).round() as usize).clamp(2, hi - lo + 1);
        let mut inside: Vec<f32> = if usb { ex[lo..lo + span].to_vec() } else { ex[hi + 1 - span..=hi].to_vec() };
        let thr = quantile(&mut inside, 0.7) - EDGE_DB;
        // (from a little outside the region inward: the first cell at the threshold, and the one before it)
        let edge = if usb {
            let start = lo.saturating_sub(4);
            let mut c = start;
            while c < hi && ex[c] < thr {
                c += 1;
            }
            if c == start { c as f64 - 0.5 } else { c as f64 - 1.0 + frac(ex[c - 1], ex[c], thr) }
        } else {
            let start = (hi + 4).min(n - 1);
            let mut c = start;
            while c > lo && ex[c] < thr {
                c -= 1;
            }
            if c == start { c as f64 + 0.5 } else { c as f64 + 1.0 - frac(ex[c + 1], ex[c], thr) }
        };
        let f = self.hz(edge);
        if usb { f - LOW_CUT_HZ } else { f + LOW_CUT_HZ }
    }

    /// AM: a carrier near the middle standing well over two sidebands of like strength that move as voice does.
    /// A carrier at `pk` beside a station's voice in `lo..=hi`: steady from frame to frame (`AM_CARRIER_SD_DB`), or,
    /// fading as the ionosphere has it, standing `AM_PROMINENT_DB` over its neighbours (`TONAL_NEAR_HZ` to three
    /// times that either side) in nearly every frame and still `AM_PROMINENT_DB` over the floor in the voice's
    /// quietest frames (its pauses): a carrier stays when the modulation stops, a voice's harmonic goes with it.
    fn carrier_holds(&self, pk: usize, lo: usize, hi: usize) -> bool {
        let fr = self.inp.frames;
        if sd_db(fr, pk, fr.len() as f32) <= AM_CARRIER_SD_DB {
            return true;
        }
        let n = self.avg.len();
        let near = ((TONAL_NEAR_HZ / self.inp.cell_hz).round() as usize).max(1);
        let cells: Vec<usize> =
            (pk.saturating_sub(3 * near)..=(pk + 3 * near).min(n - 1)).filter(|&c| c.abs_diff(pk) >= near).collect();
        if cells.len() < 2 {
            return false;
        }
        let mut nb = Vec::with_capacity(cells.len());
        let held = fr
            .iter()
            .filter(|f| {
                nb.clear();
                nb.extend(cells.iter().map(|&c| f[c]));
                f[pk] >= lin(AM_PROMINENT_DB) * quantile(&mut nb, 0.5)
            })
            .count();
        if (held as f32) < AM_PROMINENT_SHARE * fr.len() as f32 {
            return false;
        }
        let voice: Vec<usize> = (lo..=hi).filter(|&c| c.abs_diff(pk) >= near).collect();
        if voice.is_empty() {
            return false;
        }
        let mut by: Vec<(f32, usize)> =
            fr.iter().enumerate().map(|(k, f)| (voice.iter().map(|&c| f[c]).sum::<f32>(), k)).collect();
        by.sort_by(|a, b| a.0.total_cmp(&b.0));
        let quiet = &by[..(by.len() / 4).max(1)];
        let over = lin(AM_PROMINENT_DB) * lin(self.inp.floor[pk]);
        let stays = quiet.iter().filter(|&&(_, k)| fr[k][pk] >= over).count();
        stays as f32 >= AM_PAUSE_SHARE * quiet.len() as f32
    }

    /// A carrier within `CARRIER_AT_DIAL_HZ` of a voice region's dial (outside the region too): steady, and as far
    /// over the noise as an AM station's carrier stands over its sidebands. Its frequency.
    fn carrier_near(&self, dial: f64, lo: usize, hi: usize) -> Option<f64> {
        let a = &self.avg;
        let n = a.len();
        let at = |hz: f64| ((hz - self.inp.f0) / self.inp.cell_hz).round().clamp(0.0, (n - 1) as f64) as usize;
        let (c0, c1) = (at(dial - CARRIER_AT_DIAL_HZ), at(dial + CARRIER_AT_DIAL_HZ));
        let pk = (c0..=c1).max_by(|&x, &y| a[x].total_cmp(&a[y]))?;
        let floor = self.inp.floor;
        let ex = |c: usize| db((a[c] / lin(floor[c]) - 1.0).max(1e-3));
        let guard = ((150.0 / self.inp.cell_hz).ceil() as usize).max(1);
        let mut side: Vec<f32> = (lo..=hi).filter(|&c| c + guard < pk || c > pk + guard).map(ex).collect();
        if side.is_empty() || ex(pk) < quantile(&mut side, 0.5) + AM_CARRIER_DB {
            return None;
        }
        self.carrier_holds(pk, lo, hi).then(|| self.peak_hz(pk.saturating_sub(1), (pk + 1).min(n - 1)))
    }

    /// How two spans' frame-by-frame powers (dB) move together: their correlation, −1..1.
    fn together(&self, a: std::ops::Range<usize>, b: std::ops::Range<usize>) -> f32 {
        let fr = self.inp.frames;
        let pa: Vec<f32> = fr.iter().map(|f| db(f[a.clone()].iter().sum::<f32>())).collect();
        let pb: Vec<f32> = fr.iter().map(|f| db(f[b.clone()].iter().sum::<f32>())).collect();
        corr(&pa, &pb)
    }

    fn am(&self, lo: usize, hi: usize) -> Option<Detection> {
        let a = &self.avg;
        let pk = (lo..=hi).max_by(|&x, &y| a[x].total_cmp(&a[y]))?;
        let mid = (lo + hi) as f64 / 2.0;
        if ((pk as f64 - mid).abs()) > AM_CENTRE * (hi - lo + 1) as f64 {
            return None;
        }
        let guard = ((150.0 / self.inp.cell_hz).ceil() as usize).max(1);
        if pk < lo + guard + 2 || pk + guard + 2 > hi {
            return None;
        }
        let floor = self.inp.floor;
        let ex = |c: usize| (a[c] / lin(floor[c]) - 1.0).max(1e-3);
        let side: Vec<usize> = (lo..pk - guard).chain(pk + guard + 1..=hi).collect();
        let mut sx: Vec<f32> = side.iter().map(|&c| db(ex(c))).collect();
        if db(ex(pk)) < quantile(&mut sx, 0.5) + AM_CARRIER_DB {
            return None;
        }
        let mean = |r: std::ops::Range<usize>| {
            let n = r.len().max(1) as f32;
            r.map(ex).sum::<f32>() / n
        };
        let (l, u) = (mean(lo..pk - guard), mean(pk + guard + 1..hi + 1));
        if (db(l) - db(u)).abs() > AM_SYMMETRY_DB {
            return None;
        }
        // (the carrier steady from frame to frame)
        if !self.carrier_holds(pk, lo, hi) {
            return None;
        }
        // (the sidebands filled and moving: each side's on its own, the better)
        let ml = self.metrics(lo, pk - guard - 1);
        let mu = self.metrics(pk + guard + 1, hi);
        if ml.movement.max(mu.movement) < VOICE_MOVE || ml.fill.min(mu.fill) < VOICE_FILL {
            return None;
        }
        // (the sidebands rising and falling together: they carry the same audio; a tone swinging across a carrier-like
        // one, as SSTV's does, fills each side in turn)
        if self.together(lo..pk - guard, pk + guard + 1..hi + 1) < AM_TOGETHER {
            return None;
        }
        let all = self.metrics(lo, hi);
        if all.snr_db < MIN_SNR_DB {
            return None;
        }
        Some(Detection {
            kind: Kind::Am,
            hz: self.peak_hz(pk.saturating_sub(1), pk + 1),
            usb: true,
            tilt_sure: true,
            lo_hz: self.hz(lo as f64 - 0.5),
            hi_hz: self.hz(hi as f64 + 0.5),
            level_dbm: all.level_dbm,
            snr_db: all.snr_db,
            steady: false,
        })
    }
}

/// The least width voice this far over the noise shows.
fn voice_min_hz(snr_db: f32) -> f64 {
    (VOICE_MIN_HZ + VOICE_WIDEN_HZ_PER_DB * (snr_db - VOICE_WIDEN_FROM_DB).max(0.0) as f64).min(VOICE_STRONG_HZ)
}

/// A cell's standard deviation over the frames, in dB.
fn sd_db(frames: &[&[f32]], c: usize, t: f32) -> f32 {
    let mut s = 0.0;
    let mut s2 = 0.0;
    for f in frames {
        let x = db(f[c]);
        s += x;
        s2 += x * x;
    }
    let m = s / t;
    (s2 / t - m * m).max(0.0).sqrt()
}

/// Two series' correlation, −1..1 (0 when either is flat).
fn corr(pa: &[f32], pb: &[f32]) -> f32 {
    let n = pa.len() as f32;
    let (ma, mb) = (pa.iter().sum::<f32>() / n, pb.iter().sum::<f32>() / n);
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in pa.iter().zip(pb) {
        sab += (x - ma) * (y - mb);
        saa += (x - ma) * (x - ma);
        sbb += (y - mb) * (y - mb);
    }
    if saa <= 0.0 || sbb <= 0.0 { 0.0 } else { sab / (saa * sbb).sqrt() }
}

/// Where between `a` and `b` (in cells, 0..1) the level `t` falls.
fn frac(a: f32, b: f32, t: f32) -> f64 {
    if (b - a).abs() < 1e-6 { 0.5 } else { ((t - a) / (b - a)).clamp(0.0, 1.0) as f64 }
}

/// Round a voice dial as operators set theirs: to the kHz or the half kHz, whichever is nearer.
pub fn round_dial(hz: f64) -> f64 {
    (hz / 500.0).round() * 500.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dials_round_as_operators_set_them() {
        assert_eq!(round_dial(14_200_140.0), 14_200_000.0);
        assert_eq!(round_dial(14_199_760.0), 14_200_000.0);
        assert_eq!(round_dial(14_200_300.0), 14_200_500.0);
        assert_eq!(round_dial(14_200_740.0), 14_200_500.0);
        assert_eq!(round_dial(7_118_200.0), 7_118_000.0);
        assert_eq!(round_dial(7_154_260.0), 7_154_500.0);
    }

    #[test]
    fn the_custom_sideband() {
        assert!(!custom_usb(3_750_000.0) && !custom_usb(7_150_000.0) && !custom_usb(1_900_000.0));
        assert!(custom_usb(5_357_000.0) && custom_usb(5_403_500.0) && custom_usb(5_260_000.0));
        assert!(custom_usb(14_200_000.0) && custom_usb(28_500_000.0) && custom_usb(10_000_000.0));
    }

    /// The valley as it's defined (the most either side of each cell, looked for from it), against the one pass.
    #[test]
    fn the_valley_is_the_deepest() {
        let frames: [&[f32]; 0] = [];
        let floor: [f32; 0] = [];
        let mut rng = super::super::synth::Rng::new(9);
        let mut split = 0;
        for n in [40usize, 59, 60, 61, 62, 100, 400, 1500] {
            for _ in 0..40 {
                // (hills of cells, dB over the floor)
                let mut x = 10.0;
                let excess: Vec<f32> = (0..n)
                    .map(|_| {
                        x = (x + rng.range(-3.0, 3.0)).clamp(0.0, 30.0);
                        x as f32
                    })
                    .collect();
                let inp = Input { frames: &frames, floor: &floor, f0: 0.0, cell_hz: 50.0 };
                let cx = Ctx { inp: &inp, avg: vec![], excess, sigma_cell: 0.1 };
                for (lo, hi) in [(0, n - 1), (3, n - 5)] {
                    let m = 30;
                    let (mut want, mut depth) = (None, SPLIT_DB);
                    for v in (lo + m)..(hi + 1).saturating_sub(m) {
                        let most = |r: &[f32]| r.iter().copied().fold(f32::MIN, f32::max);
                        let d = most(&cx.excess[lo..v]).min(most(&cx.excess[v + 1..=hi])) - cx.excess[v];
                        if d >= depth && cx.excess[v] <= SPLIT_FLOOR_DB {
                            (want, depth) = (Some(v), d);
                        }
                    }
                    assert_eq!(cx.valley(lo, hi), want, "{n} cells, {lo}..{hi}");
                    split += want.is_some() as u32;
                }
            }
        }
        assert!(split > 100, "{split} split");
    }

    #[test]
    fn regions_bridge_small_gaps_only() {
        // 50 Hz cells: a gap of 3 cells (150 Hz) bridged, one of 4 not.
        let mut e = vec![0f32; 60];
        for c in 5..15 {
            e[c] = 6.0;
        }
        for c in 18..25 {
            e[c] = 6.0;
        }
        for c in 29..35 {
            e[c] = 6.0;
        }
        assert_eq!(regions(&e, 50.0), vec![(5, 24), (29, 34)]);
        // Under the start level nothing begins; the keep level carries it on.
        let mut e = vec![0f32; 30];
        for c in 3..20 {
            e[c] = 2.0;
        }
        assert!(regions(&e, 50.0).is_empty());
        e[10] = 4.0;
        assert_eq!(regions(&e, 50.0), vec![(3, 19)]);
    }

    #[test]
    fn quantiles() {
        let mut v = vec![5.0, 1.0, 4.0, 2.0, 3.0];
        assert_eq!(quantile(&mut v, 0.5), 3.0);
        assert_eq!(quantile(&mut v, 0.0), 1.0);
        assert_eq!(quantile(&mut v, 1.0), 5.0);
        assert_eq!(quantile(&mut v, 0.8), 4.0);
    }

    #[test]
    fn moving_means() {
        assert_eq!(moving_mean(&[1.0, 2.0, 3.0, 4.0], 1), vec![1.5, 2.0, 3.0, 3.5]);
        assert_eq!(moving_mean(&[1.0, 2.0], 0), vec![1.0, 2.0]);
    }
}
