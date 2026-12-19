//! The noise gate (the transmit chain's stage 2b, after the mic gain and Input NR): the audio let through while the voice is
//! there and turned down by the range between words, so the room's noise doesn't go out on the air.
//!
//! The detector is a 5 ms RMS on the voice band (300 Hz to 3 kHz: rumble and hiss don't open it), read as a sine's
//! peak in dBFS. It opens at the threshold and closes 4 dB below it (no chatter on a level that hovers), after the
//! hold; the gain moves in straight lines of dB (the range to 0 in 1 ms opening, to the range in the release time
//! closing). The look-ahead delays the audio, not the detector: the gate is open when the first syllable arrives.
//!
//! It comes after Input NR (stage 2a): noise Input NR took out doesn't open it. VOX hears the microphone through both
//! (`vox.rs`, the same stages beside the chain), so it keys only on what the gate lets through.

use crate::tx::{Biquad, RATE};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GateParams {
    pub on: bool,
    /// Opens above this, dBFS (after the mic gain).
    pub threshold_dbfs: f32,
    /// The closed gate's gain, dB (≤ 0).
    pub range_db: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
    pub lookahead_ms: f32,
}

impl Default for GateParams {
    fn default() -> Self {
        GateParams {
            on: false,
            threshold_dbfs: -45.0,
            range_db: -40.0,
            hold_ms: 200.0,
            release_ms: 100.0,
            lookahead_ms: 10.0,
        }
    }
}

impl GateParams {
    /// Every field in range.
    pub fn clamped(self) -> GateParams {
        GateParams {
            on: self.on,
            threshold_dbfs: self.threshold_dbfs.clamp(-80.0, -10.0),
            range_db: self.range_db.clamp(-80.0, -3.0),
            hold_ms: self.hold_ms.clamp(0.0, 1_000.0),
            release_ms: self.release_ms.clamp(5.0, 1_000.0),
            lookahead_ms: self.lookahead_ms.clamp(0.0, MAX_LOOKAHEAD_MS),
        }
    }
    /// The audio's delay, samples (none while off).
    pub fn delay(&self) -> usize {
        if self.on { (self.lookahead_ms.clamp(0.0, MAX_LOOKAHEAD_MS) * RATE / 1000.0).round() as usize } else { 0 }
    }
}

pub const MAX_LOOKAHEAD_MS: f32 = 50.0;
pub const HYSTERESIS_DB: f32 = 4.0;
const ATTACK_MS: f32 = 1.0;
/// A change of delay (the look-ahead, or the gate on or off) crossfades between the two over this many samples.
const FADE: usize = 240;
const RING: usize = 4096; // > the longest look-ahead (2400), a power of two

pub struct Gate {
    hp: Biquad,
    lp: Biquad,
    ms: f32,
    hold_left: f32,
    ring: Vec<f32>,
    w: usize,
    delay: usize,
    prev_delay: usize,
    fade: usize,
    /// Open now (the detector's view, ahead of the audio by the look-ahead).
    pub open: bool,
    /// The gain now, dB.
    pub gain_db: f32,
}

/// One block's reading: the detector's loudest level (dBFS), the deepest gain (dB), open at any point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GateMeter {
    pub level_dbfs: f32,
    pub gain_db: f32,
    pub open: bool,
}

impl Gate {
    /// A gate starting closed (an over starts in silence), its delay already the look-ahead.
    pub fn new(p: &GateParams) -> Gate {
        Gate {
            hp: Biquad::highpass(300.0, std::f32::consts::FRAC_1_SQRT_2),
            lp: Biquad::lowpass(3_000.0, std::f32::consts::FRAC_1_SQRT_2),
            ms: 0.0,
            hold_left: 0.0,
            ring: vec![0.0; RING],
            w: 0,
            delay: p.delay(),
            prev_delay: p.delay(),
            fade: 0,
            open: !p.on,
            gain_db: if p.on { p.range_db.min(0.0) } else { 0.0 },
        }
    }

