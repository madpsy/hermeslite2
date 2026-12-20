//! Slice planning as kbridge decides it (`slice_request_one` in `bridge/kbridge.c`): the decimation R a width gets,
//! the rate, what a slice costs on the links at a bit depth, and whether a set of slices fits the box's budgets.
//! kbridge decides with its nominal ADC clock ([`Board::adc_hz`]); the true rate is the measured clock over 2R.

use crate::wire::{ADC_NOMINAL_HZ, Route, bits_per_sample, valid_bits};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Which board a kbridge runs on (its info's `board`): a KiwiSDR (BeagleBone) or a FlyDog SDR (Raspberry Pi).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BoardKind {
    #[default]
    KiwiSdr,
    FlyDog,
}

/// What the decimation and the tuning range depend on (kbridge's `struct plat`): the nominal ADC clock kbridge tunes,
/// decimates and budgets with, and the largest R on the narrow DDCs (0..narrow_ddcs) and on the others. A kbridge's
/// own is [`crate::Info::hardware`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub kind: BoardKind,
    pub adc_hz: f64,
    pub narrow_max_r: u32,
    pub max_r: u32,
    pub narrow_ddcs: u32,
}

impl Default for Board {
    fn default() -> Self {
        Board::KIWISDR
    }
}

/// The smallest decimation the shared FIR serves (1.48 MHz usable on a KiwiSDR).
pub const MIN_R: u32 = 18;

impl Board {
    /// 66.6666 MHz, 14-bit; R up to 511 on DDCs 0-3, 256 on the rest; 0-30 MHz (kbridge tunes to 33.3).
    pub const KIWISDR: Board =
        Board { kind: BoardKind::KiwiSdr, adc_hz: ADC_NOMINAL_HZ, narrow_max_r: 511, max_r: 256, narrow_ddcs: 4 };
    /// 125 MHz, 16-bit; R up to 1023 on DDCs 0-3, 511 on the rest; 0-62.5 MHz.
    pub const FLYDOG: Board =
        Board { kind: BoardKind::FlyDog, adc_hz: 125e6, narrow_max_r: 1023, max_r: 511, narrow_ddcs: 4 };

