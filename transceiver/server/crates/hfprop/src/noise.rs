//! The radio noise a receiver hears: Recommendation P.372's atmospheric noise maps, man-made noise and the galaxy's.

use std::f64::consts::{FRAC_PI_2, TAU};
use std::sync::OnceLock;

use crate::Method;
use crate::geo::Place;
use crate::maps;

/// How noisy a place's own electrics are (P.372, Table 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ManMade {
    City,
    Residential,
    Rural,
    QuietRural,
}

impl ManMade {
    /// The median at 1 MHz (dB above kTB), what's lost each decade, and the upper and lower deciles (dB).
    fn constants(self) -> (f64, f64, f64, f64) {
        match self {
            Self::City => (76.8, 27.7, 11.0, 6.7),
            Self::Residential => (72.5, 27.7, 10.6, 5.3),
            Self::Rural => (67.2, 27.7, 9.2, 4.6),
            Self::QuietRural => (53.6, 28.6, 9.2, 4.6),
        }
    }
}

/// One source of noise: its median (dB above kTB) and how far its deciles are above and below (dB).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Source {
    pub median: f64,
    pub upper: f64,
    pub lower: f64,
}

/// The noise at a place, a time and a frequency.
#[derive(Clone, Copy, Debug)]
pub struct Noise {
    pub atmospheric: Source,
    pub man_made: Source,
    pub galactic: Source,
}

impl Noise {
    /// The sum of the sources' powers, each moved by `by` of itself (dB).
    pub fn total(&self, by: impl Fn(&Source) -> f64) -> f64 {
        [self.atmospheric, self.man_made, self.galactic].iter().map(|s| 10f64.powf((s.median + by(s)) / 10.0)).sum()
    }
}

/// A quarter's coefficients, as P.372's program has them: [time block][..].
struct Quarter {
    fakp: Vec<f64>,
    fakabp: Vec<f64>,
    dud: Vec<f64>,
    fam: Vec<f64>,
}

fn quarter(month: usize) -> &'static Quarter {
    static ALL: OnceLock<[Quarter; 4]> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        std::array::from_fn(|q| {
            let mut n = maps::noise(q);
            let mut take = |k: usize| n.by_ref().take(k).collect();
            Quarter { fakp: take(6 * 16 * 29), fakabp: take(12), dud: take(300), fam: take(168) }
        })
    });
    &all[(month + 1) % 12 / 3]
}

/// The atmospheric noise at a place and an hour, for any frequency: that of the two 4-hour blocks the hour is between.
pub struct Atmosphere {
    quarter: &'static Quarter,
    /// Each block's row in the tables, and its median at 1 MHz.
    blocks: [(usize, f64); 2],
    /// How far from the first block to the second.
    part: f64,
}

impl Atmosphere {
    pub fn new(month: usize, at: Place, ut: usize, method: Method) -> Self {
        let quarter = quarter(month);
        // A block's figures are those of the middle of it. (The program has them at its start, and the time to the
        // hour, an hour early.)
        let since = match method {
            Method::Text => at.local(ut as f64) - 2.0,
            Method::Program => {
                let zone = (at.lng.to_degrees() / 15.0).trunc();
                ((ut + 23) % 24) as f64 + zone
            }
        }
        .rem_euclid(24.0);
        let block = (since / 4.0) as usize % 6;
        let south = if at.lat < 0.0 { 6 } else { 0 };
        let blocks = [block, (block + 1) % 6].map(|b| (b + south, quarter.at_1mhz(b, at)));
        Self { quarter, blocks, part: (since / 4.0).fract() }
    }

    pub fn at(&self, mhz: f64) -> Source {
        let [a, b] = self.blocks.map(|(row, median)| self.quarter.at(row, median, mhz));
        let mix = |a: f64, b: f64| {
            10.0 * (10f64.powf(a / 10.0) * (1.0 - self.part) + 10f64.powf(b / 10.0) * self.part).log10()
        };
        Source { median: mix(a.median, b.median), upper: mix(a.upper, b.upper), lower: mix(a.lower, b.lower) }
    }
}

impl Quarter {
    /// The median at 1 MHz in a time block (dB above kTB): P.372's Figures 13a to 36a.
    fn at_1mhz(&self, block: usize, at: Place) -> f64 {
        let half = at.lng.rem_euclid(TAU) / 2.0;
        let north = at.lat + FRAC_PI_2;
        let (sin_lng, sin_lat): ([f64; 15], [f64; 29]) = (
            std::array::from_fn(|k| ((k + 1) as f64 * half).sin()),
            std::array::from_fn(|j| ((j + 1) as f64 * north).sin()),
        );
        let rows: Vec<&[f64; 29]> =
            self.fakp[block * 16 * 29..(block + 1) * 16 * 29].as_chunks::<29>().0.iter().collect();
        let series: f64 = (0..29)
            .map(|j| sin_lat[j] * (rows[15][j] + sin_lng.iter().zip(&rows).map(|(s, r)| s * r[j]).sum::<f64>()))
            .sum();
        series + self.fakabp[2 * block] + self.fakabp[2 * block + 1] * north
    }

    /// The noise at a frequency from that at 1 MHz (Figures 13b to 36b), and its deciles (13c to 36c).
    fn at(&self, row: usize, at_1mhz: f64, mhz: f64) -> Source {
        let fam = &self.fam[row * 14..(row + 1) * 14];
        let poly = |a: &[f64], x: f64| a.iter().fold(0.0, |sum, c| sum * x + c);
        let u = (8.0 * 2f64.powf(mhz.log10()) - 11.0) / 4.0;
        let z = at_1mhz * (2.0 - poly(&fam[..7], -0.75)) - poly(&fam[7..], -0.75);
        // (the deciles' curves end at 20 MHz)
        let x = mhz.min(20.0).log10();
        let decile = |which: usize| poly(&self.dud[(which * 12 + row) * 5..(which * 12 + row + 1) * 5], x);
        Source { median: z * poly(&fam[..7], u) + poly(&fam[7..], u), upper: decile(0), lower: decile(1) }
    }
}

/// Man-made and galactic noise at a frequency.
pub fn others(man_made: ManMade, mhz: f64) -> (Source, Source) {
    let (c, d, upper, lower) = man_made.constants();
    let source = |c: f64, d: f64, upper: f64, lower: f64| Source { median: c - d * mhz.log10(), upper, lower };
    (source(c, d, upper, lower), source(52.0, 23.0, 2.0, 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P.372's man-made curves at 10 MHz are c - d; the maps are smooth across the date line and Greenwich.
    #[test]
    fn noise_joins_up_round_the_world() {
        assert_eq!(others(ManMade::Residential, 10.0).0.median, 72.5 - 27.7);
        for (a, b) in [(-180.0 + 1e-9, 180.0 - 1e-9), (-1e-9, 1e-9)] {
            for month in 0..12 {
                let n = |lng: f64| {
                    let at = Place { lat: 0.3, lng: lng.to_radians() };
                    quarter(month).at_1mhz(2, at)
                };
                assert!((n(a) - n(b)).abs() < 0.6, "{month}: {} and {}", n(a), n(b));
            }
        }
    }
}
