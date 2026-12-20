//! An RSP as this crate lists it ([`Device`]: an RSPduo once a tuner), what its model offers for controls
//! ([`Options`]), and names as a user gives them ("SERIAL", "SERIAL:2", ubersdr-skimmer's `parse_name`).

use crate::ffi;
use crate::gain::{GR_MAX, GR_MIN};
use crate::model::{self, Model, Port};
use crate::plan::{LOW_IF, WIDE12};
use serde::{Deserialize, Serialize};

/// An RSP this machine sees (an RSPduo's tuners each one of these).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub serial: String,
    /// "RSPduo".
    pub model: String,
    pub kind: Model,
    /// An RSPduo's tuner, 1 or 2; None for any other model.
    pub tuner: Option<u8>,
    /// Another program has it, or a stream here does.
    pub in_use: bool,
    /// What is known of it, in words ("tuners 1 and 2 free", "streaming here").
    pub detail: String,
    /// An RSPduo: its other tuner streams here (opening this one puts it in dual-tuner mode) or another program
    /// has it.
    pub other_tuner_in_use: bool,
    /// An RSPduo tuner to be had only as a slave: another program has the other tuner as master, and its rate.
    pub slave: bool,
}

impl Device {
    /// What its model offers, for controls.
    pub fn options(&self) -> Options {
        options(self.kind, self.tuner.unwrap_or(1), self.other_tuner_in_use || self.slave)
    }
    /// "RSPduo 223408D934 tuner 2".
    pub fn name(&self) -> String {
        match self.tuner {
            Some(t) => format!("{} {} tuner {t}", self.model, self.serial),
            None => format!("{} {}", self.model, self.serial),
        }
    }
    /// "223408D934:2", as [`parse_name`] takes it.
    pub fn id(&self) -> String {
        match self.tuner {
            Some(t) => format!("{}:{t}", self.serial),
            None => self.serial.clone(),
        }
    }
}

/// What a device's model offers: its antennas (as the user sees them named), notches, bias-T, LNA states and IF
/// gain range, and for an RSPduo which tuner it is and what dual-tuner mode leaves each tuner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Options {
    /// Its tuner's antenna inputs, the default first: RSP2 A, B, Hi-Z; RSPdx A, B, C; RSPduo tuner 1 50 Ω and Hi-Z,
    /// tuner 2 50 Ω; the others one.
    pub antennas: Vec<Port>,
    /// The broadcast notch (MW and FM on most; FM on an RSP1A/1B).
    pub notch_broadcast: bool,
    pub notch_dab: bool,
    /// The RSPduo's tuner 1 MW notch on its Hi-Z input.
    pub notch_am: bool,
    pub bias_t: bool,
    /// The LNA states that may be chosen on HF (0 to this less one), through the 50 Ω input and through Hi-Z
    /// (none: no Hi-Z input).
    pub lna_states: u8,
    pub lna_states_hiz: Option<u8>,
    /// Each LNA state's gain reduction (dB) on HF (at 14 MHz), through the first input.
    pub lna_gr_db: Vec<u8>,
    /// The IF gain reduction's range (dB).
    pub gr_min_db: u8,
    pub gr_max_db: u8,
    /// An RSPduo's tuner (1 or 2).
    pub tuner: Option<u8>,
    /// An RSPduo whose other tuner is in use: here (dual-tuner mode) or by another program (this one a slave).
    pub other_tuner_in_use: bool,
    /// The widest span a window of it takes now: 6.5 MHz, or 1.4 MHz (low IF) beside its other tuner.
    pub max_span_hz: f64,
}

