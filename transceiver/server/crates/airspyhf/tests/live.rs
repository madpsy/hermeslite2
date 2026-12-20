//! A real Airspy HF+ (the only one connected) through the built-in library: ignored unless asked for, as no HF+ is
//! normally at hand.
//!
//!   cargo test -p airspyhf --test live -- --ignored

use airspyhf::{Gain, StepState, Stream, check, devices};
use std::time::{Duration, Instant};

#[test]
#[ignore = "needs an Airspy HF+ connected"]
fn a_real_hf_plus_streams() {
    let c = check();
    println!("{}", c.text());
    assert!(c.ok(), "{}", c.text());
    assert_eq!(c.step("Stream").map(|s| s.state), Some(StepState::Ok), "{}", c.text());

    let list = devices().expect("the library lists");
    let dev = list.iter().find(|d| !d.in_use).expect("an HF+ not in use").clone();
    assert_eq!(dev.serial.len(), 16);
    assert!(!dev.firmware.is_empty());
    assert!(!dev.rates.is_empty());
    let w = dev.plan(14.0e6, 14.1e6).expect("a window for 100 kHz");
    let s = Stream::open(&dev, &w, &Gain::default()).expect("it streams");
    let rx = s.blocks();
    let end = Instant::now() + Duration::from_secs(2);
    let mut next = None;
    let mut n = 0u64;
    while Instant::now() < end {
        let Ok(b) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
        if let Some(want) = next
            && !b.discontinuity
        {
            assert_eq!(b.first_sample, want);
        }
        next = Some(b.first_sample + b.iq.len() as u64);
        n += b.iq.len() as u64;
        assert!(b.iq.iter().all(|x| x.re.is_finite() && x.im.is_finite() && x.norm() <= 1.5));
    }
    let st = s.status();
    println!("{st:?}");
    assert!(st.streaming);
    assert!(n as f64 > 1.5 * w.rate, "{n} samples in 2 s at {}", w.rate);
    assert!((st.measured_rate - w.rate).abs() < 0.05 * w.rate);
    s.retune(&w.recentred(w.center_hz + 20e3)).expect("a live retune");
    s.set_gain(&Gain::parse("12").unwrap()).expect("its attenuator");
    std::thread::sleep(Duration::from_millis(500));
    assert!(s.status().streaming);
    s.close();
}
