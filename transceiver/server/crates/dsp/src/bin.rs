//! Binning a spectrum to a view's pixels: the **peak** of the bins under each pixel when zoomed out (so a narrow
//! signal never vanishes between pixels), linear interpolation between bins when zoomed in past one bin per pixel.

/// `power[k]` is the bin centred at `f0 + k·bin_hz`. Fills `out` (one value per pixel) for the view `lo..hi` Hz.
/// Pixels outside the spectrum get 0 (−300 dB after conversion).
pub fn peak_bin(power: &[f32], f0: f64, bin_hz: f64, lo: f64, hi: f64, out: &mut [f32]) {
    let n = out.len();
    if n == 0 || power.is_empty() {
        return;
    }
    let w = (hi - lo) / n as f64;
    let last = power.len() as i64 - 1;
    for (i, o) in out.iter_mut().enumerate() {
        let fa = lo + i as f64 * w;
        let fb = fa + w;
        // Bins whose centres lie in [fa, fb).
        let ka = ((fa - f0) / bin_hz).ceil() as i64;
        let kb = ((fb - f0) / bin_hz).ceil() as i64;
        if w >= bin_hz && kb > ka {
            let a = ka.clamp(0, last + 1) as usize;
            let b = kb.clamp(0, last + 1) as usize;
            *o = power[a..b].iter().cloned().fold(0.0, f32::max);
        } else {
            let x = ((fa + fb) / 2.0 - f0) / bin_hz;
            let k = x.floor() as i64;
            if k < 0 || k >= last {
                *o = if k == last { power[last as usize] } else { 0.0 };
            } else {
                let t = (x - k as f64) as f32;
                *o = power[k as usize] * (1.0 - t) + power[k as usize + 1] * t;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_when_zoomed_out() {
        let mut p = vec![0.0f32; 100];
        p[37] = 5.0;
        let mut out = [0.0f32; 10];
        peak_bin(&p, 0.0, 1.0, -0.5, 99.5, &mut out);
        assert_eq!(out[3], 5.0);
        assert_eq!(out.iter().filter(|&&x| x > 0.0).count(), 1);
    }

    #[test]
    fn interpolate_when_zoomed_in() {
        let p = [0.0f32, 10.0, 20.0];
        let mut out = [0.0f32; 4];
        // Pixels centred at 0.25, 0.75, 1.25, 1.75.
        peak_bin(&p, 0.0, 1.0, 0.0, 2.0, &mut out);
        assert_eq!(out, [2.5, 7.5, 12.5, 17.5]);
    }
}
