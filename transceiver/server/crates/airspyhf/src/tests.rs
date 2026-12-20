//! The HF+ against a pretend libairspyhf (fake.rs), ported from ubersdr-skimmer's tests/test_airspy_hf.cpp: the plan
//! and the rate and centre taken from what the firmware offers, serials and gains, the settings made, a tone in the
//! stream, which HF+ (the only one, one named, one in use, old firmware), samples lost, silence and removal, retunes
//! and gain changes live, and the check's layers. No HF+ here: what a real one does with these calls is not tested.

use crate::fake::{BLOCK, FakeDevice, FakeLib};
use crate::*;
use std::time::{Duration, Instant};

const SN: u64 = 0x3652_DC2D_6A7E_D4BD;
const SN2: u64 = 0x0123_4567_89AB_CDEF;
const R6: &[(u32, bool)] = &[
    (192_000, true),
    (256_000, true),
    (384_000, true),
    (512_000, false),
    (650_000, true),
    (768_000, false),
    (1_024_000, false),
    (1_475_000, false),
];
const OLD: &[(u32, bool)] = &[(192_000, true), (384_000, true), (768_000, false), (912_000, false)];
/// 20 m as the skimmer skims it.
const TWENTY: (f64, f64) = (13.998e6, 14.105e6);

fn approx(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-12)
}

fn amplitude_at(x: &[Complex32], f: f64, rate: f64, from: usize) -> f64 {
    if x.len() <= from {
        return 0.0;
    }
    let mut acc = num_complex::Complex64::new(0.0, 0.0);
    for (k, s) in x.iter().enumerate().skip(from) {
        let s = num_complex::Complex64::new(s.re as f64, s.im as f64);
        acc += s * num_complex::Complex64::from_polar(1.0, -2.0 * std::f64::consts::PI * f * k as f64 / rate);
    }
    acc.norm() / (x.len() - from) as f64
}

fn wait_for(mut ok: impl FnMut() -> bool, seconds: f64) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(seconds);
    while Instant::now() < end {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    ok()
}

/// Blocks for `seconds` (or until `n` samples), in order.
fn take(s: &Stream, seconds: f64, n: usize) -> Vec<Block> {
    let rx = s.blocks();
    let end = Instant::now() + Duration::from_secs_f64(seconds);
    let mut out = Vec::new();
    let mut got = 0;
    while Instant::now() < end && got < n {
        if let Ok(b) = rx.recv_timeout(Duration::from_millis(50)) {
            got += b.iq.len();
            out.push(b);
        }
    }
    out
}

fn samples(blocks: &[Block]) -> Vec<Complex32> {
    blocks.iter().flat_map(|b| b.iq.iter().copied()).collect()
}

fn quick() -> Options {
    Options { silence: Duration::from_secs(1), ..Options::default() }
}

fn device(serial: u64) -> Device {
    Device { serial: serial_text(serial), model: MODEL.into(), rates: R6.to_vec(), ..Default::default() }
}

fn twenty() -> Window {
    plan(R6, TWENTY.0, TWENTY.1).unwrap()
}

// --- The plan ---------------------------------------------------------------------------------------------------

#[test]
fn the_slowest_rate_that_holds_the_span() {
    // 107 kHz: 192 kS/s (154 kHz), low IF, centred on it.
    let w = twenty();
    assert_eq!(w.sample_rate(), 192_000);
    assert_eq!(w.rate, 192_000.0);
    assert!(w.low_if());
    assert_eq!(w.dc_hz, None);
    assert_eq!(w.center_hz, 14_051_500.0);
    assert!(approx(w.usable_lo_hz, 14.0515e6 - 0.8 * 96_000.0, 1e-12));
    assert!(approx(w.usable_hi_hz, 14.0515e6 + 0.8 * 96_000.0, 1e-12));
    assert!(w.holds(TWENTY.0, TWENTY.1));
    // 10 m to 28.305: 305 kHz, 384 kS/s.
    let w = plan(R6, 28.0e6, 28.305e6).unwrap();
    assert_eq!(w.sample_rate(), 384_000);
    // The order the firmware gives them in doesn't matter.
    let mut rev = R6.to_vec();
    rev.reverse();
    assert_eq!(plan(&rev, TWENTY.0, TWENTY.1), Some(twenty()));
    // A span given high to low is the same span.
    assert_eq!(plan(R6, TWENTY.1, TWENTY.0), Some(twenty()));
}

