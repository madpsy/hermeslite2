//! Streams through the pretend API (`fake.rs`), as ubersdr-skimmer's `tests/test_sdrplay.cpp` runs its radio: the
//! check layer by layer, a tone where it belongs, an RSPduo's tuner 2 alone, both its tuners (dual-tuner mode) and
//! a slave beside another program's master, the gain marked where the API marks it, overloads acknowledged, the
//! skimmer's AGC stepping, the device gone and back, lost samples, a stall, retunes, the front end set while
//! running, and the API opened and closed in pairs.

use crate::ffi;
use crate::stream::{SharedCount, Timing};
use crate::*;
use crossbeam_channel::Receiver;
use fake::{Fake, FakeDevice};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn sdr(f: &Arc<Fake>) -> Sdrplay {
    let mut s = Sdrplay::with_api(Arc::new(f.clone()));
    let c = s.ctx_mut();
    c.timing = Timing { silence_s: 0.5, start_timeout_s: 3.0, backoff_first_ms: 100, backoff_max_ms: 400 };
    c.usb = || Ok(vec![]);
    s
}

fn device(s: &Sdrplay, serial: &str, tuner: Option<u8>) -> Device {
    s.devices().unwrap().into_iter().find(|d| d.serial == serial && d.tuner == tuner).unwrap()
}

/// Blocks until `samples` have come (or `secs` pass).
fn take(rx: &Receiver<Block>, samples: usize, secs: f64) -> Vec<Block> {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    let mut out = Vec::new();
    let mut n = 0;
    while n < samples && Instant::now() < end {
        if let Ok(b) = rx.recv_timeout(Duration::from_millis(50)) {
            n += b.iq.len();
            out.push(b);
        }
    }
    out
}

fn drain(rx: &Receiver<Block>) {
    while rx.try_recv().is_ok() {}
}

fn wait_for(ok: impl Fn() -> bool, secs: f64) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    ok()
}

/// A tone's amplitude at `f` (Hz from the centre) in samples at `rate`.
fn amplitude_at(x: &[Complex32], f: f64, rate: f64) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (k, s) in x.iter().enumerate() {
        let ph = -2.0 * std::f64::consts::PI * f * k as f64 / rate;
        let (c, sn) = (ph.cos(), ph.sin());
        re += s.re as f64 * c - s.im as f64 * sn;
        im += s.re as f64 * sn + s.im as f64 * c;
    }
    (re * re + im * im).sqrt() / x.len() as f64
}

fn samples(blocks: &[Block]) -> Vec<Complex32> {
    blocks.iter().flat_map(|b| b.iq.iter().copied()).collect()
}

fn balanced(f: &Arc<Fake>) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    wait_for(|| f.opens.load(Relaxed) == f.closes.load(Relaxed), 2.0)
}

#[test]
fn the_check_says_which_layer_fails() {
    // The service not answering.
    let f = Fake::new();
    f.world.lock().open_error = ffi::SERVICE_NOT_RESPONDING;
    let r = sdr(&f).check_with(None);
    assert!(!r.ok());
    assert_eq!(r.steps[1].state, StepState::Ok);
    assert_eq!(r.steps[1].detail, "(the tests' pretend API)");
    assert_eq!(r.steps[2].state, StepState::Fail);
    assert!(r.steps[2].detail.contains("ServiceNotResponding"), "{}", r.steps[2].detail);
    assert!(!r.steps[2].fix.is_empty());
    assert_eq!(r.steps[3].state, StepState::Skip);
    // No USB looked at in tests: no devices, and none on USB either.
    let f = Fake::new();
    let mut s = sdr(&f);
    s.ctx_mut().usb = || Err("not here".into());
    let r = s.check();
    assert_eq!(r.steps[0].state, StepState::Info);
    assert_eq!(r.steps[2].state, StepState::Ok);
    assert_eq!(r.steps[2].detail, "answering, API 3.15");
    assert_eq!(r.steps[3].state, StepState::Fail);
    assert_eq!(r.steps[4].state, StepState::Skip);
    assert!(r.text().contains("Not working yet: see the first step marked XX."));
    // On USB but not listed: another program may have it.
    let f = Fake::new();
    let mut s = sdr(&f);
    s.ctx_mut().usb = || Ok(usb::parse_ioreg("+-o RSPduo\n  \"idVendor\" = 7671\n  \"idProduct\" = 12320\n"));
    let r = s.check_with(None);
    assert_eq!(r.steps[0].detail, "RSPduo (1df7:3020), firmware loaded");
    assert_eq!(r.steps[3].detail, "the API lists none of the 1 RSP on USB");
    assert!(r.steps[3].fix.contains("Another program may have it"));
    // Too old.
    let f = Fake::new();
    f.world.lock().version = 3.13;
    let r = sdr(&f).check_with(None);
    assert_eq!(r.steps[2].state, StepState::Fail);
    assert!(r.steps[2].detail.contains("3.13: 3.15 or newer"), "{}", r.steps[2].detail);
    // The library and the service not one version.
    let f = Fake::new();
    f.world.lock().version_error = ffi::INVALID_SERVICE_VERSION;
    assert!(sdr(&f).check_with(None).steps[2].detail.contains("different versions"));
    assert!(balanced(&f));
}

