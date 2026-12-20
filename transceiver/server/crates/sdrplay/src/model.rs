//! The RSP models, their antenna inputs and their LNA states, as ubersdr-skimmer's `src/sdrplay.cpp` has them (the
//! models, ports, default and highest LNA state), with each state's LNA gain reduction from the SDRplay API
//! Specification 3.15, section 5 (and the RSPdx's 50-60 MHz row, which that leaves out, from OpenRSP's tables,
//! measured against SDRplay's API).

use crate::ffi;
use serde::{Deserialize, Serialize};

/// An RSP model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Model {
    #[default]
    Unknown,
    Rsp1,
    Rsp1a,
    Rsp1b,
    Rsp2,
    RspDuo,
    RspDx,
    RspDxR2,
}

impl Model {
    /// The model of the API's hardware id (`sdrplay_api_DeviceT.hwVer`).
    pub fn of_hw(hw: u8) -> Model {
        match hw {
            ffi::RSP1_ID => Model::Rsp1,
            ffi::RSP1A_ID => Model::Rsp1a,
            ffi::RSP1B_ID => Model::Rsp1b,
            ffi::RSP2_ID => Model::Rsp2,
            ffi::RSPDUO_ID => Model::RspDuo,
            ffi::RSPDX_ID => Model::RspDx,
            ffi::RSPDXR2_ID => Model::RspDxR2,
            _ => Model::Unknown,
        }
    }
    /// The model of a USB product id (vendor 1df7).
    pub fn of_pid(pid: u16) -> Model {
        match pid {
            0x2500 => Model::Rsp1,
            0x3000 => Model::Rsp1a,
            0x3010 => Model::Rsp2,
            0x3020 => Model::RspDuo,
            0x3030 => Model::RspDx,
            0x3050 => Model::Rsp1b,
            0x3060 => Model::RspDxR2,
            _ => Model::Unknown,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Model::Rsp1 => "RSP1",
            Model::Rsp1a => "RSP1A",
            Model::Rsp1b => "RSP1B",
            Model::Rsp2 => "RSP2",
            Model::RspDuo => "RSPduo",
            Model::RspDx => "RSPdx",
            Model::RspDxR2 => "RSPdx-R2",
            Model::Unknown => "SDRplay RSP",
        }
    }
    /// The model a name says ("RSPduo", any case); `Unknown` for any other.
    pub fn from_name(s: &str) -> Model {
        [Model::Rsp1, Model::Rsp1a, Model::Rsp1b, Model::Rsp2, Model::RspDuo, Model::RspDx, Model::RspDxR2]
            .into_iter()
            .find(|m| m.name().eq_ignore_ascii_case(s))
            .unwrap_or(Model::Unknown)
    }
    pub fn is_duo(self) -> bool {
        self == Model::RspDuo
    }
    /// How many tuners it has (an RSPduo two, each a stream of its own).
    pub fn tuners(self) -> u8 {
        if self.is_duo() { 2 } else { 1 }
    }
    /// Whether it has a bias-T: every model but the RSP1 (on an RSPduo, tuner 2's input only).
    pub fn has_bias_t(self, tuner: u8) -> bool {
        match self {
            Model::Rsp1 | Model::Unknown => false,
            Model::RspDuo => tuner == 2,
            _ => true,
        }
    }
}

/// An antenna input: the word for it (A, B, C, hiz) as ubersdr-skimmer's `--sdrplay-antenna` takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Antenna {
    A,
    B,
    C,
    HiZ,
}

impl Antenna {
    pub fn word(self) -> &'static str {
        match self {
            Antenna::A => "A",
            Antenna::B => "B",
            Antenna::C => "C",
            Antenna::HiZ => "hiz",
        }
    }
    /// The input a word names (any case).
    pub fn from_word(s: &str) -> Option<Antenna> {
        [Antenna::A, Antenna::B, Antenna::C, Antenna::HiZ].into_iter().find(|a| a.word().eq_ignore_ascii_case(s))
    }
}

/// A tuner's antenna input: which, what the user sees it called, and what it receives up to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Port {
    pub antenna: Antenna,
    pub label: String,
    pub max_hz: f64,
}

const TOP: f64 = 2e9;