#[test]
fn zero_if_keeps_its_dc_spike_off_the_span() {
    let w = window_for(TWENTY.0, TWENTY.1, &[(768_000, false)], &[TWENTY]).unwrap();
    assert_eq!(w.sample_rate(), 768_000);
    assert!(!w.low_if());
    let c = w.center_hz;
    assert_eq!(w.dc_hz, Some(c));
    assert!(c < TWENTY.0 - DC_GUARD_HZ || c > TWENTY.1 + DC_GUARD_HZ);
    assert!(w.usable_lo_hz <= TWENTY.0 && w.usable_hi_hz >= TWENTY.1);
    assert_eq!(c % 1e3, 0.0);
    // The nearest the middle: 20 kHz below the span (on the 1 kHz grid).
    assert_eq!(c, 13_977_000.0);
    assert!(w.holds(TWENTY.0, TWENTY.1));
    // A zero-IF window doesn't hold a span over its DC spike.
    assert!(!w.holds(13.97e6, 13.99e6));
    // Too wide to keep the spike clear at this rate: the next rate.
    let w = plan(&[(192_000, false), (768_000, false)], 14.0e6, 14.1e6).unwrap();
    assert_eq!(w.sample_rate(), 768_000);
}

#[test]
fn too_wide_or_beyond_31_mhz() {
    // Older firmware: 912 kS/s at most, so not 1 MHz; R6 said.
    assert_eq!(window_for(14.0e6, 15.0e6, OLD, &[(14.0e6, 15.0e6)]), None);
    let e = plan_why(OLD, 14.0e6, 15.0e6).unwrap_err();
    assert_eq!(e, Error::TooWide { width_hz: 1e6, fastest: 912_000 });
    assert!(e.to_string().contains("firmware R6"), "{e}");
    assert!(e.refused());
    // R6's zero-IF 1475 kS/s holds 550 kHz with its DC spike clear (the span and the guard on one side of it:
    // 570 kHz at most); 1 MHz is too wide for any firmware then, and R6 isn't offered as the way.
    let w = plan(R6, 14.0e6, 14.55e6).unwrap();
    assert_eq!(w.sample_rate(), 1_475_000);
    assert!(w.holds(14.0e6, 14.55e6));
    assert_eq!(plan(R6, 14.0e6, 14.6e6), None);
    let e = plan_why(R6, 14.0e6, 15.0e6).unwrap_err();
    assert!(!e.to_string().contains("firmware R6"), "{e}");
    // Beyond its HF input.
    let e = plan_why(R6, 50.0e6, 50.2e6).unwrap_err();
    assert!(matches!(e, Error::BeyondHf { .. }));
    assert!(e.to_string().contains("beyond the HF+'s 31 MHz"), "{e}");
    assert_eq!(plan(R6, 50.0e6, 50.2e6), None);
    // No rates said: nothing holds anything.
    assert_eq!(plan(&[], TWENTY.0, TWENTY.1), None);
}

#[test]
fn a_window_moved_keeps_its_rate() {
    let w = twenty().recentred(7.1e6);
    assert_eq!(w.sample_rate(), 192_000);
    assert_eq!(w.center_hz, 7.1e6);
    assert!(approx(w.usable_hi_hz - w.usable_lo_hz, 153_600.0, 1e-9));
    let z = Window::at(768_000, false, 10e6);
    assert_eq!(z.dc_hz, Some(10e6));
}

// --- Serials, gains, capabilities ---------------------------------------------------------------------------------

#[test]
fn serials() {
    assert_eq!(parse_serial("3652DC2D6A7ED4BD"), Some(SN));
    assert_eq!(parse_serial("0x3652dc2d6a7ed4bd"), Some(SN));
    assert_eq!(parse_serial("any"), Some(0));
    assert_eq!(parse_serial(""), Some(0));
    assert_eq!(parse_serial("xyz"), None);
    assert_eq!(parse_serial("3652DC2D6A7ED4BD00"), None);
    assert_eq!(parse_serial("0"), None);
    assert_eq!(serial_text(SN), "3652DC2D6A7ED4BD");
    assert_eq!(serial_text(0x12), "0000000000000012");
    assert_eq!(serial_text(0), "any");
}

