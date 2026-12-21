//! The signals found, kept from one detection to the next: each detection is matched to the nearest signal already
//! known of its class (voice or steady), in frequency order, so which it joins never depends on the order anything is
//! kept in. A voice signal is confirmed once heard on and off for a while (`CONFIRM_LOOKS`); a steady one counts how long it
//! has held without a break. Signals unheard for `FORGET_MS` are forgotten (a page shows them for less, its own
//! lifetime).

use super::detect::{Detection, Kind, WINDOW_MS, round_dial};
use std::collections::VecDeque;

/// Unheard this long: forgotten (the longest lifetime a page may ask for).
pub const FORGET_MS: i64 = 300_000;
/// Matched within: a voice signal's dial, an AM or other carrier, a steady voice-width signal (wideband: half its width).
const VOICE_TOL_HZ: f64 = 400.0;
const CARRIER_TOL_HZ: f64 = 60.0;
const STEADY_TOL_HZ: f64 = 400.0;
/// Voice: a detection is a signal's when what they occupy overlaps by this share of the narrower; what a signal
/// occupies, from its last so many windows.
const VOICE_OVERLAP: f64 = 0.5;
const SPANS: usize = 5;
/// Two voice tracks on one sideband with dials this near, or what they last occupied overlapping as a detection must
/// to join a track: one station.
const MERGE_HZ: f64 = 300.0;

/// How much two tracks' last spans overlap, as a share of the narrower.
fn last_overlap(a: &Track, b: &Track) -> f64 {
    let (Some(&(al, ah)), Some(&(bl, bh))) = (a.spans.back(), b.spans.back()) else { return 0.0 };
    (ah.min(bh) - al.max(bl)).max(0.0) / (ah - al).min(bh - bl).max(1.0)
}
/// A steady signal this near a confirmed AM station's carrier is that carrier.
const AM_CARRIER_HZ: f64 = 200.0;
/// Voice (and AM) is confirmed, and shown, once heard in `CONFIRM_LOOKS` searches (a second apart) spread over
/// `CONFIRM_SPAN_MS` or more within the last `CONFIRM_WITHIN_MS`: on and off as a QSO is when only one side is heard,
/// but not a few seconds of something. Once confirmed it stays so until forgotten.
const CONFIRM_LOOKS: usize = 8;
const CONFIRM_SPAN_MS: i64 = 20_000;
const CONFIRM_WITHIN_MS: i64 = 120_000;
/// A signal's SNR and level: the best heard within this (a page's longest voice lifetime, as it shows it).
const BEST_OF_MS: i64 = 180_000;
/// A voice signal's dial: the median of its last few estimates.
const RAWS: usize = 9;

#[derive(Clone, Debug, PartialEq)]
pub struct Signal {
    pub id: u32,
    pub kind: Kind,
    /// Voice: its dial, rounded as operators set theirs (the kHz or the half kHz); AM and a carrier: the carrier to
    /// 10 Hz; others: the middle to 100 Hz.
    pub hz: f64,
    /// The estimate before rounding.
    pub raw_hz: f64,
    pub usb: bool,
    pub width_hz: f64,
    pub level_dbm: f32,
    pub snr_db: f32,
    pub first_ms: i64,
    pub last_ms: i64,
    /// Voice and AM: heard on and off for a while (`CONFIRM_LOOKS` over `CONFIRM_SPAN_MS`).
    pub confirmed: bool,
    /// Steady: how long it has held without a break (0: not holding now), and the longest it has.
    pub held_ms: i64,
    pub best_held_ms: i64,
}

