//! A circuit from one place to another: Recommendation P.533's method, with P.842's reliability at the end of it.

use std::f64::consts::FRAC_PI_2;

use crate::geo::{self, Place, Route};
use crate::maps::{self, Month, Season};
use crate::noise::{Atmosphere, ManMade, Noise, others};
use crate::sun::{self, Night, Sun};
use crate::{Antenna, Method, R12_MAX, absorb, mag};

/// The lowest angle a hop leaves at (radians).
const LOWEST: f64 = 3.0 * std::f64::consts::PI / 180.0;
/// The E layer's mirror (km).
const E_HEIGHT: f64 = 110.0;
/// What a wave loses at each end of a hop's path below the reflection: the D layer, by the height it's crossed at.
const D_HEIGHT: f64 = 90.0;

/// The two stations, and what's wanted of the signal.
#[derive(Clone, Copy, Debug)]
pub struct Link {
    /// The transmitter's power (W).
    pub watts: f64,
    pub tx: Antenna,
    pub rx: Antenna,
    /// The receiver's surroundings.
    pub man_made: ManMade,
    /// The bandwidth the noise is counted in (Hz), and the signal-to-noise ratio wanted in it (dB).
    pub bandwidth: f64,
    pub wanted_snr: f64,
}

/// What's predicted at a frequency.
#[derive(Clone, Copy, Debug)]
pub struct Prediction {
    /// The field at the receiver (dBµV/m), and the power it gives the receiver (dBW): none when no mode gets there.
    pub field: Option<f64>,
    pub power: Option<f64>,
    pub noise: Noise,
    /// The median signal-to-noise ratio (dB), and how far its deciles are above and below.
    pub snr: Option<f64>,
    pub snr_upper: f64,
    pub snr_lower: f64,
    /// The part of the time the ratio wanted is reached, 0 to 100 (P.842's basic circuit reliability).
    pub reliability: f64,
    /// The angle (radians) the strongest mode arrives at, and its hops: none for paths too long to have one mode.
    pub elevation: Option<f64>,
    pub hops: Option<usize>,
}

/// The ionosphere at a place and an hour.
#[derive(Clone, Copy, Debug)]
struct Iono {
    fof2: f64,
    m3k: f64,
    foe: f64,
    zenith: f64,
}

/// A place the ionosphere is looked at.
#[derive(Clone, Copy, Debug)]
struct Point {
    at: Place,
    /// The gyrofrequency at 300 km (MHz), and its longitudinal part at 100 km.
    gyro: f64,
    gyro_along: f64,
}

impl Point {
    fn new(at: Place) -> Self {
        let near = mag::field(at, 100.0);
        Self { at, gyro: mag::field(at, 300.0).gyro, gyro_along: (near.gyro * near.dip.sin()).abs() }
    }
}

/// A mode: a number of hops off a layer.
struct Mode {
    hops: usize,
    /// Its basic MUF (MHz).
    muf: f64,
    f2: bool,
    /// What the short method needs of it.
    elevation: f64,
    /// The cosine of the angle of incidence at 110 km.
    incidence: f64,
    slant: f64,
    /// The absorption at each crossing of the D layer: Figure 1's and 3's part, and foE there.
    absorption: Vec<(f64, f64)>,
    /// The high-latitude loss (dB).
    auroral: f64,
}

/// What the long method needs of a path, for all 24 hours.
struct Long {
    /// The lower of the two control points' basic MUF at each hour, and which it is; the upper reference frequency.
    muf: [f64; 24],
    lower: [Place; 24],
    upper_ref: [f64; 24],
    lower_ref: [f64; 24],
    gyro: f64,
    elevation: f64,
    /// Free space's field with the focusing at a long distance (dBµV/m), before the power.
    free: f64,
    focus: f64,
}

/// A path between two places, in a month.
pub struct Circuit<'a> {
    month: &'a Month,
    method: Method,
    pub route: Route,
    to: Place,
    suns: [Sun; 24],
    mid: Point,
    /// 1 000 km from each end, on paths of 2 000 km or more.
    ends: Option<[Point; 2]>,
    long: Option<Long>,
    season: Season,
    /// Whether it goes past 60° of geomagnetic latitude.
    polar: bool,
}

/// A circuit at an hour.
pub struct Hour<'a> {
    circuit: &'a Circuit<'a>,
    ut: usize,
    /// The basic MUF (MHz): the median, and what 90 % and 10 % of the month's days reach.
    pub muf: f64,
    pub muf90: f64,
    pub muf10: f64,
    /// The operational MUF (MHz).
    pub operational: f64,
    modes: Vec<Mode>,
    screen: Option<Screen>,
    gyro_along: f64,
    atmosphere: Atmosphere,
}

/// The E layer in the way of the F2 modes (up to 4 000 km).
struct Screen {
    foe: f64,
    /// Where the mirror's height is taken.
    points: Vec<Iono>,
}

