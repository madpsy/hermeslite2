//! Input NR: noise suppression for speech from a microphone (fans, computers, keyboards, traffic), before it is
//! transmitted. 48 kHz audio in 10 ms frames: a 20 ms window's spectrum gives 32 band energies, their pitch
//! correlations and the pitch period (65 features); a recurrent network gives a gain for each band and the
//! probability of voice; the spectrum is pitch-enhanced, the gains applied between bands too, and the frame
//! rebuilt by overlap-add. 20 ms of delay (the window, and the frame the gains are applied to, one behind).
//!
//! Ported step for step from BSD-licensed C, with its trained weights (see `models/LICENSE` and README.md); the
//! port's output matches the original's to within float rounding (tests/data).
//!
//! Added here: `strength` (the original's spectrum mixed back in before the gains' frame is rebuilt, so the two
//! paths share one synthesis and nothing comb-filters) and the energy removed, for a meter.

// (a port: its loops index as the original's do, and its constants keep the original's digits)
#![allow(clippy::needless_range_loop, clippy::excessive_precision, clippy::chunks_exact_to_as_chunks)]

mod fft;
mod nnet;
mod pitch;
mod tables;

use fft::{Cpx, N as WINDOW};
use nnet::{BANDS, CONV1_IN as FEATURES, Kernel, Model};
use std::sync::OnceLock;

/// Samples per frame (10 ms at 48 kHz).
pub const FRAME: usize = 480;
/// The delay, in samples.
pub const LATENCY: usize = 2 * FRAME;
const FREQ: usize = FRAME + 1;

/// Band edges in bins of 50 Hz (ERB-like, 32 bands to 20 kHz).
const EBAND: [usize; BANDS + 2] = [
    0, 2, 4, 6, 8, 10, 12, 15, 18, 21, 24, 28, 32, 36, 41, 47, 53, 60, 68, 77, 87, 98, 110, 124, 140, 157, 176, 198,
    223, 251, 282, 317, 356, 400,
];

static MODEL: OnceLock<Model> = OnceLock::new();

/// The weights (loaded on first use, shared after).
pub fn model() -> &'static Model {
    MODEL.get_or_init(|| Model::load(include_bytes!("../models/input.nrw")).expect("input NR weights"))
}

fn band_energy(x: &[Cpx; FREQ]) -> [f32; BANDS] {
    band_corr(x, x)
}

fn band_corr(x: &[Cpx; FREQ], p: &[Cpx; FREQ]) -> [f32; BANDS] {
    let mut sum = [0.0f32; BANDS + 2];
    for i in 0..BANDS + 1 {
        let size = EBAND[i + 1] - EBAND[i];
        for j in 0..size {
            let frac = j as f32 / size as f32;
            let (a, b) = (x[EBAND[i] + j], p[EBAND[i] + j]);
            let mut t = a.r * b.r;
            t += a.i * b.i;
            sum[i] += (1.0 - frac) * t;
            sum[i + 1] += frac * t;
        }
    }
    sum[1] = (sum[0] + sum[1]) * 2.0 / 3.0;
    sum[BANDS] = (sum[BANDS] + sum[BANDS + 1]) * 2.0 / 3.0;
    let mut e = [0.0f32; BANDS];
    e.copy_from_slice(&sum[1..BANDS + 1]);
    e
}

fn interp_band_gain(g: &mut [f32; FREQ], band: &[f32; BANDS]) {
    for i in 1..BANDS {
        let size = EBAND[i + 1] - EBAND[i];
        for j in 0..size {
            let frac = j as f32 / size as f32;
            g[EBAND[i] + j] = (1.0 - frac) * band[i - 1] + frac * band[i];
        }
    }
    for v in g[..EBAND[1]].iter_mut() {
        *v = band[0];
    }
    for v in g[EBAND[BANDS]..EBAND[BANDS + 1]].iter_mut() {
        *v = band[BANDS - 1];
    }
}

fn dct(input: &[f32; BANDS], out: &mut [f32]) {
    let k = (2.0f64 / 22.0).sqrt();
    for i in 0..BANDS {
        let mut sum = 0.0f32;
        for j in 0..BANDS {
            sum += input[j] * tables::DCT[j * BANDS + i];
        }
        out[i] = (sum as f64 * k) as f32;
    }
}

fn apply_window(x: &mut [f32; WINDOW]) {
    for i in 0..FRAME {
        x[i] *= tables::HALF_WINDOW[i];
        x[WINDOW - 1 - i] *= tables::HALF_WINDOW[i];
    }
}

