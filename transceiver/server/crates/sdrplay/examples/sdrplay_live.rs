//! The crate against a real RSP through the SDRplay API installed here: the check, the devices, a window planned
//! for 14.000-14.350 MHz, a few seconds from each tuner (an RSPduo's 1 and 2), a retune, gain changes, both tuners
//! at once, a 12-bit window and Hi-Z; each with the rate measured against the rate claimed, levels, gaps and drops.
//! Receive only. Every stream is closed before the next and the device let go at the end.
//!
//! cargo run --release -p sdrplay --example sdrplay_live [serial]

use sdrplay::{Agc, Antenna, Block, Device, Gain, Stream, Window};
use std::time::{Duration, Instant};

/// What came in a run: samples, blocks, gaps in the numbering (and the samples they skip, and when), time; the
/// stream's counts over the run.
struct Run {
    samples: u64,
    blocks: u64,
    numbering_gaps: u64,
    lost: u64,
    gap_times: Vec<f64>,
    gaps: u64,
    dropped: u64,
    dropped_samples: u64,
    secs: f64,
    last: Option<Block>,
    centres: Vec<f64>,
    gains: Vec<f32>,
}

fn run(s: &Stream, secs: f64) -> Run {
    let rx = s.blocks();
    while rx.try_recv().is_ok() {}
    let before = s.status();
    let t0 = Instant::now();
    let mut r = Run {
        samples: 0,
        blocks: 0,
        numbering_gaps: 0,
        lost: 0,
        gap_times: vec![],
        gaps: 0,
        dropped: 0,
        dropped_samples: 0,
        secs: 0.0,
        last: None,
        centres: vec![],
        gains: vec![],
    };
    let mut next: Option<u64> = None;
    while t0.elapsed().as_secs_f64() < secs {
        let Ok(b) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
        if let Some(n) = next
            && b.first_sample != n
        {
            r.numbering_gaps += 1;
            r.lost += b.first_sample.saturating_sub(n);
            r.gap_times.push((t0.elapsed().as_secs_f64() * 100.0).round() / 100.0);
        }
        next = Some(b.first_sample + b.iq.len() as u64);
        r.samples += b.iq.len() as u64;
        r.blocks += 1;
        if r.centres.last() != Some(&b.center_hz) {
            r.centres.push(b.center_hz);
        }
        if r.gains.last().is_none_or(|g| g.to_bits() != b.gain_db.to_bits()) {
            r.gains.push(b.gain_db);
        }
        r.last = Some(b);
    }
    r.secs = t0.elapsed().as_secs_f64();
    let after = s.status();
    r.gaps = after.gaps - before.gaps;
    r.dropped = after.blocks_dropped - before.blocks_dropped;
    r.dropped_samples = after.samples_dropped - before.samples_dropped;
    r
}

fn rms_dbfs(b: &Block) -> f64 {
    let p: f64 = b.iq.iter().map(|c| (c.re as f64).powi(2) + (c.im as f64).powi(2)).sum::<f64>() / b.iq.len() as f64;
    10.0 * (p / 2.0).max(1e-20).log10()
}

fn report(what: &str, s: &Stream, r: &Run) {
    let st = s.status();
    let w = s.window();
    println!("  {what}");
    println!(
        "    window {:.4} MHz {} ({:.3}-{:.3} MHz usable, DC {}), mode '{}', antenna {}",
        w.center_hz / 1e6,
        w.format().name,
        w.usable_lo_hz / 1e6,
        w.usable_hi_hz / 1e6,
        w.dc_hz.map(|d| format!("{:.4} MHz", d / 1e6)).unwrap_or("none".into()),
        st.mode,
        st.antenna
    );
    println!(
        "    rate claimed {:.0}, measured here {:.0} ({:+.3}%), by the stream {:.0}; {} samples in {} blocks over {:.2} s",
        s.rate(),
        r.samples as f64 / r.secs,
        (r.samples as f64 / r.secs / s.rate() - 1.0) * 100.0,
        st.measured_rate,
        r.samples,
        r.blocks,
        r.secs
    );
    println!(
        "    ADC {:.1} dBFS (peak {:.1}), last block {:.1} dBFS; gain {:.1} dB (IF {} dB down, LNA state {} = {} dB down); \
         gains seen {:?}",
        st.adc_level_dbfs,
        st.adc_peak_dbfs,
        r.last.as_ref().map(rms_dbfs).unwrap_or(f64::NAN),
        st.gain_db,
        st.gr_db,
        st.lna_state,
        st.lna_gr_db,
        r.gains
    );
    println!(
        "    in the run: {} gaps in the numbering read here ({} samples skipped, at {:?} s), {} counted by the stream; \
         blocks dropped {} ({} samples); overloads {} in all; restarts {}; error {:?}; callbacks {:.1}% busy, longest \
         {:.2} ms",
        r.numbering_gaps,
        r.lost,
        r.gap_times,
        r.gaps,
        r.dropped,
        r.dropped_samples,
        st.overloads,
        st.restarts,
        st.last_error,
        st.callback_busy * 100.0,
        st.callback_max_ms
    );
}

fn find(serial: &str, tuner: Option<u8>) -> Device {
    sdrplay::devices().unwrap().into_iter().find(|d| d.serial == serial && d.tuner == tuner).expect("the device")
}

