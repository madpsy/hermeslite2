//! `sfoxrx [-v] file.wav...`: the SuperFox in each (12 kHz, 16-bit, mono, a whole period), a line a message.

use sfox::rx::Rx;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.first().is_some_and(|a| a == "-v");
    if verbose {
        args.remove(0);
    }
    for f in args {
        let raw = match std::fs::read(&f) {
            Ok(r) if r.len() > 44 => r,
            Ok(_) => continue,
            Err(e) => {
                eprintln!("{f}: {e}");
                std::process::exit(1);
            }
        };
        let x: Vec<f32> =
            raw[44..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32 / 32768.0).collect();
        let (mut rx, t) = (Rx::new(), std::time::Instant::now());
        let d = rx.decode(&x, 50.0);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        if verbose {
            println!("{f}: {} words tried, {ms:.0} ms", rx.tried);
        }
        for (_, m) in d.iter().flat_map(|d| &d.frame.messages) {
            let d = d.as_ref().expect("a message has its decode");
            println!("{f} {:.0} {:.1} {:.0} ~ {m}", d.snr, d.dt, d.hz);
        }
        if let Some(d) = &d
            && verbose
        {
            println!("{f}: {} signature {:06}", d.frame.fox, d.frame.signature);
        }
    }
}