/// A model's tuner's antenna inputs, its default first.
pub fn ports(m: Model, tuner: u8) -> Vec<Port> {
    let p = |antenna, label: &str, max_hz| Port { antenna, label: label.into(), max_hz };
    match m {
        Model::Rsp2 => vec![p(Antenna::A, "A", TOP), p(Antenna::B, "B", TOP), p(Antenna::HiZ, "Hi-Z", 60e6)],
        Model::RspDuo if tuner == 2 => vec![p(Antenna::A, "50 Ω", TOP)],
        Model::RspDuo => vec![p(Antenna::A, "50 Ω", TOP), p(Antenna::HiZ, "Hi-Z", 60e6)],
        Model::RspDx | Model::RspDxR2 => {
            vec![p(Antenna::A, "A", TOP), p(Antenna::B, "B", TOP), p(Antenna::C, "C", 200e6)]
        }
        _ => vec![p(Antenna::A, "A", TOP)],
    }
}

/// The input `given` is on a model's tuner (None: its default); None if it has no such input.
pub fn port(m: Model, tuner: u8, given: Option<Antenna>) -> Option<Port> {
    let ps = ports(m, tuner);
    match given {
        None => ps.into_iter().next(),
        Some(a) => ps.into_iter().find(|p| p.antenna == a),
    }
}

/// The LNA state a model starts at on HF (12-15 dB down).
pub fn default_lna(m: Model, _hiz: bool) -> u8 {
    match m {
        Model::Rsp1 => 1,
        Model::RspDx | Model::RspDxR2 => 4,
        _ => 2,
    }
}

/// The highest LNA state ubersdr-skimmer's AGC steps a model to.
pub fn max_lna(m: Model, hiz: bool, hz: f64) -> u8 {
    match m {
        Model::Rsp1 => 3,
        Model::Rsp1a => {
            if hz < 60e6 {
                6
            } else {
                9
            }
        }
        Model::Rsp1b => {
            if hz < 50e6 {
                6
            } else {
                9
            }
        }
        Model::Rsp2 => {
            if hiz {
                4
            } else {
                8
            }
        }
        Model::RspDuo => {
            if hiz {
                4
            } else if hz < 60e6 {
                6
            } else {
                9
            }
        }
        Model::RspDx | Model::RspDxR2 => 18,
        Model::Unknown => 3,
    }
}

// The LNA gain reduction (dB) of each state, by model, band and input (SDRplay API Specification 3.15, section 5).
const RSP1_0_420: &[u8] = &[0, 24, 19, 43];
const RSP1_420_1000: &[u8] = &[0, 7, 19, 26];
const RSP1_1000_2000: &[u8] = &[0, 5, 19, 24];
const RSP1A_0_60: &[u8] = &[0, 6, 12, 18, 37, 42, 61];
const RSP1A_60_420: &[u8] = &[0, 6, 12, 18, 20, 26, 32, 38, 57, 62];
const RSP1A_420_1000: &[u8] = &[0, 7, 13, 19, 20, 27, 33, 39, 45, 64];
const RSP1A_1000_2000: &[u8] = &[0, 6, 12, 20, 26, 32, 38, 43, 62];
const RSP2_0_420: &[u8] = &[0, 10, 15, 21, 24, 34, 39, 45, 64];
const RSP2_420_1000: &[u8] = &[0, 7, 10, 17, 22, 41];
const RSP2_1000_2000: &[u8] = &[0, 5, 21, 15, 15, 34];
const HIZ: &[u8] = &[0, 6, 12, 18, 37];
const RSPDX_0_12: &[u8] = &[0, 3, 6, 9, 12, 15, 24, 27, 30, 33, 36, 39, 42, 45, 48, 51, 54, 57, 60];
const RSPDX_12_50: &[u8] = &[0, 3, 6, 9, 12, 15, 18, 24, 27, 30, 33, 36, 39, 42, 45, 48, 51, 54, 57, 60];
// (Not in the specification: OpenRSP's row for 50-60 MHz, its attenuator to 33 dB, then 15-51 dB with the LNA's 24.)
const RSPDX_50_60: &[u8] =
    &[0, 3, 6, 9, 12, 15, 18, 21, 24, 27, 30, 33, 39, 42, 45, 48, 51, 54, 57, 60, 63, 66, 69, 72, 75];
const RSPDX_60_250: &[u8] =
    &[0, 3, 6, 9, 12, 15, 24, 27, 30, 33, 36, 39, 42, 45, 48, 51, 54, 57, 60, 63, 66, 69, 72, 75, 78, 81, 84];
const RSPDX_250_420: &[u8] =
    &[0, 3, 6, 9, 12, 15, 18, 24, 27, 30, 33, 36, 39, 42, 45, 48, 51, 54, 57, 60, 63, 66, 69, 72, 75, 78, 81, 84];
const RSPDX_420_1000: &[u8] = &[0, 7, 10, 13, 16, 19, 22, 25, 31, 34, 37, 40, 43, 46, 49, 52, 55, 58, 61, 64, 67];
const RSPDX_1000_2000: &[u8] = &[0, 5, 8, 11, 14, 17, 20, 32, 35, 38, 41, 44, 47, 50, 53, 56, 59, 62, 65];