impl<'a> Circuit<'a> {
    /// The short way from one place to another, or the long way round.
    pub fn new(month: &'a Month, from: Place, to: Place, long: bool, method: Method) -> Self {
        let route = Route::new(from, to, long);
        let km = route.km;
        // (the program's June has a day too many)
        let day = if method == Method::Program && month.month == 5 { 1.0 } else { 0.0 };
        let suns = std::array::from_fn(|h| Sun::new(month.month, h as f64, day));
        let mid = Point::new(route.at(km / 2.0));
        let ends = (km >= 2000.0).then(|| [1000.0, km - 1000.0].map(|x| Point::new(route.at(x))));
        let mut c = Self {
            month,
            method,
            route,
            to,
            suns,
            mid,
            ends,
            long: None,
            season: maps::season(mid.at, month.month),
            polar: false,
        };
        let mut seen: Vec<Place> = ends.iter().flatten().map(|p| p.at).chain([mid.at]).collect();
        if km >= 7000.0 {
            let (long, first, last) = c.long(day);
            c.long = Some(long);
            if km > 9000.0 && method == Method::Program {
                seen = vec![mid.at, first, last];
            }
        }
        c.polar = km > 2000.0
            && seen.iter().any(|p| {
                let lat = p.geomagnetic_lat();
                (if method == Method::Program { lat } else { lat.abs() }) >= 60f64.to_radians()
            });
        c
    }

    /// The sun's hour for an hour of the maps.
    fn sun_hour(&self, ut: usize) -> usize {
        if self.method == Method::Program { (ut + 23) % 24 } else { ut }
    }

    fn iono(&self, ut: usize, at: Place) -> Iono {
        let (fof2, m3k) = self.month.at(ut, at, self.method);
        let sun = &self.suns[self.sun_hour(ut)];
        let zenith = sun.zenith(at);
        Iono { fof2, m3k, foe: self.foe(ut, at, sun, zenith), zenith }
    }

    fn foe(&self, ut: usize, at: Place, sun: &Sun, zenith: f64) -> f64 {
        let month = self.month.month;
        let night = || {
            let program = self.method == Method::Program;
            let horizon = if program { 90.833f64.to_radians() } else { FRAC_PI_2 };
            let since_sunset = sun.half_day(at, horizon).and_then(|half| {
                let (noon, now) = (sun.noon(at), ut as f64);
                let since = (now - noon - half).rem_euclid(24.0);
                // (the program's sun is an hour behind: sometimes up when the clock says night)
                (!program || since < 24.0 - 2.0 * half).then_some(since)
            });
            let high = at.lat > 72.5622f64.to_radians();
            let polar = if program {
                (high && matches!(month, 10 | 11 | 0)) || (!high && matches!(month, 4..=6))
            } else {
                sun.never_rises(at)
            };
            Night { since_sunset, polar }
        };
        sun::foe(at, sun, zenith, self.month.r12, night)
    }

    /// Where the absorbing layer is crossed on a hop: the part of Li that doesn't depend on the frequency, and foE.
    fn absorption(&self, ut: usize, at: Place) -> (f64, f64) {
        let sun = &self.suns[self.sun_hour(ut)];
        let zenith = sun.zenith(at);
        let dip = mag::modified_dip(at, mag::field(at, 100.0).dip);
        let p = absorb::exponent(at, dip, self.month.month);
        let noon = match self.method {
            Method::Text => (at.lat - sun.decl).abs(),
            Method::Program => {
                let day = if self.month.month == 5 { 1.0 } else { 0.0 };
                Sun::new(self.month.month, sun.noon(at), day).zenith(at)
            }
        };
        let part = absorb::sun_factor(zenith.min(102f64.to_radians()), p)
            / absorb::sun_factor(noon.min(102f64.to_radians()), p);
        (absorb::at_noon(at, self.month.month) * part, self.foe(ut, at, sun, zenith))
    }