    pub fn of(kind: BoardKind) -> Board {
        match kind {
            BoardKind::KiwiSdr => Board::KIWISDR,
            BoardKind::FlyDog => Board::FLYDOG,
        }
    }
    pub fn name(&self) -> &'static str {
        match self.kind {
            BoardKind::KiwiSdr => "KiwiSDR",
            BoardKind::FlyDog => "FlyDog SDR",
        }
    }
    /// The nominal rate at decimation `r` (the true one scales with the measured ADC clock: [`true_rate`]).
    pub fn sample_rate(&self, r: u32) -> f64 {
        self.adc_hz / (2.0 * r as f64)
    }
    /// The decimation kbridge picks for a usable width: R = floor(adc / 2 / (width / 0.8)), the slowest rate whose
    /// flat 80 % holds it, at most `narrow_max_r`; `None` below R 18 (too wide).
    pub fn r_for_width(&self, width_hz: f64) -> Option<u32> {
        let r = (self.adc_hz / 2.0 / (width_hz / 0.8)).floor();
        if r < MIN_R as f64 { None } else { Some(r.min(self.narrow_max_r as f64) as u32) }
    }
    /// The usable width that makes kbridge pick exactly decimation `r` (a hair under, so the floor lands on `r`).
    pub fn width_for_r(&self, r: u32) -> f64 {
        0.8 * self.adc_hz / (2.0 * r as f64) * (1.0 - 1e-9)
    }
    /// The widest usable slice (R 18): 1.48 MHz on a KiwiSDR, 2.78 on a FlyDog.
    pub fn max_width_hz(&self) -> f64 {
        0.8 * self.adc_hz / (2.0 * MIN_R as f64)
    }
    /// The highest centre kbridge takes: Nyquist, in 0.1 MHz (33.3 MHz on a KiwiSDR, 62.5 on a FlyDog).
    pub fn max_center_hz(&self) -> f64 {
        (self.adc_hz / 2.0 / 1e5).floor() * 1e5
    }
    /// The top of what the board's input passes: the KiwiSDR's low-pass filter (~30 MHz), the FlyDog's whole first
    /// Nyquist zone.
    pub fn rf_max_hz(&self) -> f64 {
        match self.kind {
            BoardKind::KiwiSdr => 30e6,
            BoardKind::FlyDog => self.max_center_hz(),
        }
    }
    /// The raw snapshots' rate at kbridge's period `ms` (`snap_set`): 547 chunks of 16 words each period, the
    /// period in whole 65536-tick units.
    pub fn snapshot_bps(&self, ms: f64) -> f64 {
        let per = (ms * 1e-3 * self.adc_hz / 65536.0 + 0.5).floor().clamp(1.0, 65535.0);
        8752.0 * 32.0 / (per * 65536.0 / self.adc_hz)
    }

    /// What kbridge would make of a request for `width_hz` usable at `center_hz`, or why it would refuse it (its
    /// own words, as its `KOS1` would give them). A width of 0 is a retune and has no plan of its own.
    pub fn plan(&self, center_hz: f64, width_hz: f64) -> Result<SlicePlan, PlanError> {
        if width_hz <= 0.0 {
            return Err(PlanError::NoWidth);
        }
        let r = (self.adc_hz / 2.0 / (width_hz / 0.8)).floor();
        if r < MIN_R as f64 {
            return Err(PlanError::TooWide { max_hz: self.max_width_hz() });
        }
        let r = r.min(self.narrow_max_r as f64) as u32;
        let fmax = self.max_center_hz();
        if !(0.0..=fmax).contains(&center_hz) {
            return Err(PlanError::CentreOutside { max_hz: fmax });
        }
        Ok(SlicePlan { r, narrow: r > self.max_r, nominal_rate_hz: self.sample_rate(r) })
    }
}

/// A slice's true rate: the measured ADC clock over 2R.
pub fn true_rate(adc_hz: f64, r: u32) -> f64 {
    adc_hz / (2.0 * r as f64)
}

/// What a slice costs on its link, as kbridge counts it (`ko_ddc_bps`): the nominal rate times the bits a complex
/// sample takes in its 512-bit groups. A 12-bit sample costs 512/21 = 24.38 bits: a 130.2 kS/s slice (R 256) 3.17
/// Mbit/s.
pub fn link_bps(adc_nominal_hz: f64, r: u32, bits: u8) -> f64 {
    adc_nominal_hz / r as f64 / 2.0 * bits_per_sample(bits)
}

/// The DDC's gain from the ADC to the samples this crate gives (full scale 1.0), as an amplitude ratio: a real
/// sinusoid of amplitude `a` (a fraction of the ADC's full scale) at the slice's centre becomes a complex tone of
/// amplitude `a × ddc_gain(r, gain)`. From the gateware (`gateware/stream/wb_ddc.v`): the ADC left-justified to 18
/// bits, mixed with a unity NCO (the real input's half lands at the centre), the CIC's R^5 over its shift
/// 2^(floor(5 log2 R) - 5) = 32 × 2^frac(5 log2 R), the FIR's DC gain 222453 / 2^18 and its output shifted down by
/// 8 - gain into 16 bits: 0.8486 × 2^(frac(5 log2 R) + gain - 2), the same for a 14-bit (KiwiSDR) and a 16-bit
/// (FlyDog) ADC. At gain 0 and R a power of two a full-scale ADC sine reads -13.5 dBFS; each gain step adds 6.02 dB.
pub fn ddc_gain(r: u32, gain: u8) -> f64 {
    let e = 5.0 * (r as f64).log2();
    FIR_DC_GAIN * 2f64.powf(e - e.floor() + gain as f64 - 2.0)
}

/// The CIC-compensating FIR's DC gain (`gateware/stream/wb_fir_coefs.vh`: the coefficients sum to 222453 of 2^18).
pub const FIR_DC_GAIN: f64 = 222_453.0 / 262_144.0;

