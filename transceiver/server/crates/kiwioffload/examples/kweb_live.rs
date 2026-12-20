//! kweb's waterfall from a real KiwiSDR (Offload), as its page gets it with the audio off:
//! `cargo run -p kiwioffload --example kweb_live -- <host> [web port]`.
//!
//! Joins kweb as a waterfall-only listener (`/ws?noaudio`), sets a few views (the full band, 7.0-7.2 MHz, 14.074 MHz
//! +-25 kHz) for a few seconds each and reports what came for each: what fed it (kweb's zoom messages), the rows'
//! geometry, their rate, full rows against deltas, and the last row's levels (min, median, max dBFS of the pixels
//! with data). It sends only the page's view, visibility and nothing else: no VFO, no tuning, no setting; it leaves
//! with a WebSocket close.

use kiwioffload::kweb::{Row, Zoom};
use kiwioffload::{KwebEvent, KwebOptions, KwebWaterfall};
use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(host) = args.next() else {
        eprintln!("usage: kweb_live <host> [web port]");
        return;
    };
    let port = args.next().and_then(|p| p.parse().ok()).unwrap_or(kiwioffload::WEB_PORT);
    let w = match KwebWaterfall::connect(&host, port, KwebOptions::default()) {
        Ok(w) => w,
        Err(e) => {
            println!("connect: {e}");
            return;
        }
    };
    let s = w.status().unwrap();
    println!(
        "joined: band 0-{:.4} MHz, zoom_waterfall {}, narrowest span {:.0} Hz, snapshots up to {:.0} kHz; {} users, \
         owner {}, put on source {} (DDC {}{}), CPU free {:?} %{}",
        s.top_hz / 1e6,
        s.zoom_on,
        s.min_span_hz,
        kiwioffload::kweb::snapshot_max_span_hz(s.top_hz) / 1e3,
        s.users,
        s.owner,
        s.src,
        s.ddc_state,
        if s.msg.is_empty() { String::new() } else { format!(": {}", s.msg) },
        s.cpu_free,
        if s.cpu_busy { " (busy)" } else { "" }
    );
    let views: [(&str, f64, f64, u32, u64); 4] = [
        ("full band", s.top_hz / 2.0, s.top_hz, 1024, 4),
        ("7.0-7.2 MHz", 7.1e6, 200e3, 1024, 6),
        ("14.074 MHz +-25 kHz", 14.074e6, 50e3, 1024, 6),
        ("14.074 MHz +-2.5 kHz", 14.074e6, 5e3, 1024, 6),
    ];
    // KWEB_VIEW="centre_hz,span_hz,px": that view alone
    let one: Option<(f64, f64, u32)> = std::env::var("KWEB_VIEW").ok().and_then(|v| {
        let p: Vec<&str> = v.split(',').collect();
        Some((p.first()?.parse().ok()?, p.get(1)?.parse().ok()?, p.get(2)?.parse().ok()?))
    });
    let views: Vec<(&str, f64, f64, u32, u64)> = match one {
        Some((c, span, px)) => vec![("KWEB_VIEW", c, span, px, 4)],
        None => views.to_vec(),
    };
    for (name, c, span, px, secs) in views {
        let v = match w.set_view(c, span, px) {
            Ok(v) => v,
            Err(e) => {
                println!("{name}: {e}");
                return;
            }
        };
        println!("\n{name}: asked {:.3}-{:.3} kHz at {} px ({:.1} Hz/px)", v.f0 / 1e3, v.f1 / 1e3, v.px, v.hz_per_px());
        watch(&w, Duration::from_secs(secs));
    }
    let st = w.stats();
    println!(
        "\nsession: {} rows ({} full, {} deltas), {} deltas dropped, {} malformed, {} ignored, {} dropped here, {:.1} kB",
        st.rows,
        st.full_rows,
        st.deltas,
        st.deltas_dropped,
        st.malformed,
        st.ignored,
        st.rows_dropped,
        st.bytes as f64 / 1e3
    );
    w.close();
    println!("left");
}