#[test]
fn the_check_lists_an_rspduo_and_streams_its_tuner_2() {
    let f = Fake::new();
    f.add(FakeDevice::duo("2404000001"));
    f.world.lock().tones = vec![(14.06e6, 0.1)];
    let r = sdr(&f).check_with(Some(StreamTest { tuner: 2, seconds: 1.5, ..Default::default() }));
    assert_eq!(r.steps[3].state, StepState::Ok, "{}", r.text());
    assert!(r.steps[3].detail.contains("RSPduo 2404000001 tuner 1 (tuners 1 and 2 free)"), "{}", r.steps[3].detail);
    assert_eq!(r.steps.len(), 5);
    assert_ne!(r.steps[4].state, StepState::Fail, "{}", r.text());
    let st = r.stream.as_ref().unwrap_or_else(|| panic!("{}", r.text()));
    assert_eq!(st.device, "RSPduo 2404000001 tuner 2");
    assert!((st.measured_rate - 2e6).abs() < 0.05 * 2e6, "{}", st.measured_rate);
    assert_eq!(st.rate, 2e6);
    assert!(r.ok());
    assert!(r.text().contains("The SDRplay API works and sees its RSPs."));
    assert!(balanced(&f));
}

#[test]
fn the_check_warns_when_another_program_has_the_rspduo_as_master() {
    let f = Fake::new();
    f.add(FakeDevice { tuner: ffi::TUNER_B, duo_modes: ffi::RSPDUO_MODE_SLAVE, duo_fs: 6e6, ..FakeDevice::duo("D1") });
    let r = sdr(&f).check_with(None);
    assert_eq!(r.steps[3].state, StepState::Warn);
    assert!(r.steps[3].detail.contains("free only as a slave"), "{}", r.steps[3].detail);
    assert!(r.steps[3].fix.contains("Close the program"));
}

#[test]
fn a_tone_comes_out_where_it_belongs_and_the_rsp_is_set_as_the_skimmer_sets_it() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    f.world.lock().tones = vec![(14.030e6, 0.05), (18.080e6, 0.02)];
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    assert_eq!((d.model.as_str(), d.in_use), ("RSP1A", false));
    // 14.0-18.2 MHz: zero IF at 14 bits, centred (too wide to keep the DC off it).
    let w = s.plan(&d, 14.0e6, 18.2e6).unwrap();
    assert_eq!(w.format().name, "14 bits");
    let st = s.open(&d, &w, &Gain::default()).unwrap();
    assert_eq!(f.dev_params().fsFreq.fsHz, 6e6);
    assert_eq!(f.channel_a().tunerParams.ifType, ffi::IF_ZERO);
    assert_eq!(f.channel_a().tunerParams.bwType, 5000);
    assert_eq!(f.channel_a().ctrlParams.agc.enable, ffi::AGC_DISABLE);
    assert_eq!(f.dev_params().rsp1aParams.rfNotchEnable, 1);
    assert_eq!(f.dev_params().rsp1aParams.rfDabNotchEnable, 1);
    assert_eq!(st.rate(), 6e6);
    let rx = st.blocks();
    let b = take(&rx, 600_000, 5.0);
    assert!(b[0].gap, "the first block follows the start");
    for p in b.windows(2) {
        assert_eq!(p[1].first_sample, p[0].first_sample + p[0].iq.len() as u64);
        assert!(!p[1].gap);
    }
    assert_eq!(b[1].center_hz, w.center_hz);
    // The gain as the API said it: 100 - 40 - 6 x 2.
    assert_eq!(b[1].gain_db, 48.0);
    let x = samples(&b[1..]);
    assert!((amplitude_at(&x, 14.030e6 - w.center_hz, 6e6) - 0.05).abs() < 0.0005);
    assert!((amplitude_at(&x, 18.080e6 - w.center_hz, 6e6) - 0.02).abs() < 0.0005);
    assert!(amplitude_at(&x, 15.0e6 - w.center_hz, 6e6) < 1e-4);
    let status = st.status();
    assert!(status.streaming);
    assert_eq!((status.format.as_str(), status.antenna.as_str(), status.mode.as_str()), ("14 bits", "A", ""));
    assert_eq!(status.gain_db, 48.0);
    assert_eq!(status.lna_state, 2);
    // Marked as streaming here.
    let d2 = device(&s, "1A0001", None);
    assert!(d2.in_use);
    assert_eq!(d2.detail, "streaming here");
    assert!(matches!(s.open(&d, &w, &Gain::default()), Err(Error::InUse(_))));
    st.close();
    assert!(balanced(&f));
    assert!(!f.streaming());
    assert_eq!(f.world.lock().releases, 1);
}