#[derive(Clone, Debug)]
struct Track {
    sig: Signal,
    /// Where it is matched: voice, the middle of what it occupies; others, their frequency.
    at: f64,
    /// Voice: what it occupied in its last few windows, together (matched by overlap: the same whichever sideband a
    /// window took it for, and however much of its width, or which piece of it, was over the floor).
    lo: f64,
    hi: f64,
    spans: VecDeque<(f64, f64)>,
    /// Voice: its last dial estimates taken as upper and as lower sideband; others: their frequencies.
    raws: VecDeque<f64>,
    raws_lsb: VecDeque<f64>,
    usb_votes: i32,
    steady_since: Option<i64>,
    /// Its detections' SNR and level within `BEST_OF_MS` (when, SNR, level): it is shown at the best of them, so
    /// a look in a pause or a fade doesn't take it under a page's least SNR (nor move its S-meter reading) while it
    /// is still being heard.
    snrs: VecDeque<(i64, f32, f32)>,
    /// When it was heard, within `CONFIRM_WITHIN_MS` (till confirmed).
    looks: VecDeque<i64>,
}

impl Track {
    fn heard(&mut self, now: i64, snr_db: f32, level_dbm: f32) {
        self.snrs.push_back((now, snr_db, level_dbm));
        self.snrs.make_contiguous().sort_by_key(|s| s.0);
        while self.snrs.front().is_some_and(|s| now - s.0 > BEST_OF_MS) {
            self.snrs.pop_front();
        }
        self.sig.snr_db = self.snrs.iter().map(|s| s.1).fold(f32::MIN, f32::max);
        self.sig.level_dbm = self.snrs.iter().map(|s| s.2).fold(f32::MIN, f32::max);
    }

    fn looked(&mut self, now: i64) {
        if self.sig.confirmed {
            return;
        }
        self.looks.push_back(now);
        while self.looks.front().is_some_and(|&t| now - t > CONFIRM_WITHIN_MS) {
            self.looks.pop_front();
        }
        if self.looks.len() >= CONFIRM_LOOKS && now - self.looks[0] >= CONFIRM_SPAN_MS {
            self.sig.confirmed = true;
            self.looks.clear();
        }
    }
}

#[derive(Default)]
pub struct Tracker {
    tracks: Vec<Track>,
    next_id: u32,
}

/// What a detection may join: voice a voice track, AM an AM station's, the rest (carriers, steady and wideband
/// signals: one signal read differently from window to window) each other's. (An AM station read as voice in a window
/// makes a voice track of its own, which isn't shown inside the station: `signals`.)
fn voice_class(k: Kind) -> u8 {
    match k {
        Kind::Voice => 0,
        Kind::Am => 1,
        _ => 2,
    }
}

fn tolerance(d: &Detection) -> f64 {
    match d.kind {
        Kind::Voice => VOICE_TOL_HZ,
        Kind::Am | Kind::Carrier => CARRIER_TOL_HZ,
        Kind::Steady => STEADY_TOL_HZ,
        Kind::Wideband => ((d.hi_hz - d.lo_hz) / 2.0).max(STEADY_TOL_HZ),
    }
}

fn shown_hz(kind: Kind, raw: f64) -> f64 {
    match kind {
        Kind::Voice => round_dial(raw),
        Kind::Am | Kind::Carrier => (raw / 10.0).round() * 10.0,
        Kind::Steady | Kind::Wideband => (raw / 100.0).round() * 100.0,
    }
}

/// Where a detection is matched (`Track::at`).
fn place(d: &Detection) -> f64 {
    if d.kind == Kind::Voice { (d.lo_hz + d.hi_hz) / 2.0 } else { d.hz }
}

fn push(v: &mut VecDeque<f64>, x: f64) {
    v.push_back(x);
    if v.len() > RAWS {
        v.pop_front();
    }
}

fn median(v: &VecDeque<f64>) -> f64 {
    let mut s: Vec<f64> = v.iter().copied().collect();
    s.sort_by(|a, b| a.total_cmp(b));
    let n = s.len();
    if n % 2 == 1 { s[n / 2] } else { (s[n / 2 - 1] + s[n / 2]) / 2.0 }
}

