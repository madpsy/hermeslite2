//! The antenna tuner a radio has (Radios → Antenna tuner), and how a generic one's tune is judged.
//!
//! A generic tuner is one the radio can't talk to: it starts when it senses RF and stops when it has a match (most
//! automatic tuners do this). The carrier goes out at the tune level and every SWR reading is watched: once it has held
//! steady for `STEADY` at or under the radio's maximum SWR the tuner has found its match, and the carrier stops there.
//! Steady over the maximum, the tuner may still be at work, so the carrier stays on; by the radio's longest time the
//! tune is given up.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The antenna tuner a radio has (`[radio.tx] atu`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum AtuKind {
    /// None: no ATU button.
    #[serde(rename = "none")]
    None,
    /// The I/O board's tuner; with no I/O board fitted, an AH-4 on the radio's ATU port (the gateware's handshake).
    #[serde(rename = "ioboard")]
    IoBoard,
    /// One that tunes when it senses RF: the tune carrier until the SWR holds steady.
    #[default]
    #[serde(rename = "generic")]
    Generic,
}

impl AtuKind {
    pub fn key(self) -> &'static str {
        match self {
            AtuKind::None => "none",
            AtuKind::IoBoard => "ioboard",
            AtuKind::Generic => "generic",
        }
    }

    pub fn parse(s: &str) -> Option<AtuKind> {
        [AtuKind::None, AtuKind::IoBoard, AtuKind::Generic].into_iter().find(|k| k.key() == s)
    }
}

/// Tuning by itself when the band changes (`[radio.tx] atu_auto`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum AtuAuto {
    /// Only when asked (the ATU button).
    #[default]
    #[serde(rename = "none")]
    None,
    /// A tune of its own once the transmit frequency has been on a new band for `SETTLE` (a page open).
    #[serde(rename = "instant")]
    Instant,
    /// Before the first transmission on a new band, whatever it is (PTT, the key, a decoder's, a program's): the
    /// transmission waits for the tune, a timed one's slot late or lost.
    #[serde(rename = "preptt")]
    PrePtt,
}

impl AtuAuto {
    pub fn key(self) -> &'static str {
        match self {
            AtuAuto::None => "none",
            AtuAuto::Instant => "instant",
            AtuAuto::PrePtt => "preptt",
        }
    }

    pub fn parse(s: &str) -> Option<AtuAuto> {
        [AtuAuto::None, AtuAuto::Instant, AtuAuto::PrePtt].into_iter().find(|k| k.key() == s)
    }
}

/// An amplifier after the radio, while the antenna tuner tunes (`[radio.tx] amp_tune`): the operator's choice, as they
/// know their tuner and amplifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum AmpTune {
    /// Bypassed (its key held off, in standby over a link), the radio alone at its full power: what a tuner wants.
    #[default]
    #[serde(rename = "bypass")]
    Bypass,
    /// Bypassed, at the tune level.
    #[serde(rename = "bypass_level")]
    BypassLevel,
    /// Through it, at the tune level (a tuner made for its power).
    #[serde(rename = "through")]
    Through,
}

impl AmpTune {
    pub fn key(self) -> &'static str {
        match self {
            AmpTune::Bypass => "bypass",
            AmpTune::BypassLevel => "bypass_level",
            AmpTune::Through => "through",
        }
    }

    pub fn parse(s: &str) -> Option<AmpTune> {
        [AmpTune::Bypass, AmpTune::BypassLevel, AmpTune::Through].into_iter().find(|k| k.key() == s)
    }
}

/// How long the transmit frequency must stay on a new band before an instant tune (clicking through bands tunes none).
pub const SETTLE: Duration = Duration::from_secs(1);

/// A page's first frequencies (a default, then its own) come within this of the first: the band in hand after it is
/// taken to be the tuner's until a transmission says otherwise, so the first band change after a restart tunes too.
pub const OPENING: Duration = Duration::from_secs(3);

/// An instant tune that can't start yet (an amplifier still moving to the band, the transmitter busy): tried again
/// this often, for at most this long after it fell due.
pub const AUTO_RETRY: Duration = Duration::from_millis(250);
pub const AUTO_WAIT: Duration = Duration::from_secs(5);

/// How long the SWR must hold steady.
pub const STEADY: Duration = Duration::from_secs(2);
/// Readings this soon after the carrier starts are ignored (the PA keying, the meter settling).
pub const SKIP: Duration = Duration::from_millis(300);
/// The longest time's range and default, s.
pub const MAX_S: (f32, f32) = (3.0, 60.0);
pub const DEFAULT_MAX_S: f32 = 6.0;
/// The maximum SWR's range and default.
pub const MAX_SWR: (f32, f32) = (1.1, 10.0);
pub const DEFAULT_MAX_SWR: f32 = 1.3;
/// An SWR at or over this is shown as infinite (an open or a short; as the page shows it).
pub const INFINITE: f32 = 100.0;
/// Readings in the median that steadies the meter against a single odd one.
const MEDIAN_OF: usize = 5;

