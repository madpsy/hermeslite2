//! Sine, cosine and arc tangent to `f32`, worked out in `f64` and rounded: the same bits in WebAssembly as natively
//! (each system's own `sinf` differs from the next in the last place now and then), and those of glibc, with which the
//! original's Linux build computes.

pub use crate::trig::{cos, sin};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

/// The original's π, a little short.
#[allow(clippy::approx_constant)]
pub const PI_ISH: f32 = 3.1415926;

/// `trig::sin` and `trig::cos` at once, of an angle of a turn or so.
#[inline(always)]
pub fn sin_cos(x: f32) -> (f32, f32) {
    let f = f64::from_bits;
    let mut x = x as f64;
    let mut n = 0;
    if x.abs() >= FRAC_PI_4 {
        // (rounded as the C code does it: 2/π in 24-bit fixed point)
        n = ((x * f(0x4164_5f30_6dc9_c883)) as i32 + 0x80_0000) >> 24;
        x -= n as f64 * FRAC_PI_2;
    }
    let x2 = x * x;
    let x3 = x * x2;
    let x4 = x2 * x2;
    let sin = x + x3 * f(0xbfc5_5554_5995_a603) + x3 * x2 * (f(0x3f81_1076_0523_0bc4) + x2 * f(0xbf29_94eb_3774_cf24));
    let cos = 1.0
        + x2 * f(0xbfdf_ffff_fd0c_621c)
        + x4 * f(0x3fa5_5553_e106_8f19)
        + x4 * x2 * (f(0xbf56_c087_e89a_359d) + x2 * f(0x3ef9_9343_027b_f8c3));
    let (s, c) = match n & 3 {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    };
    (s as f32, c as f32)
}

#[allow(clippy::excessive_precision)]
pub fn atan2(y: f32, x: f32) -> f32 {
    const A: [f64; 11] = [
        3.33333333333329318027e-01,
        -1.99999999998764832476e-01,
        1.42857142725034663711e-01,
        -1.11111104054623557880e-01,
        9.09088713343650656196e-02,
        -7.69187620504482999495e-02,
        6.66107313738753120669e-02,
        -5.83357013379057348645e-02,
        4.97687799461593236017e-02,
        -3.65315727442169155270e-02,
        1.62858201153657823623e-02,
    ];
    let (ax, ay) = (x.abs() as f64, y.abs() as f64);
    let (lo, hi) = if ax < ay { (ax, ay) } else { (ay, ax) };
    let mut t = if hi > 0.0 { lo / hi } else { 0.0 };
    // (over tan(π/8): the rest of π/4)
    let up = t > 0.41421356237309503;
    if up {
        t = (t - 1.0) / (t + 1.0);
    }
    let z = t * t;
    let mut a = t - t * z * A.iter().rev().fold(0.0, |s, a| s * z + a);
    if up {
        a += FRAC_PI_4;
    }
    if ax < ay {
        a = FRAC_PI_2 - a;
    }
    // (the sign of a zero counts, as it does in C)
    if x.is_sign_negative() {
        a = PI - a;
    }
    a.copysign(y as f64) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_near_as_f32_gets() {
        let near = |a: f32, b: f64| (a as f64 - b).abs() <= 0.52 * (b as f32).abs().max(1e-30) as f64 * 2f64.powi(-23);
        let mut x = -7.0f32;
        while x < 7.0 {
            assert_eq!(sin_cos(x), (sin(x), cos(x)), "{x}");
            x += 0.000137;
        }
        for i in 0..200_000u32 {
            let f = |k: u32| ((i.wrapping_mul(k) >> 8) as f32 / 8_388_608.0 - 1.0) * 1.3;
            let (y, x) = (f(2_654_435_761), f(1_640_531_527));
            assert!(near(atan2(y, x), (y as f64).atan2(x as f64)), "atan2 {y} {x}");
        }
        assert_eq!(atan2(0.0, 0.0), 0.0);
        assert_eq!(atan2(0.0, -0.0), std::f32::consts::PI);
        assert_eq!(atan2(-0.0, -1.0), -std::f32::consts::PI);
        assert_eq!(atan2(1.0, 0.0), std::f32::consts::FRAC_PI_2);
    }
}