#[test]
fn gains() {
    let g = Gain::parse("agc").unwrap();
    assert!(g.agc && !g.low_threshold && !g.preamp);
    assert_eq!(g, Gain::default());
    let g = Gain::parse("agc:low+preamp").unwrap();
    assert!(g.agc && g.low_threshold && g.preamp);
    let g = Gain::parse("18").unwrap();
    assert!(!g.agc && g.att_db == 18 && !g.preamp);
    assert_eq!(g.att_index(), 3);
    assert!(Gain::parse("0+preamp").unwrap().preamp);
    assert_eq!(Gain::parse("17"), None);
    assert_eq!(Gain::parse("54"), None);
    assert_eq!(Gain::parse("agc+lna"), None);
    assert_eq!(Gain::parse("12+preamp").unwrap().to_string(), "attenuator 12 dB, fixed, preamp on");
    assert_eq!(Gain::default().to_string(), "its AGC");
    assert_eq!(Gain::parse("agc:low").unwrap().to_string(), "its AGC, threshold low");
    // The gain ahead of the ADC as far as known.
    assert_eq!(Gain::default().gain_db(), 0.0);
    assert_eq!(Gain::parse("18+preamp").unwrap().gain_db(), -18.0);
    assert_eq!(Gain::parse("0+preamp").unwrap().gain_db(), 0.0);
    // One it can't take.
    let bad = Gain { agc: false, att_db: 17, ..Gain::default() };
    assert!(matches!(bad.validate(), Err(Error::Settings(_))));
    assert!(Gain { agc: true, att_db: 17, ..Gain::default() }.validate().is_ok());
}