    /// The path at an hour (UTC, 0 to 23).
    pub fn hour(&self, ut: usize) -> Hour<'_> {
        let ut = ut % 24;
        let km = self.route.km;
        let mut hour = Hour {
            circuit: self,
            ut,
            muf: 0.0,
            muf90: 0.0,
            muf10: 0.0,
            operational: 0.0,
            modes: Vec::new(),
            screen: None,
            gyro_along: 0.0,
            atmosphere: Atmosphere::new(self.month.month, self.to, ut, self.method),
        };
        if km <= 9000.0 {
            self.short(ut, &mut hour);
        }
        if let (Some(long), true) = (&self.long, km > 9000.0) {
            hour.muf = long.muf[ut];
            let (lower, upper) = self.deciles(ut, long.lower[ut]);
            (hour.muf90, hour.muf10) = (hour.muf * lower, hour.muf * upper);
            hour.operational = long.upper_ref[ut];
        }
        hour
    }

    fn deciles(&self, ut: usize, at: Place) -> (f64, f64) {
        let local = match self.method {
            Method::Text => at.local(ut as f64),
            Method::Program => self.sun_hour(ut) as f64,
        };
        maps::deciles(at, self.season, local, self.month.r12)
    }

    /// Sections 3 and 5.2: the modes up to 9 000 km, and their MUFs.
    fn short(&self, ut: usize, hour: &mut Hour) {
        let km = self.route.km;
        let mid = self.iono(ut, self.mid.at);
        let mirror = |i: &Iono| (1490.0 / i.m3k - 176.0).min(500.0);
        // The lowest F2 mode: as few hops as the mirror's height allows.
        let reach = geo::horizon(LOWEST, mirror(&mid)).min(4000.0);
        let lowest = (1..=6).find(|&n| reach > km / n as f64);
        let dmax = Basic::new(&mid, self.mid.gyro).dmax.min(4000.0);
        let mut height = mirror(&mid);
        // Past dmax the ionosphere is looked at half a (lowest mode's) hop from each end.
        let far = lowest.filter(|_| km > dmax).map(|n| {
            let half = km / (2.0 * n as f64);
            [half, km - half].map(|x| {
                let p = Point::new(self.route.at(x));
                (p, self.iono(ut, p.at))
            })
        });
        let mut mufs: Vec<(usize, f64)> = Vec::new();
        if let Some(lowest) = lowest {
            let hop = |n: usize| km / n as f64;
            match &far {
                None => {
                    let basic = Basic::new(&mid, self.mid.gyro);
                    mufs.extend((lowest..=6).map(|n| (n, basic.muf(hop(n), dmax))));
                }
                Some(points) => {
                    let basics = points.map(|(p, i)| Basic::new(&i, p.gyro));
                    let least = |f: &dyn Fn(&Basic) -> f64| f(&basics[0]).min(f(&basics[1]));
                    let first = least(&|b| b.muf(hop(lowest), dmax));
                    mufs.push((lowest, first));
                    // (equation 8's dmax may be past 4 000 km)
                    mufs.extend(
                        (lowest + 1..=6)
                            .map(|n| (n, first * least(&|b| b.muf(hop(n), b.dmax) / b.muf(hop(lowest), b.dmax)))),
                    );
                }
            }
        }
        // E modes: foE at the middle, or the lower of the two 1 000 km from the ends.
        let ends = self.ends.as_ref().map(|e| e.map(|p| self.iono(ut, p.at)));
        let lowest_e = (km < 4000.0)
            .then(|| (1..=3).find(|&n| geo::horizon(LOWEST, E_HEIGHT).min(4000.0) > km / n as f64))
            .flatten();
        let foe = ends.map_or(mid.foe, |[a, b]| a.foe.min(b.foe));
        let e_mufs: Vec<(usize, f64)> = lowest_e.map_or(Vec::new(), |lowest| {
            let muf = |n: usize| foe / incidence_cos(geo::elevation(km / n as f64, E_HEIGHT));
            (lowest..=3).map(|n| (n, muf(n))).collect()
        });

        // The path's MUFs: the best of the lowest modes, and the most any mode's deciles give.
        let first = |m: &[(usize, f64)]| m.first().map_or(0.0, |m| m.1);
        let most = |m: &[(usize, f64)]| m.iter().fold(0.0f64, |a, m| a.max(m.1));
        hour.muf = first(&mufs).max(first(&e_mufs));
        let (lower, upper) = self.deciles(ut, self.mid.at);
        hour.muf90 = (most(&mufs) * lower).max(most(&e_mufs) * 0.95);
        hour.muf10 = (most(&mufs) * upper).max(most(&e_mufs) * 1.05);
        hour.operational = (most(&mufs) * self.over_basic(ut, &mid)).max(most(&e_mufs));
        if km > 7000.0
            && km < 9000.0
            && let (Some(points), Some(n)) = (&far, lowest)
        {
            // (section 5.4: each control point with its own dmax)
            let muf = |(p, i): &(Point, Iono)| {
                let b = Basic::new(i, p.gyro);
                b.muf(km / n as f64, b.dmax.min(4000.0))
            };
            hour.muf = muf(&points[0]).min(muf(&points[1]));
        }

        // Where the losses are taken, and the mirror's height for the field strength.
        let mut control = vec![self.mid];
        control.extend(self.ends.iter().flatten().filter(|_| km > 2000.0));
        if let Some(points) = &far {
            control.extend(points.iter().map(|p| p.0));
            // The lowest foF2 of the control points decides.
            let mut candidates = vec![points[0].1, mid, points[1].1];
            if self.method == Method::Program {
                candidates.extend(ends.map(|e| e[1]));
            }
            let least = candidates.iter().fold(&mid, |a, b| if b.fof2 < a.fof2 { b } else { a });
            height = mirror(least);
        }
        let mean = |f: &dyn Fn(&Point) -> f64| control.iter().map(f).sum::<f64>() / control.len() as f64;
        hour.gyro_along = mean(&|p| p.gyro_along);
        // (P.533 looks its table of high-latitude losses up with the time in the middle of the path)
        let clock = match self.method {
            Method::Text => self.mid.at.local(ut as f64),
            Method::Program => self.sun_hour(ut) as f64 + (self.mid.at.lng.to_degrees() / 15.0).trunc(),
        };
        let mode = |hops: usize, muf: f64, f2: bool| {
            let hop = km / hops as f64;
            let height = if f2 { height } else { E_HEIGHT };
            let elevation = geo::elevation(hop, height);
            // (where a hop crosses the D layer, from each of its ends)
            let edge = geo::R0 * (FRAC_PI_2 - elevation - geo::incidence(elevation, D_HEIGHT));
            let crossings = (0..hops).flat_map(|i| [i as f64 * hop + edge, (i + 1) as f64 * hop - edge]);
            Mode {
                hops,
                muf,
                f2,
                elevation,
                incidence: incidence_cos(elevation),
                slant: geo::slant(hop, height) * hops as f64,
                absorption: crossings.map(|x| self.absorption(ut, self.route.at(x))).collect(),
                auroral: mean(&|p| auroral_loss(p.at, self.month.month, hop, clock)),
            }
        };
        hour.modes.extend(e_mufs.iter().map(|&(n, muf)| mode(n, muf, false)));
        // (the lowest F2 mode only with hops the ionosphere at mid-path can make)
        let makes = mufs.iter().enumerate().filter(|(i, (n, _))| *i > 0 || km / *n as f64 <= dmax);
        hour.modes.extend(makes.map(|(_, &(n, muf))| mode(n, muf, true)));
        if km <= 4000.0 {
            let foe = if km <= 2000.0 { mid.foe } else { ends.map_or(mid.foe, |[a, b]| a.foe.max(b.foe)) };
            let points = match &far {
                Some(p) => vec![p[0].1, mid, p[1].1],
                None => vec![mid],
            };
            hour.screen = Some(Screen { foe, points });
        }
    }

    /// The operational MUF over the basic one, for an F2 mode (P.1240, Table 1, up to 30 dBW).
    fn over_basic(&self, ut: usize, mid: &Iono) -> f64 {
        let day = match self.method {
            Method::Text => mid.zenith < FRAC_PI_2,
            Method::Program => {
                let sun = &self.suns[self.sun_hour(ut)];
                let now = self.sun_hour(ut) as f64;
                sun.half_day(self.mid.at, 90.833f64.to_radians()).is_some_and(|half| {
                    let noon = 12.0 - self.mid.at.lng.to_degrees() / 15.0 - sun.eot / 60.0;
                    now > (noon - half).rem_euclid(24.0) && now < (noon + half).rem_euclid(24.0)
                })
            }
        };
        match (self.season, day) {
            (Season::Winter, true) => 1.20,
            (Season::Winter, false) => 1.30,
            (Season::Equinox, true) => 1.15,
            (Season::Equinox, false) => 1.25,
            (Season::Summer, true) => 1.10,
            (Season::Summer, false) => 1.20,
        }
    }

    /// Section 5.3, for 24 hours; and its first and last-but-one crossings of the D layer.
    fn long(&self, day: f64) -> (Long, Place, Place) {
        const HEIGHT: f64 = 300.0;
        let km = self.route.km;
        // The upper reference: hops of 4 000 km at most that leave at 3° or more.
        let mut hops = (km / 4000.0).ceil();
        if geo::elevation(km / hops, HEIGHT) < LOWEST {
            hops += 1.0;
        }
        let hop = km / hops;
        let elevation = geo::elevation(hop, HEIGHT);
        let slant = geo::slant(hop, HEIGHT) * hops;
        let points = [hop / 2.0, km - hop / 2.0].map(|x| Point::new(self.route.at(x)));
        let gyro = (points[0].gyro + points[1].gyro) / 2.0;
        // Equation 30.
        let reach = [
            -2.40074637494790e-24,
            25.8520201885984e-21,
            -92.4986988833091e-18,
            102.342990689362e-15,
            22.0776941764705e-12,
            87.4376851991085e-9,
            29.1996868566837e-6,
            0.0,
        ]
        .iter()
        .fold(0.0, |sum, c| sum * hop + c);
        let muf = points.map(|p| -> [f64; 24] {
            std::array::from_fn(|ut| {
                let (fof2, m3k) = self.month.at(ut, p.at, self.method);
                let zero = fof2 + p.gyro / 2.0;
                zero + (1.1 * fof2 * m3k - zero) * reach
            })
        });
        // Equation 32: K, between its north-south and east-west figures by the path's direction in the middle.
        let east = self.route.eastwards(km / 2.0);
        let (w, x, y) = (0.2 - 0.1 * east, 0.2 + 1.0 * east, 0.4 + 0.2 * east);
        let upper = [0, 1].map(|i| -> [f64; 24] {
            let noon = (12.0 - points[i].at.lng.to_degrees() / 15.0) as usize % 24;
            let (at_noon, least) = (muf[i][noon], muf[i].iter().fold(f64::MAX, |a, &b| a.min(b)));
            std::array::from_fn(|ut| {
                let now = muf[i][ut];
                let k = 1.2 + w * now / at_noon + x * ((at_noon / now).cbrt() - 1.0) + y * (least / at_noon).powi(2);
                k * now
            })
        });
        // The lower reference: hops of 3 000 km at most, and the sun where each crosses the D layer.
        let l_hops = (km / 3000.0).ceil();
        let l_hop = km / l_hops;
        let l_elevation = geo::elevation(l_hop, HEIGHT);
        let i90 = geo::incidence(l_elevation, D_HEIGHT);
        let edge = geo::R0 * (FRAC_PI_2 - l_elevation - i90);
        let crossings: Vec<Place> = (0..l_hops as usize)
            .flat_map(|i| [i as f64 * l_hop + edge, (i + 1) as f64 * l_hop - edge])
            .map(|x| self.route.at(x))
            .collect();
        let night = (km / 3000.0).sqrt();
        let anomaly = winter_anomaly(self.mid.at, self.month.month) + 1.0;
        let mut lower: [f64; 24] = std::array::from_fn(|ut| {
            let sun = Sun::new(self.month.month, ut as f64, day);
            let lit: f64 = crossings.iter().map(|p| sun.cos_zenith(*p).max(0.0).sqrt()).sum();
            // (R12 doesn't stop at 160 here)
            let a = (1.0 + 0.009 * self.month.r12) * lit / (i90.cos() * (9.5e6 / slant).ln());
            ((5.3 * a.sqrt() - gyro) * anomaly).max(night)
        });
        // Equations 37 and 38: after sunset the absorption goes slowly.
        const DECAY: f64 = 0.7945;
        let dusk = (0..24).find(|&t| lower[(t + 23) % 24] >= 2.0 * night && lower[t] <= 2.0 * night);
        if let Some(t) = dusk {
            let (before, now) = (lower[(t + 23) % 24], lower[t]);
            let dt = if before > now { (2.0 * night - now) / (before - now) } else { 0.0 };
            let new = DECAY * before * (dt * (1.0 - DECAY) + DECAY);
            lower[t] = if self.method == Method::Program { new } else { new.max(now) };
            for i in 1..4 {
                lower[(t + i) % 24] = lower[(t + i) % 24].max(lower[(t + i - 1) % 24] * DECAY);
            }
        }
        let turn = km / geo::R0;
        let long = Long {
            muf: std::array::from_fn(|ut| muf[0][ut].min(muf[1][ut])),
            lower: std::array::from_fn(|ut| points[usize::from(muf[0][ut] >= muf[1][ut])].at),
            upper_ref: std::array::from_fn(|ut| upper[0][ut].min(upper[1][ut])),
            lower_ref: lower,
            gyro,
            elevation,
            free: 139.6 - 20.0 * slant.log10(),
            focus: (10.0 * (turn / turn.sin().abs()).log10()).min(15.0),
        };
        (long, crossings[0], crossings[crossings.len() - 2])
    }
}

