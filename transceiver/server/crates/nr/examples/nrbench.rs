//! The NR's cost per stream on this machine: noisy speech-like audio through each model at each receiver rate, on
//! one thread and on two (the wall time of the thread feeding it), timed.
//!
//! `cargo run --release -p nr --example nrbench`

use nr::{Nr, NrModel};
use std::time::Instant;

fn main() {
    dsp_free_flush();
    let secs = 20.0;
    println!(
        "{:<6} {:>6} {:>8} {:>10} {:>12} {:>18}",
        "model", "rate", "threads", "ms/s", "% of a core", "output hash"
    );
    for kind in [NrModel::Voice, NrModel::Cw] {
        for (rate, paired) in [(12_000u32, false), (12_000, true), (24_000, true), (48_000, false), (48_000, true)] {
            let n = (secs * rate as f64) as usize;
            // A tone burst with noise: the model runs (not skipped as quiet).
            let mut seed = 1u32;
            let mut x: Vec<f32> = (0..n)
                .map(|i| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                    let t = i as f32 / rate as f32;
                    0.2 * (2.0 * std::f32::consts::PI * 700.0 * t).sin() * ((t * 3.0).sin() > 0.0) as u8 as f32
                        + 0.05 * noise
                })
                .collect();
            let mut nr = Nr::with_threads(kind, rate, paired);
            let t0 = Instant::now();
            for c in x.chunks_mut(rate as usize / 50) {
                nr.process(c);
            }
            let ms = t0.elapsed().as_secs_f64() * 1e3 / secs;
            // FNV-1a over the output's bits: equal hashes, equal output (to compare builds).
            let hash =
                x.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ v.to_bits() as u64).wrapping_mul(0x100_0000_01b3));
            println!(
                "{:<6} {:>6} {:>8} {:>10.2} {:>11.1}% {:>18x}",
                format!("{kind:?}"),
                rate,
                if paired { 2 } else { 1 },
                ms,
                ms / 10.0,
                hash
            );
        }
    }
}

/// Denormals flushed, as the receiver threads do.
fn dsp_free_flush() {
    #[cfg(target_arch = "aarch64")]
    unsafe {
        let mut fpcr: u64;
        std::arch::asm!("mrs {}, fpcr", out(reg) fpcr);
        fpcr |= 1 << 24;
        std::arch::asm!("msr fpcr, {}", in(reg) fpcr);
    }
}