#[test]
fn an_rspduos_tuner_2_alone_is_channel_b() {
    let f = Fake::new();
    f.add(FakeDevice::duo("D1"));
    f.world.lock().tones = vec![(7.020e6, 0.05), (14.040e6, 0.03)];
    let s = sdr(&f);
    let d = device(&s, "D1", Some(2));
    let w = s.plan(&d, 13.998e6, 14.105e6).unwrap();
    assert_eq!(w.format().name, "low IF");
    let st = s.open(&d, &w, &Gain::default()).unwrap();
    let sel = f.world.lock().selected.unwrap();
    assert_eq!((sel.tuner, sel.rspDuoMode), (ffi::TUNER_B, ffi::RSPDUO_MODE_SINGLE_TUNER));
    assert_eq!(f.channel_b().tunerParams.rfFreq.rfHz, 14.0515e6);
    assert_eq!(f.channel_b().tunerParams.ifType, ffi::IF_1_620);
    assert_eq!(st.status().mode, "single tuner");
    let b = take(&st.blocks(), 400_000, 5.0);
    let x = samples(&b[1..]);
    assert!((amplitude_at(&x, 14.040e6 - 14.0515e6, 2e6) - 0.03).abs() < 0.0003);
    // Hi-Z is tuner 1's.
    drop(st);
    let e = s.open(&d, &w, &Gain { antenna: Some(Antenna::HiZ), ..Gain::default() }).err().unwrap();
    assert!(e.to_string().contains("has no antenna hiz"), "{e}");
    assert!(balanced(&f));
}

#[test]
fn both_rspduo_tuners_run_in_dual_tuner_mode_and_one_closed_runs_the_other_alone() {
    let f = Fake::new();
    f.add(FakeDevice::duo("D1"));
    f.world.lock().tones = vec![(7.020e6, 0.05), (14.040e6, 0.03)];
    let s = sdr(&f);
    let d1 = device(&s, "D1", Some(1));
    let d2 = device(&s, "D1", Some(2));
    let w1 = s.plan(&d1, 6.998e6, 7.093e6).unwrap();
    let g1 = Gain { antenna: Some(Antenna::HiZ), ..Gain::default() };
    let t1 = s.open(&d1, &w1, &g1).unwrap();
    assert_eq!(f.world.lock().selected.unwrap().rspDuoMode, ffi::RSPDUO_MODE_SINGLE_TUNER);
    // Tuner 2 beside it: planned low IF only, and listed so.
    let d2 = Device { other_tuner_in_use: true, ..d2 };
    assert!(s.plan(&d2, 14.0e6, 16.0e6).is_none());
    let listed = device(&s, "D1", Some(2));
    assert!(listed.other_tuner_in_use && !listed.in_use);
    assert!(listed.detail.contains("dual-tuner mode"), "{}", listed.detail);
    assert_eq!(listed.options().max_span_hz, 1.4e6);
    // A wide window beside it is refused, saying why.
    let wide = plan_model(Model::RspDuo, 14.0e6, 16.0e6, false).unwrap();
    let e = s.open(&d2, &wide, &Gain::default()).err().unwrap();
    assert!(e.to_string().contains("dual-tuner mode"), "{e}");
    let w2 = s.plan(&d2, 13.998e6, 14.105e6).unwrap();
    let t2 = s.open(&d2, &w2, &Gain::default()).unwrap();
    let sel = f.world.lock().selected.unwrap();
    assert_eq!((sel.rspDuoMode, sel.rspDuoSampleFreq), (ffi::RSPDUO_MODE_DUAL_TUNER, 6e6));
    assert_eq!(f.channel_a().rspDuoTunerParams.tuner1AmPortSel, ffi::AMPORT_1);
    // Tuner 2 set again after Init (which gives it tuner 1's settings).
    assert_eq!(f.channel_b().tunerParams.rfFreq.rfHz, 14.0515e6);
    assert!(f.updates().iter().any(|u| u.0 == ffi::TUNER_B && u.1 & ffi::UPDATE_TUNER_FRF != 0));
    assert_eq!((t1.status().mode.as_str(), t2.status().mode.as_str()), ("dual tuner", "dual tuner"));
    assert_eq!(t1.status().antenna, "Hi-Z");
    let (r1, r2) = (t1.blocks(), t2.blocks());
    drain(&r1);
    let b1 = take(&r1, 300_000, 5.0);
    let b2 = take(&r2, 300_000, 5.0);
    let skip = |b: &[Block]| samples(&b[b.iter().position(|x| x.gap).map(|i| i + 1).unwrap_or(1)..]);
    assert!((amplitude_at(&skip(&b1), 7.020e6 - w1.center_hz, 2e6) - 0.05).abs() < 0.0005);
    assert!((amplitude_at(&skip(&b2), 14.040e6 - w2.center_hz, 2e6) - 0.03).abs() < 0.0005);
    assert!(amplitude_at(&skip(&b2), 7.020e6 - w2.center_hz, 2e6) < 1e-4);
    // Tuner 1 saw a gap where the session started again in dual-tuner mode.
    assert!(t1.status().restarts == 0);
    // Tuner 1 closed: tuner 2 alone, single-tuner mode, streaming on after a gap.
    drop(t1);
    let sel = f.world.lock().selected.unwrap();
    assert_eq!((sel.tuner, sel.rspDuoMode), (ffi::TUNER_B, ffi::RSPDUO_MODE_SINGLE_TUNER));
    drain(&r2);
    let b = take(&r2, 100_000, 5.0);
    assert!(!b.is_empty());
    assert_eq!(t2.status().mode, "single tuner");
    drop(t2);
    assert!(balanced(&f));
    assert!(!f.streaming());
}