impl Tracker {
    /// One detection's results at `now`, over `covered` (the ranges it looked at: a steady signal there not found
    /// again has broken).
    pub fn update(&mut self, now: i64, mut dets: Vec<Detection>, covered: &[(f64, f64)]) {
        dets.sort_by(|a, b| place(a).total_cmp(&place(b)).then(a.kind.cmp(&b.kind)));
        // Detections to tracks, best pairs first (voice: the most overlap; others: the nearest; then the nearer, the
        // older track, the lower frequency): the same answer whatever order they came in, and a track whose span
        // reaches a neighbour isn't taken by that neighbour before its own detection is looked at.
        let mut pairs: Vec<(f64, f64, u32, usize, usize)> = Vec::new();
        for (di, d) in dets.iter().enumerate() {
            let tol = tolerance(d);
            for (ti, t) in self.tracks.iter().enumerate() {
                if voice_class(t.sig.kind) != voice_class(d.kind) {
                    continue;
                }
                let dist = (t.at - place(d)).abs();
                if d.kind == Kind::Voice && t.sig.kind == Kind::Voice {
                    let ov = (t.hi.min(d.hi_hz) - t.lo.max(d.lo_hz)).max(0.0);
                    let narrower = (t.hi - t.lo).min(d.hi_hz - d.lo_hz).max(1.0);
                    if ov / narrower >= VOICE_OVERLAP {
                        pairs.push((-(ov / narrower), dist, t.sig.id, di, ti));
                    }
                } else if dist <= tol {
                    pairs.push((0.0, dist, t.sig.id, di, ti));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)).then(a.3.cmp(&b.3)));
        let mut of_det: Vec<Option<usize>> = vec![None; dets.len()];
        let mut taken = vec![false; self.tracks.len()];
        for &(_, _, _, di, ti) in &pairs {
            if of_det[di].is_none() && !taken[ti] {
                of_det[di] = Some(ti);
                taken[ti] = true;
            }
        }
        let mut matched = vec![false; self.tracks.len()];
        for (di, d) in dets.into_iter().enumerate() {
            let best = of_det[di];
            match best {
                Some(i) => {
                    matched[i] = true;
                    let t = &mut self.tracks[i];
                    t.sig.kind = d.kind;
                    t.at = place(&d);
                    t.spans.push_back((d.lo_hz, d.hi_hz));
                    if t.spans.len() > SPANS {
                        t.spans.pop_front();
                    }
                    t.lo = t.spans.iter().map(|s| s.0).fold(f64::INFINITY, f64::min);
                    t.hi = t.spans.iter().map(|s| s.1).fold(f64::NEG_INFINITY, f64::max);
                    if d.kind == Kind::Voice {
                        push(if d.usb { &mut t.raws } else { &mut t.raws_lsb }, d.hz);
                        t.usb_votes =
                            (t.usb_votes + if d.usb { 1 } else { -1 } * if d.tilt_sure { 2 } else { 1 }).clamp(-6, 6);
                        t.sig.usb = if t.usb_votes == 0 { d.usb } else { t.usb_votes > 0 };
                    } else {
                        push(&mut t.raws, d.hz);
                    }
                    // (the dial as the sideband voted for has it; none yet that way: as this window had it)
                    let raws = if t.sig.usb || d.kind != Kind::Voice { &t.raws } else { &t.raws_lsb };
                    t.sig.raw_hz = if raws.is_empty() { d.hz } else { median(raws) };
                    t.sig.hz = shown_hz(t.sig.kind, t.sig.raw_hz);
                    t.sig.width_hz = d.hi_hz - d.lo_hz;
                    t.heard(now, d.snr_db, d.level_dbm);
                    if d.kind.is_voice() {
                        t.looked(now);
                    }
                    t.sig.last_ms = now;
                    if d.steady {
                        t.steady_since.get_or_insert(now);
                    } else {
                        t.steady_since = None;
                    }
                }
                // (a piece of a voice signal already found in this window: part of it, not another)
                None if d.kind == Kind::Voice
                    && self.tracks.iter().zip(&matched).any(|(t, &m)| {
                        m && t.sig.kind == Kind::Voice && {
                            let ov = (t.hi.min(d.hi_hz) - t.lo.max(d.lo_hz)).max(0.0);
                            ov / (t.hi - t.lo).min(d.hi_hz - d.lo_hz).max(1.0) >= VOICE_OVERLAP
                        }
                    }) => {}
                None => {
                    self.next_id = self.next_id.wrapping_add(1).max(1);
                    matched.push(true);
                    self.tracks.push(Track {
                        sig: Signal {
                            id: self.next_id,
                            kind: d.kind,
                            hz: shown_hz(d.kind, d.hz),
                            raw_hz: d.hz,
                            usb: d.usb,
                            width_hz: d.hi_hz - d.lo_hz,
                            level_dbm: d.level_dbm,
                            snr_db: d.snr_db,
                            first_ms: now,
                            last_ms: now,
                            confirmed: false,
                            held_ms: 0,
                            best_held_ms: 0,
                        },
                        at: place(&d),
                        lo: d.lo_hz,
                        hi: d.hi_hz,
                        spans: VecDeque::from([(d.lo_hz, d.hi_hz)]),
                        raws: if d.usb || d.kind != Kind::Voice { VecDeque::from([d.hz]) } else { VecDeque::new() },
                        raws_lsb: if d.usb || d.kind != Kind::Voice { VecDeque::new() } else { VecDeque::from([d.hz]) },
                        usb_votes: if d.usb { 1 } else { -1 } * if d.tilt_sure { 2 } else { 1 },
                        steady_since: d.steady.then_some(now),
                        snrs: VecDeque::from([(now, d.snr_db, d.level_dbm)]),
                        looks: if d.kind.is_voice() { VecDeque::from([now]) } else { VecDeque::new() },
                    });
                }
            }
        }
        for (t, m) in self.tracks.iter_mut().zip(&matched) {
            // (looked at and not found: a steady signal's run is broken)
            if !m && covered.iter().any(|&(a, b)| (a..=b).contains(&t.at)) {
                t.steady_since = None;
            }
            t.sig.held_ms = t.steady_since.map_or(0, |s| now - s + WINDOW_MS);
            t.sig.best_held_ms = t.sig.best_held_ms.max(t.sig.held_ms);
        }
        self.tracks.retain(|t| now - t.sig.last_ms <= FORGET_MS);
        self.merge();
    }

