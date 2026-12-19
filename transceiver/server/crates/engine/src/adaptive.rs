//! The adaptive receive filter (SSB): the passband fitted to the occupied bandwidth of the signal tuned, measured on
//! the window's spectrum, kept within the operator's limits, changed only when the fit is steady and glided there.
//!
//! `measure` finds one frame's occupied region (audio Hz from the suppressed carrier); `Adaptive` runs it about 32
//! times a second through medians, a peak hold, dwell and refractory timers and a confidence integrator, and moves the
//! applied passband towards the target in steps. Turned off (or out of SSB) the operator's passband is back at once.

use std::collections::VecDeque;

/// The operator's settings: the limits a fit may use and three presets (0, 1 or 2; 1 is Normal).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdaptiveSpec {
    /// The lowest low cut a fit may use (Hz: 0, 50, 100 or 200).
    pub min_low_hz: i32,
    /// The highest high cut (Hz: 3000, 3500, 4000 or 6000).
    pub max_high_hz: i32,
    /// Minimum SNR: Sensitive, Normal, Strong.
    pub min_snr: u8,
    /// Response: Fast, Normal, Slow.
    pub response: u8,
    /// Splatter rejection: Tight, Normal, Wide.
    pub splatter: u8,
    /// Narrow away from a strong heterodyne at the passband's edge.
    pub het_reject: bool,
}

impl Default for AdaptiveSpec {
    fn default() -> Self {
        AdaptiveSpec { min_low_hz: 0, max_high_hz: 3000, min_snr: 1, response: 1, splatter: 1, het_reject: false }
    }
}

/// One frame's measurement, in audio Hz from the carrier (low < high).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub valid: bool,
    pub low_hz: i32,
    pub high_hz: i32,
    /// The envelope's peak.
    pub peak_db: f32,
    /// A high percentile of the kept extent: what the outer caps go by.
    pub reference_db: f32,
    /// The noise floor used (the caller's, or the local estimate when it had none).
    pub floor_db: f32,
}

