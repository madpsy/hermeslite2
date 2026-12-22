//! The open-collector outputs (the I/O header's OC pins 1–7; bit n = pin n + 1): a filter board's relays, an
//! amplifier's or antenna switch's band inputs. A code for receive (command 0x00) and one for transmit (0x35, the
//! gateware switches to it at key-on and back after key-off).

use crate::bands::{self, FilterBoard};
use std::collections::BTreeMap;

/// The receive filters a filter board selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RxFilter {
    /// Fit every receiver: the high-pass unless one is below 3 MHz, and the lowest low-pass that passes the
    /// highest (the best protection that loses no receiver).
    Auto,
    /// The operating band's own: its low-pass, and the high-pass above 160 m (the sharpest; other bands' receivers
    /// are cut).
    Band,
    /// No filter switched in for receive.
    Off,
    /// As chosen: the high-pass or not, and one low-pass or none (`OcConfig::rx_hpf`, `rx_lpf`). The default, with
    /// neither: nothing filters receive until the operator picks a filter or Auto or Band.
    #[default]
    Manual,
}

/// A band's pins, in place of what's worked out (a field left out keeps that).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BandOc {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rx: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tx: Option<u8>,
    /// The I/O board's receive and transmit antennas (1–3; default 1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ant_rx: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ant_tx: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct OcConfig {
    pub rx_filter: RxFilter,
    /// Manual receive filters: the high-pass, and a low-pass (its code, one of `N2ADR_LPFS`; 0: none).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rx_hpf: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub rx_lpf: u8,
    /// By band name (`BANDS`; "gen": outside them all).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub bands: BTreeMap<String, BandOc>,
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

/// The bands the pins can be set for (generous edges: every region's), and "gen" for anywhere else.
pub const BANDS: &[(&str, f64, f64)] = &[
    ("160m", 1.8e6, 2.0e6),
    ("80m", 3.5e6, 4.0e6),
    ("60m", 5.25e6, 5.45e6),
    ("40m", 7.0e6, 7.3e6),
    ("30m", 10.1e6, 10.15e6),
    ("20m", 14.0e6, 14.35e6),
    ("17m", 18.068e6, 18.168e6),
    ("15m", 21.0e6, 21.45e6),
    ("12m", 24.89e6, 24.99e6),
    ("11m", 26.96e6, 27.99625e6),
    ("10m", 28.0e6, 29.7e6),
];

pub const GENERAL: &str = "gen";

pub fn band_name(hz: f64) -> &'static str {
    BANDS.iter().find(|&&(_, lo, hi)| hz >= lo && hz <= hi).map_or(GENERAL, |b| b.0)
}

/// The N2ADR board's receive high-pass (pin 7): 5th order (1500 p, 1.8 µH, 680 p, 1.8 µH, 1500 p), 3 dB down at
/// 2.5 MHz, 15 dB at 1.9 MHz, 18 dB at 1.8 MHz, flat (0.2 dB) from 3 MHz. Its corner, and from where the automatic
/// and band filters put it in (below it, a receiver would lose something).
pub const N2ADR_HPF: u8 = 0x40;
pub const HPF_CORNER_HZ: f64 = 2.5e6;
pub const HPF_BELOW_HZ: f64 = 3.0e6;

/// The N2ADR board's low-passes: a name, the top of what each passes, its pin.
pub const N2ADR_LPFS: &[(&str, f64, u8)] = &[
    ("160 m", 2.0e6, 0x01),
    ("80 m", 4.0e6, 0x02),
    ("60/40 m", 7.3e6, 0x04),
    ("30/20 m", 14.35e6, 0x08),
    ("17/15 m", 21.45e6, 0x10),
    ("12/10 m", 29.7e6, 0x20),
];

/// The pins a filter board drives (its relays): the filters' only, never a band's or a transverter's to set.
pub fn board_pins(board: FilterBoard) -> u8 {
    match board {
        FilterBoard::None => 0,
        FilterBoard::N2adr => 0x7f,
    }
}

/// A diversity partner's receive code: its filter board's pins as the radio it partners has them (`lead`, on a board
/// of the same kind: the two radios' filters must match), the rest its own. On another kind of board it keeps its
/// own (they can't match).
pub fn follow_code(own: u8, board: FilterBoard, lead: u8, lead_board: FilterBoard) -> u8 {
    if board != lead_board {
        return own;
    }
    let mask = board_pins(board);
    ((lead & mask) | (own & !mask)) & 0x7f
}