pub fn options(m: Model, tuner: u8, beside_other: bool) -> Options {
    let antennas = model::ports(m, tuner);
    let has_hiz = antennas.iter().any(|p| p.antenna == model::Antenna::HiZ);
    let states = |hiz| model::max_lna(m, hiz, 14e6).min((model::lna_table(m, hiz, 14e6).len() - 1) as u8) + 1;
    Options {
        notch_broadcast: m != Model::Rsp1,
        notch_dab: matches!(m, Model::Rsp1a | Model::Rsp1b | Model::RspDuo | Model::RspDx | Model::RspDxR2),
        notch_am: m == Model::RspDuo && tuner == 1,
        bias_t: m.has_bias_t(tuner),
        lna_states: states(false),
        lna_states_hiz: has_hiz.then(|| states(true)),
        lna_gr_db: model::lna_table(m, false, 14e6).to_vec(),
        gr_min_db: GR_MIN,
        gr_max_db: GR_MAX,
        tuner: m.is_duo().then_some(tuner),
        other_tuner_in_use: m.is_duo() && beside_other,
        max_span_hz: if m.is_duo() && beside_other { LOW_IF.usable } else { WIDE12.usable },
        antennas,
    }
}

/// "SERIAL", "SERIAL:2", "any", "any:1": the serial ("" any) and tuner (0 none given); None if it is none of those.
pub fn parse_name(s: &str) -> Option<(String, u8)> {
    let (serial, tuner) = match s.rsplit_once(':') {
        Some((a, "1")) => (a, 1),
        Some((a, "2")) => (a, 2),
        Some(_) => return None,
        None => (s, 0),
    };
    if serial.is_empty() {
        return None;
    }
    if !serial.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
        return None;
    }
    let serial = if serial.eq_ignore_ascii_case("any") { String::new() } else { serial.to_string() };
    Some((serial, tuner))
}