fn forward(x: &[f32; WINDOW], out: &mut [Cpx; FREQ]) {
    let mut a = [Cpx::default(); WINDOW];
    for (c, &v) in a.iter_mut().zip(x) {
        c.r = v;
    }
    let mut y = [Cpx::default(); WINDOW];
    fft::fft(&a, &mut y);
    out.copy_from_slice(&y[..FREQ]);
}

fn inverse(x: &[Cpx; FREQ], out: &mut [f32; WINDOW]) {
    let mut a = [Cpx::default(); WINDOW];
    a[..FREQ].copy_from_slice(x);
    for i in FREQ..WINDOW {
        a[i] = Cpx {
            r: a[WINDOW - i].r,
            i: -a[WINDOW - i].i,
        };
    }
    let mut y = [Cpx::default(); WINDOW];
    fft::fft(&a, &mut y);
    // (an inverse by the forward transform: the output reversed)
    out[0] = WINDOW as f32 * y[0].r;
    for i in 1..WINDOW {
        out[i] = WINDOW as f32 * y[WINDOW - i].r;
    }
}

/// What one frame gave besides its audio.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameInfo {
    /// The probability of voice, 0..1 (0 when silent).
    pub vad: f32,
    /// Digital silence: the network not run, the frame passed as it is.
    pub silent: bool,
    /// The energy the frame lost (the rebuilt spectrum's against what came in), dB (≤ 0): deep between words,
    /// small while someone talks.
    pub reduction_db: f32,
}

/// One stream's state.
pub struct Denoise {
    model: &'static Model,
    kernel: Kernel,
    net: nnet::State,
    analysis_mem: [f32; FRAME],
    synthesis_mem: [f32; FRAME],
    pitch_buf: [f32; pitch::BUF],
    last_gain: f32,
    last_period: usize,
    mem_hp: [f32; 2],
    lastg: [f32; BANDS],
    delayed_x: [Cpx; FREQ],
    delayed_p: [Cpx; FREQ],
    delayed_ex: [f32; BANDS],
    delayed_ep: [f32; BANDS],
    delayed_exp: [f32; BANDS],
    /// (tests: the last frame's features and gains)
    #[cfg(test)]
    dbg: ([f32; FEATURES], [f32; BANDS]),
}

impl Default for Denoise {
    fn default() -> Self {
        Self::new()
    }
}

impl Denoise {
    pub fn new() -> Denoise {
        Denoise {
            model: model(),
            kernel: Kernel::best(),
            net: nnet::State::default(),
            analysis_mem: [0.0; FRAME],
            synthesis_mem: [0.0; FRAME],
            pitch_buf: [0.0; pitch::BUF],
            last_gain: 0.0,
            last_period: 0,
            mem_hp: [0.0; 2],
            lastg: [0.0; BANDS],
            delayed_x: [Cpx::default(); FREQ],
            delayed_p: [Cpx::default(); FREQ],
            delayed_ex: [0.0; BANDS],
            delayed_ep: [0.0; BANDS],
            delayed_exp: [0.0; BANDS],
            #[cfg(test)]
            dbg: ([0.0; FEATURES], [0.0; BANDS]),
        }
    }

    /// (benchmarks) without SIMD in the 8-bit sums.
    #[doc(hidden)]
    pub fn plain() -> Denoise {
        Denoise {
            kernel: Kernel::Plain,
            ..Denoise::new()
        }
    }