/// What a receive code lets through, Hz: below `lo` and above `hi` cut (0 and infinity: nothing cut).
pub fn rx_passband(board: FilterBoard, code: u8) -> (f64, f64) {
    if board != FilterBoard::N2adr {
        return (0.0, f64::INFINITY);
    }
    let lo = if code & N2ADR_HPF != 0 { HPF_CORNER_HZ } else { 0.0 };
    let hi = N2ADR_LPFS.iter().filter(|l| code & l.2 != 0).map(|l| l.1).fold(f64::INFINITY, f64::min);
    (lo, hi)
}

/// The receive filters' code.
fn rx_filters(board: FilterBoard, cfg: &OcConfig, op_hz: f64, rx_hz: &[f64]) -> u8 {
    if board != FilterBoard::N2adr {
        return 0;
    }
    match cfg.rx_filter {
        RxFilter::Off => 0,
        RxFilter::Manual => (if cfg.rx_hpf { N2ADR_HPF } else { 0 }) | (cfg.rx_lpf & 0x3f),
        RxFilter::Band => {
            bands::tx_filter(board, op_hz).unwrap_or(0) | if op_hz > HPF_BELOW_HZ { N2ADR_HPF } else { 0 }
        }
        RxFilter::Auto => {
            let hz: Vec<f64> = if rx_hz.is_empty() { vec![op_hz] } else { rx_hz.to_vec() };
            let lo = hz.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = hz.iter().copied().fold(0.0, f64::max);
            bands::tx_filter(board, hi).unwrap_or(0) | if lo >= HPF_BELOW_HZ { N2ADR_HPF } else { 0 }
        }
    }
}

/// The receive code: the board's pins its filters (as chosen), the rest a transverter's own (`own`), else the
/// operating band's.
pub fn rx_code(board: FilterBoard, cfg: &OcConfig, op_hz: f64, rx_hz: &[f64], own: Option<u8>) -> u8 {
    let mask = board_pins(board);
    let own = own.or_else(|| cfg.bands.get(band_name(op_hz)).and_then(|b| b.rx)).unwrap_or(0);
    ((rx_filters(board, cfg, op_hz, rx_hz) & mask) | (own & !mask)) & 0x7f
}

/// The transmit code: the board's pins always its low-pass for the frequency (nothing set anywhere replaces it),
/// the rest a transverter's own (`own`), else the band's. None: the board has no filter for it (transmit refused).
pub fn tx_code(board: FilterBoard, cfg: &OcConfig, hz: f64, own: Option<u8>) -> Option<u8> {
    let filter = bands::tx_filter(board, hz)?;
    let mask = board_pins(board);
    let own = own.or_else(|| cfg.bands.get(band_name(hz)).and_then(|b| b.tx)).unwrap_or(0);
    Some(((filter & mask) | (own & !mask)) & 0x7f)
}

/// A transverter: an IF window on the HL2 (its RF the IF plus the offset), its own pins while it's in use (RF
/// switching, its band line), the 4-bit drive's ceiling, and whether the HL2's PA is in the path (most take the
/// low-level output).
#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Transverter {
    pub name: String,
    /// The RF at the IF window's start, Hz.
    pub rf_hz: f64,
    /// The IF window: its start and width, Hz.
    pub if_hz: f64,
    pub width_hz: f64,
    pub rx_oc: u8,
    pub tx_oc: u8,
    pub max_drive: u8,
    pub pa: bool,
}

impl Transverter {
    pub fn covers(&self, lo: f64, hi: f64) -> bool {
        lo >= self.if_hz && hi <= self.if_hz + self.width_hz
    }

    pub fn offset_hz(&self) -> f64 {
        self.rf_hz - self.if_hz
    }
}

/// What's wrong with a list of transverters, if anything.
pub fn check_transverters(list: &[Transverter]) -> Result<(), String> {
    if list.len() > 8 {
        return Err("transverters: eight at most".into());
    }
    for (i, x) in list.iter().enumerate() {
        let n = x.name.trim();
        if n.is_empty() || n.chars().count() > 16 {
            return Err("transverter names: 1–16 characters".into());
        }
        if list[..i].iter().any(|y| y.name.trim() == n) {
            return Err(format!("transverter \"{n}\" twice"));
        }
        if !(x.if_hz > 0.0 && x.width_hz > 0.0 && x.if_hz + x.width_hz <= 38.4e6) {
            return Err(format!("{n}: the IF window must lie within 0–38.4 MHz"));
        }
        if !(x.rf_hz > 0.0 && x.rf_hz < 300e9) {
            return Err(format!("{n}: the RF must be above 0"));
        }
        if x.rx_oc > 0x7f || x.tx_oc > 0x7f || x.max_drive > 15 {
            return Err(format!("{n}: pins 0–0x7f, drive 0–15"));
        }
    }
    Ok(())
}

