//! The SNR squelch: the noise floor from FFT bins around a channel, the passband's signal-to-noise ratio, and the
//! gate it drives.
//!
//! Noise, after ka9q-radio (n0.c): a noise-only FFT bin's energy is exponentially distributed, so take the bins
//! below `T` times the `q` quantile (what a signal can't reach down to), average them, and correct for the cut
//! (the mean of an exponential truncated at `z` = T·(−ln(1−q)) of its mean is short by 1 − z·e^−z/(1−e^−z)).
//! Then refined with a cut at 3× that, which a busy passband can't bias. Fast (it averages across frequency, not
//! time) and unbiased; smoothed a little in time on top.
//!
//! SNR: the passband's power less the noise in it, over that noise: (S − N)/N. So it reads the signal alone, and
//! noise reads −∞ (shown as the floor), not 0 dB.
//!
//! The gate: opens at the threshold, holds through the hang (speech's gaps), then closes; once closed it needs the
//! threshold again (a signal hovering just under it doesn't chatter: closing takes it `HYSTERESIS` below).

/// The quantile and cut-off for the first estimate (ka9q-radio's defaults).
const Q: f32 = 0.10;
const T: f32 = 1.5;

/// Mean noise energy per bin from `energies` (|X|², any number ≥ 8; reordered in place). NaN if too few.
pub fn noise_bin_energy(energies: &mut [f32]) -> f32 {
    let n = energies.len();
    if n < 8 {
        return f32::NAN;
    }
    let k = ((n as f32 * Q) as usize).min(n - 1);
    let (_, q, _) = energies.select_nth_unstable_by(k, |a, b| a.total_cmp(b));
    let cut = T * *q;
    let (sum, count) =
        energies.iter().filter(|&&e| e <= cut).fold((0.0f64, 0usize), |(s, c), &e| (s + e as f64, c + 1));
    if count == 0 || sum <= 0.0 {
        return f32::NAN;
    }
    let z = T * -(1.0 - Q).ln();
    let mut m = (sum / count as f64) as f32 / truncated(z);
    // Refined: the quantile itself moves up when signals fill many of the bins (a quarter of them puts it
    // 2 dB high), so cut again at 3× this estimate (above 95 % of the noise bins, under any signal worth the name)
    // and solve for the mean whose truncated mean that is.
    for _ in 0..3 {
        let c = 3.0 * m;
        let (s, n2) = energies.iter().filter(|&&e| e <= c).fold((0.0f64, 0usize), |(s, n), &e| (s + e as f64, n + 1));
        if n2 == 0 {
            break;
        }
        let t = (s / n2 as f64) as f32;
        for _ in 0..4 {
            m = t / truncated(c / m);
        }
    }
    m
}

/// The mean of an exponential distribution (mean 1) truncated at `z`.
fn truncated(z: f32) -> f32 {
    1.0 - z * (-z).exp() / (1.0 - (-z).exp())
}

/// SNR in dB from the passband's power and the noise power in it (the same units); `FLOOR` when there's no signal
/// above the noise.
pub fn snr_db(signal: f32, noise: f32) -> f32 {
    if !(noise > 0.0) || !signal.is_finite() {
        return f32::NAN;
    }
    let s = (signal - noise) / noise;
    if s > 0.0 { (10.0 * s.log10()).max(FLOOR) } else { FLOOR }
}

/// The lowest SNR reported, dB.
pub const FLOOR: f32 = -20.0;
/// How far below the threshold an open gate's signal must fall (after the hang) to close it, dB.
pub const HYSTERESIS: f32 = 3.0;

#[derive(Clone, Debug, Default)]
pub struct Gate {
    open: bool,
    /// Seconds since the signal was last at or over the threshold.
    since: f32,
}

impl Gate {
    /// One block of `dt` seconds with this SNR: whether audio passes. `threshold` None: squelch off (always open).
    pub fn update(&mut self, snr_db: f32, threshold: Option<f32>, hang_s: f32, dt: f32) -> bool {
        let Some(th) = threshold else {
            self.open = true;
            self.since = f32::INFINITY;
            return true;
        };
        let known = snr_db.is_finite();
        if known && snr_db >= th {
            self.open = true;
            self.since = 0.0;
            return true;
        }
        self.since += dt;
        if self.open && self.since >= hang_s && (!known || snr_db < th - HYSTERESIS) {
            self.open = false;
        }
        // (In the hysteresis band after the hang: stays as it is, open or closed.)
        self.open
    }

