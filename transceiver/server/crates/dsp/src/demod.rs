//! Demodulators, after ka9q-radio's linear and FM demodulators: complex baseband (the channel filter's output,
//! the receiver's frequency at 0 Hz) in, audio out.
//!
//! - SSB and CW: the channel filter selects the sideband (its passband is one-sided); the audio is the real part.
//!   For CW the receiver's frequency is the signal's carrier, and the channel is centred `pitch` below it, so a
//!   carrier on frequency gives a tone at the pitch.
//! - AM: the envelope, less its mean (the carrier) with a DC blocker.
//! - SAM: synchronous AM: a PLL locks to the carrier and the in-phase product is the audio (fades without the
//!   envelope detector's distortion; selectable sideband later).
//! - FM: the phase difference between samples, scaled so that the nominal deviation is full scale; 75/50 µs
//!   de-emphasis is for broadcast and off here.

use rustfft::num_complex::Complex32 as C;
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Usb,
    Lsb,
    Cwu,
    Cwl,
    Am,
    Sam,
    Fm,
    /// The channel's I/Q as stereo.
    Iq,
}

impl Mode {
    /// The default passband (Hz, relative to the receiver's frequency) for a mode.
    pub fn default_passband(self) -> (f64, f64) {
        match self {
            Mode::Usb => (100.0, 2900.0),
            Mode::Lsb => (-2900.0, -100.0),
            Mode::Cwu | Mode::Cwl => (-250.0, 250.0),
            Mode::Am | Mode::Sam => (-4500.0, 4500.0),
            Mode::Fm => (-6000.0, 6000.0),
            Mode::Iq => (-20_000.0, 20_000.0),
        }
    }

    /// The channel's offset from the receiver's frequency: CW is heard at the pitch.
    pub fn channel_offset(self, pitch: f64) -> f64 {
        match self {
            Mode::Cwu => -pitch,
            Mode::Cwl => pitch,
            _ => 0.0,
        }
    }

    /// The passband as the channel sees it (CW's is centred on the pitch).
    pub fn channel_passband(self, low: f64, high: f64, pitch: f64) -> (f64, f64) {
        match self {
            Mode::Cwu => (low + pitch, high + pitch),
            Mode::Cwl => (low - pitch, high - pitch),
            _ => (low, high),
        }
    }

    pub fn stereo(self) -> bool {
        self == Mode::Iq
    }
}

pub struct Demod {
    pub mode: Mode,
    fs: f32,
    /// DC blocker state (AM, SAM).
    dc: f32,
    dc_alpha: f32,
    /// PLL (SAM): phase, frequency (rad/sample), loop gains.
    ph: f32,
    fr: f32,
    a: f32,
    b: f32,
    /// FM: previous sample.
    prev: C,
    /// FM: radians per sample at full deviation.
    fm_scale: f32,
}

