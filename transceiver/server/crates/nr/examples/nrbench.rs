//! The NR's cost per stream on this machine: noisy speech-like audio through each model at each receiver rate, timed.
//!
//! `cargo run --release -p nr --example nrbench`

use nr::{Nr, NrModel};
use std::time::Instant;

fn main() {
    dsp_free_flush();
    let secs = 20.0;
    println!("{:<6} {:>6} {:>10} {:>12}", "model", "rate", "ms/s", "% of a core");
    for kind in [NrModel::Voice, NrModel::Cw] {
        for rate in [12_000u32, 24_000, 48_000] {
            let n = (secs * rate as f64) as usize;
            // A tone burst with noise: the model runs (not skipped as quiet).
            let mut seed = 1u32;
            let mut x: Vec<f32> = (0..n)
                .map(|i| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                    let t = i as f32 / rate as f32;
                    0.2 * (2.0 * std::f32::consts::PI * 700.0 * t).sin() * ((t * 3.0).sin() > 0.0) as u8 as f32 + 0.05 * noise
                })
                .collect();
            let mut nr = Nr::new(kind, rate);
            let t0 = Instant::now();
            for c in x.chunks_mut(rate as usize / 50) {
                nr.process(c);
            }
            let ms = t0.elapsed().as_secs_f64() * 1e3 / secs;
            println!("{:<6} {:>6} {:>10.2} {:>11.1}%", format!("{kind:?}"), rate, ms, ms / 10.0);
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