#[test]
fn gains_as_json() {
    let g = Gain::parse("24+preamp").unwrap();
    let j = serde_json::to_string(&g).unwrap();
    assert_eq!(j, r#"{"agc":false,"low_threshold":false,"att_db":24,"preamp":true}"#);
    assert_eq!(serde_json::from_str::<Gain>(&j).unwrap(), g);
    // Fields left out take the default's.
    assert_eq!(serde_json::from_str::<Gain>("{}").unwrap(), Gain::default());
    assert_eq!(serde_json::from_str::<Gain>(r#"{"preamp":true}"#).unwrap(), Gain { preamp: true, ..Gain::default() });
}

#[test]
fn capabilities_for_a_page() {
    let c = device(SN).capabilities();
    assert_eq!(c.model, "Airspy HF+");
    assert_eq!(c.att_steps_db, vec![0, 6, 12, 18, 24, 30, 36, 42, 48]);
    assert!(c.agc && c.preamp);
    assert_eq!(c.agc_thresholds, vec!["high", "low"]);
    assert_eq!(c.rates.len(), 8);
    assert_eq!(c.rates[0], RateInfo { rate: 192_000, low_if: true, usable_hz: 153_600.0 });
    assert!(approx(c.max_span_hz, 1_180_000.0, 1e-12));
    assert_eq!(c.hi_hz, 31e6);
    assert!(!c.firmware_r6_wider);
    let old = Device { rates: OLD.to_vec(), ..device(SN) };
    assert!(old.capabilities().firmware_r6_wider);
    let j = serde_json::to_value(&c).unwrap();
    assert_eq!(j["att_steps_db"][8], 48);
    assert_eq!(j["rates"][7]["rate"], 1_475_000);
    // Every step a gain can take is one the attenuator lists.
    for db in &c.att_steps_db {
        assert!(Gain { agc: false, att_db: *db, ..Gain::default() }.validate().is_ok());
    }
}

#[test]
fn vendored_sources_unchanged() {
    use sha2::{Digest, Sha256};
    let sha256_hex = |b: &[u8]| -> String { Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect() };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor");
    for (file, want) in crate::vendor_sha256::VENDORED {
        let bytes = std::fs::read(root.join(file)).unwrap();
        assert_eq!(sha256_hex(&bytes), *want, "{file}");
    }
    assert!(crate::vendor_sha256::VENDORED.iter().any(|(f, _)| f.ends_with("airspyhf.c")));
    assert!(crate::vendor_sha256::VENDORED.iter().any(|(f, _)| f.ends_with("darwin_usb.c")));
}

#[test]
fn the_built_in_library_is_the_one_vendored() {
    let lib = Library::system();
    assert_eq!(lib.version(), "1.8.1");
    assert_eq!(lib.api().libusb_version(), "1.0.30");
}

// --- The stream ------------------------------------------------------------------------------------------------

#[test]
fn a_tone_in_its_stream_set_as_asked() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    fk.set_tones(&[(14.040e6, 0.05)]);
    let lib = fk.library();
    let s = Stream::open_in(&lib, &device(SN), &twenty(), &Gain::default(), &quick()).unwrap();
    {
        let st = fk.state();
        assert_eq!(st.rate, 192_000);
        assert_eq!(st.freq, 14_051_500.0);
        assert_eq!(st.agc, 1);
        assert_eq!(st.threshold, 1);
        assert_eq!(st.lna, 0);
        assert_eq!(st.lib_dsp, 1);
    }
    assert_eq!(s.rate(), 192_000.0);
    let blocks = take(&s, 10.0, 192_000);
    let x = samples(&blocks);
    assert!(x.len() >= 192_000);
    let a = amplitude_at(&x, 14.040e6 - 14.0515e6, 192_000.0, 19_200);
    assert!(approx(a, 0.05, 0.02), "{a}");
    // Numbered without a break, each labelled with its centre, gain and rate; only the first a discontinuity.
    assert_eq!(blocks[0].first_sample, 0);
    assert!(blocks[0].discontinuity);
    for p in blocks.windows(2) {
        assert_eq!(p[1].first_sample, p[0].first_sample + p[0].iq.len() as u64);
        assert!(!p[1].discontinuity);
    }
    for b in &blocks {
        assert_eq!(b.iq.len(), BLOCK);
        assert_eq!(b.center_hz, 14_051_500.0);
        assert_eq!(b.gain_db, 0.0);
        assert_eq!(b.rate, 192_000.0);
        assert!(!b.overload);
    }
    assert!(wait_for(|| s.status().measured_rate > 0.0, 2.0));
    let st = s.status();
    assert_eq!(st.serial, "3652DC2D6A7ED4BD");
    assert_eq!(st.firmware, "R6.0.1");
    assert_eq!(st.window.unwrap().sample_rate(), 192_000);
    assert!(approx(st.measured_rate, 192_000.0, 0.05), "{}", st.measured_rate);
    assert!(st.level_dbfs > -40.0, "{}", st.level_dbfs);
    assert!(st.streaming && !st.removed);
    assert_eq!((st.dropped, st.queue_dropped, st.gaps, st.restarts), (0, 0, 0, 0));
    assert_eq!(s.device().rates, R6.to_vec());
    s.close();
    assert_eq!(fk.open_now(), 0);
    assert!(!fk.streaming());
}

#[test]
fn its_attenuator_fixed_and_the_preamp_on() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    let g = Gain::parse("18+preamp").unwrap();
    let s = Stream::open_in(&fk.library(), &device(SN), &twenty(), &g, &quick()).unwrap();
    {
        let st = fk.state();
        assert_eq!((st.agc, st.att, st.lna), (0, 3, 1));
    }
    assert_eq!(take(&s, 5.0, 1)[0].gain_db, -18.0);
    assert_eq!(s.status().gain_db, -18.0);
    // Its AGC, threshold low, live.
    s.set_gain(&Gain::parse("agc:low").unwrap()).unwrap();
    {
        let st = fk.state();
        assert_eq!((st.agc, st.threshold, st.lna), (1, 0, 0));
    }
    // A block taken after the change says its gain.
    let _ = take(&s, 0.3, usize::MAX);
    assert_eq!(take(&s, 5.0, 1)[0].gain_db, 0.0);
    // One it can't take: refused, nothing changed.
    let e = s.set_gain(&Gain { agc: false, att_db: 50, ..Gain::default() }).unwrap_err();
    assert!(matches!(e, Error::Settings(_)));
    assert_eq!(fk.state().agc, 1);
}

#[test]
fn a_full_scale_tone_is_an_overload() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    fk.set_tones(&[(14.040e6, 0.999)]);
    let s = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &quick()).unwrap();
    assert!(take(&s, 5.0, 1)[0].overload);
}

#[test]
fn which_hf_the_only_one_one_named_one_in_use() {
    let any = Device { serial: String::new(), ..device(SN) };
    // None.
    let fk = FakeLib::new();
    let e = Stream::open_in(&fk.library(), &any, &twenty(), &Gain::default(), &quick()).err().unwrap();
    assert!(e.to_string().contains("no Airspy HF+ found"), "{e}");
    // The only one, unnamed.
    fk.add(FakeDevice::new(SN));
    let s = Stream::open_in(&fk.library(), &any, &twenty(), &Gain::default(), &quick()).unwrap();
    assert_eq!(s.status().serial, "3652DC2D6A7ED4BD");
    drop(s);
    // Two, none named: refused, both said.
    fk.add(FakeDevice::new(SN2));
    let e = Stream::open_in(&fk.library(), &any, &twenty(), &Gain::default(), &quick()).err().unwrap();
    assert!(e.refused());
    assert!(e.to_string().contains("3652DC2D6A7ED4BD") && e.to_string().contains("0123456789ABCDEF"), "{e}");
    // Named, and there.
    let s = Stream::open_in(&fk.library(), &device(SN2), &twenty(), &Gain::default(), &quick()).unwrap();
    assert_eq!(s.status().serial, "0123456789ABCDEF");
    drop(s);
    // One named that isn't there: those that are said.
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN2));
    let e = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &quick()).err().unwrap();
    assert!(e.to_string().contains("there are 0123456789ABCDEF"), "{e}");
    // In use by another program.
    let fk = FakeLib::new();
    fk.add(FakeDevice { busy: true, ..FakeDevice::new(SN) });
    let e = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &quick()).err().unwrap();
    assert_eq!(e, Error::InUse("3652DC2D6A7ED4BD".into()));
    assert!(e.to_string().contains("another program has it"), "{e}");
    // Not a serial at all.
    let bad = Device { serial: "xyz".into(), ..device(SN) };
    assert!(matches!(
        Stream::open_in(&fk.library(), &bad, &twenty(), &Gain::default(), &quick()),
        Err(Error::Settings(_))
    ));
}

