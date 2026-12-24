//! The ionosphere's monthly medians: foF2 and M(3000)F2 from the CCIR's maps (Recommendation P.1239, section 3), and
//! how much foF2 differs from day to day.

use std::f64::consts::PI;

use crate::geo::Place;
use crate::{Method, mag};

/// See data/pack.py for what is where.
static DATA: &[u8] = include_bytes!("../data/maps.bin");
const M3K_AT: usize = 12 * 2 * 76 * 13;
const NOISE_AT: usize = M3K_AT + 12 * 2 * 49 * 9;
const NOISE_LEN: usize = 6 * 16 * 29 + 6 * 2 + 5 * 12 * 5 + 12 * 14;
const DECILES_AT: usize = 4 * (NOISE_AT + 4 * NOISE_LEN);

/// The maps' geographic functions: the last of each order in longitude.
const FOF2_ORDERS: [usize; 9] = [11, 35, 53, 63, 67, 69, 71, 73, 75];
const M3K_ORDERS: [usize; 7] = [6, 22, 34, 40, 44, 46, 48];

/// The grid the maps are read on, 1.5° each way, with P.1144's bilinear interpolation between its points.
const STEP: f64 = 1.5;
const LATS: usize = 121;
const LNGS: usize = 240;

/// The numbers from `at` on, `n` of them.
fn floats(at: usize, n: usize) -> impl Iterator<Item = f64> {
    let (words, _) = DATA[4 * at..4 * (at + n)].as_chunks::<4>();
    words.iter().map(|b| f64::from(f32::from_le_bytes(*b)))
}

/// A quarter's noise coefficients (0 December to February).
pub(crate) fn noise(quarter: usize) -> impl Iterator<Item = f64> {
    floats(NOISE_AT + quarter * NOISE_LEN, NOISE_LEN)
}

/// Winter, equinox or summer, as P.1239's decile tables (and P.1240) have them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Season {
    Winter,
    Equinox,
    Summer,
}

pub fn season(at: Place, month: usize) -> Season {
    match (month, at.lat >= 0.0) {
        (2 | 3 | 8 | 9, _) => Season::Equinox,
        (4..=7, true) | (0 | 1 | 10 | 11, false) => Season::Summer,
        _ => Season::Winter,
    }
}

/// foF2's lower and upper decile, as factors of its median (P.1239, Tables 2 and 3), at a local time (h).
pub fn deciles(at: Place, season: Season, local: f64, r12: f64) -> (f64, f64) {
    let lat = (at.lat.to_degrees().abs() / 5.0).min(18.0);
    let row = (lat as usize).min(17);
    let part = lat - row as f64;
    let hour = local.rem_euclid(24.0);
    let col = hour as usize % 24;
    let later = hour.fract();
    let sun = if r12 < 50.0 {
        0
    } else if r12 <= 100.0 {
        1
    } else {
        2
    };
    let read = |decile: usize| {
        let table = DECILES_AT + ((decile * 3 + season as usize) * 3 + sun) * 19 * 24;
        let v = |r: usize, c: usize| f64::from(DATA[table + r * 24 + c % 24]) / 100.0;
        (v(row, col) * (1.0 - later) + v(row, col + 1) * later) * (1.0 - part)
            + (v(row + 1, col) * (1.0 - later) + v(row + 1, col + 1) * later) * part
    };
    (read(0), read(1))
}

/// A month's maps for a sunspot number, on the grid at each hour (UTC).
pub struct Month {
    /// 0 to 11.
    pub month: usize,
    /// The smoothed sunspot number R12.
    pub r12: f64,
    /// [hour][longitude][latitude]: foF2 (MHz) and M(3000)F2.
    grid: Vec<[f32; 2]>,
}