/// The devices one entry of the API's list is (an RSPduo two, a tuner each).
pub(crate) fn listed(d: &ffi::DeviceT) -> Vec<Device> {
    let kind = Model::of_hw(d.hwVer);
    let serial = d.serial();
    let base = Device {
        serial: serial.clone(),
        model: kind.name().into(),
        kind,
        tuner: None,
        in_use: false,
        detail: String::new(),
        other_tuner_in_use: false,
        slave: false,
    };
    if !kind.is_duo() {
        return vec![base];
    }
    let free = [(d.tuner & ffi::TUNER_A) != 0, (d.tuner & ffi::TUNER_B) != 0];
    let slave_only = d.rspDuoMode == ffi::RSPDUO_MODE_SLAVE;
    (1..=2u8)
        .map(|t| {
            let me = free[t as usize - 1];
            let other = free[2 - t as usize];
            let mut x = Device { tuner: Some(t), in_use: !me, other_tuner_in_use: !other, ..base.clone() };
            x.detail = if !me {
                format!("another program has tuner {t}")
            } else if slave_only {
                x.slave = true;
                format!(
                    "free only as a slave: another program has tuner {} as master (its ADC at {:.0} MS/s), so this \
                     one takes 1.4 MHz (low IF)",
                    3 - t,
                    d.rspDuoSampleFreq / 1e6
                )
            } else if other {
                "tuners 1 and 2 free".into()
            } else {
                format!("tuner {t} free")
            };
            x
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Antenna;

    #[test]
    fn names_as_a_user_gives_them() {
        assert_eq!(parse_name("any"), Some((String::new(), 0)));
        assert_eq!(parse_name("2404012345:2"), Some(("2404012345".into(), 2)));
        assert_eq!(parse_name("any:1"), Some((String::new(), 1)));
        assert_eq!(parse_name("223408D934"), Some(("223408D934".into(), 0)));
        assert_eq!(parse_name("abc:3"), None);
        assert_eq!(parse_name(":2"), None);
        assert_eq!(parse_name("a b"), None);
    }

    fn duo(tuner: ffi::TunerSelectT, mode: ffi::RspDuoModeT) -> ffi::DeviceT {
        let mut d = ffi::DeviceT { hwVer: ffi::RSPDUO_ID, tuner, rspDuoMode: mode, valid: 1, ..Default::default() };
        d.set_serial("223408D934");
        d
    }

    #[test]
    fn an_rspduo_is_listed_once_a_tuner() {
        let free = listed(&duo(
            ffi::TUNER_BOTH,
            ffi::RSPDUO_MODE_SINGLE_TUNER | ffi::RSPDUO_MODE_DUAL_TUNER | ffi::RSPDUO_MODE_MASTER,
        ));
        assert_eq!(free.len(), 2);
        assert_eq!((free[0].tuner, free[1].tuner), (Some(1), Some(2)));
        assert!(free.iter().all(|d| !d.in_use && !d.slave && !d.other_tuner_in_use));
        assert_eq!(free[0].detail, "tuners 1 and 2 free");
        assert_eq!(free[1].name(), "RSPduo 223408D934 tuner 2");
        assert_eq!(free[1].id(), "223408D934:2");

        // Another program has tuner 1 as master: tuner 2 only as a slave.
        let mut d = duo(ffi::TUNER_B, ffi::RSPDUO_MODE_SLAVE);
        d.rspDuoSampleFreq = 6e6;
        let s = listed(&d);
        assert!(s[0].in_use);
        assert_eq!(s[0].detail, "another program has tuner 1");
        assert!(!s[1].in_use && s[1].slave && s[1].other_tuner_in_use);
        assert!(s[1].detail.contains("free only as a slave"), "{}", s[1].detail);
        assert!(s[1].detail.contains("6 MS/s"));
        assert_eq!(s[1].options().max_span_hz, 1.4e6);

        let mut one = ffi::DeviceT { hwVer: ffi::RSP1A_ID, valid: 1, ..Default::default() };
        one.set_serial("1A0001");
        let l = listed(&one);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].tuner, l[0].model.as_str(), l[0].kind), (None, "RSP1A", Model::Rsp1a));
        assert_eq!(l[0].name(), "RSP1A 1A0001");
    }

    #[test]
    fn options_as_each_model_has_them() {
        let o = options(Model::Rsp2, 1, false);
        let labels: Vec<_> = o.antennas.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["A", "B", "Hi-Z"]);
        assert!(o.notch_broadcast && !o.notch_dab && !o.notch_am && o.bias_t);
        assert_eq!((o.lna_states, o.lna_states_hiz), (9, Some(5)));
        assert_eq!(o.lna_gr_db, [0, 10, 15, 21, 24, 34, 39, 45, 64]);
        assert_eq!((o.gr_min_db, o.gr_max_db), (20, 59));
        assert_eq!(o.tuner, None);
        assert_eq!(o.max_span_hz, 6.5e6);

        let t1 = options(Model::RspDuo, 1, false);
        let labels: Vec<_> = t1.antennas.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["50 Ω", "Hi-Z"]);
        assert!(t1.notch_broadcast && t1.notch_dab && t1.notch_am && !t1.bias_t);
        assert_eq!((t1.lna_states, t1.lna_states_hiz, t1.tuner), (7, Some(5), Some(1)));
        let t2 = options(Model::RspDuo, 2, true);
        assert_eq!(t2.antennas.len(), 1);
        assert_eq!(t2.antennas[0].antenna, Antenna::A);
        assert!(!t2.notch_am && t2.bias_t && t2.other_tuner_in_use);
        assert_eq!(t2.max_span_hz, 1.4e6);

        let dx = options(Model::RspDx, 1, false);
        let labels: Vec<_> = dx.antennas.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["A", "B", "C"]);
        assert_eq!(dx.lna_states, 19);
        assert_eq!(dx.lna_gr_db.len(), 20);

        for m in [Model::Rsp1, Model::Rsp1a, Model::Rsp1b] {
            let o = options(m, 1, false);
            assert_eq!(o.antennas.len(), 1);
            assert_eq!(o.notch_dab, m != Model::Rsp1);
            assert_eq!(o.bias_t, m != Model::Rsp1);
        }
        assert_eq!(options(Model::Rsp1, 1, false).lna_states, 4);
        assert!(!options(Model::Rsp1, 1, false).notch_broadcast);
        let j = serde_json::to_string(&dx).unwrap();
        assert_eq!(serde_json::from_str::<Options>(&j).unwrap(), dx);
    }
}