/// The cosine of the angle of incidence at 110 km of a ray leaving at an elevation.
fn incidence_cos(elevation: f64) -> f64 {
    geo::incidence(elevation, E_HEIGHT).cos()
}

/// Equations 3 to 6 at a control point.
struct Basic {
    b: f64,
    /// The longest hop, before it's held at 4 000 km.
    dmax: f64,
    fof2: f64,
    gyro: f64,
}

impl Basic {
    fn new(i: &Iono, gyro: f64) -> Self {
        let x = (i.fof2 / i.foe).max(2.0);
        let m = i.m3k;
        let b = m - 0.124 + (m * m - 4.0) * (0.0215 + 0.005 * (7.854 / x - 1.9635).sin());
        let x2 = x * x;
        let dmax =
            4780.0 + (12610.0 + 2140.0 / x2 - 49720.0 / (x2 * x2) + 688900.0 / (x2 * x2 * x2)) * (1.0 / b - 0.303);
        Self { b, dmax, fof2: i.fof2, gyro }
    }

    fn muf(&self, hop: f64, dmax: f64) -> f64 {
        let c = |d: f64| {
            let z = 1.0 - 2.0 * d / dmax;
            [0.096, 0.181, 0.088, -0.090, -0.424, -0.591, 0.74].iter().fold(0.0, |sum, a| sum * z + a)
        };
        (1.0 + c(hop.min(dmax)) / c(3000.0) * (self.b - 1.0)) * self.fof2 + self.gyro / 2.0 * (1.0 - hop / dmax)
    }
}