/// Steady: the SWR within 0.15, or 10 % when it's higher, from the lowest to the highest reading.
pub fn steady(lo: f32, hi: f32) -> bool {
    hi - lo <= (0.1 * lo).max(0.15)
}

/// An SWR as the ATU's result shows it.
pub fn swr_text(s: f32) -> String {
    if s >= INFINITE { "∞:1".into() } else { format!("{s:.1}:1") }
}

/// How a generic tune came out.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Steady for `STEADY` at or under the maximum SWR: at this SWR (the last reading's), this long after the carrier
    /// started.
    Settled { swr: f32, after: Duration },
    /// No match by the longest time: the last SWR read (None: no forward power to read one by), and whether it was
    /// steady there (over the maximum) or still changing.
    Unsettled { last: Option<f32>, steady: bool },
}

/// A generic tune's readings.
#[derive(Clone, Debug)]
pub struct Settle {
    start: Instant,
    recent: VecDeque<f32>,
    /// The current steady run: since when, its lowest and highest.
    run: Option<(Instant, f32, f32)>,
    last: Option<(Instant, f32)>,
}

impl Settle {
    pub fn new(start: Instant) -> Settle {
        Settle { start, recent: VecDeque::new(), run: None, last: None }
    }

    /// A reading: the SWR, or None with too little forward power to read one (that's never steady).
    pub fn push(&mut self, t: Instant, swr: Option<f32>) {
        if t < self.start + SKIP {
            return;
        }
        let Some(s) = swr.filter(|s| s.is_finite()) else {
            self.recent.clear();
            self.run = None;
            return;
        };
        self.recent.push_back(s.min(INFINITE));
        if self.recent.len() > MEDIAN_OF {
            self.recent.pop_front();
        }
        let mut v: Vec<f32> = self.recent.iter().copied().collect();
        v.sort_by(f32::total_cmp);
        let s = v[v.len() / 2];
        self.last = Some((t, s));
        self.run = match self.run {
            Some((since, lo, hi)) if steady(lo.min(s), hi.max(s)) => Some((since, lo.min(s), hi.max(s))),
            _ => Some((t, s, s)),
        };
    }

    /// The last SWR read (the median's), if there's forward power now.
    pub fn last(&self) -> Option<f32> {
        self.run.and(self.last).map(|l| l.1)
    }

