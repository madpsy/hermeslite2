//! Where the sun is, in the middle of a month, and what it makes of the E layer (Recommendation P.1239, section 4).

use std::f64::consts::{FRAC_PI_2, PI};

use crate::geo::Place;

/// The day of the year before each month's first.
const DAYS: [f64; 12] = [0.0, 31.0, 59.0, 90.0, 120.0, 151.0, 181.0, 212.0, 243.0, 273.0, 304.0, 334.0];
/// Degrees the Earth goes round in a day.
const PER_DAY: f64 = 0.98565327;

/// The sun at an hour on a month's 15th.
#[derive(Clone, Copy, Debug)]
pub struct Sun {
    hour: f64,
    /// Declination (radians).
    pub decl: f64,
    /// The equation of time (minutes).
    pub eot: f64,
}

impl Sun {
    /// `month` 0 to 11, `hour` in UTC (any fraction). `day` is added to the 15th.
    pub fn new(month: usize, hour: f64, day: f64) -> Self {
        let d = DAYS[month] + 15.0 + day + hour / 24.0;
        // The orbit's ellipse: the mean anomaly from the perihelion (2 January), and the true one.
        let mean = (PER_DAY * (d - 2.0)).to_radians();
        let truly = mean + 1.915169f64.to_radians() * mean.sin();
        // The axis' tilt: the mean sun's longitude from the equinox, along the ecliptic and along the equator.
        let mut along = PER_DAY * (d - 80.0);
        if along >= 270.0 {
            along -= 360.0;
        } else if along >= 90.0 {
            along -= 180.0;
        }
        let along = along.to_radians();
        let tilt = 23.45f64.to_radians();
        let equator = (tilt.cos() * along.tan()).atan();
        let eot = 3.98891967 * ((along - equator) + (mean - truly)).to_degrees();
        let decl = (tilt.sin() * (mean.sin() * 0.016713 + mean - 78.746118f64.to_radians()).sin()).asin();
        Self { hour, decl, eot }
    }

    /// The cosine of the zenith angle at a place.
    pub fn cos_zenith(&self, at: Place) -> f64 {
        let hour_angle = (self.hour / 12.0 - 1.0) * PI + at.lng + (self.eot / 4.0).to_radians();
        let c = at.lat.sin() * self.decl.sin() + at.lat.cos() * self.decl.cos() * hour_angle.cos();
        c.clamp(-1.0, 1.0)
    }

    /// The zenith angle at a place (radians).
    pub fn zenith(&self, at: Place) -> f64 {
        self.cos_zenith(at).acos()
    }

    /// When it's noon at a place (UTC hours, 0 to 24).
    pub fn noon(&self, at: Place) -> f64 {
        (12.0 - at.lng.to_degrees() / 15.0 - self.eot / 60.0).rem_euclid(24.0)
    }

    /// From noon to when it's `zenith` (radians) down, in hours: none if it never gets there.
    pub fn half_day(&self, at: Place, zenith: f64) -> Option<f64> {
        let c = zenith.cos() / (at.lat.cos() * self.decl.cos()) - at.lat.tan() * self.decl.tan();
        (c.abs() <= 1.0).then(|| c.acos().to_degrees() / 15.0)
    }

    /// Whether it stays below the horizon all day.
    pub fn never_rises(&self, at: Place) -> bool {
        (at.lat - self.decl).abs() >= FRAC_PI_2
    }
}

/// How the night's part of foE is worked out.
#[derive(Clone, Copy, Debug)]
pub struct Night {
    /// Hours since sunset, if there was one.
    pub since_sunset: Option<f64>,
    /// The sun doesn't rise: only its depth below the horizon counts.
    pub polar: bool,
}

/// foE (MHz), Recommendation P.1239 equations 12 to 18. `night` is asked only when the sun is down.
pub fn foe(at: Place, sun: &Sun, zenith: f64, r12: f64, night: impl FnOnce() -> Night) -> f64 {
    let r = r12.min(crate::R12_MAX);
    let flux = 63.7 + 0.728 * r + 0.00089 * r * r;
    let activity = 1.0 + 0.0094 * (flux - 66.0);
    let cos = at.lat.cos();
    let low = at.lat.abs() < 32f64.to_radians();
    let m = if low { -1.93 + 1.92 * cos } else { 0.11 - 0.49 * cos };
    let n = (at.lat - sun.decl).abs().min(80f64.to_radians());
    let season = n.cos().powf(m);
    let latitude = if low { 23.0 + 116.0 * cos } else { 92.0 + 35.0 * cos };
    let p = if at.lat.abs() <= 12f64.to_radians() { 1.31 } else { 1.2 };
    let hour = if zenith <= 73f64.to_radians() {
        zenith.cos().powf(p)
    } else if zenith < FRAC_PI_2 {
        (zenith - (6.27e-13 * (zenith.to_degrees() - 50.0).powi(8)).to_radians()).cos().powf(p)
    } else {
        let deep = 0.072f64.powf(p);
        let night = night();
        let by_depth = deep * (25.2 - 0.28 * zenith.to_degrees()).exp();
        if night.polar { by_depth } else { by_depth.max(deep * (-1.4 * night.since_sunset.unwrap_or(0.0)).exp()) }
    };
    let least = 0.004 * (1.0 + 0.021 * flux).powi(2);
    (activity * season * latitude * hour).max(least).powf(0.25)
}