#[test]
fn a_tuner_another_program_has_as_master_leaves_the_other_as_a_slave_at_its_rate() {
    let f = Fake::new();
    f.add(FakeDevice { tuner: ffi::TUNER_B, duo_modes: ffi::RSPDUO_MODE_SLAVE, duo_fs: 8e6, ..FakeDevice::duo("D1") });
    f.world.lock().tones = vec![(14.040e6, 0.03)];
    let s = sdr(&f);
    let d = device(&s, "D1", Some(2));
    assert!(d.slave);
    let w = s.plan(&d, 13.998e6, 14.105e6).unwrap();
    assert!(s.plan(&d, 13.0e6, 15.0e6).is_none());
    let st = s.open(&d, &w, &Gain::default()).unwrap();
    assert_eq!(f.world.lock().selected.unwrap().rspDuoMode, ffi::RSPDUO_MODE_SLAVE);
    // Low IF from the master's 8 MS/s: a 2.048 MHz IF, still 2 MS/s.
    assert_eq!(f.channel_b().tunerParams.ifType, ffi::IF_2_048);
    let status = st.status();
    assert_eq!((status.mode.as_str(), status.rate), ("slave", 2e6));
    let b = take(&st.blocks(), 300_000, 5.0);
    let x = samples(&b[1..]);
    assert!(
        (amplitude_at(&x, 14.040e6 - w.center_hz, 2e6) - 0.03).abs() < 0.0003,
        "(Q all zero if not down-converted)"
    );
    // Tuner 1 is the other program's.
    assert!(device(&s, "D1", Some(1)).in_use);
    let e = s.open(&device(&s, "D1", Some(1)), &w, &Gain::default()).err().unwrap();
    assert!(e.to_string().contains("tuner 1 is not free"), "{e}");
}

#[test]
fn the_skimmers_agc_steps_on_an_overload_and_each_blocks_gain_follows_at_the_mark() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    f.world.lock().tones = vec![(14.030e6, 0.02)];
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    let w = s.plan(&d, 13.998e6, 14.105e6).unwrap();
    let st = s.open(&d, &w, &Gain::default()).unwrap();
    assert_eq!(f.channel_a().ctrlParams.agc.enable, ffi::AGC_DISABLE);
    let rx = st.blocks();
    take(&rx, 300_000, 5.0);
    let gr0 = f.channel_a().tunerParams.gain.gRdB;
    // An overload: 6 dB down, acknowledged.
    f.overload(ffi::TUNER_A, true);
    assert!(wait_for(|| f.channel_a().tunerParams.gain.gRdB == gr0 + 6, 3.0));
    assert!(wait_for(|| f.acks.load(std::sync::atomic::Ordering::Relaxed) >= 1, 1.0));
    f.overload(ffi::TUNER_A, false);
    // (Said once the samples it changed come.)
    assert!(wait_for(|| st.status().gain_db == 48.0 - 6.0, 1.0));
    assert!(st.status().overloads >= 1);
    // Every block's tone, taken back by its own gain, is the tone: the gain changed where the samples did. (The
    // blocks queued since, read through to the change and on.)
    let mut seen = std::collections::BTreeSet::new();
    let end = Instant::now() + Duration::from_secs(5);
    let mut after = 0;
    while after < 20 && Instant::now() < end {
        let Ok(blk) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
        seen.insert(blk.gain_db as i32);
        if blk.gain_db == 42.0 {
            after += 1;
        }
        if blk.iq.len() > 5000 {
            let a = amplitude_at(&blk.iq, 14.030e6 - w.center_hz, 2e6) / 10f64.powf((blk.gain_db as f64 - 48.0) / 20.0);
            assert!((a - 0.02).abs() < 0.0008, "gain {} amplitude {a}", blk.gain_db);
        }
    }
    assert!(seen.contains(&42) && seen.contains(&48), "{seen:?}");
    drop(st);
    assert!(balanced(&f));
}

