//! Narrow-band tone powers for weak signals (SSTV Next's tones.c): a sliding 20 ms DFT over 1000..2400 Hz in 25 Hz
//! steps, a row of powers a millisecond. The discriminator breaks down below about 8 dB SNR (clicks); a 20 ms tone
//! measurement still works far below 0 dB, so the VIS header is looked for in these rows too.

use std::f64::consts::PI;

/// Bins, the first's frequency and their spacing (Hz), the window (s).
pub const NB: usize = 57;
pub const F0: f64 = 1000.0;
pub const DF: f64 = 25.0;
pub const WIN: f64 = 0.020;

pub struct ToneSpec {
    fs: f64,
    nw: usize,
    delay: i64,
    x: Vec<f32>,
    pos: usize,
    n: i64,
    row: i64,
    ar: [f64; NB],
    ai: [f64; NB],
    pr: [f64; NB],
    pi: [f64; NB],
    sr: [f64; NB],
    si: [f64; NB],
    cr: [f64; NB],
    ci: [f64; NB],
}

impl ToneSpec {
    /// `delay`: the rows' times are in the FM stream's samples, which run `delay` behind the audio.
    pub fn new(fs: f64, delay: usize) -> ToneSpec {
        let mut nw = (fs * WIN).round() as usize;
        if nw < 8 {
            nw = 8;
        }
        let mut t = ToneSpec {
            fs,
            nw,
            delay: delay as i64,
            x: vec![0.0; nw],
            pos: 0,
            n: 0,
            row: 0,
            ar: [0.0; NB],
            ai: [0.0; NB],
            pr: [1.0; NB],
            pi: [0.0; NB],
            sr: [0.0; NB],
            si: [0.0; NB],
            cr: [0.0; NB],
            ci: [0.0; NB],
        };
        for k in 0..NB {
            let w = 2.0 * PI * (F0 + k as f64 * DF) / fs;
            t.sr[k] = w.cos();
            t.si[k] = -w.sin();
            t.cr[k] = (w * nw as f64).cos();
            t.ci[k] = (w * nw as f64).sin();
        }
        t
    }

    /// One audio sample; when a new row is ready in `row` its index (row j is centred on FM-stream sample
    /// j · fs / 1000; the first index isn't 0).
    pub fn process(&mut self, x: f32, row: &mut [f32; NB]) -> Option<i64> {
        let old = self.x[self.pos];
        self.x[self.pos] = x;
        self.pos = (self.pos + 1) % self.nw;
        let (x, old) = (x as f64, old as f64);
        for k in 0..NB {
            let (pr, pi) = (self.pr[k], self.pi[k]);
            // (the leaving sample's phasor: p(n) · e^{+jw nw})
            let qr = pr * self.cr[k] - pi * self.ci[k];
            let qi = pr * self.ci[k] + pi * self.cr[k];
            self.ar[k] += x * pr - old * qr;
            self.ai[k] += x * pi - old * qi;
            self.pr[k] = pr * self.sr[k] - pi * self.si[k];
            self.pi[k] = pr * self.si[k] + pi * self.sr[k];
        }
        self.n += 1;
        if (self.n & 4095) == 0 {
            // (the phasors kept on the unit circle)
            for k in 0..NB {
                let m = 1.0 / self.pr[k].hypot(self.pi[k]);
                self.pr[k] *= m;
                self.pi[k] *= m;
            }
        }
        if (self.n & 65535) == 0 {
            // (and the sums exact: made again)
            let nw = self.nw;
            for k in 0..NB {
                let (mut ar, mut ai, w) = (0.0, 0.0, 2.0 * PI * (F0 + k as f64 * DF) / self.fs);
                for i in 0..nw {
                    // (sample i steps back from n-1: the phasor of n is p(n), sample n-1-i's p(n) · e^{+jw(i+1)})
                    let s = self.x[(self.pos + 2 * nw - 1 - i) % nw] as f64;
                    let (qr, qi) = ((w * (i + 1) as f64).cos(), (w * (i + 1) as f64).sin());
                    ar += s * (self.pr[k] * qr - self.pi[k] * qi);
                    ai += s * (self.pr[k] * qi + self.pi[k] * qr);
                }
                self.ar[k] = ar;
                self.ai[k] = ai;
            }
        }
        if self.n < self.nw as i64 {
            return None;
        }
        // (the window's centre in FM-stream samples)
        let c = (self.n - 1) as f64 - (self.nw as f64 - 1.0) / 2.0 + self.delay as f64;
        if self.n == self.nw as i64 {
            self.row = (c * 1000.0 / self.fs).ceil() as i64;
        }
        if c < self.row as f64 * self.fs / 1000.0 {
            return None;
        }
        let j = self.row;
        self.row += 1;
        let g = 1.0 / (self.nw as f64 * self.nw as f64);
        for k in 0..NB {
            row[k] = ((self.ar[k] * self.ar[k] + self.ai[k] * self.ai[k]) * g) as f32;
        }
        Some(j)
    }
}
