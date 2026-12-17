//! The input NR's cost on this machine: 20 s of noisy speech-like audio through it, with the CPU's SIMD for the
//! 8-bit layers and without.
//!
//! `cargo run --release -p inputnr --example inputnrbench [best]`

use inputnr::{Denoise, FRAME};
use std::time::Instant;

fn main() {
    let secs = 20.0;
    let n = (secs * 48_000.0) as usize / FRAME * FRAME;
    let mut seed = 1u32;
    let x: Vec<f32> = (0..n)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            let t = i as f32 / 48_000.0;
            8000.0 * (2.0 * std::f32::consts::PI * 180.0 * t).sin() * ((t * 3.0).sin() > 0.0) as u8 as f32
                + 3000.0 * noise
        })
        .collect();
    println!("{:<10} {:>10} {:>12}", "kernel", "ms/s", "% of a core");
    // (`best`: the CPU's SIMD only, for a profiler)
    let only_best = std::env::args().nth(1).as_deref() == Some("best");
    let runs = if only_best {
        vec![Denoise::new()]
    } else {
        vec![Denoise::new(), Denoise::plain()]
    };
    for mut d in runs {
        let mut out = [0.0f32; FRAME];
        let t0 = Instant::now();
        for c in x.chunks_exact(FRAME) {
            d.process(&mut out, c.try_into().unwrap(), 1.0);
        }
        let ms = t0.elapsed().as_secs_f64() * 1e3 / secs;
        println!("{:<10} {:>10.2} {:>11.2}%", d.kernel(), ms, ms / 10.0);
    }
}
