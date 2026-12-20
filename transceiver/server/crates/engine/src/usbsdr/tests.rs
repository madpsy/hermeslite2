use super::*;
use crate::kiwi::tests::spec;
use dsp::demod::Mode;

/// What the pretend device was asked, and the signal it hears.
#[derive(Default)]
struct Log {
    opens: u32,
    starts: Vec<Win>,
    retunes: Vec<Win>,
    configured: Vec<String>,
    stopped: u32,
    fail_opens: u32,
    removed: bool,
    /// A carrier there (Hz), at this amplitude (full scale 1).
    tone: Option<(f64, f32)>,
    gain_db: f32,
}

/// A device offering a few zero-IF rates, 80% of each usable, its DC kept clear above the span; 4096-sample blocks,
/// as fast as they're asked for.
struct Fake {
    log: Arc<Mutex<Log>>,
    win: Option<Win>,
    count: u64,
    phase: f64,
}

const RATES: [f64; 3] = [192_000.0, 768_000.0, 2_000_000.0];

impl Backend for Fake {
    fn name(&self) -> String {
        "Pretend SDR 1234".into()
    }
    fn plan(&self, lo: f64, hi: f64) -> Option<Win> {
        RATES.iter().find_map(|&rate| {
            let usable = rate * 0.8;
            // (the span below the DC, the DC a guard above it)
            if hi - lo > usable / 2.0 - DC_GUARD_HZ {
                return None;
            }
            let c = hi + DC_GUARD_HZ + 1.0;
            Some(Win { center_hz: c, rate, lo_hz: c - usable / 2.0, hi_hz: c + usable / 2.0, dc_hz: Some(c) })
        })
    }
    fn start(&mut self, w: &Win) -> Result<(), String> {
        self.log.lock().starts.push(*w);
        self.win = Some(*w);
        Ok(())
    }
    fn retune(&mut self, w: &Win) -> Result<(), String> {
        self.log.lock().retunes.push(*w);
        self.win = Some(*w);
        Ok(())
    }
    fn recv(&mut self, _timeout: Duration) -> Option<Blk> {
        let w = self.win?;
        let l = self.log.lock();
        if l.removed {
            return None;
        }
        let n = 4096;
        let mut iq = vec![Complex32::new(0.0, 0.0); n];
        if let Some((f, a)) = l.tone {
            let step = 2.0 * std::f64::consts::PI * (f - w.center_hz) / w.rate;
            for x in iq.iter_mut() {
                *x = Complex32::new((a as f64 * self.phase.cos()) as f32, (a as f64 * self.phase.sin()) as f32);
                self.phase = (self.phase + step) % (2.0 * std::f64::consts::PI);
            }
        }
        let b = Blk {
            first_sample: self.count,
            shared: None,
            iq,
            center_hz: w.center_hz,
            gain_db: l.gain_db,
            overload: false,
        };
        self.count += n as u64;
        drop(l);
        // (about real time, so the receivers aren't flooded)
        std::thread::sleep(Duration::from_secs_f64(n as f64 / w.rate * 0.5));
        Some(b)
    }
    fn state(&self) -> DevState {
        let l = self.log.lock();
        DevState { gain_db: l.gain_db, removed: l.removed, ..DevState::default() }
    }
    fn configure(&mut self, settings: &str) -> Result<(), String> {
        self.log.lock().configured.push(settings.to_string());
        Ok(())
    }
    fn stop(&mut self) {
        self.log.lock().stopped += 1;
        self.win = None;
    }
    fn fs_dbm(&self) -> f32 {
        -10.0
    }
}

fn target(log: &Arc<Mutex<Log>>, key: &str) -> Target {
    let l = log.clone();
    Target {
        key: key.into(),
        label: "pretend".into(),
        open: Arc::new(move || {
            let mut g = l.lock();
            g.opens += 1;
            if g.fail_opens > 0 {
                g.fail_opens -= 1;
                return Err("no such device".into());
            }
            Ok(Box::new(Fake { log: l.clone(), win: None, count: 0, phase: 0.0 }) as Box<dyn Backend>)
        }),
        cal_db: 0.0,
        settings: "{\"agc\":true}".into(),
        max_rate: 0.0,
    }
}

