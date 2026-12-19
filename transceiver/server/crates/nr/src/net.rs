//! One stream through the network: a hop of samples in, a hop out (latency n_fft − hop).
//!
//! Per hop: Hann-windowed DFT of the last n_fft samples; each band of bins projected to `hidden` features and
//! normalised; then per block a time LSTM (each band's own history; weights shared by all bands) and a
//! bidirectional LSTM across the bands; per band a decoder gives a complex mask for its bins; the masked spectrum
//! is inverted, windowed again and overlap-added (normalised by the summed squared window).
//!
//! Layers whose weights are shared by all bands run row by row over every band at once, so each weight row is
//! read once per hop rather than once per band; two rows and four bands at a time (`matmul`), so each value loaded
//! serves two to four multiply-adds.
//!
//! Built twice on x86-64: for the baseline (SSE2) and for AVX2 with FMA, chosen at run time; on aarch64 NEON (with
//! FMA) is always there. `F`: multiply-adds fused.

use crate::model::{Block, Linear, Lstm, MaskMode, Model, Norm};
use crate::pair::Pair;

/// Multiply-adds fused where the CPU has them (the build says: `FMA`, or the AVX2 build).
const FMA: bool = cfg!(any(target_arch = "aarch64", target_feature = "fma"));

/// a·b + c: one rounding with `F`, two without.
#[inline(always)]
fn madd<const F: bool>(a: f32, b: f32, c: f32) -> f32 {
    if F { a.mul_add(b, c) } else { a * b + c }
}

/// A dot product with 16 independent sums (vectorises; the order differs from a plain loop by rounding only).
#[inline(always)]
pub(crate) fn dot<const F: bool>(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(target_arch = "aarch64")]
    if F {
        return neon::dot(a, b);
    }
    dot_plain::<F>(a, b)
}

/// `dot` as plain Rust: the reference the NEON version matches bit for bit.
#[inline(always)]
pub(crate) fn dot_plain<const F: bool>(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut acc = [0.0f32; 16];
    let ca = a.chunks_exact(16);
    let cb = b.chunks_exact(16);
    let (ra, rb) = (ca.remainder(), cb.remainder());
    for (x, y) in ca.zip(cb) {
        for i in 0..16 {
            acc[i] = madd::<F>(x[i], y[i], acc[i]);
        }
    }
    let mut s = 0.0;
    for (x, y) in ra.iter().zip(rb) {
        s = madd::<F>(*x, *y, s);
    }
    let mut t = [0.0f32; 4];
    for i in 0..4 {
        t[i] = (acc[i] + acc[i + 4]) + (acc[i + 8] + acc[i + 12]);
    }
    (t[0] + t[1]) + (t[2] + t[3]) + s
}

#[inline(always)]
fn layer_norm(x: &[f32], n: &Norm, eps: f32, out: &mut [f32]) {
    let len = x.len() as f32;
    let mean = x.iter().sum::<f32>() / len;
    let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / len;
    let inv = 1.0 / (var + eps).sqrt();
    for i in 0..x.len() {
        out[i] = (x[i] - mean) * inv * n.w[i] + n.b[i];
    }
}

#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// eˣ, to about 1e-7 relative, branch free (so a loop of it vectorises, where the library's `exp` is a call per
/// value): x = n·ln 2 + r, |r| ≤ ln 2 / 2, eʳ by Cephes' polynomial, 2ⁿ made in the exponent bits. x is held to
/// [−87, 88] (beyond, e⁻⁸⁷ ≈ 1.6e−38 and e⁸⁸ ≈ 1.7e38 stand in: what the LSTM's gates make of them is 0 and 1).
#[inline(always)]
fn exp_v<const F: bool>(x: f32) -> f32 {
    const ROUND: f32 = 12_582_912.0; // 1.5·2²³: adding it rounds to an integer
    let x = x.clamp(-87.0, 88.0);
    let t = madd::<F>(x, std::f32::consts::LOG2_E, ROUND);
    let n = t - ROUND;
    let r = madd::<F>(n, -0.693_359_4, x);
    let r = madd::<F>(n, 2.121_944_4e-4, r);
    let mut p = 1.987_569_1e-4f32;
    p = madd::<F>(p, r, 1.398_199_9e-3);
    p = madd::<F>(p, r, 8.333_452e-3);
    p = madd::<F>(p, r, 4.166_579_6e-2);
    p = madd::<F>(p, r, 0.166_666_65);
    p = madd::<F>(p, r, 0.5);
    let e = madd::<F>(p, r * r, r + 1.0);
    // (n from t's mantissa: t = 1.5·2²³ + n exactly)
    let n = (t.to_bits() as i32).wrapping_sub(ROUND.to_bits() as i32);
    e * f32::from_bits(((n + 127) as u32) << 23)
}

#[inline(always)]
fn sigmoid_v<const F: bool>(x: f32) -> f32 {
    1.0 / (1.0 + exp_v::<F>(-x))
}

