//! An RSP's gain and front end as set for a stream ([`Gain`]: stored by the server as JSON per device), and
//! ubersdr-skimmer's own AGC for an RSP ([`GainLoop`], `sdrplay::GainLoop` in `src/sdrplay.cpp`), ported exactly.

use crate::model::Antenna;
use serde::{Deserialize, Serialize};

/// Who sets the IF gain reduction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum Agc {
    /// Fixed: `gr_db` and the LNA state as given.
    Off,
    /// The API's AGC (50 Hz loop), holding the ADC at `setpoint_dbfs`; its steps are not marked in the samples, so
    /// a block's gain follows them only as closely as its events come.
    Api { setpoint_dbfs: i32 },
    /// ubersdr-skimmer's ([`GainLoop`]): slow, the IF gain first, the LNA when that runs out; each change takes
    /// effect at the block the API marks, so every block's gain is exact.
    Loop,
}

/// The gain and front end: AGC or a fixed IF gain reduction, the LNA state, the antenna, notches and bias-T. Fields
/// a model has not (a notch, a bias-T) are left alone on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gain {
    pub agc: Agc,
    /// The IF gain reduction, 20-59 dB: fixed (`Agc::Off`), or where an AGC starts.
    pub gr_db: u8,
    /// The LNA state (more is less gain); None: the model's default on HF. Kept within what the model has there.
    pub lna_state: Option<u8>,
    /// The antenna input; None: the tuner's first (A, or an RSPduo's 50 Ω).
    pub antenna: Option<Antenna>,
    /// The broadcast notch (MW and FM; FM only on an RSP1A/1B), where the model has one.
    pub notch_broadcast: bool,
    /// The DAB notch, where the model has one (not the RSP1 or RSP2).
    pub notch_dab: bool,
    /// The RSPduo's tuner 1 MW notch on its Hi-Z input.
    pub notch_am: bool,
    /// Power up the antenna input (RSP1A/1B, RSP2, RSPdx; an RSPduo's tuner 2 only).
    pub bias_t: bool,
}

impl Default for Gain {
    /// ubersdr-skimmer's: its AGC, the IF 40 dB down to start, the model's LNA state, the first antenna, the
    /// broadcast and DAB notches on.
    fn default() -> Self {
        Gain {
            agc: Agc::Loop,
            gr_db: 40,
            lna_state: None,
            antenna: None,
            notch_broadcast: true,
            notch_dab: true,
            notch_am: false,
            bias_t: false,
        }
    }
}

/// The IF gain reduction's range (dB).
pub const GR_MIN: u8 = 20;
pub const GR_MAX: u8 = 59;

impl Gain {
    /// The IF gain reduction to set, within 20-59 dB.
    pub fn gr(&self) -> u8 {
        self.gr_db.clamp(GR_MIN, GR_MAX)
    }
}

/// "agc", "agc:LNA", "GR:LNA" (ubersdr-skimmer's `--sdrplay-gain`): its AGC, with the least LNA state it steps
/// back to, or both fixed. None if it is none of those.
pub fn parse_gain(s: &str) -> Option<Gain> {
    let num = |t: &str, lo: u32, hi: u32| -> Option<u8> {
        if t.is_empty() || t.len() > 3 || !t.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let v: u32 = t.parse().ok()?;
        (lo..=hi).contains(&v).then_some(v as u8)
    };
    let l = s.to_ascii_lowercase();
    let mut g = Gain::default();
    if l == "agc" {
        return Some(g);
    }
    let (a, b) = l.split_once(':')?;
    g.lna_state = Some(num(b, 0, 27)?);
    if a == "agc" {
        return Some(g);
    }
    g.gr_db = num(a, 20, 59)?;
    g.agc = Agc::Off;
    Some(g)
}

/// A gain as [`parse_gain`] takes it.
pub fn gain_text(g: &Gain) -> String {
    match g.agc {
        Agc::Off => format!("{}:{}", g.gr_db, g.lna_state.unwrap_or(0)),
        _ => match g.lna_state {
            None => "agc".into(),
            Some(l) => format!("agc:{l}"),
        },
    }
}