fn sink() -> Arc<AudioSink> {
    AudioSink::new(Arc::new(tokio::sync::Notify::new()))
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn a_receiver_opens_the_device_its_window_round_it_and_hears_it() {
    let log = Arc::new(Mutex::new(Log { tone: Some((7_074_800.0, 0.01)), gain_db: 20.0, ..Log::default() }));
    let devs = UsbSdrs::new();
    let s = sink();
    let rx =
        UsbRx::start(&devs, target(&log, "a"), spec(7_074_000.0, Mode::Usb, 48_000), false, s.clone(), Arc::default());
    wait_for("audio", || s.frames.lock().len() > 20);
    let st = rx.status.lock().clone();
    assert_eq!(st.phase, Phase::Live, "{st:?}");
    assert!(!st.outside);
    assert_eq!(st.device, "Pretend SDR 1234");
    let l = log.lock();
    assert_eq!((l.opens, l.starts.len()), (1, 1));
    let w = l.starts[0];
    assert_eq!(w.rate, 192_000.0, "the narrowest that holds it");
    assert!(w.holds(7_074_000.0, 7_077_000.0));
    assert_eq!(l.configured.first().map(String::as_str), Some("{\"agc\":true}"));
    drop(l);
    assert!(devs.is_open("a"));
    // A carrier of 0.01 full scale (−40 dBFS) at 20 dB of gain on a device whose full scale is −10 dBm: −70 dBm.
    let late: Vec<f32> = s.frames.lock().iter().rev().take(10).map(|f| f.signal_db).collect();
    let avg = late.iter().sum::<f32>() / late.len() as f32;
    assert!((avg - -70.0).abs() < 1.5, "signal {avg} dBm");
}

#[test]
fn a_retune_inside_the_window_leaves_the_device_and_one_outside_moves_it() {
    let log = Arc::new(Mutex::new(Log::default()));
    let devs = UsbSdrs::new();
    let s = sink();
    let mut sp = spec(7_074_000.0, Mode::Usb, 48_000);
    let rx = UsbRx::start(&devs, target(&log, "b"), sp.clone(), false, s.clone(), Arc::default());
    wait_for("started", || !log.lock().starts.is_empty());
    let w = log.lock().starts[0];
    // (lower inside the window, below the DC)
    sp.freq_hz = w.lo_hz + 10_000.0;
    rx.set(sp.clone(), false);
    std::thread::sleep(Duration::from_millis(300));
    assert!(log.lock().retunes.is_empty(), "inside: not moved");
    sp.freq_hz = 7_250_000.0;
    rx.set(sp.clone(), false);
    wait_for("retuned", || log.lock().retunes.len() == 1);
    let w2 = log.lock().retunes[0];
    assert!(w2.holds(7_250_000.0, 7_253_000.0));
    assert_eq!(log.lock().starts.len(), 1, "same rate: retuned, not restarted");
    wait_for("its status", || rx.status.lock().center_hz == w2.center_hz);
    assert!(!rx.status.lock().outside);
}

#[test]
fn the_window_follows_the_receiver_tuned_last_and_the_other_waits_outside() {
    let log = Arc::new(Mutex::new(Log::default()));
    let devs = UsbSdrs::new();
    let t = target(&log, "c");
    let (s1, s2) = (sink(), sink());
    let mut a = spec(7_074_000.0, Mode::Usb, 48_000);
    let r1 = UsbRx::start(&devs, t.clone(), a.clone(), false, s1.clone(), Arc::default());
    wait_for("the first", || !log.lock().starts.is_empty());
    let r2 = UsbRx::start(&devs, t.clone(), spec(14_074_000.0, Mode::Usb, 48_000), false, s2.clone(), Arc::default());
    wait_for("the second inside", || {
        let (x, y) = (r1.status.lock().clone(), r2.status.lock().clone());
        x.outside && !y.outside
    });
    let m = r1.status.lock().message.clone();
    assert!(m.starts_with("outside its window, 14.") && m.ends_with("following another receiver"), "{m}");
    assert!(r2.status.lock().message.is_empty());
    // the first tuned again: the window goes back to it
    a.freq_hz = 7_075_000.0;
    r1.set(a, false);
    wait_for("the first inside again", || !r1.status.lock().outside && r2.status.lock().outside);
    // two close together: both inside one window
    r2.set(spec(7_080_000.0, Mode::Usb, 48_000), false);
    wait_for("both inside", || !r1.status.lock().outside && !r2.status.lock().outside);
    let n = s1.frames.lock().len();
    wait_for("the first heard", || s1.frames.lock().len() > n + 5);
}

/// A receiver running diversity keeps the window when another, tuned later, can't share it: its pair is lost
/// outside it.
#[test]
fn a_diversity_receiver_keeps_the_window_from_one_tuned_later() {
    use crate::receivers::div::{DivLink, DivSpec};
    let log = Arc::new(Mutex::new(Log::default()));
    let devs = UsbSdrs::new();
    let t = target(&log, "c");
    let (s1, s2) = (sink(), sink());
    let mut a = spec(7_074_000.0, Mode::Usb, 48_000);
    a.diversity = Some(DivSpec {
        link: DivLink::new(),
        slice_hz: 7_074_000.0,
        settings: dsp::diversity::Settings::default(),
        target: None,
    });
    let r1 = UsbRx::start(&devs, t.clone(), a, false, s1.clone(), Arc::default());
    wait_for("the first", || r1.status.lock().phase == Phase::Live);
    let r2 = UsbRx::start(&devs, t.clone(), spec(14_074_000.0, Mode::Usb, 48_000), false, s2.clone(), Arc::default());
    wait_for("the second outside", || r2.status.lock().outside);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!r1.status.lock().outside && r2.status.lock().outside);
    let m = r2.status.lock().message.clone();
    assert!(m.starts_with("outside its window, 7.") && m.ends_with("following another receiver"), "{m}");
}