    /// Closed with no hang running (a retune: the old signal's hang doesn't belong to the new frequency).
    pub fn reset(&mut self) {
        self.open = false;
        self.since = f32::INFINITY;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exponentially distributed energies of mean `m` (the bins of complex Gaussian noise).
    fn noise_bins(n: usize, m: f32, seed: &mut u64) -> Vec<f32> {
        (0..n)
            .map(|_| {
                *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let u = ((*seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
                (-(u.ln()) as f32) * m
            })
            .collect()
    }

    #[test]
    fn noise_estimate_is_unbiased_and_ignores_signals() {
        let mut seed = 1;
        let mut sum = 0.0;
        for _ in 0..200 {
            let mut e = noise_bins(512, 2.0, &mut seed);
            sum += noise_bin_energy(&mut e);
        }
        let mean = sum / 200.0;
        // (Within 5 %, 0.2 dB: the sample quantile wobbles, as in ka9q-radio.)
        assert!((mean / 2.0 - 1.0).abs() < 0.05, "biased: {mean}");
        // A quarter of the bins carrying a signal 30 dB up hardly moves it.
        let mut e = noise_bins(512, 2.0, &mut seed);
        e.iter_mut().take(128).for_each(|v| *v += 2_000.0);
        let est = noise_bin_energy(&mut e);
        assert!((est / 2.0 - 1.0).abs() < 0.1, "{est}");
        // Half of them: still within 1 dB.
        let mut e = noise_bins(512, 2.0, &mut seed);
        e.iter_mut().take(256).for_each(|v| *v += 2_000.0);
        let est = noise_bin_energy(&mut e);
        assert!((10.0 * (est / 2.0).log10()).abs() < 1.0, "{est}");
        assert!(noise_bin_energy(&mut [1.0; 4]).is_nan());
    }

    /// Calibration, as a receiver does it: noise and a tone through the fast convolution, the noise from the
    /// window's bins scaled to the passband, the SNR against what was put in.
    #[test]
    fn a_channel_reads_its_snr() {
        use crate::fastconv::{Channel, Forward, Passband};
        use num_complex::Complex32 as C;
        let (fs, n, l, d) = (768_000.0, 30_720, 15_360, 16);
        let mut fwd = Forward::new(fs, n, l);
        let (lo, hi) = (300.0, 2_700.0);
        let mut ch = Channel::new(&fwd, d, 10_000.0, Passband { low: lo, high: hi });
        let mut seed = 9u64;
        let mut gauss = move || {
            let mut u = || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64
            };
            let (a, b) = (u(), u());
            ((-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
        };
        // Noise of σ² = 1e-4 per complex sample; a tone 20 dB over the noise in the 2.4 kHz passband.
        let sigma2 = 1e-4f32;
        let pn = sigma2 * ((hi - lo) / fs) as f32;
        let amp = (100.0 * pn).sqrt();
        let x: Vec<C> = (0..l * 40)
            .map(|i| {
                let t = std::f64::consts::TAU * 11_500.0 * i as f64 / fs;
                C::new(gauss(), gauss()) * (sigma2 / 2.0).sqrt() + C::from_polar(amp, t as f32)
            })
            .collect();
        let mut out = Vec::new();
        let mut snrs = Vec::new();
        let mut bins = Vec::new();
        fwd.push(&x, |f| {
            ch.process(f, &mut out);
            let p = out.iter().map(|z| z.norm_sqr()).sum::<f32>() / out.len() as f32;
            let span = f.n / d;
            let c = (10_000.0 / f.bin_hz()).round() as i64;
            bins.clear();
            bins.extend(
                (0..span as i64)
                    .map(|j| f.spectrum[(c - span as i64 / 2 + j).rem_euclid(f.n as i64) as usize].norm_sqr()),
            );
            let n0 = noise_bin_energy(&mut bins);
            let noise = n0 / f.n as f32 * ((hi - lo) / f.fs) as f32;
            // (The first block is half the zeros the overlap starts with.)
            if f.block > 2 {
                assert!((10.0 * (noise / pn).log10()).abs() < 0.5, "noise {noise} vs {pn}");
            }
            snrs.push(snr_db(p, noise));
        });
        let mean = snrs[2..].iter().sum::<f32>() / (snrs.len() - 2) as f32;
        assert!((mean - 20.0).abs() < 1.0, "SNR {mean} for 20 dB");
    }

    #[test]
    fn snr_reads_the_signal_alone() {
        assert!((snr_db(11.0, 1.0) - 10.0).abs() < 1e-4);
        assert_eq!(snr_db(1.0, 1.0), FLOOR);
        assert_eq!(snr_db(0.5, 1.0), FLOOR);
        assert!(snr_db(1.0, 0.0).is_nan());
    }

    #[test]
    fn gate_opens_holds_and_needs_the_threshold_again() {
        let mut g = Gate::default();
        let th = Some(10.0);
        let dt = 0.02;
        assert!(g.update(30.0, None, 0.5, dt), "off: open");
        g.reset();
        assert!(!g.update(5.0, th, 0.5, dt));
        assert!(g.update(12.0, th, 0.5, dt), "opens at the threshold");
        // Below it, through the hang: still open.
        let mut t = 0.0;
        while t < 0.48 {
            assert!(g.update(-20.0, th, 0.5, dt));
            t += dt;
        }
        // Past the hang: closes.
        for _ in 0..3 {
            g.update(-20.0, th, 0.5, dt);
        }
        assert!(!g.is_open());
        // In the hysteresis band (8 dB: under the threshold, over the close level): stays closed.
        for _ in 0..50 {
            assert!(!g.update(8.0, th, 0.5, dt));
        }
        // An open gate in that band stays open after the hang.
        assert!(g.update(10.0, th, 0.5, dt));
        for _ in 0..50 {
            assert!(g.update(8.0, th, 0.5, dt));
        }
        // An unknown reading never opens it.
        g.reset();
        assert!(!g.update(f32::NAN, th, 0.5, dt));
    }
}