impl Default for Region {
    fn default() -> Self {
        Region { valid: false, low_hz: 0, high_hz: 0, peak_db: -1000.0, reference_db: -1000.0, floor_db: -1000.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Presence: the in-band peak this far over the floor at least (dB).
    pub min_peak_db: f32,
    /// The splatter cap: this far under the reference (dB) ...
    pub splatter_down_db: f32,
    /// ... once the edge is beyond this (Hz).
    pub splatter_guard_hz: f64,
    pub het_reject: bool,
}

impl Default for Params {
    fn default() -> Self {
        Params { min_peak_db: 9.0, splatter_down_db: 25.0, splatter_guard_hz: 3200.0, het_reject: false }
    }
}

const SCAN_HZ: f64 = 6500.0;
const MIN_MEASURE_HZ_PER_BIN: f64 = 25.0;
const ENV_HZ: f64 = 300.0;
const ENV_GATE_DB: f32 = 5.0;
const SIGNAL_GATE_DB: f32 = 3.0;
const SILENCE_HZ: f64 = 600.0;
const MAX_VOICE_LOW_CUT_HZ: i32 = 600;
const REBOUND_DB: f32 = 8.0;
const FLOOR_DISC_HZ: f64 = 250.0;
const REANCHOR_MAX_START_HZ: f64 = 2000.0;
const RUN_CONFIDENT_HYST_DB: f32 = 2.0;
const SEPARATE_MARGIN_DB: f32 = 2.0;
const INNER_REANCHOR_MIN_WIDTH_HZ: f64 = 250.0;
const INNER_REANCHOR_MIN_DB: f32 = 1.0;
const UNCONF_BRIDGE_MAX_HZ: f64 = 1300.0;
const REFERENCE_PCT: usize = 75;
const MARGIN_HZ: i32 = 150;
const MEASURE_MIN_BW_HZ: i32 = 50;
const ENV_ATTACK: f32 = 0.30;
const ENV_RELEASE: f32 = 0.03;
const HET_SEARCH_HZ: f64 = 300.0;
const HET_EXCESS_DB: f32 = 15.0;
const HET_GUARD_HZ: f64 = 150.0;
const FLOOR_WINDOW_HZ: f64 = 5000.0;
const FLOOR_PERCENTILE: usize = 20;
const FLOOR_TILT_MAX_DB: f32 = 10.0;
const OCCUPIED_CAP_EXTRA_DB: f32 = 5.0;
const CAP_HEADROOM_MARGIN_DB: f32 = 5.0;
const STEEP_SLOPE_DB_PER_KHZ: f32 = 30.0;
const FLOOR_BUCKETS: usize = 256;
const FLOOR_BELOW_DB: f32 = 20.0;
const FLOOR_ABOVE_DB: f32 = 40.0;

/// A sliding histogram for the local floor's percentile (bucketed around the scalar floor).
struct FloorHist {
    counts: [i32; FLOOR_BUCKETS],
    total: i32,
    lo: f32,
    bucket_db: f32,
}

impl FloorHist {
    fn new(floor: f32) -> Self {
        FloorHist {
            counts: [0; FLOOR_BUCKETS],
            total: 0,
            lo: floor - FLOOR_BELOW_DB,
            bucket_db: (FLOOR_BELOW_DB + FLOOR_ABOVE_DB) / FLOOR_BUCKETS as f32,
        }
    }
    fn bucket(&self, v: f32) -> usize {
        if !v.is_finite() {
            return 0;
        }
        (((v - self.lo) / self.bucket_db) as i64).clamp(0, FLOOR_BUCKETS as i64 - 1) as usize
    }
    fn add(&mut self, v: f32) {
        let b = self.bucket(v);
        self.counts[b] += 1;
        self.total += 1;
    }
    fn remove(&mut self, v: f32) {
        let b = self.bucket(v);
        self.counts[b] -= 1;
        self.total -= 1;
    }
    fn percentile(&self, pct: usize) -> f32 {
        if self.total <= 0 {
            return self.lo;
        }
        let idx = ((pct as i32 * (self.total - 1)) / 100).clamp(0, self.total - 1);
        let mut cum = 0;
        for (i, &c) in self.counts.iter().enumerate() {
            cum += c;
            if cum > idx {
                return self.lo + i as f32 * self.bucket_db;
            }
        }
        self.lo + (FLOOR_BUCKETS - 1) as f32 * self.bucket_db
    }
}

fn pct_of(v: &mut [f32], pct: usize) -> f32 {
    let idx = (pct * (v.len() - 1) / 100).min(v.len() - 1);
    v.select_nth_unstable_by(idx, |a, b| a.total_cmp(b));
    v[idx]
}

/// One frame: `bins` (dB, ascending frequency) spanning `bandwidth_hz` centred on `center_hz`; the carrier (the dial)
/// at `carrier_hz`; `floor_db` the noise floor per bin (≤ −500: none, estimated here). `avg_env` carries the envelope's
/// average from frame to frame (fast attack, slow release).
#[allow(clippy::too_many_arguments)]
pub fn measure(
    bins: &[f32],
    center_hz: f64,
    bandwidth_hz: f64,
    carrier_hz: f64,
    usb: bool,
    floor_db: f32,
    avg_env: &mut Vec<f32>,
    params: &Params,
) -> Region {
    let r = Region::default();
    let n = bins.len();
    if n < 32 || bandwidth_hz <= 0.0 {
        return r;
    }
    let hz_per_bin = bandwidth_hz / n as f64;
    // Finer than the measurement wants: bins averaged together (a zoomed-in spectrum fits as a coarse one does).
    if hz_per_bin < MIN_MEASURE_HZ_PER_BIN {
        let d = (MIN_MEASURE_HZ_PER_BIN / hz_per_bin).ceil() as usize;
        let nd = n / d;
        if nd >= 32 {
            let deci: Vec<f32> = (0..nd)
                .map(|i| (bins[i * d..i * d + d].iter().map(|&v| v as f64).sum::<f64>() / d as f64) as f32)
                .collect();
            let bw = bandwidth_hz * (nd * d) as f64 / n as f64;
            let start = center_hz - bandwidth_hz / 2.0;
            return measure(&deci, start + bw / 2.0, bw, carrier_hz, usb, floor_db, avg_env, params);
        }
    }
    let start = center_hz - bandwidth_hz / 2.0;
    let ni = n as i64;
    let carrier_bin = ((carrier_hz - start) / bandwidth_hz * n as f64).round() as i64;
    let scan = ((SCAN_HZ / hz_per_bin) as i64).max(8);
    let (lo, hi) = if usb { (carrier_bin, carrier_bin + scan) } else { (carrier_bin - scan, carrier_bin) };
    let (lo, hi) = (lo.clamp(0, ni - 1), hi.clamp(0, ni - 1));
    if hi - lo < 8 {
        return r;
    }
    let bin_at = |o: i64| if usb { carrier_bin + o } else { carrier_bin - o };
    let raw = |b: i64| bins[b.clamp(0, ni - 1) as usize];
    let mut floor = floor_db;
    if floor <= -500.0 {
        let mut w: Vec<f32> = bins[lo as usize..=hi as usize].to_vec();
        w.sort_by(|a, b| a.total_cmp(b));
        floor = w[w.len() / 10];
    }
    // The envelope: a 300 Hz running mean (prefix sums), clamped to the scan.
    let w = (hi - lo + 1) as usize;
    let mut pref = vec![0.0f64; w + 1];
    for i in 0..w {
        pref[i + 1] = pref[i] + bins[lo as usize + i] as f64;
    }
    let env_half = ((ENV_HZ / hz_per_bin / 2.0) as i64).max(1);
    let env = |b: i64| {
        let a = ((b - env_half).clamp(lo, hi) - lo) as usize;
        let c = ((b + env_half).clamp(lo, hi) - lo) as usize;
        ((pref[c + 1] - pref[a]) / (c - a + 1) as f64) as f32
    };
    let span = (scan + 1) as usize;
    let inst: Vec<f32> = (0..span as i64).map(|o| env(bin_at(o))).collect();
    if avg_env.len() != span {
        *avg_env = inst;
    } else {
        for (a, v) in avg_env.iter_mut().zip(inst) {
            let d = v - *a;
            *a += if d > 0.0 { ENV_ATTACK } else { ENV_RELEASE } * d;
        }
    }
    let env_at = |o: i64| avg_env[o as usize];
    // The floor per offset: a low percentile over 5 kHz around it, no lower than the scalar floor and at most 10 dB
    // over it (a tilted floor followed, a signal not taken for one).
    let floor_half = ((FLOOR_WINDOW_HZ / hz_per_bin / 2.0) as i64).max(2);
    let mut curve = vec![0.0f32; span];
    {
        let mut h = FloorHist::new(floor);
        let mut a = (bin_at(0) - floor_half).clamp(0, ni - 1);
        let mut b = (bin_at(0) + floor_half).clamp(0, ni - 1);
        for i in a..=b {
            h.add(bins[i as usize]);
        }
        for (o, c) in curve.iter_mut().enumerate() {
            let m = bin_at(o as i64);
            let a2 = (m - floor_half).clamp(0, ni - 1);
            let b2 = (m + floor_half).clamp(0, ni - 1);
            while b < b2 {
                b += 1;
                h.add(bins[b as usize]);
            }
            while a > a2 {
                a -= 1;
                h.add(bins[a as usize]);
            }
            while a < a2 {
                h.remove(bins[a as usize]);
                a += 1;
            }
            while b > b2 {
                h.remove(bins[b as usize]);
                b -= 1;
            }
            *c = h.percentile(FLOOR_PERCENTILE).clamp(floor, floor + FLOOR_TILT_MAX_DB);
        }
    }
    let occ_thr = |o: i64| curve[o as usize] + ENV_GATE_DB;
    let floor_gate = |o: i64| curve[o as usize] + SIGNAL_GATE_DB;
    let Some(first) = (0..=scan).find(|&o| env_at(o) >= occ_thr(o)) else { return r };
    // The extent: from the first occupied offset outwards, bridging gaps, stopping at silence or a neighbour.
    let rebound_look = (2 * env_half + 1).max(1);
    let mut kept_end = first;
    let mut run_vals: Vec<f32> = Vec::new();
    let mut run_max = env_at(first);
    let mut raw_floor_run = 0.0f64;
    let mut silence = 0.0f64;
    let (mut in_gap, mut armed) = (false, false);
    for o in first..=scan {
        let v = env_at(o);
        if v >= occ_thr(o) {
            if in_gap && armed {
                let mut plateau = v;
                for k in o + 1..=scan.min(o + rebound_look) {
                    plateau = plateau.max(env_at(k));
                }
                let mut pre_gap = env_at(kept_end);
                for k in first.max(kept_end - rebound_look + 1)..kept_end {
                    pre_gap = pre_gap.max(env_at(k));
                }
                let ref_so_far =
                    if run_vals.len() >= 3 { pct_of(&mut run_vals.clone(), REFERENCE_PCT) } else { run_max };
                if plateau > pre_gap.max(ref_so_far) + REBOUND_DB {
                    let established = run_max >= floor + params.min_peak_db + RUN_CONFIDENT_HYST_DB;
                    let separate = plateau > pre_gap.max(ref_so_far) + REBOUND_DB + SEPARATE_MARGIN_DB;
                    if established && separate {
                        break;
                    }
                    if o as f64 * hz_per_bin > REANCHOR_MAX_START_HZ {
                        break;
                    }
                    if !established {
                        let inner_w = (kept_end - first) as f64 * hz_per_bin;
                        let inner_real = inner_w >= INNER_REANCHOR_MIN_WIDTH_HZ
                            && run_max >= floor + ENV_GATE_DB + INNER_REANCHOR_MIN_DB;
                        if !inner_real {
                            break;
                        }
                    }
                }
            }
            kept_end = o;
            run_vals.push(v);
            run_max = run_max.max(v);
            in_gap = false;
            armed = false;
            silence = 0.0;
        } else {
            in_gap = true;
            if v < floor_gate(o) {
                silence += hz_per_bin;
                let confident = run_max >= floor + params.min_peak_db;
                if silence > if confident { SILENCE_HZ } else { UNCONF_BRIDGE_MAX_HZ } {
                    break;
                }
            } else {
                silence = 0.0;
            }
        }
        if raw(bin_at(o)) < floor_gate(o) {
            raw_floor_run += hz_per_bin;
            if raw_floor_run >= FLOOR_DISC_HZ {
                armed = true;
            }
        } else {
            raw_floor_run = 0.0;
        }
    }
    let (mut peak_o, mut peak) = (first, env_at(first));
    for o in first..=kept_end {
        if env_at(o) > peak {
            peak = env_at(o);
            peak_o = o;
        }
    }
    if peak < floor + params.min_peak_db {
        return r;
    }
    let reference = if run_vals.len() >= 3 {
        run_vals.sort_by(|a, b| a.total_cmp(b));
        run_vals[(REFERENCE_PCT * (run_vals.len() - 1) / 100).min(run_vals.len() - 1)]
    } else {
        peak
    };
    let splatter_level = reference - params.splatter_down_db;
    let cap_depth = params.splatter_down_db + OCCUPIED_CAP_EXTRA_DB;
    let ref_cap_level = reference - cap_depth;
    let (mut near, mut far, mut splatter_o, mut ref_cap_o) = (first, kept_end, first, first);
    for o in first..=kept_end {
        let v = env_at(o);
        if v < occ_thr(o) {
            continue;
        }
        if v >= splatter_level {
            splatter_o = o;
        }
        if v >= ref_cap_level {
            ref_cap_o = o;
        }
    }
    // The outer edge at a fixed depth under the reference when there is headroom for it (level-invariant), and the
    // splatter cap past the guard.
    if reference - floor >= cap_depth + CAP_HEADROOM_MARGIN_DB {
        far = far.min(ref_cap_o.max(peak_o));
    }
    let steep_per_bin = STEEP_SLOPE_DB_PER_KHZ * hz_per_bin as f32 / 1000.0;
    if far as f64 * hz_per_bin > params.splatter_guard_hz {
        far = far.min(splatter_o.max(peak_o));
    }
    // A steep cliff near either edge: the edge at the cliff.
    {
        let grad = env_half.max(1);
        let (mut max_drop, mut steep) = (0.0f32, far);
        let mut o = (peak_o + 1).max(far - grad);
        while o <= far && o < scan {
            let drop = env_at(o) - env_at(o + 1);
            if drop > max_drop {
                max_drop = drop;
                steep = o + 1;
            }
            o += 1;
        }
        if max_drop >= steep_per_bin {
            far = far.min(steep.max(peak_o));
        }
    }
    {
        let grad = env_half.max(1);
        let (mut max_rise, mut steep) = (0.0f32, near);
        let mut o = near;
        while o <= peak_o.min(near + grad) && o < scan {
            let rise = env_at(o + 1) - env_at(o);
            if rise > max_rise {
                max_rise = rise;
                steep = o;
            }
            o += 1;
        }
        if max_rise >= steep_per_bin {
            near = near.max(steep);
        }
    }
    if far < near {
        far = near;
    }
    // A strong narrow carrier just at an edge: the edge pulled inside it (opt-in).
    let (mut het_high, mut het_low) = (i32::MAX, 0i32);
    if params.het_reject {
        let search = ((HET_SEARCH_HZ / hz_per_bin) as i64).max(1);
        let is_het = |o: i64| o >= 0 && o <= scan && raw(bin_at(o)) - env_at(o) >= HET_EXCESS_DB;
        for o in (peak_o + 1).max(far - search)..=scan.min(far + search) {
            if is_het(o) {
                het_high =
                    ((peak_o as f64 * hz_per_bin) as i32).max((o as f64 * hz_per_bin) as i32 - HET_GUARD_HZ as i32);
                break;
            }
        }
        let mut o = (peak_o - 1).min(near + search);
        while o >= 0.max(near - search) {
            if is_het(o) {
                het_low =
                    ((peak_o as f64 * hz_per_bin) as i32).min((o as f64 * hz_per_bin) as i32 + HET_GUARD_HZ as i32);
                break;
            }
            o -= 1;
        }
    }
    let low = ((near as f64 * hz_per_bin).floor() as i32 - MARGIN_HZ).max(0).max(het_low);
    let high = ((far as f64 * hz_per_bin).ceil() as i32 + MARGIN_HZ).min(het_high);
    if high - low < MEASURE_MIN_BW_HZ || low > MAX_VOICE_LOW_CUT_HZ {
        return r;
    }
    Region { valid: true, low_hz: low, high_hz: high, peak_db: peak, reference_db: reference, floor_db: floor }
}

const MAX_LOW_CUT_HZ: i32 = 400;
const MIN_HIGH_CUT_HZ: i32 = 1800;
/// About 32 frames a second whatever the spectrum's rate (the timers below count frames).
const FRAME_NS: i64 = 31_000_000;
const MIN_SEND_NS: i64 = 125_000_000;
const MEDIAN_FRAMES: usize = 15;
const HOLD_FRAMES: usize = 75;
const CONF_MAX: i32 = 60;
const CONF_UP: i32 = 4;
const CONF_DOWN: i32 = 1;
const CONF_HIGH: i32 = 28;
const CONF_LOW: i32 = 10;
const DEADBAND_HZ: i32 = 220;
const NARROW_FREEZE_DB: f32 = 3.0;
const FADE_WINDOW: usize = 20;
const FADE_END: usize = 6;
const FADE_DROP_DB: f32 = 2.5;
const STEP_FLUSH: i32 = 20;
const STEP_MARGIN_HZ: i32 = 350;
const SNAP_HZ: i32 = 50;
const MIN_BW_HZ: i32 = 50;
const SEND_EVERY: i32 = 4;
const GLIDE_PCT: i32 = 50;
const GLIDE_MIN_HZ: i32 = 60;
const HOLD_PCT_HIGH: usize = 80;
const HOLD_PCT_LOW: usize = 20;

/// Frames a candidate must hold: to leave the operator's passband, to widen, to narrow; and frames after a change
/// before the next. Per response preset.
fn tuning(level: u8) -> (i32, i32, i32, i32) {
    match level {
        0 => (5, 8, 24, 16),
        2 => (16, 24, 54, 36),
        _ => (8, 14, 36, 24),
    }
}

/// The measurement's thresholds for the minimum-SNR and splatter presets.
pub fn params_of(s: &AdaptiveSpec) -> Params {
    let min_peak_db = match s.min_snr {
        0 => 6.0,
        2 => 14.0,
        _ => 9.0,
    };
    let mut p = Params { min_peak_db, ..Default::default() };
    (p.splatter_down_db, p.splatter_guard_hz) = match s.splatter {
        0 => (18.0, 2700.0),
        2 => (35.0, 4200.0),
        _ => (25.0, 3200.0),
    };
    p.het_reject = s.het_reject;
    p
}

fn snap(hz: i32) -> i32 {
    (hz + SNAP_HZ / 2).div_euclid(SNAP_HZ) * SNAP_HZ
}

fn median(v: &VecDeque<i32>) -> i32 {
    let mut w: Vec<i32> = v.iter().copied().collect();
    if w.is_empty() {
        return 0;
    }
    let m = w.len() / 2;
    *w.select_nth_unstable(m).1
}

fn median_f(v: &[f32]) -> f32 {
    let mut w = v.to_vec();
    if w.is_empty() {
        return 0.0;
    }
    let m = w.len() / 2;
    *w.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1
}

fn percentile(v: &VecDeque<i32>, pct: usize) -> i32 {
    let mut w: Vec<i32> = v.iter().copied().collect();
    if w.is_empty() {
        return 0;
    }
    let idx = (pct * (w.len() - 1) / 100).min(w.len() - 1);
    *w.select_nth_unstable(idx).1
}

/// What one receiver's fit has: the passband applied now and whether a confident fit is in force.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Applied {
    pub low_hz: i32,
    pub high_hz: i32,
    pub active: bool,
}

/// One receiver's adaptive filter.
#[derive(Default)]
pub struct Adaptive {
    raw_low: VecDeque<i32>,
    raw_high: VecDeque<i32>,
    med_low: VecDeque<i32>,
    med_high: VecDeque<i32>,
    cand: (i32, i32),
    dwell: i32,
    refractory: i32,
    since_write: i32,
    conf: i32,
    active: bool,
    cur: Option<(i32, i32)>,
    tgt: (i32, i32),
    base: Option<(i32, i32)>,
    last_freq: f64,
    last_usb: Option<bool>,
    avg_env: Vec<f32>,
    last_frame_ns: i64,
    last_send_ns: i64,
    ref_trail: VecDeque<f32>,
    step_run: i32,
    narrow_run: i32,
}

impl Adaptive {
    pub fn new() -> Self {
        Adaptive::default()
    }