/// ubersdr-skimmer's AGC for an RSP: the ADC's level (RMS) kept between LOW_DB and HIGH_DB and its peaks under
/// PEAK_DB, by the IF gain reduction (20-59 dB) first and the LNA state when that runs out; down at once (an
/// overload the API says: 6 dB), up 3 dB at a time (10 far below), 2 s after any change; the LNA back towards its
/// least only after 10 quiet minutes. Fed each half second's measurement.
#[derive(Clone, Debug)]
pub struct GainLoop {
    gr: i32,
    lna: i32,
    lna_min: i32,
    lna_max: i32,
    since_up: i32,
    quiet: i32,
}

/// A gain to set: the IF gain reduction and the LNA state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GainSet {
    pub gr: u8,
    pub lna: u8,
}

impl GainLoop {
    pub const TARGET_DB: f64 = -32.0;
    pub const HIGH_DB: f64 = -26.0;
    pub const LOW_DB: f64 = -40.0;
    pub const PEAK_DB: f64 = -6.0;

    pub fn new(gr: u8, lna: u8, lna_min: u8, lna_max: u8) -> GainLoop {
        GainLoop {
            gr: gr as i32,
            lna: lna as i32,
            lna_min: lna_min as i32,
            lna_max: lna_max as i32,
            since_up: 0,
            quiet: 0,
        }
    }
    pub fn gr(&self) -> u8 {
        self.gr as u8
    }
    pub fn lna(&self) -> u8 {
        self.lna as u8
    }