#[test]
fn a_fixed_gain_is_set_as_given_and_left() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    let w = s.plan(&d, 14.0e6, 14.1e6).unwrap();
    let st = s.open(&d, &w, &parse_gain("45:4").unwrap()).unwrap();
    assert_eq!(f.channel_a().tunerParams.gain.gRdB, 45);
    assert_eq!(f.channel_a().tunerParams.gain.LNAstate, 4);
    f.overload(ffi::TUNER_A, true);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(f.channel_a().tunerParams.gain.gRdB, 45);
    assert_eq!(f.acks.load(std::sync::atomic::Ordering::Relaxed), 1);
    // (acknowledged by the supervisor, not from the callback's thread)
    assert_eq!(f.updates_in_callback.load(std::sync::atomic::Ordering::Relaxed), 0);
    let b = take(&st.blocks(), 100_000, 3.0);
    assert!(b.iter().any(|x| x.overload));
    assert!(st.status().overload);
    f.overload(ffi::TUNER_A, false);
    assert!(wait_for(|| !st.status().overload, 1.0));
}

#[test]
fn the_apis_own_agc_is_set_with_its_setpoint_and_each_step_followed() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    let w = s.plan(&d, 14.0e6, 14.1e6).unwrap();
    let st = s.open(&d, &w, &Gain { agc: Agc::Api { setpoint_dbfs: -30 }, ..Gain::default() }).unwrap();
    assert_eq!(f.channel_a().ctrlParams.agc.enable, ffi::AGC_50HZ);
    assert_eq!(f.channel_a().ctrlParams.agc.setPoint_dBfs, -30);
    let rx = st.blocks();
    take(&rx, 100_000, 3.0);
    f.agc_step(ffi::TUNER_A, 46, 42.0);
    drain(&rx);
    let b = take(&rx, 100_000, 3.0);
    assert!(b.iter().all(|x| x.gain_db == 42.0));
    assert_eq!(st.status().gr_db, 46);
    // To a fixed gain: the AGC off and the gain as given.
    st.set_gain(&Gain { agc: Agc::Off, gr_db: 30, lna_state: Some(1), ..Gain::default() }).unwrap();
    assert_eq!(f.channel_a().ctrlParams.agc.enable, ffi::AGC_DISABLE);
    assert_eq!((f.channel_a().tunerParams.gain.gRdB, f.channel_a().tunerParams.gain.LNAstate), (30, 1));
    let last = *f.updates().last().unwrap();
    assert_eq!(last.1, ffi::UPDATE_TUNER_GR | ffi::UPDATE_CTRL_AGC);
}

#[test]
fn the_device_gone_is_started_again_with_a_gap() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    f.world.lock().tones = vec![(14.030e6, 0.05)];
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    let w = s.plan(&d, 14.0e6, 14.1e6).unwrap();
    let st = s.open(&d, &w, &Gain::default()).unwrap();
    let rx = st.blocks();
    take(&rx, 100_000, 3.0);
    f.remove();
    assert!(wait_for(|| st.status().restarts >= 1, 3.0));
    assert!(wait_for(|| st.status().streaming, 3.0));
    drain(&rx);
    let b = take(&rx, 100_000, 3.0);
    assert!(!b.is_empty());
    let status = st.status();
    assert!(!status.removed);
    assert_eq!(status.last_error, None);
    drop(st);
    assert!(balanced(&f));
}