    /// The passband applied now (None before the first frame).
    pub fn applied(&self) -> Option<Applied> {
        self.cur.map(|(l, h)| Applied { low_hz: l, high_hz: h, active: self.active })
    }

    fn flush(&mut self) {
        self.raw_low.clear();
        self.raw_high.clear();
        self.med_low.clear();
        self.med_high.clear();
        self.cand = (0, 0);
        self.dwell = 0;
        self.narrow_run = 0;
        self.step_run = 0;
        self.avg_env.clear();
        self.ref_trail.clear();
    }

    fn clear_fit(&mut self) {
        self.flush();
        self.refractory = 0;
        self.since_write = 0;
        self.conf = 0;
        self.active = false;
    }

    /// One spectrum: `now_ns` its time; `freq_hz` the carrier (the dial); `base` the operator's passband (signed, as
    /// the receiver has it: LSB's negative); `bins` as for `measure`. Returns what to apply.
    #[allow(clippy::too_many_arguments)]
    pub fn frame(
        &mut self,
        now_ns: i64,
        freq_hz: f64,
        usb: bool,
        base: (i32, i32),
        spec: &AdaptiveSpec,
        bins: &[f32],
        center_hz: f64,
        bandwidth_hz: f64,
        floor_db: f32,
    ) -> Applied {
        // (paced: about one frame in 31 ms, the timers' unit)
        if self.last_frame_ns == 0 || self.cur.is_none() {
            self.last_frame_ns = now_ns;
        } else if now_ns - self.last_frame_ns < FRAME_NS {
            return self.applied().unwrap();
        } else {
            self.last_frame_ns += FRAME_NS;
            if now_ns - self.last_frame_ns >= FRAME_NS {
                self.last_frame_ns = now_ns;
            }
        }
        // A retune: fitted afresh. A sideband change: the operator's passband taken again too.
        if self.last_freq != 0.0 && (freq_hz - self.last_freq).abs() > 300.0 {
            self.clear_fit();
        }
        self.last_freq = freq_hz;
        if self.last_usb.is_some_and(|u| u != usb) {
            self.clear_fit();
            self.base = None;
        }
        self.last_usb = Some(usb);
        // The operator's passband changed: the new baseline (the server turns the fit off for a manual edit).
        if self.base != Some(base) {
            let had = self.base.is_some();
            self.base = Some(base);
            self.cur = Some(base);
            self.tgt = base;
            if had {
                self.clear_fit();
            }
        }
        let base = self.base.unwrap();
        let params = params_of(spec);
        let (engage, widen, narrow, refractory) = tuning(spec.response);
        if !self.active {
            self.avg_env.clear();
        }
        let reg = measure(bins, center_hz, bandwidth_hz, freq_hz, usb, floor_db, &mut self.avg_env, &params);
        eprintln!("DBG {:?} conf={} dwell={} tgt={:?} cand={:?}", reg, self.conf, self.dwell, self.tgt, self.cand);
        self.conf = if reg.valid { (self.conf + CONF_UP).min(CONF_MAX) } else { (self.conf - CONF_DOWN).max(0) };
        if !self.active && self.conf >= CONF_HIGH {
            self.active = true;
        } else if self.active && self.conf <= CONF_LOW {
            self.active = false;
        }
        if !reg.valid {
            if !self.active {
                self.tgt = base;
                self.raw_low.clear();
                self.raw_high.clear();
                self.med_low.clear();
                self.med_high.clear();
                self.dwell = 0;
            }
            self.step_run = 0;
            return self.glide(now_ns);
        }
        // A step down in width held for a while (another station's edge gone): the smoothing flushed, so the
        // narrower fit is taken without waiting out the hold.
        {
            let reg_w = reg.high_hz - reg.low_hz;
            let tgt_w = self.tgt.1 - self.tgt.0;
            let at_base = self.tgt == base;
            let frozen = reg.peak_db - reg.floor_db < params.min_peak_db + NARROW_FREEZE_DB;
            if self.active && !at_base && !frozen && tgt_w > 0 && reg_w < tgt_w - STEP_MARGIN_HZ {
                self.step_run += 1;
            } else {
                self.step_run = 0;
            }
            if self.step_run >= STEP_FLUSH {
                self.flush();
                self.narrow_run = narrow;
            }
        }
        let low_lo = spec.min_low_hz.min(MAX_LOW_CUT_HZ);
        let high_hi = spec.max_high_hz.max(MIN_HIGH_CUT_HZ);
        let mut a_low = reg.low_hz.clamp(low_lo, MAX_LOW_CUT_HZ);
        let mut a_high = reg.high_hz.clamp(MIN_HIGH_CUT_HZ, high_hi);
        if a_high - a_low < MIN_BW_HZ {
            a_high = a_low + MIN_BW_HZ;
        }
        a_low = snap(a_low);
        a_high = snap(a_high);
        push_cap(&mut self.raw_low, a_low, MEDIAN_FRAMES);
        push_cap(&mut self.raw_high, a_high, MEDIAN_FRAMES);
        let (ml, mh) = (median(&self.raw_low), median(&self.raw_high));
        push_cap(&mut self.med_low, ml, HOLD_FRAMES);
        push_cap(&mut self.med_high, mh, HOLD_FRAMES);
        let hold_low = percentile(&self.med_low, HOLD_PCT_LOW).max(spec.min_low_hz);
        let hold_high = percentile(&self.med_high, HOLD_PCT_HIGH).min(spec.max_high_hz);
        if (hold_low - self.cand.0).abs() <= DEADBAND_HZ && (hold_high - self.cand.1).abs() <= DEADBAND_HZ {
            self.dwell += 1;
        } else {
            self.cand = (hold_low, hold_high);
            self.dwell = 0;
        }
        let want = if usb { (hold_low, hold_high) } else { (-hold_high, -hold_low) };
        let differs = (want.0 - self.tgt.0).abs() > DEADBAND_HZ || (want.1 - self.tgt.1).abs() > DEADBAND_HZ;
        let narrowing = want.1 - want.0 < self.tgt.1 - self.tgt.0 - DEADBAND_HZ;
        if narrowing {
            self.narrow_run += 1;
        } else {
            self.narrow_run = 0;
        }
        let at_base = self.tgt == base;
        let low_snr = reg.peak_db - reg.floor_db < params.min_peak_db + NARROW_FREEZE_DB;
        push_cap(&mut self.ref_trail, reg.reference_db, FADE_WINDOW);
        let fading = self.ref_trail.len() >= FADE_WINDOW && {
            let t = self.ref_trail.make_contiguous();
            median_f(&t[..FADE_END]) - median_f(&t[t.len() - FADE_END..]) > FADE_DROP_DB
        };
        if self.refractory > 0 {
            self.refractory -= 1;
        }
        if differs && self.refractory == 0 {
            // (never narrowed on a weak or fading signal: that is the signal going, not its width)
            let commit = if narrowing && (low_snr || fading) {
                false
            } else if at_base {
                self.dwell >= engage
            } else if narrowing {
                self.narrow_run >= narrow
            } else {
                self.dwell >= widen
            };
            if commit {
                self.tgt = want;
                self.dwell = 0;
                self.narrow_run = 0;
                self.refractory = refractory;
            }
        }
        self.glide(now_ns)
    }