#[test]
fn firmware_too_old_for_the_window() {
    let fk = FakeLib::new();
    fk.add(FakeDevice { rates: OLD.to_vec(), firmware: "R4.0.8".into(), ..FakeDevice::new(SN) });
    let w = plan(R6, 14.0e6, 14.55e6).unwrap();
    assert_eq!(w.sample_rate(), 1_475_000);
    // The device as listed (its rates known): refused before opening.
    let listed = Device { rates: OLD.to_vec(), ..device(SN) };
    let e = Stream::open_in(&fk.library(), &listed, &w, &Gain::default(), &quick()).err().unwrap();
    assert_eq!(e, Error::RateNotOffered { rate: 1_475_000, fastest: 912_000 });
    assert!(e.to_string().contains("firmware R6"), "{e}");
    assert_eq!(fk.opens(), 0);
    // Its rates not known: found out on opening it, the same.
    let unlisted = Device { rates: Vec::new(), ..device(SN) };
    let e = Stream::open_in(&fk.library(), &unlisted, &w, &Gain::default(), &quick()).err().unwrap();
    assert!(e.refused() && e.to_string().contains("firmware R6"), "{e}");
    assert_eq!(fk.open_now(), 0);
}

#[test]
fn samples_lost_by_the_library() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    let s = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &quick()).unwrap();
    let mut blocks = take(&s, 5.0, 3 * BLOCK);
    fk.drop_next(4096);
    assert!(wait_for(|| s.status().gaps > 0, 5.0));
    let st = s.status();
    assert_eq!((st.gaps, st.dropped, st.restarts), (1, 4096, 0));
    // The block after the loss: its number moved on by what was lost, and a discontinuity; the others continuous.
    blocks.extend(take(&s, 0.5, usize::MAX));
    let mut seen = 0;
    for p in blocks.windows(2) {
        if p[1].discontinuity {
            assert_eq!(p[1].first_sample, p[0].first_sample + p[0].iq.len() as u64 + 4096);
            seen += 1;
        } else {
            assert_eq!(p[1].first_sample, p[0].first_sample + p[0].iq.len() as u64);
        }
    }
    assert_eq!(seen, 1);
}

#[test]
fn blocks_lost_to_a_full_channel() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    let opts = Options { queue_blocks: 2, ..quick() };
    let s = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &opts).unwrap();
    // Nothing read for a while: the channel fills.
    assert!(wait_for(|| s.status().queue_dropped > 0, 5.0));
    let rx = s.blocks();
    let a = rx.recv().unwrap();
    let b = rx.recv().unwrap();
    assert_eq!(b.first_sample, a.first_sample + a.iq.len() as u64);
    let c = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(c.discontinuity);
    assert!(c.first_sample > b.first_sample + b.iq.len() as u64);
    let st = s.status();
    assert!(st.queue_dropped >= BLOCK as u64);
    assert_eq!(st.queue_dropped % BLOCK as u64, 0);
    assert_eq!(st.dropped, 0);
    assert!(st.gaps >= 1);
}