/// tanh x = 2·σ(2x) − 1 (to about 1e-7, absolute).
#[inline(always)]
fn tanh_v<const F: bool>(x: f32) -> f32 {
    2.0 / (1.0 + exp_v::<F>(-2.0 * x)) - 1.0
}

/// The LSTM's pointwise step from pre-activations `g` [4·h] (input, forget, cell, output).
#[inline(always)]
fn lstm_cell<const F: bool>(g: &[f32], h: &mut [f32], c: &mut [f32]) {
    let n = h.len();
    let (gi, g) = g.split_at(n);
    let (gf, g) = g.split_at(n);
    let (gc, go) = g.split_at(n);
    for (((((h, c), &i), &f), &cc), &o) in h.iter_mut().zip(c.iter_mut()).zip(gi).zip(gf).zip(gc).zip(&go[..n]) {
        let (ig, fg, cg, og) = (sigmoid_v::<F>(i), sigmoid_v::<F>(f), tanh_v::<F>(cc), sigmoid_v::<F>(o));
        *c = madd::<F>(fg, *c, ig * cg);
        *h = og * tanh_v::<F>(*c);
    }
}

/// Two rows' dot products with four vectors at once: 8 lanes × 2 rows × 4 vectors of sums, so each weight loaded
/// serves four multiply-adds and each vector's two. (Eight named sums: the compiler keeps them in registers.)
#[inline(always)]
fn dot2x4<const F: bool>(w0: &[f32], w1: &[f32], x: [&[f32]; 4]) -> [[f32; 4]; 2] {
    #[cfg(target_arch = "aarch64")]
    if F {
        return neon::dot2x4(w0, w1, x);
    }
    dot2x4_plain::<F>(w0, w1, x)
}

/// `dot2x4` as plain Rust: the reference the NEON version matches bit for bit.
#[inline(always)]
fn dot2x4_plain<const F: bool>(w0: &[f32], w1: &[f32], x: [&[f32]; 4]) -> [[f32; 4]; 2] {
    const L: usize = 8;
    let cols = w0.len();
    let z = [0.0f32; L];
    let (mut s00, mut s01, mut s02, mut s03, mut s10, mut s11, mut s12, mut s13) = (z, z, z, z, z, z, z, z);
    let it = w0
        .chunks_exact(L)
        .zip(w1.chunks_exact(L))
        .zip(x[0].chunks_exact(L))
        .zip(x[1].chunks_exact(L))
        .zip(x[2].chunks_exact(L))
        .zip(x[3].chunks_exact(L));
    for (((((a, b), x0), x1), x2), x3) in it {
        for l in 0..L {
            s00[l] = madd::<F>(a[l], x0[l], s00[l]);
            s01[l] = madd::<F>(a[l], x1[l], s01[l]);
            s02[l] = madd::<F>(a[l], x2[l], s02[l]);
            s03[l] = madd::<F>(a[l], x3[l], s03[l]);
            s10[l] = madd::<F>(b[l], x0[l], s10[l]);
            s11[l] = madd::<F>(b[l], x1[l], s11[l]);
            s12[l] = madd::<F>(b[l], x2[l], s12[l]);
            s13[l] = madd::<F>(b[l], x3[l], s13[l]);
        }
    }
    let sum = |a: [f32; L]| ((a[0] + a[4]) + (a[1] + a[5])) + ((a[2] + a[6]) + (a[3] + a[7]));
    let mut out = [[sum(s00), sum(s01), sum(s02), sum(s03)], [sum(s10), sum(s11), sum(s12), sum(s13)]];
    for t in cols - cols % L..cols {
        for q in 0..4 {
            out[0][q] = madd::<F>(w0[t], x[q][t], out[0][q]);
            out[1][q] = madd::<F>(w1[t], x[q][t], out[1][q]);
        }
    }
    out
}

/// The two products written for NEON: the compiler's own vectorisation of the plain versions mixed 64-bit loads
/// with per-lane multiply-adds, about 1.4 instructions per multiply-add, and couldn't keep up on a Cortex-A72 (the
/// Raspberry Pi 4). The sums are the plain versions' exactly: the same lanes, each fused in the same order, added up
/// the same way, so the results are equal bit for bit (the tests check).
#[cfg(target_arch = "aarch64")]
mod neon {
    use std::arch::aarch64::*;

