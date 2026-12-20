//! The HF+'s gain: its own AGC or its attenuator fixed, and its preamp (the skimmer's Gain, parse_gain(), gain_text()),
//! and what is known of the gain ahead of its ADC for levels in dBm.

use crate::error::Error;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The HF+'s full scale (a sample of magnitude 1) at the antenna, dBm, with its attenuator at 0 dB: unmeasured, a
/// placeholder. Neither the skimmer nor ka9q-radio (which leaves the HF+ uncalibrated: "varies wildly with
/// frequency") has a figure, and the library says none; each HF+ needs its own calibration against a known signal.
pub const FULL_SCALE_DBM: f32 = -10.0;

/// A sample component at this share of full scale or more marks its block as overloaded. The HF+ reports no overload
/// of its own: this sees its 16-bit output clipping, not an overload ahead of its firmware's decimation.
pub const OVERLOAD_LEVEL: f32 = 0.98;

/// Its gain: its own AGC (threshold high, Airspy's default, or low), or its attenuator fixed (0-48 dB in 6 dB steps);
/// its preamp on or off. The default is its AGC. As JSON (serde): {"agc":true,"low_threshold":false,"att_db":0,
/// "preamp":false}, any field left out taking its default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gain {
    pub agc: bool,
    /// With its AGC: its threshold low rather than high.
    pub low_threshold: bool,
    /// With its AGC off: the attenuation, dB (0, 6, ... 48).
    pub att_db: u8,
    pub preamp: bool,
}

impl Default for Gain {
    fn default() -> Gain {
        Gain { agc: true, low_threshold: false, att_db: 0, preamp: false }
    }
}

impl Gain {
    /// "agc", "agc:high", "agc:low", "ATT" (dB), each with "+preamp" after it or not: nothing if none of those.
    pub fn parse(s: &str) -> Option<Gain> {
        let mut s = s.trim().to_ascii_lowercase();
        let mut g = Gain::default();
        if let Some(plus) = s.find('+') {
            if &s[plus + 1..] != "preamp" {
                return None;
            }
            g.preamp = true;
            s.truncate(plus);
        }
        if s == "agc" || s == "agc:high" {
            return Some(g);
        }
        if s == "agc:low" {
            g.low_threshold = true;
            return Some(g);
        }
        if s.is_empty() || s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let att: u8 = s.parse().ok()?;
        if att > 48 || !att.is_multiple_of(6) {
            return None;
        }
        g.agc = false;
        g.att_db = att;
        Some(g)
    }

    /// It can be set: an attenuation of 0-48 dB in 6 dB steps.
    pub fn validate(&self) -> Result<(), Error> {
        if !self.agc && (self.att_db > 48 || !self.att_db.is_multiple_of(6)) {
            return Err(Error::Settings(format!(
                "the HF+'s attenuator takes 0 to 48 dB in 6 dB steps, not {} dB",
                self.att_db
            )));
        }
        Ok(())
    }

    /// libairspyhf's attenuator index (0-8).
    pub fn att_index(&self) -> u8 {
        self.att_db / 6
    }

    /// The gain ahead of the ADC against the default (0 dB attenuation), dB, as far as it is known: the attenuator's
    /// minus its attenuation when fixed; 0 with its AGC, whose steps the library doesn't report (levels with it read
    /// as at 0 dB attenuation, which is right only if the firmware makes its steps up in its digital gain: unknown);
    /// 0 for the preamp, which the library's header says is "+6 dB gain - compensated in digital". No HF+ has been
    /// measured. Levels in dBm: power in dBFS + [`FULL_SCALE_DBM`] - this.
    pub fn gain_db(&self) -> f32 {
        if self.agc { 0.0 } else { -(self.att_db as f32) }
    }
}

/// As the skimmer says it: "its AGC", "its AGC, threshold low", "attenuator 12 dB, fixed", each with ", preamp on".
impl fmt::Display for Gain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.agc {
            f.write_str(if self.low_threshold { "its AGC, threshold low" } else { "its AGC" })?;
        } else {
            write!(f, "attenuator {} dB, fixed", self.att_db)?;
        }
        if self.preamp {
            f.write_str(", preamp on")?;
        }
        Ok(())
    }
}
