//! The slow ADC's power, SWR and current readings (`HLS1`).
//!
//! Forward and reflected power use Quisk's standard calibration for an HL2 with an N2ADR filter board ("HL2FilterE3":
//! ADC count against watts). It isn't per unit (couplers and diodes vary), so readings are right to within a few
//! tens of percent: labelled uncalibrated. SWR uses the curve's square root (detector voltage) so the diode's
//! non-linearity doesn't make it read low.

const CURVE: [(f32, f32); 15] = [
    (0.0, 0.0),
    (25.865385, 0.002550),
    (101.02454, 0.012752),
    (265.29012, 0.050601),
    (647.91558, 0.216458),
    (1196.5935, 0.665480),
    (1603.7032, 1.155723),
    (2012.3272, 1.811892),
    (2616.7727, 3.008585),
    (3173.8182, 4.392743),
    (3382.7922, 4.979133),
    (3721.0714, 6.024751),
    (4093.1786, 7.289948),
    (4502.4964, 8.820838),
    (4952.7461, 10.673214),
];

/// Watts from a raw forward or reflected reading.
pub fn watts(raw: u16) -> f32 {
    watts_at(raw as f32)
}

/// The same, from an average of readings.
pub fn watts_at(c: f32) -> f32 {
    if c <= 0.0 {
        return 0.0;
    }
    for w in CURVE.windows(2) {
        let ((c0, w0), (c1, w1)) = (w[0], w[1]);
        if c <= c1 {
            return w0 + (c - c0) * (w1 - w0) / (c1 - c0);
        }
    }
    let ((c0, w0), (c1, w1)) = (CURVE[CURVE.len() - 2], CURVE[CURVE.len() - 1]);
    w1 + (c - c1) * (w1 - w0) / (c1 - c0)
}

/// The raw reading for a power (the inverse of `watts`), for the gateware's reflected-power trip.
pub fn raw_for_watts(w: f32) -> u16 {
    for p in CURVE.windows(2) {
        let ((c0, w0), (c1, w1)) = (p[0], p[1]);
        if w <= w1 {
            return (c0 + (w - w0) * (c1 - c0) / (w1 - w0)).round().clamp(0.0, 4095.0) as u16;
        }
    }
    4095
}

/// Forward counts below which SWR isn't computed (the reading is noise).
pub const MIN_FORWARD_FOR_SWR: u16 = 100;

/// SWR from raw forward and reflected readings; None without enough forward power.
pub fn swr(fwd: u16, rev: u16) -> Option<f32> {
    if fwd < MIN_FORWARD_FOR_SWR {
        return None;
    }
    Some(swr_of(watts(fwd), watts(rev)))
}

/// SWR from forward and reflected power (as much back as went out, or more: 2000, not infinity).
pub fn swr_of(fwd_w: f32, rev_w: f32) -> f32 {
    let vf = fwd_w.max(f32::MIN_POSITIVE).sqrt();
    let rho = rev_w.max(0.0).sqrt().min(vf * 0.999) / vf;
    (1.0 + rho) / (1.0 - rho)
}

/// PA current, amps: the sense resistor's amplifier as in the HL2's own firmware notes
/// (3.26 V full scale, 50× gain, 0.04 Ω).
pub fn current_a(raw: u16) -> f32 {
    raw as f32 * 3.26 / 4096.0 / 50.0 / 0.04
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse() {
        for w in [0.1f32, 0.5, 1.0, 2.0, 5.0] {
            let r = raw_for_watts(w);
            assert!((watts(r) - w).abs() < 0.01 * w + 0.002, "{w}: {r} -> {}", watts(r));
        }
        assert!(swr(3382, 0).unwrap() < 1.01);
        assert!((swr(3382, 1196).unwrap() - 2.1).abs() < 0.2); // 0.67 W of 5 W reflected: about 2:1
    }
}
