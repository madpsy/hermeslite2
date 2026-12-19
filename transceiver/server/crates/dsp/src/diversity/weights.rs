//! The weights: Null (Wiener) and Peak (maximum SNR), the passband's one figure and per combiner bin.

use super::analyser::Analyser;
use num_complex::Complex64 as C64;

/// The analyser's spectra seen from the reference radio: x the reference, z the other (B′ against A, or A against
/// B′), xz = E[x·conj(z)]. A weight w is the other's against the reference: y = x + w·z.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub an: &'a Analyser,
    /// B is the reference.
    pub swap: bool,
}

impl View<'_> {
    #[inline]
    pub fn xx(&self, i: usize) -> f64 {
        if self.swap { self.an.sbb[i] } else { self.an.saa[i] }
    }
    #[inline]
    pub fn zz(&self, i: usize) -> f64 {
        if self.swap { self.an.saa[i] } else { self.an.sbb[i] }
    }
    #[inline]
    pub fn xz(&self, i: usize) -> C64 {
        if self.swap { self.an.sab[i].conj() } else { self.an.sab[i] }
    }
    /// Sums over the bins from `lo` to `hi` Hz: (xx, zz, xz).
    pub fn band(&self, lo: f64, hi: f64, fs: f64) -> (f64, f64, C64) {
        let (aa, bb, ab) = self.an.band(lo, hi, fs);
        if self.swap { (bb, aa, ab.conj()) } else { (aa, bb, ab) }
    }
}

/// The q-quantile of a spectrum's bins across the slice (its usable ±40 %).
fn quantile(an: &Analyser, v: &[f64], q: f64) -> f64 {
    let n = an.n as i64;
    let kmax = (0.4 * an.n as f64) as i64;
    let mut all: Vec<f64> = (-kmax..=kmax).map(|k| v[k.rem_euclid(n) as usize]).collect();
    let i = ((all.len() as f64 * q) as usize).min(all.len() - 1);
    *all.select_nth_unstable_by(i, f64::total_cmp).1
}

/// The noise floors per bin (the 20th percentile of the slice's bins) of the reference and the other.
pub fn floors(v: &View) -> (f64, f64) {
    let (fa, fb) = (quantile(v.an, &v.an.saa, 0.2).max(1e-30), quantile(v.an, &v.an.sbb, 0.2).max(1e-30));
    if v.swap { (fb, fa) } else { (fa, fb) }
}

/// The noise as the two have it together, per analyser bin: (N_x, N_z, N_xz) averaged over the slice's quiet bins
/// (both below their own 30th percentile). N_xz says how much of the noise is the same at both: on one antenna the
/// band's noise comes down the same cable, |N_xz|² near N_x N_z; on two, each its own, N_xz near 0.
pub fn noise_cov(v: &View) -> (f64, f64, C64) {
    let an = v.an;
    let n = an.n as i64;
    let kmax = (0.4 * an.n as f64) as i64;
    let (qa, qb) = (quantile(an, &an.saa, 0.3), quantile(an, &an.sbb, 0.3));
    let (mut a, mut b, mut c, mut m) = (0.0, 0.0, C64::new(0.0, 0.0), 0usize);
    for k in -kmax..=kmax {
        let i = k.rem_euclid(n) as usize;
        if an.saa[i] <= qa && an.sbb[i] <= qb {
            a += v.xx(i);
            b += v.zz(i);
            c += v.xz(i);
            m += 1;
        }
    }
    if m == 0 {
        let (fx, fz) = floors(v);
        return (fx, fz, C64::new(0.0, 0.0));
    }
    (a / m as f64, b / m as f64, c / m as f64)
}

/// Peak's weight: the maximum-SNR combiner. With X = (x, z), R_x their covariance in the passband (signal and noise)
/// and R_n the noise's (`noise_cov`, scaled to the same bins), the weights v maximising (v^H R_x v) / (v^H R_n v)
/// (the largest generalised eigenvector) give the best signal against noise there is. That is maximal-ratio
/// combining when the two noises are each receiver's own, close to the cleaner receiver alone when they share their
/// noise (one antenna: adding the other then adds only its own extra noise), and it steers away from a noise that
/// reaches the antennas differently from the signal. Returned as z's weight against x's, with the eigenvalue: the
/// combined signal-plus-noise against the noise, 1 where there is only noise.
pub fn max_snr_of(aa: f64, bb: f64, ab: C64, na: f64, nb: f64, nab: C64) -> Option<(C64, f64)> {
    // R_x = [[aa, ab], [ab*, bb]], R_n likewise; M = R_n^-1 R_x
    let det = na * nb - nab.norm_sqr();
    if det.is_nan() || det <= 0.0 || aa <= 0.0 || bb <= 0.0 {
        return None;
    }
    let (rx11, rx12, rx21, rx22) = (C64::new(aa, 0.0), ab, ab.conj(), C64::new(bb, 0.0));
    let (i11, i12, i21, i22) = (C64::new(nb / det, 0.0), -nab / det, -nab.conj() / det, C64::new(na / det, 0.0));
    let m11 = i11 * rx11 + i12 * rx21;
    let m12 = i11 * rx12 + i12 * rx22;
    let m21 = i21 * rx11 + i22 * rx21;
    let m22 = i21 * rx12 + i22 * rx22;
    // the larger eigenvalue of M, and its eigenvector
    let tr = m11 + m22;
    let disc = ((m11 - m22) * (m11 - m22) + m12 * m21 * 4.0).sqrt();
    let l1 = (tr + disc) * 0.5;
    let l2 = (tr - disc) * 0.5;
    let l = if l1.re >= l2.re { l1 } else { l2 };
    let v = if m12.norm() > (l - m11).norm() * 1e-12 && m12.norm() > 0.0 { (m12, l - m11) } else { (l - m22, m21) };
    // y = v^H X = conj(v0) x + conj(v1) z: z's weight against x's is conj(v1 / v0)
    if v.0.norm() <= 0.0 {
        return None;
    }
    let w = (v.1 / v.0).conj();
    w.is_finite().then_some((w, l.re))
}

