//! Two made-up radios on one clock, for the tests: stations reaching each antenna through its own smooth response
//! across frequency, each radio's own noise, B's samples a known whole-and-fractional number of samples behind A's
//! (its tick count K ahead), an LO phase and a gain between them. The signals are made in the frequency domain over
//! 2^20 samples (21.8 s at 48 kS/s), so the delay is exact (the signals are periodic: a run longer than that goes
//! round).

use super::{Diversity, Out};
use num_complex::{Complex32 as C32, Complex64 as C64};
use rustfft::FftPlanner;
use std::f64::consts::TAU;

pub const FS: f64 = 48_000.0;
pub const TPS: f64 = 1600.0;

/// xorshift64* and Box-Muller: deterministic noise.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// Uniform in (0, 1).
    pub fn uniform(&mut self) -> f64 {
        ((self.u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    /// Complex Gaussian with E|z|² = p.
    pub fn cgauss(&mut self, p: f64) -> C64 {
        let r = (-self.uniform().ln() * p).sqrt();
        C64::from_polar(r, TAU * self.uniform())
    }
}

/// An antenna's response to a station across its band: x is the frequency from the station's centre over half its
/// width (−1..1). A gain, a phase (the station's direction), a tilt (dB edge to edge), a bend (radians at the edges,
/// even: it adds no delay) and a ripple.
#[derive(Clone, Copy, Debug)]
pub struct Resp {
    pub gain: f64,
    pub phase: f64,
    pub tilt_db: f64,
    pub bend: f64,
    pub ripple: f64,
}

impl Resp {
    pub fn flat(gain: f64, phase: f64) -> Resp {
        Resp { gain, phase, tilt_db: 0.0, bend: 0.0, ripple: 0.0 }
    }
    pub fn at(&self, x: f64) -> C64 {
        let g = self.gain * 10f64.powf(self.tilt_db * x / 40.0) * (1.0 + self.ripple * (2.7 * x).cos());
        C64::from_polar(g, self.phase + self.bend * x * x + self.ripple * (2.1 * x + 0.4).sin())
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// Band-limited noise (an SSB station, an interferer, band noise): `width` wide, soft edges.
    Noise,
    /// A carrier of power `power`.
    Carrier,
    /// AM: a carrier of power `power`, sidebands from audio over `lo`..`hi` Hz at an rms modulation `depth`.
    Am { lo: f64, hi: f64, depth: f64 },
}

#[derive(Clone, Copy, Debug)]
pub struct Station {
    pub kind: Kind,
    /// Its centre, Hz from the slice's centre.
    pub f0: f64,
    pub width: f64,
    pub power: f64,
    pub ha: Resp,
    pub hb: Resp,
}

impl Station {
    pub fn noise(f0: f64, width: f64, power: f64, ha: Resp, hb: Resp) -> Station {
        Station { kind: Kind::Noise, f0, width, power, ha, hb }
    }
    pub fn am(f0: f64, power: f64, ha: Resp, hb: Resp) -> Station {
        Station { kind: Kind::Am { lo: 150.0, hi: 4500.0, depth: 0.3 }, f0, width: 9000.0, power, ha, hb }
    }
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub stations: Vec<Station>,
    /// Each radio's own noise (power over the whole slice).
    pub noise_a: f64,
    pub noise_b: f64,
    /// B's samples behind A's (samples, any fraction).
    pub delta: f64,
    /// B's LO phase against A's (rad) and its gain.
    pub lo_phase: f64,
    pub gain_b: f64,
    /// B's mixer off A's (Hz): not one clock.
    pub f_off: f64,
    pub seed: u64,
    pub log2n: u32,
}

impl Default for Spec {
    fn default() -> Spec {
        Spec {
            stations: Vec::new(),
            noise_a: 1e-7,
            noise_b: 1e-7,
            delta: 37.3127,
            lo_phase: 2.0,
            gain_b: 0.7,
            f_off: 0.0,
            seed: 1,
            log2n: 20,
        }
    }
}

/// The usual band: a strong local AM station (both antennas, groundwave) at −15 kHz, two SSB-like stations and a
/// carrier from other directions, and each radio's noise. The antennas' responses differ in gain across each station, not in
/// group delay (a phase bend across a station, weighed unevenly, is a delay of its own, which K would rightly take up).
pub fn usual() -> Spec {
    Spec {
        stations: vec![
            Station::am(-15_000.0, 1e-2, Resp::flat(1.0, 0.0), Resp { tilt_db: 1.0, ..Resp::flat(0.8, 1.3) }),
            Station::noise(
                4_000.0,
                2_700.0,
                1e-4,
                Resp { tilt_db: 2.0, ..Resp::flat(1.0, 0.0) },
                Resp { tilt_db: -1.0, ..Resp::flat(0.6, -2.1) },
            ),
            Station::noise(
                12_000.0,
                2_400.0,
                3e-5,
                Resp::flat(0.5, 0.0),
                Resp { tilt_db: -2.0, ..Resp::flat(1.1, 0.7) },
            ),
            Station {
                kind: Kind::Carrier,
                f0: 8_000.0,
                width: 0.0,
                power: 1e-5,
                ha: Resp::flat(1.0, 0.0),
                hb: Resp::flat(0.4, 0.9),
            },
        ],
        ..Spec::default()
    }
}

pub struct Rig {
    pub n: usize,
    /// Each radio's samples (signal + noise), and the parts.
    pub a: Vec<C32>,
    pub b: Vec<C32>,
    pub a_sig: Vec<C32>,
    pub b_sig: Vec<C32>,
    pub a_noise: Vec<C32>,
    pub b_noise: Vec<C32>,
    /// B's signal as it would be on A's sample instants (no delay): what B′ should be, less B's noise.
    pub b_lined: Vec<C32>,
    /// The true K (ticks), A's first tick and B's.
    pub k: f64,
    pub a0: u64,
    pub b0: u64,
    pub spec: Spec,
}

pub const A0: u64 = 1_000_000_007;
pub const K_BIG: f64 = 9_876_543_210.0;

impl Rig {
    pub fn new(spec: Spec) -> Rig {
        let n = 1usize << spec.log2n;
        let mut rng = Rng::new(spec.seed);
        let mut sa = vec![C64::new(0.0, 0.0); n];
        let mut sb = vec![C64::new(0.0, 0.0); n];
        let df = FS / n as f64;
        let nf = n as f64;
        let bin = |f: f64| (f / df).round() as i64;
        let idx = |k: i64| k.rem_euclid(n as i64) as usize;
        for st in &spec.stations {
            let half = st.width / 2.0;
            match st.kind {
                Kind::Noise => {
                    let (k0, k1) = (bin(st.f0 - half * 1.1), bin(st.f0 + half * 1.1));
                    // the shape: flat, raised-cosine edges over 10 % either side
                    let shape = |f: f64| {
                        let x = ((f - st.f0).abs() - half * 0.9) / (half * 0.2);
                        if x <= 0.0 {
                            1.0
                        } else if x >= 1.0 {
                            0.0
                        } else {
                            0.5 + 0.5 * (std::f64::consts::PI * x).cos()
                        }
                    };
                    let m: f64 = (k0..=k1).map(|k| shape(k as f64 * df).powi(2)).sum();
                    for k in k0..=k1 {
                        let f = k as f64 * df;
                        let s = rng.cgauss(st.power * nf * nf / m) * shape(f);
                        let x = ((f - st.f0) / half).clamp(-1.0, 1.0);
                        sa[idx(k)] += s * st.ha.at(x);
                        sb[idx(k)] += s * st.hb.at(x);
                    }
                }
                Kind::Carrier | Kind::Am { .. } => {
                    let k = bin(st.f0);
                    let c = C64::from_polar(st.power.sqrt() * nf, TAU * rng.uniform());
                    sa[idx(k)] += c * st.ha.at(0.0);
                    sb[idx(k)] += c * st.hb.at(0.0);
                    if let Kind::Am { lo, hi, depth } = st.kind {
                        // the audio, real: M(−f) = conj M(f); sidebands C·M either side of the carrier
                        let (a0, a1) = (bin(lo).max(1), bin(hi));
                        let m = (a1 - a0 + 1) as f64 * 2.0;
                        for ka in a0..=a1 {
                            let mf = rng.cgauss(depth * depth / m);
                            for (kk, v) in [(k + ka, mf), (k - ka, mf.conj())] {
                                let s = c * v;
                                let x = ((kk as f64 * df - st.f0) / half).clamp(-1.0, 1.0);
                                sa[idx(kk)] += s * st.ha.at(x);
                                sb[idx(kk)] += s * st.hb.at(x);
                            }
                        }
                    }
                }
            }
        }
        let g = C64::from_polar(spec.gain_b, spec.lo_phase);
        let mut pl = FftPlanner::<f64>::new();
        let inv = pl.plan_fft_inverse(n);
        let to_time = |mut v: Vec<C64>| -> Vec<C64> {
            inv.process(&mut v);
            v.iter_mut().for_each(|x| *x /= nf);
            v
        };
        let freq = |k: usize| if k < n / 2 { k as f64 * df } else { (k as f64 - nf) * df };
        let lined: Vec<C64> = sb.iter().map(|x| x * g).collect();
        let delayed: Vec<C64> =
            lined.iter().enumerate().map(|(k, x)| x * C64::from_polar(1.0, -TAU * freq(k) * spec.delta / FS)).collect();
        let a_sig = to_time(sa);
        let b_lined = to_time(lined);
        let mut b_sig = to_time(delayed);
        if spec.f_off != 0.0 {
            for (j, x) in b_sig.iter_mut().enumerate() {
                *x *= C64::from_polar(1.0, TAU * (spec.f_off * j as f64 / FS).fract());
            }
        }
        let f32s = |v: &[C64]| -> Vec<C32> { v.iter().map(|x| C32::new(x.re as f32, x.im as f32)).collect() };
        let a_noise: Vec<C32> = (0..n)
            .map(|_| {
                let z = rng.cgauss(spec.noise_a);
                C32::new(z.re as f32, z.im as f32)
            })
            .collect();
        let b_noise: Vec<C32> = (0..n)
            .map(|_| {
                let z = rng.cgauss(spec.noise_b);
                C32::new(z.re as f32, z.im as f32)
            })
            .collect();
        let a_sig = f32s(&a_sig);
        let b_sig = f32s(&b_sig);
        let a = a_sig.iter().zip(&a_noise).map(|(s, z)| s + z).collect();
        let b = b_sig.iter().zip(&b_noise).map(|(s, z)| s + z).collect();
        // K's fraction is the delay's: B0 = A0 + K − 1600 δ, a whole tick
        let k = K_BIG + (TPS * spec.delta).rem_euclid(1.0);
        let b0 = (A0 as f64 + K_BIG - (TPS * spec.delta).floor()) as u64;
        Rig { n, a, b, a_sig, b_sig, a_noise, b_noise, b_lined: f32s(&b_lined), k, a0: A0, b0, spec }
    }

    /// The radios' samples made again with the signals faded: `env_a(t)` and `env_b(t)` (amplitude, t in seconds of
    /// A's time; B's is its own sample's instant).
    pub fn fade(&mut self, env_a: &dyn Fn(f64) -> f64, env_b: &dyn Fn(f64) -> f64) {
        let d = self.spec.delta;
        for i in 0..self.n {
            self.a[i] = self.a_sig[i] * env_a(i as f64 / FS) as f32 + self.a_noise[i];
            self.b[i] = self.b_sig[i] * env_b((i as f64 - d) / FS) as f32 + self.b_noise[i];
        }
    }
}

/// Feeds a rig's two streams into a `Diversity` block by block, B's arriving about as A's do.
pub struct Feeder {
    /// A's next sample and B's.
    pub i: usize,
    pub j: usize,
    pub blk: usize,
    /// How far behind A's B's samples come (samples).
    pub b_lag: f64,
    /// B's samples not sent at all from `skip.0` for `skip.1` samples (a gap).
    pub skip: Option<(usize, usize)>,
    /// B stops coming from this sample on.
    pub b_stop: Option<usize>,
    /// B's tick count jumps by this from sample `.0` on (a counter restart).
    pub b_jump: Option<(usize, i64)>,
    /// B's phase jumps by this (rad) from sample `.0` on (a retune).
    pub b_phase: Option<(usize, f64)>,
    /// A's phase now (rad): a radio's gain stage moving it.
    pub a_rot: f64,
}

impl Feeder {
    pub fn new() -> Feeder {
        Feeder { i: 0, j: 0, blk: 1024, b_lag: 0.0, skip: None, b_stop: None, b_jump: None, b_phase: None, a_rot: 0.0 }
    }

    pub fn tick_b(&self, rig: &Rig, j: usize) -> u64 {
        let jump = self.b_jump.filter(|x| j >= x.0).map_or(0, |x| x.1);
        (rig.b0 as i64 + (j as f64 * TPS) as i64 + jump) as u64
    }

    /// One block of A, and B's samples up to the same instant.
    pub fn step(&mut self, rig: &Rig, d: &mut Diversity, muted: bool) -> Out {
        let n = rig.n;
        let upto = ((self.i + self.blk) as f64 + rig.spec.delta - self.b_lag).floor().max(0.0) as usize;
        while self.j < upto {
            let mut end = (self.j + 512).min(upto);
            if let Some((s, len)) = self.skip {
                if self.j >= s && self.j < s + len {
                    self.j = (s + len).min(upto);
                    continue;
                }
                if self.j < s {
                    end = end.min(s);
                }
            }
            if let Some((s, _)) = self.b_jump
                && self.j < s
            {
                end = end.min(s);
            }
            if let Some((s, _)) = self.b_phase
                && self.j < s
            {
                end = end.min(s);
            }
            if self.b_stop.is_some_and(|s| self.j >= s) {
                self.j = upto;
                break;
            }
            let rot =
                self.b_phase.filter(|x| self.j >= x.0).map_or(C32::new(1.0, 0.0), |x| C32::from_polar(1.0, x.1 as f32));
            let iq: Vec<C32> = (self.j..end).map(|j| rig.b[j % n] * rot).collect();
            d.push_b(self.tick_b(rig, self.j), &iq);
            self.j = end;
        }
        let rot_a = C32::from_polar(1.0, self.a_rot as f32);
        let iq: Vec<C32> = (self.i..self.i + self.blk).map(|i| rig.a[i % n] * rot_a).collect();
        let tick = rig.a0 + (self.i as f64 * TPS) as u64;
        self.i += self.blk;
        d.process_a(tick, &iq, muted)
    }

    /// `secs` of blocks; `each` sees every block out (and the A sample its first output stands for).
    pub fn run(&mut self, rig: &Rig, d: &mut Diversity, secs: f64, mut each: impl FnMut(&mut Diversity, &Out, i64)) {
        let blocks = (secs * FS / self.blk as f64).round() as usize;
        for _ in 0..blocks {
            let first = self.i as i64 - d.delay() as i64;
            let o = self.step(rig, d, false);
            each(d, &o, first);
        }
    }
}

/// A Diversity for the rig, its coarse K `err_s` off the truth.
pub fn diversity(rig: &Rig, err_s: f64) -> Diversity {
    let mut d = Diversity::new(FS, TPS);
    d.set_coarse(rig.k + err_s * FS * TPS);
    d
}

/// Power in the band `lo`..`hi` (Hz) of a stretch of samples: Hann-windowed 4096-point frames, half overlapping,
/// scaled so white noise of power p over the slice gives p times the band's share.
pub fn band_power(x: &[C32], lo: f64, hi: f64) -> f64 {
    let n = 4096;
    let fft = FftPlanner::<f64>::new().plan_fft_forward(n);
    let w: Vec<f64> = (0..n).map(|i| 0.5 - 0.5 * (TAU * (i as f64 + 0.5) / n as f64).cos()).collect();
    let w2: f64 = w.iter().map(|x| x * x).sum();
    let (k0, k1) = ((lo / FS * n as f64).round() as i64, (hi / FS * n as f64).round() as i64);
    let (mut acc, mut frames) = (0.0, 0);
    let mut s = 0;
    while s + n <= x.len() {
        let mut v: Vec<C64> = (0..n).map(|i| C64::new(x[s + i].re as f64, x[s + i].im as f64) * w[i]).collect();
        fft.process(&mut v);
        for k in k0..=k1 {
            acc += v[k.rem_euclid(n as i64) as usize].norm_sqr();
        }
        frames += 1;
        s += n / 2;
    }
    acc / (frames.max(1) as f64 * n as f64 * w2)
}
