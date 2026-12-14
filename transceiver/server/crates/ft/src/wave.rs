//! The transmitted audio: continuous-phase GFSK, WSJT-X's gen_ft8wave.f90 and gen_ft4wave.f90.
//!
//! Each symbol's frequency step is smoothed by a Gaussian pulse three symbols long (the convolution of a rectangle
//! one symbol wide with a Gaussian of bandwidth-time product BT: 2.0 for FT8, 1.0 for FT4), the steps summed into
//! a phase increment per sample, the phase accumulated and its sine taken; the first and last stretch are ramped
//! with raised cosines so the carrier starts and stops without clicks. FT8 extends the first and last tones over a
//! dummy symbol each side (only their pulse tails reach the signal) and ramps an eighth of a symbol inside the 79;
//! FT4 sends the pulse tails themselves as a 104th and 105th symbol, each a whole symbol's ramp.
//!
//! The arithmetic is single precision in the reference's order (phase increments, accumulation and its wrap), so
//! that at 12 kHz the samples agree with WSJT-X's to a few parts in 10^7: in double precision the phase would
//! drift from WSJT-X's by milliradians over a transmission. 48 kHz, the transmitter's rate, is the same with four
//! times the samples per symbol (as WSJT-X's own audio output).

use crate::tones::{FT4_SYMBOLS, FT8_SYMBOLS};

/// 2*pi as the reference has it (8.0*atan(1.0) in single precision).
const TWOPI: f32 = std::f32::consts::TAU;

/// FT8's Gaussian bandwidth-time product.
pub const FT8_BT: f32 = 2.0;
/// FT4's Gaussian bandwidth-time product.
pub const FT4_BT: f32 = 1.0;

/// Samples per symbol at a sample rate, for a symbol of `nsps12` samples at 12 kHz; None unless whole.
fn nsps_at(nsps12: usize, sample_rate: u32) -> Option<usize> {
    let n = nsps12 as u64 * sample_rate as u64;
    (sample_rate > 0 && n.is_multiple_of(12000)).then_some((n / 12000) as usize)
}

/// FT8's samples per symbol at a sample rate (1920 at 12 kHz, 7680 at 48 kHz); None unless whole (the rate a
/// multiple of 25 Hz).
pub fn ft8_samples_per_symbol(sample_rate: u32) -> Option<usize> {
    nsps_at(1920, sample_rate)
}

/// FT4's samples per symbol at a sample rate (576 at 12 kHz, 2304 at 48 kHz); None unless whole (the rate a
/// multiple of 125 Hz).
pub fn ft4_samples_per_symbol(sample_rate: u32) -> Option<usize> {
    nsps_at(576, sample_rate)
}

/// FT8's waveform: 79 symbols, 12.64 s, `79 * nsps` samples at `sample_rate`, tone 0 at `f0_hz`, amplitude 1.
///
/// Panics unless the sample rate gives a whole number of samples per symbol ([`ft8_samples_per_symbol`]) and the
/// tones are 0..7.
pub fn ft8_wave(tones: &[u8; FT8_SYMBOLS], f0_hz: f32, sample_rate: u32) -> Vec<f32> {
    assert!(tones.iter().all(|&t| t < 8), "FT8 tones are 0..7");
    let nsps = ft8_samples_per_symbol(sample_rate).expect("FT8 needs whole samples per symbol");
    let nsym = FT8_SYMBOLS;
    let pulse = pulse(FT8_BT, nsps);
    let dphi_peak = TWOPI / nsps as f32;
    let mut dphi = vec![0f32; (nsym + 2) * nsps];
    add_steps(&mut dphi, tones, &pulse, dphi_peak, nsps);
    // The dummy symbols: the first and last tones extended a symbol each way.
    let a = dphi_peak * tones[0] as f32;
    for m in 0..2 * nsps {
        dphi[m] += a * pulse[nsps + m];
    }
    let b = dphi_peak * tones[nsym - 1] as f32;
    for m in 0..2 * nsps {
        dphi[nsym * nsps + m] += b * pulse[m];
    }
    shift(&mut dphi, f0_hz, sample_rate);
    // The signal itself, without the dummy symbols.
    let mut wave = synthesize(&dphi[nsps..nsps + nsym * nsps]);
    // Raised-cosine ramps an eighth of a symbol long at either end.
    let nramp = (nsps as f32 / 8.0).round() as usize;
    let den = 2.0 * nramp as f32;
    let k1 = nsym * nsps - nramp;
    for i in 0..nramp {
        let c = cosf((TWOPI * i as f32) / den);
        wave[i] *= (1.0 - c) / 2.0;
        wave[k1 + i] *= (1.0 + c) / 2.0;
    }
    wave
}

