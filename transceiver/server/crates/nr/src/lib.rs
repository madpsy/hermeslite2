//! Receive noise reduction (NR): a band-split recurrent network that estimates a complex mask for each short-time
//! spectrum. Two models: voice (SSB, AM, FM) and CW. The models run at 9.6 kHz; `Nr` wraps one for audio at the
//! receiver's own rate, keeping the audio above the model's band (see `wrap`).
//!
//! The network design and trained weights are HamNoise v2 by e04 (MIT licence, `models/LICENSE`).

mod model;
mod net;
mod pair;
mod resample;
mod wrap;

use std::sync::OnceLock;

pub use model::{MaskMode, Model};
pub use net::Net;
pub use resample::Resampler;
pub use wrap::{Nr, NrModel};

static VOICE: OnceLock<Model> = OnceLock::new();
static CW: OnceLock<Model> = OnceLock::new();

/// The voice model (loaded on first use, shared after).
pub fn voice() -> &'static Model {
    VOICE.get_or_init(|| Model::load(include_bytes!("../models/voice.nrw")).expect("voice model"))
}

/// The CW model.
pub fn cw() -> &'static Model {
    CW.get_or_init(|| Model::load(include_bytes!("../models/cw.nrw")).expect("CW model"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parity(m: &Model, data: &[u8]) -> (f64, f64, f64) {
        let f: Vec<f32> = data.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let (x, want) = f.split_at(f.len() / 2);
        let mut net = Net::new(m);
        let mut got = vec![0.0f32; x.len()];
        let t = std::time::Instant::now();
        for (i, o) in x.chunks(m.hop).zip(got.chunks_mut(m.hop)) {
            let mut hin = vec![0.0; m.hop];
            hin[..i.len()].copy_from_slice(i);
            let mut hout = vec![0.0; m.hop];
            net.process(m, true, &hin, &mut hout);
            o.copy_from_slice(&hout[..o.len()]);
        }
        let rtf = t.elapsed().as_secs_f64() / (x.len() as f64 / m.sample_rate as f64);
        let (mut max, mut e2, mut r2) = (0f64, 0f64, 0f64);
        for (g, w) in got.iter().zip(want) {
            let e = (*g - *w) as f64;
            max = max.max(e.abs());
            e2 += e * e;
            r2 += (*w as f64) * (*w as f64);
        }
        (max, (e2 / r2.max(1e-20)).sqrt(), rtf)
    }

    #[test]
    fn voice_parity() {
        let (max, rel, rtf) = parity(voice(), include_bytes!("../tests/data/voice_parity.f32"));
        println!("voice: max {max:.3e}, relative rms {rel:.3e}, real-time factor {rtf:.3}");
        assert!(max < 2e-4 && rel < 2e-4);
    }

    #[test]
    fn cw_parity() {
        let (max, rel, rtf) = parity(cw(), include_bytes!("../tests/data/cw_parity.f32"));
        println!("cw: max {max:.3e}, relative rms {rel:.3e}, real-time factor {rtf:.3}");
        assert!(max < 2e-4 && rel < 2e-4);
    }

    #[test]
    fn bypass_is_identity() {
        let m = voice();
        let mut net = Net::new(m);
        let x: Vec<f32> = (0..m.hop * 20).map(|i| ((i as f32) * 0.37).sin() * 0.3).collect();
        let mut y = vec![0.0; x.len()];
        for (i, o) in x.chunks(m.hop).zip(y.chunks_mut(m.hop)) {
            net.process(m, false, i, o);
        }
        let d = m.n_fft - m.hop;
        for i in d..x.len() {
            assert!((y[i] - x[i - d]).abs() < 1e-4, "{i}: {} vs {}", y[i], x[i - d]);
        }
    }
}