    /// Towards the target: every 4th frame (and 125 ms apart at least), half the way, 60 Hz at least.
    fn glide(&mut self, now_ns: i64) -> Applied {
        let cur = self.cur.unwrap_or(self.tgt);
        if cur == self.tgt {
            self.since_write = 0;
            return Applied { low_hz: cur.0, high_hz: cur.1, active: self.active };
        }
        self.since_write += 1;
        eprintln!(
            "GL cur={:?} tgt={:?} sw={} last={} now={}",
            cur, self.tgt, self.since_write, self.last_send_ns, now_ns
        );
        if self.since_write < SEND_EVERY || (self.last_send_ns != 0 && now_ns - self.last_send_ns < MIN_SEND_NS) {
            return Applied { low_hz: cur.0, high_hz: cur.1, active: self.active };
        }
        self.since_write = 0;
        let step = |c: i32, t: i32| {
            let d = t - c;
            if d.abs() <= GLIDE_MIN_HZ {
                return t;
            }
            let s = GLIDE_MIN_HZ.max(d.abs() * GLIDE_PCT / 100);
            c + if d > 0 { s } else { -s }
        };
        let next = (step(cur.0, self.tgt.0), step(cur.1, self.tgt.1));
        if next != cur {
            self.cur = Some(next);
            self.last_send_ns = now_ns;
        }
        Applied { low_hz: next.0, high_hz: next.1, active: self.active }
    }
}

fn push_cap<T>(q: &mut VecDeque<T>, v: T, cap: usize) {
    q.push_back(v);
    while q.len() > cap {
        q.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: usize = 2048;
    const BW: f64 = 200_000.0;
    const CENTER: f64 = 14_200_000.0;

    /// A flat (or tilted) floor and a signal given per audio offset (≤ −1000: none) on the sideband's side.
    fn spectrum_at(n: usize, bw: f64, usb: bool, floor: f32, tilt: f32, sig: &dyn Fn(f64) -> f32) -> Vec<f32> {
        let c = (n / 2) as i64;
        let hpb = bw / n as f64;
        let mut b: Vec<f32> = (0..n as i64)
            .map(|i| floor + tilt * (((i - c) as f64 * hpb).abs() / 6500.0).clamp(0.0, 1.0) as f32)
            .collect();
        let mut o = 0i64;
        while o as f64 * hpb <= 6500.0 {
            let s = sig(o as f64 * hpb);
            if s > -1000.0 {
                let k = if usb { c + o } else { c - o };
                if (0..n as i64).contains(&k) {
                    b[k as usize] = b[k as usize].max(s);
                }
            }
            o += 1;
        }
        b
    }
    fn spectrum(usb: bool, floor: f32, tilt: f32, sig: &dyn Fn(f64) -> f32) -> Vec<f32> {
        spectrum_at(N, BW, usb, floor, tilt, sig)
    }
    fn m_at(bw: f64, b: &[f32], usb: bool, floor: f32) -> Region {
        measure(b, CENTER, bw, CENTER, usb, floor, &mut Vec::new(), &Params::default())
    }
    fn m(b: &[f32], usb: bool, floor: f32) -> Region {
        m_at(BW, b, usb, floor)
    }
    fn mp(b: &[f32], usb: bool, floor: f32, p: &Params) -> Region {
        measure(b, CENTER, BW, CENTER, usb, floor, &mut Vec::new(), p)
    }
    fn hump(lo: f64, hi: f64, level: f32) -> impl Fn(f64) -> f32 {
        move |f| if f >= lo && f <= hi { level } else { -1000.0 }
    }
    fn both(t: impl Fn(bool)) {
        t(true);
        t(false);
    }

    #[test]
    fn clean_sharp_ssb() {
        both(|usb| {
            let r = m(&spectrum(usb, -110.0, 0.0, &hump(300.0, 2700.0, -80.0)), usb, -110.0);
            assert!(r.valid && (0..=500).contains(&r.low_hz) && (2400..=3200).contains(&r.high_hz), "{usb} {r:?}");
        });
    }

    #[test]
    fn narrow_het_and_gap_and_splatter_and_neighbour() {
        both(|usb| {
            let het = |f: f64| {
                if (1950.0..=2050.0).contains(&f) {
                    -50.0
                } else if (300.0..=2700.0).contains(&f) {
                    -80.0
                } else {
                    -1000.0
                }
            };
            let r = m(&spectrum(usb, -110.0, 0.0, &het), usb, -110.0);
            assert!(r.valid && r.low_hz <= 500 && (2400..=3200).contains(&r.high_hz), "het {r:?}");
            let gap = |f: f64| {
                if (1200.0..=1600.0).contains(&f) {
                    -1000.0
                } else if (300.0..=2700.0).contains(&f) {
                    -80.0
                } else {
                    -1000.0
                }
            };
            let r = m(&spectrum(usb, -110.0, 0.0, &gap), usb, -110.0);
            assert!(r.valid && (2400..=3200).contains(&r.high_hz), "gap {r:?}");
            let splat = |f: f64| {
                if (300.0..=2400.0).contains(&f) {
                    -60.0
                } else if f > 2400.0 && f <= 6000.0 {
                    -90.0
                } else {
                    -1000.0
                }
            };
            let r = m(&spectrum(usb, -120.0, 0.0, &splat), usb, -120.0);
            assert!(r.valid && r.high_hz < 3500 && r.high_hz > 1900, "splatter {r:?}");
            let nb = |f: f64| {
                if (300.0..=2200.0).contains(&f) {
                    -80.0
                } else if (2200.0..=2600.0).contains(&f) {
                    -1000.0
                } else if f > 2600.0 && f <= 4000.0 {
                    -65.0
                } else {
                    -1000.0
                }
            };
            let r = m(&spectrum(usb, -110.0, 0.0, &nb), usb, -110.0);
            assert!(r.valid && r.high_hz < 2700 && r.high_hz > 1800, "neighbour {r:?}");
        });
    }

    fn soft(f: f64) -> f32 {
        if f < 300.0 {
            -1000.0
        } else if f <= 1500.0 {
            -60.0
        } else if f <= 4000.0 {
            (-60.0 - 24.0 * (f - 1500.0) / 1000.0) as f32
        } else {
            -1000.0
        }
    }
    fn declining(f: f64) -> f32 {
        if f < 300.0 {
            -1000.0
        } else if f <= 900.0 {
            -55.0
        } else if f <= 3100.0 {
            (-78.0 - 14.3 * (f - 900.0) / 1000.0) as f32
        } else {
            -1000.0
        }
    }

    #[test]
    fn soft_rolloff_weak_tilt_reference_declining() {
        both(|usb| {
            let r = m(&spectrum(usb, -120.0, 0.0, &soft), usb, -120.0);
            assert!(r.valid && (1900..=3400).contains(&r.high_hz), "soft {r:?}");
            let r = m(&spectrum(usb, -110.0, 0.0, &hump(300.0, 2700.0, -106.0)), usb, -110.0);
            assert!(!r.valid, "weak {r:?}");
            let r = m(&spectrum(usb, -120.0, 17.0, &hump(300.0, 2700.0, -70.0)), usb, -120.0);
            assert!(r.valid && (2400..=3500).contains(&r.high_hz), "tilt {r:?}");
            let tr = |f: f64| {
                if (750.0..=850.0).contains(&f) {
                    -50.0
                } else if (300.0..=2700.0).contains(&f) {
                    -80.0
                } else {
                    -1000.0
                }
            };
            let r = m(&spectrum(usb, -110.0, 0.0, &tr), usb, -110.0);
            assert!(
                r.valid && r.reference_db <= -74.0 && r.reference_db >= -88.0 && r.reference_db < r.peak_db - 3.0,
                "reference {r:?}"
            );
            let r = m(&spectrum(usb, -112.0, 0.0, &declining), usb, -112.0);
            assert!(r.valid && (2700..=3300).contains(&r.high_hz), "declining {r:?}");
        });
    }

    #[test]
    fn treble_and_intermittent_voice() {
        both(|usb| {
            let t = |f: f64| {
                if f < 300.0 {
                    -1000.0
                } else if f <= 1100.0 {
                    -92.0
                } else if f <= 1500.0 {
                    -116.0
                } else if f <= 2900.0 {
                    -74.0
                } else {
                    -1000.0
                }
            };
            let r = m(&spectrum(usb, -120.0, 0.0, &t), usb, -120.0);
            assert!(r.valid && r.high_hz > 2500, "treble {r:?}");
            let full = spectrum(usb, -118.0, 0.0, &hump(300.0, 2900.0, -106.0));
            let gap = spectrum(usb, -118.0, 0.0, &hump(300.0, 1000.0, -106.0));
            let mut avg = Vec::new();
            let mut call = |b: &[f32]| measure(b, CENTER, BW, CENTER, usb, -118.0, &mut avg, &Params::default());
            for _ in 0..20 {
                call(&full);
            }
            let mut r = Region::default();
            for _ in 0..20 {
                r = call(&gap);
            }
            assert!(r.valid && r.high_hz >= 2500, "held {r:?}");
        });
    }

    #[test]
    fn fine_grid_matches_coarse() {
        let shapes: [&dyn Fn(f64) -> f32; 3] = [&hump(300.0, 2700.0, -80.0), &soft, &declining];
        both(|usb| {
            for s in shapes {
                let rc = m(&spectrum(usb, -120.0, 0.0, s), usb, -120.0);
                let rf = m_at(50_000.0, &spectrum_at(8192, 50_000.0, usb, -120.0, 0.0, s), usb, -120.0);
                assert!(rc.valid && rf.valid, "{rc:?} {rf:?}");
                assert!(
                    (rf.low_hz - rc.low_hz).abs() <= 150
                        && (rf.high_hz - rc.high_hz).abs() <= 150
                        && (rf.reference_db - rc.reference_db).abs() <= 2.0,
                    "{rc:?} {rf:?}"
                );
            }
        });
    }

    #[test]
    fn two_humps() {
        let two = |a: (f64, f64, f32), b: (f64, f64, f32)| {
            move |f: f64| {
                if f >= a.0 && f <= a.1 {
                    a.2
                } else if f >= b.0 && f <= b.1 {
                    b.2
                } else {
                    -1000.0
                }
            }
        };
        both(|usb| {
            let r = m(&spectrum(usb, -120.0, 0.0, &two((300.0, 1000.0, -100.0), (1150.0, 2800.0, -95.0))), usb, -120.0);
            assert!(r.valid && r.high_hz >= 2500, "a {r:?}");
            let r = m(&spectrum(usb, -120.0, 0.0, &two((300.0, 1000.0, -100.0), (1500.0, 2800.0, -94.0))), usb, -120.0);
            assert!(r.valid && r.high_hz >= 2500, "b {r:?}");
            let r = m(&spectrum(usb, -120.0, 0.0, &two((300.0, 1000.0, -90.0), (1500.0, 2800.0, -78.0))), usb, -120.0);
            assert!(r.valid && r.high_hz > 900 && r.high_hz < 1500, "c {r:?}");
            let r = m(&spectrum(usb, -120.0, 0.0, &two((300.0, 1000.0, -113.0), (1500.0, 2900.0, -95.0))), usb, -120.0);
            assert!(r.valid && r.low_hz <= 500 && r.high_hz >= 2600, "d {r:?}");
            let r = m(&spectrum(usb, -120.0, 0.0, &two((300.0, 900.0, -113.0), (1900.0, 3100.0, -95.0))), usb, -120.0);
            assert!(r.valid && r.high_hz >= 2800, "e {r:?}");
            let r = m(&spectrum(usb, -120.0, 0.0, &two((300.0, 600.0, -112.0), (2600.0, 4000.0, -80.0))), usb, -120.0);
            assert!(!r.valid, "g {r:?}");
            let r = m(&spectrum(usb, -120.0, 0.0, &two((250.0, 400.0, -111.0), (1800.0, 3200.0, -80.0))), usb, -120.0);
            assert!(!r.valid || r.high_hz < 1500, "h {r:?}");
            let lo =
                m(&spectrum(usb, -120.0, 0.0, &two((300.0, 1100.0, -111.3), (1500.0, 2900.0, -95.0))), usb, -120.0);
            let hi =
                m(&spectrum(usb, -120.0, 0.0, &two((300.0, 1100.0, -110.7), (1500.0, 2900.0, -95.0))), usb, -120.0);
            assert!(
                lo.valid
                    && hi.valid
                    && lo.high_hz >= 2600
                    && hi.high_hz >= 2600
                    && (lo.high_hz - hi.high_hz).abs() <= 200,
                "i {lo:?} {hi:?}"
            );
        });
    }

    #[test]
    fn level_invariant_edge() {
        both(|usb| {
            let highs: Vec<i32> = [-60.0f32, -70.0, -80.0]
                .iter()
                .map(|&c| {
                    let s = move |f: f64| {
                        if f < 300.0 {
                            -1000.0
                        } else if f <= 2400.0 {
                            c
                        } else {
                            (c as f64 - 30.0 * (f - 2400.0) / 1000.0) as f32
                        }
                    };
                    let r = m(&spectrum(usb, -120.0, 0.0, &s), usb, -120.0);
                    assert!(r.valid);
                    r.high_hz
                })
                .collect();
            let spread = highs.iter().max().unwrap() - highs.iter().min().unwrap();
            assert!(spread <= 250 && (3000..=3700).contains(&highs[0]), "{highs:?}");
        });
    }

    #[test]
    fn two_tone_occupied_bandwidth() {
        both(|usb| {
            for (f1, f2) in [(400.0, 1800.0), (500.0, 2100.0), (500.0, 2400.0)] {
                let s = move |f: f64| -> f32 {
                    if (f - f1).abs() <= 50.0 || (f - f2).abs() <= 50.0 {
                        -60.0
                    } else if f > f1 && f < f2 {
                        -70.0
                    } else if f > f2 {
                        (-70.0 - 120.0 * (f - f2) / 1000.0) as f32
                    } else if f < f1 && f >= 100.0 {
                        (-70.0 - 120.0 * (f1 - f) / 1000.0) as f32
                    } else {
                        -1000.0
                    }
                };
                let r = m(&spectrum(usb, -120.0, 0.0, &s), usb, -120.0);
                assert!(
                    r.valid && r.low_hz <= f1 as i32 && r.high_hz >= f2 as i32 - 100 && r.high_hz <= f2 as i32 + 500,
                    "{f1} {f2} {r:?}"
                );
            }
        });
    }

    #[test]
    fn floor_given_or_estimated_and_edge_carrier() {
        both(|usb| {
            let b = spectrum(usb, -110.0, 0.0, &hump(300.0, 2700.0, -80.0));
            let rs = m(&b, usb, -110.0);
            let rf = m(&b, usb, -1000.0);
            assert!(
                rs.valid
                    && rf.valid
                    && (rs.floor_db + 110.0).abs() < 0.1
                    && rf.floor_db > -114.0
                    && rf.floor_db < -105.0,
                "{rs:?} {rf:?}"
            );
            let edge = |n: usize, bw: f64| {
                let hpb = bw / n as f64;
                let start = CENTER - bw / 2.0;
                let carrier = if usb { CENTER + bw / 2.0 - 2000.0 } else { CENTER - bw / 2.0 + 2000.0 };
                let cb = ((carrier - start) / bw * n as f64).round() as i64;
                let mut b = vec![-110.0f32; n];
                let mut o = 0i64;
                while o as f64 * hpb <= 2700.0 {
                    if o as f64 * hpb >= 300.0 {
                        let k = if usb { cb + o } else { cb - o };
                        if (0..n as i64).contains(&k) {
                            b[k as usize] = -80.0;
                        }
                    }
                    o += 1;
                }
                measure(&b, CENTER, bw, carrier, usb, -110.0, &mut Vec::new(), &Params::default())
            };
            assert!(edge(N, BW).valid && edge(8192, 50_000.0).valid);
        });
    }

    #[test]
    fn edge_het_rejection() {
        both(|usb| {
            let s = |f: f64| {
                if (2600.0..=2700.0).contains(&f) {
                    -45.0
                } else if (300.0..=2900.0).contains(&f) {
                    -85.0
                } else {
                    -1000.0
                }
            };
            let b = spectrum(usb, -115.0, 0.0, &s);
            let on = mp(&b, usb, -115.0, &Params { het_reject: true, ..Default::default() });
            let off = mp(&b, usb, -115.0, &Params::default());
            assert!(on.valid && off.valid && on.high_hz <= 2600 && off.high_hz > on.high_hz, "{on:?} {off:?}");
            let mid = |f: f64| {
                if (1950.0..=2050.0).contains(&f) {
                    -45.0
                } else if (300.0..=2700.0).contains(&f) {
                    -85.0
                } else {
                    -1000.0
                }
            };
            let r =
                mp(&spectrum(usb, -115.0, 0.0, &mid), usb, -115.0, &Params { het_reject: true, ..Default::default() });
            assert!(r.valid && (2400..=3200).contains(&r.high_hz), "{r:?}");
        });
    }

    #[test]
    fn presets() {
        let p = params_of(&AdaptiveSpec { min_snr: 0, splatter: 2, ..Default::default() });
        assert_eq!((p.min_peak_db, p.splatter_down_db, p.splatter_guard_hz), (6.0, 35.0, 4200.0));
        let p = params_of(&AdaptiveSpec { min_snr: 2, splatter: 0, het_reject: true, ..Default::default() });
        assert_eq!((p.min_peak_db, p.splatter_down_db, p.splatter_guard_hz, p.het_reject), (14.0, 18.0, 2700.0, true));
        assert_eq!(params_of(&AdaptiveSpec::default()), Params::default());
        assert_eq!(tuning(0), (5, 8, 24, 16));
        assert_eq!(tuning(1), (8, 14, 36, 24));
        assert_eq!(tuning(2), (16, 24, 54, 36));
        assert_eq!((snap(124), snap(125), snap(2687)), (100, 150, 2700));
    }

    /// Frames 31 ms apart through the filter; the last applied.
    fn run(
        a: &mut Adaptive,
        t: &mut i64,
        frames: usize,
        usb: bool,
        base: (i32, i32),
        spec: &AdaptiveSpec,
        b: &[f32],
    ) -> Applied {
        let mut last = None;
        for _ in 0..frames {
            *t += FRAME_NS;
            last = Some(a.frame(*t, CENTER, usb, base, spec, b, CENTER, BW, -110.0));
        }
        last.unwrap()
    }

    #[test]
    fn fits_engages_glides_and_returns() {
        both(|usb| {
            let base = if usb { (100, 2900) } else { (-2900, -100) };
            // (to 4 kHz: the default stops at 3)
            let spec = AdaptiveSpec { max_high_hz: 4000, ..Default::default() };
            let mut a = Adaptive::new();
            let mut t = 1;
            // An ESSB-wide signal (to 3.6 kHz): confidence first (7 frames), the engage dwell, then a glide out.
            let wide = spectrum(usb, -110.0, 0.0, &hump(150.0, 3600.0, -75.0));
            let x = run(&mut a, &mut t, 3, usb, base, &spec, &wide);
            assert_eq!((x.low_hz, x.high_hz, x.active), (base.0, base.1, false));
            let x = run(&mut a, &mut t, 60, usb, base, &spec, &wide);
            assert!(x.active, "{x:?}");
            let (lo, hi) = if usb { (x.low_hz, x.high_hz) } else { (-x.high_hz, -x.low_hz) };
            assert!((0..=300).contains(&lo) && (3500..=4000).contains(&hi), "{usb} {x:?}");
            // Never past the limits.
            let narrow_lim = AdaptiveSpec { max_high_hz: 3000, min_low_hz: 200, ..spec };
            let mut b = Adaptive::new();
            let mut t2 = 1;
            let base2 = if usb { (100, 2400) } else { (-2400, -100) };
            let x = run(&mut b, &mut t2, 120, usb, base2, &narrow_lim, &wide);
            let (lo, hi) = if usb { (x.low_hz, x.high_hz) } else { (-x.high_hz, -x.low_hz) };
            assert!(lo == 200 && hi == 3000, "{x:?}");
            // The signal gone: confidence falls away (after ~50 frames) and the passband glides back to the operator's.
            let quiet = vec![-110.0f32; N];
            let x = run(&mut a, &mut t, 200, usb, base, &spec, &quiet);
            assert_eq!((x.low_hz, x.high_hz, x.active), (base.0, base.1, false));
        });
    }

    #[test]
    fn glide_steps_are_paced() {
        let mut a = Adaptive::new();
        a.cur = Some((100, 2900));
        a.tgt = (100, 3900);
        let mut out = Vec::new();
        let mut t = 1_000_000_000;
        for _ in 0..40 {
            t += FRAME_NS;
            out.push(a.glide(t).high_hz);
        }
        out.dedup();
        // Half the way each step, every 4 frames (125 ms apart at least), the last 60 Hz or less exactly.
        assert_eq!(out, vec![2900, 3400, 3650, 3775, 3837, 3897, 3900]);
    }

    #[test]
    fn retune_and_baseline_change_start_again() {
        let mut a = Adaptive::new();
        let mut t = 1;
        let spec = AdaptiveSpec::default();
        let wide = spectrum(true, -110.0, 0.0, &hump(150.0, 3600.0, -75.0));
        let x = run(&mut a, &mut t, 80, true, (100, 2900), &spec, &wide);
        assert!(x.active);
        // A new operator passband: taken at once as the baseline, the fit begun again.
        t += FRAME_NS;
        let x = a.frame(t, CENTER, true, (200, 2400), &spec, &wide, CENTER, BW, -110.0);
        assert_eq!((x.low_hz, x.high_hz, x.active), (200, 2400, false));
        // A retune more than 300 Hz: the fit cleared (inactive), the applied passband kept until it glides.
        let _ = run(&mut a, &mut t, 80, true, (200, 2400), &spec, &wide);
        t += FRAME_NS;
        let x = a.frame(t, CENTER + 1000.0, true, (200, 2400), &spec, &wide, CENTER, BW, -110.0);
        assert!(!x.active);
        // Frames faster than 31 ms apart are passed over.
        let before = a.conf;
        let _ = a.frame(t + 1_000_000, CENTER + 1000.0, true, (200, 2400), &spec, &wide, CENTER, BW, -110.0);
        assert_eq!(a.conf, before);
    }

    #[test]
    fn weak_signal_never_narrows() {
        let mut a = Adaptive::new();
        let mut t = 1;
        let spec = AdaptiveSpec { max_high_hz: 4000, ..Default::default() };
        let wide = spectrum(true, -110.0, 0.0, &hump(150.0, 3600.0, -75.0));
        let x = run(&mut a, &mut t, 100, true, (100, 2900), &spec, &wide);
        assert!(x.high_hz >= 3500);
        // The same station fading to 10 dB over the noise, narrower: held (low SNR freezes narrowing).
        let weak = spectrum(true, -110.0, 0.0, &hump(150.0, 2000.0, -100.0));
        let x = run(&mut a, &mut t, 100, true, (100, 2900), &spec, &weak);
        assert!(x.high_hz >= 3500, "{x:?}");
    }
}