    /// Two voice tracks on one station (one began on a piece of it, or on it and a neighbour together): one, the
    /// older, with both's history.
    fn merge(&mut self) {
        let mut i = 0;
        while i < self.tracks.len() {
            let a = &self.tracks[i];
            let dup = (0..self.tracks.len()).find(|&j| {
                let b = &self.tracks[j];
                j != i
                    && a.sig.kind == Kind::Voice
                    && b.sig.kind == Kind::Voice
                    && a.sig.usb == b.sig.usb
                    && ((a.sig.raw_hz - b.sig.raw_hz).abs() <= MERGE_HZ || last_overlap(a, b) >= VOICE_OVERLAP)
                    && (a.sig.first_ms, a.sig.id) < (b.sig.first_ms, b.sig.id)
            });
            match dup {
                Some(j) => {
                    let b = self.tracks.remove(j);
                    let i = if j < i { i - 1 } else { i };
                    let a = &mut self.tracks[i];
                    for r in b.raws {
                        push(&mut a.raws, r);
                    }
                    for r in b.raws_lsb {
                        push(&mut a.raws_lsb, r);
                    }
                    a.sig.confirmed |= b.sig.confirmed;
                    if !a.sig.confirmed {
                        let mut l: Vec<i64> = a.looks.drain(..).chain(b.looks).collect();
                        l.sort();
                        l.dedup();
                        for t in l {
                            a.looked(t);
                        }
                    }
                    if b.sig.last_ms > a.sig.last_ms {
                        (a.sig.last_ms, a.sig.width_hz) = (b.sig.last_ms, b.sig.width_hz);
                        (a.at, a.lo, a.hi, a.spans) = (b.at, b.lo, b.hi, b.spans);
                    }
                    let latest = a.sig.last_ms;
                    for (at, snr, level) in b.snrs {
                        a.heard(at.min(latest), snr, level);
                    }
                    let raws = if a.sig.usb { &a.raws } else { &a.raws_lsb };
                    if !raws.is_empty() {
                        a.sig.raw_hz = median(raws);
                        a.sig.hz = shown_hz(a.sig.kind, a.sig.raw_hz);
                    }
                }
                None => i += 1,
            }
        }
    }