impl Month {
    /// `month` 0 to 11; `r12` the 12-month smoothed sunspot number (the old scale the maps were made on).
    pub fn new(month: usize, r12: f64) -> Self {
        let r12 = if r12.is_finite() { r12.max(0.0) } else { 0.0 };
        let fof2 = hours::<76, 13>(month * 2 * 76 * 13, r12);
        let m3k = hours::<49, 9>(M3K_AT + month * 2 * 49 * 9, r12);
        let mut grid = vec![[0.0f32; 2]; 24 * LNGS * LATS];
        for lng in 0..LNGS {
            for lat in 0..LATS {
                let at = Place::deg(lat as f64 * STEP - 90.0, lng as f64 * STEP - 180.0);
                let sin = mag::modified_dip(at, mag::field(at, 300.0).dip).sin();
                let (f, m) = (functions::<76>(at, sin, &FOF2_ORDERS), functions::<49>(at, sin, &M3K_ORDERS));
                for hour in 0..24 {
                    grid[(hour * LNGS + lng) * LATS + lat] = [
                        fof2[hour].iter().zip(&f).map(|(a, b)| a * b).sum::<f64>() as f32,
                        m3k[hour].iter().zip(&m).map(|(a, b)| a * b).sum::<f64>() as f32,
                    ];
                }
            }
        }
        Self { month, r12, grid }
    }

    /// foF2 (MHz) and M(3000)F2 at a place, at an hour (UTC, 0 to 23).
    /// (The program reads the grid's squares in the southern and the western halves the wrong way round.)
    pub fn at(&self, hour: usize, at: Place, method: Method) -> (f64, f64) {
        let y = ((at.lat.to_degrees() + 90.0) / STEP).clamp(0.0, (LATS - 1) as f64);
        let x = ((at.lng.to_degrees() + 180.0) / STEP).rem_euclid(LNGS as f64);
        let (row, col) = ((y as usize).min(LATS - 2), x as usize % LNGS);
        let (mut v, mut u) = (y - row as f64, x.fract());
        if method == Method::Program {
            v = if at.lat < 0.0 { 1.0 - v } else { v };
            u = if at.lng < 0.0 { 1.0 - u } else { u };
        }
        let strip = &self.grid[hour % 24 * LNGS * LATS..];
        let (left, right) = (col * LATS + row, (col + 1) % LNGS * LATS + row);
        let mix = |i: usize| {
            let g = |at: usize| f64::from(strip[at][i]);
            (g(left) * (1.0 - v) + g(left + 1) * v) * (1.0 - u) + (g(right) * (1.0 - v) + g(right + 1) * v) * u
        };
        (mix(0), mix(1))
    }
}

/// A map's coefficients at each hour: its time series summed, between R12 = 0 and 100 (on to 160, and no further).
fn hours<const K: usize, const T: usize>(from: usize, r12: f64) -> [[f64; K]; 24] {
    let all: Vec<f64> = floats(from, 2 * K * T).collect();
    let r = r12.min(crate::R12_MAX) / 100.0;
    std::array::from_fn(|hour| {
        let t = (hour as f64 / 12.0 - 1.0) * PI;
        std::array::from_fn(|k| {
            let u = |j: usize| all[k * T + j] * (1.0 - r) + all[(K + k) * T + j] * r;
            (1..=T / 2).fold(u(0), |sum, j| {
                let (s, c) = (j as f64 * t).sin_cos();
                sum + u(2 * j - 1) * s + u(2 * j) * c
            })
        })
    })
}

/// The geographic functions G (P.1239, Table 1), for the sine of the modified dip.
fn functions<const K: usize>(at: Place, sin: f64, orders: &[usize]) -> [f64; K] {
    let mut g = [0.0; K];
    let mut power = 1.0;
    for v in &mut g[..=orders[0]] {
        *v = power;
        power *= sin;
    }
    let cos = at.lat.cos().max(0.0);
    for m in 1..orders.len() {
        let (s, c) = (m as f64 * at.lng).sin_cos();
        let mut power = cos.powi(m as i32);
        for pair in g[orders[m - 1] + 1..=orders[m]].as_chunks_mut::<2>().0 {
            pair[0] = power * c;
            pair[1] = power * s;
            power *= sin;
        }
    }
    g
}