/// Each LNA state's gain reduction (dB) on a model at `hz`, through the Hi-Z input or not: the states it has there.
pub fn lna_table(m: Model, hiz: bool, hz: f64) -> &'static [u8] {
    match m {
        Model::Rsp1 | Model::Unknown => {
            if hz < 420e6 {
                RSP1_0_420
            } else if hz < 1000e6 {
                RSP1_420_1000
            } else {
                RSP1_1000_2000
            }
        }
        Model::Rsp1a | Model::Rsp1b | Model::RspDuo => {
            let low_edge = if m == Model::Rsp1b { 50e6 } else { 60e6 };
            if hiz && m == Model::RspDuo && hz < 60e6 {
                HIZ
            } else if hz < low_edge {
                RSP1A_0_60
            } else if hz < 420e6 {
                RSP1A_60_420
            } else if hz < 1000e6 {
                RSP1A_420_1000
            } else {
                RSP1A_1000_2000
            }
        }
        Model::Rsp2 => {
            if hiz && hz < 60e6 {
                HIZ
            } else if hz < 420e6 {
                RSP2_0_420
            } else if hz < 1000e6 {
                RSP2_420_1000
            } else {
                RSP2_1000_2000
            }
        }
        Model::RspDx | Model::RspDxR2 => {
            if hz < 12e6 {
                RSPDX_0_12
            } else if hz < 50e6 {
                RSPDX_12_50
            } else if hz < 60e6 {
                RSPDX_50_60
            } else if hz < 250e6 {
                RSPDX_60_250
            } else if hz < 420e6 {
                RSPDX_250_420
            } else if hz < 1000e6 {
                RSPDX_420_1000
            } else {
                RSPDX_1000_2000
            }
        }
    }
}

/// An LNA state's gain reduction (dB); None for a state the model has not there.
pub fn lna_gr_db(m: Model, hiz: bool, hz: f64, state: u8) -> Option<u8> {
    lna_table(m, hiz, hz).get(state as usize).copied()
}