    /// Which code sums the 8-bit layers here.
    pub fn kernel(&self) -> &'static str {
        match self.kernel {
            Kernel::Plain => "plain",
            #[cfg(target_arch = "aarch64")]
            Kernel::Sdot => "NEON SDOT",
            #[cfg(target_arch = "x86_64")]
            Kernel::Avx2 => "AVX2",
        }
    }

    /// Back to the start (silence before).
    pub fn reset(&mut self) {
        let (m, k) = (self.model, self.kernel);
        *self = Denoise::new();
        (self.model, self.kernel) = (m, k);
    }

    fn analysis(&mut self, x: &mut [Cpx; FREQ], input: &[f32; FRAME]) -> [f32; BANDS] {
        let mut w = [0.0f32; WINDOW];
        w[..FRAME].copy_from_slice(&self.analysis_mem);
        w[FRAME..].copy_from_slice(input);
        self.analysis_mem.copy_from_slice(input);
        apply_window(&mut w);
        forward(&w, x);
        band_energy(x)
    }

    /// The frame's spectrum and its pitch-delayed copy, their band energies and correlation, and the features;
    /// true when there's no audio (the state left alone).
    #[allow(clippy::too_many_arguments)]
    fn features(
        &mut self,
        x: &mut [Cpx; FREQ],
        p: &mut [Cpx; FREQ],
        ex: &mut [f32; BANDS],
        ep: &mut [f32; BANDS],
        exp: &mut [f32; BANDS],
        f: &mut [f32; FEATURES],
        input: &[f32; FRAME],
    ) -> bool {
        use pitch::{BUF, FRAME as PF, MAX_PERIOD, MIN_PERIOD};
        *ex = self.analysis(x, input);
        self.pitch_buf.copy_within(FRAME.., 0);
        self.pitch_buf[BUF - FRAME..].copy_from_slice(input);
        let mut lp = [0.0f32; BUF >> 1];
        pitch::downsample(&self.pitch_buf, &mut lp, BUF);
        let mut index = pitch::search(&lp[MAX_PERIOD >> 1..], &lp, PF, MAX_PERIOD - 3 * MIN_PERIOD);
        index = MAX_PERIOD - index;
        let gain = pitch::remove_doubling(
            &lp,
            MAX_PERIOD,
            MIN_PERIOD,
            PF,
            &mut index,
            self.last_period,
            self.last_gain,
        );
        self.last_period = index;
        self.last_gain = gain;
        let mut pw = [0.0f32; WINDOW];
        pw.copy_from_slice(&self.pitch_buf[BUF - WINDOW - index..BUF - index]);
        apply_window(&mut pw);
        forward(&pw, p);
        *ep = band_energy(p);
        *exp = band_corr(x, p);
        for i in 0..BANDS {
            exp[i] = (exp[i] as f64 / (0.001 + (ex[i] * ep[i]) as f64).sqrt()) as f32;
        }
        dct(exp, &mut f[BANDS..2 * BANDS]);
        f[2 * BANDS] = (0.01 * (index as f64 - 300.0)) as f32;
        let mut ly = [0.0f32; BANDS];
        let (mut log_max, mut follow) = (-2.0f32, -2.0f32);
        let mut e = 0.0f32;
        for i in 0..BANDS {
            // (as the original: the comparisons with follow − 1.5 in double)
            let v = (1e-2 + ex[i] as f64).log10() as f32;
            let inner = if follow as f64 - 1.5 > v as f64 {
                follow as f64 - 1.5
            } else {
                v as f64
            };
            let lm = (log_max - 7.0) as f64;
            ly[i] = (if lm > inner { lm } else { inner }) as f32;
            log_max = if log_max > ly[i] { log_max } else { ly[i] };
            follow = (if follow as f64 - 1.5 > ly[i] as f64 {
                follow as f64 - 1.5
            } else {
                ly[i] as f64
            }) as f32;
            e += ex[i];
        }
        if (e as f64) < 0.04 {
            // (no audio: the state not disturbed)
            f.fill(0.0);
            return true;
        }
        dct(&ly, &mut f[..BANDS]);
        f[0] -= 12.0;
        f[1] -= 4.0;
        false
    }

    fn synthesis(&mut self, out: &mut [f32; FRAME], y: &[Cpx; FREQ]) {
        let mut x = [0.0f32; WINDOW];
        inverse(y, &mut x);
        apply_window(&mut x);
        for i in 0..FRAME {
            out[i] = x[i] + self.synthesis_mem[i];
        }
        self.synthesis_mem.copy_from_slice(&x[FRAME..]);
    }

    /// One frame (16-bit scale: full scale ±32768), `out` 20 ms behind `input`. `strength` 0..1: how much of the
    /// noise goes (1 all the network says; 0 the input as it is, delayed).
    pub fn process(&mut self, out: &mut [f32; FRAME], input: &[f32; FRAME], strength: f32) -> FrameInfo {
        const A_HP: [f32; 2] = [-1.99599, 0.99600];
        const B_HP: [f32; 2] = [-2.0, 1.0];
        let dry_mix = 1.0 - strength.clamp(0.0, 1.0);
        let mut x = [0.0f32; FRAME];
        for i in 0..FRAME {
            let xi = input[i];
            let yi = xi + self.mem_hp[0];
            self.mem_hp[0] = (self.mem_hp[1] as f64 + (B_HP[0] as f64 * xi as f64 - A_HP[0] as f64 * yi as f64)) as f32;
            self.mem_hp[1] = (B_HP[1] as f64 * xi as f64 - A_HP[1] as f64 * yi as f64) as f32;
            x[i] = yi;
        }
        let mut cx = [Cpx::default(); FREQ];
        let mut cp = [Cpx::default(); FREQ];
        let (mut ex, mut ep, mut exp) = ([0.0f32; BANDS], [0.0f32; BANDS], [0.0f32; BANDS]);
        let mut f = [0.0f32; FEATURES];
        let silent = self.features(&mut cx, &mut cp, &mut ex, &mut ep, &mut exp, &mut f, &x);
        let (mut vad, mut reduction_db) = (0.0, 0.0);
        if !silent {
            let dry = self.delayed_x;
            let mut g = [0.0f32; BANDS];
            vad = nnet::compute(self.model, &mut self.net, self.kernel, &f, &mut g);
            #[cfg(test)]
            {
                self.dbg = (f, g);
            }
            pitch_filter(
                &mut self.delayed_x,
                &self.delayed_p,
                &self.delayed_ex,
                &self.delayed_ep,
                &self.delayed_exp,
                &g,
            );
            for i in 0..BANDS {
                // (a decay of at most 0.6 a frame, an RT60 of 135 ms; and the threshold gain compensated for the
                // energy's change across the frame, so a transient doesn't leak noise)
                let held = 0.6f32 * self.lastg[i];
                g[i] = if g[i] > held { g[i] } else { held };
                let v = g[i] as f64 * (self.delayed_ex[i] as f64 + 1e-3) / (ex[i] as f64 + 1e-3);
                self.lastg[i] = (if 1.0 < v { 1.0 } else { v }) as f32;
            }
            let mut gf = [0.0f32; FREQ];
            interp_band_gain(&mut gf, &g);
            for (c, &gv) in self.delayed_x.iter_mut().zip(&gf) {
                c.r *= gv;
                c.i *= gv;
            }
            if dry_mix > 0.0 {
                let wet = 1.0 - dry_mix;
                for (c, d) in self.delayed_x.iter_mut().zip(&dry) {
                    c.r = wet * c.r + dry_mix * d.r;
                    c.i = wet * c.i + dry_mix * d.i;
                }
            }
            let e = |x: &[Cpx; FREQ]| x.iter().map(|c| (c.r * c.r + c.i * c.i) as f64).sum::<f64>();
            let (e_in, e_out) = (e(&dry), e(&self.delayed_x));
            if e_in > 1e-3 {
                reduction_db = (10.0 * ((e_out + 1e-12) / e_in).log10()).clamp(-60.0, 0.0) as f32;
            }
        }
        let y = self.delayed_x;
        self.synthesis(out, &y);
        self.delayed_x = cx;
        self.delayed_p = cp;
        self.delayed_ex = ex;
        self.delayed_ep = ep;
        self.delayed_exp = exp;
        FrameInfo {
            vad,
            silent,
            reduction_db,
        }
    }
}