#[test]
fn silent_it_is_opened_again() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    let s = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &quick()).unwrap();
    let _ = take(&s, 5.0, BLOCK);
    let starts = fk.starts();
    fk.set_silent(true);
    assert!(wait_for(|| s.status().restarts > 0, 5.0));
    assert!(s.status().last_error.contains("sent nothing"), "{}", s.status().last_error);
    fk.set_silent(false);
    assert!(wait_for(|| fk.starts() > starts, 5.0));
    assert!(wait_for(|| s.status().streaming && s.status().last_error.is_empty(), 5.0));
    assert!(!s.status().removed);
    // The new session's first block: a discontinuity, numbered on by the time missed.
    let rx = s.blocks();
    let mut last = 0;
    let found = wait_for(
        || {
            while let Ok(b) = rx.try_recv() {
                if b.discontinuity && b.first_sample > 0 {
                    last = b.first_sample;
                    return true;
                }
            }
            false
        },
        5.0,
    );
    assert!(found);
    assert!(last > 192_000 / 2, "{last}");
    assert_eq!(fk.open_now(), 1);
}

#[test]
fn unplugged_and_back() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    let s = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &quick()).unwrap();
    let _ = take(&s, 5.0, BLOCK);
    fk.set_gone(true);
    assert!(wait_for(|| s.status().restarts > 0, 5.0));
    let st = s.status();
    assert!(st.removed);
    assert!(st.last_error.contains("unplugged"), "{}", st.last_error);
    assert!(wait_for(|| s.status().last_error.contains("no HF+ 3652DC2D6A7ED4BD found"), 5.0));
    assert!(s.status().removed);
    fk.set_gone(false);
    assert!(wait_for(|| s.status().streaming, 10.0));
    assert!(!s.status().removed);
}

#[test]
fn retuned_live_at_the_same_rate() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    fk.set_tones(&[(14.080e6, 0.1)]);
    let s = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &quick()).unwrap();
    let _ = take(&s, 5.0, BLOCK);
    let starts = fk.starts();
    let w = twenty().recentred(14.075e6);
    s.retune(&w).unwrap();
    assert_eq!(fk.state().freq, 14.075e6);
    assert_eq!(fk.starts(), starts);
    // Blocks from now on say the new centre, and the tone is where it should be against it.
    let _ = take(&s, 0.2, usize::MAX);
    let blocks = take(&s, 5.0, 96_000);
    assert!(blocks.iter().all(|b| b.center_hz == 14.075e6 && !b.discontinuity));
    let a = amplitude_at(&samples(&blocks), 14.080e6 - 14.075e6, 192_000.0, 0);
    assert!(approx(a, 0.1, 0.05), "{a}");
    assert_eq!(s.status().restarts, 0);
}

#[test]
fn retuned_to_another_rate_starts_again() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    let s = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &quick()).unwrap();
    let rx = s.blocks();
    let _ = take(&s, 5.0, BLOCK);
    let starts = fk.starts();
    // 350 kHz: 650 kS/s (low IF, 520 kHz).
    let w = plan(R6, 14.0e6, 14.35e6).unwrap();
    assert_eq!(w.sample_rate(), 650_000);
    s.retune(&w).unwrap();
    assert_eq!(s.rate(), 650_000.0);
    assert!(wait_for(|| fk.starts() > starts && fk.state().rate == 650_000, 5.0));
    assert_eq!(fk.state().freq, w.center_hz);
    let found = wait_for(
        || {
            while let Ok(b) = rx.try_recv() {
                if b.rate == 650_000.0 {
                    assert!(b.discontinuity);
                    assert_eq!(b.center_hz, w.center_hz);
                    return true;
                }
            }
            false
        },
        5.0,
    );
    assert!(found);
    assert_eq!(s.status().restarts, 0);
    assert!(s.status().last_error.is_empty());
    // A rate it doesn't offer: refused, the stream as it was.
    let e = s.retune(&Window::at(300_000, true, 14e6)).unwrap_err();
    assert!(matches!(e, Error::RateNotOffered { rate: 300_000, .. }));
    assert_eq!(s.rate(), 650_000.0);
}

