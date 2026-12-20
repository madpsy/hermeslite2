//! A real Airspy HF+ through the built-in library: the check, the list, a plan, a stream, a retune and a gain change.
//!
//!   cargo run -p airspyhf --example airspyhf_live [SERIAL] [LO_HZ HI_HZ]
//!
//! SERIAL: 16 hex digits, or "any" (the default: the only HF+ there is). The span defaults to 14.000-14.350 MHz.

use airspyhf::{Gain, Stream, check, devices, parse_serial};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let serial = args.first().cloned().unwrap_or_else(|| "any".into());
    let lo: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(14.0e6);
    let hi: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(14.35e6);
    let Some(want) = parse_serial(&serial) else {
        eprintln!("{serial}: not an HF+ serial (16 hex digits, or any)");
        std::process::exit(2);
    };

    println!("== check");
    let c = check();
    print!("{}", c.text());

    println!("== devices");
    let list = match devices() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    if list.is_empty() {
        println!("No Airspy HF+ is connected: nothing to stream from.");
        std::process::exit(1);
    }
    for d in &list {
        let rates: Vec<String> =
            d.rates.iter().map(|r| format!("{}{}", r.0, if r.1 { " (low IF)" } else { "" })).collect();
        println!(
            "{} {} firmware {} in use {} {}: {}",
            d.model,
            d.serial,
            d.firmware,
            d.in_use,
            d.detail,
            rates.join(", ")
        );
    }
    let dev = match list.iter().find(|d| want == 0 || d.serial_number() == want) {
        Some(d) if want != 0 || list.len() == 1 => d.clone(),
        _ => {
            println!("Name one of them (or the one asked for is not here).");
            std::process::exit(1);
        }
    };

    println!("== plan {:.3}-{:.3} MHz", lo / 1e6, hi / 1e6);
    let w = match dev.plan(lo, hi) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    println!("{w:?}");

    println!("== stream");
    let s = match Stream::open(&dev, &w, &Gain::default()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let read = |s: &Stream, secs: f64| {
        let rx = s.blocks();
        let end = Instant::now() + Duration::from_secs_f64(secs);
        let (mut n, mut blocks, mut over, mut breaks) = (0usize, 0usize, 0usize, 0usize);
        let mut power = 0.0f64;
        while Instant::now() < end {
            if let Ok(b) = rx.recv_timeout(Duration::from_millis(100)) {
                n += b.iq.len();
                blocks += 1;
                over += usize::from(b.overload);
                breaks += usize::from(b.discontinuity);
                power += b.iq.iter().map(|x| x.norm_sqr() as f64).sum::<f64>();
            }
        }
        let db = 10.0 * (power / n.max(1) as f64).max(1e-20).log10();
        println!("  {n} samples in {blocks} blocks, {db:.1} dBFS, {over} overloaded, {breaks} discontinuities");
        println!("  {:?}", s.status());
    };
    read(&s, 2.0);

    println!("== retune +50 kHz");
    let w2 = w.recentred(w.center_hz + 50e3);
    match s.retune(&w2) {
        Ok(()) => read(&s, 1.0),
        Err(e) => eprintln!("{e}"),
    }

    println!("== gain: attenuator 12 dB, preamp on");
    match s.set_gain(&Gain::parse("12+preamp").unwrap()) {
        Ok(()) => read(&s, 1.0),
        Err(e) => eprintln!("{e}"),
    }
    s.close();
    println!("closed");
}