    #[inline(always)]
    pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
        let n = a.len().min(b.len());
        let full = n - n % 16;
        // SAFETY: every load reads 4 floats inside a[..full] and b[..full]; NEON is always there on aarch64.
        unsafe {
            let (pa, pb) = (a.as_ptr(), b.as_ptr());
            let z = vdupq_n_f32(0.0);
            let (mut q0, mut q1, mut q2, mut q3) = (z, z, z, z);
            let mut i = 0;
            while i < full {
                q0 = vfmaq_f32(q0, vld1q_f32(pa.add(i)), vld1q_f32(pb.add(i)));
                q1 = vfmaq_f32(q1, vld1q_f32(pa.add(i + 4)), vld1q_f32(pb.add(i + 4)));
                q2 = vfmaq_f32(q2, vld1q_f32(pa.add(i + 8)), vld1q_f32(pb.add(i + 8)));
                q3 = vfmaq_f32(q3, vld1q_f32(pa.add(i + 12)), vld1q_f32(pb.add(i + 12)));
                i += 16;
            }
            let mut s = 0.0f32;
            for j in full..n {
                s = a[j].mul_add(b[j], s);
            }
            // t[i] = (acc[i] + acc[i+4]) + (acc[i+8] + acc[i+12]); then (t0 + t1) + (t2 + t3) + s
            let t = vaddq_f32(vaddq_f32(q0, q1), vaddq_f32(q2, q3));
            let p = vpaddq_f32(t, t);
            (vgetq_lane_f32::<0>(p) + vgetq_lane_f32::<1>(p)) + s
        }
    }

    #[inline(always)]
    pub(super) fn dot2x4(w0: &[f32], w1: &[f32], x: [&[f32]; 4]) -> [[f32; 4]; 2] {
        let cols = w0.len();
        assert!(w1.len() >= cols && x.iter().all(|v| v.len() >= cols));
        let full = cols - cols % 8;
        // SAFETY: every load reads 4 floats inside the first `full` of a slice at least `cols` long (asserted).
        let mut out = unsafe {
            let (pa, pb) = (w0.as_ptr(), w1.as_ptr());
            let (p0, p1, p2, p3) = (x[0].as_ptr(), x[1].as_ptr(), x[2].as_ptr(), x[3].as_ptr());
            let z = vdupq_n_f32(0.0);
            // sRQ_lo / sRQ_hi: row R's sum with vector Q, lanes 0-3 and 4-7
            let (mut s00l, mut s00h, mut s01l, mut s01h, mut s02l, mut s02h, mut s03l, mut s03h) =
                (z, z, z, z, z, z, z, z);
            let (mut s10l, mut s10h, mut s11l, mut s11h, mut s12l, mut s12h, mut s13l, mut s13h) =
                (z, z, z, z, z, z, z, z);
            let mut i = 0;
            while i < full {
                let (al, ah) = (vld1q_f32(pa.add(i)), vld1q_f32(pa.add(i + 4)));
                let (bl, bh) = (vld1q_f32(pb.add(i)), vld1q_f32(pb.add(i + 4)));
                let (x0l, x0h) = (vld1q_f32(p0.add(i)), vld1q_f32(p0.add(i + 4)));
                let (x1l, x1h) = (vld1q_f32(p1.add(i)), vld1q_f32(p1.add(i + 4)));
                let (x2l, x2h) = (vld1q_f32(p2.add(i)), vld1q_f32(p2.add(i + 4)));
                let (x3l, x3h) = (vld1q_f32(p3.add(i)), vld1q_f32(p3.add(i + 4)));
                s00l = vfmaq_f32(s00l, al, x0l);
                s00h = vfmaq_f32(s00h, ah, x0h);
                s01l = vfmaq_f32(s01l, al, x1l);
                s01h = vfmaq_f32(s01h, ah, x1h);
                s02l = vfmaq_f32(s02l, al, x2l);
                s02h = vfmaq_f32(s02h, ah, x2h);
                s03l = vfmaq_f32(s03l, al, x3l);
                s03h = vfmaq_f32(s03h, ah, x3h);
                s10l = vfmaq_f32(s10l, bl, x0l);
                s10h = vfmaq_f32(s10h, bh, x0h);
                s11l = vfmaq_f32(s11l, bl, x1l);
                s11h = vfmaq_f32(s11h, bh, x1h);
                s12l = vfmaq_f32(s12l, bl, x2l);
                s12h = vfmaq_f32(s12h, bh, x2h);
                s13l = vfmaq_f32(s13l, bl, x3l);
                s13h = vfmaq_f32(s13h, bh, x3h);
                i += 8;
            }
            // ((a0 + a4) + (a1 + a5)) + ((a2 + a6) + (a3 + a7))
            let sum = |l: float32x4_t, h: float32x4_t| {
                let v = vaddq_f32(l, h);
                let p = vpaddq_f32(v, v);
                vgetq_lane_f32::<0>(p) + vgetq_lane_f32::<1>(p)
            };
            [
                [sum(s00l, s00h), sum(s01l, s01h), sum(s02l, s02h), sum(s03l, s03h)],
                [sum(s10l, s10h), sum(s11l, s11h), sum(s12l, s12h), sum(s13l, s13h)],
            ]
        };
        for t in full..cols {
            for q in 0..4 {
                out[0][q] = w0[t].mul_add(x[q][t], out[0][q]);
                out[1][q] = w1[t].mul_add(x[q][t], out[1][q]);
            }
        }
        out
    }
}