#[test]
fn listed_while_streaming_here() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    fk.add(FakeDevice { firmware: "R4.0.8".into(), rates: OLD.to_vec(), ..FakeDevice::new(SN2) });
    let lib = fk.library();
    let all = lib.devices().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].serial, "3652DC2D6A7ED4BD");
    assert_eq!(all[0].model, "Airspy HF+");
    assert_eq!(all[0].firmware, "R6.0.1");
    assert_eq!(all[0].rates, R6.to_vec());
    assert_eq!(all[1].firmware, "R4.0.8");
    assert_eq!(all[1].fastest(), 912_000);
    assert!(!all[0].in_use);
    assert_eq!(fk.open_now(), 0);
    // Streaming one: listed from what its stream found, not opened again.
    let s = Stream::open_in(&lib, &all[0], &twenty(), &Gain::default(), &quick()).unwrap();
    let opens = fk.opens();
    let all = lib.devices().unwrap();
    assert_eq!(fk.opens(), opens + 1); // (only the other)
    assert!(all[0].in_use && all[0].streaming_here);
    assert_eq!(all[0].firmware, "R6.0.1");
    assert!(!all[1].in_use);
    // (listing the other didn't disturb the stream)
    assert!(wait_for(|| s.status().streaming, 1.0));
    let n = s.status().samples;
    assert!(wait_for(|| s.status().samples > n, 1.0));
    assert_eq!(s.status().restarts, 0);
    // The check doesn't stream from it again.
    let c =
        check_with(&lib, Some(&StreamTest { serial: "3652DC2D6A7ED4BD".into(), seconds: 0.2, ..Default::default() }));
    assert_eq!(step(&c, "Stream").state, StepState::Skip);
    assert!(step(&c, "Stream").detail.contains("streaming in this program"));
    assert!(step(&c, "Devices").detail.contains("(streaming here)"));
    s.close();
    assert!(!lib.devices().unwrap()[0].in_use);
    // In use by another program.
    fk.state().devices[1].busy = true;
    let all = lib.devices().unwrap();
    assert!(all[1].in_use && !all[1].streaming_here);
    assert!(all[1].detail.contains("another program"));
    assert!(all[1].firmware.is_empty() && all[1].rates.is_empty());
    // The library couldn't list at all.
    fk.state().list_fails = true;
    assert!(matches!(lib.devices(), Err(Error::Usb(_))));
}

#[test]
fn closed_the_channel_ends() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    let s = Stream::open_in(&fk.library(), &device(SN), &twenty(), &Gain::default(), &quick()).unwrap();
    let rx = s.blocks();
    let _ = take(&s, 5.0, BLOCK);
    let closes = fk.closes();
    s.close();
    assert!(fk.closes() > closes);
    // What was queued, then the end.
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(_) => assert!(Instant::now() < end),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => panic!("not ended"),
        }
    }
}

// --- The check -------------------------------------------------------------------------------------------------

fn step<'a>(c: &'a Check, what: &str) -> &'a Step {
    c.step(what).unwrap_or_else(|| panic!("no step {what}: {}", c.text()))
}

#[test]
fn check_nothing_on_usb() {
    let fk = FakeLib::new();
    let c = check_with(&fk.library(), None);
    assert!(!c.ok());
    assert_eq!(step(&c, "USB").state, StepState::Fail);
    assert!(step(&c, "USB").detail.contains("03EB:800C"));
    assert!(step(&c, "Library").detail.contains("libairspyhf 1.8.1"));
    assert!(step(&c, "Library").detail.contains("libusb 1.0.30"));
    assert_eq!(step(&c, "Devices").state, StepState::Skip);
    assert!(c.text().contains("[XX] USB: no Airspy HF+ (03EB:800C) on USB"));
    assert!(c.text().ends_with("Not working yet: see the first step marked XX.\n"));
    // With a stream asked for: nothing to stream from.
    let c = check_with(&fk.library(), Some(&StreamTest::default()));
    assert_eq!(step(&c, "Stream").state, StepState::Skip);
}

#[test]
fn check_on_usb_but_the_library_cannot_open_it() {
    let fk = FakeLib::new();
    fk.state().usb = Some(vec![UsbHf { location: "bus 1 device 5".into(), node: true, driver: String::new() }]);
    let c = check_with(&fk.library(), None);
    assert_eq!(step(&c, "USB").state, StepState::Ok);
    assert!(step(&c, "USB").detail.contains("bus 1 device 5"));
    let d = step(&c, "Devices");
    assert_eq!(d.state, StepState::Fail);
    assert!(d.detail.contains("lists 0 of the 1"));
    if cfg!(target_os = "linux") {
        assert!(d.fix.contains("MODE:=\"0666\""), "{}", d.fix);
        assert!(d.fix.contains("52-airspyhf.rules"));
    } else if cfg!(target_os = "macos") {
        assert!(d.fix.contains("Unplug it"));
    } else {
        assert!(d.fix.contains("WinUSB"));
    }
}

