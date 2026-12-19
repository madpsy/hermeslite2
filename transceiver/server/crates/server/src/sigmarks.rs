//! Signal markers: voice-width signals and lingering carriers found in a view's spectrum lines and remembered for a
//! while, for the page to mark on that pane (and to tell which voice spots have a signal under them).
//!
//! `detect` finds one line's regions over the noise (gaps in speech bridged); `History` keeps them per view: a
//! voice-width signal shows once it has been seen a few times over three seconds, a narrow or very wide one only
//! once it has held unbroken for the QRM gate, a voice-width one heard without a break for two minutes turns to QRM;
//! markers go after their lifetime unseen.

use wire::pb;

/// Narrower than this: a carrier (or a digital signal), not voice.
const VOICE_MIN_HZ: f64 = 1800.0;
/// Wider than this: wideband interference, one marker at its centre.
const VOICE_MAX_HZ: f64 = 8000.0;
/// A region's edges: this far over the floor.
const THRESHOLD_DB: f32 = 6.0;
/// Reported only with a peak this far over the floor.
const MIN_PEAK_DB: f32 = 13.0;
const NOISE_PCT: usize = 10;
/// Gaps in speech bridged: a sliding maximum this far either side.
const FILL_HZ: f64 = 400.0;
/// A second station inside a voice-width region: a valley and a new peak this far over it.
const SPLIT_VALLEY_DB: f32 = 8.0;
/// Pixels coarser than this: the line can't show a voice signal's width; nothing detected.
pub const MAX_HZ_PER_PX: f64 = 400.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Detected {
    pub hz: f64,
    pub peak_db: f32,
    pub usb: bool,
    pub width_hz: f64,
}

/// The S-meter's reading for a level (dBm): S0..S9, S9+n.
pub fn s_label(dbm: f32) -> String {
    if dbm >= -73.0 {
        let plus = (dbm + 73.0).ceil() as i32;
        return if plus > 0 { format!("S9+{plus}") } else { "S9".into() };
    }
    format!("S{}", (((dbm + 127.0) / 6.0).ceil() as i32).clamp(0, 9))
}