fn zoom_words(z: &Zoom) -> String {
    format!(
        "{:?}{} detail {:.1} Hz{}{}{}",
        z.tier,
        z.name.as_deref().map(|n| format!(" ({n})")).unwrap_or_default(),
        z.detail_hz,
        z.fine.map(|(a, b)| format!(", fine {:.3}-{:.3} kHz", a / 1e3, b / 1e3)).unwrap_or_default(),
        z.live.map(|l| format!(", live {l}")).unwrap_or_default(),
        z.why.as_deref().map(|w| format!(", why: {w}")).unwrap_or_default()
    )
}

fn watch(w: &KwebWaterfall, d: Duration) {
    let rx = w.events();
    let t0 = Instant::now();
    let (mut n, mut full, mut deltas, mut provider, mut fill) = (0u32, 0u32, 0u32, 0u32, 0u32);
    let mut first: Option<Instant> = None;
    let mut last: Option<Row> = None;
    let mut by_tier: std::collections::BTreeMap<String, u32> = Default::default();
    while t0.elapsed() < d {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(KwebEvent::Row(r)) => {
                if n == 0 {
                    first = Some(Instant::now());
                    println!(
                        "  first row after {:.0} ms: {:.3}-{:.3} kHz, {} px, {:.1} Hz/px, pixel 0 at {:.3} kHz",
                        t0.elapsed().as_secs_f64() * 1e3,
                        r.f0 / 1e3,
                        r.f1 / 1e3,
                        r.px(),
                        r.hz_per_px(),
                        r.freq(0) / 1e3
                    );
                }
                n += 1;
                full += r.full as u32;
                deltas += !r.full as u32;
                provider += r.provider_changed as u32;
                fill += r.band_fill as u32;
                *by_tier.entry(r.zoom.as_ref().map_or("?".into(), |z| format!("{:?}", z.tier))).or_default() += 1;
                last = Some(r);
            }
            Ok(KwebEvent::Zoom(z)) => {
                println!("  zoom at {:.0} ms: {}", t0.elapsed().as_secs_f64() * 1e3, zoom_words(&z))
            }
            Ok(KwebEvent::Note(m)) => println!("  note: {m}"),
            Ok(KwebEvent::Closed(e)) => {
                println!("  closed: {e}");
                return;
            }
            Ok(KwebEvent::Status(_)) | Err(_) => {}
        }
    }
    let rate = match first {
        Some(t) if n > 1 => (n - 1) as f64 / t.elapsed().as_secs_f64(),
        _ => 0.0,
    };
    println!(
        "  {n} rows, {rate:.1}/s ({full} full, {deltas} deltas, {provider} provider changes, {fill} with band fill); by tier {by_tier:?}"
    );
    if let Some(r) = last {
        let mut l: Vec<f32> = r.levels().into_iter().filter(|x| !x.is_nan()).collect();
        l.sort_by(f32::total_cmp);
        if l.is_empty() {
            println!("  last row: no pixel with data");
        } else {
            println!(
                "  last row: {:.3}-{:.3} kHz, {} px; levels min {:.1} median {:.1} max {:.1} dBFS ({} of {} px with data)",
                r.f0 / 1e3,
                r.f1 / 1e3,
                r.px(),
                l[0],
                l[l.len() / 2],
                l[l.len() - 1],
                l.len(),
                r.px()
            );
        }
        // where there is no data (code 0: outside what fed the row), as pixel ranges
        let mut gaps = Vec::new();
        let mut x = 0;
        while x < r.px() {
            if r.codes[x] == 0 {
                let a = x;
                while x < r.px() && r.codes[x] == 0 {
                    x += 1;
                }
                gaps.push(format!("{a}..{x} ({:.3}-{:.3} kHz)", r.freq(a) / 1e3, r.freq(x - 1) / 1e3));
            } else {
                x += 1;
            }
        }
        if !gaps.is_empty() {
            println!("  no data at px {}", gaps.join(", "));
        }
    }
    if let Some(s) = w.status() {
        println!(
            "  status: {} users, source {} (DDC {}), CPU free {:?} %{}",
            s.users,
            s.src,
            s.ddc_state,
            s.cpu_free,
            s.zoom.as_ref().map(|z| format!(", zoom {}", zoom_words(z))).unwrap_or_default()
        );
    }
}