#[test]
fn check_the_usb_layer_per_platform() {
    // Windows: another driver than WinUSB on it.
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    fk.state().usb =
        Some(vec![UsbHf { location: "Port_#0002.Hub_#0001".into(), node: true, driver: "usbccgp".into() }]);
    let c = check_with(&fk.library(), None);
    let u = step(&c, "USB");
    assert_eq!(u.state, StepState::Fail);
    assert!(u.detail.contains("(driver usbccgp)"));
    assert!(u.fix.contains("Zadig") && u.fix.contains("WinUSB"));
    // WinUSB (any case): fine.
    fk.state().usb = Some(vec![UsbHf { location: "Port_#0002".into(), node: true, driver: "WINUSB".into() }]);
    assert_eq!(step(&check_with(&fk.library(), None), "USB").state, StepState::Ok);
    // Linux in a container without the host's USB nodes.
    fk.state().usb = Some(vec![UsbHf { location: "bus 3 device 9".into(), node: false, driver: String::new() }]);
    let c = check_with(&fk.library(), None);
    assert_eq!(step(&c, "USB").state, StepState::Fail);
    assert!(step(&c, "USB").fix.contains("/dev/bus/usb"));
    // The USB couldn't be looked at: said, not a failure.
    fk.state().usb_how = Some("libusb could not start (no USB here?)".into());
    let c = check_with(&fk.library(), None);
    assert_eq!(step(&c, "USB").state, StepState::Info);
    assert!(c.ok());
    // The library couldn't list: the devices step fails saying so.
    fk.state().list_fails = true;
    let c = check_with(&fk.library(), None);
    assert_eq!(step(&c, "Devices").state, StepState::Fail);
    assert!(step(&c, "Devices").detail.contains("libusb would not start"));
}

#[test]
fn check_one_in_use_one_on_old_firmware() {
    let fk = FakeLib::new();
    fk.add(FakeDevice { busy: true, ..FakeDevice::new(SN2) });
    let c = check_with(&fk.library(), None);
    let d = step(&c, "Devices");
    assert_eq!(d.state, StepState::Warn);
    assert!(d.detail.contains("0123456789ABCDEF: in use"));
    assert!(d.fix.contains("another program has it"));
    // Asked to stream from it: fails saying it is in use.
    let c = check_with(&fk.library(), Some(&StreamTest::default()));
    assert_eq!(step(&c, "Stream").state, StepState::Fail);

    let fk = FakeLib::new();
    fk.add(FakeDevice {
        firmware: "R4.0.8".into(),
        rates: vec![(192_000, true), (768_000, false), (912_000, false)],
        ..FakeDevice::new(SN)
    });
    let c = check_with(&fk.library(), None);
    assert!(c.ok());
    let d = step(&c, "Devices");
    assert_eq!(d.state, StepState::Info);
    assert!(d.detail.contains("R4.0.8"));
    assert!(d.detail.contains("192, 768, 912 kS/s"));
    assert!(d.fix.contains("R6"));
    assert!(c.text().ends_with("The HF+ works.\n"));
}

#[test]
fn check_a_short_stream_and_its_level() {
    let fk = FakeLib::new();
    fk.add(FakeDevice::new(SN));
    fk.set_tones(&[(14.05e6 + 3e3, 0.1)]);
    let t = StreamTest { seconds: 1.0, ..StreamTest::default() };
    let c = check_with(&fk.library(), Some(&t));
    assert!(c.ok(), "{}", c.text());
    let s = step(&c, "Stream");
    assert_eq!(s.state, StepState::Ok, "{}", c.text());
    assert!(s.detail.contains("3652DC2D6A7ED4BD, 14.050 MHz"), "{}", s.detail);
    assert!(s.detail.contains("192 kS/s set"));
    assert!(approx(c.rate, 192_000.0, 0.1), "{}", c.rate);
    assert!(c.level_dbfs > -30.0, "{}", c.level_dbfs);
    assert_eq!(c.dropped, 0);
    assert_eq!(fk.open_now(), 0);
    // Named and not there: skipped, said.
    let t = StreamTest { serial: "0123456789ABCDEF".into(), seconds: 0.2, ..StreamTest::default() };
    let c = check_with(&fk.library(), Some(&t));
    assert_eq!(step(&c, "Stream").state, StepState::Skip);
    assert!(step(&c, "Stream").detail.contains("no HF+ 0123456789ABCDEF listed"));
    // Two and none named: the first not in use streams (the skimmer would refuse to choose).
    fk.add(FakeDevice::new(SN2));
    fk.state().devices[0].busy = true;
    let t = StreamTest { seconds: 0.5, ..StreamTest::default() };
    let c = check_with(&fk.library(), Some(&t));
    assert!(step(&c, "Stream").detail.starts_with("0123456789ABCDEF"), "{}", c.text());
    // As JSON for a page.
    let j = serde_json::to_value(&c).unwrap();
    assert_eq!(j["steps"][0]["what"], "USB");
    assert_eq!(j["steps"][2]["state"], "warn");
}