/// Asks for `s` in the cache ahead of its use (no effect on any result). On the Pi 4 the weights stream from memory
/// every hop (several MB against a 1 MB cache), and its prefetcher doesn't keep ahead of the rows by itself: the
/// loads stalled. Elsewhere nothing.
#[inline(always)]
fn prefetch(s: &[f32]) {
    #[cfg(target_arch = "aarch64")]
    for c in s.chunks(16) {
        // SAFETY: a prefetch hint for an address inside `s`; it reads nothing and can't fault.
        unsafe {
            std::arch::asm!("prfm pldl1keep, [{0}]", in(reg) c.as_ptr(), options(nostack, preserves_flags, readonly))
        };
    }
    #[cfg(not(target_arch = "aarch64"))]
    let _ = s;
}

/// out[k·os + r] = W[r]·x[k·xs ..][..cols] + b[r], for every row r of W ([rows × cols], rows = b.len()) and every band k.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn matmul<const F: bool>(
    w: &[f32],
    b: &[f32],
    cols: usize,
    x: &[f32],
    xs: usize,
    bands: usize,
    out: &mut [f32],
    os: usize,
) {
    let rows = b.len();
    let xk = |k: usize| &x[k * xs..k * xs + cols];
    let mut r = 0;
    while r + 2 <= rows {
        let (w0, w1) = (&w[r * cols..(r + 1) * cols], &w[(r + 1) * cols..(r + 2) * cols]);
        // The next two rows, while these serve every band.
        prefetch(&w[((r + 2) * cols).min(w.len())..((r + 4) * cols).min(w.len())]);
        let mut k = 0;
        while k + 4 <= bands {
            let s = dot2x4::<F>(w0, w1, [xk(k), xk(k + 1), xk(k + 2), xk(k + 3)]);
            for j in 0..4 {
                out[(k + j) * os + r] = s[0][j] + b[r];
                out[(k + j) * os + r + 1] = s[1][j] + b[r + 1];
            }
            k += 4;
        }
        for k in k..bands {
            out[k * os + r] = dot::<F>(w0, xk(k)) + b[r];
            out[k * os + r + 1] = dot::<F>(w1, xk(k)) + b[r + 1];
        }
        r += 2;
    }
    if r < rows {
        let w0 = &w[r * cols..(r + 1) * cols];
        for k in 0..bands {
            out[k * os + r] = dot::<F>(w0, xk(k)) + b[r];
        }
    }
}

/// out[band][r] = W[r]·x[band] + b[r] for every band. `x` is [bands × cols], `out` [bands × rows] (both flat).
#[inline(always)]
fn linear_all<const F: bool>(l: &Linear, x: &[f32], out: &mut [f32], bands: usize) {
    matmul::<F>(&l.w, &l.b, l.cols, x, l.cols, bands, out, l.b.len());
}

pub struct Net {
    input: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
    ere: Vec<f32>,
    eim: Vec<f32>,
    ola: Vec<f32>,
    ola_norm: Vec<f32>,
    /// [bands × hidden]
    enc: Vec<f32>,
    /// [blocks][bands × hidden]
    th: Vec<Vec<f32>>,
    tc: Vec<Vec<f32>>,
    /// Per-bin mask magnitude of the last hop.
    pub gains: Vec<f32>,
    // scratch
    norm: Vec<f32>,
    gates: Vec<f32>,
    out: Vec<f32>,
    proj: Vec<f32>,
    frame: Vec<f32>,
    /// [bands × 2·hidden]: each band's normalised input and its time LSTM's state, side by side.
    cat: Vec<f32>,
    /// A second thread for the network's stages (see `blocks_paired`); None: all here.
    pair: Option<Pair>,
    /// [bands × hidden/2]: the band LSTM's forward and reverse states, apart (each direction on its own thread).
    outf: Vec<f32>,
    outr: Vec<f32>,
}

impl Net {
    pub fn new(m: &Model) -> Net {
        let bh = m.bands() * m.hidden;
        let z = |n| vec![0.0f32; n];
        Net {
            input: z(m.n_fft),
            re: z(m.bins),
            im: z(m.bins),
            ere: z(m.bins),
            eim: z(m.bins),
            ola: z(m.n_fft),
            ola_norm: z(m.n_fft),
            enc: z(bh),
            th: (0..m.blocks.len()).map(|_| z(bh)).collect(),
            tc: (0..m.blocks.len()).map(|_| z(bh)).collect(),
            gains: vec![1.0; m.bins],
            norm: z(bh),
            gates: z(4 * bh),
            out: z(bh),
            proj: z(bh.max(4 * m.widths.iter().copied().max().unwrap_or(1) * 2)),
            frame: z(m.n_fft),
            cat: z(2 * bh),
            pair: None,
            outf: z(bh / 2),
            outr: z(bh / 2),
        }
    }

    /// As `new`, with a second thread to share each hop's network (when there are bands enough to share and a thread
    /// can be made): about half the time per hop, the output the same bit for bit.
    pub fn paired(m: &Model) -> Net {
        let mut n = Net::new(m);
        if split_at(m.bands()).is_some() {
            n.pair = Pair::new();
        }
        n
    }

    /// Whether a second thread shares the work.
    pub fn is_paired(&self) -> bool {
        self.pair.is_some()
    }