/// Section 5.1's mirror height for an F2 hop at a frequency (km).
fn mirror_height(i: &Iono, hop: f64, mhz: f64, r12: f64, method: Method) -> f64 {
    let poly = |x: f64, a: &[f64]| a.iter().fold(0.0, |sum, c| sum * x + c);
    let x = i.fof2 / i.foe;
    let y = x.max(1.8);
    let delta = 0.18 / (y - 1.4) + 0.096 * (r12.min(R12_MAX) - 25.0) / 150.0;
    let h = 1490.0 / (i.m3k + delta) - 316.0;
    let xr = mhz / i.fof2;
    let height = if x <= 3.33 {
        let j = poly(y, &[-0.7126, 5.863, -16.13, 16.07]);
        let u = 8e-5 * (h - 80.0) * (1.0 + 11.0 * y.powf(-2.2)) + 1.2e-3 * h * y.powf(-3.6);
        115.0 + h * j + u * hop
    } else if xr >= 1.0 {
        let e = poly(xr, &[-0.09707, 0.6870, -0.7506, 0.6]);
        let f = if xr <= 1.71 { poly(xr, &[-1.862, 12.95, -32.03, 33.50, -10.91]) } else { 1.21 + 0.2 * xr };
        let linear = if method == Method::Program { 0.0 } else { 90.47 };
        let g = if xr <= 3.7 { poly(xr, &[-2.102, 19.50, -63.15, linear, -44.73]) } else { 19.25 };
        let a = (hop - 160.0 - (h + 43.0) * g) / (h + 140.0);
        let low = 140.0 + (h - 47.0) * e;
        let more = 150.0 + (h - 17.0) * f - low;
        low + if more >= 0.0 && a >= 0.0 { more * 2.4f64.powf(-a) } else { more }
    } else {
        let z = xr.max(0.1);
        let low = 151.0 + (h - 47.0) * poly(z, &[0.1906, 0.00583, 0.1936]);
        let more = 141.0 + (h - 24.0) * poly(z, &[0.645, 0.883, 0.162]) - low;
        let d = (0.115 * hop / (z * (h + 140.0))).min(0.65);
        low + if more >= 0.0 { more * poly(d, &[-7.535, 15.75, -8.834, -0.378, 1.0]) } else { more }
    };
    height.min(800.0)
}