fn plan(d: &Device, lo: f64, hi: f64) -> Window {
    let w = sdrplay::plan(d, lo, hi).expect("a window");
    println!(
        "  plan {:.3}-{:.3} MHz on {}: {} at {:.4} MHz, {:.0} S/s, usable {:.3}-{:.3} MHz",
        lo / 1e6,
        hi / 1e6,
        d.name(),
        w.format().name,
        w.center_hz / 1e6,
        w.rate,
        w.usable_lo_hz / 1e6,
        w.usable_hi_hz / 1e6
    );
    w
}

fn main() {
    println!("== check");
    let c = sdrplay::check();
    print!("{}", c.text());

    println!("== devices");
    let devs = sdrplay::devices().expect("devices");
    for d in &devs {
        let o = d.options();
        println!(
            "  {} ({}): in use {}, {}; antennas {:?}; LNA states {} (Hi-Z {:?}); notches broadcast {} DAB {} AM {}; bias-T \
             {}; span up to {:.1} MHz",
            d.name(),
            d.id(),
            d.in_use,
            d.detail,
            o.antennas.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(),
            o.lna_states,
            o.lna_states_hiz,
            o.notch_broadcast,
            o.notch_dab,
            o.notch_am,
            o.bias_t,
            o.max_span_hz / 1e6
        );
    }
    let serial = std::env::args().nth(1).unwrap_or_else(|| devs.first().expect("an RSP").serial.clone());
    let duo = devs.iter().any(|d| d.serial == serial && d.tuner.is_some());
    let tuners: Vec<Option<u8>> = if duo { vec![Some(1), Some(2)] } else { vec![None] };

    for &t in &tuners {
        println!("== {} alone", find(&serial, t).name());
        let d = find(&serial, t);
        let w = plan(&d, 14.000e6, 14.350e6);
        let t0 = Instant::now();
        let s = Stream::open(&d, &w, &Gain::default()).expect("open");
        println!("  open took {:.2} s", t0.elapsed().as_secs_f64());
        let r = run(&s, 4.0);
        report("14.000-14.350 MHz, the skimmer's AGC", &s, &r);
        let w2 = plan(&d, 7.000e6, 7.300e6);
        let t0 = Instant::now();
        s.retune(&w2).expect("retune");
        let rt = t0.elapsed().as_secs_f64();
        let r = run(&s, 2.0);
        report(
            &format!("retuned to 7.000-7.300 MHz (Update took {:.1} ms), centres seen {:?}", rt * 1e3, r.centres),
            &s,
            &r,
        );
        let fixed = Gain { agc: Agc::Off, gr_db: 50, lna_state: Some(4), ..Gain::default() };
        s.set_gain(&fixed).expect("fixed gain");
        let r = run(&s, 2.0);
        report("a fixed gain: IF 50 dB down, LNA state 4", &s, &r);
        s.set_gain(&Gain { agc: Agc::Api { setpoint_dbfs: -30 }, ..Gain::default() }).expect("API AGC");
        let r = run(&s, 2.0);
        report("the API's AGC, setpoint -30 dBFS", &s, &r);
        s.close();
    }

    if duo {
        println!("== both tuners (dual-tuner mode)");
        let d1 = find(&serial, Some(1));
        let w1 = plan(&d1, 7.000e6, 7.300e6);
        let s1 = Stream::open(&d1, &w1, &Gain::default()).expect("tuner 1");
        let d2 = find(&serial, Some(2));
        println!("  tuner 2 listed beside it: {} (span up to {:.1} MHz)", d2.detail, d2.options().max_span_hz / 1e6);
        let w2 = plan(&d2, 14.000e6, 14.350e6);
        let s2 = Stream::open(&d2, &w2, &Gain::default()).expect("tuner 2");
        let rx1 = s1.blocks();
        let h = std::thread::spawn(move || {
            let r = run(&s1, 4.0);
            (s1, r)
        });
        let r2 = run(&s2, 4.0);
        let (s1, r1) = h.join().unwrap();
        drop(rx1);
        report("tuner 1 at 7 MHz", &s1, &r1);
        report("tuner 2 at 14 MHz", &s2, &r2);
        let e = s2.retune(&sdrplay::plan_model(d2.kind, 13.0e6, 15.0e6, false).unwrap()).err();
        println!(
            "  a wide window on tuner 2 beside tuner 1: {}",
            e.map(|e| e.to_string()).unwrap_or("taken (wrong)".into())
        );
        drop(s1);
        let r = run(&s2, 2.0);
        report("tuner 2 alone again (tuner 1 closed)", &s2, &r);
        s2.close();
    }

    let t = tuners[0];
    println!("== a 12-bit window");
    let d = find(&serial, t);
    let w = plan(&d, 7.000e6, 9.500e6);
    let s = Stream::open(&d, &w, &Gain::default()).expect("open");
    let r = run(&s, 10.0);
    report("7.000-9.500 MHz", &s, &r);
    if d.options().antennas.iter().any(|p| p.antenna == Antenna::HiZ) {
        s.retune(&plan(&d, 14.000e6, 14.350e6)).expect("retune");
        s.set_gain(&Gain { antenna: Some(Antenna::HiZ), ..Gain::default() }).expect("Hi-Z");
        let r = run(&s, 2.0);
        report("Hi-Z at 14 MHz", &s, &r);
    }
    s.close();

    println!("== after");
    for d in sdrplay::devices().unwrap() {
        println!("  {}: in use {} {}", d.name(), d.in_use, d.detail);
    }
}
