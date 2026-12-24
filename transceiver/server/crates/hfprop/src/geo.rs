//! Places and great circles, on a sphere.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// The Earth's mean radius (km).
pub const R0: f64 = 6371.009;

/// A place, in radians: north and east positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub lat: f64,
    pub lng: f64,
}

impl Place {
    /// From degrees: latitudes past a pole held at it, longitudes brought into -180 to 180.
    pub fn deg(lat: f64, lng: f64) -> Self {
        Self { lat: lat.clamp(-90.0, 90.0).to_radians(), lng: ((lng + 180.0).rem_euclid(360.0) - 180.0).to_radians() }
    }

    fn vector(self) -> [f64; 3] {
        let (s, c) = self.lat.sin_cos();
        [c * self.lng.cos(), c * self.lng.sin(), s]
    }

    fn north(self) -> [f64; 3] {
        let (s, c) = self.lat.sin_cos();
        [-s * self.lng.cos(), -s * self.lng.sin(), c]
    }

    fn east(self) -> [f64; 3] {
        [-self.lng.sin(), self.lng.cos(), 0.0]
    }

    /// The place `km` away on a bearing (radians from north).
    pub fn towards(self, bearing: f64, km: f64) -> Self {
        let (sin_d, cos_d) = (km / R0).sin_cos();
        let lat = (self.lat.sin() * cos_d + self.lat.cos() * sin_d * bearing.cos()).clamp(-1.0, 1.0).asin();
        let along = (bearing.sin() * sin_d * self.lat.cos()).atan2(cos_d - self.lat.sin() * lat.sin());
        Self { lat, lng: (self.lng + along + PI).rem_euclid(TAU) - PI }
    }

    /// The geomagnetic latitude, for P.533's dipole (its pole at 78.5° N, 68.2° W).
    pub fn geomagnetic_lat(self) -> f64 {
        let (pole, lng) = (78.5f64.to_radians(), -68.2f64.to_radians());
        (self.lat.sin() * pole.sin() + self.lat.cos() * pole.cos() * (self.lng - lng).cos()).clamp(-1.0, 1.0).asin()
    }

    /// Local mean time (h, 0 to 24) when it's `ut` in Greenwich.
    pub fn local(self, ut: f64) -> f64 {
        (ut + self.lng.to_degrees() / 15.0).rem_euclid(24.0)
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The great circle from one place to another, the short way or the long way round.
#[derive(Clone, Copy, Debug)]
pub struct Route {
    /// Its length (km), never quite nothing.
    pub km: f64,
    from: [f64; 3],
    /// The direction it leaves in.
    along: [f64; 3],
    bearing: f64,
}

impl Route {
    pub fn new(a: Place, b: Place, long: bool) -> Self {
        let (u, v) = (a.vector(), b.vector());
        let cos = dot(u, v);
        let mut t = [v[0] - cos * u[0], v[1] - cos * u[1], v[2] - cos * u[2]];
        let sin = dot(t, t).sqrt();
        // (the same place, or its antipode: any direction goes there; north it is)
        t = if sin < 1e-9 { a.north() } else { t.map(|x| x / sin) };
        let mut angle = sin.atan2(cos);
        if long {
            t = t.map(|x| -x);
            angle = TAU - angle;
        }
        let bearing = dot(t, a.east()).atan2(dot(t, a.north())).rem_euclid(TAU);
        Self { km: (angle * R0).max(0.001), from: u, along: t, bearing }
    }

    /// The bearing it leaves on (radians, clockwise from north).
    pub fn bearing(&self) -> f64 {
        self.bearing
    }

    /// The place `km` along it.
    pub fn at(&self, km: f64) -> Place {
        let (s, c) = (km / R0).sin_cos();
        let p = [0, 1, 2].map(|i| self.from[i] * c + self.along[i] * s);
        Place { lat: p[2].atan2(p[0].hypot(p[1])), lng: p[1].atan2(p[0]) }
    }

    /// How far from north-south it runs at `km` along it: 0 north-south, 1 east-west.
    pub fn eastwards(&self, km: f64) -> f64 {
        let (s, c) = (km / R0).sin_cos();
        let t = [0, 1, 2].map(|i| self.along[i] * c - self.from[i] * s);
        let p = self.at(km);
        dot(t, p.east()).abs().atan2(dot(t, p.north()).abs()) / FRAC_PI_2
    }
}

/// The elevation (radians) of a hop `km` long off a mirror `height` km up (P.533 equation 13).
pub fn elevation(km: f64, height: f64) -> f64 {
    let half = km / (2.0 * R0);
    (half.cos() - R0 / (R0 + height)).atan2(half.sin())
}

/// The angle of incidence (radians) at `height` of a ray that left the ground at `elevation`.
pub fn incidence(elevation: f64, height: f64) -> f64 {
    (R0 * elevation.cos() / (R0 + height)).asin()
}

/// The virtual slant range (km) of a hop `km` long off a mirror `height` km up (equation 19, by the cosine rule).
pub fn slant(km: f64, height: f64) -> f64 {
    let r = R0 + height;
    // (1 - cos as a sine squared: exact for the shortest hops too)
    2.0 * (height * height + 4.0 * R0 * r * (km / (4.0 * R0)).sin().powi(2)).sqrt()
}

/// The longest hop (km) off a mirror `height` km up that leaves at `elevation` or above.
pub fn horizon(elevation: f64, height: f64) -> f64 {
    (PI / 2.0 - incidence(elevation, height) - elevation) * R0 * 2.0
}
