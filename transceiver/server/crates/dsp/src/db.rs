//! Fast power → dB: log2 from the float's exponent plus a rational correction for the mantissa (error about
//! 1e-4 in log2, so ~3e-4 dB), no libm call per bin. The loop is plain and branch-free, so it vectorises.

const DB_PER_LOG2: f32 = 3.010_299_956_6; // 10·log10(2)

#[inline(always)]
pub fn fast_log2(x: f32) -> f32 {
    let vx = x.to_bits();
    let mx = f32::from_bits((vx & 0x007f_ffff) | 0x3f00_0000);
    let y = vx as f32 * 1.192_092_9e-7;
    y - 124.225_52 - 1.498_030_3 * mx - 1.725_88 / (0.352_088_7 + mx)
}

/// 10·log10(p), with p floored at 1e-30 (−300 dB) so silence and zeros stay finite.
#[inline(always)]
pub fn power_db(p: f32) -> f32 {
    DB_PER_LOG2 * fast_log2(p.max(1e-30))
}

pub fn power_to_db(p: &[f32], out: &mut [f32]) {
    for (o, &x) in out.iter_mut().zip(p) {
        *o = power_db(x);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accuracy() {
        let mut worst = 0f32;
        let mut p = 1e-15f32;
        while p < 1e6 {
            worst = worst.max((power_db(p) - 10.0 * p.log10()).abs());
            p *= 1.013;
        }
        assert!(worst < 1e-3, "worst error {worst} dB");
        assert!(power_db(0.0).is_finite());
    }
}