#[test]
fn a_pane_zoomed_out_widens_the_window_as_far_as_the_device_goes() {
    let log = Arc::new(Mutex::new(Log::default()));
    let devs = UsbSdrs::new();
    let rx =
        UsbRx::start(&devs, target(&log, "d"), spec(7_074_000.0, Mode::Usb, 48_000), false, sink(), Arc::default());
    wait_for("started", || !log.lock().starts.is_empty());
    assert_eq!(log.lock().starts[0].rate, 192_000.0);
    let vs = ViewSink::new(Arc::new(tokio::sync::Notify::new()));
    let view = ViewSpec {
        center_hz: 7_100_000.0,
        span_hz: 500_000.0,
        width_px: 500,
        line_rate: 10,
        peak: false,
        allow_ddc: true,
    };
    rx.set_view(1, Some((view.clone(), vs.clone())));
    wait_for("a wider rate", || log.lock().starts.len() == 2);
    let w = log.lock().starts[1];
    assert_eq!(w.rate, 2_000_000.0);
    assert!(w.holds(7_074_000.0 - MARGIN_HZ, 7_077_000.0 + MARGIN_HZ));
    wait_for("pane lines", || vs.line.lock().is_some());
    let line = vs.line.lock().clone().unwrap();
    assert_eq!(line.source, wire::pb::SpectrumSource::UsbSdr as u8);
    // a pane wider than any rate: the receiver's own window, the pane drawn where it can be
    let huge = ViewSpec { center_hz: 15e6, span_hz: 30e6, ..view };
    rx.set_view(1, Some((huge, vs.clone())));
    std::thread::sleep(Duration::from_millis(300));
    let st = rx.status.lock().clone();
    assert!(!st.outside && st.lo_hz <= 7_074_000.0 && st.hi_hz >= 7_077_000.0, "{st:?}");
}