/// What a request becomes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlicePlan {
    pub r: u32,
    /// R past the board's `max_r`: only DDCs 0..narrow_ddcs take it.
    pub narrow: bool,
    pub nominal_rate_hz: f64,
}

impl SlicePlan {
    /// The usable width: the slice's flat 80 %.
    pub fn usable_hz(&self) -> f64 {
        0.8 * self.nominal_rate_hz
    }
}

/// Why kbridge would refuse a slice.
#[derive(Clone, Debug, PartialEq)]
pub enum PlanError {
    NoWidth,
    TooWide { max_hz: f64 },
    CentreOutside { max_hz: f64 },
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlanError::NoWidth => f.write_str("new slice needs a width"),
            PlanError::TooWide { max_hz } => {
                write!(f, "too wide: max {:.2} MHz usable (R={MIN_R})", max_hz / 1e6)
            }
            PlanError::CentreOutside { max_hz } => write!(f, "centre outside 0..{:.1} MHz", max_hz / 1e6),
        }
    }
}

impl std::error::Error for PlanError {}

/// A box's link budgets (from [`crate::Info::budget`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    pub spi_max_bps: f64,
    /// 0: the lanes are off.
    pub lanes_max_bps: f64,
    pub total_max_bps: f64,
    /// What the raw snapshots take, and on which link.
    pub snapshot_bps: f64,
    pub snapshot_lanes: bool,
    /// The clock kbridge counts rates with.
    pub adc_nominal_hz: f64,
}

/// A slice for the budget check.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Planned {
    pub r: u32,
    pub bits: u8,
    pub route: Route,
}

/// Where the slices went and what each link then carries (bit/s, snapshots included).
#[derive(Clone, Debug, PartialEq)]
pub struct LinkUse {
    /// Per slice, in the order given: true on the lanes.
    pub lanes: Vec<bool>,
    pub spi_bps: f64,
    pub lanes_bps: f64,
}

impl LinkUse {
    pub fn total_bps(&self) -> f64 {
        self.spi_bps + self.lanes_bps
    }
}

/// Why a set of slices does not fit, in kbridge's words for the slice that did not.
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetError {
    /// The slice (index in the order given) kbridge would refuse.
    pub index: usize,
    pub reason: String,
}

impl fmt::Display for BudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "slice {}: {}", self.index, self.reason)
    }
}

impl std::error::Error for BudgetError {}

