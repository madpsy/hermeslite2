//! Look for KiwiSDR (Offload) boxes on this machine's own networks: `cargo run -p kiwioffload --example scan`.

use std::time::{Duration, Instant};

fn main() {
    let nets = kiwioffload::local_subnets();
    println!("networks: {}", nets.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", "));
    let t0 = Instant::now();
    let found = kiwioffload::scan(&nets, kiwioffload::DEFAULT_PORT, 64, Duration::from_millis(300));
    println!("{} found in {:.1} s", found.len(), t0.elapsed().as_secs_f64());
    for (a, i) in found {
        println!("  {a}: kbridge {} {} DDCs, host {}", i.kbridge, i.ddcs, i.holder().unwrap_or_else(|| "free".into()));
    }
}