/// One line: `db` per pixel, pixel 0 centred on `first_hz`, `hz_per_px` apart. `voice`: the band plan's phone
/// segments (empty: everywhere); `floor`: the noise floor (≤ −500: this line's 10th percentile); `sideband`: the
/// receiver's (None: judged from each region's energy).
pub fn detect(
    db: &[f32],
    first_hz: f64,
    hz_per_px: f64,
    voice: &[(f64, f64)],
    floor: f32,
    sideband: Option<bool>,
) -> Vec<Detected> {
    let mut out = Vec::new();
    let n = db.len();
    if n < 20 || hz_per_px <= 0.0 {
        return out;
    }
    let floor = if floor > -500.0 {
        floor
    } else {
        let mut s = db.to_vec();
        s.sort_by(|a, b| a.total_cmp(b));
        s[n * NOISE_PCT / 100]
    };
    let thr = floor + THRESHOLD_DB;
    let hz_of = |j: f64| first_hz + j * hz_per_px;
    let in_voice: Vec<bool> =
        (0..n).map(|j| voice.is_empty() || voice.iter().any(|&(a, b)| (a..=b).contains(&hz_of(j as f64)))).collect();
    let fill = ((FILL_HZ / hz_per_px) as usize).max(1);
    let filled = sliding_max(db, fill);
    let max_at = |lo: usize, hi: usize| {
        let mut k = lo;
        for j in lo..=hi {
            if db[j] > db[k] {
                k = j;
            }
        }
        k
    };
    let min_at = |lo: usize, hi: usize| {
        let mut k = lo;
        for j in lo..=hi {
            if db[j] < db[k] {
                k = j;
            }
        }
        k
    };
    let mut i = 0;
    while i < n {
        if filled[i] < thr {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && filled[i] >= thr {
            i += 1;
        }
        let end = i - 1;
        let width = (end - start + 1) as f64 * hz_per_px;
        let narrow = width < VOICE_MIN_HZ;
        // (the band plan's phone segments hold for voice-width signals; a carrier is QRM wherever it is)
        if !narrow && !in_voice[start..=end].iter().any(|&v| v) {
            continue;
        }
        let usb = sideband.unwrap_or_else(|| {
            let mid = (start + end) / 2;
            let lower: f32 = db[start..=mid].iter().map(|v| v - floor).sum();
            let upper: f32 = db[mid + 1..=end].iter().map(|v| v - floor).sum();
            lower >= upper
        });
        let mut push = |lo: usize, hi: usize| {
            if lo > hi {
                return;
            }
            let k = max_at(lo, hi);
            let pk = db[k];
            if pk < floor + MIN_PEAK_DB {
                return;
            }
            let seg = (hi - lo + 1) as f64 * hz_per_px;
            let raw = hz_of(k as f64);
            // A carrier at its peak; voice at the kHz on its carrier's side (operators sit on round kHz, the peak a
            // few hundred Hz into the passband), else the nearest 100 Hz.
            let hz = if seg < VOICE_MIN_HZ {
                raw
            } else {
                let snapped = if usb { (raw / 1000.0).floor() * 1000.0 } else { (raw / 1000.0).ceil() * 1000.0 };
                if (raw - snapped).abs() <= 1200.0 { snapped } else { (raw / 100.0).round() * 100.0 }
            };
            out.push(Detected { hz, peak_db: pk, usb, width_hz: seg });
        };
        if narrow {
            push(start, end);
        } else if width > VOICE_MAX_HZ {
            let k = max_at(start, end);
            if db[k] >= floor + MIN_PEAK_DB {
                let c = (start + end) / 2;
                out.push(Detected { hz: hz_of(c as f64), peak_db: db[k], usb, width_hz: width });
            }
        } else {
            // One station, however wide, unless a valley and a second peak 8 dB over it say there are two.
            let adj_lo = if usb { (start + fill).min(end) } else { start };
            let adj_hi = if usb { end } else { end.saturating_sub(fill).max(start) };
            let prim = max_at(adj_lo, adj_hi);
            let (s_lo, s_hi) =
                if usb { (prim + 1, adj_hi) } else { (adj_lo, if prim > adj_lo { prim - 1 } else { adj_lo }) };
            let mut split = None;
            if s_lo < s_hi {
                let v = min_at(s_lo, s_hi);
                let (p_lo, p_hi) = if usb { (v + 1, s_hi) } else { (s_lo, if v > s_lo { v - 1 } else { s_lo }) };
                if p_lo <= p_hi && db[max_at(p_lo, p_hi)] >= db[v] + SPLIT_VALLEY_DB {
                    split = Some(v);
                }
            }
            match split {
                None => push(adj_lo, adj_hi),
                Some(v) if usb => {
                    push(adj_lo, v.saturating_sub(1));
                    push(v + 1, adj_hi);
                }
                Some(v) => {
                    push(v + 1, adj_hi);
                    push(adj_lo, v.saturating_sub(1));
                }
            }
        }
    }
    out
}

/// Each value the maximum within `k` either side.
fn sliding_max(v: &[f32], k: usize) -> Vec<f32> {
    let n = v.len();
    let mut out = vec![f32::MIN; n];
    let mut dq: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    // (a window [j − k, j + k] slid along: indices in the deque have decreasing values)
    let mut next = 0;
    for (j, o) in out.iter_mut().enumerate() {
        while next < n && next <= j + k {
            while dq.back().is_some_and(|&b| v[b] <= v[next]) {
                dq.pop_back();
            }
            dq.push_back(next);
            next += 1;
        }
        while dq.front().is_some_and(|&f| f + k < j) {
            dq.pop_front();
        }
        *o = v[*dq.front().unwrap()];
    }
    out
}

/// A view's settings (from its pane's page).
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub signals: bool,
    pub qrm: bool,
    /// How long a marker stays unseen (s, 15..300).
    pub lifetime_s: u32,
    /// How long a carrier must hold to be QRM (s, 3..30).
    pub qrm_gate_s: u32,
    pub voice: Vec<(f64, f64)>,
    pub sideband: Option<bool>,
}