impl Demod {
    pub fn new(mode: Mode, fs: f64) -> Demod {
        let fs = fs as f32;
        // PLL: natural frequency ~ 20 Hz, damping 0.707.
        let wn = TAU * 20.0 / fs;
        let zeta = 0.707;
        Demod {
            mode,
            fs,
            dc: 0.0,
            dc_alpha: 1.0 - (-TAU * 20.0 / fs).exp(),
            ph: 0.0,
            fr: 0.0,
            a: 2.0 * zeta * wn,
            b: wn * wn,
            prev: C::new(0.0, 0.0),
            fm_scale: fs / (TAU * 5000.0),
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if mode != self.mode {
            *self = Demod::new(mode, self.fs as f64);
        }
    }

    /// Demodulate a block. Mono modes fill `out` with one sample per input; IQ fills it interleaved (L = I, R = Q).
    pub fn process(&mut self, x: &[C], out: &mut Vec<f32>) {
        out.clear();
        // (state that stopped being a number stays so: back to rest)
        if !(self.ph.is_finite() && self.fr.is_finite() && self.dc.is_finite()) {
            (self.ph, self.fr, self.dc) = (0.0, 0.0, 0.0);
        }
        match self.mode {
            Mode::Usb | Mode::Lsb | Mode::Cwu | Mode::Cwl => out.extend(x.iter().map(|z| z.re)),
            Mode::Iq => {
                for z in x {
                    out.push(z.re);
                    out.push(z.im);
                }
            }
            Mode::Am => {
                for z in x {
                    let e = z.norm();
                    self.dc += self.dc_alpha * (e - self.dc);
                    out.push(e - self.dc);
                }
            }
            Mode::Sam => {
                for z in x {
                    let lo = C::from_polar(1.0, -self.ph);
                    let y = z * lo;
                    // Phase error, normalised by the amplitude so the loop's dynamics don't depend on level.
                    let err = y.im.atan2(y.re.abs().max(1e-20));
                    // (±400 Hz, whatever the rate)
                    let lim = std::f32::consts::TAU * 400.0 / self.fs;
                    self.fr = (self.fr + self.b * err).clamp(-lim, lim);
                    self.ph += self.fr + self.a * err;
                    if self.ph > PI {
                        self.ph -= TAU;
                    } else if self.ph < -PI {
                        self.ph += TAU;
                    }
                    self.dc += self.dc_alpha * (y.re - self.dc);
                    out.push(y.re - self.dc);
                }
            }
            Mode::Fm => {
                for &z in x {
                    let d = z * self.prev.conj();
                    self.prev = z;
                    out.push(d.im.atan2(d.re) * self.fm_scale);
                }
            }
        }
    }
}

/// The audio AGC: a level detector with a fast attack, a hang time and a slow recovery, after ka9q-radio's linear
/// demodulator. The output aims at `target` (linear, about −15 dBFS) and the gain never exceeds `max_gain`.
/// The AGC's settings beyond its speed, as ka9q-radio has them: each None takes the speed's preset.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AgcTuning {
    /// How long the gain holds after a peak before it may rise (s).
    pub hang_s: Option<f32>,
    /// How fast it then rises (dB/s).
    pub recovery_db_s: Option<f32>,
    /// The level the AGC holds peaks at (dBFS).
    pub target_db: Option<f32>,
    /// The most gain it will apply (dB): a threshold, so the noise between signals isn't raised to full level.
    pub max_gain_db: Option<f32>,
}

impl AgcTuning {
    /// Within sensible limits (a value out of range is clamped, NaN takes the preset).
    pub fn clamped(self) -> AgcTuning {
        let c = |v: Option<f32>, lo: f32, hi: f32| v.filter(|x| x.is_finite()).map(|x| x.clamp(lo, hi));
        AgcTuning {
            hang_s: c(self.hang_s, 0.0, 10.0),
            recovery_db_s: c(self.recovery_db_s, 1.0, 200.0),
            target_db: c(self.target_db, -40.0, -1.0),
            max_gain_db: c(self.max_gain_db, 0.0, 120.0),
        }
    }
}

pub struct AudioAgc {
    pub on: bool,
    /// Fixed gain when off (linear).
    pub manual_gain: f32,
    pub target: f32,
    pub max_gain: f32,
    pub hang_s: f32,
    /// dB per second the gain may rise after the hang.
    pub recovery_db_s: f32,
    gain: f32,
    hang_left: f32,
    fs: f32,
    /// A block seen: until then the gain starts where the first block needs it (not crawling up from 0 dB).
    primed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgcSpeed {
    Off,
    Fast,
    Medium,
    Slow,
}

impl AudioAgc {
    pub fn new(fs: f64) -> AudioAgc {
        let mut a = AudioAgc {
            on: true,
            manual_gain: 1.0,
            target: 10f32.powf(-15.0 / 20.0),
            max_gain: 10f32.powf(100.0 / 20.0),
            hang_s: 1.0,
            recovery_db_s: 20.0,
            gain: 1.0,
            hang_left: 0.0,
            fs: fs as f32,
            primed: false,
        };
        a.set_speed(AgcSpeed::Medium);
        a
    }

    pub fn set_speed(&mut self, s: AgcSpeed) {
        match s {
            AgcSpeed::Off => self.on = false,
            AgcSpeed::Fast => (self.on, self.hang_s, self.recovery_db_s) = (true, 0.2, 40.0),
            AgcSpeed::Medium => (self.on, self.hang_s, self.recovery_db_s) = (true, 1.0, 20.0),
            AgcSpeed::Slow => (self.on, self.hang_s, self.recovery_db_s) = (true, 2.0, 6.0),
        }
    }