/// The most samples a second the user allows: a pane that would widen the window past it gets the widest within it,
/// and a lower limit set while it runs narrows the window at once; a receiver wider than the limit takes says so.
#[test]
fn the_window_keeps_to_the_most_samples_a_second_set() {
    let log = Arc::new(Mutex::new(Log::default()));
    let devs = UsbSdrs::new();
    let t = Target { max_rate: 768_000.0, ..target(&log, "d") };
    let rx = UsbRx::start(&devs, t.clone(), spec(7_074_000.0, Mode::Usb, 48_000), false, sink(), Arc::default());
    wait_for("started", || !log.lock().starts.is_empty());
    let vs = ViewSink::new(Arc::new(tokio::sync::Notify::new()));
    let view = ViewSpec {
        center_hz: 7_100_000.0,
        span_hz: 500_000.0,
        width_px: 500,
        line_rate: 10,
        peak: false,
        allow_ddc: true,
    };
    rx.set_view(1, Some((view, vs.clone())));
    wait_for("the widest within the limit", || log.lock().starts.last().is_some_and(|w| w.rate == 768_000.0));
    std::thread::sleep(Duration::from_millis(300));
    assert!(log.lock().starts.iter().all(|w| w.rate <= 768_000.0), "{:?}", log.lock().starts);
    // (lowered while it runs: narrowed, the receiver still in)
    devs.configure(&Target { max_rate: 192_000.0, ..t.clone() });
    wait_for("narrowed", || log.lock().starts.last().is_some_and(|w| w.rate == 192_000.0));
    let st = rx.status.lock().clone();
    assert!(!st.outside && st.lo_hz <= 7_074_000.0 && st.hi_hz >= 7_077_000.0, "{st:?}");
    // (none: no limit, the pane's width again)
    devs.configure(&Target { max_rate: 0.0, ..t });
    wait_for("widened", || log.lock().starts.last().is_some_and(|w| w.rate == 2_000_000.0));
}

#[test]
fn the_device_closes_after_its_last_receiver_and_a_failed_open_is_tried_again() {
    let log = Arc::new(Mutex::new(Log { fail_opens: 1, ..Log::default() }));
    let devs = UsbSdrs::new();
    let rx =
        UsbRx::start(&devs, target(&log, "e"), spec(7_074_000.0, Mode::Usb, 48_000), false, sink(), Arc::default());
    wait_for("retrying", || rx.status.lock().phase == Phase::Retrying);
    assert_eq!(rx.status.lock().message, "no such device");
    rx.resume();
    wait_for("open", || rx.status.lock().phase == Phase::Live);
    assert_eq!(log.lock().opens, 2);
    drop(rx);
    wait_for("closed", || log.lock().stopped == 1 && !devs.is_open("e"));
}

#[test]
fn an_unplugged_device_is_opened_again() {
    let log = Arc::new(Mutex::new(Log::default()));
    let devs = UsbSdrs::new();
    let rx =
        UsbRx::start(&devs, target(&log, "f"), spec(7_074_000.0, Mode::Usb, 48_000), false, sink(), Arc::default());
    wait_for("live", || rx.status.lock().phase == Phase::Live && log.lock().opens == 1);
    log.lock().removed = true;
    wait_for("retrying", || rx.status.lock().phase == Phase::Retrying);
    assert!(rx.status.lock().message.contains("unplugged"));
    log.lock().removed = false;
    rx.resume();
    wait_for("opened again", || log.lock().opens == 2 && rx.status.lock().phase == Phase::Live);
}

#[test]
fn muted_while_transmitting_unless_heard_then() {
    let log = Arc::new(Mutex::new(Log::default()));
    let devs = UsbSdrs::new();
    let ctl = Arc::new(UbersdrCtl::default());
    let rx = UsbRx::start(&devs, target(&log, "g"), spec(7_074_000.0, Mode::Usb, 48_000), false, sink(), ctl.clone());
    assert!(!rx.muted());
    ctl.keyed.store(true, Ordering::Relaxed);
    assert!(rx.muted());
    rx.set(spec(7_074_000.0, Mode::Usb, 48_000), true);
    assert!(!rx.muted());
}