/// The LNA state to set for one asked for (None: the model's default on HF): no higher than ubersdr-skimmer's
/// highest for the model, nor than the last state the model has there.
pub fn lna_state_for(m: Model, hiz: bool, hz: f64, asked: Option<u8>) -> u8 {
    let last = (lna_table(m, hiz, hz).len() - 1) as u8;
    match asked {
        Some(s) => s.min(max_lna(m, hiz, hz)).min(last),
        None => default_lna(m, hiz).min(last),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Model; 7] =
        [Model::Rsp1, Model::Rsp1a, Model::Rsp1b, Model::Rsp2, Model::RspDuo, Model::RspDx, Model::RspDxR2];

    #[test]
    fn models_by_hardware_id_usb_product_and_name() {
        assert_eq!(Model::of_hw(255), Model::Rsp1a);
        assert_eq!(Model::of_hw(1), Model::Rsp1);
        assert_eq!(Model::of_hw(2), Model::Rsp2);
        assert_eq!(Model::of_hw(3), Model::RspDuo);
        assert_eq!(Model::of_hw(4), Model::RspDx);
        assert_eq!(Model::of_hw(6), Model::Rsp1b);
        assert_eq!(Model::of_hw(7), Model::RspDxR2);
        assert_eq!(Model::of_hw(9), Model::Unknown);
        assert_eq!(Model::of_pid(0x3020), Model::RspDuo);
        assert_eq!(Model::of_pid(0x2500), Model::Rsp1);
        assert_eq!(Model::of_pid(0x3000), Model::Rsp1a);
        assert_eq!(Model::of_pid(0x3010), Model::Rsp2);
        assert_eq!(Model::of_pid(0x3030), Model::RspDx);
        assert_eq!(Model::of_pid(0x3050), Model::Rsp1b);
        assert_eq!(Model::of_pid(0x3060), Model::RspDxR2);
        assert_eq!(Model::of_pid(0x1234), Model::Unknown);
        let names: Vec<_> = ALL.iter().map(|m| m.name()).collect();
        assert_eq!(names, ["RSP1", "RSP1A", "RSP1B", "RSP2", "RSPduo", "RSPdx", "RSPdx-R2"]);
        assert_eq!(Model::Unknown.name(), "SDRplay RSP");
        for m in ALL {
            assert_eq!(Model::from_name(m.name()), m);
        }
        assert_eq!(Model::from_name("rspduo"), Model::RspDuo);
        assert_eq!(Model::RspDuo.tuners(), 2);
        assert_eq!(Model::RspDx.tuners(), 1);
    }

    #[test]
    fn ports_as_the_skimmer_has_them() {
        let words = |m, t| ports(m, t).iter().map(|p| p.antenna.word()).collect::<Vec<_>>().join(",");
        assert_eq!(words(Model::Rsp2, 1), "A,B,hiz");
        assert_eq!(words(Model::RspDuo, 1), "A,hiz");
        assert_eq!(words(Model::RspDuo, 2), "A");
        assert_eq!(words(Model::RspDx, 1), "A,B,C");
        assert_eq!(words(Model::RspDxR2, 1), "A,B,C");
        for m in [Model::Rsp1, Model::Rsp1a, Model::Rsp1b] {
            assert_eq!(words(m, 1), "A");
        }
        let labels = |m, t| ports(m, t).iter().map(|p| p.label.clone()).collect::<Vec<_>>().join(",");
        assert_eq!(labels(Model::Rsp2, 1), "A,B,Hi-Z");
        assert_eq!(labels(Model::RspDx, 1), "A,B,C");
        assert_eq!(labels(Model::RspDuo, 1), "50 Ω,Hi-Z");
        assert_eq!(labels(Model::RspDuo, 2), "50 Ω");
        assert_eq!(labels(Model::Rsp1b, 1), "A");
        assert_eq!(ports(Model::RspDuo, 1)[1].max_hz, 60e6);
        assert_eq!(ports(Model::Rsp2, 1)[2].max_hz, 60e6);
        assert_eq!(ports(Model::RspDx, 1)[2].max_hz, 200e6);
        // The skimmer's port_word cases.
        assert_eq!(port(Model::RspDuo, 1, None).unwrap().antenna, Antenna::A);
        assert_eq!(port(Model::RspDuo, 1, Antenna::from_word("HiZ")).unwrap().antenna, Antenna::HiZ);
        assert!(port(Model::RspDuo, 2, Some(Antenna::HiZ)).is_none());
        assert_eq!(port(Model::RspDx, 1, Antenna::from_word("c")).unwrap().antenna, Antenna::C);
        assert!(port(Model::Rsp1a, 1, Some(Antenna::B)).is_none());
        assert_eq!(port(Model::Rsp2, 1, Antenna::from_word("b")).unwrap().antenna, Antenna::B);
        assert_eq!(Antenna::from_word("d"), None);
    }

    #[test]
    fn bias_t_where_the_model_has_one() {
        assert!(!Model::Rsp1.has_bias_t(1));
        assert!(Model::Rsp1a.has_bias_t(1));
        assert!(!Model::RspDuo.has_bias_t(1));
        assert!(Model::RspDuo.has_bias_t(2));
        assert!(Model::RspDx.has_bias_t(1));
    }

    #[test]
    fn default_and_highest_lna_states_as_the_skimmer_has_them() {
        let d: Vec<u8> = ALL.iter().map(|&m| default_lna(m, false)).collect();
        assert_eq!(d, [1, 2, 2, 2, 2, 4, 4]);
        let hf: Vec<u8> = ALL.iter().map(|&m| max_lna(m, false, 14e6)).collect();
        assert_eq!(hf, [3, 6, 6, 8, 6, 18, 18]);
        let vhf: Vec<u8> = ALL.iter().map(|&m| max_lna(m, false, 100e6)).collect();
        assert_eq!(vhf, [3, 9, 9, 8, 9, 18, 18]);
        assert_eq!(max_lna(Model::Rsp1b, false, 55e6), 9);
        assert_eq!(max_lna(Model::Rsp1a, false, 55e6), 6);
        assert_eq!(max_lna(Model::Rsp2, true, 7e6), 4);
        assert_eq!(max_lna(Model::RspDuo, true, 7e6), 4);
        assert_eq!(max_lna(Model::Unknown, false, 7e6), 3);
    }

    #[test]
    fn lna_tables_as_the_specification_gives_them() {
        assert_eq!(lna_table(Model::Rsp1, false, 14e6), [0, 24, 19, 43]);
        assert_eq!(lna_table(Model::Rsp1, false, 500e6), [0, 7, 19, 26]);
        assert_eq!(lna_table(Model::Rsp1, false, 1500e6), [0, 5, 19, 24]);
        assert_eq!(lna_table(Model::Rsp1a, false, 14e6), [0, 6, 12, 18, 37, 42, 61]);
        assert_eq!(lna_table(Model::Rsp1a, false, 55e6), [0, 6, 12, 18, 37, 42, 61]);
        assert_eq!(lna_table(Model::Rsp1b, false, 55e6), [0, 6, 12, 18, 20, 26, 32, 38, 57, 62]);
        assert_eq!(lna_table(Model::Rsp1b, false, 49e6).len(), 7);
        assert_eq!(lna_table(Model::Rsp1a, false, 100e6), [0, 6, 12, 18, 20, 26, 32, 38, 57, 62]);
        assert_eq!(lna_table(Model::Rsp1a, false, 500e6), [0, 7, 13, 19, 20, 27, 33, 39, 45, 64]);
        // 1000 MHz exactly counts as L-band.
        assert_eq!(lna_table(Model::Rsp1a, false, 1000e6), [0, 6, 12, 20, 26, 32, 38, 43, 62]);
        assert_eq!(lna_table(Model::Rsp2, false, 14e6), [0, 10, 15, 21, 24, 34, 39, 45, 64]);
        assert_eq!(lna_table(Model::Rsp2, true, 14e6), [0, 6, 12, 18, 37]);
        assert_eq!(lna_table(Model::Rsp2, false, 500e6), [0, 7, 10, 17, 22, 41]);
        assert_eq!(lna_table(Model::Rsp2, false, 1500e6), [0, 5, 21, 15, 15, 34]);
        assert_eq!(lna_table(Model::RspDuo, true, 7e6), [0, 6, 12, 18, 37]);
        assert_eq!(lna_table(Model::RspDuo, false, 7e6), [0, 6, 12, 18, 37, 42, 61]);
        assert_eq!(lna_table(Model::RspDx, false, 7e6).len(), 19);
        assert_eq!(lna_table(Model::RspDx, false, 14e6).len(), 20);
        assert_eq!(lna_table(Model::RspDx, false, 51e6).len(), 25);
        assert_eq!(lna_table(Model::RspDx, false, 100e6).len(), 27);
        assert_eq!(lna_table(Model::RspDx, false, 300e6).len(), 28);
        assert_eq!(lna_table(Model::RspDx, false, 500e6).len(), 21);
        assert_eq!(lna_table(Model::RspDxR2, false, 1500e6).len(), 19);
        // The header's state counts (RSPDX_NUM_LNA_STATES 28, _AMPORT2_0_12 19, _AMPORT2_12_50 20,
        // _AMPORT2_50_60 25, _VHF_BAND3 27, _420MHZ 21, _LBAND 19; RSPIA 10/7/9; RSPII 9/5/6; RSPDUO 10/5/7/9).
        let longest = ALL.iter().map(|&m| lna_table(m, false, 300e6).len()).max();
        assert_eq!(longest, Some(28));
        assert_eq!(lna_gr_db(Model::RspDuo, false, 14e6, 4), Some(37));
        assert_eq!(lna_gr_db(Model::RspDuo, false, 14e6, 7), None);
        assert_eq!(lna_gr_db(Model::RspDx, false, 7e6, 6), Some(24));
    }

    #[test]
    fn every_table_starts_at_zero_and_the_skimmers_highest_state_is_in_it_on_hf() {
        for m in ALL {
            for hiz in [false, true] {
                for hz in [0.2e6, 1.8e6, 3.5e6, 7e6, 10e6, 14e6, 21e6, 28e6, 49e6, 50.1e6, 59e6] {
                    let t = lna_table(m, hiz, hz);
                    assert_eq!(t[0], 0);
                    let hiz_here = hiz && matches!(m, Model::Rsp2 | Model::RspDuo);
                    assert!(
                        (max_lna(m, hiz_here, hz) as usize) < t.len(),
                        "{} {hz}: highest state {} of {}",
                        m.name(),
                        max_lna(m, hiz_here, hz),
                        t.len()
                    );
                    assert!((default_lna(m, hiz_here) as usize) < t.len());
                }
            }
        }
    }

    #[test]
    fn an_lna_state_asked_for_is_kept_within_the_model() {
        assert_eq!(lna_state_for(Model::RspDuo, false, 14e6, None), 2);
        assert_eq!(lna_state_for(Model::RspDuo, false, 14e6, Some(4)), 4);
        assert_eq!(lna_state_for(Model::RspDuo, false, 14e6, Some(9)), 6);
        assert_eq!(lna_state_for(Model::RspDuo, true, 14e6, Some(9)), 4);
        assert_eq!(lna_state_for(Model::Rsp1, false, 14e6, Some(27)), 3);
        assert_eq!(lna_state_for(Model::RspDx, false, 14e6, Some(27)), 18);
        // Above the skimmer's bands: no higher than the band has (RSP1A's L-band: 9 states).
        assert_eq!(lna_state_for(Model::Rsp1a, false, 1500e6, Some(9)), 8);
    }
}