#[test]
fn lost_samples_are_a_jump_and_a_gap_and_a_stall_a_restart() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    let w = s.plan(&d, 14.0e6, 14.1e6).unwrap();
    let st = s.open(&d, &w, &Gain::default()).unwrap();
    let rx = st.blocks();
    let mut b = take(&rx, 1_000_000, 3.0);
    f.lose(5000);
    b.extend(take(&rx, 200_000, 3.0));
    let i = b.iter().skip(1).position(|x| x.gap).expect("a gap") + 1;
    assert_eq!(b[i].first_sample, b[i - 1].first_sample + b[i - 1].iq.len() as u64 + 5000);
    assert_eq!(st.status().gaps, 1);
    // A stall: no samples for the silence time, started again.
    f.stall(true);
    assert!(wait_for(|| st.status().last_error.as_deref().is_some_and(|e| e.contains("sent nothing")), 3.0));
    f.stall(false);
    assert!(wait_for(|| st.status().streaming && st.status().restarts >= 1, 3.0));
}

#[test]
fn a_full_channel_drops_blocks_and_counts_them() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    // 8 MS/s: the channel's 100 blocks of 10 ms fill in a second.
    let w = s.plan(&d, 7.0e6, 9.5e6).unwrap();
    assert_eq!(w.rate, 8e6);
    let st = s.open(&d, &w, &Gain::default()).unwrap();
    assert!(wait_for(|| st.status().blocks_dropped > 0, 4.0));
    let status = st.status();
    assert_eq!(status.blocks, 100);
    assert!(status.samples_dropped >= 80_000);
    assert_eq!(status.gaps, 0);
    // The queued blocks run on one from another; the first handed over after the drops says so, and jumps.
    let rx = st.blocks();
    let queued: Vec<Block> = (0..100).map(|_| rx.recv().unwrap()).collect();
    for p in queued.windows(2) {
        assert_eq!(p[1].first_sample, p[0].first_sample + p[0].iq.len() as u64);
        assert!(!p[1].gap);
    }
    let next = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    let last = queued.last().unwrap();
    assert!(next.gap);
    assert!(next.first_sample > last.first_sample + last.iq.len() as u64);
}

#[test]
fn a_retune_within_the_format_moves_the_centre_at_the_mark() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    f.world.lock().tones = vec![(14.030e6, 0.05)];
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    let w = s.plan(&d, 14.0e6, 14.1e6).unwrap();
    let st = s.open(&d, &w, &Gain::default()).unwrap();
    let rx = st.blocks();
    take(&rx, 100_000, 3.0);
    let w2 = s.plan(&d, 13.9e6, 14.0e6).unwrap();
    st.retune(&w2).unwrap();
    assert_eq!(f.channel_a().tunerParams.rfFreq.rfHz, 13.95e6);
    assert_eq!(f.updates().last().unwrap().1, ffi::UPDATE_TUNER_FRF);
    let b = take(&rx, 300_000, 3.0);
    // Each block's tone where its own centre puts it.
    for blk in b.iter().filter(|x| x.iq.len() > 5000) {
        let a = amplitude_at(&blk.iq, 14.030e6 - blk.center_hz, 2e6);
        assert!((a - 0.05).abs() < 0.001, "centre {} amplitude {a}", blk.center_hz);
    }
    assert_eq!(b.last().unwrap().center_hz, 13.95e6);
    assert!(!b.iter().any(|x| x.gap));
    // Another format: started again, at its rate.
    let wide = s.plan(&d, 13.0e6, 15.0e6).unwrap();
    st.retune(&wide).unwrap();
    assert_eq!(st.rate(), 6e6);
    assert_eq!(f.dev_params().fsFreq.fsHz, 6e6);
    let b = take(&rx, 100_000, 3.0);
    assert!(b.iter().any(|x| x.gap));
    // RSPdx: the LNA state brought within the band it moves to (19 states below 12 MHz, 20 above).
    drop(st);
    assert!(balanced(&f));
}