impl Config {
    pub fn from_pb(m: &pb::SignalMarks) -> Config {
        Config {
            signals: m.signals,
            qrm: m.qrm,
            lifetime_s: if m.lifetime_s == 0 { 60 } else { m.lifetime_s.clamp(15, 300) },
            qrm_gate_s: if m.qrm_gate_s == 0 { 6 } else { m.qrm_gate_s.clamp(3, 30) },
            voice: m.voice.iter().take(64).filter(|r| r.high_hz > r.low_hz).map(|r| (r.low_hz, r.high_hz)).collect(),
            sideband: match m.sideband {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            },
        }
    }
    pub fn on(&self) -> bool {
        self.signals || self.qrm
    }
}

const QRM_WINDOW_MS: i64 = 15_000;
const HIT_WINDOW_MS: i64 = 1000;
const QUALIFY_MS: i64 = 3000;
const QUALIFY_MIN_HITS: usize = 3;
const VOICE_TO_QRM_MS: i64 = 120_000;
const HIDE_AFTER_MS: i64 = 30_000;
const MAX_GAP_MS: i64 = 1000;
/// The view moved more than this: another band, the history cleared and nothing shown for 10 s.
const BAND_CHANGE_HZ: f64 = 500_000.0;
const SUPPRESS_MS: i64 = 10_000;

#[derive(Clone, Debug)]
struct Entry {
    hz: f64,
    peak_db: f32,
    usb: bool,
    first_ms: i64,
    last_ms: i64,
    width_hz: f64,
    qrm: bool,
    hits: Vec<i64>,
    visible: bool,
    confirmed: bool,
    last_gap_ms: i64,
    voice_on_qrm_ms: i64,
}

/// A marker to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub hz: f64,
    pub peak_db: f32,
    pub usb: bool,
    pub width_hz: f64,
    pub qrm: bool,
    /// Voice heard on a QRM marker's channel (drawn as well as it).
    pub voice_on_qrm: bool,
    pub last_ms: i64,
}

#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
    center: f64,
    last_frame_ms: i64,
    fps: f32,
    suppress_until: i64,
}

impl History {
    pub fn new() -> Self {
        History { fps: 25.0, ..Default::default() }
    }

    /// One line seen at `now_ms`.
    pub fn line(&mut self, now_ms: i64, db: &[f32], first_hz: f64, hz_per_px: f64, floor: f32, cfg: &Config) {
        let center = first_hz + hz_per_px * db.len() as f64 / 2.0;
        if (self.center - center).abs() > BAND_CHANGE_HZ {
            if self.center != 0.0 {
                self.suppress_until = now_ms + SUPPRESS_MS;
            }
            self.entries.clear();
        }
        self.center = center;
        // (the line rate as it is, for how many hits make a steady carrier)
        if self.last_frame_ms > 0 {
            let dt = (now_ms - self.last_frame_ms) as f32 / 1000.0;
            if dt > 0.0 && dt < 1.0 {
                self.fps = self.fps * 0.95 + 0.05 / dt;
            }
        }
        self.last_frame_ms = now_ms;
        if hz_per_px > MAX_HZ_PER_PX {
            return;
        }
        for d in detect(db, first_hz, hz_per_px, &cfg.voice, floor, cfg.sideband) {
            let merge = if d.width_hz > VOICE_MAX_HZ { d.width_hz / 2.0 } else { 2000.0 };
            match self.entries.iter_mut().find(|e| (e.hz - d.hz).abs() < merge) {
                Some(e) => {
                    e.last_ms = now_ms;
                    e.hits.push(now_ms);
                    // (the widest it has been decides what it is)
                    e.width_hz = e.width_hz.max(d.width_hz);
                    if d.peak_db > e.peak_db {
                        e.peak_db = d.peak_db;
                        e.hz = d.hz;
                    }
                    if e.qrm && (VOICE_MIN_HZ..=VOICE_MAX_HZ).contains(&d.width_hz) {
                        e.voice_on_qrm_ms = now_ms;
                    }
                }
                None => self.entries.push(Entry {
                    hz: d.hz,
                    peak_db: d.peak_db,
                    usb: d.usb,
                    first_ms: now_ms,
                    last_ms: now_ms,
                    width_hz: d.width_hz,
                    qrm: false,
                    hits: vec![now_ms],
                    visible: false,
                    confirmed: false,
                    last_gap_ms: now_ms,
                    voice_on_qrm_ms: 0,
                }),
            }
        }
    }

