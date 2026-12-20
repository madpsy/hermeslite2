//! Against a real RSP through the SDRplay API installed here (ignored unless asked for: `cargo test -p sdrplay
//! --test live -- --ignored`): the first one listed (an RSPduo's every tuner) streams 3 s at 14 MHz with the rate
//! it claims, no samples lost, a retune and a gain set taken, and is let go after. Receive only.

use sdrplay::{Agc, Gain, Stream};
use std::time::{Duration, Instant};

#[test]
#[ignore]
fn a_real_rsp_streams_at_its_rate_and_is_let_go() {
    let c = sdrplay::check();
    assert!(c.ok(), "{}", c.text());
    let devs = sdrplay::devices().unwrap();
    let serial = devs.first().expect("an RSP").serial.clone();
    for d in devs.iter().filter(|d| d.serial == serial && !d.in_use) {
        let w = sdrplay::plan(d, 14.0e6, 14.35e6).unwrap();
        let s = Stream::open(d, &w, &Gain::default()).unwrap();
        let rx = s.blocks();
        let t0 = Instant::now();
        let mut n = 0u64;
        let mut next = None;
        let mut gain_after_set = None;
        while t0.elapsed() < Duration::from_secs(3) {
            let Ok(b) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
            if let Some(x) = next {
                assert_eq!(b.first_sample, x, "{}: samples lost", d.name());
            }
            next = Some(b.first_sample + b.iq.len() as u64);
            n += b.iq.len() as u64;
            assert!(b.iq.iter().all(|c| c.re.abs() <= 1.0 && c.im.abs() <= 1.0));
            if t0.elapsed() > Duration::from_secs(1) && gain_after_set.is_none() {
                s.retune(&sdrplay::plan(d, 14.2e6, 14.3e6).unwrap()).unwrap();
                s.set_gain(&Gain { agc: Agc::Off, gr_db: 45, lna_state: Some(3), ..Gain::default() }).unwrap();
                gain_after_set = Some(());
            }
        }
        let secs = t0.elapsed().as_secs_f64();
        let rate = n as f64 / secs;
        assert!((rate / s.rate() - 1.0).abs() < 0.03, "{}: {rate} S/s against {}", d.name(), s.rate());
        let st = s.status();
        assert_eq!((st.gaps, st.blocks_dropped), (0, 0), "{st:?}");
        assert_eq!(st.center_hz, 14.25e6);
        assert_eq!((st.gr_db, st.lna_state), (45, 3));
        assert!(st.gain_db.is_finite());
        s.close();
    }
    for d in sdrplay::devices().unwrap().iter().filter(|d| d.serial == serial) {
        assert!(!d.detail.contains("streaming here"), "{}: {}", d.name(), d.detail);
    }
}
