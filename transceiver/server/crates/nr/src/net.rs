//! One stream through the network: a hop of samples in, a hop out (latency n_fft − hop).
//!
//! Per hop: Hann-windowed DFT of the last n_fft samples; each band of bins projected to `hidden` features and
//! normalised; then per block a time LSTM (each band's own history; weights shared by all bands) and a
//! bidirectional LSTM across the bands; per band a decoder gives a complex mask for its bins; the masked spectrum
//! is inverted, windowed again and overlap-added (normalised by the summed squared window).
//!
//! Layers whose weights are shared by all bands run row by row over every band at once, so each weight row is
//! read once per hop rather than once per band.

use crate::model::{Linear, Lstm, MaskMode, Model, Norm};

/// A dot product with 16 independent sums (vectorises; the order differs from a plain loop by rounding only).
#[inline]
pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut acc = [0.0f32; 16];
    let ca = a.chunks_exact(16);
    let cb = b.chunks_exact(16);
    let (ra, rb) = (ca.remainder(), cb.remainder());
    for (x, y) in ca.zip(cb) {
        for i in 0..16 {
            acc[i] += x[i] * y[i];
        }
    }
    let mut s = 0.0;
    for (x, y) in ra.iter().zip(rb) {
        s += x * y;
    }
    let mut t = [0.0f32; 4];
    for i in 0..4 {
        t[i] = (acc[i] + acc[i + 4]) + (acc[i + 8] + acc[i + 12]);
    }
    (t[0] + t[1]) + (t[2] + t[3]) + s
}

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

/// The LSTM's pointwise step from pre-activations `g` [4·h] (input, forget, cell, output).
#[inline]
fn lstm_cell(g: &[f32], h: &mut [f32], c: &mut [f32]) {
    let n = h.len();
    for i in 0..n {
        let ig = sigmoid(g[i]);
        let fg = sigmoid(g[n + i]);
        let cg = g[2 * n + i].tanh();
        let og = sigmoid(g[3 * n + i]);
        c[i] = fg * c[i] + ig * cg;
        h[i] = og * c[i].tanh();
    }
}

