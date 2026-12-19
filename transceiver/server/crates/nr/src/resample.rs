//! A rational polyphase resampler (up U, down D) with a Kaiser-windowed sinc prototype of 2·U·D·R + 1 taps, so its
//! delay is a whole number of samples at both rates: D·R input samples, U·R output samples.

pub struct Resampler {
    u: usize,
    d: usize,
    /// phases[p][i] = U·h[p + i·U]
    phases: Vec<Vec<f32>>,
    taps: usize,
    /// Input history, newest last; `base` is the index of hist[0] in the input stream.
    hist: Vec<f32>,
    base: i64,
    /// Inputs received so far.
    count: i64,
    /// Next output index.
    m: i64,
}

fn i0(x: f64) -> f64 {
    let (mut s, mut t) = (1.0, 1.0);
    for k in 1..60 {
        t *= (x / (2.0 * k as f64)).powi(2);
        s += t;
        if t < 1e-17 * s {
            break;
        }
    }
    s
}

impl Resampler {
    /// `cutoff_hz` at the input rate `fs_in`; `r` sets the length (taps per side at the lower rate).
    pub fn new(u: usize, d: usize, r: usize, fs_in: f64, cutoff_hz: f64, beta: f64) -> Resampler {
        let k = 2 * u * d * r + 1;
        let mid = (k - 1) as f64 / 2.0;
        let fs_proto = fs_in * u as f64;
        let fc = cutoff_hz / fs_proto; // cycles per prototype sample
        let h: Vec<f64> = (0..k)
            .map(|i| {
                let t = i as f64 - mid;
                let sinc = if t == 0.0 {
                    2.0 * fc
                } else {
                    (2.0 * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t)
                };
                let x = t / mid;
                sinc * i0(beta * (1.0 - x * x).max(0.0).sqrt()) / i0(beta)
            })
            .collect();
        // Normalise the DC gain of each phase's sum to U overall (unity through the resampler).
        let sum: f64 = h.iter().sum();
        let taps = k.div_ceil(u);
        let phases = (0..u)
            .map(|p| (0..taps).map(|i| h.get(p + i * u).map(|v| (v * u as f64 / sum) as f32).unwrap_or(0.0)).collect())
            .collect();
        Resampler { u, d, phases, taps, hist: vec![0.0; taps], base: -(taps as i64), count: 0, m: 0 }
    }

    /// Delay in input samples.
    pub fn delay_in(&self, r: usize) -> usize {
        self.d * r
    }

    /// Feed input; outputs go to `out` (appended).
    pub fn process(&mut self, x: &[f32], out: &mut Vec<f32>) {
        self.hist.extend_from_slice(x);
        self.count += x.len() as i64;
        let (u, d) = (self.u as i64, self.d as i64);
        loop {
            let t = self.m * d; // prototype-rate time of this output
            let j = t.div_euclid(u); // newest input it uses
            if j >= self.count {
                break;
            }
            let p = (t - j * u) as usize;
            let ph = &self.phases[p];
            let at = (j - self.base) as usize; // index of x[j] in hist
            let mut acc = 0.0f32;
            // y = Σ_i x[j − i]·h[p + i·U]
            let n = self.taps.min(at + 1);
            for i in 0..n {
                acc += self.hist[at - i] * ph[i];
            }
            out.push(acc);
            self.m += 1;
        }
        // Keep the last `taps` inputs.
        let keep = self.taps;
        if self.hist.len() > keep * 4 {
            let drop = self.hist.len() - keep;
            self.hist.drain(..drop);
            self.base += drop as i64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone through down then up comes back at the same level, delayed by the sum of the two delays.
    #[test]
    fn round_trip() {
        for (fs, u, d) in [(48_000.0, 1, 5), (24_000.0, 2, 5), (12_000.0, 4, 5)] {
            let r = 40;
            let mut dn = Resampler::new(u, d, r, fs, 4_320.0, 8.0);
            let mut up = Resampler::new(d, u, r, 9_600.0, 4_320.0, 8.0);
            let f = 1_000.0;
            let x: Vec<f32> = (0..(fs as usize))
                .map(|i| (2.0 * std::f64::consts::PI * f * i as f64 / fs).sin() as f32 * 0.5)
                .collect();
            let mut mid = Vec::new();
            let mut y = Vec::new();
            for c in x.chunks(480) {
                mid.clear();
                dn.process(c, &mut mid);
                up.process(&mid, &mut y);
            }
            let delay = d * r * 2; // in input samples: D·R down, then U'·R = D·R up
            let mut err = 0.0f32;
            for i in delay + 2000..y.len().min(x.len()) {
                err = err.max((y[i] - x[i - delay]).abs());
            }
            assert!(err < 2e-3, "{fs}: error {err}");
            // A tone above the cut-off is removed.
            let f = 5_500.0;
            let x: Vec<f32> = (0..(fs as usize))
                .map(|i| (2.0 * std::f64::consts::PI * f * i as f64 / fs).sin() as f32 * 0.5)
                .collect();
            let mut dn = Resampler::new(u, d, r, fs, 4_320.0, 8.0);
            let mut mid = Vec::new();
            dn.process(&x, &mut mid);
            let peak = mid[800..].iter().fold(0f32, |a, v| a.max(v.abs()));
            if fs > 11_000.0 {
                assert!(peak < 5e-4, "{fs}: alias {peak}");
            }
        }
    }
}