/// A null's weight (Wiener: what leaves the least of what z shares with x) from sums of the spectra.
pub fn null_of(_aa: f64, bb: f64, ab: C64) -> Option<C64> {
    (bb > 0.0).then(|| -ab / bb)
}

/// The combiner's bin (of `nc`) of analyser bin i (of `na`): the nearest. (Rounding towards zero took each bin's
/// weight from the spectrum half a bin further out than where the filter applies it, which cost a null about 2 dB.)
pub fn cbin(na: usize, nc: usize, i: usize) -> usize {
    let na = na as i64;
    let k = if i as i64 >= na / 2 { i as i64 - na } else { i as i64 };
    (2 * k * nc as i64 + na).div_euclid(2 * na).rem_euclid(nc as i64) as usize
}

/// The weights over the band `lo`..`hi` (Hz from the centre): the one figure, and per combiner bin (the bins over the
/// band, a bin either side, get their own; the rest are drawn from the band's edges round through fs/2). `peak`
/// false: null.
pub fn weights_for(v: &View, nc: usize, fs: f64, lo: f64, hi: f64, peak: bool) -> Option<(C64, Vec<C64>)> {
    if hi <= lo || fs <= 0.0 {
        return None;
    }
    let an = v.an;
    let (aa, bb, ab) = v.band(lo, hi, fs);
    let width = ((hi - lo) / fs * an.n as f64).round().max(1.0) + 1.0;
    let (nna, nnb, nnab) = noise_cov(v);
    let one =
        if peak { max_snr_of(aa, bb, ab, nna * width, nnb * width, nnab * width)?.0 } else { null_of(aa, bb, ab)? };
    // per combiner bin: the analyser's bins summed into it
    let mut sum = vec![(0.0f64, 0.0f64, C64::new(0.0, 0.0), 0usize); nc];
    for i in 0..an.n {
        let j = cbin(an.n, nc, i);
        sum[j].0 += v.xx(i);
        sum[j].1 += v.zz(i);
        sum[j].2 += v.xz(i);
        sum[j].3 += 1;
    }
    let df = fs / nc as f64;
    let mut wk = vec![one; nc];
    let mut inside = vec![false; nc];
    for (j, w) in wk.iter_mut().enumerate() {
        let k = if j >= nc / 2 { j as f64 - nc as f64 } else { j as f64 };
        let f = k * df;
        if f < lo - df || f > hi + df {
            continue;
        }
        inside[j] = true;
        // (with its neighbours, for a steadier estimate)
        let (mut a, mut b, mut c, mut m) = (0.0, 0.0, C64::new(0.0, 0.0), 0usize);
        for d in [nc - 1, 0, 1] {
            let x = sum[(j + d) % nc];
            a += x.0;
            b += x.1;
            c += x.2;
            m += x.3;
        }
        let coh = (c.norm_sqr() / (a * b).max(1e-300)).clamp(0.0, 1.0);
        // A null: as far as this bin holds a signal both share (its coherence), its own weight; the rest, the band's
        // one. Where there's only noise there's nothing to cancel, and leaving its estimate (near 0) in would make
        // the weights spike round a lone carrier: a spike needs a long filter, and the combiner's half-frame one
        // would smear it. A peak: as far as this bin holds a signal at all, at either receiver (its combined SNR r,
        // from the eigenvalue: r / (1 + r)). Coherence is the wrong measure there: where the signal has faded out of
        // one receiver the two aren't alike, and that is just where the bin needs its own weight (the other's).
        let got = if peak {
            max_snr_of(a, b, c, nna * m as f64, nnb * m as f64, nnab * m as f64).map(|(v, l)| {
                let r = (l - 1.0).max(0.0);
                (v, r / (1.0 + r))
            })
        } else {
            null_of(a, b, c).map(|v| (v, coh))
        };
        if let Some((v, g)) = got {
            *w = v * g + one * (1.0 - g);
        }
    }
    // outside the band: from its top edge round (through fs/2) to its bottom edge, linearly. A step in the weights
    // (to one figure outside, say) would need a long filter, and the half-frame one the combiner can run would smear
    // it into the band: continuous weights it follows closely
    let ins: Vec<usize> = (0..nc).filter(|&j| inside[j]).collect();
    if let (Some(&first), Some(&last)) =
        (ins.iter().min_by_key(|&&j| (j + nc / 2) % nc), ins.iter().max_by_key(|&&j| (j + nc / 2) % nc))
    {
        // (in signed-frequency order: `first` the lowest, `last` the highest)
        let (w_hi, w_lo) = (wk[last], wk[first]);
        let gap = (first + nc - last) % nc; // bins from the top edge round to the bottom one
        for step in 1..gap {
            let j = (last + step) % nc;
            let t = step as f64 / gap as f64;
            wk[j] = w_hi * (1.0 - t) + w_lo * t;
        }
    }
    Some((one, wk))
}
