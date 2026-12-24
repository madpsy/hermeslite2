//! A frame's audio: Gaussian-shaped FSK as FT8's, over this speed's symbols. JS8Call keys its tones abruptly; shaped,
//! the signal takes less of the band.
//!
//! The arithmetic is gen_ft8wave.f90's (WSJT-X, copyright Joe Taylor, K1JT, and the WSJT-X developers, GPL v3) for
//! symbols of any length, in single precision in its order, so that Normal's waveform is the ft crate's for the same
//! tones to the bit (its pulse is the ft crate's own).

use crate::{RX_RATE, SYMBOLS, Speed};
use std::f32::consts::TAU;

/// The bandwidth-time product of the shaping: FT8's.
const BT: f32 = 2.0;

/// A frame's audio, its lowest tone at `f0_hz`, amplitude 1, at `rate` (a multiple of 12 kHz).
pub fn wave(tones: &[u8; SYMBOLS], speed: Speed, f0_hz: f32, rate: u32) -> Vec<f32> {
    assert!(tones.iter().all(|&t| t < 8) && rate > 0 && (rate as usize).is_multiple_of(RX_RATE));
    let nsps = speed.nsps() * (rate as usize / RX_RATE);
    let n = nsps as f32;
    let pulse: Vec<f32> = (1..=3 * nsps).map(|i| ft::gfsk_pulse(BT, (i as f32 - 1.5 * n) / n)).collect();
    let peak = TAU / n;
    // the phase's step at each sample: each symbol's, smoothed over it and its neighbours
    let mut dphi = vec![0f32; (SYMBOLS + 2) * nsps];
    for (j, &t) in tones.iter().enumerate() {
        for (d, &p) in dphi[j * nsps..].iter_mut().zip(&pulse) {
            *d += (peak * p) * t as f32;
        }
    }
    // (the first and last tones held a symbol longer either side: only their tails reach the signal)
    let (a, b) = (peak * tones[0] as f32, peak * tones[SYMBOLS - 1] as f32);
    for m in 0..2 * nsps {
        dphi[m] += a * pulse[nsps + m];
        dphi[SYMBOLS * nsps + m] += b * pulse[m];
    }
    let up = (TAU * f0_hz) * (1.0 / rate as f32);
    let mut phase = 0f32;
    let mut out: Vec<f32> = dphi[nsps..(SYMBOLS + 1) * nsps]
        .iter()
        .map(|&d| {
            let s = (phase as f64).sin() as f32;
            phase = (phase + (d + up)) % TAU;
            s
        })
        .collect();
    // an eighth of a symbol's rise and fall
    let ramp = (n / 8.0).round() as usize;
    let end = out.len() - ramp;
    for i in 0..ramp {
        let c = (((TAU * i as f32) / (2.0 * ramp as f32)) as f64).cos() as f32;
        out[i] *= (1.0 - c) / 2.0;
        out[end + i] *= (1.0 + c) / 2.0;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normals_waveform_is_ft8s_for_the_same_tones() {
        for (text, f0) in [("0123456789AB", 1500.0), ("zz-+ZZaa00K1", 431.7), ("++++++++++++", 2850.0)] {
            let t = crate::code::tones(text, 3, Speed::Normal).unwrap();
            for rate in [12_000, 48_000] {
                assert!(wave(&t, Speed::Normal, f0, rate) == ft::ft8_wave(&t, f0, rate), "{text} at {rate}");
            }
        }
    }

    #[test]
    fn every_speed_lasts_as_long_as_it_should_and_starts_and_ends_softly() {
        let t = crate::code::tones("0123456789AB", 3, Speed::Fast).unwrap();
        for s in Speed::ALL {
            let w = wave(&t, s, 1000.0, 48_000);
            assert_eq!(w.len(), (s.duration_s() * 48_000.0).round() as usize);
            assert!(w[0].abs() < 1e-3 && w.last().unwrap().abs() < 1e-3);
            assert!(w.iter().all(|v| v.abs() <= 1.0) && w.iter().any(|v| v.abs() > 0.999));
        }
    }
}
