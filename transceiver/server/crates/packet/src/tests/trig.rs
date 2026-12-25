use crate::trig::{cos, sin};

/// Over a million arguments up to 1000, either sign: glibc's bits.
#[test]
fn as_glibc() {
    let want =
        [(0, 0x2d4a_6571_defc_6bf7, 0x6db7_1f3f_60c9_179c), (1 << 31, 0xb7c8_948d_5efc_6bf7, 0x6db7_1f3f_60c9_179c)];
    for (sign, s, c) in want {
        let mix = |h: u64, v: f32| (h ^ v.to_bits() as u64).wrapping_mul(0x100_0000_01B3);
        let (mut hs, mut hc) = (0xcbf2_9ce4_8422_2325, 0xcbf2_9ce4_8422_2325);
        for u in (0..0x447a_0000u32).step_by(997) {
            let x = f32::from_bits(u | sign);
            (hs, hc) = (mix(hs, sin(x)), mix(hc, cos(x)));
        }
        assert_eq!((hs, hc), (s, c));
    }
    assert!((sin(1e6) - 1e6f64.sin() as f32).abs() < 1e-6 && cos(f32::NAN).is_nan());
}
