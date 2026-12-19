//! Runs a 48 kHz mono 16-bit WAV through the TX chain and writes the USB audio (the analytic output's real part).
//! `cargo run --release -p dsp --example txfile -- in.wav out.wav [full|dx|essb|ragchew|contest|data] [off stage,...]`
//! Stages to switch off: expander, rotator, prefilter, eq, deesser, bass, exciter, leveller, compressor, clipper,
//! cessb; and `post=dB`, `clip=dB`, `alcrel=ms`, `cfc=dB` (on, its pre-comp) set those.

use dsp::tx::{TxChain, TxMode, TxParams};
use num_complex::Complex32;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let b = std::fs::read(&a[0]).expect("read");
    let mut i = 12;
    let mut x: Vec<f32> = Vec::new();
    while i + 8 <= b.len() {
        let n = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
        if &b[i..i + 4] == b"data" {
            x = b[i + 8..(i + 8 + n).min(b.len())]
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32_768.0)
                .collect();
            break;
        }
        i += 8 + n + (n & 1);
    }
    let mut p = match a.get(2).map(|s| s.as_str()) {
        Some("dx") => TxParams::dx(TxMode::Usb),
        Some("essb") => TxParams::essb(TxMode::Usb),
        Some("ragchew") => TxParams::ragchew(TxMode::Usb),
        Some("contest") => TxParams::contest(TxMode::Usb),
        Some("data") => TxParams::data(TxMode::DigU),
        _ => TxParams::full(TxMode::Usb),
    };
    for s in a.get(3).map(|s| s.split(',').collect::<Vec<_>>()).unwrap_or_default() {
        match s {
            "expander" => p.expander.on = false,
            "rotator" => p.rotator_sections = 0,
            "prefilter" => {
                p.prefilter_hp_hz = 0.0;
                p.prefilter_lp_hz = 0.0
            }
            "eq" => p.eq_on = false,
            "deesser" => p.deesser.on = false,
            "bass" => p.enhancer.bass_on = false,
            "exciter" => p.enhancer.exciter_on = false,
            "leveller" => p.leveller.on = false,
            "compressor" => p.compressor.on = false,
            "clipper" => p.clip_db = None,
            "cessb" => p.cessb = false,
            "" => {}
            o if o.starts_with("post=") => p.post_gain_db = o[5..].parse().expect("post=dB"),
            o if o.starts_with("clip=") => p.clip_db = Some(o[5..].parse().expect("clip=dB")),
            o if o.starts_with("alcrel=") => p.alc_release_ms = o[7..].parse().expect("alcrel=ms"),
            o if o.starts_with("cfcgain=") => {
                p.cfc.post_eq = true;
                p.cfc.post_eq_pre_db = o[8..].parse().expect("cfcgain=dB");
            }
            o if o.starts_with("cfc=") => {
                p.cfc.on = true;
                p.cfc.precomp_db = o[4..].parse().expect("cfc=dB");
            }
            o => panic!("unknown stage {o}"),
        }
    }
    let mut c = TxChain::new(p);
    c.start();
    x.resize(x.len().div_ceil(960) * 960 + 960 * 4, 0.0);
    let mut out: Vec<Complex32> = Vec::new();
    let mut ms = Vec::new();
    for blk in x.chunks_exact(960) {
        ms.push(c.process(blk, &mut out));
    }
    let bad: Vec<usize> =
        out.iter().enumerate().filter(|(_, z)| !z.re.is_finite() || !z.im.is_finite()).map(|(i, _)| i).collect();
    let peak = out.iter().map(|z| z.norm()).fold(0f32, |a, b| if b.is_finite() { a.max(b) } else { a });
    eprintln!(
        "output: {} samples, {} non-finite (first at {:?} s), peak {:.3}",
        out.len(),
        bad.len(),
        bad.first().map(|&i| i as f32 / 48_000.0),
        peak
    );
    // Meters over the blocks with speech in them (mic over −40 dBFS).
    let act: Vec<_> = ms.iter().filter(|m| m.mic_dbfs > -40.0).collect();
    let pct = |f: &dyn Fn(&dsp::tx::TxMeters) -> f32, q: f32| {
        let mut v: Vec<f32> = act.iter().map(|m| f(m)).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v.get(((v.len() as f32 - 1.0) * q) as usize).copied().unwrap_or(0.0)
    };
    eprintln!(
        "{} speech blocks; median / 90 %: mic {:.1}/{:.1} dBFS, leveller {:+.1}/{:+.1}, compressor {:.1}/{:.1}, clip {:.1}/{:.1}, ALC {:.1}/{:.1} dB, out {:.1}/{:.1} dBFS",
        act.len(),
        pct(&|m| m.mic_dbfs, 0.5),
        pct(&|m| m.mic_dbfs, 0.9),
        pct(&|m| m.leveller_db, 0.5),
        pct(&|m| m.leveller_db, 0.9),
        pct(&|m| m.compressor_db, 0.5),
        pct(&|m| m.compressor_db, 0.1),
        pct(&|m| m.clip_db, 0.5),
        pct(&|m| m.clip_db, 0.9),
        pct(&|m| m.alc_db, 0.5),
        pct(&|m| m.alc_db, 0.1),
        pct(&|m| m.out_dbfs, 0.5),
        pct(&|m| m.out_dbfs, 0.9)
    );
    let mut o = Vec::new();
    let n = (out.len() * 2) as u32;
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + n).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    for v in [16u32] {
        o.extend_from_slice(&v.to_le_bytes());
    }
    for v in [1u16, 1] {
        o.extend_from_slice(&v.to_le_bytes());
    }
    o.extend_from_slice(&48_000u32.to_le_bytes());
    o.extend_from_slice(&96_000u32.to_le_bytes());
    for v in [2u16, 16] {
        o.extend_from_slice(&v.to_le_bytes());
    }
    o.extend_from_slice(b"data");
    o.extend_from_slice(&n.to_le_bytes());
    for z in &out {
        o.extend_from_slice(&((z.re * 32_767.0).clamp(-32_767.0, 32_767.0) as i16).to_le_bytes());
    }
    std::fs::write(&a[1], o).unwrap();
}