    /// The audio's delay in force, samples.
    pub fn delay(&self) -> usize {
        self.delay
    }

    /// A block in place: gated, and delayed by the look-ahead. Off, the audio passes untouched (after any crossfade
    /// from the delay it had).
    pub fn process(&mut self, x: &mut [f32], p: &GateParams) -> GateMeter {
        let want = p.delay();
        if want != self.delay {
            self.prev_delay = self.delay;
            self.delay = want;
            self.fade = FADE;
        }
        let range = p.range_db.min(0.0);
        let up = -range / (ATTACK_MS * RATE / 1000.0);
        let down = -range / (p.release_ms.max(1.0) * RATE / 1000.0);
        let hold = p.hold_ms.max(0.0) * RATE / 1000.0;
        let a = 1.0 - (-1.0 / (0.005 * RATE)).exp();
        let (mut level, mut min_g, mut any) = (0f32, 0f32, false);
        let mask = RING - 1;
        for v in x.iter_mut() {
            let b = self.lp.run(self.hp.run(*v));
            self.ms += a * (b * b - self.ms);
            level = level.max(self.ms);
            let lvl = 10.0 * self.ms.max(1e-12).log10() + 3.01;
            if !p.on || lvl >= p.threshold_dbfs {
                self.open = true;
                self.hold_left = hold;
            } else if lvl < p.threshold_dbfs - HYSTERESIS_DB {
                if self.hold_left > 0.0 {
                    self.hold_left -= 1.0;
                } else {
                    self.open = false;
                }
            }
            any |= self.open;
            let to = if self.open { 0.0 } else { range };
            self.gain_db = if self.gain_db < to { (self.gain_db + up).min(to) } else { (self.gain_db - down).max(to) };
            min_g = min_g.min(self.gain_db);
            self.ring[self.w] = *v;
            let mut d = self.ring[(self.w + RING - self.delay) & mask];
            if self.fade > 0 {
                let t = self.fade as f32 / FADE as f32;
                d = d * (1.0 - t) + self.ring[(self.w + RING - self.prev_delay) & mask] * t;
                self.fade -= 1;
            }
            self.w = (self.w + 1) & mask;
            *v = if self.gain_db == 0.0 { d } else { d * 10f32.powf(self.gain_db / 20.0) };
        }
        GateMeter { level_dbfs: 10.0 * level.max(1e-12).log10() + 3.01, gain_db: min_g, open: any }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const ON: GateParams = GateParams {
        on: true,
        threshold_dbfs: -40.0,
        range_db: -40.0,
        hold_ms: 100.0,
        release_ms: 50.0,
        lookahead_ms: 10.0,
    };

    fn sine(db: f32, n: usize, from: usize) -> Vec<f32> {
        (0..n).map(|i| 10f32.powf(db / 20.0) * (2.0 * PI * 1000.0 * (from + i) as f32 / RATE).sin()).collect()
    }
    fn run(g: &mut Gate, x: &[f32], p: &GateParams) -> (Vec<f32>, Vec<GateMeter>) {
        let mut out = x.to_vec();
        let ms = out.chunks_mut(960).map(|b| g.process(b, p)).collect();
        (out, ms)
    }
    fn peak_db(x: &[f32]) -> f32 {
        20.0 * x.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-9).log10()
    }

    #[test]
    fn closed_turns_noise_down_open_passes_voice() {
        let mut g = Gate::new(&ON);
        let (q, m) = run(&mut g, &sine(-55.0, 9600, 0), &ON);
        assert!((peak_db(&q[4800..]) - -95.0).abs() < 0.5, "{}", peak_db(&q[4800..]));
        assert_eq!(m.last().unwrap().gain_db, -40.0);
        assert!(!m.last().unwrap().open);
        let (l, m) = run(&mut g, &sine(-20.0, 9600, 9600), &ON);
        assert!((peak_db(&l[4800..]) - -20.0).abs() < 0.1);
        assert!(m.last().unwrap().open);
        assert!((m.last().unwrap().level_dbfs - -20.0).abs() < 0.5);
    }