    pub fn reset(&mut self) {
        for v in [&mut self.input, &mut self.ola, &mut self.ola_norm, &mut self.enc] {
            v.fill(0.0);
        }
        for v in self.th.iter_mut().chain(self.tc.iter_mut()) {
            v.fill(0.0);
        }
        self.gains.fill(1.0);
    }

    /// One hop. With `enabled` false the network is skipped (its state kept) and the output is the input, delayed.
    pub fn process(&mut self, m: &Model, enabled: bool, hop_in: &[f32], hop_out: &mut [f32]) {
        #[cfg(target_arch = "x86_64")]
        if !FMA && std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
            // SAFETY: the CPU has both.
            return unsafe { self.process_avx2(m, enabled, hop_in, hop_out) };
        }
        self.process_with::<FMA>(m, enabled, hop_in, hop_out)
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn process_avx2(&mut self, m: &Model, enabled: bool, hop_in: &[f32], hop_out: &mut [f32]) {
        self.process_with::<true>(m, enabled, hop_in, hop_out)
    }

    #[inline(always)]
    fn process_with<const F: bool>(&mut self, m: &Model, enabled: bool, hop_in: &[f32], hop_out: &mut [f32]) {
        let (n, hop) = (m.n_fft, m.hop);
        self.input.copy_within(hop.., 0);
        self.input[n - hop..].copy_from_slice(hop_in);
        // Analysis.
        for (j, x) in self.frame.iter_mut().enumerate() {
            *x = self.input[j] * m.window[j];
        }
        for k in 0..m.bins {
            if k + 1 < m.bins {
                prefetch(&m.cos[(k + 1) * n..(k + 2) * n]);
                prefetch(&m.sin[(k + 1) * n..(k + 2) * n]);
            }
            self.re[k] = dot::<F>(&self.frame, &m.cos[k * n..(k + 1) * n]);
            self.im[k] = -dot::<F>(&self.frame, &m.sin[k * n..(k + 1) * n]);
        }
        if enabled {
            self.network::<F>(m);
        } else {
            self.ere.copy_from_slice(&self.re);
            self.eim.copy_from_slice(&self.im);
            self.gains.fill(1.0);
        }
        // Synthesis: the real inverse DFT of the half spectrum, windowed. (Bin by bin over every output sample, so
        // it vectorises: each sample's sum is still over the bins in order, the same as sample by sample.)
        let last = m.bins - 1;
        self.frame.fill(0.0);
        for k in 1..last {
            prefetch(&m.cos[(k + 1) * n..(k + 2) * n]);
            prefetch(&m.sin[(k + 1) * n..(k + 2) * n]);
            let (er, ei) = (self.ere[k], self.eim[k]);
            for ((v, &c), &s) in self.frame.iter_mut().zip(&m.cos[k * n..(k + 1) * n]).zip(&m.sin[k * n..(k + 1) * n]) {
                *v += er * c - ei * s;
            }
        }
        for j in 0..n {
            let v = self.ere[0]
                + 2.0 * self.frame[j]
                + (self.ere[last] * m.cos[last * n + j] - self.eim[last] * m.sin[last * n + j]);
            self.frame[j] = v / n as f32 * m.window[j];
        }
        for j in 0..n {
            self.ola[j] += self.frame[j];
            self.ola_norm[j] += m.window[j] * m.window[j];
        }
        for i in 0..hop {
            hop_out[i] = if self.ola_norm[i] > 1e-8 { self.ola[i] / self.ola_norm[i] } else { 0.0 };
        }
        self.ola.copy_within(hop.., 0);
        self.ola[n - hop..].fill(0.0);
        self.ola_norm.copy_within(hop.., 0);
        self.ola_norm[n - hop..].fill(0.0);
    }

    #[inline(always)]
    fn network<const F: bool>(&mut self, m: &Model) {
        let h = m.hidden;
        // Encoders: per band, its bins' real parts then imaginary parts.
        let mut off = 0;
        let mut feat = [0.0f32; 2 * 96];
        let mut tmp = [0.0f32; 128];
        for (b, (lin, norm)) in m.enc.iter().enumerate() {
            let w = m.widths[b];
            feat[..w].copy_from_slice(&self.re[off..off + w]);
            feat[w..2 * w].copy_from_slice(&self.im[off..off + w]);
            for r in 0..h {
                tmp[r] = dot::<F>(&lin.w[r * 2 * w..(r + 1) * 2 * w], &feat[..2 * w]) + lin.b[r];
            }
            layer_norm(&tmp[..h], norm, m.eps, &mut self.enc[b * h..(b + 1) * h]);
            off += w;
        }
        if let Some(pair) = self.pair.take() {
            self.blocks_paired::<F>(m, &pair);
            self.pair = Some(pair);
        } else {
            self.blocks::<F>(m);
        }
        self.decoders::<F>(m);
    }