/// Equation 33's winter-anomaly factor (Table 5).
fn winter_anomaly(at: Place, month: usize) -> f64 {
    const AT_60: [[f64; 12]; 2] = [
        [0.30, 0.15, 0.03, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.03, 0.15, 0.30],
        [0.0, 0.0, 0.0, 0.03, 0.15, 0.30, 0.30, 0.15, 0.03, 0.0, 0.0, 0.0],
    ];
    let lat = at.lat.to_degrees().abs();
    let near = if lat < 60.0 { (lat - 30.0) / 30.0 } else { (90.0 - lat) / 30.0 };
    AT_60[usize::from(at.lat < 0.0)][month] * near.max(0.0)
}

/// Table 2: the auroral and other losses (dB) at a place, for a hop length and a local time.
fn auroral_loss(at: Place, month: usize, hop: f64, local: f64) -> f64 {
    /// [hops to 2 500 km, longer][winter, equinox, summer][77.5° or more, 72.5°.. 42.5°][01-04, 04-07.. 22-01], tenths.
    const LOSS: [[[[u8; 8]; 8]; 3]; 2] = [
        [
            [
                [20, 66, 62, 15, 5, 14, 15, 10],
                [34, 83, 86, 9, 5, 25, 30, 30],
                [62, 156, 128, 23, 15, 46, 70, 50],
                [70, 160, 140, 36, 20, 68, 98, 66],
                [20, 45, 66, 14, 8, 27, 30, 20],
                [13, 10, 32, 3, 4, 18, 23, 9],
                [9, 6, 22, 2, 2, 12, 15, 6],
                [4, 3, 11, 1, 1, 6, 7, 3],
            ],
            [
                [14, 25, 74, 38, 10, 24, 24, 33],
                [33, 110, 116, 51, 26, 40, 60, 70],
                [65, 120, 214, 85, 48, 60, 100, 137],
                [67, 112, 170, 90, 72, 90, 109, 150],
                [24, 44, 75, 50, 26, 48, 55, 61],
                [17, 20, 50, 30, 22, 40, 30, 40],
                [11, 13, 33, 20, 14, 26, 20, 26],
                [5, 6, 16, 10, 7, 13, 10, 13],
            ],
            [
                [22, 27, 12, 23, 22, 38, 42, 38],
                [24, 30, 28, 30, 27, 42, 48, 45],
                [49, 42, 62, 45, 38, 54, 77, 72],
                [65, 48, 90, 60, 48, 91, 95, 89],
                [32, 27, 40, 30, 30, 65, 67, 50],
                [25, 18, 24, 23, 26, 50, 46, 40],
                [16, 12, 16, 15, 17, 33, 31, 26],
                [8, 6, 8, 7, 8, 16, 15, 13],
            ],
        ],
        [
            [
                [15, 27, 25, 8, 0, 9, 8, 16],
                [25, 45, 43, 8, 3, 16, 20, 48],
                [55, 50, 70, 19, 5, 30, 45, 96],
                [53, 70, 59, 20, 7, 40, 45, 100],
                [16, 24, 27, 6, 4, 17, 18, 35],
                [9, 10, 13, 1, 1, 10, 15, 14],
                [6, 6, 8, 1, 1, 6, 10, 5],
                [3, 3, 4, 0, 0, 3, 5, 4],
            ],
            [
                [10, 12, 27, 30, 6, 20, 23, 16],
                [18, 29, 41, 57, 15, 32, 56, 36],
                [37, 56, 77, 81, 35, 50, 95, 73],
                [39, 52, 76, 90, 50, 75, 100, 79],
                [14, 20, 32, 38, 18, 40, 54, 34],
                [9, 9, 18, 20, 13, 31, 27, 20],
                [6, 6, 12, 13, 8, 20, 18, 13],
                [3, 3, 6, 6, 4, 10, 9, 6],
            ],
            [
                [19, 38, 22, 11, 21, 12, 23, 24],
                [19, 46, 29, 13, 22, 13, 28, 27],
                [44, 63, 59, 19, 33, 17, 44, 45],
                [55, 85, 76, 26, 42, 32, 55, 57],
                [28, 38, 37, 14, 27, 16, 45, 32],
                [22, 24, 22, 10, 22, 12, 44, 25],
                [14, 16, 14, 6, 14, 8, 29, 16],
                [7, 8, 7, 3, 7, 4, 14, 8],
            ],
        ],
    ];
    let lat = at.geomagnetic_lat().to_degrees().abs();
    if lat < 42.5 {
        return 0.0;
    }
    let band = 7 - (((lat - 42.5) / 5.0) as usize).min(7);
    let season = match (month, at.lat >= 0.0) {
        (11 | 0 | 1, true) | (5..=7, false) => 0,
        (11 | 0 | 1, false) | (5..=7, true) => 2,
        _ => 1,
    };
    // (before midnight the day before, the program has it at midnight still)
    let time = if local < 1.0 { 7 } else { (((local % 24.0) + 23.0) % 24.0 / 3.0) as usize };
    f64::from(LOSS[usize::from(hop > 2500.0)][season][band][time.min(7)]) / 10.0
}

