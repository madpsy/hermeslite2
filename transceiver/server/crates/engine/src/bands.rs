//! Where a radio may transmit, and which low-pass filter covers a frequency.

/// Where TX is allowed (Hz), per IARU region, up to the HL2's 38.4 MHz: the amateur HF bands and the CB bands, the
/// latter to their channels' edges (±5 kHz of the outer channels): the 40 channels of the EU (CEPT), the USA and
/// Australia (26.965–27.405 MHz) in every region, and the UK's (27/81, 27.60125–27.99125 MHz) in Region 1. 60 m is
/// the WRC-15 band (Region 2 and 3 administrations differ).
pub fn bands(region: u8) -> &'static [(f64, f64)] {
    const R1: &[(f64, f64)] = &[
        (1.810e6, 2.000e6),
        (3.500e6, 3.800e6),
        (5.3515e6, 5.3665e6),
        (7.000e6, 7.200e6),
        (10.100e6, 10.150e6),
        (14.000e6, 14.350e6),
        (18.068e6, 18.168e6),
        (21.000e6, 21.450e6),
        (24.890e6, 24.990e6),
        (26.960e6, 27.410e6),
        (27.59625e6, 27.99625e6),
        (28.000e6, 29.700e6),
    ];
    const R2: &[(f64, f64)] = &[
        (1.800e6, 2.000e6),
        (3.500e6, 4.000e6),
        (5.3305e6, 5.4065e6),
        (7.000e6, 7.300e6),
        (10.100e6, 10.150e6),
        (14.000e6, 14.350e6),
        (18.068e6, 18.168e6),
        (21.000e6, 21.450e6),
        (24.890e6, 24.990e6),
        (26.960e6, 27.410e6),
        (28.000e6, 29.700e6),
    ];
    const R3: &[(f64, f64)] = &[
        (1.800e6, 2.000e6),
        (3.500e6, 3.900e6),
        (5.3515e6, 5.3665e6),
        (7.000e6, 7.300e6),
        (10.100e6, 10.150e6),
        (14.000e6, 14.350e6),
        (18.068e6, 18.168e6),
        (21.000e6, 21.450e6),
        (24.890e6, 24.990e6),
        (26.960e6, 27.410e6),
        (28.000e6, 29.700e6),
    ];
    match region {
        2 => R2,
        3 => R3,
        _ => R1,
    }
}

/// National additions to the region's table, by ISO country code. GB: the UK's 60 m segments (Ofcom, 5.2585–5.4065
/// MHz in eleven pieces, wider than the WRC-15 band).
pub fn national(country: &str) -> &'static [(f64, f64)] {
    const GB: &[(f64, f64)] = &[
        (5.2585e6, 5.2640e6),
        (5.2760e6, 5.2840e6),
        (5.2885e6, 5.2920e6),
        (5.2980e6, 5.3070e6),
        (5.3130e6, 5.3230e6),
        (5.3330e6, 5.3380e6),
        (5.3540e6, 5.3580e6),
        (5.3620e6, 5.3745e6),
        (5.3780e6, 5.3820e6),
        (5.3950e6, 5.4015e6),
        (5.4035e6, 5.4065e6),
    ];
    match country.to_ascii_uppercase().as_str() {
        "GB" | "UK" => GB,
        _ => &[],
    }
}

/// Whether the whole emission [lo, hi] is inside one allowed segment.
pub fn allowed(region: u8, country: &str, lo: f64, hi: f64) -> bool {
    bands(region).iter().chain(national(country)).any(|&(a, b)| lo >= a && hi <= b)
}

/// The band (index into `bands`) holding the whole emission [lo, hi], if any.
pub fn band_of(region: u8, lo: f64, hi: f64) -> Option<usize> {
    bands(region).iter().position(|&(a, b)| lo >= a && hi <= b)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilterBoard {
    /// No switched filters: TX on any band, harmonics unfiltered (the radio's own low-pass only).
    #[default]
    None,
    /// The N2ADR board: a low-pass per band pair, switched by the OC pins.
    N2adr,
}

/// The TX OC code for a frequency: the low-pass that covers it (never the receive high-pass). None: no filter on
/// the board covers it (TX refused).
pub fn tx_filter(board: FilterBoard, hz: f64) -> Option<u8> {
    match board {
        FilterBoard::None => Some(0),
        FilterBoard::N2adr => {
            [(2.0e6, 0x01), (4.0e6, 0x02), (7.3e6, 0x04), (14.35e6, 0x08), (21.45e6, 0x10), (29.7e6, 0x20)]
                .iter()
                .find(|&&(top, _)| hz <= top)
                .map(|&(_, c)| c)
        }
    }
}

/// A low-pass group: switching between groups needs the relays (refused while keyed).
pub fn filter_group(board: FilterBoard, hz: f64) -> u8 {
    tx_filter(board, hz).unwrap_or(0xff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cb_and_filters() {
        // EU CB channel 19 (27.185 MHz, FM ±5 kHz) and UK channel 1 (27.60125 MHz).
        assert!(band_of(1, 27.180e6, 27.190e6).is_some());
        assert!(band_of(1, 27.59625e6, 27.60625e6).is_some());
        assert!(band_of(1, 27.45e6, 27.46e6).is_none());
        // Regions 2 and 3: the 40 channels (1 and 40 to their edges), not the UK's.
        for r in [2, 3] {
            assert!(band_of(r, 26.960e6, 26.970e6).is_some());
            assert!(band_of(r, 27.400e6, 27.410e6).is_some());
            assert!(band_of(r, 26.955e6, 26.965e6).is_none());
            assert!(band_of(r, 27.405e6, 27.415e6).is_none());
            assert!(band_of(r, 27.59625e6, 27.60625e6).is_none());
        }
        assert_eq!(tx_filter(FilterBoard::N2adr, 27.185e6), Some(0x20));
        assert_eq!(tx_filter(FilterBoard::N2adr, 14.2e6), Some(0x08));
        assert_eq!(tx_filter(FilterBoard::N2adr, 31.0e6), None);
        // 60 m: the WRC-15 band everywhere in Region 1; the UK's segments only with country GB.
        assert!(allowed(1, "", 5.3570e6, 5.3600e6));
        assert!(!allowed(1, "", 5.2990e6, 5.3020e6));
        assert!(allowed(1, "GB", 5.2990e6, 5.3020e6));
        assert_eq!(tx_filter(FilterBoard::N2adr, 5.3e6), Some(0x04));
    }
}