    /// The blocks, all on this thread.
    #[inline(always)]
    fn blocks<const F: bool>(&mut self, m: &Model) {
        let h = m.hidden;
        let bands = m.bands();
        for (k, blk) in m.blocks.iter().enumerate() {
            // Time path: every band's LSTM steps once (shared weights, own state).
            for b in 0..bands {
                layer_norm(&self.enc[b * h..(b + 1) * h], &blk.time_norm, m.eps, &mut self.norm[b * h..(b + 1) * h]);
            }
            let l = &blk.time_lstm;
            let g4 = 4 * h;
            let (th, tc) = (&mut self.th[k], &mut self.tc[k]);
            // (W_ih·x + W_hh·h as one product: [W_ih | W_hh]·[x | h])
            for b in 0..bands {
                self.cat[2 * b * h..(2 * b + 1) * h].copy_from_slice(&self.norm[b * h..(b + 1) * h]);
                self.cat[(2 * b + 1) * h..(2 * b + 2) * h].copy_from_slice(&th[b * h..(b + 1) * h]);
            }
            matmul::<F>(&l.w_cat, &l.b, 2 * h, &self.cat, 2 * h, bands, &mut self.gates, g4);
            for b in 0..bands {
                lstm_cell::<F>(
                    &self.gates[b * g4..(b + 1) * g4],
                    &mut th[b * h..(b + 1) * h],
                    &mut tc[b * h..(b + 1) * h],
                );
            }
            linear_all::<F>(&blk.time_proj, th, &mut self.proj, bands);
            for (e, p) in self.enc.iter_mut().zip(&self.proj[..bands * h]) {
                *e += p;
            }
            // Band path: a bidirectional LSTM across the bands.
            for b in 0..bands {
                layer_norm(&self.enc[b * h..(b + 1) * h], &blk.band_norm, m.eps, &mut self.norm[b * h..(b + 1) * h]);
            }
            let hb = h / 2;
            band_lstm::<F>(&blk.band_fwd, &blk.band_rev, &self.norm, &mut self.gates, &mut self.out, bands, h, hb);
            linear_all::<F>(&blk.band_proj, &self.out, &mut self.proj, bands);
            for (e, p) in self.enc.iter_mut().zip(&self.proj[..bands * h]) {
                *e += p;
            }
        }
    }

    /// The blocks on two threads: per block, the time path of each half of the bands (each band's own: no band needs
    /// another's), then the band LSTM's forward direction here and its reverse there, then each half's band projection
    /// (done with the next block's time path). Every value is computed by the same code from the same inputs as in
    /// `blocks`: the halves split at a multiple of 4 bands, so `matmul` groups the bands as it does for all of them.
    #[inline(always)]
    fn blocks_paired<const F: bool>(&mut self, m: &Model, pair: &Pair) {
        let h = m.hidden;
        let bands = m.bands();
        let Some(s) = split_at(bands) else { return self.blocks::<F>(m) };
        let hb = h / 2;
        for (k, blk) in m.blocks.iter().enumerate() {
            let prev = k.checked_sub(1).map(|j| &m.blocks[j].band_proj);
            {
                let (enc_a, enc_b) = self.enc.split_at_mut(s * h);
                let (norm_a, norm_b) = self.norm.split_at_mut(s * h);
                let (cat_a, cat_b) = self.cat.split_at_mut(s * 2 * h);
                let (gates_a, gates_b) = self.gates[..bands * 4 * h].split_at_mut(s * 4 * h);
                let (out_a, out_b) = self.out.split_at_mut(s * h);
                let (proj_a, proj_b) = self.proj[..bands * h].split_at_mut(s * h);
                let (th_a, th_b) = self.th[k].split_at_mut(s * h);
                let (tc_a, tc_b) = self.tc[k].split_at_mut(s * h);
                pair.join(
                    || time_half::<F>(m, blk, prev, s, enc_a, norm_a, cat_a, gates_a, out_a, proj_a, th_a, tc_a),
                    || {
                        time_half::<F>(
                            m,
                            blk,
                            prev,
                            bands - s,
                            enc_b,
                            norm_b,
                            cat_b,
                            gates_b,
                            out_b,
                            proj_b,
                            th_b,
                            tc_b,
                        )
                    },
                );
            }
            {
                let (gf, gr) = self.gates[..2 * bands * 4 * hb].split_at_mut(bands * 4 * hb);
                let (norm, outf, outr) = (&self.norm, &mut self.outf, &mut self.outr);
                pair.join(
                    || band_dir::<F>(&blk.band_fwd, norm, gf, outf, bands, h, hb, false),
                    || band_dir::<F>(&blk.band_rev, norm, gr, outr, bands, h, hb, true),
                );
            }
            for b in 0..bands {
                self.out[b * h..b * h + hb].copy_from_slice(&self.outf[b * hb..(b + 1) * hb]);
                self.out[b * h + hb..(b + 1) * h].copy_from_slice(&self.outr[b * hb..(b + 1) * hb]);
            }
        }
        // The last block's band projection.
        if let Some(last) = m.blocks.last() {
            let (enc_a, enc_b) = self.enc.split_at_mut(s * h);
            let (out_a, out_b) = self.out.split_at_mut(s * h);
            let (proj_a, proj_b) = self.proj[..bands * h].split_at_mut(s * h);
            pair.join(
                || project_add::<F>(&last.band_proj, out_a, proj_a, enc_a, s, h),
                || project_add::<F>(&last.band_proj, out_b, proj_b, enc_b, bands - s, h),
            );
        }
    }

