//! CTCSS (sub-audible tone) squelch for FM: is the chosen tone there? The demodulated audio is low-passed to the
//! tone band (four one-pole sections at 300 Hz), then every 100 ms a Goertzel filter at the tone over the last
//! 400 ms (2.5 Hz resolution: the next tone, 2.5–4 Hz away, falls outside it) is compared with the band's whole
//! power: the tone must hold a good share of it. Two looks in a row to open,
//! three to close (hysteresis against a voice's low notes). The window's mean is taken out first (a signal a little
//! off tune demodulates with DC, which would count against the tone). For the speaker, a fourth-order high-pass at
//! 300 Hz and a notch at the tone keep the tone out (the high tones are too close to 300 Hz for a high-pass alone).

/// The standard tones (EIA/TIA-603), Hz.
pub const TONES: [f32; 50] = [
    67.0, 69.3, 71.9, 74.4, 77.0, 79.7, 82.5, 85.4, 88.5, 91.5, 94.8, 97.4, 100.0, 103.5, 107.2, 110.9, 114.8, 118.8,
    123.0, 127.3, 131.8, 136.5, 141.3, 146.2, 151.4, 156.7, 159.8, 162.2, 165.5, 167.9, 171.3, 173.8, 177.3, 179.9,
    183.5, 186.2, 189.9, 192.8, 196.6, 199.5, 203.5, 206.5, 210.7, 218.1, 225.7, 229.1, 233.6, 241.8, 250.3, 254.1,
];

pub struct Ctcss {
    fs: f32,
    tone: f32,
    lp: [f32; 4],
    lp_a: f32,
    ring: Vec<f32>,
    at: usize,
    filled: usize,
    since: usize,
    hits: u8,
    misses: u8,
    pub present: bool,
    /// The speaker's filters: a 4th-order Butterworth high-pass at 300 Hz (two sections) and a notch at the tone.
    hp: [Biquad; 3],
}

/// One biquad section (transposed direct form II), coefficients normalised by a0.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn new(b: [f32; 3], a0: f32, a: [f32; 2]) -> Biquad {
        Biquad { b: b.map(|v| v / a0), a: a.map(|v| v / a0), z: [0.0; 2] }
    }
    /// RBJ high-pass.
    fn highpass(fs: f32, f0: f32, q: f32) -> Biquad {
        let w0 = std::f32::consts::TAU * f0 / fs;
        let (cw, alpha) = (w0.cos(), w0.sin() / (2.0 * q));
        Biquad::new([(1.0 + cw) / 2.0, -(1.0 + cw), (1.0 + cw) / 2.0], 1.0 + alpha, [-2.0 * cw, 1.0 - alpha])
    }
    /// RBJ notch.
    fn notch(fs: f32, f0: f32, q: f32) -> Biquad {
        let w0 = std::f32::consts::TAU * f0 / fs;
        let (cw, alpha) = (w0.cos(), w0.sin() / (2.0 * q));
        Biquad::new([1.0, -2.0 * cw, 1.0], 1.0 + alpha, [-2.0 * cw, 1.0 - alpha])
    }
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

impl Ctcss {
    pub fn new(fs: f32, tone: f32) -> Ctcss {
        let n = (fs * 0.4) as usize;
        // (Butterworth's two section Qs for 4th order; the notch about 25 Hz wide at 254 Hz)
        let hp =
            [Biquad::highpass(fs, 300.0, 0.5412), Biquad::highpass(fs, 300.0, 1.3066), Biquad::notch(fs, tone, 10.0)];
        Ctcss {
            fs,
            tone,
            lp: [0.0; 4],
            lp_a: 1.0 - (-std::f32::consts::TAU * 300.0 / fs).exp(),
            ring: vec![0.0; n.max(16)],
            at: 0,
            filled: 0,
            since: 0,
            hits: 0,
            misses: 0,
            present: false,
            hp,
        }
    }

    pub fn tone(&self) -> f32 {
        self.tone
    }

    /// The tone's share of the tone band's power over the window (0..1).
    fn share(&self) -> f32 {
        let n = self.ring.len();
        let w = std::f32::consts::TAU * self.tone / self.fs;
        let c = 2.0 * w.cos();
        let (mut s1, mut s2, mut total) = (0.0f32, 0.0f32, 0.0f32);
        let mean = self.ring.iter().sum::<f32>() / n as f32;
        for k in 0..n {
            let x = self.ring[(self.at + k) % n] - mean;
            total += x * x;
            let s = x + c * s1 - s2;
            s2 = s1;
            s1 = s;
        }
        let p = s1 * s1 + s2 * s2 - c * s1 * s2;
        // A sine's Goertzel power is (A·n/2)², its total A²·n/2: the share is p / (total · n / 2).
        if total <= 1e-12 { 0.0 } else { (p / (total * n as f32 / 2.0)).min(1.0) }
    }

