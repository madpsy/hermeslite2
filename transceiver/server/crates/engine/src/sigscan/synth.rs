//! Test signals with known answers, for the scan's tests and its accuracy run (`examples/sigscan_eval.rs`): speech
//! (a source-filter model: a pitch pulse train through moving formants, in syllables, words and phrases, with
//! fricatives), single sideband from any audio through a transmit filter of a given low and high cut, AM, carriers,
//! CW, RTTY, an FT8-like crowd and OFDM, in noise.

use num_complex::Complex32;
use rustfft::FftPlanner;
use std::f64::consts::TAU;

/// A small deterministic generator (xorshift64*).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// 0..1
    pub fn f(&mut self) -> f64 {
        (self.u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.f()
    }
    pub fn gauss(&mut self) -> f64 {
        let (u, v) = (self.f().max(1e-300), self.f());
        (-2.0 * u.ln()).sqrt() * (TAU * v).cos()
    }
}

/// A two-pole resonator at `f` Hz, `bw` Hz wide.
struct Reson {
    a1: f64,
    a2: f64,
    g: f64,
    y1: f64,
    y2: f64,
}

impl Reson {
    fn new() -> Reson {
        Reson { a1: 0.0, a2: 0.0, g: 0.0, y1: 0.0, y2: 0.0 }
    }
    fn set(&mut self, f: f64, bw: f64, rate: f64) {
        let r = (-std::f64::consts::PI * bw / rate).exp();
        self.a1 = 2.0 * r * (TAU * f / rate).cos();
        self.a2 = -r * r;
        // (unity at DC: in cascade, as a vocal tract's formants are, the spectrum falls above each)
        self.g = 1.0 - self.a1 - self.a2;
    }
    fn run(&mut self, x: f64) -> f64 {
        let y = self.g * x + self.a1 * self.y1 + self.a2 * self.y2;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

const VOWELS: [[f64; 3]; 8] = [
    [730.0, 1090.0, 2440.0],
    [270.0, 2290.0, 3010.0],
    [300.0, 870.0, 2240.0],
    [530.0, 1840.0, 2480.0],
    [570.0, 840.0, 2410.0],
    [660.0, 1720.0, 2410.0],
    [490.0, 1350.0, 1690.0],
    [440.0, 1020.0, 2240.0],
];

/// `secs` of speech at `rate`, unit RMS while talking. `female`: a higher pitch.
pub fn speech(secs: f64, rate: f64, female: bool, seed: u64) -> Vec<f32> {
    let n = (secs * rate) as usize;
    let mut rng = Rng::new(seed);
    let mut out = vec![0f32; n];
    let base = if female { 205.0 } else { 115.0 };
    let mut rs = [Reson::new(), Reson::new(), Reson::new()];
    let mut tilt = (0.0, 0.0);
    let mut prev = 0.0;
    let mut i = 0usize;
    let mut words_left = 0usize;
    while i < n {
        if words_left == 0 {
            // (a phrase: a pause, then 3 to 7 words)
            i += (rng.range(0.35, 0.9) * rate) as usize;
            words_left = 3 + (rng.u64() % 5) as usize;
            continue;
        }
        words_left -= 1;
        let syl = 1 + (rng.u64() % 4) as usize;
        for _ in 0..syl {
            let dur = (rng.range(0.12, 0.3) * rate) as usize;
            let v = VOWELS[(rng.u64() % VOWELS.len() as u64) as usize];
            let v2 = VOWELS[(rng.u64() % VOWELS.len() as u64) as usize];
            let p0 = base * rng.range(0.85, 1.2);
            let p1 = p0 * rng.range(0.85, 1.15);
            let amp = rng.range(0.5, 1.0);
            let mut phase = 0.0;
            for k in 0..dur {
                if i >= n {
                    break;
                }
                let t = k as f64 / dur as f64;
                // (formants glide toward the next vowel; the envelope rises and falls)
                for (j, r) in rs.iter_mut().enumerate() {
                    if k % 32 == 0 {
                        r.set(v[j] + (v2[j] - v[j]) * t * 0.5, 70.0 + 30.0 * j as f64, rate);
                    }
                }
                let env = (std::f64::consts::PI * t).sin().powf(0.6) * amp;
                let f0 = p0 + (p1 - p0) * t;
                phase += f0 / rate;
                let pulse = if phase >= 1.0 {
                    phase -= 1.0;
                    1.0
                } else {
                    0.0
                };
                // (a glottal pulse's tilt: two one-pole low-passes)
                tilt.0 = 0.9 * tilt.0 + pulse;
                tilt.1 = 0.6 * tilt.1 + tilt.0;
                let src = tilt.1 + 0.02 * rng.gauss();
                let y: f64 = rs.iter_mut().fold(src, |x, r| r.run(x));
                // (radiation: a first difference)
                out[i] = ((y - prev) * env) as f32;
                prev = y;
                i += 1;
            }
            // (a closure or a fricative between syllables)
            let gap = (rng.range(0.03, 0.12) * rate) as usize;
            let fric = rng.f() < 0.35;
            let mut hp = 0.0;
            for k in 0..gap {
                if i >= n {
                    break;
                }
                if fric {
                    let w = rng.gauss();
                    let y = w - hp;
                    hp = w;
                    out[i] = (0.25 * y * (std::f64::consts::PI * k as f64 / gap as f64).sin()) as f32;
                }
                i += 1;
            }
        }
        i += (rng.range(0.06, 0.22) * rate) as usize;
    }
    normalise_talking(&mut out, rate);
    out
}

/// Scaled so the RMS over the 50 ms stretches with sound is 1.
pub fn normalise_talking(x: &mut [f32], rate: f64) {
    let seg = (0.05 * rate) as usize;
    let rms: Vec<f64> =
        x.chunks(seg).map(|c| (c.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / c.len() as f64).sqrt()).collect();
    let peak = rms.iter().cloned().fold(0.0, f64::max);
    let loud: Vec<f64> = rms.iter().copied().filter(|&r| r > peak * 0.1).collect();
    if loud.is_empty() {
        return;
    }
    let p = loud.iter().map(|r| r * r).sum::<f64>() / loud.len() as f64;
    let g = 1.0 / p.sqrt();
    x.iter_mut().for_each(|v| *v = (*v as f64 * g) as f32);
}

/// A transmit filter's gain at audio `f`: −6 dB at `low` and `high`, raised-cosine skirts `skirt` wide.
pub fn tx_filter(f: f64, low: f64, high: f64, skirt: f64) -> f64 {
    let edge = |x: f64| {
        if x <= -skirt / 2.0 {
            0.0
        } else if x >= skirt / 2.0 {
            1.0
        } else {
            0.5 + 0.5 * (std::f64::consts::PI * x / skirt).sin()
        }
    };
    edge(f - low) * edge(high - f)
}

/// Single sideband: `audio` (at `audio_rate`, which divides `fs`) through a transmit filter, its carrier at
/// `carrier_hz` from the I/Q's zero, at `fs`. Power: the audio's mean square, as filtered.
pub fn ssb(audio: &[f32], audio_rate: f64, fs: f64, carrier_hz: f64, usb: bool, low: f64, high: f64) -> Vec<Complex32> {
    let up = (fs / audio_rate).round() as usize;
    let l = audio.len();
    let m = l * up;
    let mut planner = FftPlanner::<f32>::new();
    let mut a: Vec<Complex32> = audio.iter().map(|&x| Complex32::new(x, 0.0)).collect();
    planner.plan_fft_forward(l).process(&mut a);
    let mut s = vec![Complex32::new(0.0, 0.0); m];
    for k in 1..l / 2 {
        let f = k as f64 * audio_rate / l as f64;
        // (analytic: twice the positive half; the round trip's 1/l and the upsampling kept in the scale below)
        let g = 2.0 * tx_filter(f, low, high, 80.0) as f32;
        if g == 0.0 {
            continue;
        }
        if usb {
            s[k] = a[k] * g;
        } else {
            s[m - k] = a[k].conj() * g;
        }
    }
    planner.plan_fft_inverse(m).process(&mut s);
    // (real audio of power P makes an analytic signal of power 2P; halved back, then 1/l for the round trip)
    let scale = 1.0 / (l as f32 * std::f32::consts::SQRT_2);
    shift(&mut s, fs, carrier_hz, scale);
    s
}

/// Multiply by e^(j2π f t) and `scale`.
pub fn shift(x: &mut [Complex32], fs: f64, f: f64, scale: f32) {
    let w = TAU * f / fs;
    for (i, v) in x.iter_mut().enumerate() {
        let p = w * i as f64;
        *v *= Complex32::new(p.cos() as f32, p.sin() as f32) * scale;
    }
}

/// AM: a carrier of power `carrier` at `carrier_hz`, modulated by `audio` (limited to `high`) at an RMS depth of
/// `depth` (peaks over 100% clipped).
pub fn am(
    audio: &[f32],
    audio_rate: f64,
    fs: f64,
    carrier_hz: f64,
    carrier: f32,
    depth: f32,
    high: f64,
) -> Vec<Complex32> {
    let up = (fs / audio_rate).round() as usize;
    let l = audio.len();
    let m = l * up;
    let mut planner = FftPlanner::<f32>::new();
    let mut a: Vec<Complex32> = audio.iter().map(|&x| Complex32::new(x, 0.0)).collect();
    planner.plan_fft_forward(l).process(&mut a);
    let mut s = vec![Complex32::new(0.0, 0.0); m];
    for k in 1..l / 2 {
        let g = tx_filter(k as f64 * audio_rate / l as f64, 80.0, high, 80.0) as f32;
        s[k] = a[k] * g;
        s[m - k] = a[k].conj() * g;
    }
    planner.plan_fft_inverse(m).process(&mut s);
    let rms = (talking_power(&s, fs) as f64).sqrt().max(1e-9) as f32;
    let amp = carrier.sqrt();
    let mut out: Vec<Complex32> =
        s.iter().map(|v| Complex32::new(amp * (1.0 + depth * v.re / rms).max(0.0), 0.0)).collect();
    shift(&mut out, fs, carrier_hz, 1.0);
    out
}

/// Complex white noise of `power` per sample.
pub fn noise(n: usize, power: f32, seed: u64) -> Vec<Complex32> {
    let mut rng = Rng::new(seed);
    let s = (power as f64 / 2.0).sqrt();
    (0..n).map(|_| Complex32::new((rng.gauss() * s) as f32, (rng.gauss() * s) as f32)).collect()
}

/// A carrier of `power` at `hz` from the zero.
pub fn tone(n: usize, fs: f64, hz: f64, power: f32) -> Vec<Complex32> {
    let a = power.sqrt();
    (0..n)
        .map(|i| {
            let p = TAU * hz * i as f64 / fs;
            Complex32::new((a as f64 * p.cos()) as f32, (a as f64 * p.sin()) as f32)
        })
        .collect()
}

/// Frequency shift keying, continuous phase: `tones` (offsets from `hz`) picked at random each symbol.
pub fn fsk(n: usize, fs: f64, hz: f64, tones: &[f64], baud: f64, power: f32, seed: u64) -> Vec<Complex32> {
    let mut rng = Rng::new(seed);
    let a = power.sqrt() as f64;
    let per = fs / baud;
    let mut ph = 0.0;
    let mut sym = 0usize;
    let mut next = 0.0;
    (0..n)
        .map(|i| {
            if i as f64 >= next {
                sym = (rng.u64() % tones.len() as u64) as usize;
                next += per;
            }
            ph += TAU * (hz + tones[sym]) / fs;
            Complex32::new((a * ph.cos()) as f32, (a * ph.sin()) as f32)
        })
        .collect()
}

/// RTTY: 45.45 baud, 170 Hz shift, mark at `hz`.
pub fn rtty(n: usize, fs: f64, hz: f64, power: f32, seed: u64) -> Vec<Complex32> {
    fsk(n, fs, hz, &[0.0, -170.0], 45.45, power, seed)
}

/// Morse at `wpm`: random letters' worth of dots and dashes, word gaps; keyed with 5 ms edges.
pub fn cw(n: usize, fs: f64, hz: f64, wpm: f64, power: f32, seed: u64) -> Vec<Complex32> {
    let mut rng = Rng::new(seed);
    let dot = 1.2 / wpm;
    let mut key = Vec::new();
    while key.iter().map(|k: &(bool, f64)| k.1).sum::<f64>() < n as f64 / fs {
        for _ in 0..(1 + rng.u64() % 5) {
            let els = 1 + rng.u64() % 4;
            for _ in 0..els {
                key.push((true, if rng.f() < 0.5 { dot } else { 3.0 * dot }));
                key.push((false, dot));
            }
            key.push((false, 2.0 * dot));
        }
        key.push((false, 4.0 * dot));
    }
    let mut env = vec![0f32; n];
    let mut t = 0.0;
    for (on, d) in key {
        let (a, b) = ((t * fs) as usize, (((t + d) * fs) as usize).min(n));
        if on {
            for (k, e) in env.iter_mut().enumerate().take(b).skip(a.min(n)) {
                let r = 0.005 * fs;
                let x = ((k - a) as f64 / r).min((b - k) as f64 / r).min(1.0);
                *e = (0.5 - 0.5 * (std::f64::consts::PI * x).cos()) as f32;
            }
        }
        t += d;
        if a >= n {
            break;
        }
    }
    let mut c = tone(n, fs, hz, power);
    for (v, e) in c.iter_mut().zip(env) {
        *v *= e;
    }
    c
}

/// An FT8-like crowd: `count` 8-FSK signals (6.25 Hz tones, 6.25 baud) at random offsets in `hz`..`hz` + 2.5 kHz,
/// each on for 12.64 s of every 15 s from `start_s` into its period.
pub fn ft8_crowd(n: usize, fs: f64, hz: f64, count: usize, power: f32, start_s: f64, seed: u64) -> Vec<Complex32> {
    let mut rng = Rng::new(seed);
    let mut out = vec![Complex32::new(0.0, 0.0); n];
    let tones: Vec<f64> = (0..8).map(|k| k as f64 * 6.25).collect();
    for s in 0..count {
        let off = hz + rng.range(100.0, 2500.0);
        let sig = fsk(n, fs, off, &tones, 6.25, power, seed + 17 * s as u64 + 1);
        for (i, (o, v)) in out.iter_mut().zip(sig).enumerate() {
            let t = (i as f64 / fs + start_s).rem_euclid(15.0);
            if (0.5..13.14).contains(&t) {
                *o += v;
            }
        }
    }
    out
}

/// OFDM (as a digital voice mode): `carriers` carriers `spacing` Hz apart from `hz`, QPSK symbols at `baud`, of
/// `power` together.
pub fn ofdm(
    n: usize,
    fs: f64,
    hz: f64,
    carriers: usize,
    spacing: f64,
    baud: f64,
    power: f32,
    seed: u64,
) -> Vec<Complex32> {
    let mut rng = Rng::new(seed);
    let a = (power as f64 / carriers as f64).sqrt();
    let per = (fs / baud) as usize;
    let mut out = vec![Complex32::new(0.0, 0.0); n];
    let mut syms = vec![0.0f64; carriers];
    for (i, o) in out.iter_mut().enumerate() {
        if i % per == 0 {
            for s in syms.iter_mut() {
                *s = (rng.u64() % 4) as f64 * TAU / 4.0 + TAU / 8.0;
            }
        }
        let t = i as f64 / fs;
        let mut v = (0.0, 0.0);
        for (c, s) in syms.iter().enumerate() {
            let p = TAU * (hz + c as f64 * spacing) * t + s;
            v.0 += a * p.cos();
            v.1 += a * p.sin();
        }
        *o = Complex32::new(v.0 as f32, v.1 as f32);
    }
    out
}

/// `a` += `b`.
pub fn add(a: &mut [Complex32], b: &[Complex32]) {
    for (x, y) in a.iter_mut().zip(b) {
        *x += *y;
    }
}

/// Mean power over the stretches where the signal is on (its 50 ms pieces within 20 dB of its loudest).
pub fn talking_power(x: &[Complex32], fs: f64) -> f32 {
    let seg = (0.05 * fs) as usize;
    let p: Vec<f64> =
        x.chunks(seg).map(|c| c.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / c.len() as f64).collect();
    let peak = p.iter().cloned().fold(0.0, f64::max);
    let on: Vec<f64> = p.into_iter().filter(|&v| v > peak * 0.01).collect();
    (on.iter().sum::<f64>() / on.len().max(1) as f64) as f32
}