impl Budget {
    /// Whether these slices fit, placed one at a time in order as kbridge places requests: the total first ("over
    /// budget"), then a link (an explicit route is kept; auto takes the emptier link, else the other one; if neither
    /// has room, an earlier auto slice moves to the other link when that makes room, as kbridge moves one). Slices
    /// the box already carries for others (kweb's) are not counted: the host's requests take their room.
    pub fn check(&self, slices: &[Planned]) -> Result<LinkUse, BudgetError> {
        let (mut spi, mut lan) = if self.snapshot_lanes { (0.0, self.snapshot_bps) } else { (self.snapshot_bps, 0.0) };
        let mut placed: Vec<(bool, f64, bool)> = Vec::new(); // (on the lanes, bit/s, pinned)
        let err = |index: usize, reason: String| BudgetError { index, reason };
        for (i, s) in slices.iter().enumerate() {
            let bits = if valid_bits(s.bits) { s.bits } else { 12 };
            let need = link_bps(self.adc_nominal_hz, s.r.max(1), bits);
            let tot = spi + lan;
            if tot + need > self.total_max_bps {
                return Err(err(
                    i,
                    format!(
                        "over budget: {:.1} + {:.1} > {:.0} Mbit/s",
                        tot / 1e6,
                        need / 1e6,
                        self.total_max_bps / 1e6
                    ),
                ));
            }
            if s.route == Route::Lanes && self.lanes_max_bps <= 0.0 {
                return Err(err(i, "the lanes are off ([kbridge] lanes = off): route it to SPI".into()));
            }
            let want_lanes = match s.route {
                Route::Spi => false,
                Route::Lanes => true,
                Route::Auto => lan < spi && self.lanes_max_bps > 0.0,
            };
            let room = |l: bool, spi: f64, lan: f64| {
                if l { lan + need <= self.lanes_max_bps } else { spi + need <= self.spi_max_bps }
            };
            let mut lane = None;
            for (k, l) in [want_lanes, !want_lanes].into_iter().enumerate() {
                if k == 1 && s.route != Route::Auto {
                    break;
                }
                if room(l, spi, lan) {
                    lane = Some(l);
                    break;
                }
            }
            if lane.is_none() && s.route == Route::Auto && self.lanes_max_bps > 0.0 {
                // move the smallest earlier auto slice that makes room to the other link
                let mut best: Option<(usize, f64)> = None;
                for (j, &(from, c, pinned)) in placed.iter().enumerate() {
                    if pinned {
                        continue;
                    }
                    let (f_link, t_link, f_max, t_max) = if from {
                        (lan, spi, self.lanes_max_bps, self.spi_max_bps)
                    } else {
                        (spi, lan, self.spi_max_bps, self.lanes_max_bps)
                    };
                    if f_link - c + need <= f_max && t_link + c <= t_max && best.is_none_or(|(_, bc)| c < bc) {
                        best = Some((j, c));
                    }
                }
                if let Some((j, c)) = best {
                    let from = placed[j].0;
                    placed[j].0 = !from;
                    if from {
                        lan -= c;
                        spi += c;
                    } else {
                        spi -= c;
                        lan += c;
                    }
                    lane = Some(from);
                }
            }
            let Some(l) = lane else {
                return Err(err(
                    i,
                    format!("link full: SPI {:.1} lanes {:.1} Mbit/s + {:.1}", spi / 1e6, lan / 1e6, need / 1e6),
                ));
            };
            if l {
                lan += need;
            } else {
                spi += need;
            }
            placed.push((l, need, s.route != Route::Auto));
        }
        Ok(LinkUse { lanes: placed.iter().map(|p| p.0).collect(), spi_bps: spi, lanes_bps: lan })
    }
}

