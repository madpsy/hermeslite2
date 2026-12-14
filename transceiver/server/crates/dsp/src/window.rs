//! Windows for spectral analysis.

/// 4-term Blackman-Harris (−92 dB sidelobes): narrow signals stay clean against a strong neighbour.
pub fn blackman_harris(n: usize) -> Vec<f32> {
    let (a0, a1, a2, a3) = (0.358_75, 0.488_29, 0.141_28, 0.011_68);
    (0..n)
        .map(|i| {
            let x = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
            (a0 - a1 * x.cos() + a2 * (2.0 * x).cos() - a3 * (3.0 * x).cos()) as f32
        })
        .collect()
}

/// Equivalent noise bandwidth of a window, in bins.
pub fn enbw_bins(w: &[f32]) -> f64 {
    let s: f64 = w.iter().map(|&x| x as f64).sum();
    let s2: f64 = w.iter().map(|&x| (x as f64).powi(2)).sum();
    w.len() as f64 * s2 / (s * s)
}