    /// Speed's presets, then the tuning over them.
    pub fn configure(&mut self, speed: AgcSpeed, t: AgcTuning) {
        self.target = 10f32.powf(-15.0 / 20.0);
        self.max_gain = 10f32.powf(100.0 / 20.0);
        self.set_speed(speed);
        let t = t.clamped();
        if let Some(v) = t.hang_s {
            self.hang_s = v;
        }
        if let Some(v) = t.recovery_db_s {
            self.recovery_db_s = v;
        }
        if let Some(v) = t.target_db {
            self.target = 10f32.powf(v / 20.0);
        }
        if let Some(v) = t.max_gain_db {
            self.max_gain = 10f32.powf(v / 20.0);
        }
        self.gain = self.gain.min(self.max_gain);
    }

    pub fn gain_db(&self) -> f32 {
        20.0 * self.gain.max(1e-12).log10()
    }

    /// Apply to a block (in place). The block's peak sets the gain it needs; a lower gain applies at once (attack:
    /// ramped across the block so nothing clicks, but never more than the peak so far allows, so a signal starting
    /// mid-block isn't clipped), a higher one only after the hang, at the recovery rate.
    pub fn process(&mut self, x: &mut [f32]) {
        if x.is_empty() {
            return;
        }
        // (a sample that isn't a number would stick the gain at nothing)
        for v in x.iter_mut() {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        if !self.on {
            for v in x.iter_mut() {
                *v *= self.manual_gain;
            }
            return;
        }
        let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
        let want = if peak > 0.0 { (self.target / peak).min(self.max_gain) } else { self.max_gain };
        let dt = x.len() as f32 / self.fs;
        if !self.primed {
            self.primed = true;
            self.gain = want;
            self.hang_left = self.hang_s;
        }
        let start = self.gain;
        let attack = want < self.gain;
        if want < self.gain {
            self.gain = want;
            self.hang_left = self.hang_s;
        } else if self.hang_left > 0.0 {
            self.hang_left -= dt;
        } else {
            let up = 10f32.powf(self.recovery_db_s * dt / 20.0);
            self.gain = (self.gain * up).min(want);
        }
        self.gain = self.gain.max(1e-6);
        let n = x.len() as f32;
        let mut run = 0f32;
        for (i, v) in x.iter_mut().enumerate() {
            let mut g = start + (self.gain - start) * (i as f32 + 1.0) / n;
            if attack {
                run = run.max(v.abs());
                if run > 0.0 {
                    g = g.min(self.target / run);
                }
            }
            *v = (*v * g).clamp(-1.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agc_never_squares_off_a_signal_starting_mid_block() {
        let mut a = AudioAgc::new(48e3);
        // Quiet for a while: the gain climbs.
        for _ in 0..200 {
            let mut q = vec![1e-5f32; 960];
            a.process(&mut q);
        }
        assert!(a.gain_db() > 60.0, "{}", a.gain_db());
        // A loud tone from sample 300.
        let mut x: Vec<f32> = (0..960).map(|i| if i < 300 { 1e-5 } else { 0.3 * (i as f32 * 0.2).sin() }).collect();
        a.process(&mut x);
        let target = 10f32.powf(-15.0 / 20.0);
        let over = x.iter().filter(|v| v.abs() > target * 1.01).count();
        assert_eq!(over, 0, "{over} samples over the target");
        let full = x.iter().filter(|v| v.abs() >= 0.999).count();
        assert_eq!(full, 0);
    }

    #[test]
    fn agc_starts_at_the_gain_the_first_block_needs() {
        let mut a = AudioAgc::new(48e3);
        let mut x: Vec<f32> = (0..960).map(|i| 1.6e-3 * (i as f32 * 0.2).sin()).collect();
        a.process(&mut x);
        let peak = x[480..].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((20.0 * peak.log10() - -15.0).abs() < 1.0, "{} dBFS", 20.0 * peak.log10());
        // An infinite sample doesn't stick it at nothing.
        let mut y = vec![f32::INFINITY; 960];
        a.process(&mut y);
        assert!(y.iter().all(|v| v.is_finite()));
        assert!(a.gain_db() > 30.0, "{}", a.gain_db());
    }

    #[test]
    fn agc_tuning_over_the_preset() {
        let mut a = AudioAgc::new(48e3);
        a.configure(AgcSpeed::Fast, AgcTuning::default());
        assert_eq!((a.hang_s, a.recovery_db_s), (0.2, 40.0));
        a.configure(
            AgcSpeed::Fast,
            AgcTuning { hang_s: Some(0.5), max_gain_db: Some(30.0), target_db: Some(-6.0), ..Default::default() },
        );
        assert_eq!((a.hang_s, a.recovery_db_s), (0.5, 40.0));
        // A weak, steady tone: the gain stops at the threshold.
        let mut x = vec![0.001f32; 48_000];
        for c in x.chunks_mut(480) {
            a.process(c);
        }
        assert!((a.gain_db() - 30.0).abs() < 0.01, "{}", a.gain_db());
        // A strong one: held at the target.
        let mut y = vec![0.9f32; 480];
        a.process(&mut y);
        assert!((20.0 * y[479].log10() + 6.0).abs() < 0.1);
        // Out of range clamps, NaN takes the preset.
        let t = AgcTuning { hang_s: Some(99.0), recovery_db_s: Some(f32::NAN), ..Default::default() }.clamped();
        assert_eq!((t.hang_s, t.recovery_db_s), (Some(10.0), None));
        // Back to the preset.
        a.configure(AgcSpeed::Slow, AgcTuning::default());
        assert_eq!((a.hang_s, a.recovery_db_s), (2.0, 6.0));
    }

    #[test]
    fn fm_tone_recovers_deviation() {
        // 1 kHz tone at 2.5 kHz deviation: audio amplitude 0.5 of full (5 kHz).
        let fs = 48e3;
        let mut d = Demod::new(Mode::Fm, fs);
        let mut ph = 0f64;
        let x: Vec<C> = (0..4800)
            .map(|i| {
                let f = 2500.0 * (TAU as f64 * 1000.0 * i as f64 / fs).sin();
                ph += std::f64::consts::TAU * f / fs;
                C::from_polar(0.3, ph as f32)
            })
            .collect();
        let mut out = Vec::new();
        d.process(&x, &mut out);
        let peak = out[100..].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((peak - 0.5).abs() < 0.02, "{peak}");
    }

    #[test]
    fn sam_locks_to_an_offset_carrier() {
        // Carrier off the dial with 30 % modulation: after lock the audio is the modulation, at every output rate.
        for fs in [12e3f32, 24e3, 48e3] {
            for off in [15.0f32, 200.0, 300.0] {
                let mut d = Demod::new(Mode::Sam, fs as f64);
                let n = fs as usize * 2;
                let x: Vec<C> = (0..n)
                    .map(|i| {
                        let t = i as f32 / fs;
                        let a = 0.2 * (1.0 + 0.3 * (TAU * 400.0 * t).sin());
                        C::from_polar(a, TAU * off * t + 1.0)
                    })
                    .collect();
                let mut out = Vec::new();
                d.process(&x, &mut out);
                let tail = &out[n / 2..];
                let peak = tail.iter().fold(0f32, |m, v| m.max(v.abs()));
                assert!((peak - 0.06).abs() < 0.01, "{fs} S/s, {off} Hz off: {peak}");
            }
        }
    }

    #[test]
    fn agc_attacks_at_once_and_recovers_after_hang() {
        let mut a = AudioAgc::new(48e3);
        let mut loud = vec![0.5f32; 960];
        a.process(&mut loud);
        assert!(loud[959].abs() <= a.target * 1.001);
        // Quiet: no rise during the hang (1 s = 50 blocks), then rising.
        let g0 = a.gain_db();
        for _ in 0..40 {
            let mut q = vec![0.001f32; 960];
            a.process(&mut q);
        }
        assert!((a.gain_db() - g0).abs() < 0.01);
        for _ in 0..30 {
            let mut q = vec![0.001f32; 960];
            a.process(&mut q);
        }
        assert!(a.gain_db() > g0 + 5.0);
    }
}