#[test]
fn the_front_end_is_set_while_running_with_the_models_reasons() {
    let f = Fake::new();
    f.add(FakeDevice::new("DX1", ffi::RSPDX_ID));
    f.add(FakeDevice::new("R2", ffi::RSP2_ID));
    let s = sdr(&f);
    let dx = device(&s, "DX1", None);
    let w = s.plan(&dx, 14.0e6, 14.1e6).unwrap();
    let st = s.open(&dx, &w, &Gain::default()).unwrap();
    assert_eq!(f.dev_params().rspDxParams.antennaSel, ffi::RSPDX_ANTENNA_A);
    assert_eq!(f.channel_a().tunerParams.gain.LNAstate, 4);
    st.set_gain(&Gain { antenna: Some(Antenna::C), bias_t: true, ..Gain::default() }).unwrap();
    assert_eq!(f.dev_params().rspDxParams.antennaSel, ffi::RSPDX_ANTENNA_C);
    assert_eq!(f.dev_params().rspDxParams.biasTEnable, 1);
    let last = *f.updates().last().unwrap();
    assert_eq!((last.1, last.2), (ffi::UPDATE_NONE, ffi::UPDATE_RSPDX_ANTENNA | ffi::UPDATE_RSPDX_BIAS_T));
    assert_eq!(st.status().antenna, "C");
    // Refused, and nothing changed.
    let e = st.set_gain(&Gain { antenna: Some(Antenna::HiZ), ..Gain::default() }).unwrap_err();
    assert!(e.to_string().contains("has no antenna hiz"), "{e}");
    // A failed Update puts the parameters back.
    f.world.lock().update_error = Some((ffi::UPDATE_TUNER_GR, ffi::OUT_OF_RANGE));
    let e = st.set_gain(&Gain { lna_state: Some(9), antenna: Some(Antenna::C), bias_t: true, ..Gain::default() });
    assert!(matches!(e, Err(Error::Api(3, _))), "{e:?}");
    assert_eq!(f.channel_a().tunerParams.gain.LNAstate, 4);
    f.world.lock().update_error = None;
    drop(st);

    let r2 = device(&s, "R2", None);
    let st = s.open(&r2, &w, &Gain::default()).unwrap();
    st.set_gain(&Gain { antenna: Some(Antenna::HiZ), notch_broadcast: false, ..Gain::default() }).unwrap();
    let a = f.channel_a();
    assert_eq!((a.rsp2TunerParams.amPortSel, a.rsp2TunerParams.rfNotchEnable), (ffi::AMPORT_1, 0));
    let last = *f.updates().last().unwrap();
    assert_eq!(last.1, ffi::UPDATE_RSP2_ANTENNA | ffi::UPDATE_RSP2_AM_PORT | ffi::UPDATE_RSP2_RF_NOTCH);
    // Hi-Z has 5 LNA states: the default 2 is within them; 7 is brought to 4.
    st.set_gain(&Gain { antenna: Some(Antenna::HiZ), notch_broadcast: false, lna_state: Some(7), ..Gain::default() })
        .unwrap();
    assert_eq!(f.channel_a().tunerParams.gain.LNAstate, 4);
    assert_eq!(f.updates().last().unwrap().1, ffi::UPDATE_TUNER_GR);
    drop(st);
    assert!(balanced(&f));
}

#[test]
fn in_use_not_found_and_one_tuner_are_said() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    let w = s.plan(&d, 14.0e6, 14.1e6).unwrap();
    f.world.lock().select_error = ffi::FAIL;
    let e = s.open(&d, &w, &Gain::default()).err().unwrap();
    assert!(e.to_string().contains("another program may have it"), "{e}");
    f.world.lock().select_error = ffi::SUCCESS;
    let gone = Device { serial: "XYZ".into(), ..d.clone() };
    let e = s.open(&gone, &w, &Gain::default()).err().unwrap();
    assert!(e.to_string().contains("lists 1A0001 (RSP1A)"), "{e}");
    let two = Device { tuner: Some(2), ..d.clone() };
    let e = s.open(&two, &w, &Gain::default()).err().unwrap();
    assert!(e.to_string().contains("only an RSPduo has a tuner 2"), "{e}");
    f.world.lock().init_error = ffi::FAIL;
    let e = s.open(&d, &w, &Gain::default()).err().unwrap();
    assert_eq!(e.to_string(), "the RSP would not start: sdrplay_api_Fail (1)");
    assert_eq!(f.world.lock().releases, 1);
    assert!(f.world.lock().selected.is_none());
    assert!(balanced(&f));
}

#[test]
fn status_answers_while_a_slow_gain_update_holds_the_session() {
    let f = Fake::new();
    f.add(FakeDevice::new("1A0001", ffi::RSP1A_ID));
    let s = sdr(&f);
    let d = device(&s, "1A0001", None);
    let w = s.plan(&d, 14.0e6, 14.1e6).unwrap();
    let st = Arc::new(s.open(&d, &w, &parse_gain("40:2").unwrap()).unwrap());
    f.world.lock().gain_update_delay = Some(Duration::from_millis(800));
    let st2 = st.clone();
    let h = std::thread::spawn(move || st2.set_gain(&parse_gain("30:2").unwrap()));
    std::thread::sleep(Duration::from_millis(150));
    let t0 = Instant::now();
    let status = st.status();
    let (_, _) = (st.window(), st.gain());
    assert!(t0.elapsed() < Duration::from_millis(50), "{:?}", t0.elapsed());
    assert!(status.streaming);
    h.join().unwrap().unwrap();
    assert_eq!(st.gain().gr_db, 30);
    assert!(wait_for(|| st.status().gr_db == 30, 1.0));
}