    #[inline(always)]
    fn decoders<const F: bool>(&mut self, m: &Model) {
        let h = m.hidden;
        // Decoders: per band a gated projection to a complex mask for its bins.
        let mut off = 0;
        let mut nb = [0.0f32; 96];
        for (b, (norm, lin)) in m.dec.iter().enumerate() {
            let w = m.widths[b];
            layer_norm(&self.enc[b * h..(b + 1) * h], norm, m.eps, &mut nb[..h]);
            let p = &mut self.proj[..4 * w];
            for r in 0..4 * w {
                p[r] = dot::<F>(&lin.w[r * h..(r + 1) * h], &nb[..h]) + lin.b[r];
            }
            for i in 0..w {
                let raw_re = p[i] * sigmoid(p[2 * w + i]) + 1.0;
                let raw_im = p[w + i] * sigmoid(p[3 * w + i]);
                let mag = (raw_re * raw_re + raw_im * raw_im).sqrt().max(1e-8);
                let g = match m.mask {
                    MaskMode::Tanh => mag.tanh(),
                    MaskMode::Clip(c) => mag.min(c),
                };
                let s = g / mag;
                let (mr, mi) = (raw_re * s, raw_im * s);
                let k = off + i;
                self.ere[k] = mr * self.re[k] - mi * self.im[k];
                self.eim[k] = mr * self.im[k] + mi * self.re[k];
                self.gains[k] = g;
            }
            off += w;
        }
    }
}

/// The band LSTM, both directions: input pre-activations for every band at once (row outermost), then the two
/// recurrences over the bands stepped together (each waits on its own last step: two at once keep the CPU busy).
/// Writes each band's hidden state into `out[band]`: the forward half, then the reverse. `gates` holds both
/// directions' pre-activations ([2 × bands × 4·hb]).
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn band_lstm<const F: bool>(
    fwd: &Lstm,
    rev: &Lstm,
    x: &[f32],
    gates: &mut [f32],
    out: &mut [f32],
    bands: usize,
    h: usize,
    hb: usize,
) {
    let g4 = 4 * hb;
    debug_assert!(fwd.input == h && rev.input == h);
    let (gf, gr) = gates.split_at_mut(bands * g4);
    matmul::<F>(&fwd.w_ih, &fwd.b, h, x, h, bands, gf, g4);
    matmul::<F>(&rev.w_ih, &rev.b, h, x, h, bands, gr, g4);
    let (mut hf, mut cf, mut hr, mut cr) = ([0.0f32; 48], [0.0f32; 48], [0.0f32; 48], [0.0f32; 48]);
    let (mut g1, mut g2) = ([0.0f32; 4 * 48], [0.0f32; 4 * 48]);
    for i in 0..bands {
        let (bf, br) = (i, bands - 1 - i);
        for r in 0..g4 {
            g1[r] = gf[bf * g4 + r] + dot::<F>(&fwd.w_hh[r * hb..(r + 1) * hb], &hf[..hb]);
            g2[r] = gr[br * g4 + r] + dot::<F>(&rev.w_hh[r * hb..(r + 1) * hb], &hr[..hb]);
        }
        lstm_cell::<F>(&g1[..g4], &mut hf[..hb], &mut cf[..hb]);
        lstm_cell::<F>(&g2[..g4], &mut hr[..hb], &mut cr[..hb]);
        out[bf * h..bf * h + hb].copy_from_slice(&hf[..hb]);
        out[br * h + hb..br * h + 2 * hb].copy_from_slice(&hr[..hb]);
    }
}

/// Where the paired network splits the bands: near half, at a multiple of 4 (see `blocks_paired`); None with too few
/// bands to be worth sharing.
fn split_at(bands: usize) -> Option<usize> {
    let s = (bands / 2 + 2) / 4 * 4;
    (bands >= 8 && s > 0 && s < bands).then_some(s)
}