/// P.842's Table 2: how far the signal's lower and upper deciles are from its median (dB), by frequency over MUF.
fn day_to_day(over_muf: f64, polar: bool) -> (f64, f64) {
    const UP_TO: [f64; 9] = [0.8, 1.0, 1.2, 1.4, 1.6, 1.8, 2.0, 3.0, 4.0];
    const LOWER: [[f64; 10]; 2] = [
        [8.0, 12.0, 13.0, 10.0, 8.0, 8.0, 8.0, 7.0, 6.0, 5.0],
        [11.0, 16.0, 17.0, 13.0, 11.0, 11.0, 11.0, 9.0, 8.0, 7.0],
    ];
    const UPPER: [[f64; 10]; 2] =
        [[6.0, 8.0, 12.0, 13.0, 12.0, 9.0, 9.0, 8.0, 7.0, 7.0], [9.0, 11.0, 12.0, 13.0, 12.0, 9.0, 9.0, 8.0, 7.0, 7.0]];
    let i = UP_TO.iter().position(|&u| over_muf <= u).unwrap_or(9);
    (LOWER[usize::from(polar)][i], UPPER[usize::from(polar)][i])
}

fn db_sum(all: impl Iterator<Item = f64>) -> Option<f64> {
    let sum: f64 = all.map(|x| 10f64.powf(x / 10.0)).sum();
    (sum > 0.0).then(|| 10.0 * sum.log10())
}