#[test]
fn the_rate_is_measured_against_the_clock_once_long_enough() {
    let mut e = RateEst::new(2_000_000.0);
    let (tb, ch) = e.arrived(4096, 1_000_000_000);
    assert!(!ch);
    assert_eq!((tb.tick, tb.utc_ns), (4096.0, 1_000_000_000));
    // 100 ppm fast, 5 s in: not yet
    let fast = 2_000_000.0 * (1.0 + 100e-6);
    let (_, ch) = e.arrived(4096 + (fast * 5.0) as u64, 6_000_000_000);
    assert!(!ch);
    assert_eq!(e.fs, 2_000_000.0);
    // 20 s in: measured
    let (tb, ch) = e.arrived(4096 + (fast * 20.0) as u64, 21_000_000_000);
    assert!(ch);
    assert!((e.fs - fast).abs() < 0.5, "{}", e.fs);
    assert!((tb.ns_per_tick - 1e9 / fast).abs() < 1e-6);
    // a sample's time from the anchor
    assert_eq!(tb.utc_ns(4096.0 + fast), 2_000_000_000);
    // far off (a stall): held to 300 ppm
    let mut e = RateEst::new(1e6);
    e.arrived(0, 0);
    e.arrived(10_000_000, 20_000_000_000);
    assert!((e.fs - 1e6 * (1.0 - 300e-6)).abs() < 1e-6, "{}", e.fs);
    // a break: anchored again, the rate kept
    e.reset();
    let (tb, _) = e.arrived(5, 7);
    assert_eq!((tb.tick, tb.utc_ns), (5.0, 7));
    assert!((e.fs - 1e6 * (1.0 - 300e-6)).abs() < 1e-6);
}

#[test]
fn a_window_holds_a_span_off_its_dc() {
    let w = Win { center_hz: 1e6, rate: 2e6, lo_hz: 0.2e6, hi_hz: 1.8e6, dc_hz: Some(1e6) };
    assert!(w.holds(0.3e6, 0.9e6));
    assert!(!w.holds(0.3e6, 0.999e6), "too near the DC");
    assert!(w.holds(1.01e6, 1.5e6));
    assert!(!w.holds(0.1e6, 0.5e6));
    let low_if = Win { dc_hz: None, ..w };
    assert!(low_if.holds(0.9e6, 1.1e6));
}