    #[test]
    fn look_ahead_keeps_the_first_syllable() {
        let mut x = vec![0f32; 9600];
        x[4800..].copy_from_slice(&sine(-25.0, 4800, 0));
        let mut g = Gate::new(&ON);
        let (out, _) = run(&mut g, &x, &ON);
        for i in 4800 + 480..4800 + 480 + 96 {
            assert!((out[i] - x[i - 480]).abs() < 1e-6, "sample {i}");
        }
        let p0 = GateParams { lookahead_ms: 0.0, ..ON };
        let (n, _) = run(&mut Gate::new(&p0), &x, &p0);
        assert!(peak_db(&n[4800..4824]) < -31.0);
    }

    #[test]
    fn holds_then_releases() {
        let p = GateParams { lookahead_ms: 0.0, ..ON };
        let mut g = Gate::new(&p);
        run(&mut g, &sine(-20.0, 4800, 0), &p);
        let (_, gap) = run(&mut g, &vec![0.0; 3840], &p);
        assert!(gap.iter().all(|m| m.open && m.gain_db == 0.0));
        let mut g2 = Gate::new(&p);
        run(&mut g2, &sine(-20.0, 4800, 0), &p);
        let (_, after) = run(&mut g2, &vec![0.0; 9600], &p);
        assert!(g2.open == false && after.last().unwrap().gain_db == -40.0);
        // ~28 ms for the detector to fall 24 dB, then the 100 ms hold.
        assert!(after[5].open && !after[7].open, "{:?}", after.iter().map(|m| m.open).collect::<Vec<_>>());
    }

    #[test]
    fn hysteresis_and_voice_band() {
        let p = GateParams { hold_ms: 0.0, lookahead_ms: 0.0, ..ON };
        let mut g = Gate::new(&p);
        run(&mut g, &sine(-38.0, 2400, 0), &p);
        let (_, near) = run(&mut g, &sine(-42.0, 24000, 2400), &p);
        assert!(near.iter().all(|m| m.open));
        run(&mut g, &sine(-46.0, 24000, 26400), &p);
        assert!(!g.open);
        let rumble: Vec<f32> = (0..9600).map(|i| 0.03 * (2.0 * PI * 40.0 * i as f32 / RATE).sin()).collect();
        let mut g = Gate::new(&ON);
        run(&mut g, &rumble, &ON);
        assert!(!g.open);
    }

    #[test]
    fn off_is_transparent_and_switching_never_jumps() {
        let x = sine(-10.0, 48000, 0);
        let off = GateParams { on: false, ..ON };
        let mut g = Gate::new(&off);
        let (a, _) = run(&mut g, &x[..9600], &off);
        assert_eq!(a, x[..9600].to_vec());
        let low = GateParams { threshold_dbfs: -60.0, ..ON };
        let long = GateParams { lookahead_ms: 40.0, ..low };
        let mut out = Vec::new();
        for (f, b) in x[9600..].chunks(960).enumerate() {
            let mut b = b.to_vec();
            g.process(
                &mut b,
                if f < 10 {
                    &low
                } else if f < 25 {
                    &long
                } else {
                    &off
                },
            );
            out.extend(b);
        }
        let step = 2.0 * PI * 1000.0 / RATE * 10f32.powf(-0.5);
        let worst = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
        assert!(worst < step * 1.5, "{worst} vs {step}");
        assert_eq!(g.delay(), 0);
    }

    #[test]
    fn params_are_clamped() {
        let c = GateParams {
            on: true,
            threshold_dbfs: 5.0,
            range_db: -200.0,
            hold_ms: -1.0,
            release_ms: 0.0,
            lookahead_ms: 400.0,
        }
        .clamped();
        assert_eq!(
            c,
            GateParams {
                on: true,
                threshold_dbfs: -10.0,
                range_db: -80.0,
                hold_ms: 0.0,
                release_ms: 5.0,
                lookahead_ms: 50.0
            }
        );
    }
}