    /// The markers now (after the lifetime's expiry), as the settings show them.
    pub fn markers(&mut self, now_ms: i64, cfg: &Config) -> Vec<Marker> {
        let life = cfg.lifetime_s as i64 * 1000;
        self.entries.retain(|e| now_ms - e.last_ms <= life);
        let gate = cfg.qrm_gate_s as i64 * 1000;
        // (70% of the lines over the gate)
        let hits_needed = (self.fps * gate as f32 / 1000.0 * 0.70).clamp(30.0, 500.0) as usize;
        for e in &mut self.entries {
            e.hits.retain(|&t| now_ms - t <= QRM_WINDOW_MS);
            let active = e.hits.iter().any(|&t| now_ms - t <= HIT_WINDOW_MS);
            let gap = e.hits.windows(2).any(|w| w[1] - w[0] > MAX_GAP_MS);
            if gap {
                e.last_gap_ms = now_ms;
            }
            let voice_width = (VOICE_MIN_HZ..=VOICE_MAX_HZ).contains(&e.width_hz);
            let qualified = if voice_width {
                now_ms - e.last_gap_ms >= VOICE_TO_QRM_MS
            } else {
                let hits = e.hits.iter().filter(|&&t| now_ms - t <= gate).count();
                now_ms - e.first_ms >= gate && now_ms - e.last_gap_ms >= gate && hits >= hits_needed
            };
            e.qrm = active && qualified && !gap;
            if e.visible && !active && now_ms - e.last_ms > HIDE_AFTER_MS {
                e.visible = false;
            }
            if !e.visible {
                if !voice_width {
                    if e.qrm {
                        e.visible = true;
                    }
                } else if active {
                    let need = if e.confirmed { 2000 } else { QUALIFY_MS };
                    let hits = e.hits.iter().filter(|&&t| now_ms - t <= need).count();
                    if now_ms - e.first_ms >= need
                        && (e.confirmed || hits >= QUALIFY_MIN_HITS)
                        && now_ms >= self.suppress_until
                    {
                        e.visible = true;
                        if !e.qrm {
                            e.confirmed = true;
                        }
                    }
                }
            }
        }
        let mut out = Vec::new();
        for e in self.entries.iter().filter(|e| e.visible) {
            let m = Marker {
                hz: (e.hz / 100.0).round() * 100.0,
                peak_db: e.peak_db,
                usb: e.usb,
                width_hz: e.width_hz,
                qrm: e.qrm,
                voice_on_qrm: false,
                last_ms: e.last_ms,
            };
            if (e.qrm && cfg.qrm) || (!e.qrm && cfg.signals) {
                out.push(m.clone());
            }
            if e.qrm && cfg.signals && now_ms - e.voice_on_qrm_ms < HIDE_AFTER_MS {
                out.push(Marker { qrm: false, voice_on_qrm: true, last_ms: e.voice_on_qrm_ms, ..m });
            }
        }
        out
    }
}