    /// The gain to set now, if it should change.
    pub fn step(&mut self, rms_db: f64, peak_db: f64, overload: bool) -> Option<GainSet> {
        let (gr0, lna0) = (self.gr, self.lna);
        let (grmin, grmax) = (GR_MIN as i32, GR_MAX as i32);
        self.since_up += 1;
        let mut down: f64 = 0.0;
        if overload {
            down = 6.0;
        }
        if peak_db > Self::PEAK_DB {
            down = down.max(peak_db - Self::PEAK_DB + 3.0);
        }
        if rms_db > Self::HIGH_DB {
            down = down.max(rms_db - Self::TARGET_DB);
        }
        if down > 0.0 {
            self.quiet = 0;
            let want = self.gr + down.ceil() as i32;
            if want <= grmax {
                self.gr = want;
            } else if self.lna < self.lna_max {
                // The IF gain run out: the LNA down a step (its dB the model's; the next half second says what is
                // left to do).
                self.lna += 1;
            } else {
                self.gr = grmax;
            }
        } else {
            self.quiet += 1;
            if rms_db < Self::LOW_DB && self.since_up >= 4 {
                let room = (Self::TARGET_DB - rms_db).min(Self::PEAK_DB - 3.0 - peak_db);
                // 3 dB a step; 10 far below (a start).
                let up = (if rms_db < Self::LOW_DB - 10.0 { 10.0f64 } else { 3.0 }).min(room.floor()) as i32;
                if up > 0 {
                    if self.gr - up >= grmin {
                        self.gr -= up;
                    } else if self.gr > grmin {
                        self.gr = grmin;
                    } else if self.lna > self.lna_min && self.quiet >= 1200 {
                        self.lna -= 1;
                        self.quiet = 0;
                    }
                }
            }
        }
        if self.gr == gr0 && self.lna == lna0 {
            return None;
        }
        // Any change: 2 s before the next step up.
        self.since_up = 0;
        Some(GainSet { gr: self.gr as u8, lna: self.lna as u8 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gains_as_the_skimmers_option_takes_them() {
        assert_eq!(parse_gain("agc").unwrap().agc, Agc::Loop);
        assert_eq!(parse_gain("agc").unwrap().lna_state, None);
        assert_eq!(parse_gain("AGC:4").unwrap().lna_state, Some(4));
        let fixed = parse_gain("40:3").unwrap();
        assert_eq!(fixed.agc, Agc::Off);
        assert_eq!(fixed.gr_db, 40);
        assert_eq!(fixed.lna_state, Some(3));
        assert!(parse_gain("19:3").is_none());
        assert!(parse_gain("60:3").is_none());
        assert!(parse_gain("40").is_none());
        assert!(parse_gain("40:28").is_none());
        assert!(parse_gain("40:-1").is_none());
        assert!(parse_gain("agc:x").is_none());
        assert_eq!(gain_text(&fixed), "40:3");
        assert_eq!(gain_text(&parse_gain("agc").unwrap()), "agc");
        assert_eq!(gain_text(&parse_gain("agc:2").unwrap()), "agc:2");
    }

    #[test]
    fn the_default_is_the_skimmers() {
        let g = Gain::default();
        assert_eq!((g.agc, g.gr_db, g.lna_state, g.antenna), (Agc::Loop, 40, None, None));
        assert!(g.notch_broadcast && g.notch_dab && !g.notch_am && !g.bias_t);
        assert_eq!(Gain { gr_db: 5, ..g.clone() }.gr(), 20);
        assert_eq!(Gain { gr_db: 80, ..g }.gr(), 59);
    }

    #[test]
    fn a_gain_stored_as_json_comes_back_the_same_and_missing_fields_are_defaults() {
        let g = Gain {
            agc: Agc::Api { setpoint_dbfs: -30 },
            gr_db: 45,
            lna_state: Some(3),
            antenna: Some(Antenna::HiZ),
            notch_broadcast: false,
            notch_dab: true,
            notch_am: true,
            bias_t: true,
        };
        let j = serde_json::to_string(&g).unwrap();
        assert_eq!(
            j,
            r#"{"agc":{"mode":"api","setpoint_dbfs":-30},"gr_db":45,"lna_state":3,"antenna":"HiZ","notch_broadcast":false,"notch_dab":true,"notch_am":true,"bias_t":true}"#
        );
        assert_eq!(serde_json::from_str::<Gain>(&j).unwrap(), g);
        let partial: Gain = serde_json::from_str(r#"{"agc":{"mode":"off"},"gr_db":30}"#).unwrap();
        assert_eq!(partial, Gain { agc: Agc::Off, gr_db: 30, ..Gain::default() });
        assert_eq!(serde_json::from_str::<Gain>("{}").unwrap(), Gain::default());
    }

    #[test]
    fn the_agc_keeps_the_adcs_level_the_if_gain_first_then_the_lna() {
        let mut g = GainLoop::new(40, 2, 2, 6);
        // In range: nothing.
        assert!(g.step(-33.0, -15.0, false).is_none());
        // Too strong: down at once by the excess; peaks too near full scale.
        assert_eq!(g.step(-20.0, -8.0, false).unwrap().gr, 52);
        assert_eq!(g.step(-33.0, -2.0, false).unwrap().gr, 59);
        // An overload: beyond the IF's 59, the LNA a state down.
        assert_eq!(g.step(-33.0, -15.0, true), Some(GainSet { gr: 59, lna: 3 }));
        // Too weak: up 3 dB at a time, 2 s after any change.
        for _ in 0..3 {
            assert!(g.step(-50.0, -40.0, false).is_none());
        }
        assert_eq!(g.step(-50.0, -40.0, false).unwrap().gr, 56);
        assert!(g.step(-50.0, -40.0, false).is_none());
        // Never up into the peaks.
        let mut h = GainLoop::new(30, 2, 2, 6);
        for _ in 0..6 {
            assert!(h.step(-45.0, -8.0, false).is_none());
        }
        // The LNA back only after 10 quiet minutes with the IF gain run out.
        let mut k = GainLoop::new(20, 4, 2, 6);
        let mut lna = 4;
        for _ in 0..1300 {
            if let Some(x) = k.step(-55.0, -40.0, false) {
                lna = x.lna;
            }
        }
        assert_eq!(lna, 3);
        // At the LNA's most and the IF's 59, an overload leaves it there.
        let mut m = GainLoop::new(59, 6, 2, 6);
        assert!(m.step(-20.0, -1.0, true).is_none());
        // Far below: 10 dB at once (a start), then 3.
        let mut n = GainLoop::new(59, 2, 2, 6);
        for _ in 0..3 {
            assert!(n.step(-80.0, -60.0, false).is_none());
        }
        assert_eq!(n.step(-80.0, -60.0, false).unwrap().gr, 49);
        // Up to 20, not past it.
        let mut q = GainLoop::new(22, 2, 2, 6);
        for _ in 0..3 {
            q.step(-45.0, -40.0, false);
        }
        assert_eq!(q.step(-45.0, -40.0, false).unwrap().gr, 20);
    }
}
