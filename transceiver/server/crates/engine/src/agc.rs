//! The LNA's gain control, ported from the radiod driver (radiod/hl2.c). It runs the ADC as hot as it safely goes,
//! so the weak signals on the quiet upper bands sit above the ADC's own noise, with the ADC clipping only
//! occasionally. The radio reports the ADC's peak and clipped samples for every 0.85 ms window; every 100 ms block:
//!
//! - **raise:** 2 s after any change, straight to the gain that brings the loudest blocks (the 99.5th percentile of
//!   the block peaks over the last 10 s) to the target, just under full scale, when they are below the low mark.
//! - **budget:** up to 2 blocks with clipping in 10 s are tolerated. More: −3 dB, at most every 0.5 s, if the band is
//!   near full scale (its 90th percentile within 8 dB of the target); otherwise the clips are impulses (static
//!   crashes), which a lower gain would not stop. A block with 20 % of its windows clipping: −12 dB at once.
//! - **ceiling:** a cut for clipping caps the gain 1 dB under the gain that clipped (or at the gain before a raise
//!   that clipped within a minute) for 30 s, doubling up to 2 minutes if it clips again. A raise may pass it as far
//!   as every block of the last 10 s stays under the target.
//! - **pre-empt:** the median of the block peaks over 3 s above the high mark: −3 dB.

use std::collections::VecDeque;

const HIST: usize = 600;
const TOP_Q: f64 = 0.995;
const CLIP_BUDGET: usize = 2;
const RAISE_S: f64 = 10.0;
const NO_CEILING: i32 = 99;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub min_db: i32,
    pub max_db: i32,
    /// dBFS: where a raise brings the loudest blocks.
    pub target: f64,
    /// dBFS: a raise needs the loudest blocks below this.
    pub low: f64,
    /// dBFS: the 3 s median of block peaks above this takes 3 dB off.
    pub high: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { min_db: -12, max_db: 48, target: -0.5, low: -1.5, high: -0.3 }
    }
}

/// One 100 ms block of ADC status.
#[derive(Clone, Copy, Debug, Default)]
pub struct Block {
    pub windows: u32,
    pub peak: u16,
    pub clip_samples: u32,
    pub clip_windows: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Manual,
    Raising,
    Holding,
    Clipping,
    Ceiling,
    PreEmpt,
}

#[derive(Clone, Copy)]
struct Entry {
    t: f64,
    in_db: f64,
    clip: bool,
}

pub struct Agc {
    pub settings: Settings,
    pub on: bool,
    pub gain: i32,
    pub state: State,
    /// Why the last change was made (for the log and the client).
    pub why: String,
    hist: VecDeque<Entry>,
    t_change: f64,
    t_attack: f64,
    t_increase: f64,
    gain_before_increase: i32,
    pub ceiling: i32,
    pub ceil_until: f64,
    ceil_t: f64,
    warned_min: bool,
    scratch: Vec<f64>,
}

pub fn peak_dbfs(pk: u16) -> f64 {
    20.0 * (pk.max(1) as f64 / 2047.0).log10()
}

fn percentile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return -200.0;
    }
    v.sort_by(f64::total_cmp);
    v[(q * (v.len() - 1) as f64 + 0.5).floor() as usize]
}

impl Agc {
    pub fn new(on: bool, gain: i32) -> Agc {
        Agc {
            settings: Settings::default(),
            on,
            gain,
            state: if on { State::Holding } else { State::Manual },
            why: String::new(),
            hist: VecDeque::with_capacity(HIST),
            t_change: f64::NEG_INFINITY,
            t_attack: f64::NEG_INFINITY,
            t_increase: f64::NEG_INFINITY,
            gain_before_increase: gain,
            ceiling: NO_CEILING,
            ceil_until: f64::NEG_INFINITY,
            ceil_t: 0.0,
            warned_min: false,
            scratch: Vec::with_capacity(HIST),
        }
    }

    fn change(&mut self, ng: i32, why: String) -> i32 {
        let ng = ng.clamp(self.settings.min_db, self.settings.max_db);
        if ng != self.gain {
            tracing::info!("AGC: LNA {} -> {} dB: {}", self.gain, ng, why);
            self.why = why;
        }
        ng
    }

    /// The gain was set on the radio (by the AGC or by hand).
    pub fn applied(&mut self, db: i32, now: f64) {
        if db != self.gain {
            self.t_change = now;
        }
        self.gain = db;
    }