/// What's wrong with a configuration, if anything.
pub fn check(cfg: &OcConfig) -> Result<(), String> {
    if cfg.rx_lpf != 0 && !N2ADR_LPFS.iter().any(|l| l.2 == cfg.rx_lpf) {
        return Err(format!("receive low-pass: no filter 0x{:02x}", cfg.rx_lpf));
    }
    for (name, b) in &cfg.bands {
        if name != GENERAL && !BANDS.iter().any(|x| x.0 == name) {
            return Err(format!("OC pins: no band \"{name}\""));
        }
        if b.rx.is_some_and(|c| c > 0x7f) || b.tx.is_some_and(|c| c > 0x7f) {
            return Err(format!("OC pins ({name}): seven pins, 0–0x7f"));
        }
        if [b.ant_rx, b.ant_tx].iter().flatten().any(|a| !(1..=3).contains(a)) {
            return Err(format!("I/O board antennas ({name}): 1–3"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands() {
        assert_eq!(band_name(14.074e6), "20m");
        assert_eq!(band_name(27.185e6), "11m");
        assert_eq!(band_name(9.5e6), GENERAL);
    }

    #[test]
    fn receive_filters() {
        let b = FilterBoard::N2adr;
        // By default: by hand, with nothing chosen: no filter on receive, wherever the receivers are.
        let def = OcConfig::default();
        assert_eq!((def.rx_filter, def.rx_hpf, def.rx_lpf), (RxFilter::Manual, false, 0));
        assert_eq!(rx_code(b, &def, 14.074e6, &[1.84e6, 14.074e6], None), 0);
        let auto = OcConfig { rx_filter: RxFilter::Auto, ..Default::default() };
        // One receiver on 20 m: the 20/30 m low-pass and the high-pass.
        assert_eq!(rx_code(b, &auto, 14.074e6, &[14.074e6], None), 0x48);
        // 40 m and 15 m: the 15 m low-pass passes both.
        assert_eq!(rx_code(b, &auto, 7.074e6, &[7.074e6, 21.074e6], None), 0x50);
        // 160 m too: no high-pass.
        assert_eq!(rx_code(b, &auto, 7.074e6, &[1.84e6, 7.074e6], None), 0x04);
        // Above 29.7 MHz: no low-pass passes it.
        assert_eq!(rx_code(b, &auto, 14.074e6, &[14.074e6, 33.0e6], None), 0x40);
        // No receivers: the operating frequency.
        assert_eq!(rx_code(b, &auto, 3.573e6, &[], None), 0x42);
        let band = OcConfig { rx_filter: RxFilter::Band, ..Default::default() };
        assert_eq!(rx_code(b, &band, 7.074e6, &[7.074e6, 21.074e6], None), 0x44);
        assert_eq!(rx_code(b, &band, 1.84e6, &[1.84e6], None), 0x01);
        let off = OcConfig { rx_filter: RxFilter::Off, ..Default::default() };
        assert_eq!(rx_code(b, &off, 14.074e6, &[14.074e6], None), 0);
        // As chosen: the high-pass alone (wideband), or a low-pass with it or without.
        let man = |hpf, lpf| OcConfig { rx_filter: RxFilter::Manual, rx_hpf: hpf, rx_lpf: lpf, ..Default::default() };
        assert_eq!(rx_code(b, &man(true, 0), 14.074e6, &[1.84e6, 28.074e6], None), 0x40);
        // A diversity partner's receive filters: the radio's on the same board (here the radio has a 14 MHz receiver
        // beside the 909 kHz one: its 20 m low-pass, no high-pass; the partner alone would pick 160 m's); its own on
        // another board, or none.
        let lead = rx_code(b, &auto, 909e3, &[909e3, 14.074e6], None);
        let own = rx_code(b, &auto, 909e3, &[909e3], None);
        assert_ne!(lead, own);
        assert_eq!(lead & N2ADR_HPF, 0, "the high-pass out: a receiver under 3 MHz");
        assert_eq!(follow_code(own, b, lead, b), lead);
        assert_eq!(follow_code(own, FilterBoard::None, lead, b), own);
        assert_eq!(follow_code(0x05, FilterBoard::None, 0x40, FilterBoard::None), 0x05, "no board: its own pins");
        assert_eq!(rx_code(b, &man(true, 0x08), 14.074e6, &[], None), 0x48);
        assert_eq!(rx_code(b, &man(false, 0x01), 1.84e6, &[], None), 0x01);
        assert_eq!(rx_code(b, &man(false, 0), 1.84e6, &[], None), 0);
        assert!(check(&man(true, 0x08)).is_ok());
        assert!(check(&man(true, 0x09)).is_err(), "one low-pass at most");
        // What each lets through.
        assert_eq!(rx_passband(b, 0x48), (HPF_CORNER_HZ, 14.35e6));
        assert_eq!(rx_passband(b, 0x40), (HPF_CORNER_HZ, f64::INFINITY));
        assert_eq!(rx_passband(b, 0x01), (0.0, 2.0e6));
        assert_eq!(rx_passband(FilterBoard::None, 0x48), (0.0, f64::INFINITY));
        // No board: nothing.
        assert_eq!(rx_code(FilterBoard::None, &auto, 14.074e6, &[14.074e6], None), 0);
    }

    #[test]
    fn transverters() {
        let x = Transverter {
            name: "2m".into(),
            rf_hz: 144e6,
            if_hz: 28e6,
            width_hz: 2e6,
            rx_oc: 0x40,
            tx_oc: 0x41,
            max_drive: 4,
            pa: false,
        };
        assert!(x.covers(28.1e6, 28.103e6));
        assert!(!x.covers(29.99e6, 30.01e6));
        assert_eq!(x.offset_hz(), 116e6);
        assert!(check_transverters(&[x.clone()]).is_ok());
        let named = |n: &str| Transverter { name: n.into(), ..x.clone() };
        assert!(check_transverters(&[x.clone(), named("2m")]).is_err(), "twice");
        assert!(check_transverters(&[named("")]).is_err());
        assert!(check_transverters(&[Transverter { if_hz: 38e6, ..x.clone() }]).is_err(), "IF past 38.4 MHz");
        assert!(check_transverters(&[Transverter { max_drive: 16, ..x.clone() }]).is_err());
        assert!(
            check_transverters(
                &vec![x.clone(); 9]
                    .iter()
                    .enumerate()
                    .map(|(i, t)| Transverter { name: format!("t{i}"), ..t.clone() })
                    .collect::<Vec<_>>()
            )
            .is_err()
        );
    }

    #[test]
    fn band_settings() {
        let mut cfg = OcConfig { rx_filter: RxFilter::Auto, ..Default::default() };
        cfg.bands.insert("20m".into(), BandOc { rx: Some(0x01), tx: None, ..Default::default() });
        cfg.bands.insert("40m".into(), BandOc { rx: None, tx: Some(0x24), ..Default::default() });
        // The N2ADR board drives every pin: a band's setting changes none of them, receive or transmit (its
        // transmit pins are always the band's low-pass).
        assert_eq!(rx_code(FilterBoard::N2adr, &cfg, 14.2e6, &[14.2e6], None), 0x48);
        assert_eq!(tx_code(FilterBoard::N2adr, &cfg, 14.2e6, None), Some(0x08));
        assert_eq!(tx_code(FilterBoard::N2adr, &cfg, 7.1e6, None), Some(0x04));
        // Nor a transverter's.
        assert_eq!(tx_code(FilterBoard::N2adr, &cfg, 28.2e6, Some(0x41)), Some(0x20));
        assert_eq!(rx_code(FilterBoard::N2adr, &cfg, 28.2e6, &[28.2e6], Some(0x01)), 0x60);
        // No board: pins as set (a band's, or a transverter's in its place), transmit anywhere.
        assert_eq!(rx_code(FilterBoard::None, &cfg, 14.2e6, &[14.2e6], None), 0x01);
        assert_eq!(tx_code(FilterBoard::None, &cfg, 7.1e6, None), Some(0x24));
        assert_eq!(tx_code(FilterBoard::None, &cfg, 7.1e6, Some(0x41)), Some(0x41));
        assert_eq!(tx_code(FilterBoard::None, &cfg, 10.1e6, None), Some(0));
        // A filter board without a filter for it: refused, a band's setting or not.
        cfg.bands.insert("gen".into(), BandOc { rx: None, tx: Some(0x01), ..Default::default() });
        assert_eq!(tx_code(FilterBoard::N2adr, &cfg, 33.0e6, None), None);
        assert!(check(&cfg).is_ok());
        cfg.bands.insert("2m".into(), BandOc::default());
        assert!(check(&cfg).is_err());
        cfg.bands.remove("2m");
        cfg.bands.insert("10m".into(), BandOc { rx: Some(0x80), tx: None, ..Default::default() });
        assert!(check(&cfg).is_err());
    }
}