    /// What to show: voice confirmed, steady signals that have held at some time (`held_ms` 0 once broken: a page
    /// keeps a marker for its lifetime after it was last heard, as for voice).
    pub fn signals(&self) -> Vec<Signal> {
        // (an AM station's carrier is the station, not QRM: a steady signal on one isn't shown)
        let am: Vec<f64> =
            self.tracks.iter().filter(|t| t.sig.kind == Kind::Am && t.sig.confirmed).map(|t| t.sig.raw_hz).collect();
        // (nor is single sideband voice inside an AM station's span: a sideband of it, read alone before the station
        // was found whole)
        let am_spans: Vec<(f64, f64)> = self
            .tracks
            .iter()
            .filter(|t| t.sig.kind == Kind::Am && t.sig.confirmed)
            .map(|t| (t.sig.raw_hz - t.sig.width_hz / 2.0, t.sig.raw_hz + t.sig.width_hz / 2.0))
            .collect();
        let mut v: Vec<Signal> = self
            .tracks
            .iter()
            .filter(|t| {
                if t.sig.kind == Kind::Voice {
                    t.sig.confirmed && !am_spans.iter().any(|&(a, b)| (a..=b).contains(&t.sig.raw_hz))
                } else if t.sig.kind == Kind::Am {
                    t.sig.confirmed
                } else {
                    t.sig.best_held_ms > 0 && !am.iter().any(|&c| (t.at - c).abs() <= AM_CARRIER_HZ)
                }
            })
            .map(|t| t.sig.clone())
            .collect();
        v.sort_by(|a, b| a.hz.total_cmp(&b.hz).then(a.id.cmp(&b.id)));
        v
    }

