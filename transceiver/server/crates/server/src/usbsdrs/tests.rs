use super::*;
use airspyhf::fake::{FakeDevice, FakeLib};

const SERIAL: u64 = 0x3652_DC2D_6A7E_D4BD;
const KEY: &str = "airspyhf:3652DC2D6A7ED4BD";

fn store(lib: &FakeLib) -> (Arc<station::Db>, Arc<UsbSdrs>) {
    let db = Arc::new(station::Db::memory());
    let s = UsbSdrs::with_kinds(db.clone(), vec![Box::new(Airspy(lib.library()))]);
    (db, s)
}

/// One plugged in: listed with its key, model and options (the attenuator's steps, its rates), not saved, not ours.
#[test]
fn a_plugged_in_hf_plus_is_listed_with_its_options() {
    let lib = FakeLib::new();
    lib.add(FakeDevice::new(SERIAL));
    let (_db, s) = store(&lib);
    let l = s.list(false);
    assert_eq!(l.devices.len(), 1, "{l:?}");
    let d = &l.devices[0];
    assert_eq!((d.key.as_str(), d.kind.as_str(), d.serial.as_str()), (KEY, "airspyhf", "3652DC2D6A7ED4BD"));
    assert!(d.present && !d.saved && !d.ours && !d.in_use, "{d:?}");
    let o: serde_json::Value = serde_json::from_str(&d.options_json).unwrap();
    let c = o["controls"].as_array().unwrap();
    let ids: Vec<&str> = c.iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["agc", "low_threshold", "att_db", "preamp", "max_rate"], "{o}");
    assert_eq!(c[4]["default"].as_f64(), Some(1_475_000.0), "its fastest rate: {o}");
    assert_eq!(c[4]["choices"].as_array().unwrap().len(), 8, "the firmware's rates: {o}");
    assert_eq!(c[2]["choices"].as_array().unwrap().len(), 9, "0 to 48 dB in 6s: {o}");
    assert_eq!(c[2]["when"], serde_json::json!(["agc", false]), "the attenuator with the AGC off");
    assert_eq!((o["lo_hz"].as_f64(), o["hi_hz"].as_f64()), (Some(0.0), Some(31e6)));
    assert!(o["max_span_hz"].as_f64().unwrap() > 1e6, "{o}");
    // (the controls' ids and values are the settings the device takes)
    let settings = serde_json::json!({"agc": false, "att_db": c[2]["choices"][3]["value"], "preamp": true}).to_string();
    s.save(pb::UsbSave { key: KEY.into(), settings_json: settings, ..Default::default() }).unwrap();
    assert!(l.checks.is_empty(), "no check unless asked");
}