/// An Airspy HF+ through the crate's pretend library: opened by its serial, its window from its rates, a carrier
/// heard at its level, its settings (the attenuator) applied as they're saved.
#[test]
fn an_airspy_hf_plus_end_to_end() {
    use airspyhf::fake::{FakeDevice, FakeLib};
    let lib = FakeLib::new();
    lib.add(FakeDevice::new(0x3652_DC2D_6A7E_D4BD));
    lib.set_tones(&[(7_074_800.0, 0.01)]);
    let serial = "3652DC2D6A7ED4BD".to_string();
    let t = Target {
        key: super::airspy::key(&serial),
        label: "Airspy HF+".into(),
        open: super::airspy::opener_in(lib.library(), serial.clone()),
        cal_db: 0.0,
        settings: String::new(),
        max_rate: 0.0,
    };
    let devs = UsbSdrs::new();
    let s = sink();
    let rx = UsbRx::start(&devs, t.clone(), spec(7_074_000.0, Mode::Usb, 48_000), false, s.clone(), Arc::default());
    wait_for("audio", || s.frames.lock().len() > 30);
    let st = rx.status.lock().clone();
    assert_eq!((st.phase, st.device.as_str()), (Phase::Live, "Airspy HF+ 3652DC2D6A7ED4BD"), "{st:?}");
    assert_eq!(st.rate, 192_000.0, "its slowest rate holds one receiver");
    assert!(st.lo_hz <= 7_074_000.0 && st.hi_hz >= 7_077_000.0, "{st:?}");
    // (−40 dBFS at the HF+'s full scale, its AGC's 0 dB)
    let late: Vec<f32> = s.frames.lock().iter().rev().take(10).map(|f| f.signal_db).collect();
    let avg = late.iter().sum::<f32>() / late.len() as f32;
    let want = -40.0 + airspyhf::FULL_SCALE_DBM;
    assert!((avg - want).abs() < 1.5, "signal {avg} dBm, not {want}");
    // the attenuator fixed at 24 dB, saved: applied to the open stream, and the level follows it
    devs.configure(&Target { settings: r#"{"agc":false,"att_db":24}"#.into(), ..t.clone() });
    wait_for("the attenuator", || lib.state().att == 4 && lib.state().agc == 0);
    wait_for("its gain", || rx.status.lock().gain_db == -24.0);
    drop(rx);
    wait_for("closed", || !lib.streaming() && !devs.is_open(&t.key));
}

/// An RSPduo through the SDRplay crate's pretend API, both its tuners at once (dual-tuner mode, a window of low IF
/// each): a receiver on each, each tuner's carrier heard at its level from the API's gain (fixed here: 100 − 40 −
/// 6·2 = 48 dB), the second tuner beside the first in the narrower window dual-tuner mode allows.
#[test]
fn an_rspduos_two_tuners_end_to_end() {
    use sdrplay::fake::{Fake, FakeDevice};
    let f = Fake::new();
    f.add(FakeDevice::duo("D1"));
    f.world.lock().tones = vec![(7.020_8e6, 0.05), (14.040_8e6, 0.03)];
    let api = sdrplay::Sdrplay::with_api(std::sync::Arc::new(f.clone()));
    let fixed = r#"{"agc":{"mode":"off"},"gr_db":40,"lna_state":2}"#;
    let target = |tuner: u8| {
        let key = super::rsp::key("D1", Some(tuner));
        Target {
            key: key.clone(),
            label: format!("RSPduo D1 tuner {tuner}"),
            open: super::rsp::opener_in(api.clone(), key),
            cal_db: 0.0,
            settings: fixed.into(),
            max_rate: 0.0,
        }
    };
    let devs = UsbSdrs::new();
    let (s1, s2) = (sink(), sink());
    let r1 = UsbRx::start(&devs, target(1), spec(7_020_000.0, Mode::Usb, 48_000), false, s1.clone(), Arc::default());
    wait_for("tuner 1's audio", || s1.frames.lock().len() > 30);
    let r2 = UsbRx::start(&devs, target(2), spec(14_040_000.0, Mode::Usb, 48_000), false, s2.clone(), Arc::default());
    wait_for("tuner 2's audio", || s2.frames.lock().len() > 30);
    for (r, s, amp, f0) in [(&r1, &s1, 0.05f32, 7.02e6), (&r2, &s2, 0.03, 14.04e6)] {
        let st = r.status.lock().clone();
        assert_eq!(st.phase, Phase::Live, "{st:?}");
        assert!(st.lo_hz <= f0 && st.hi_hz >= f0 + 3000.0, "{st:?}");
        assert_eq!(st.gain_db, 48.0, "{st:?}");
        let late: Vec<f32> = s.frames.lock().iter().rev().take(10).map(|f| f.signal_db).collect();
        let avg = late.iter().sum::<f32>() / late.len() as f32;
        let want = 20.0 * amp.log10() - 48.0 + super::rsp::FULL_SCALE_DBM;
        assert!((avg - want).abs() < 1.5, "{f0}: signal {avg} dBm, not {want}");
    }
    let w2 = r2.status.lock().clone();
    assert!(w2.hi_hz - w2.lo_hz <= 1.5e6, "beside tuner 1: dual-tuner mode's window: {w2:?}");
    assert!(super::rsp::parse_settings(r#"{"gr_db":10}"#).is_err(), "the IF gain reduction out of range");
    assert_eq!(super::rsp::parse_key("sdrplay:D1:2"), Some(("D1".into(), Some(2))));
    assert_eq!(super::rsp::parse_key("sdrplay:1A0001:0"), Some(("1A0001".into(), None)));
    assert_eq!(super::rsp::parse_key("sdrplay:D1:3"), None);
    drop(r2);
    drop(r1);
    wait_for("both closed", || !f.streaming() && !devs.is_open(&target(1).key) && !devs.is_open(&target(2).key));
}

/// An RSPduo's two tuners as a diversity pair through the engine: a receiver on tuner 1 takes tuner 2's slice (a
/// tap on tuner 2, as the session makes it) at 62.5 kHz from their 2 MS/s windows, lined up by the sample count the
/// two share (K 0, no search across the clocks), and nulls what both antennas hear (each its own phase and gain,
/// noise of its own) far below tuner 1's level. A gain change on tuner 2 meanwhile (about a second in the API in
/// dual-tuner mode; here longer than the second of blocks the crate keeps) loses no samples: its device's thread goes
/// on taking them.
#[test]
fn an_rspduos_tuners_null_as_a_diversity_pair() {
    use crate::receivers::div::{DivLink, DivSpec, SLICE_PB};
    use dsp::diversity::{AlignState, Auto, LockState, Settings};
    use sdrplay::fake::{Fake, FakeDevice};
    let f = Fake::new();
    f.add(FakeDevice::duo("D1"));
    {
        let mut w = f.world.lock();
        w.tones = vec![(909e3, 0.05), (2_500e3, 0.03)];
        w.antennas = Some([(0.0, 1.0, 0.0005), (1.1, 0.6, 0.0005)]);
        w.gain_update_delay = Some(Duration::from_millis(1500));
    }
    let api = sdrplay::Sdrplay::with_api(std::sync::Arc::new(f.clone()));
    let fixed = r#"{"agc":{"mode":"off"},"gr_db":40,"lna_state":2,"notch_broadcast":false,"notch_am":false}"#;
    let target = |tuner: u8, settings: &str| {
        let key = super::rsp::key("D1", Some(tuner));
        Target {
            key: key.clone(),
            label: format!("RSPduo D1 tuner {tuner}"),
            open: super::rsp::opener_in(api.clone(), key),
            cal_db: 0.0,
            settings: settings.into(),
            max_rate: 0.0,
        }
    };
    let devs = UsbSdrs::new();
    let link = DivLink::new();
    link.clock_ok.store(true, Ordering::Relaxed);
    let settings = Settings { auto: Auto::Null, ..Default::default() };
    let mut a = spec(909e3, Mode::Am, 12_000);
    (a.low_hz, a.high_hz) = (-4500.0, 4500.0);
    a.diversity = Some(DivSpec { link: link.clone(), slice_hz: 909e3, settings: settings.clone(), target: None });
    let (sa, sb) = (sink(), sink());
    *sb.iq_tap.lock() = Some(link.clone());
    // (A off the slice's grid, as a receiver is: its window round A, the tap's on the slice; tuner 2 at tuner 1's)
    a.freq_hz = 909_120.0;
    let ra_spec = a.clone();
    let ra = UsbRx::start(&devs, target(1, fixed), a, false, sa.clone(), Arc::default());
    let mut tap = spec(909e3, Mode::Iq, 48_000);
    (tap.low_hz, tap.high_hz) = (-SLICE_PB, SLICE_PB);
    let rb = UsbRx::start(&devs, target(2, fixed), tap.clone(), false, sb.clone(), Arc::default());
    let mut last = None;
    let mut log: Vec<String> = Vec::new();
    let take = |last: &mut Option<dsp::diversity::DivState>, log: &mut Vec<String>| {
        if let Some((s, l)) = link.take_state() {
            *last = Some(s);
            log.extend(l);
        }
    };
    let nulled = |s: &dsp::diversity::DivState| {
        s.combining && s.lock == LockState::Locked && s.level_out_db - s.level_a_db < -30.0
    };
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) && !last.as_ref().is_some_and(nulled) {
        take(&mut last, &mut log);
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = last.clone().expect("a state");
    let brief = format!(
        "{:?} {:?} combining {} K {} A {:.1} B {:.1} out {:.1} dB\n{log:#?}",
        s.align, s.lock, s.combining, s.k_ticks, s.level_a_db, s.level_b_db, s.level_out_db
    );
    assert!(nulled(&s), "{brief}");
    assert_eq!(s.align, AlignState::Aligned, "{brief}");
    assert!(s.k_ticks.abs() < 2.0, "lined up by the shared count: {brief}");
    assert!(log.iter().any(|l| l.contains("sample count they share")), "{brief}");
    assert!([&ra, &rb].iter().all(|r| r.status.lock().rate == 2e6), "both at the rate they run together");
    assert!(sb.frames.lock().is_empty(), "the tap: no audio");
    let centre = |r: &UsbRx| r.status.lock().center_hz;
    assert_eq!(centre(&ra), centre(&rb), "tuner 2 where tuner 1 is");
    // (each tuner's receivers' stream narrowed by 16: 125 kS/s round A and the slice; their slices met)
    assert!([&ra, &rb].iter().all(|r| r.status.lock().narrowed_by == 16), "narrowed");
    assert!(sa.frames.lock().iter().rev().take(20).all(|f| f.rate == 12_000 && f.utc_ns.is_some()));
    // Tuner 2's gain changed (the API a second over it): no samples lost on either tuner, the null kept.
    let dropped = |r: &UsbRx| r.status.lock().dropped;
    let before = (dropped(&ra), dropped(&rb));
    let t2 = target(2, r#"{"agc":{"mode":"off"},"gr_db":42,"lna_state":2,"notch_broadcast":false,"notch_am":false}"#);
    devs.configure(&t2);
    let t0 = Instant::now();
    wait_for("the gain set", || rb.status.lock().gain_db == 46.0);
    assert!(t0.elapsed() >= Duration::from_millis(1400), "the API took its time");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!((dropped(&ra), dropped(&rb)), before, "nothing lost meanwhile");
    last = None;
    wait_for("nulled again", || {
        take(&mut last, &mut log);
        last.as_ref().is_some_and(nulled)
    });
    // Both moved to 2.5 MHz, outside their windows: each tuner retuned (by its own thread), the slice with them, a
    // new phase between them, the null found again there.
    let mut a2 = ra_spec.clone();
    a2.freq_hz = 2_500_120.0;
    a2.diversity = Some(DivSpec { link: link.clone(), slice_hz: 2_500e3, settings, target: None });
    let mut tap2 = tap.clone();
    tap2.freq_hz = 2_500e3;
    ra.set(a2, false);
    rb.set(tap2, false);
    wait_for("both retuned", || {
        [&ra, &rb].iter().all(|r| {
            let st = r.status.lock();
            st.lo_hz < 2_490e3 && st.hi_hz > 2_510e3
        })
    });
    let t = Instant::now();
    last = None;
    while t.elapsed() < Duration::from_secs(10)
        && !last.as_ref().is_some_and(|s| nulled(s) && s.level_a_db < -75.0 && s.level_a_db > -80.0)
    {
        take(&mut last, &mut log);
        std::thread::sleep(Duration::from_millis(20));
    }
    wait_for("tuner 2 where tuner 1 is, at 2.5 MHz", || centre(&ra) == centre(&rb));
    let s = last.expect("a state");
    assert!(
        nulled(&s) && s.level_a_db < -75.0,
        "at 2.5 MHz (0.03 there): A {:.1} out {:.1}\n{log:#?}",
        s.level_a_db,
        s.level_out_db
    );
    drop(rb);
    drop(ra);
}
