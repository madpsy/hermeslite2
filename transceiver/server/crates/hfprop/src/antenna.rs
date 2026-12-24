//! Simple antennas: enough to tell a low wire from a high one, a vertical and a beam.

use std::f64::consts::TAU;

/// An antenna, over average ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Antenna {
    /// The same in every direction, no ground: what predictions are compared with.
    Isotropic,
    /// A horizontal half-wave wire, its height in metres, broadside to the other end.
    Wire(f64),
    /// A quarter-wave vertical with radials.
    Vertical,
    /// A three-element beam at a height in metres, turned to the other end.
    Beam(f64),
}

/// Average ground.
const PERMITTIVITY: f64 = 13.0;
const CONDUCTIVITY: f64 = 0.005;

/// The ground's reflection at an elevation: (real, imaginary), for horizontal or vertical polarisation.
fn reflection(mhz: f64, elevation: f64, horizontal: bool) -> (f64, f64) {
    use num::{div, sqrt, sub};
    let (sin, cos) = elevation.sin_cos();
    let e = (PERMITTIVITY, -18_000.0 * CONDUCTIVITY / mhz);
    let root = sqrt((e.0 - cos * cos, e.1));
    if horizontal {
        div(sub((sin, 0.0), root), (sin + root.0, root.1))
    } else {
        let a = (e.0 * sin, e.1 * sin);
        div(sub(a, root), (a.0 + root.0, a.1 + root.1))
    }
}

/// Complex arithmetic, as little as is needed.
mod num {
    type C = (f64, f64);
    pub fn sub(a: C, b: C) -> C {
        (a.0 - b.0, a.1 - b.1)
    }
    pub fn div(a: C, b: C) -> C {
        let d = b.0 * b.0 + b.1 * b.1;
        ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
    }
    pub fn sqrt(a: C) -> C {
        let r = a.0.hypot(a.1);
        (((r + a.0) / 2.0).max(0.0).sqrt(), ((r - a.0) / 2.0).max(0.0).sqrt().copysign(a.1))
    }
}

/// The direct ray and the ground's, summed (as a power ratio), for an antenna `height` metres up.
fn with_ground(mhz: f64, elevation: f64, height: f64, horizontal: bool) -> f64 {
    let (re, im) = reflection(mhz, elevation, horizontal);
    let (s, c) = (-TAU * 2.0 * height * mhz / 299.792458 * elevation.sin()).sin_cos();
    let (x, y) = (1.0 + re * c - im * s, re * s + im * c);
    x * x + y * y
}

impl Antenna {
    /// The gain (dBi) at an elevation (radians), never less than -30.
    pub fn gain(self, mhz: f64, elevation: f64) -> f64 {
        let elevation = elevation.clamp(0.0, std::f64::consts::FRAC_PI_2);
        let ratio = match self {
            Self::Isotropic => return 0.0,
            // (a half wave's 2.15 dBi)
            Self::Wire(height) => 1.64 * with_ground(mhz, elevation, height, true),
            // (a quarter wave and its image: the element's own pattern and the ground's reflection, half the power lost
            // by the time it's in the air, as for a usual set of radials)
            Self::Vertical => {
                let own = (std::f64::consts::FRAC_PI_2 * elevation.sin()).cos() / elevation.cos().max(1e-6);
                1.64 * own * own * with_ground(mhz, elevation, 0.0, false) * 0.5
            }
            // (5 dB over a wire at the same height; less so high up, where it isn't pointing)
            Self::Beam(height) => {
                let ahead = 0.5 + 0.5 * elevation.cos();
                1.64 * 3.2 * ahead * ahead * with_ground(mhz, elevation, height, true)
            }
        };
        (10.0 * ratio.log10()).max(-30.0)
    }

    /// The most gain between 0 and 8 degrees up, for paths too long to have an angle of their own (P.533, 5.3.3).
    pub fn low_gain(self, mhz: f64) -> f64 {
        (0..=8).map(|d| self.gain(mhz, f64::from(d).to_radians())).fold(f64::NEG_INFINITY, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(a: Antenna, mhz: f64) -> (f64, i32) {
        let all = (1..=90).map(|d| (a.gain(mhz, f64::from(d).to_radians()), d));
        all.fold((-99.0, 0), |best, g| if g.0 > best.0 { g } else { best })
    }

    /// The textbook figures: a half-wave up, a wire has about 7.5 dBi at 28°; a quarter-wave up, mostly straight up; a
    /// vertical over average ground a dB or so at 25°, and nothing overhead; a beam 5 dB more than the wire.
    #[test]
    fn gains_are_the_textbook_ones() {
        let (g, d) = peak(Antenna::Wire(10.6), 14.1);
        assert!((7.0..8.3).contains(&g) && (25..=31).contains(&d), "{g} dBi at {d}°");
        let (g, d) = peak(Antenna::Wire(10.0), 7.1);
        assert!((5.0..7.5).contains(&g) && d > 60, "{g} dBi at {d}°");
        let (g, d) = peak(Antenna::Vertical, 14.1);
        assert!((-3.0..1.0).contains(&g) && (20..=32).contains(&d), "{g} dBi at {d}°");
        assert!(Antenna::Vertical.gain(14.1, 1.5) < -15.0);
        let (wire, beam) = (Antenna::Wire(20.0), Antenna::Beam(20.0));
        let up = 14f64.to_radians();
        assert!((beam.gain(14.1, up) - wire.gain(14.1, up) - 5.0).abs() < 0.3);
        // A higher wire is better low down; everything is finite from the ground to overhead.
        assert!(Antenna::Wire(20.0).gain(14.1, 0.1) > Antenna::Wire(5.0).gain(14.1, 0.1) + 6.0);
        for a in [Antenna::Wire(5.0), Antenna::Vertical, Antenna::Beam(15.0), Antenna::Isotropic] {
            for d in 0..=90 {
                assert!(a.gain(1.8, f64::from(d).to_radians()).is_finite());
            }
            assert!(a.low_gain(28.0).is_finite());
        }
    }
}