/// Saved: its name, calibration and settings kept in the database (another start reads them), shown with it, and
/// shown while it's unplugged; settings its kind doesn't take are refused; forgotten, gone.
#[test]
fn saved_settings_round_trip_and_stay_while_unplugged() {
    let lib = FakeLib::new();
    lib.add(FakeDevice::new(SERIAL));
    let (db, s) = store(&lib);
    s.list(false);
    let v = s.subscribe_saved();
    s.save(pb::UsbSave {
        key: KEY.into(),
        label: " Loop\n ".into(),
        cal_db: 99.0,
        settings_json: r#"{"agc":false,"att_db":12}"#.into(),
    })
    .unwrap();
    assert!(v.has_changed().unwrap(), "sessions told");
    let err = s.save(pb::UsbSave {
        key: KEY.into(),
        settings_json: r#"{"agc":false,"att_db":7}"#.into(),
        ..Default::default()
    });
    assert!(err.unwrap_err().contains("6 dB steps"));
    assert!(s.save(pb::UsbSave { key: "sdrplay:x:1".into(), ..Default::default() }).is_err(), "a kind it hasn't");
    // another start: from the database; the device unplugged meanwhile
    let lib2 = FakeLib::new();
    let s2 = UsbSdrs::with_kinds(db.clone(), vec![Box::new(Airspy(lib2.library()))]);
    let l = s2.list(false);
    assert_eq!(l.devices.len(), 1);
    let d = &l.devices[0];
    assert_eq!((d.label.as_str(), d.cal_db, d.present, d.saved), ("Loop", 40.0, false, true), "{d:?}");
    assert_eq!((d.model.as_str(), d.serial.as_str()), ("Airspy HF+", "3652DC2D6A7ED4BD"), "as last seen");
    assert_eq!(d.settings_json, r#"{"agc":false,"att_db":12}"#);
    let t = s2.target(KEY).unwrap();
    assert_eq!((t.label.as_str(), t.cal_db, t.settings.as_str()), ("Loop", 40.0, r#"{"agc":false,"att_db":12}"#));
    assert!(s2.forget(KEY) && !s2.forget(KEY));
    assert!(s2.list(false).devices.is_empty());
}

/// A receiver on it through the store's target: live, and the device shown as ours; a save while it's open
/// reaches the device (the attenuator set on the stream).
#[test]
fn a_receiver_opens_it_and_a_save_reaches_it_live() {
    let lib = FakeLib::new();
    lib.add(FakeDevice::new(SERIAL));
    let (_db, s) = store(&lib);
    s.list(false);
    let t = s.target(KEY).unwrap();
    assert_eq!(t.label, "Airspy HF+ 3652DC2D6A7ED4BD", "its model and serial when unnamed");
    let sink = engine::AudioSink::new(Arc::new(tokio::sync::Notify::new()));
    let spec = crate::diversity::tap_spec(7_074_000.0);
    let rx = engine::usbsdr::UsbRx::start(&s.devices, t, spec, false, sink.clone(), Arc::default());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !lib.streaming() {
        assert!(std::time::Instant::now() < until, "never opened");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let l = s.list(false);
    assert!(l.devices[0].ours && !l.devices[0].in_use, "{:?}", l.devices[0]);
    s.save(pb::UsbSave { key: KEY.into(), settings_json: r#"{"agc":false,"att_db":18}"#.into(), ..Default::default() })
        .unwrap();
    while lib.state().att != 3 {
        assert!(std::time::Instant::now() < until, "the attenuator never set: {}", lib.state().att);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    drop(rx);
}

/// The check: each layer as a step, a stream from one not ours, a summary.
#[test]
fn the_check_says_each_layer() {
    let lib = FakeLib::new();
    let (_db, s) = store(&lib);
    let l = s.list(true);
    assert_eq!(l.checks.len(), 1);
    let c = &l.checks[0];
    assert_eq!(c.kind, "airspyhf");
    assert!(!c.steps.is_empty());
    assert!(c.summary.contains("no Airspy HF+"), "{c:?}");
    assert!(c.steps[0].fix.contains("Plug it in"), "what to do about it: {c:?}");
    lib.add(FakeDevice::new(SERIAL));
    let c = s.list(true).checks.remove(0);
    assert!(c.summary.starts_with("Ready"), "{c:?}");
    assert!(c.steps.iter().all(|x| x.state != pb::usb_check_step::State::Fail as i32), "{c:?}");
}

fn rsp_store(f: &Arc<sdrplay::fake::Fake>) -> Arc<UsbSdrs> {
    let db = Arc::new(station::Db::memory());
    UsbSdrs::with_kinds(db, vec![Box::new(Rsp(sdrplay::Sdrplay::with_api(Arc::new(f.clone()))))])
}

/// An RSPduo is two devices (its tuners), each with its key and its controls: the gain (Automatic, SDRplay's AGC,
/// Fixed) and what goes with each, tuner 1's antennas (50 Ω and Hi-Z) and its MW notch on Hi-Z; tuner 2 has one
/// antenna and the bias-T.
#[test]
fn an_rspduo_is_listed_as_its_two_tuners_with_their_controls() {
    let f = sdrplay::fake::Fake::new();
    f.add(sdrplay::fake::FakeDevice::duo("D1"));
    let s = rsp_store(&f);
    let l = s.list(false);
    let keys: Vec<&str> = l.devices.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["sdrplay:D1:1", "sdrplay:D1:2"], "{l:?}");
    assert_eq!((l.devices[0].model.as_str(), l.devices[0].tuner, l.devices[1].tuner), ("RSPduo", 1, 2));
    let ids = |i: usize| -> Vec<String> {
        let o: serde_json::Value = serde_json::from_str(&l.devices[i].options_json).unwrap();
        o["controls"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_string()).collect()
    };
    let t1 = ids(0);
    assert!(
        ["agc", "setpoint_dbfs", "gr_db", "lna_state", "antenna", "notch_am"]
            .iter()
            .all(|x| t1.contains(&x.to_string())),
        "{t1:?}"
    );
    assert!(!t1.contains(&"bias_t".to_string()), "tuner 1 has no bias-T: {t1:?}");
    let t2 = ids(1);
    assert!(t2.contains(&"bias_t".to_string()) && !t2.contains(&"antenna".to_string()), "{t2:?}");
    let o: serde_json::Value = serde_json::from_str(&l.devices[0].options_json).unwrap();
    let antenna = o["controls"].as_array().unwrap().iter().find(|c| c["id"] == "antenna").unwrap().clone();
    let labels: Vec<&str> =
        antenna["choices"].as_array().unwrap().iter().map(|c| c["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["50 Ω", "Hi-Z"]);
    assert_eq!(
        o["controls"].as_array().unwrap().iter().find(|c| c["id"] == "notch_am").unwrap()["when"],
        serde_json::json!(["antenna", "HiZ"])
    );
}

/// The page's flat settings become the crate's: each gain mode, the antenna, notches; the LNA state left to the
/// automatic loop; nonsense refused.
#[test]
fn rsp_settings_from_the_page_become_the_crates() {
    let g = rsp_settings(r#"{"agc":"off","gr_db":45,"lna_state":3,"antenna":"HiZ","notch_am":true,"notch_dab":false}"#)
        .unwrap();
    assert_eq!(g.agc, sdrplay::Agc::Off);
    assert_eq!((g.gr_db, g.lna_state, g.antenna), (45, Some(3), Some(sdrplay::Antenna::HiZ)));
    assert!(g.notch_am && !g.notch_dab && g.notch_broadcast, "unset: the default");
    let g = rsp_settings(r#"{"agc":"api","setpoint_dbfs":-25,"lna_state":3}"#).unwrap();
    assert_eq!(g.agc, sdrplay::Agc::Api { setpoint_dbfs: -25 });
    assert_eq!(g.lna_state, Some(3));
    let g = rsp_settings(r#"{"agc":"loop","lna_state":3}"#).unwrap();
    assert_eq!((g.agc, g.lna_state), (sdrplay::Agc::Loop, None), "the loop sets the LNA");
    assert_eq!(rsp_settings("").unwrap(), sdrplay::Gain::default());
    assert!(rsp_settings(r#"{"agc":"off","gr_db":5}"#).is_err());
    assert!(rsp_settings(r#"{"agc":"warp"}"#).is_err());
    assert!(rsp_settings(r#"{"antenna":"Z"}"#).is_err());
    // (what the device is given: the crate's own form, which its engine backend reads)
    let s = Rsp(sdrplay::Sdrplay::with_api(Arc::new(sdrplay::fake::Fake::new())));
    let dev = s.device_settings(r#"{"agc":"off","gr_db":45}"#).unwrap();
    assert_eq!(engine::usbsdr::rsp::parse_settings(&dev).unwrap().gr_db, 45);
}

/// A receiver on tuner 2 through the store: it opens, shows as ours (in use by nobody else), the check then skips
/// its short stream (it would put the RSPduo into dual-tuner mode), and a save reaches the open tuner.
#[test]
fn a_receiver_on_an_rsp_through_the_store() {
    let f = sdrplay::fake::Fake::new();
    f.add(sdrplay::fake::FakeDevice::duo("D1"));
    let s = rsp_store(&f);
    s.list(false);
    let t = s.target("sdrplay:D1:2").unwrap();
    assert_eq!(t.label, "RSPduo D1 tuner 2");
    let sink = engine::AudioSink::new(Arc::new(tokio::sync::Notify::new()));
    let rx = engine::usbsdr::UsbRx::start(
        &s.devices,
        t,
        crate::diversity::tap_spec(14_040_000.0),
        false,
        sink,
        Arc::default(),
    );
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !f.streaming() {
        assert!(std::time::Instant::now() < until, "never opened");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let l = s.list(true);
    let d = l.devices.iter().find(|d| d.key == "sdrplay:D1:2").unwrap();
    assert!(d.ours && !d.in_use, "{d:?}");
    let c = &l.checks[0];
    assert!(!c.steps.iter().any(|x| x.name.to_lowercase().contains("stream")), "no stream while one runs here: {c:?}");
    assert!(c.summary.starts_with("Ready"), "{c:?}");
    s.save(pb::UsbSave {
        key: "sdrplay:D1:2".into(),
        settings_json: r#"{"agc":"off","gr_db":50,"lna_state":1}"#.into(),
        ..Default::default()
    })
    .unwrap();
    while f.channel_b().tunerParams.gain.gRdB != 50 {
        assert!(
            std::time::Instant::now() < until,
            "the IF gain reduction never set: {}",
            f.channel_b().tunerParams.gain.gRdB
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    drop(rx);
}

/// The most samples a second: an RSP's rates to choose from (the fastest the default), the saved choice the
/// device's limit; a device not listed since start-up still gets its name.
#[test]
fn the_most_samples_a_second_is_chosen_and_reaches_the_device() {
    let f = sdrplay::fake::Fake::new();
    f.add(sdrplay::fake::FakeDevice::duo("D1"));
    let s = rsp_store(&f);
    let t = s.target("sdrplay:D1:1").unwrap();
    assert_eq!((t.label.as_str(), t.max_rate), ("RSPduo D1 tuner 1", 0.0), "named before any list");
    let l = s.list(false);
    let o: serde_json::Value = serde_json::from_str(&l.devices[0].options_json).unwrap();
    let c = o["controls"].as_array().unwrap().iter().find(|c| c["id"] == "max_rate").expect("a rate choice").clone();
    let rates: Vec<f64> = c["choices"].as_array().unwrap().iter().map(|x| x["value"].as_f64().unwrap()).collect();
    assert_eq!(rates, [8e6, 6e6, 2e6]);
    assert_eq!(c["default"].as_f64(), Some(8e6));
    assert!(c["choices"][2]["label"].as_str().unwrap().starts_with("2 MS/s"), "{c}");
    s.save(pb::UsbSave {
        key: "sdrplay:D1:1".into(),
        settings_json: r#"{"agc":"loop","max_rate":2000000}"#.into(),
        ..Default::default()
    })
    .unwrap();
    let t = s.target("sdrplay:D1:1").unwrap();
    assert_eq!(t.max_rate, 2e6);
    assert_eq!(
        engine::usbsdr::rsp::parse_settings(&t.settings).unwrap().agc,
        sdrplay::Agc::Loop,
        "the rest the device's"
    );
}