/// out[band][r] = W[r]·x[band] + b[r] for every band, weight row outermost. `x` is [bands × cols], `out`
/// [bands × rows] (both flat).
fn linear_all(l: &Linear, x: &[f32], out: &mut [f32], bands: usize) {
    let rows = l.b.len();
    let cols = l.cols;
    for r in 0..rows {
        let w = &l.w[r * cols..(r + 1) * cols];
        let b = l.b[r];
        for k in 0..bands {
            out[k * rows + r] = dot(w, &x[k * cols..(k + 1) * cols]) + b;
        }
    }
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
        }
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
        let (n, hop) = (m.n_fft, m.hop);
        self.input.copy_within(hop.., 0);
        self.input[n - hop..].copy_from_slice(hop_in);
        // Analysis.
        for (j, x) in self.frame.iter_mut().enumerate() {
            *x = self.input[j] * m.window[j];
        }
        for k in 0..m.bins {
            self.re[k] = dot(&self.frame, &m.cos[k * n..(k + 1) * n]);
            self.im[k] = -dot(&self.frame, &m.sin[k * n..(k + 1) * n]);
        }
        if enabled {
            self.network(m);
        } else {
            self.ere.copy_from_slice(&self.re);
            self.eim.copy_from_slice(&self.im);
            self.gains.fill(1.0);
        }
        // Synthesis: the real inverse DFT of the half spectrum, windowed.
        let last = m.bins - 1;
        for j in 0..n {
            let mut v = 0.0f32;
            for k in 1..last {
                v += self.ere[k] * m.cos[k * n + j] - self.eim[k] * m.sin[k * n + j];
            }
            let v = self.ere[0] + 2.0 * v + (self.ere[last] * m.cos[last * n + j] - self.eim[last] * m.sin[last * n + j]);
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

    fn network(&mut self, m: &Model) {
        let h = m.hidden;
        let bands = m.bands();
        // Encoders: per band, its bins' real parts then imaginary parts.
        let mut off = 0;
        let mut feat = [0.0f32; 2 * 96];
        let mut tmp = [0.0f32; 128];
        for (b, (lin, norm)) in m.enc.iter().enumerate() {
            let w = m.widths[b];
            feat[..w].copy_from_slice(&self.re[off..off + w]);
            feat[w..2 * w].copy_from_slice(&self.im[off..off + w]);
            for r in 0..h {
                tmp[r] = dot(&lin.w[r * 2 * w..(r + 1) * 2 * w], &feat[..2 * w]) + lin.b[r];
            }
            layer_norm(&tmp[..h], norm, m.eps, &mut self.enc[b * h..(b + 1) * h]);
            off += w;
        }
        for (k, blk) in m.blocks.iter().enumerate() {
            // Time path: every band's LSTM steps once (shared weights, own state).
            for b in 0..bands {
                layer_norm(&self.enc[b * h..(b + 1) * h], &blk.time_norm, m.eps, &mut self.norm[b * h..(b + 1) * h]);
            }
            let l = &blk.time_lstm;
            let g4 = 4 * h;
            let (th, tc) = (&mut self.th[k], &mut self.tc[k]);
            for r in 0..g4 {
                let wi = &l.w_ih[r * h..(r + 1) * h];
                let wh = &l.w_hh[r * h..(r + 1) * h];
                for b in 0..bands {
                    self.gates[b * g4 + r] = l.b[r] + dot(wi, &self.norm[b * h..(b + 1) * h]) + dot(wh, &th[b * h..(b + 1) * h]);
                }
            }
            for b in 0..bands {
                lstm_cell(&self.gates[b * g4..(b + 1) * g4], &mut th[b * h..(b + 1) * h], &mut tc[b * h..(b + 1) * h]);
            }
            linear_all(&blk.time_proj, th, &mut self.proj, bands);
            for (e, p) in self.enc.iter_mut().zip(&self.proj[..bands * h]) {
                *e += p;
            }
            // Band path: a bidirectional LSTM across the bands.
            for b in 0..bands {
                layer_norm(&self.enc[b * h..(b + 1) * h], &blk.band_norm, m.eps, &mut self.norm[b * h..(b + 1) * h]);
            }
            let hb = h / 2;
            for (dir, l) in [(0, &blk.band_fwd), (1, &blk.band_rev)] {
                band_lstm(l, &self.norm, &mut self.gates, &mut self.out, bands, h, hb, dir == 1);
            }
            linear_all(&blk.band_proj, &self.out, &mut self.proj, bands);
            for (e, p) in self.enc.iter_mut().zip(&self.proj[..bands * h]) {
                *e += p;
            }
        }
        // Decoders: per band a gated projection to a complex mask for its bins.
        let mut off = 0;
        let mut nb = [0.0f32; 96];
        for (b, (norm, lin)) in m.dec.iter().enumerate() {
            let w = m.widths[b];
            layer_norm(&self.enc[b * h..(b + 1) * h], norm, m.eps, &mut nb[..h]);
            let p = &mut self.proj[..4 * w];
            for r in 0..4 * w {
                p[r] = dot(&lin.w[r * h..(r + 1) * h], &nb[..h]) + lin.b[r];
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

/// One direction of the band LSTM: input pre-activations for every band at once (row outermost), then the
/// recurrence over bands. Writes the hidden state into `out[band][dir·hb ..]` (forward then reverse halves).
#[allow(clippy::too_many_arguments)]
fn band_lstm(l: &Lstm, x: &[f32], gates: &mut [f32], out: &mut [f32], bands: usize, h: usize, hb: usize, reverse: bool) {
    let g4 = 4 * hb;
    debug_assert_eq!(l.input, h);
    for r in 0..g4 {
        let wi = &l.w_ih[r * h..(r + 1) * h];
        for b in 0..bands {
            gates[b * g4 + r] = l.b[r] + dot(wi, &x[b * h..(b + 1) * h]);
        }
    }
    let mut hs = [0.0f32; 48];
    let mut cs = [0.0f32; 48];
    let mut g = [0.0f32; 4 * 48];
    let order: Box<dyn Iterator<Item = usize>> = if reverse { Box::new((0..bands).rev()) } else { Box::new(0..bands) };
    for b in order {
        for r in 0..g4 {
            g[r] = gates[b * g4 + r] + dot(&l.w_hh[r * hb..(r + 1) * hb], &hs[..hb]);
        }
        lstm_cell(&g[..g4], &mut hs[..hb], &mut cs[..hb]);
        let o = b * h + if reverse { hb } else { 0 };
        out[o..o + hb].copy_from_slice(&hs[..hb]);
    }
}
