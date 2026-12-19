//! JTTY's audio: WSJT-X 3.3.0-beta13's gen_jttywave, which is gen_ft8wave_samples (lib/ft8/gen_ft8wave.f90) over
//! lib/waveform_kernels.f90's render_gfsk, as it renders a real waveform with a sample stride of 1: the constant
//! BT 2 pulse's phase steps from Gaussian-tail polynomials (prepare_narrow_steps), the edge symbols repeated, the
//! phase integrated in double precision (integrate_phase) and its sine taken by a minimax polynomial (emit_real),
//! then an eighth of a symbol's raised-cosine ramp at either end (ramp_real). Operation for operation, in the same
//! precisions, so the samples are WSJT-X's.

// (the coefficients as WSJT-X writes them, each read to the nearest f32 as gfortran reads it)
#![allow(clippy::excessive_precision)]

use std::f32::consts::{PI as PI32, TAU as TWOPI32};
use std::f64::consts::TAU as TWOPI64;

const BLOCK_SIZE: usize = 256;

/// Degree-7 near-minimax fits to H(s) = 0.5·erfc(2π·sqrt(2/ln 2)·s), six equal regions over [0, 0.4].
const GAUSSIAN_TAIL: [[f32; 8]; 6] = [
    [
        5.0000001060e-01,
        -4.0143699492e-01,
        2.7879711670e-05,
        6.7525139834e-02,
        8.4390282254e-04,
        -1.2019631203e-02,
        1.8832168991e-03,
        3.2416026847e-04,
    ],
    [
        1.5714766810e-01,
        -2.4196063061e-01,
        1.2248410863e-01,
        -4.0768555284e-04,
        -2.0931988665e-02,
        4.9998295295e-03,
        1.3055976697e-03,
        -5.5327145377e-04,
    ],
    [
        2.2083633794e-02,
        -5.2982998986e-02,
        5.3648991606e-02,
        -2.7283679391e-02,
        4.7874692750e-03,
        2.1822789881e-03,
        -1.4261730032e-03,
        2.5957854055e-04,
    ],
    [
        1.2691003031e-03,
        -4.2149261689e-03,
        6.4025699484e-03,
        -5.7789798419e-03,
        3.3382097089e-03,
        -1.2173568110e-03,
        2.5020123015e-04,
        -2.0330375958e-05,
    ],
    [
        2.8487585466e-05,
        -1.2180120633e-04,
        2.4641871082e-04,
        -3.1031749180e-04,
        2.6601979334e-04,
        -1.5570536506e-04,
        5.6917427841e-05,
        -9.7759014033e-06,
    ],
    [
        2.4364111365e-07,
        -1.2782691538e-06,
        3.2216653813e-06,
        -5.1118894247e-06,
        5.5147612333e-06,
        -3.9805748439e-06,
        1.7311866883e-06,
        -3.3974367042e-07,
    ],
];

/// render_gfsk's BT 2 region scale (BT 8's is 60).
const REGION_SCALE: i32 = 15;