    /// Feed audio (mono); it is high-passed in place. The decision updates every 100 ms.
    pub fn process(&mut self, x: &mut [f32]) {
        let step = (self.fs * 0.1) as usize;
        let n = self.ring.len();
        for v in x.iter_mut() {
            self.lp[0] += self.lp_a * (*v - self.lp[0]);
            for k in 1..4 {
                self.lp[k] += self.lp_a * (self.lp[k - 1] - self.lp[k]);
            }
            self.ring[self.at] = self.lp[3];
            self.at = (self.at + 1) % n;
            self.filled = (self.filled + 1).min(n);
            self.since += 1;
            if self.since >= step && self.filled == n {
                self.since = 0;
                if self.share() > 0.35 {
                    self.misses = 0;
                    self.hits = self.hits.saturating_add(1);
                    if self.hits >= 2 {
                        self.present = true;
                    }
                } else {
                    self.hits = 0;
                    self.misses = self.misses.saturating_add(1);
                    if self.misses >= 3 {
                        self.present = false;
                    }
                }
            }
            let mut y = *v;
            for f in self.hp.iter_mut() {
                y = f.run(y);
            }
            *v = y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    /// Speech-like audio (a few tones moving about, 300–2500 Hz) with or without a sub-audible tone.
    fn audio(fs: f32, secs: f32, tone: Option<f32>, seed: u32) -> Vec<f32> {
        let n = (fs * secs) as usize;
        let mut s = seed;
        let mut rnd = move || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as f32 / (1u32 << 24) as f32
        };
        let parts: Vec<(f32, f32)> = (0..6).map(|_| (300.0 + 2200.0 * rnd(), 0.15 * rnd())).collect();
        (0..n)
            .map(|i| {
                let t = i as f32 / fs;
                let speech: f32 =
                    parts.iter().map(|&(f, a)| a * (TAU * f * t + 3.0 * (TAU * 2.0 * t).sin()).sin()).sum();
                speech + tone.map_or(0.0, |f| 0.1 * (TAU * f * t).sin()) + 0.02 * (rnd() - 0.5)
            })
            .collect()
    }

    #[test]
    fn opens_on_its_tone_only() {
        let fs = 48_000.0;
        for &tone in &[67.0, 100.0, 151.4, 254.1] {
            let mut c = Ctcss::new(fs, tone);
            let mut a = audio(fs, 1.0, Some(tone), 7);
            c.process(&mut a);
            assert!(c.present, "{tone} Hz: not found");
            // The neighbouring tones (a few Hz off) don't open it.
            let i = TONES.iter().position(|&t| t == tone).unwrap();
            for &other in [TONES.get(i.wrapping_sub(1)), TONES.get(i + 1)].iter().flatten() {
                let mut c = Ctcss::new(fs, tone);
                let mut a = audio(fs, 1.0, Some(*other), 7);
                c.process(&mut a);
                assert!(!c.present, "{tone} Hz opened on {other} Hz");
            }
            // No tone: closed.
            let mut c = Ctcss::new(fs, tone);
            let mut a = audio(fs, 1.0, None, 9);
            c.process(&mut a);
            assert!(!c.present, "{tone} Hz opened on speech alone");
        }
    }

    #[test]
    fn finds_its_tone_on_a_signal_a_little_off_tune() {
        // A few hundred Hz off tune: FM demodulates it with DC, here as large as the voice.
        let fs = 24_000.0;
        for &tone in &[67.0, 203.5, 254.1] {
            let mut c = Ctcss::new(fs, tone);
            let mut a: Vec<f32> = audio(fs, 1.0, Some(tone), 5).into_iter().map(|v| v + 0.4).collect();
            c.process(&mut a);
            assert!(c.present, "{tone} Hz not found under DC");
        }
    }

    #[test]
    fn closes_when_the_tone_goes_and_keeps_it_out_of_the_speaker() {
        let fs = 24_000.0;
        let mut c = Ctcss::new(fs, 88.5);
        let mut a = audio(fs, 1.0, Some(88.5), 3);
        c.process(&mut a);
        assert!(c.present);
        // The tone in the output: 25 dB or more down, the highest tones too; speech at 1 kHz untouched.
        let p = |v: &[f32]| v[12_000..].iter().map(|x| x * x).sum::<f32>();
        for f in [67.0, 88.5, 151.4, 203.5, 254.1] {
            let t: Vec<f32> = (0..24_000).map(|i| 0.1 * (TAU * f * i as f32 / fs).sin()).collect();
            let mut y = t.clone();
            Ctcss::new(fs, f).process(&mut y);
            let db = 10.0 * (p(&y) / p(&t)).log10();
            assert!(db < -25.0, "{f} Hz: {db:.1} dB");
        }
        let t: Vec<f32> = (0..24_000).map(|i| 0.1 * (TAU * 1000.0 * i as f32 / fs).sin()).collect();
        let mut y = t.clone();
        Ctcss::new(fs, 254.1).process(&mut y);
        assert!((10.0 * (p(&y) / p(&t)).log10()).abs() < 0.5);
        let mut b = audio(fs, 0.5, None, 4);
        c.process(&mut b);
        assert!(!c.present, "still open 0.5 s after the tone stopped");
    }
}