/// One half's share of a block's first stage, its `nb` bands from the start of each slice: the previous block's band
/// projection added in (`prev`), the time path (as in `Net::blocks`), the band path's normalisation.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn time_half<const F: bool>(
    m: &Model,
    blk: &Block,
    prev: Option<&Linear>,
    nb: usize,
    enc: &mut [f32],
    norm: &mut [f32],
    cat: &mut [f32],
    gates: &mut [f32],
    out: &[f32],
    proj: &mut [f32],
    th: &mut [f32],
    tc: &mut [f32],
) {
    let h = m.hidden;
    if let Some(bp) = prev {
        project_add::<F>(bp, out, proj, enc, nb, h);
    }
    for b in 0..nb {
        layer_norm(&enc[b * h..(b + 1) * h], &blk.time_norm, m.eps, &mut norm[b * h..(b + 1) * h]);
    }
    let l = &blk.time_lstm;
    let g4 = 4 * h;
    for b in 0..nb {
        cat[2 * b * h..(2 * b + 1) * h].copy_from_slice(&norm[b * h..(b + 1) * h]);
        cat[(2 * b + 1) * h..(2 * b + 2) * h].copy_from_slice(&th[b * h..(b + 1) * h]);
    }
    matmul::<F>(&l.w_cat, &l.b, 2 * h, cat, 2 * h, nb, gates, g4);
    for b in 0..nb {
        lstm_cell::<F>(&gates[b * g4..(b + 1) * g4], &mut th[b * h..(b + 1) * h], &mut tc[b * h..(b + 1) * h]);
    }
    project_add::<F>(&blk.time_proj, th, proj, enc, nb, h);
    for b in 0..nb {
        layer_norm(&enc[b * h..(b + 1) * h], &blk.band_norm, m.eps, &mut norm[b * h..(b + 1) * h]);
    }
}

/// enc += l·x for `nb` bands.
#[inline(always)]
fn project_add<const F: bool>(l: &Linear, x: &[f32], proj: &mut [f32], enc: &mut [f32], nb: usize, h: usize) {
    linear_all::<F>(l, x, proj, nb);
    for (e, p) in enc.iter_mut().zip(&proj[..nb * h]) {
        *e += p;
    }
}

/// One direction of the band LSTM (as `band_lstm` steps it), its states into `out` [bands × hb].
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn band_dir<const F: bool>(
    l: &Lstm,
    x: &[f32],
    gates: &mut [f32],
    out: &mut [f32],
    bands: usize,
    h: usize,
    hb: usize,
    reverse: bool,
) {
    let g4 = 4 * hb;
    matmul::<F>(&l.w_ih, &l.b, h, x, h, bands, gates, g4);
    let (mut hs, mut cs, mut g) = ([0.0f32; 48], [0.0f32; 48], [0.0f32; 4 * 48]);
    for i in 0..bands {
        let b = if reverse { bands - 1 - i } else { i };
        for r in 0..g4 {
            g[r] = gates[b * g4 + r] + dot::<F>(&l.w_hh[r * hb..(r + 1) * hb], &hs[..hb]);
        }
        lstm_cell::<F>(&g[..g4], &mut hs[..hb], &mut cs[..hb]);
        out[b * hb..(b + 1) * hb].copy_from_slice(&hs[..hb]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: &mut u32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|_| {
                *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((*seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 3.0
            })
            .collect()
    }

    /// The products the build uses equal the plain versions bit for bit (on aarch64 the NEON ones), at every length's
    /// remainder.
    #[test]
    fn products_match_the_plain_versions_exactly() {
        let mut seed = 7u32;
        for n in (0..70).chain([96, 128, 146, 192, 384]) {
            for _ in 0..20 {
                let (a, b) = (noise(&mut seed, n), noise(&mut seed, n));
                assert_eq!(dot::<FMA>(&a, &b).to_bits(), dot_plain::<FMA>(&a, &b).to_bits(), "dot, length {n}");
                let w1 = noise(&mut seed, n);
                let x: Vec<Vec<f32>> = (0..4).map(|_| noise(&mut seed, n)).collect();
                let xs = [&x[0][..], &x[1][..], &x[2][..], &x[3][..]];
                let (got, want) = (dot2x4::<FMA>(&a, &w1, xs), dot2x4_plain::<FMA>(&a, &w1, xs));
                for r in 0..2 {
                    for q in 0..4 {
                        assert_eq!(
                            got[r][q].to_bits(),
                            want[r][q].to_bits(),
                            "dot2x4, length {n}, row {r}, vector {q}"
                        );
                    }
                }
            }
        }
    }

    /// The paired network's output equals the single thread's bit for bit, both models, through hops of noise and
    /// tone.
    #[test]
    fn paired_equals_single_exactly() {
        for m in [crate::voice(), crate::cw()] {
            let (mut one, mut two) = (Net::new(m), Net::paired(m));
            assert!(two.is_paired());
            let mut seed = 3u32;
            let (mut a, mut b) = (vec![0.0f32; m.hop], vec![0.0f32; m.hop]);
            for hop in 0..60 {
                let x: Vec<f32> = noise(&mut seed, m.hop)
                    .iter()
                    .enumerate()
                    .map(|(i, v)| 0.05 * v + 0.3 * ((hop * m.hop + i) as f32 * 0.37).sin())
                    .collect();
                one.process(m, true, &x, &mut a);
                two.process(m, true, &x, &mut b);
                assert!(a.iter().zip(&b).all(|(p, q)| p.to_bits() == q.to_bits()), "hop {hop}");
                assert!(one.gains.iter().zip(&two.gains).all(|(p, q)| p.to_bits() == q.to_bits()), "gains, hop {hop}");
            }
        }
    }
}