    /// Forget everything (another radio, a restart).
    pub fn clear(&mut self) {
        self.tracks.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(hz: f64, usb: bool) -> Detection {
        let (lo, hi) = if usb { (hz + 200.0, hz + 2900.0) } else { (hz - 2900.0, hz - 200.0) };
        Detection {
            kind: Kind::Voice,
            hz,
            usb,
            tilt_sure: true,
            lo_hz: lo,
            hi_hz: hi,
            level_dbm: -90.0,
            snr_db: 20.0,
            steady: false,
        }
    }

    fn carrier(hz: f64, steady: bool) -> Detection {
        Detection {
            kind: Kind::Carrier,
            hz,
            usb: true,
            tilt_sure: false,
            lo_hz: hz - 50.0,
            hi_hz: hz + 50.0,
            level_dbm: -80.0,
            snr_db: 30.0,
            steady,
        }
    }

    const COVER: [(f64, f64); 1] = [(14_100_000.0, 14_400_000.0)];

    /// The same detections each second from `from` for 21 s: heard long enough to be confirmed. The time after.
    fn heard(t: &mut Tracker, from: i64, dets: Vec<Detection>) -> i64 {
        for k in 0..=20 {
            t.update(from + 1000 * k, dets.clone(), &COVER);
        }
        from + 20_000
    }

    #[test]
    fn voice_is_confirmed_once_heard_on_and_off_for_a_while() {
        // (a few seconds of it, however often: not yet)
        let mut t = Tracker::default();
        for ms in (1000..=15_000).step_by(1000) {
            t.update(ms, vec![voice(14_200_000.0 + if ms % 2000 == 0 { 50.0 } else { -50.0 }, true)], &COVER);
            assert!(t.signals().is_empty(), "{ms}");
        }
        // (heard over 20 s, but only 7 times: not yet; the 8th: confirmed)
        let mut t = Tracker::default();
        for ms in [0, 3000, 6000, 9000, 12_000, 15_000, 20_000] {
            t.update(ms, vec![voice(14_200_000.0, true)], &COVER);
        }
        assert!(t.signals().is_empty());
        // (on and off, as one side of a QSO: heard, then not for half a minute, then again)
        t.update(50_000, vec![voice(14_200_000.0, true)], &COVER);
        let s = t.signals();
        assert_eq!(s.len(), 1);
        assert!(s[0].confirmed && s[0].hz == 14_200_000.0 && s[0].usb);
        // Confirmed it stays, unheard, kept (a page's lifetime decides), until forgotten.
        t.update(50_000 + FORGET_MS, vec![], &COVER);
        assert_eq!(t.signals().len(), 1);
        t.update(50_001 + FORGET_MS, vec![], &COVER);
        assert!(t.signals().is_empty());
        // (looks older than two minutes don't count)
        let mut t = Tracker::default();
        for ms in [0, 1000, 2000, 3000, 4000, 5000, 6000, 130_000] {
            t.update(ms, vec![voice(14_200_000.0, true)], &COVER);
        }
        assert!(t.signals().is_empty());
    }

    #[test]
    fn a_detection_joins_the_nearest_whatever_the_order_kept() {
        // Two stations 3 kHz apart; a detection overlapping both, more of the upper, joins the upper (and the lower
        // its own), whichever order they were found in.
        for order in [[14_200_000.0, 14_203_000.0], [14_203_000.0, 14_200_000.0]] {
            let mut t = Tracker::default();
            t.update(0, order.iter().map(|&f| voice(f, true)).collect(), &COVER);
            let mut between = voice(14_202_400.0, true);
            (between.lo_hz, between.hi_hz) = (14_202_600.0, 14_205_000.0);
            heard(&mut t, 1000, vec![between, voice(14_199_990.0, true)]);
            let s = t.signals();
            assert_eq!(s.len(), 2, "{s:?}");
            let upper = s.iter().find(|x| x.raw_hz > 14_201_000.0).unwrap();
            assert!(upper.confirmed && (upper.raw_hz - 14_202_400.0).abs() < 1.0, "{s:?}");
        }
        // Tracks matched in id order on a tie: the same result from the same history, always.
    }

    #[test]
    fn alternating_overs_on_one_dial_are_one_signal() {
        let mut t = Tracker::default();
        let mut ms = 0;
        for over in 0..6 {
            // (each station's own estimate a little off the dial; the sideband told each time)
            let hz = if over % 2 == 0 { 7_150_080.0 } else { 7_149_930.0 };
            for _ in 0..8 {
                ms += 1000;
                t.update(ms, vec![voice(hz, false)], &[(7_100_000.0, 7_200_000.0)]);
            }
        }
        let s = t.signals();
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].hz, 7_150_000.0);
        assert!(!s[0].usb);
    }

    #[test]
    fn a_station_on_the_half_kilohertz_stays_there() {
        let mut t = Tracker::default();
        for (i, j) in [30.0, -40.0, 60.0, -20.0, 10.0, -70.0].iter().cycle().take(12).enumerate() {
            t.update(1000 * (i as i64 + 1) * 2, vec![voice(14_250_500.0 + j, true)], &COVER);
        }
        assert_eq!(t.signals()[0].hz, 14_250_500.0);
    }

    #[test]
    fn steady_signals_count_their_hold_and_break() {
        let mut t = Tracker::default();
        t.update(1000, vec![carrier(14_180_000.0, true)], &COVER);
        assert_eq!(t.signals()[0].held_ms, WINDOW_MS);
        t.update(3000, vec![carrier(14_180_010.0, true)], &COVER);
        assert_eq!(t.signals()[0].held_ms, 2000 + WINDOW_MS);
        // Found but not steady: broken (still shown: it held; a page's lifetime applies).
        t.update(4000, vec![carrier(14_180_000.0, false)], &COVER);
        assert_eq!((t.signals()[0].held_ms, t.signals()[0].best_held_ms), (0, 2000 + WINDOW_MS));
        t.update(5000, vec![carrier(14_180_000.0, true)], &COVER);
        assert_eq!(t.signals()[0].held_ms, WINDOW_MS);
        // Not found where it was looked for: broken. Outside what was looked at: unchanged.
        t.update(6000, vec![], &[(14_190_000.0, 14_300_000.0)]);
        assert_eq!(t.signals()[0].held_ms, 1000 + WINDOW_MS);
        t.update(7000, vec![], &COVER);
        assert_eq!(t.signals()[0].held_ms, 0);
        // One never steady: never shown.
        t.update(8000, vec![carrier(14_250_000.0, false)], &COVER);
        assert_eq!(t.signals().len(), 1);
    }

    #[test]
    fn a_window_taking_the_other_sideband_doesnt_make_a_second_signal() {
        let mut t = Tracker::default();
        // USB at 14.200 occupies 14.2002..14.2029; one window reads it as LSB (its dial then at the top edge).
        let mut lsb = voice(14_203_100.0, false);
        lsb.tilt_sure = false;
        for k in 0..25 {
            let d =
                if k % 3 == 1 { lsb.clone() } else { voice(14_200_000.0 + if k % 2 == 0 { 0.0 } else { 50.0 }, true) };
            t.update(1000 * k, vec![d], &COVER);
        }
        let s = t.signals();
        assert_eq!(s.len(), 1, "{s:?}");
        assert!(s[0].usb && s[0].hz == 14_200_000.0, "{s:?}");
    }

    #[test]
    fn a_window_seeing_less_of_a_voice_is_still_that_voice() {
        let mut t = Tracker::default();
        t.update(0, vec![voice(14_200_000.0, true)], &COVER);
        // (only its top kilohertz over the floor this time: a different middle, its own edge-based dial way off)
        let mut part = voice(14_201_600.0, true);
        part.lo_hz = 14_201_800.0;
        t.update(1000, vec![part], &COVER);
        heard(&mut t, 2000, vec![voice(14_200_000.0, true)]);
        let s = t.signals();
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].hz, 14_200_000.0);
    }

    #[test]
    fn a_voice_split_in_one_window_is_still_one() {
        let mut t = Tracker::default();
        let mut top = voice(14_201_700.0, true);
        (top.lo_hz, top.hi_hz) = (14_201_900.0, 14_202_900.0);
        t.update(0, vec![voice(14_200_000.0, true), top.clone()], &COVER);
        heard(&mut t, 1000, vec![voice(14_200_000.0, true), top]);
        assert_eq!(t.signals().len(), 1, "{:?}", t.signals());
    }

    #[test]
    fn a_weak_look_in_a_pause_keeps_the_best_snr_and_level() {
        let mut t = Tracker::default();
        let end = heard(&mut t, 0, vec![voice(14_200_000.0, true)]);
        let (snr, level) = (t.signals()[0].snr_db, t.signals()[0].level_dbm);
        let mut weak = voice(14_200_000.0, true);
        (weak.snr_db, weak.level_dbm) = (4.0, -120.0);
        // (weak for the next three minutes: its best still within them)
        for k in (1..=160).step_by(10) {
            t.update(end + 1000 * k, vec![weak.clone()], &COVER);
            assert_eq!((t.signals()[0].snr_db, t.signals()[0].level_dbm), (snr, level), "{k}");
        }
        // (weak for over three minutes: weak)
        t.update(end + 181_000, vec![weak.clone()], &COVER);
        assert_eq!((t.signals()[0].snr_db, t.signals()[0].level_dbm), (4.0, -120.0));
    }

    #[test]
    fn two_tracks_on_one_station_become_one() {
        // (begun apart in one window: one on a piece of it, its edge-based dial 700 Hz off, overlapping it)
        let mut t = Tracker::default();
        let mut piece = voice(14_200_700.0, true);
        piece.lo_hz = 14_201_900.0;
        t.update(0, vec![voice(14_200_000.0, true), piece], &COVER);
        assert_eq!(t.tracks.len(), 1);
        assert_eq!(t.tracks[0].sig.hz, 14_200_000.0);
        // (two stations side by side stay two)
        let mut t = Tracker::default();
        t.update(0, vec![voice(14_200_000.0, true), voice(14_203_000.0, true)], &COVER);
        heard(&mut t, 1000, vec![voice(14_200_000.0, true), voice(14_203_000.0, true)]);
        assert_eq!(t.signals().len(), 2);
    }

    #[test]
    fn a_sideband_inside_an_am_station_is_not_shown_as_voice() {
        let mut t = Tracker::default();
        let mut am = voice(3_995_000.0, true);
        (am.kind, am.lo_hz, am.hi_hz) = (Kind::Am, 3_991_000.0, 3_999_000.0);
        t.update(0, vec![voice(3_993_000.0, false), am.clone(), voice(3_985_000.0, false)], &COVER);
        heard(&mut t, 1000, vec![am, voice(3_985_000.0, false)]);
        let s = t.signals();
        // (a voice outside it still is)
        assert_eq!(
            s.iter().map(|x| (x.kind, x.hz)).collect::<Vec<_>>(),
            [(Kind::Voice, 3_985_000.0), (Kind::Am, 3_995_000.0)],
            "{s:?}"
        );
    }

    #[test]
    fn an_am_station_read_as_voice_in_a_window_stays_one_station() {
        let mut t = Tracker::default();
        let mut am = voice(7_340_000.0, true);
        (am.kind, am.lo_hz, am.hi_hz) = (Kind::Am, 7_336_000.0, 7_344_000.0);
        t.update(0, vec![am.clone()], &COVER);
        // (its upper sideband alone, read as USB voice with the dial on the carrier, beside the AM read)
        let mut usb = voice(7_340_000.0, true);
        usb.lo_hz = 7_340_100.0;
        t.update(1000, vec![usb, am.clone()], &COVER);
        heard(&mut t, 2000, vec![am]);
        let s = t.signals();
        assert_eq!(s.iter().map(|x| x.kind).collect::<Vec<_>>(), [Kind::Am], "{s:?}");
    }

    #[test]
    fn voice_and_carriers_are_kept_apart() {
        let mut t = Tracker::default();
        t.update(0, vec![voice(14_200_000.0, true), carrier(14_200_100.0, true)], &COVER);
        heard(&mut t, 1000, vec![voice(14_200_000.0, true), carrier(14_200_100.0, true)]);
        let s = t.signals();
        assert_eq!(s.len(), 2);
        assert!(s.iter().any(|x| x.kind == Kind::Voice) && s.iter().any(|x| x.kind == Kind::Carrier));
    }

    #[test]
    fn ids_stay_with_their_signals() {
        let mut t = Tracker::default();
        t.update(0, vec![voice(14_200_000.0, true), voice(14_210_000.0, true)], &COVER);
        heard(&mut t, 1000, vec![voice(14_200_000.0, true), voice(14_210_000.0, true)]);
        let ids: Vec<u32> = t.signals().iter().map(|s| s.id).collect();
        t.update(29_000, vec![voice(14_210_050.0, true), voice(14_200_050.0, true)], &COVER);
        assert_eq!(t.signals().iter().map(|s| s.id).collect::<Vec<_>>(), ids);
    }
}