/// Both of an RSPduo's tuners in dual-tuner mode on one window and one tone: a sample numbered the same in the count
/// they share is the same moment on both (here the same value, the fake's tuners being alike), wherever each tuner's
/// blocks happen to start.
#[test]
fn an_rspduos_tuners_share_one_sample_count() {
    let f = Fake::new();
    f.add(FakeDevice::duo("D1"));
    f.world.lock().tones = vec![(909_000.0 + 3_100.0, 0.2)];
    let s = sdr(&f);
    let w = Window::new(&LOW_IF, 1_200_000.0);
    let g = Gain { agc: Agc::Off, notch_broadcast: false, notch_am: false, ..Gain::default() };
    let t1 = s.open(&device(&s, "D1", Some(1)), &w, &g).unwrap();
    let d2 = Device { other_tuner_in_use: true, ..device(&s, "D1", Some(2)) };
    let t2 = s.open(&d2, &w, &g).unwrap();
    let (r1, r2) = (t1.blocks(), t2.blocks());
    drain(&r1);
    drain(&r2);
    let (b1, b2) = (take(&r1, 200_000, 5.0), take(&r2, 200_000, 5.0));
    let map = |bs: &[Block]| -> std::collections::BTreeMap<u64, Complex32> {
        bs.iter().flat_map(|b| b.iq.iter().enumerate().map(move |(i, z)| (b.shared + i as u64, *z))).collect()
    };
    let (m1, m2) = (map(&b1), map(&b2));
    let both: Vec<u64> = m1.keys().filter(|k| m2.contains_key(k)).copied().collect();
    assert!(both.len() > 100_000, "{} samples numbered alike", both.len());
    assert!(both.iter().all(|k| m1[k] == m2[k]), "the same number, the same moment");
    // (and not by chance: one sample along, they differ)
    let off = both.iter().filter(|k| m2.get(&(**k + 1)).is_some_and(|z| *z != m1[k])).count();
    assert!(off > both.len() / 2, "{off}");
}

/// The shared count: the API's 32 bits unwrapped across its wrap, a callback a little behind the latest numbered
/// where it is (not taken as a wrap), a restart carried on beyond the old.
#[test]
fn the_shared_count_unwraps_once_for_both_tuners() {
    let mut c = SharedCount::default();
    assert_eq!(c.at(0xFFFF_F000), 0xFFFF_F000);
    assert_eq!(c.at(0x0000_0100), 0x1_0000_0100, "across the wrap");
    assert_eq!(c.at(0xFFFF_FF00), 0xFFFF_FF00, "the other tuner's, just behind: before the wrap");
    assert_eq!(c.at(0x0000_0200), 0x1_0000_0200);
    c.restart();
    let r = c.at(84);
    assert!(r > 0x1_0000_0200, "{r:#x}: beyond the old");
    assert_eq!(c.at(184), r + 100);
}

/// No Update from inside the API's callbacks: an RSPduo's tuners both streaming, an overload on each, the gain loop
/// stepping down for it with a second's Update (as dual-tuner mode takes): every acknowledgement and every gain set
/// from the crate's own threads, the samples still coming on both.
#[test]
fn no_update_is_made_from_the_apis_callbacks() {
    use std::sync::atomic::Ordering::Relaxed;
    let f = Fake::new();
    f.add(FakeDevice::duo("D1"));
    f.world.lock().tones = vec![(909e3, 0.05)];
    let s = sdr(&f);
    let w = Window::new(&LOW_IF, 1_200_000.0);
    let a = s.open(&device(&s, "D1", Some(1)), &w, &Gain::default()).unwrap();
    let d2 = Device { other_tuner_in_use: true, ..device(&s, "D1", Some(2)) };
    let b = s.open(&d2, &w, &Gain::default()).unwrap();
    let (ra, rb) = (a.blocks(), b.blocks());
    take(&ra, 200_000, 5.0);
    take(&rb, 200_000, 5.0);
    f.world.lock().gain_update_delay = Some(Duration::from_millis(1000));
    let acks0 = f.acks.load(Relaxed);
    f.overload(ffi::TUNER_A, true);
    f.overload(ffi::TUNER_B, true);
    assert!(wait_for(|| f.acks.load(Relaxed) >= acks0 + 2, 5.0));
    f.overload(ffi::TUNER_A, false);
    f.overload(ffi::TUNER_B, false);
    take(&ra, 400_000, 6.0);
    take(&rb, 400_000, 6.0);
    assert_eq!(f.updates_in_callback.load(Relaxed), 0);
}
