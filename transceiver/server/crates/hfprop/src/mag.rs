//! The Earth's magnetic field as the ionospheric maps were made with it: Recommendation P.1239's sixth-order model for
//! 1960 (the maps must be read with the field they were fitted to, whatever it is today).

use crate::geo::Place;

const G: [[f64; 7]; 7] = [
    [0.0, 0.304112, 0.024035, -0.031518, -0.041794, 0.016256, -0.019523],
    [0.0, 0.021474, -0.051253, 0.062130, -0.045298, -0.034407, -0.004853],
    [0.0, 0.0, -0.013381, -0.024898, -0.021795, -0.019447, 0.003212],
    [0.0, 0.0, 0.0, -0.006496, 0.007008, -0.000608, 0.021413],
    [0.0, 0.0, 0.0, 0.0, -0.002044, 0.002775, 0.001051],
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.000697, 0.000227],
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.001115],
];

const H: [[f64; 7]; 7] = [
    [0.0; 7],
    [0.0, -0.057989, 0.033124, 0.014870, -0.011825, -0.000796, -0.005758],
    [0.0, 0.0, -0.001579, -0.004075, 0.010006, -0.002000, -0.008735],
    [0.0, 0.0, 0.0, 0.000210, 0.000430, 0.004597, -0.003406],
    [0.0, 0.0, 0.0, 0.0, 0.001385, 0.002421, -0.000118],
    [0.0, 0.0, 0.0, 0.0, 0.0, -0.001218, -0.001116],
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -0.000325],
];

/// The field at a place and height.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// The dip (radians), positive in the north.
    pub dip: f64,
    /// The electrons' gyrofrequency (MHz).
    pub gyro: f64,
}

pub fn field(at: Place, height: f64) -> Field {
    // (at the very pole east has no direction: a hair off it)
    let (sin, cos) = (at.lat.sin(), at.lat.cos().max(1e-6));
    let (mut p, mut dp) = ([[0.0f64; 7]; 7], [[0.0f64; 7]; 7]);
    p[0][0] = 1.0;
    let ratio = 6371.2 / (6371.2 + height);
    let mut scale = ratio * ratio;
    let mut lng = [(1.0, 0.0); 7];
    for (m, l) in lng.iter_mut().enumerate() {
        *l = ((m as f64 * at.lng).cos(), (m as f64 * at.lng).sin());
    }
    let (mut north, mut east, mut down) = (0.0, 0.0, 0.0);
    for n in 1..7 {
        scale *= ratio;
        let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
        for m in 0..=n {
            if m == n {
                p[m][n] = cos * p[m - 1][n - 1];
                dp[m][n] = cos * dp[m - 1][n - 1] + sin * p[m - 1][n - 1];
            } else {
                p[m][n] = sin * p[m][n - 1];
                dp[m][n] = sin * dp[m][n - 1] - cos * p[m][n - 1];
                if n > 1 {
                    let c = ((n - 1) * (n - 1)) as f64 - (m * m) as f64;
                    let c = c / ((2 * n - 1) * (2 * n - 3)) as f64;
                    p[m][n] -= c * p[m][n - 2];
                    dp[m][n] -= c * dp[m][n - 2];
                }
            }
            let (c, s) = lng[m];
            let g = G[m][n] * c + H[m][n] * s;
            z += p[m][n] * g;
            x += dp[m][n] * g;
            y += m as f64 * p[m][n] * (G[m][n] * s - H[m][n] * c);
        }
        down += scale * (n + 1) as f64 * z;
        north -= scale * x;
        east += scale * y;
    }
    let flat = north.hypot(east / cos);
    Field { dip: down.atan2(flat), gyro: 2.8 * flat.hypot(down) }
}

/// The modified magnetic dip (P.1239 equation 4, radians) of a dip at a place.
pub fn modified_dip(at: Place, dip: f64) -> f64 {
    dip.atan2(at.lat.cos().max(0.0).sqrt())
}