pub fn to_pb(view_id: u32, ms: &[Marker]) -> pb::SignalMarkers {
    pb::SignalMarkers {
        view_id,
        marks: ms
            .iter()
            .map(|m| pb::SignalMarker {
                hz: m.hz,
                peak_dbm: m.peak_db,
                usb: m.usb,
                width_hz: m.width_hz as f32,
                qrm: m.qrm,
                voice_on_qrm: m.voice_on_qrm,
                label: if m.qrm { format!("QRM{}", &s_label(m.peak_db)[1..]) } else { s_label(m.peak_db) },
            })
            .collect(),
    }
}

/// What a page needs to redraw: the markers' places, kinds and labels (not their times).
pub fn same(a: &[Marker], b: &[Marker]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.hz == y.hz
                && x.qrm == y.qrm
                && x.voice_on_qrm == y.voice_on_qrm
                && s_label(x.peak_db) == s_label(y.peak_db)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line 50 Hz a pixel from 14.150 MHz: a floor at −120 and signals given per Hz.
    fn line(sig: &dyn Fn(f64) -> f32) -> Vec<f32> {
        (0..2000).map(|j| sig(14_150_000.0 + j as f64 * 50.0).max(-120.0)).collect()
    }
    const F0: f64 = 14_150_000.0;

    fn voice(lo: f64, hi: f64, level: f32) -> impl Fn(f64) -> f32 {
        move |f| if f >= lo && f <= hi { level } else { -200.0 }
    }

    #[test]
    fn s_labels() {
        assert_eq!(
            [-127.0, -121.0, -100.0, -73.0, -72.5, -60.0].map(s_label),
            ["S0", "S1", "S5", "S9", "S9+1", "S9+13"]
        );
    }

    #[test]
    fn a_voice_signal_is_one_marker_at_its_kilohertz() {
        let l = line(&voice(14_200_300.0, 14_202_900.0, -90.0));
        let d = detect(&l, F0, 50.0, &[], -120.0, Some(true));
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].hz, 14_200_000.0);
        assert!(d[0].width_hz >= 2600.0 && d[0].width_hz <= 3500.0 && d[0].usb, "{d:?}");
        // LSB: the kHz above.
        // (voice loudest near its carrier: here the top)
        let l = line(&|f: f64| {
            if (14_197_100.0..=14_199_700.0).contains(&f) {
                (-100.0 + (f - 14_197_100.0) / 2600.0 * 15.0) as f32
            } else {
                -200.0
            }
        });
        let d = detect(&l, F0, 50.0, &[], -120.0, Some(false));
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].hz, 14_200_000.0);
        // Sideband from the energy: more in the lower half reads USB.
        let s = |f: f64| {
            if (14_200_300.0..14_201_000.0).contains(&f) {
                -80.0
            } else if (14_201_000.0..=14_202_900.0).contains(&f) {
                -95.0
            } else {
                -200.0
            }
        };
        assert!(detect(&line(&s), F0, 50.0, &[], -120.0, None)[0].usb);
    }

    #[test]
    fn carriers_wideband_weak_and_outside_phone() {
        // A carrier: at its peak, narrow.
        let d = detect(&line(&voice(14_180_000.0, 14_180_050.0, -80.0)), F0, 50.0, &[], -120.0, None);
        assert_eq!(d.len(), 1);
        assert!((d[0].hz - 14_180_000.0).abs() <= 50.0 && d[0].width_hz < VOICE_MIN_HZ, "{d:?}");
        // Wideband: one marker at the centre.
        let d = detect(&line(&voice(14_210_000.0, 14_225_000.0, -90.0)), F0, 50.0, &[], -120.0, None);
        assert_eq!(d.len(), 1);
        assert!(d[0].width_hz > VOICE_MAX_HZ && (d[0].hz - 14_217_500.0).abs() < 500.0, "{d:?}");
        // Under the reporting threshold (10 dB over a −120 floor).
        assert!(detect(&line(&voice(14_200_300.0, 14_202_900.0, -110.0)), F0, 50.0, &[], -120.0, None).is_empty());
        // Voice outside the phone segments: not reported; a carrier there is.
        let phone = [(14_150_000.0, 14_190_000.0)];
        assert!(detect(&line(&voice(14_200_300.0, 14_202_900.0, -90.0)), F0, 50.0, &phone, -120.0, None).is_empty());
        assert_eq!(detect(&line(&voice(14_195_000.0, 14_195_050.0, -80.0)), F0, 50.0, &phone, -120.0, None).len(), 1);
        // The floor from the line itself when none is given.
        assert_eq!(
            detect(&line(&voice(14_200_300.0, 14_202_900.0, -90.0)), F0, 50.0, &[], -1000.0, Some(true)).len(),
            1
        );
    }

    #[test]
    fn two_stations_in_one_region_are_split() {
        // Two USB stations 3 kHz apart with a valley between (the fill bridges them into one region).
        let s = |f: f64| {
            if (14_200_300.0..=14_202_500.0).contains(&f) {
                -85.0
            } else if (14_202_500.0..14_203_250.0).contains(&f) {
                -200.0
            } else if (14_203_250.0..=14_205_500.0).contains(&f) {
                -88.0
            } else {
                -200.0
            }
        };
        let d = detect(&line(&s), F0, 50.0, &[], -120.0, Some(true));
        assert_eq!(d.len(), 2, "{d:?}");
        assert_eq!((d[0].hz, d[1].hz), (14_200_000.0, 14_203_000.0));
    }

    #[test]
    fn sliding_maximum() {
        assert_eq!(sliding_max(&[1.0, 5.0, 2.0, 0.0, 0.0, 3.0], 1), vec![5.0, 5.0, 5.0, 2.0, 3.0, 3.0]);
        let v: Vec<f32> = (0..50).map(|i| ((i * 37) % 11) as f32).collect();
        let brute: Vec<f32> = (0..50)
            .map(|j: usize| v[j.saturating_sub(3)..(j + 4).min(50)].iter().cloned().fold(f32::MIN, f32::max))
            .collect();
        assert_eq!(sliding_max(&v, 3), brute);
    }

    fn cfg() -> Config {
        Config { signals: true, qrm: true, lifetime_s: 60, qrm_gate_s: 6, voice: vec![], sideband: Some(true) }
    }

    /// Lines 100 ms apart (10 a second) for `secs`, `sig` on while `on(t)`.
    fn feed(
        h: &mut History,
        t: &mut i64,
        secs: f64,
        sig: &dyn Fn(f64) -> f32,
        on: &dyn Fn(i64) -> bool,
    ) -> Vec<Marker> {
        let quiet = line(&|_| -200.0);
        let busy = line(sig);
        let c = cfg();
        let mut m = Vec::new();
        for _ in 0..(secs * 10.0) as usize {
            *t += 100;
            h.line(*t, if on(*t) { &busy } else { &quiet }, F0, 50.0, -120.0, &c);
            m = h.markers(*t, &c);
        }
        m
    }

    #[test]
    fn voice_shows_after_qualifying_and_goes_after_its_lifetime() {
        let mut h = History::new();
        let mut t = 1_000_000;
        let v = voice(14_200_300.0, 14_202_900.0, -90.0);
        // Speech: on for 0.7 s of every second.
        let speech = |t: i64| t % 1000 < 700;
        assert!(feed(&mut h, &mut t, 2.5, &v, &speech).is_empty(), "not before 3 s");
        let m = feed(&mut h, &mut t, 1.0, &v, &speech);
        assert_eq!(m.len(), 1);
        assert!(!m[0].qrm && m[0].hz == 14_200_000.0);
        assert_eq!(to_pb(4, &m).marks[0].label, "S7");
        // Gone quiet: still shown for 30 s (past signals), then hidden; forgotten after the lifetime.
        assert_eq!(feed(&mut h, &mut t, 25.0, &v, &|_| false).len(), 1);
        assert!(feed(&mut h, &mut t, 10.0, &v, &|_| false).is_empty());
        assert_eq!(h.entries.len(), 1);
        feed(&mut h, &mut t, 30.0, &v, &|_| false);
        assert!(h.entries.is_empty());
    }

    #[test]
    fn a_steady_carrier_becomes_qrm_after_the_gate() {
        let mut h = History::new();
        let mut t = 1_000_000;
        let c = voice(14_180_000.0, 14_180_050.0, -80.0);
        assert!(feed(&mut h, &mut t, 5.0, &c, &|_| true).is_empty());
        let m = feed(&mut h, &mut t, 2.0, &c, &|_| true);
        assert_eq!(m.len(), 1, "{m:?}");
        assert!(m[0].qrm);
        assert!(to_pb(1, &m).marks[0].label.starts_with("QRM"));
        // A carrier keyed on and off (a gap over 1 s): never QRM.
        let mut h = History::new();
        let m = feed(&mut h, &mut t, 20.0, &c, &|t| t % 4000 < 2500);
        assert!(m.is_empty(), "{m:?}");
        // QRM markers off: not shown.
        let mut h = History::new();
        let mut c2 = cfg();
        c2.qrm = false;
        let busy = line(&c);
        for _ in 0..80 {
            t += 100;
            h.line(t, &busy, F0, 50.0, -120.0, &c2);
        }
        assert!(h.markers(t, &c2).is_empty());
        assert!(h.markers(t, &cfg())[0].qrm);
    }

    #[test]
    fn a_band_change_clears_and_holds_off_coarse_lines_detect_nothing() {
        let mut h = History::new();
        let mut t = 1_000_000;
        let v = voice(14_200_300.0, 14_202_900.0, -90.0);
        assert_eq!(feed(&mut h, &mut t, 4.0, &v, &|_| true).len(), 1);
        let c = cfg();
        let other: Vec<f32> = line(&v);
        // The view on 7 MHz: cleared; a signal there not shown for 10 s.
        for _ in 0..80 {
            t += 100;
            h.line(t, &other, 7_100_000.0, 50.0, -120.0, &c);
        }
        assert!(h.markers(t, &c).is_empty());
        for _ in 0..40 {
            t += 100;
            h.line(t, &other, 7_100_000.0, 50.0, -120.0, &c);
        }
        assert_eq!(h.markers(t, &c).len(), 1);
        let mut h2 = History::new();
        for _ in 0..50 {
            t += 100;
            h2.line(t, &other, 7_100_000.0, 1000.0, -120.0, &c);
        }
        assert!(h2.entries.is_empty());
    }

    #[test]
    fn settings_from_the_page_are_limited() {
        let c = Config::from_pb(&pb::SignalMarks {
            signals: true,
            qrm: false,
            lifetime_s: 1000,
            qrm_gate_s: 1,
            voice: vec![pb::FreqRange { low_hz: 1.0, high_hz: 2.0 }, pb::FreqRange { low_hz: 5.0, high_hz: 3.0 }],
            sideband: 2,
        });
        assert_eq!(
            c,
            Config {
                signals: true,
                qrm: false,
                lifetime_s: 300,
                qrm_gate_s: 3,
                voice: vec![(1.0, 2.0)],
                sideband: Some(false)
            }
        );
        let d = Config::from_pb(&pb::SignalMarks::default());
        assert_eq!((d.lifetime_s, d.qrm_gate_s, d.sideband, d.on()), (60, 6, None, false));
        let a = Marker {
            hz: 1.0,
            peak_db: -90.0,
            usb: true,
            width_hz: 2000.0,
            qrm: false,
            voice_on_qrm: false,
            last_ms: 1,
        };
        assert!(same(std::slice::from_ref(&a), &[Marker { last_ms: 9, peak_db: -90.5, ..a.clone() }]));
        assert!(!same(std::slice::from_ref(&a), &[Marker { peak_db: -60.0, ..a.clone() }]));
    }
}