    /// Settled (steady for `STEADY` by the last reading, at or under `limit`), given up (`max` since the start), or not
    /// yet (None).
    pub fn outcome(&self, now: Instant, max: Duration, limit: f32) -> Option<Outcome> {
        let steady =
            matches!((self.run, self.last), (Some((since, ..)), Some((t, _))) if t.duration_since(since) >= STEADY);
        if let Some((t, s)) = self.last.filter(|&(_, s)| steady && s <= limit) {
            return Some(Outcome::Settled { swr: s, after: t.duration_since(self.start) });
        }
        (now.duration_since(self.start) >= max)
            .then(|| Outcome::Unsettled { last: self.run.and(self.last).map(|l| l.1), steady })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Readings every 10 ms from 0 to `secs` s, `f` giving each one's SWR from its time; the outcome at each step.
    fn run(secs: f32, max: f32, f: impl Fn(f32) -> Option<f32>) -> Option<(f32, Outcome)> {
        run_to(secs, max, DEFAULT_MAX_SWR, f)
    }

    fn run_to(secs: f32, max: f32, limit: f32, f: impl Fn(f32) -> Option<f32>) -> Option<(f32, Outcome)> {
        let t0 = Instant::now();
        let mut s = Settle::new(t0);
        for i in 0..=(secs * 100.0) as u32 {
            let x = i as f32 / 100.0;
            let t = t0 + Duration::from_secs_f32(x);
            s.push(t, f(x));
            if let Some(o) = s.outcome(t, Duration::from_secs_f32(max), limit) {
                return Some((x, o));
            }
        }
        None
    }

    #[test]
    fn steadiness() {
        assert!(steady(1.0, 1.15) && !steady(1.0, 1.16));
        assert!(steady(3.0, 3.3) && !steady(3.0, 3.31));
        assert!(steady(INFINITE, INFINITE));
        assert_eq!((swr_text(1.234), swr_text(150.0)), ("1.2:1".to_string(), "∞:1".to_string()));
        for k in [AtuKind::None, AtuKind::IoBoard, AtuKind::Generic] {
            assert_eq!(AtuKind::parse(k.key()), Some(k));
        }
        assert_eq!((AtuKind::parse("ah4"), AtuKind::default()), (None, AtuKind::Generic));
        for k in [AtuAuto::None, AtuAuto::Instant, AtuAuto::PrePtt] {
            assert_eq!(AtuAuto::parse(k.key()), Some(k));
        }
        assert_eq!((AtuAuto::parse("pre-ptt"), AtuAuto::default()), (None, AtuAuto::None));
    }

    #[test]
    fn a_tuner_that_finds_a_match_stops_two_seconds_after_it_settles() {
        // Searching for 1.5 s (the SWR jumping between 1.5 and 6 as relays switch), then 1.25 with the meter's jitter.
        let (at, o) = run(10.0, 6.0, |x| {
            Some(if x < 1.5 {
                if (x * 20.0) as u32 % 2 == 0 { 6.0 } else { 1.5 }
            } else {
                1.25 + 0.03 * (x * 37.0).sin()
            })
        })
        .unwrap();
        let Outcome::Settled { swr, after } = o else { panic!("{o:?}") };
        assert!((3.5..3.6).contains(&at), "{at}");
        assert!((swr - 1.25).abs() < 0.04 && (after.as_secs_f32() - at).abs() < 0.01, "{swr} {after:?}");
    }

    #[test]
    fn steady_from_the_start_takes_the_skip_and_two_seconds() {
        let (at, o) = run(10.0, 6.0, |_| Some(1.1)).unwrap();
        assert!((2.29..2.32).contains(&at), "{at}");
        assert!(matches!(o, Outcome::Settled { swr, .. } if swr == 1.1));
    }

    #[test]
    fn a_reading_the_median_rejects_doesnt_restart_it() {
        // One wild reading every half second: the median of five passes over it.
        let (at, _) = run(10.0, 6.0, |x| Some(if (x * 100.0) as u32 % 50 == 0 { 9.0 } else { 1.3 })).unwrap();
        assert!(at < 2.4, "{at}");
    }

    #[test]
    fn never_steady_for_two_seconds_gives_up_at_the_longest_time() {
        // Settles for 1.5 s at a time, between searches.
        let (at, o) = run(10.0, 6.0, |x| {
            Some(if x % 2.0 < 0.5 { 2.0 + 3.0 * (x * 30.0).sin().abs() } else { 1.2 + (x / 2.0).floor() * 0.4 })
        })
        .unwrap();
        assert!((5.99..6.02).contains(&at), "{at}");
        assert!(matches!(o, Outcome::Unsettled { last: Some(_), steady: false }), "{o:?}");
    }

    #[test]
    fn no_forward_power_is_never_steady() {
        let (at, o) = run(10.0, 3.0, |_| None).unwrap();
        assert!((2.99..3.02).contains(&at), "{at}");
        assert_eq!(o, Outcome::Unsettled { last: None, steady: false });
        // and losing it restarts the run
        let (at, _) = run(10.0, 6.0, |x| if (1.0..1.05).contains(&x) { None } else { Some(1.25) }).unwrap();
        assert!((3.05..3.1).contains(&at), "{at}");
    }

    #[test]
    fn steady_over_the_maximum_carries_on_and_gives_up_at_the_longest_time() {
        // An open or a short: steady, infinite, never a match.
        let (at, o) = run(10.0, 6.0, |_| Some(1999.0)).unwrap();
        assert!((5.99..6.02).contains(&at), "{at}");
        assert_eq!(o, Outcome::Unsettled { last: Some(INFINITE), steady: true });
        // A pause at 2.0 (the tuner between passes), then its match at 1.2: found, though 2.0 held for 2 s first.
        let (at, o) = run(10.0, 6.0, |x| Some(if x < 2.8 { 2.0 } else { 1.2 })).unwrap();
        assert!((4.8..4.85).contains(&at), "{at}");
        assert!(matches!(o, Outcome::Settled { swr, .. } if swr == 1.2));
        // The maximum is the radio's: 1.5 takes what 1.3 doesn't.
        assert!(matches!(run(10.0, 6.0, |_| Some(1.45)).unwrap().1, Outcome::Unsettled { steady: true, .. }));
        assert!(matches!(run_to(10.0, 6.0, 1.5, |_| Some(1.45)).unwrap().1, Outcome::Settled { .. }));
    }

    #[test]
    fn a_slow_drift_beyond_the_band_restarts_it() {
        // Down 0.1 a second from 2.0: steady for 1.5 s at a time at most (the band is 0.2 there), until it stops at 1.25.
        let (at, o) = run(20.0, 20.0, |x| Some((2.0 - 0.1 * x).max(1.25))).unwrap();
        let Outcome::Settled { swr, .. } = o else { panic!() };
        assert!(at > 8.5 && (swr - 1.25).abs() < 0.11, "{at} {swr}");
    }
}