/// prepare_narrow_steps (carrier 0, scale 1): the phase steps of samples `first`+1..=`first`+n of a symbol.
#[allow(clippy::too_many_arguments)]
fn narrow_steps(first: i32, n: usize, nsps: i32, next: i32, current: i32, previous: i32, peak: f64, steps: &mut [f64]) {
    let inverse_nsps = 1.0 / nsps as f64;
    let inverse_nsps32 = 1.0f32 / nsps as f32;
    let cutoff = 6.0 / REGION_SCALE as f64;
    let center = current as f64;
    let n = n as i32;
    let mut i = 1;
    while i <= n {
        let position = first + i;
        let last;
        if (position as f64) > cutoff * nsps as f64 && (position as f64) < (1.0 - cutoff) * nsps as f64 {
            last = n.min(i.max(((1.0 - cutoff) * nsps as f64).ceil() as i32 - 1 - first));
            for s in &mut steps[(i - 1) as usize..last as usize] {
                *s = (peak * center + 0.0) * 1.0;
            }
        } else {
            let (region, origin, direction, difference);
            if position as f64 >= (1.0 - cutoff) * nsps as f64 {
                region = 5.min(0.max(((nsps - position) as f64 * inverse_nsps * REGION_SCALE as f64) as i32));
                last = n.min(i.max((nsps as f64 * (1.0 - region as f64 / REGION_SCALE as f64)).floor() as i32 - first));
                origin = nsps - first;
                direction = -1;
                difference = next as f64 - center;
            } else {
                region = 5.min(0.max((position as f64 * inverse_nsps * REGION_SCALE as f64) as i32));
                last =
                    n.min(i.max((nsps as f64 * (region + 1) as f64 / REGION_SCALE as f64).ceil() as i32 - 1 - first));
                origin = first;
                direction = 1;
                difference = previous as f64 - center;
            }
            let c = &GAUSSIAN_TAIL[region as usize];
            for j in i..=last {
                // The falling distance formed as an integer before rounding to float, as the reference does.
                let u = (origin + direction * j) as f32 * inverse_nsps32 * REGION_SCALE as f32 - region as f32;
                let tail = 0.0f32
                    .max(c[0] + u * (c[1] + u * (c[2] + u * (c[3] + u * (c[4] + u * (c[5] + u * (c[6] + u * c[7])))))));
                steps[(j - 1) as usize] = (peak * (center + difference * tail as f64) + 0.0) * 1.0;
            }
        }
        i = last + 1;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Wrap {
    General,
    Bounded,
    Positive,
}

/// integrate_phase: each sample's phase before its step, the running phase carried in `phi`.
fn integrate(phases: &mut [f64], phi: &mut f64, wrap: Wrap) {
    for p in phases {
        let increment = *p;
        *p = *phi;
        match wrap {
            Wrap::Positive => {
                *phi += increment;
                if *phi >= TWOPI64 {
                    *phi -= TWOPI64;
                }
            }
            Wrap::Bounded => {
                let s = *phi + increment;
                *phi = if s >= TWOPI64 {
                    s - TWOPI64
                } else if s <= -TWOPI64 {
                    s + TWOPI64
                } else {
                    s
                };
            }
            Wrap::General => *phi = (*phi + increment) % TWOPI64,
        }
    }
}

/// emit_real: the odd degree-9 minimax sine on [-π/2, π/2], the phase folded into it.
fn minimax_sine(phase: f64) -> f32 {
    const INVERSE_PI: f32 = 1.0 / PI32;
    const TAU_LO: f32 = -1.748455600074495e-7;
    const C1: f32 = -1.66666567325592041e-01;
    const C2: f32 = 8.33301711827516556e-03;
    const C3: f32 = -1.98066147277131677e-04;
    const C4: f32 = 2.60005481322878040e-06;
    let mut x = phase as f32;
    let cycle = (1.min((x.abs() * INVERSE_PI) as i32) as f32).copysign(x);
    x = (x - cycle * TWOPI32) - cycle * TAU_LO;
    x = x.abs().min(PI32 - x.abs()).copysign(x);
    let x2 = x * x;
    x + (x * x2) * (C1 + x2 * (C2 + x2 * (C3 + x2 * C4)))
}

/// gen_jttywave made as it's pulled: the same blocks, in the same order, the phase carried from one to the next, so
/// its samples are [`gen_wave`]'s however they are asked for.
#[derive(Clone, Debug)]
pub struct Renderer {
    tones: Vec<u8>,
    nsps: usize,
    nwave: usize,
    carrier: f64,
    peak: f64,
    wrap: Wrap,
    phi: f64,
    /// The next sample (0-based), and the block it's in: rendered, and how far into it.
    first: usize,
    block: Vec<f32>,
    used: usize,
    nramp: usize,
}

impl Renderer {
    /// `tones` as 4-GFSK of `nsps` samples a symbol at `fsample`, tone 0 at `f0`, BT 2, modulation index 1.
    pub fn new(tones: &[u8], nsps: usize, f0: f32, fsample: f32) -> Renderer {
        let nwave = tones.len() * nsps;
        let carrier = (8.0 * 1.0f64.atan()) * f0 as f64 / fsample as f64;
        // render_gfsk with hmod 1, source offset nsps, the edges repeated, no table output.
        let pulse_bound = (TWOPI32 * 1.0 / nsps as f32).abs();
        let max_tone = tones.iter().map(|&t| t as f64).fold(0.0, f64::max);
        let bound = carrier.abs() + 3.0 * pulse_bound as f64 * max_tone;
        let mut wrap = Wrap::General;
        if bound <= 0.5 * TWOPI64 {
            wrap = Wrap::Bounded;
        }
        if wrap == Wrap::Bounded && carrier >= 0.0 {
            wrap = Wrap::Positive; // tones are never negative, the constant pulse is positive
        }
        Renderer {
            tones: tones.to_vec(),
            nsps,
            nwave,
            carrier,
            peak: TWOPI64 * 1.0 / nsps as f64,
            wrap,
            phi: 0.0,
            first: 0,
            block: Vec::with_capacity(BLOCK_SIZE),
            used: 0,
            nramp: (nsps as f32 / 8.0).round() as usize,
        }
    }

    /// The samples in all.
    pub fn len(&self) -> usize {
        self.nwave
    }

    pub fn is_empty(&self) -> bool {
        self.nwave == 0
    }

    /// The samples still to come.
    pub fn remaining(&self) -> usize {
        self.nwave - self.first + (self.block.len() - self.used)
    }

    /// render_gfsk's next block (from sample `first`), its ramps applied as ramp_real would.
    fn next_block(&mut self) {
        let (nsps, nwave) = (self.nsps, self.nwave);
        let nsym = self.tones.len() as i64;
        let tone = |k: i64| self.tones[(k - 1) as usize] as i32; // Fortran's tones(k)
        let raw = nsps + self.first;
        let q = (raw / nsps) as i64;
        let r = raw % nsps;
        let n = BLOCK_SIZE.min(nsps - r).min(nwave - self.first);
        let mut t0 = if (2..=nsym + 1).contains(&q) { tone(q - 1) } else { 0 };
        let mut t1 = if (1..=nsym).contains(&q) { tone(q) } else { 0 };
        let mut t2 = if (0..nsym).contains(&q) { tone(q + 1) } else { 0 };
        if q == 0 {
            t1 = tone(1);
        }
        if q == 1 {
            t0 = tone(1);
        }
        if q == nsym {
            t2 = tone(nsym);
        }
        if q == nsym + 1 {
            t1 = tone(nsym);
        }
        if q == nsym + 2 {
            t0 = tone(nsym);
        }
        let mut phases = [0f64; BLOCK_SIZE];
        let p = &mut phases[..n];
        narrow_steps(r as i32, n, nsps as i32, t2, t1, t0, self.peak, p);
        for s in p.iter_mut() {
            *s += self.carrier;
        }
        integrate(p, &mut self.phi, self.wrap);
        self.block.clear();
        self.block.extend(p.iter().map(|&ph| minimax_sine(ph)));
        // ramp_real over the waveform's first and last nramp samples
        let nramp = self.nramp;
        if nramp > 0 {
            let den = (2 * nramp) as f32;
            for (k, w) in self.block.iter_mut().enumerate() {
                let i = self.first + k;
                if i < nramp {
                    *w *= (1.0 - (TWOPI32 * i as f32 / den).cos()) / 2.0;
                }
                if i >= nwave - nramp {
                    let j = i - (nwave - nramp);
                    *w *= (1.0 + (TWOPI32 * j as f32 / den).cos()) / 2.0;
                }
            }
        }
        self.first += n;
        self.used = 0;
    }

    /// Up to `out.len()` of the next samples; fewer: the waveform has ended.
    pub fn fill(&mut self, out: &mut [f32]) -> usize {
        let mut n = 0;
        while n < out.len() {
            if self.used == self.block.len() {
                if self.first >= self.nwave {
                    break;
                }
                self.next_block();
            }
            let k = (self.block.len() - self.used).min(out.len() - n);
            out[n..n + k].copy_from_slice(&self.block[self.used..self.used + k]);
            self.used += k;
            n += k;
        }
        n
    }
}

/// gen_jttywave (gen_ft8wave_samples, a real waveform, stride 1): `tones` as 4-GFSK of `nsps` samples a symbol at
/// `fsample`, tone 0 at `f0`, BT 2, modulation index 1, ramped an eighth of a symbol at either end.
pub fn gen_wave(tones: &[u8], nsps: usize, f0: f32, fsample: f32) -> Vec<f32> {
    let mut r = Renderer::new(tones, nsps, f0, fsample);
    let mut wave = vec![0f32; r.len()];
    let n = r.fill(&mut wave);
    debug_assert_eq!(n, wave.len());
    wave
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sine_is_a_sine() {
        for k in 0..10000 {
            let ph = TWOPI64 * k as f64 / 10000.0;
            assert!((minimax_sine(ph) - ph.sin() as f32).abs() < 2e-6, "{ph}");
        }
    }

    #[test]
    fn a_steady_tone_is_at_its_frequency() {
        // tone 1 throughout at 12 kHz: f0 + 31.25 Hz; the zero crossings away from the ramps say so
        let w = gen_wave(&[1; 40], 384, 1000.0, 12000.0);
        let mid = &w[384 * 5..384 * 35];
        let crossings = mid.windows(2).filter(|p| p[0] < 0.0 && p[1] >= 0.0).count() as f64;
        let hz = crossings / (mid.len() as f64 / 12000.0);
        assert!((hz - 1031.25).abs() < 2.0, "{hz}");
        assert!(w.iter().all(|v| v.abs() <= 1.0) && w[0] == 0.0);
    }

    #[test]
    fn pulled_in_any_sizes_it_is_the_same_waveform() {
        let tones: Vec<u8> = (0..118).map(|i| ((i * 7 + i / 3) % 4) as u8).collect();
        let whole = gen_wave(&tones, 1536, 1234.5, 48000.0);
        let mut r = Renderer::new(&tones, 1536, 1234.5, 48000.0);
        let mut got = Vec::new();
        let sizes = [1usize, 7, 255, 256, 257, 1000, 4096, 3];
        let mut k = 0;
        loop {
            let mut buf = vec![0f32; sizes[k % sizes.len()]];
            let n = r.fill(&mut buf);
            got.extend_from_slice(&buf[..n]);
            assert_eq!(r.remaining(), whole.len() - got.len());
            if n < buf.len() {
                break;
            }
            k += 1;
        }
        assert_eq!(got, whole);
    }
}
