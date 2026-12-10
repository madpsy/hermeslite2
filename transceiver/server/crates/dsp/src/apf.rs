//! The CW audio peak filter: the audio mixed with itself through a resonator at the pitch, so the pitch passes at
//! 0 dB and everything else is `gain` dB down (it can only cut: never a level to clip). The resonator is two
//! band-pass biquads (RBJ, 0 dB at the centre) in cascade, for steeper skirts than one.

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    /// Band-pass, 0 dB peak at `f0`, −3 dB `bw` wide.
    fn bandpass(fs: f32, f0: f32, bw: f32) -> Biquad {
        let w0 = std::f32::consts::TAU * f0 / fs;
        let q = (f0 / bw.max(1.0)).max(0.1);
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Biquad { b0: alpha / a0, b2: -alpha / a0, a1: -2.0 * w0.cos() / a0, a2: (1.0 - alpha) / a0, z1: 0.0, z2: 0.0 }
    }
    fn run(&mut self, x: f32) -> f32 {
        // Transposed direct form II.
        let y = self.b0 * x + self.z1;
        self.z1 = -self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct Apf {
    fs: f32,
    set: (f32, f32, f32),
    s: [Biquad; 2],
    /// The share of the plain audio: 10^(−gain/20).
    dry: f32,
}

impl Apf {
    pub fn new(fs: f32) -> Apf {
        Apf { fs, set: (0.0, 0.0, f32::NAN), s: [Biquad::default(); 2], dry: 1.0 }
    }

    /// Centre (the CW pitch), width (Hz, the cascade's −3 dB width) and how far down the rest goes (dB, 0..30).
    pub fn configure(&mut self, f0: f32, width: f32, gain_db: f32) {
        let set = (f0, width, gain_db);
        if set == self.set {
            return;
        }
        let f0 = f0.clamp(100.0, self.fs * 0.45);
        // Two sections each `bw` wide make one about 0.64·bw wide: widen each so the pair is `width`.
        let bw = (width.clamp(10.0, 1000.0) / 0.6436).min(self.fs * 0.4);
        let keep = (self.s[0].z1, self.s[0].z2, self.s[1].z1, self.s[1].z2);
        self.s = [Biquad::bandpass(self.fs, f0, bw), Biquad::bandpass(self.fs, f0, bw)];
        (self.s[0].z1, self.s[0].z2, self.s[1].z1, self.s[1].z2) = keep;
        self.dry = 10f32.powf(-gain_db.clamp(0.0, 30.0) / 20.0);
        self.set = set;
    }

    /// A plain band-pass (nothing of the rest kept): CW's narrow filters, after a channel filter that can't be
    /// that narrow.
    pub fn bandpass(&mut self, f0: f32, width: f32) {
        self.configure(f0, width, 30.0);
        self.dry = 0.0;
    }

    pub fn process(&mut self, x: &mut [f32]) {
        let wet = 1.0 - self.dry;
        for v in x.iter_mut() {
            let m = self.s[0].run(*v);
            let r = self.s[1].run(m);
            *v = self.dry * *v + wet * r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(fs: f32, f: f32, apf: &mut Apf) -> f32 {
        let n = fs as usize;
        let mut x: Vec<f32> = (0..n).map(|i| (std::f32::consts::TAU * f * i as f32 / fs).sin()).collect();
        apf.process(&mut x);
        let tail = &x[n / 2..];
        20.0 * ((tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32) * 2.0).sqrt().log10()
    }

    #[test]
    fn the_pitch_passes_and_the_rest_goes_down() {
        let fs = 48_000.0;
        let mut a = Apf::new(fs);
        a.configure(600.0, 100.0, 15.0);
        assert!(level(fs, 600.0, &mut a).abs() < 0.2, "pitch at 0 dB");
        let mut a = Apf::new(fs);
        a.configure(600.0, 100.0, 15.0);
        let edge = level(fs, 650.0, &mut a);
        assert!(edge < -1.0 && edge > -6.0, "the width's edge: {edge}");
        for f in [300.0, 1000.0, 2000.0] {
            let mut a = Apf::new(fs);
            a.configure(600.0, 100.0, 15.0);
            let l = level(fs, f, &mut a);
            // At least the set cut; the two sections' phase deepens it by up to a few dB on the skirts.
            assert!(l < -14.5 && l > -18.5, "{f} Hz: {l}");
        }
        // No gain: a plain pass.
        let mut a = Apf::new(fs);
        a.configure(600.0, 100.0, 0.0);
        assert!(level(fs, 1500.0, &mut a).abs() < 0.05);
    }
}