impl Hour<'_> {
    /// The signal at a frequency (MHz, 1.6 to 30).
    pub fn at(&self, mhz: f64, link: &Link) -> Prediction {
        let c = self.circuit;
        let km = c.route.km;
        // What a receiver with no gain makes of a field.
        let to_power = -20.0 * mhz.log10() - 107.2;
        let power_kw = 10.0 * (link.watts.max(1e-6) / 1000.0).log10();
        // Each mode's field, and what the receiver has of it (none of either past 9 000 km).
        let modes: Vec<(&Mode, f64, f64)> = self
            .modes(mhz)
            .map(|m| {
                let field = self.mode_field(m, mhz, power_kw, link);
                (m, field, field + link.rx.gain(mhz, m.elevation) + to_power)
            })
            .collect();
        let mut field = db_sum(modes.iter().map(|m| m.1));
        let mut power = db_sum(modes.iter().map(|m| m.2));
        let mut strongest = modes.iter().reduce(|a, b| if b.2 > a.2 { b } else { a }).map(|m| m.0);
        if let Some(long) = &c.long
            && km > 7000.0
        {
            let far = self.long_field(long, mhz, power_kw + link.tx.low_gain(mhz));
            let near = field;
            let whole = if km < 9000.0 {
                // Section 5.4: from one method to the other (no short mode at all counts as nothing).
                let x = |e: f64| 10f64.powf(e / 100.0);
                let short = near.map_or(0.0, x);
                100.0 * (short + (km - 7000.0) / 2000.0 * (x(far) - short)).log10()
            } else {
                far
            };
            field = Some(whole);
            power = Some(whole + link.rx.low_gain(mhz) + to_power);
            strongest = None;
        }

        let (man_made, galactic) = others(link.man_made, mhz);
        let noise = Noise { atmospheric: self.atmosphere.at(mhz), man_made, galactic };
        let total = noise.total(|_| 0.0);
        let (day_lower, day_upper) = day_to_day(mhz / self.muf, c.polar);
        let swing = |by: f64, day: f64, within: f64| (10.0 * (by / total).log10()).hypot(day).hypot(within);
        let snr_upper = swing(noise.total(|s| -s.lower), day_upper, 5.0);
        let snr_lower = swing(noise.total(|s| s.upper), day_lower, 8.0);
        let snr = power.map(|p| p - 10.0 * total.log10() - 10.0 * link.bandwidth.log10() + 204.0);
        // P.842, Table 1, step 11.
        let reliability = snr.map_or(0.0, |snr| {
            let over = snr - link.wanted_snr;
            if over >= 0.0 {
                (130.0 - 80.0 / (1.0 + over / snr_lower)).min(100.0)
            } else {
                (80.0 / (1.0 - over / snr_upper) - 30.0).max(0.0)
            }
        });
        Prediction {
            field,
            power,
            noise,
            snr,
            snr_upper,
            snr_lower,
            reliability,
            elevation: strongest.map(|m| m.elevation).or(c.long.as_ref().map(|l| l.elevation)),
            hops: strongest.map(|m| m.hops),
        }
    }

    /// The part of the month's days (0 to 100) the operational MUF reaches a frequency at this hour, by its deciles
    /// (a normal distribution to each side of the median).
    pub fn days_reaching(&self, mhz: f64) -> f64 {
        if self.operational <= 0.0 || self.muf <= 0.0 {
            return 0.0;
        }
        let over = mhz / self.operational - 1.0;
        let decile = if over > 0.0 { self.muf10 } else { self.muf90 } / self.muf - 1.0;
        let z = 1.2816 * over / decile.abs().max(0.01);
        // The normal distribution's tail (Abramowitz and Stegun 26.2.17, to 1e-7).
        let t = 1.0 / (1.0 + 0.2316419 * z.abs());
        let poly = t * (0.319381530 + t * (-0.356563782 + t * (1.781477937 + t * (-1.821255978 + t * 1.330274429))));
        let tail = (-z * z / 2.0).exp() / std::f64::consts::TAU.sqrt() * poly;
        100.0 * if z > 0.0 { tail } else { 1.0 - tail }
    }

    /// How good a frequency is for a link, 0 to 100, for words, not odds: the reliability, but no more than the days
    /// there's an ionosphere for it. P.533's loss above the MUF is that of scatter, which alone would have a strong
    /// station "workable" in the middle of its skip zone.
    pub fn openness(&self, mhz: f64, link: &Link) -> f64 {
        self.at(mhz, link).reliability.min(self.days_reaching(mhz))
    }

    /// The modes that carry a frequency: those the E layer doesn't stop (section 4).
    fn modes(&self, mhz: f64) -> impl Iterator<Item = &Mode> {
        self.modes.iter().filter(move |m| {
            let Some(screen) = self.screen.as_ref().filter(|_| m.f2) else { return true };
            let c = self.circuit;
            let hop = c.route.km / m.hops as f64;
            let height = |i: &Iono| mirror_height(i, hop, mhz, c.month.r12, c.method);
            let height = screen.points.iter().map(height).sum::<f64>() / screen.points.len() as f64;
            1.05 * screen.foe / incidence_cos(geo::elevation(hop, height)) < mhz
        })
    }

    /// Equations 17 to 27: a mode's field (dBµV/m).
    fn mode_field(&self, m: &Mode, mhz: f64, power_kw: f64, link: &Link) -> f64 {
        let c = self.circuit;
        let program = c.method == Method::Program;
        let vertical = mhz * m.incidence;
        let crossed: f64 = m.absorption.iter().map(|(a, foe)| a * absorb::penetration(vertical / foe)).sum();
        let absorbed = m.hops as f64 * (1.0 + 0.0067 * c.month.r12.min(R12_MAX)) * crossed
            / m.absorption.len() as f64
            / ((mhz + self.gyro_along).powi(2) * m.incidence);
        let over = mhz / m.muf - 1.0;
        let above_muf = match (over > 0.0, m.f2, program) {
            (false, ..) => 0.0,
            (_, false, false) => (130.0 * over * over).min(81.0),
            (_, true, false) => (36.0 * over.sqrt()).min(62.0),
            (_, false, true) => (46.0 * over.sqrt() + 5.0).min(58.0),
            (_, true, true) if c.route.km <= 3000.0 => (36.0 * over.sqrt() + 5.0).min(60.0),
            (_, true, true) => (70.0 * over + 8.0).min(80.0),
        };
        let ground = 2.0 * (m.hops - 1) as f64;
        let rest = if program { 9.14 } else { 8.72 };
        let loss = 32.45 + 20.0 * m.slant.log10() + absorbed + above_muf + ground + m.auroral + rest;
        136.6 + power_kw + link.tx.gain(mhz, m.elevation) - loss
    }

    /// Equation 39: the field of a long path (dBµV/m), `power` with the antenna's gain in it (dBkW).
    fn long_field(&self, long: &Long, mhz: f64, power: f64) -> f64 {
        let square = |f: f64| (f + long.gyro).powi(2);
        let (upper, lower, f) = (square(long.upper_ref[self.ut]), square(long.lower_ref[self.ut]), square(mhz));
        let lost = upper / (upper + lower) * (lower / f + f / upper);
        let rest = if self.circuit.method == Method::Program { -0.17 } else { -0.14 };
        long.free * (1.0 - lost) - 30.0 + power + long.focus - rest
    }

    /// The lower and upper reference frequencies (MHz) of a path of 7 000 km or more.
    pub fn references(&self) -> Option<(f64, f64)> {
        self.circuit.long.as_ref().map(|l| (l.lower_ref[self.ut], l.upper_ref[self.ut]))
    }
}