fn pitch_filter(
    x: &mut [Cpx; FREQ],
    p: &[Cpx; FREQ],
    ex: &[f32; BANDS],
    ep: &[f32; BANDS],
    exp: &[f32; BANDS],
    g: &[f32; BANDS],
) {
    let mut r = [0.0f32; BANDS];
    for i in 0..BANDS {
        if exp[i] > g[i] {
            r[i] = 1.0;
        } else {
            let (e2, g2) = (exp[i] * exp[i], g[i] * g[i]);
            r[i] = ((e2 * (1.0 - g2)) as f64 / (0.001 + (g2 * (1.0 - e2)) as f64)) as f32;
        }
        let c = if 0.0 > r[i] { 0.0 } else { r[i] };
        r[i] = (if 1.0 < c { 1.0 } else { c }).sqrt();
        r[i] = (r[i] as f64 * (ex[i] as f64 / (1e-8 + ep[i] as f64)).sqrt()) as f32;
    }
    let mut rf = [0.0f32; FREQ];
    interp_band_gain(&mut rf, &r);
    for i in 0..FREQ {
        x[i].r += rf[i] * p[i].r;
        x[i].i += rf[i] * p[i].i;
    }
    let new_e = band_energy(x);
    let mut norm = [0.0f32; BANDS];
    for i in 0..BANDS {
        norm[i] = (ex[i] as f64 / (1e-8 + new_e[i] as f64)).sqrt() as f32;
    }
    let mut nf = [0.0f32; FREQ];
    interp_band_gain(&mut nf, &norm);
    for i in 0..FREQ {
        x[i].r *= nf[i];
        x[i].i *= nf[i];
    }
}

#[cfg(test)]
mod tests;