    /// Every 100 ms: the gain to use from now on.
    pub fn step(&mut self, b: &Block, now: f64) -> i32 {
        if now >= self.ceil_until && self.ceiling != NO_CEILING {
            tracing::info!("AGC: ceiling {} dB lapsed", self.ceiling);
            self.ceiling = NO_CEILING;
        }
        if now - self.ceil_until > 2.0 * self.ceil_t {
            self.ceil_t = 0.0;
        }
        if !self.on {
            self.state = State::Manual;
            return self.gain;
        }
        if b.windows == 0 || now - self.t_change < 0.15 {
            return self.gain;
        }
        if self.hist.len() == HIST {
            self.hist.pop_front();
        }
        self.hist.push_back(Entry { t: now, in_db: peak_dbfs(b.peak) - self.gain as f64, clip: b.clip_windows > 0 });

        let (mut clip10, mut clipr) = (0usize, 0usize);
        for e in self.hist.iter().filter(|e| e.clip) {
            let age = now - e.t;
            if age <= 10.0 && e.t > self.t_change {
                clip10 += 1;
            }
            if age <= RAISE_S {
                clipr += 1;
            }
        }
        self.scratch.clear();
        self.scratch.extend(self.hist.iter().filter(|e| now - e.t <= 30.0).map(|e| e.in_db));
        let lvl90 = if self.scratch.len() >= 30 { percentile(&mut self.scratch, 0.9) + self.gain as f64 } else { 0.0 };

        let s = self.settings;
        let sev_n = (b.windows / 5).max(2);
        let severe = b.clip_windows >= sev_n;
        let over = clip10 > CLIP_BUDGET && lvl90 >= s.target - 8.0;
        if (severe || over) && now - self.t_attack >= 0.5 {
            self.state = State::Clipping;
            if self.gain <= s.min_db {
                if !self.warned_min {
                    tracing::warn!("AGC: clipping at the lowest gain allowed ({} dB)", s.min_db);
                }
                self.warned_min = true;
                return self.gain;
            }
            self.warned_min = false;
            let mut ceil = self.gain - 1;
            if now - self.t_increase < 60.0 && self.gain_before_increase < ceil {
                ceil = self.gain_before_increase;
            }
            let again = now < self.ceil_until + self.ceil_t;
            self.ceil_t = if again && self.ceil_t > 0.0 { (2.0 * self.ceil_t).min(120.0) } else { 30.0 };
            self.ceiling = if now < self.ceil_until && self.ceiling < ceil { self.ceiling } else { ceil };
            self.ceil_until = now + self.ceil_t;
            self.t_attack = now;
            let why = if severe {
                format!(
                    "heavy clipping ({} of {} windows, {} samples); ceiling {} dB for {:.0} s",
                    b.clip_windows, b.windows, b.clip_samples, self.ceiling, self.ceil_t
                )
            } else {
                format!("clipping in {clip10} blocks within 10 s; ceiling {} dB for {:.0} s", self.ceiling, self.ceil_t)
            };
            return self.change(self.gain - if severe { 12 } else { 3 }, why);
        }

        if now - self.t_change >= 3.0 && now - self.t_attack >= 3.0 {
            self.scratch.clear();
            let g = self.gain as f64;
            self.scratch.extend(self.hist.iter().filter(|e| now - e.t <= 3.0).map(|e| e.in_db + g));
            if self.scratch.len() >= 20 {
                let p50 = percentile(&mut self.scratch, 0.5);
                if p50 > s.high && self.gain > s.min_db {
                    self.t_attack = now;
                    self.state = State::PreEmpt;
                    return self
                        .change(self.gain - 3, format!("peaks near full scale ({p50:.1} dBFS, median over 3 s)"));
                }
            }
        }

        if now - self.t_change >= 2.0 && now - self.t_attack >= 2.0 && clipr <= CLIP_BUDGET {
            self.scratch.clear();
            self.scratch.extend(self.hist.iter().filter(|e| now - e.t <= RAISE_S).map(|e| e.in_db));
            let n = self.scratch.len();
            if n >= 30 {
                let mx = self.scratch.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                let top = percentile(&mut self.scratch, TOP_Q) + self.gain as f64;
                if top < s.low {
                    let mut lim = s.max_db;
                    if now < self.ceil_until && self.ceiling < lim {
                        let clear = (s.target - mx).floor() as i32;
                        lim = clear.max(self.ceiling).min(s.max_db);
                    }
                    let ng = self.gain + (s.target - top).floor() as i32;
                    if ng > self.gain && lim > self.gain {
                        self.t_increase = now;
                        self.gain_before_increase = self.gain;
                        self.state = State::Raising;
                        let why = format!("level low (loudest blocks {top:.1} dBFS over {:.0} s)", n as f64 * 0.1);
                        return self.change(ng.min(lim), why);
                    }
                }
            }
        }
        self.state = if now < self.ceil_until && self.ceiling != NO_CEILING { State::Ceiling } else { State::Holding };
        self.gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A band whose loudest signal is `level` dBFS input-referred (at 0 dB gain).
    fn run(agc: &mut Agc, level: f64, secs: f64, t0: f64) -> f64 {
        let mut t = t0;
        while t < t0 + secs {
            let out = level + agc.gain as f64;
            let clip = out >= 0.0;
            let peak = (2047.0 * 10f64.powf(out.min(0.0) / 20.0)) as u16;
            let b = Block {
                windows: 117,
                peak,
                clip_samples: if clip { 50 } else { 0 },
                clip_windows: if clip { 60 } else { 0 },
            };
            let g = agc.step(&b, t);
            if g != agc.gain {
                agc.applied(g, t);
            }
            t += 0.1;
        }
        t
    }

    #[test]
    fn raises_to_just_under_full_scale() {
        let mut a = Agc::new(true, 0);
        run(&mut a, -40.0, 20.0, 0.0);
        // Peak brought to the target (−0.5 dBFS): 39 dB (floor of 39.5).
        assert_eq!(a.gain, 39);
    }

    #[test]
    fn heavy_clipping_cuts_and_sets_a_ceiling() {
        let mut a = Agc::new(true, 30);
        let t = run(&mut a, -20.0, 1.0, 0.0);
        assert!(a.gain <= 18, "gain {}", a.gain);
        assert!(a.ceiling < 30);
        // The signal goes away: the ceiling lets the raise pass once the blocks stay under the target.
        run(&mut a, -60.0, 15.0, t);
        assert!(a.gain > 30, "gain {}", a.gain);
    }

    #[test]
    fn manual_never_changes() {
        let mut a = Agc::new(false, 10);
        run(&mut a, -10.0, 5.0, 0.0);
        assert_eq!(a.gain, 10);
        assert_eq!(a.state, State::Manual);
    }
}