/// FT4's waveform: 103 symbols and a ramp symbol each side, 5.04 s, `105 * nsps` samples at `sample_rate`, tone 0
/// at `f0_hz`, amplitude 1.
///
/// Panics unless the sample rate gives a whole number of samples per symbol ([`ft4_samples_per_symbol`]) and the
/// tones are 0..3.
pub fn ft4_wave(tones: &[u8; FT4_SYMBOLS], f0_hz: f32, sample_rate: u32) -> Vec<f32> {
    assert!(tones.iter().all(|&t| t < 4), "FT4 tones are 0..3");
    let nsps = ft4_samples_per_symbol(sample_rate).expect("FT4 needs whole samples per symbol");
    let nsym = FT4_SYMBOLS;
    let pulse = pulse(FT4_BT, nsps);
    let dphi_peak = TWOPI / nsps as f32;
    let mut dphi = vec![0f32; (nsym + 2) * nsps];
    add_steps(&mut dphi, tones, &pulse, dphi_peak, nsps);
    shift(&mut dphi, f0_hz, sample_rate);
    let mut wave = synthesize(&dphi);
    // Raised-cosine ramps over the first and last symbols (the pulse tails).
    let den = nsps as f32 + nsps as f32;
    let k1 = (nsym + 1) * nsps;
    for i in 0..nsps {
        let c = cosf((i as f32 * TWOPI) / den);
        wave[i] = (wave[i] * (1.0 - c)) * 0.5;
        wave[k1 + i] = (wave[k1 + i] * (1.0 + c)) * 0.5;
    }
    wave
}

/// The frequency-smoothing pulse over three symbols (gen_ft8wave's and gen_ft4wave's pulse(1:3*nsps)).
fn pulse(bt: f32, nsps: usize) -> Vec<f32> {
    let n = nsps as f32;
    (1..=3 * nsps)
        .map(|i| gfsk_pulse(bt, (i as f32 - 1.5 * n) / n))
        .collect()
}

/// Each symbol's smoothed step, symbol j's pulse starting at sample j*nsps.
fn add_steps(dphi: &mut [f32], tones: &[u8], pulse: &[f32], dphi_peak: f32, nsps: usize) {
    for (j, &t) in tones.iter().enumerate() {
        let t = t as f32;
        for (d, &p) in dphi[j * nsps..j * nsps + 3 * nsps].iter_mut().zip(pulse) {
            *d += (dphi_peak * p) * t;
        }
    }
}

/// Tone 0 moved up to f0.
fn shift(dphi: &mut [f32], f0_hz: f32, sample_rate: u32) {
    let s = (TWOPI * f0_hz) * (1.0 / sample_rate as f32);
    for d in dphi.iter_mut() {
        *d += s;
    }
}

/// The sine of the accumulated phase, wrapped at 2*pi each sample as the reference's mod().
fn synthesize(dphi: &[f32]) -> Vec<f32> {
    let mut phi = 0f32;
    dphi.iter()
        .map(|&d| {
            let s = sinf(phi);
            phi = (phi + d) % TWOPI;
            s
        })
        .collect()
}

/// sinf correctly rounded but for rare double roundings (glibc's is too).
fn sinf(x: f32) -> f32 {
    (x as f64).sin() as f32
}

fn cosf(x: f32) -> f32 {
    (x as f64).cos() as f32
}

fn expf(x: f32) -> f32 {
    (x as f64).exp() as f32
}

/// gfsk_pulse.f90: the frequency pulse, 0.5*(erf(c*b*(t+0.5)) - erf(c*b*(t-0.5))), c = pi*sqrt(2/ln 2).
pub fn gfsk_pulse(bt: f32, t: f32) -> f32 {
    let c = f32::from_bits(0x40AA_C42B); // pi*sqrt(2.0/log(2.0)) as the reference folds it
    let cb = c * bt;
    0.5 * (erff(cb * (t + 0.5)) - erff(cb * (t - 0.5)))
}