/// Whether a set of slice decimations fits the box's DDCs: at most `ddcs` slices, and those past `max_r` on the
/// narrow DDCs only. Gives kbridge's words for the first that would be refused.
pub fn check_ddcs(board: &Board, ddcs: u32, rs: &[u32]) -> Result<(), BudgetError> {
    let mut narrow = 0;
    for (i, &r) in rs.iter().enumerate() {
        if i as u32 >= ddcs {
            return Err(BudgetError { index: i, reason: "no DDC free".into() });
        }
        if r > board.max_r {
            narrow += 1;
            if narrow > board.narrow_ddcs {
                return Err(BudgetError {
                    index: i,
                    reason: format!("no narrow-capable DDC (0..{}) free", board.narrow_ddcs.saturating_sub(1)),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_round_trip_to_r() {
        let k = Board::KIWISDR;
        for r in [18u32, 53, 59, 76, 88, 133, 138, 140, 256, 277, 511] {
            assert_eq!(k.r_for_width(k.width_for_r(r)), Some(r), "R {r}");
        }
        assert_eq!(k.r_for_width(2e6), None);
        assert_eq!(k.r_for_width(1000.0), Some(511));
        let f = Board::FLYDOG;
        for r in [18u32, 100, 142, 256, 511, 512, 961, 1023] {
            assert_eq!(f.r_for_width(f.width_for_r(r)), Some(r), "R {r}");
        }
        assert_eq!(f.r_for_width(52e3), Some(961));
        assert_eq!(f.r_for_width(1000.0), Some(1023));
        assert_eq!(f.r_for_width(2e6), Some(25));
        assert_eq!(f.r_for_width(3e6), None);
    }

    /// The slices the C clients ask for, as kbridge plans them (ko_source.c's table).
    #[test]
    fn kbridge_plans() {
        let k = Board::KIWISDR;
        let p = k.plan(909e3, 104e3).unwrap();
        assert_eq!((p.r, p.narrow), (256, false));
        assert!((p.nominal_rate_hz - 130_208.2).abs() < 0.1);
        for (w, r, narrow) in [(48e3, 511, true), (96e3, 277, true), (192e3, 138, false), (384e3, 69, false)] {
            let p = k.plan(7e6, w).unwrap();
            assert_eq!((p.r, p.narrow), (r, narrow), "{w}");
        }
        assert_eq!(k.plan(7e6, 2e6).unwrap_err().to_string(), "too wide: max 1.48 MHz usable (R=18)");
        assert_eq!(k.plan(34e6, 10e3).unwrap_err().to_string(), "centre outside 0..33.3 MHz");
        assert_eq!(k.plan(-1.0, 10e3).unwrap_err().to_string(), "centre outside 0..33.3 MHz");
        assert_eq!(k.plan(7e6, 0.0).unwrap_err(), PlanError::NoWidth);
        assert_eq!(Board::FLYDOG.plan(50e6, 2e6).unwrap().r, 25);
        // the true rate from the measured clock
        assert!((true_rate(66_666_368.2, 256) - 130_207.75).abs() < 0.01);
    }

    #[test]
    fn board_figures() {
        let (k, f) = (Board::KIWISDR, Board::FLYDOG);
        assert_eq!((k.max_center_hz(), f.max_center_hz()), (33.3e6, 62.5e6));
        assert_eq!((k.rf_max_hz(), f.rf_max_hz()), (30e6, 62.5e6));
        assert!((k.max_width_hz() - 1.4815e6).abs() < 100.0 && (f.max_width_hz() - 2.7778e6).abs() < 100.0);
        assert!((k.sample_rate(511) - 65_231.5).abs() < 0.1 && (f.sample_rate(961) - 65_036.4).abs() < 0.1);
        // kbridge's snapshot rate at 100 ms: the user's box says 2793094
        assert_eq!(k.snapshot_bps(100.0).round(), 2_793_094.0);
        assert_eq!((f.snapshot_bps(100.0) / 1e3).round(), 2797.0);
    }

    #[test]
    fn link_costs() {
        // 12 bits: 24.38 bits a sample; R 256 (130.2 kS/s): 3.17 Mbit/s
        let c = link_bps(ADC_NOMINAL_HZ, 256, 12);
        assert!((c - 130_208.203_125 * 512.0 / 21.0).abs() < 1e-6);
        assert!((c / 1e6 - 3.1746).abs() < 1e-4);
        for (bits, s) in [(8u8, 31.0), (10, 25.0), (14, 18.0), (16, 15.0)] {
            assert!((link_bps(ADC_NOMINAL_HZ, 100, bits) - ADC_NOMINAL_HZ / 200.0 * 512.0 / s).abs() < 1e-6);
        }
    }

    #[test]
    fn the_ddc_gain() {
        // R 256 (5 log2 R = 40: no fraction), gain 0: 0.8486 / 4; gain 2: 0.8486; gain 4: 3.39 (saturates at full
        // ADC scale)
        assert!((ddc_gain(256, 0) - FIR_DC_GAIN / 4.0).abs() < 1e-12);
        assert!((20.0 * ddc_gain(256, 0).log10() + 13.47).abs() < 0.01);
        assert!((ddc_gain(256, 2) - FIR_DC_GAIN).abs() < 1e-12);
        assert!((ddc_gain(256, 4) / ddc_gain(256, 0) - 16.0).abs() < 1e-12);
        // R 87: 5 log2 87 = 32.21: 2^0.21 more
        let e = 5.0 * 87f64.log2();
        assert!((ddc_gain(87, 0) / ddc_gain(256, 0) - 2f64.powf(e - e.floor())).abs() < 1e-12);
    }

    fn kiwi_budget() -> Budget {
        Budget {
            spi_max_bps: 39e6,
            lanes_max_bps: 45e6,
            total_max_bps: 84e6,
            snapshot_bps: 2_793_094.0,
            snapshot_lanes: false,
            adc_nominal_hz: ADC_NOMINAL_HZ,
        }
    }

    #[test]
    fn budgets() {
        let b = kiwi_budget();
        // one 909 kHz slice: on the lanes (emptier: the snapshots are on SPI)
        let u = b.check(&[Planned { r: 256, bits: 12, route: Route::Auto }]).unwrap();
        assert_eq!(u.lanes, vec![true]);
        assert!((u.spi_bps - 2_793_094.0).abs() < 1e-6);
        // 13 slices at R 69 (483 kS/s, 11.8 Mbit/s): the 7th takes the total past 84
        let s = vec![Planned { r: 69, bits: 12, route: Route::Auto }; 13];
        let e = b.check(&s).unwrap_err();
        assert_eq!(e.index, 6);
        assert!(e.reason.starts_with("over budget: 73.5 + 11.8 > 84 Mbit/s"), "{}", e.reason);
        // explicit SPI fills SPI: "link full"
        let s = vec![Planned { r: 69, bits: 12, route: Route::Spi }; 4];
        let e = b.check(&s).unwrap_err();
        assert_eq!(e.index, 3);
        assert!(e.reason.starts_with("link full: SPI 38.1 lanes 0.0 Mbit/s + 11.8"), "{}", e.reason);
        // lanes off
        let mut off = b;
        off.lanes_max_bps = 0.0;
        off.total_max_bps = 39e6;
        let e = off.check(&[Planned { r: 256, bits: 12, route: Route::Lanes }]).unwrap_err();
        assert_eq!(e.reason, "the lanes are off ([kbridge] lanes = off): route it to SPI");
        assert_eq!(off.check(&[Planned { r: 256, bits: 12, route: Route::Auto }]).unwrap().lanes, vec![false]);
    }

    /// Neither link has room for the next auto slice though the total does: an earlier auto slice moves over.
    #[test]
    fn a_slice_moves_to_make_room() {
        let mut b = kiwi_budget();
        b.snapshot_bps = 0.0;
        b.spi_max_bps = 20e6;
        b.lanes_max_bps = 20e6;
        b.total_max_bps = 40e6;
        let c = link_bps(ADC_NOMINAL_HZ, 69, 12); // 11.79 Mbit/s
        let small = link_bps(ADC_NOMINAL_HZ, 256, 12); // 3.17
        let s = [
            Planned { r: 69, bits: 12, route: Route::Spi },   // SPI 11.8
            Planned { r: 256, bits: 12, route: Route::Auto }, // lanes 3.2
            Planned { r: 69, bits: 12, route: Route::Lanes }, // lanes 15.0
            Planned { r: 69, bits: 12, route: Route::Auto },  // neither: SPI 23.6, lanes 26.8; move the 3.2 to SPI?
        ];
        // SPI 11.8 + 3.2 = 15.0 <= 20 and then lanes 11.8 + 11.8 = 23.6 > 20: no; nothing else to move: refused
        let e = b.check(&s).unwrap_err();
        assert_eq!(e.index, 3);
        // with room for the small one on SPI and the new one on the lanes once it has gone
        b.lanes_max_bps = 2.0 * c + 0.5e6;
        b.spi_max_bps = c + small + 0.5e6;
        let u = b.check(&s).unwrap();
        assert_eq!(u.lanes, vec![false, false, true, true]);
    }

    #[test]
    fn ddcs() {
        let k = Board::KIWISDR;
        assert!(check_ddcs(&k, 13, &[511, 511, 277, 511]).is_ok());
        let e = check_ddcs(&k, 13, &[511, 511, 277, 511, 300]).unwrap_err();
        assert_eq!((e.index, e.reason.as_str()), (4, "no narrow-capable DDC (0..3) free"));
        let e = check_ddcs(&k, 2, &[100, 100, 100]).unwrap_err();
        assert_eq!((e.index, e.reason.as_str()), (2, "no DDC free"));
    }
}
