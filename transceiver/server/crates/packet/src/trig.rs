//! sin and cos of an f32, the same on every machine (WebAssembly too). The systems' own differ in the last bit now and
//! then, which shows as a 1 in some samples; these are, bit for bit, those of glibc, with which the original's Linux
//! build computes.

use std::f64::consts::{FRAC_2_PI, FRAC_PI_2, FRAC_PI_4};

/// The polynomials for a quarter turn round 0: a sine (from the third power) and a cosine.
const SIN: [f64; 3] = [
    f64::from_bits(0xbfc5_5554_5995_a603),
    f64::from_bits(0x3f81_1076_0523_0bc4),
    f64::from_bits(0xbf29_94eb_3774_cf24),
];
const COS: [f64; 5] = [
    1.0,
    f64::from_bits(0xbfdf_ffff_fd0c_621c),
    f64::from_bits(0x3fa5_5553_e106_8f19),
    f64::from_bits(0xbf56_c087_e89a_359d),
    f64::from_bits(0x3ef9_9343_027b_f8c3),
];

/// The sine, `quarter` quarter turns on.
fn turned(x: f32, quarter: i32) -> f32 {
    let mut x = x as f64;
    let mut n = 0;
    if x.abs() >= 120.0 {
        // more of π is needed here
        n = (x * FRAC_2_PI).round() as i32;
        x = x - n as f64 * f64::from_bits(0x3ff9_21fb_5440_0000) - n as f64 * f64::from_bits(0x3dd0_b461_1a62_6331);
    } else if x.abs() >= FRAC_PI_4 {
        // (rounded as the C code does it: 2/π in 24-bit fixed point)
        n = ((x * f64::from_bits(0x4164_5f30_6dc9_c883)) as i32 + 0x80_0000) >> 24;
        x -= n as f64 * FRAC_PI_2;
    }
    let x2 = x * x;
    let n = n + quarter;
    let y = if n & 1 == 0 {
        let x3 = x * x2;
        x + x3 * SIN[0] + x3 * x2 * (SIN[1] + x2 * SIN[2])
    } else {
        let x4 = x2 * x2;
        COS[0] + x2 * COS[1] + x4 * COS[2] + x4 * x2 * (COS[3] + x2 * COS[4])
    };
    if n & 2 == 0 { y as f32 } else { -y as f32 }
}

/// As said above up to 1000 (more isn't asked of it).
pub fn sin(x: f32) -> f32 {
    if x == 0.0 {
        return x; // (−0 stays that)
    }
    if x.abs() < 1000.0 { turned(x, 0) } else { (x as f64).sin() as f32 }
}

pub fn cos(x: f32) -> f32 {
    if x.abs() < 1000.0 { turned(x, 1) } else { (x as f64).cos() as f32 }
}