/// glibc's (Sun's) single-precision erf, which the reference's pulse is computed with, so the pulse agrees with
/// WSJT-X's to the bit (but for its two expf calls, here by double precision rounded).
fn erff(x: f32) -> f32 {
    let b = f32::from_bits;
    let (tiny, one, erx) = (1e-30f32, 1.0f32, b(0x3f58560b));
    let efx = b(0x3e0375d4);
    let (pp0, pp1, pp2, pp3, pp4) = (
        b(0x3e0375d4),
        b(0xbea66beb),
        b(0xbce9528f),
        b(0xbbbd1489),
        b(0xb7c756b1),
    );
    let (qq1, qq2, qq3, qq4, qq5) = (
        b(0x3ecbbbce),
        b(0x3d852a63),
        b(0x3ba68116),
        b(0x390aee49),
        b(0xb684e21a),
    );
    let pa = [
        b(0xbb1acdc6),
        b(0x3ed46805),
        b(0xbebe9208),
        b(0x3ea2fe54),
        b(0xbde31cc2),
        b(0x3d1151b3),
        b(0xbb0df9c0),
    ];
    let qa = [
        b(0x3dd9f331),
        b(0x3f0a5785),
        b(0x3d931ae7),
        b(0x3e013307),
        b(0x3c5f6e13),
        b(0x3c445aa3),
    ];
    let ra = [
        b(0xbc21a093),
        b(0xbf31a0b7),
        b(0xc128f022),
        b(0xc2798057),
        b(0xc322658c),
        b(0xc3389ae7),
        b(0xc2a2932b),
        b(0xc11d077e),
    ];
    let sa = [
        b(0x419d35ce),
        b(0x4309a863),
        b(0x43d9486f),
        b(0x442158c9),
        b(0x43d6810b),
        b(0x42d9451f),
        b(0x40d23f7c),
        b(0xbd777f97),
    ];
    let rb = [
        b(0xbc21a092),
        b(0xbf4c9dd4),
        b(0xc18e104b),
        b(0xc320a2ea),
        b(0xc41f6441),
        b(0xc480230b),
        b(0xc3f1c275),
    ];
    let sb = [
        b(0x41f2b459),
        b(0x43a2e571),
        b(0x44c01759),
        b(0x4547fdbb),
        b(0x451f90ce),
        b(0x43ed43a7),
        b(0xc1b38712),
    ];
    let hx = x.to_bits() as i32;
    let ix = hx & 0x7fff_ffff;
    if ix >= 0x7f80_0000 {
        let i = ((hx as u32 >> 31) << 1) as i32;
        return (1 - i) as f32 + one / x;
    }
    if ix < 0x3f58_0000 {
        // |x| < 0.84375
        if ix < 0x3180_0000 {
            if ix < 0x0400_0000 {
                return 0.0625 * (16.0 * x + (16.0 * efx) * x);
            }
            return x + efx * x;
        }
        let z = x * x;
        let r = pp0 + z * (pp1 + z * (pp2 + z * (pp3 + z * pp4)));
        let s = one + z * (qq1 + z * (qq2 + z * (qq3 + z * (qq4 + z * qq5))));
        let y = r / s;
        return x + x * y;
    }
    if ix < 0x3fa0_0000 {
        // 0.84375 <= |x| < 1.25
        let s = x.abs() - one;
        let p = pa[0] + s * (pa[1] + s * (pa[2] + s * (pa[3] + s * (pa[4] + s * (pa[5] + s * pa[6])))));
        let q = one + s * (qa[0] + s * (qa[1] + s * (qa[2] + s * (qa[3] + s * (qa[4] + s * qa[5])))));
        return if hx >= 0 { erx + p / q } else { -erx - p / q };
    }
    if ix >= 0x40c0_0000 {
        // |x| >= 6
        return if hx >= 0 { one - tiny } else { tiny - one };
    }
    let x = x.abs();
    let s = one / (x * x);
    let (r, ss) = if ix < 0x4036_DB6E {
        // |x| < 1/0.35
        (
            ra[0] + s * (ra[1] + s * (ra[2] + s * (ra[3] + s * (ra[4] + s * (ra[5] + s * (ra[6] + s * ra[7])))))),
            one + s
                * (sa[0]
                    + s * (sa[1] + s * (sa[2] + s * (sa[3] + s * (sa[4] + s * (sa[5] + s * (sa[6] + s * sa[7]))))))),
        )
    } else {
        (
            rb[0] + s * (rb[1] + s * (rb[2] + s * (rb[3] + s * (rb[4] + s * (rb[5] + s * rb[6]))))),
            one + s * (sb[0] + s * (sb[1] + s * (sb[2] + s * (sb[3] + s * (sb[4] + s * (sb[5] + s * sb[6])))))),
        )
    };
    let z = f32::from_bits(x.to_bits() & 0xffff_f000);
    let r = expf(-z * z - 0.5625) * expf((z - x) * (z + x) + r / ss);
    if hx >= 0 { one - r / x } else { r / x - one }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erff_matches_double() {
        // Against an independent erf: the series for |x| < 2.5, |error| well under a float's ulp at 1.
        fn erf(x: f64) -> f64 {
            let (mut term, mut sum, mut n) = (x, x, 0.0);
            while term.abs() > 1e-17 {
                n += 1.0;
                term *= -x * x / n;
                sum += term / (2.0 * n + 1.0);
            }
            sum * 2.0 / std::f64::consts::PI.sqrt()
        }
        for i in -2500..=2500 {
            let x = i as f32 / 1000.0;
            assert!((erff(x) as f64 - erf(x as f64)).abs() < 2e-7, "{x}");
        }
        assert_eq!(erff(7.0), 1.0);
    }
}
