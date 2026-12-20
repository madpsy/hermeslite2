//! SDRs on this server's USB (an SDRplay RSP, an Airspy HF+) as receivers: what's plugged in, each one's name,
//! calibration and settings (saved in the database, shared by every session), each kind's check, and how a
//! receiver opens one. The devices themselves run in the engine (engine::usbsdr): one thread a device, shared by
//! this server's receivers on it.
//!
//! A device's key: "airspyhf:<serial>", "sdrplay:<serial>:<tuner>" (an RSPduo's tuners are a device each).

use engine::usbsdr::{Opener, Target, UsbSdrs as Devices};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::watch;
use wire::pb;

const SETTING: &str = "usb_sdrs";
const CAL_MAX_DB: f32 = 40.0;

/// One kind of device: how to list, check, open and set them up.
pub trait Kind: Send + Sync {
    /// "airspyhf", "sdrplay": the key's first part.
    fn kind(&self) -> &'static str;
    /// What's plugged in now (each with its key, model, serial, tuner, in use, detail and options); `here`: whether
    /// this server has a key open now (a device we're streaming from is described from that, not opened again).
    fn list(&self, here: &dyn Fn(&str) -> bool) -> Result<Vec<pb::UsbDevice>, String>;
    /// The kind's check, layer by layer (blocking: it may stream for a moment).
    fn check(&self, here: &dyn Fn(&str) -> bool) -> pb::UsbCheck;
    /// How a receiver opens the device with this key (None: not this kind's).
    fn opener(&self, key: &str) -> Option<Opener>;
    /// Settings as the page sends them: Ok when this kind takes them.
    fn validate(&self, settings_json: &str) -> Result<(), String>;
    /// Settings as saved (the page's controls' values) as the device takes them (its crate's form).
    fn device_settings(&self, settings_json: &str) -> Result<String, String> {
        Ok(settings_json.to_string())
    }
}

/// One of a device's controls, for the page to draw without knowing the kind: its value is `settings[id]` in the
/// device's settings JSON (absent: `default`).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Control {
    pub id: String,
    pub label: String,
    /// "select" (one of `choices`), "toggle" (true/false), "range" (`min`..`max` by `step`, a number).
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unit: String,
    pub default: serde_json::Value,
    /// Shown only while another control has this value: (its id, the value).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<(String, serde_json::Value)>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub help: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Choice {
    pub value: serde_json::Value,
    pub label: String,
}

/// What a device offers, as `UsbDevice::options_json`: its controls, where it tunes, the widest it takes at once.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Options {
    pub controls: Vec<Control>,
    pub lo_hz: f64,
    pub hi_hz: f64,
    pub max_span_hz: f64,
    /// Something to know about it (old firmware, its levels uncalibrated).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl Control {
    pub fn toggle(id: &str, label: &str, default: bool) -> Control {
        Control {
            id: id.into(),
            label: label.into(),
            kind: "toggle",
            choices: Vec::new(),
            min: None,
            max: None,
            step: None,
            unit: String::new(),
            default: default.into(),
            when: None,
            help: String::new(),
        }
    }

    pub fn select(id: &str, label: &str, choices: Vec<Choice>, default: serde_json::Value) -> Control {
        Control { kind: "select", choices, default, ..Control::toggle(id, label, false) }
    }

    pub fn range(id: &str, label: &str, (min, max, step): (f64, f64, f64), unit: &str, default: f64) -> Control {
        Control {
            kind: "range",
            min: Some(min),
            max: Some(max),
            step: Some(step),
            unit: unit.into(),
            default: default.into(),
            ..Control::toggle(id, label, false)
        }
    }

    pub fn when(mut self, id: &str, v: impl Into<serde_json::Value>) -> Control {
        self.when = Some((id.into(), v.into()));
        self
    }

    pub fn help(mut self, h: &str) -> Control {
        self.help = h.into();
        self
    }
}

pub fn choice(value: impl Into<serde_json::Value>, label: impl Into<String>) -> Choice {
    Choice { value: value.into(), label: label.into() }
}

/// Every kind's "most samples a second" (the window never faster: less CPU, the panes show less of the band),
/// from its rates (S/s, how wide each shows), the fastest the default.
fn rate_control(mut rates: Vec<(f64, f64)>) -> Option<Control> {
    rates.sort_by(|a, b| b.0.total_cmp(&a.0));
    rates.dedup_by(|a, b| a.0 == b.0);
    if rates.len() < 2 {
        return None;
    }
    let label = |r: f64| if r >= 1e6 { format!("{} MS/s", r / 1e6) } else { format!("{} kS/s", r / 1e3) };
    let choices = rates
        .iter()
        .map(|&(r, wide)| {
            let across = if wide >= 1e6 {
                format!("{} MHz", (wide / 1e5).round() / 10.0)
            } else {
                format!("{} kHz", (wide / 1e3).round())
            };
            choice(r, format!("{} ({across} across)", label(r)))
        })
        .collect();
    Some(
        Control::select("max_rate", "Most samples a second", choices, rates[0].0.into())
            .help("Its window is never faster than this: less of this computer's CPU, less of the band in the panes"),
    )
}

/// The most samples a second saved in a device's settings (0: no limit).
fn max_rate_of(flat: &str) -> f64 {
    serde_json::from_str::<serde_json::Value>(flat)
        .ok()
        .and_then(|v| v.get("max_rate").and_then(|x| x.as_f64()))
        .filter(|r| r.is_finite() && *r > 0.0)
        .unwrap_or(0.0)
}

/// An HF+'s controls: its AGC (and threshold) or a fixed attenuator, and its preamp (the crate's `Gain`, as JSON).
fn airspy_options(c: &airspyhf::Capabilities, rates: &[(u32, bool)]) -> Options {
    let mut controls = vec![Control::toggle("agc", "AGC", true).help("The HF+'s own gain control")];
    if !c.agc_thresholds.is_empty() {
        controls.push(
            Control::select(
                "low_threshold",
                "AGC threshold",
                vec![choice(false, "High"), choice(true, "Low")],
                false.into(),
            )
            .when("agc", true),
        );
    }
    controls.push(
        Control::select(
            "att_db",
            "Attenuator",
            c.att_steps_db.iter().map(|&d| choice(d, format!("{d} dB"))).collect(),
            0.into(),
        )
        .when("agc", false),
    );
    if c.preamp {
        controls.push(
            Control::toggle("preamp", "Preamp", false).help(&format!(
                "+{:.0} dB ahead of the ADC (made up for in its digital gain: levels stay)",
                c.preamp_db
            )),
        );
    }
    let w = |r: u32| airspyhf::Window::at(r, true, 0.0);
    if let Some(r) =
        rate_control(rates.iter().map(|&(r, _)| (r as f64, w(r).usable_hi_hz - w(r).usable_lo_hz)).collect())
    {
        controls.push(r);
    }
    Options {
        controls,
        lo_hz: c.lo_hz,
        hi_hz: c.hi_hz,
        max_span_hz: c.max_span_hz,
        note: if c.firmware_r6_wider {
            "Its firmware is older than R6: R6 takes it to 1180 kHz at once".into()
        } else {
            String::new()
        },
    }
}

/// A saved device.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Saved {
    pub key: String,
    pub label: String,
    pub cal_db: f32,
    pub settings: String,
    /// As it was last seen (shown while it's unplugged).
    pub model: String,
    pub serial: String,
    pub tuner: u32,
}

pub struct UsbSdrs {
    db: Arc<station::Db>,
    kinds: Vec<Box<dyn Kind>>,
    pub devices: Arc<Devices>,
    saved: Mutex<Vec<Saved>>,
    /// Bumped at each change of the saved list (sessions send the list again).
    saved_v: watch::Sender<u64>,
    /// The last listing, for a session that's just joined.
    last: Mutex<Vec<pb::UsbDevice>>,
}

fn clean_label(s: &str) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(60).collect()
}

fn clamp_cal(db: f32) -> f32 {
    if db.is_finite() { db.clamp(-CAL_MAX_DB, CAL_MAX_DB) } else { 0.0 }
}

fn kind_of(key: &str) -> &str {
    key.split(':').next().unwrap_or("")
}

impl UsbSdrs {
    /// This server's kinds: the SDRplay API (loaded when it's installed) and the Airspy HF+ (built in).
    pub fn new(db: Arc<station::Db>) -> Arc<Self> {
        Self::with_kinds(
            db,
            vec![Box::new(Rsp(sdrplay::Sdrplay::system())), Box::new(Airspy(airspyhf::Library::system()))],
        )
    }

    pub fn with_kinds(db: Arc<station::Db>, kinds: Vec<Box<dyn Kind>>) -> Arc<Self> {
        let saved: Vec<Saved> = db.setting(SETTING).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        Arc::new(UsbSdrs {
            db,
            kinds,
            devices: Devices::new(),
            saved: Mutex::new(saved),
            saved_v: watch::channel(0).0,
            last: Mutex::default(),
        })
    }

    pub fn subscribe_saved(&self) -> watch::Receiver<u64> {
        self.saved_v.subscribe()
    }

    fn store(&self, list: &[Saved]) {
        self.db.set_setting(SETTING, Some(&serde_json::to_string(list).unwrap_or_default()));
        self.saved_v.send_modify(|v| *v += 1);
    }

    fn kind(&self, key: &str) -> Option<&dyn Kind> {
        let k = kind_of(key);
        self.kinds.iter().find(|x| x.kind() == k).map(|b| b.as_ref())
    }

    /// What's plugged in, and what's saved (blocking: it asks each kind's driver); with `check`, each kind's check
    /// too. A kind that can't list (its driver missing) says so in its check, and lists nothing.
    pub fn list(&self, check: bool) -> pb::UsbDevices {
        let here = |key: &str| self.devices.is_open(key);
        let mut found: Vec<pb::UsbDevice> = Vec::new();
        for k in &self.kinds {
            if let Ok(v) = k.list(&here) {
                found.extend(v);
            }
        }
        let checks = if check { self.kinds.iter().map(|k| k.check(&here)).collect() } else { Vec::new() };
        let devices = self.merge(found);
        *self.last.lock() = devices.clone();
        pb::UsbDevices { devices, checks, at_ms: crate::spots::now_ms() }
    }

    /// The last listing (none taken yet: the saved ones, as unplugged), with the saved settings as they are now.
    pub fn last(&self) -> pb::UsbDevices {
        let found: Vec<pb::UsbDevice> = self.last.lock().iter().filter(|d| d.present).cloned().collect();
        pb::UsbDevices { devices: self.merge(found), checks: Vec::new(), at_ms: crate::spots::now_ms() }
    }

    /// The devices found, each with its saved entry, then the saved ones not plugged in.
    fn merge(&self, found: Vec<pb::UsbDevice>) -> Vec<pb::UsbDevice> {
        let saved = self.saved.lock().clone();
        let mut out: Vec<pb::UsbDevice> = found
            .into_iter()
            .map(|mut d| {
                d.present = true;
                d.ours = self.devices.is_open(&d.key);
                if let Some(s) = saved.iter().find(|s| s.key == d.key) {
                    d.saved = true;
                    d.label = s.label.clone();
                    d.cal_db = s.cal_db;
                    d.settings_json = s.settings.clone();
                }
                d
            })
            .collect();
        for s in &saved {
            if !out.iter().any(|d| d.key == s.key) {
                out.push(pb::UsbDevice {
                    key: s.key.clone(),
                    kind: kind_of(&s.key).to_string(),
                    model: s.model.clone(),
                    serial: s.serial.clone(),
                    tuner: s.tuner,
                    present: false,
                    ours: self.devices.is_open(&s.key),
                    detail: "not plugged in".into(),
                    label: s.label.clone(),
                    cal_db: s.cal_db,
                    settings_json: s.settings.clone(),
                    saved: true,
                    ..Default::default()
                });
            }
        }
        out
    }

    /// Where a receiver on the device with this key goes: its opener, name, calibration and settings.
    pub fn target(&self, key: &str) -> Result<Target, String> {
        let kind = self.kind(key).ok_or_else(|| format!("{key}: not a kind of SDR this server knows"))?;
        let open = kind.opener(key).ok_or_else(|| format!("{key}: not a device key"))?;
        let saved = self.saved.lock().iter().find(|s| s.key == key).cloned();
        // (not listed since this server started, as when a session brings its receivers back: listed now, for its
        // name)
        let seen = match self.last.lock().iter().find(|d| d.key == key).cloned() {
            Some(d) => Some(d),
            None if saved.as_ref().is_none_or(|s| s.label.is_empty()) => {
                kind.list(&|k| self.devices.is_open(k)).unwrap_or_default().into_iter().find(|d| d.key == key)
            }
            None => None,
        };
        let flat = saved.as_ref().map_or("", |s| s.settings.as_str());
        let (settings, max_rate) = (kind.device_settings(flat)?, max_rate_of(flat));
        let label = match (&saved, &seen) {
            (Some(s), _) if !s.label.is_empty() => s.label.clone(),
            (_, Some(d)) => default_label(d),
            (Some(s), None) if !s.model.is_empty() => format!("{} {}", s.model, s.serial),
            _ => key.to_string(),
        };
        Ok(Target {
            key: key.to_string(),
            label,
            open,
            cal_db: saved.as_ref().map_or(0.0, |s| s.cal_db),
            settings,
            max_rate,
        })
    }

    /// A device's name, calibration and settings saved (and applied to it at once if it's open). Err: why not.
    pub fn save(&self, s: pb::UsbSave) -> Result<(), String> {
        let kind = self.kind(&s.key).ok_or_else(|| format!("{}: not a kind of SDR this server knows", s.key))?;
        kind.opener(&s.key).ok_or_else(|| format!("{}: not a device key", s.key))?;
        kind.validate(&s.settings_json)?;
        let seen = self.last.lock().iter().find(|d| d.key == s.key).cloned();
        let mut list = self.saved.lock();
        let entry = match list.iter().position(|x| x.key == s.key) {
            Some(i) => &mut list[i],
            None => {
                list.push(Saved { key: s.key.clone(), ..Default::default() });
                list.last_mut().unwrap()
            }
        };
        entry.label = clean_label(&s.label);
        entry.cal_db = clamp_cal(s.cal_db);
        entry.settings = s.settings_json.trim().to_string();
        if let Some(d) = seen {
            entry.model = d.model;
            entry.serial = d.serial;
            entry.tuner = d.tuner;
        }
        let l = list.clone();
        drop(list);
        self.store(&l);
        if self.devices.is_open(&s.key) {
            self.devices.configure(&self.target(&s.key)?);
        }
        Ok(())
    }

    pub fn forget(&self, key: &str) -> bool {
        let mut list = self.saved.lock();
        let n = list.len();
        list.retain(|s| s.key != key);
        if list.len() == n {
            return false;
        }
        let l = list.clone();
        drop(list);
        self.store(&l);
        true
    }
}

/// A device's name when none is saved: its model and serial (and an RSPduo's tuner).
pub fn default_label(d: &pb::UsbDevice) -> String {
    match d.tuner {
        0 => format!("{} {}", d.model, d.serial),
        t => format!("{} {} tuner {t}", d.model, d.serial),
    }
}

fn step_state(s: airspyhf::StepState) -> pb::usb_check_step::State {
    use airspyhf::StepState as A;
    use pb::usb_check_step::State as P;
    match s {
        A::Ok | A::Info => P::Ok,
        A::Warn => P::Warn,
        A::Fail => P::Fail,
        A::Skip => P::Skip,
    }
}

/// SDRplay RSPs (an RSPduo's tuners each a device), through the SDRplay API (SDRplay's own or OpenRSP's, loaded when
/// first wanted: nothing listed without it, and the check says what's missing).
pub struct Rsp(pub sdrplay::Sdrplay);

/// An RSP's controls (flat, for the page; `rsp_settings` makes the crate's `Gain` of them): its AGC (this server's
/// loop, the API's, or fixed), the setpoint or the IF gain reduction, the LNA state, the antenna, notches, bias-T.
fn rsp_options(d: &sdrplay::Device) -> Options {
    let o = d.options();
    let mut c = vec![
        Control::select(
            "agc",
            "Gain",
            vec![choice("loop", "Automatic"), choice("api", "SDRplay's AGC"), choice("off", "Fixed")],
            "loop".into(),
        )
        .help("Automatic: slow, the IF gain first and the LNA when that runs out, every block's gain exact for the levels. SDRplay's AGC: fast, its steps not marked in the samples"),
        Control::range("setpoint_dbfs", "AGC setpoint", (-60.0, -10.0, 1.0), "dBFS", -30.0).when("agc", "api"),
        Control::range("gr_db", "IF gain reduction", (o.gr_min_db as f64, o.gr_max_db as f64, 1.0), "dB", 40.0)
            .when("agc", "off")
            .help("More is less gain"),
    ];
    if o.lna_states > 1 {
        let states = (0..o.lna_states)
            .map(|i| match o.lna_gr_db.get(i as usize) {
                Some(gr) => choice(i, format!("{i} (−{gr} dB)")),
                None => choice(i, i.to_string()),
            })
            .collect();
        c.push(
            Control::select("lna_state", "LNA state", states, sdrplay::default_lna(d.kind, false).into())
                .when("agc", "off")
                .help("More is less gain (the reductions at 14 MHz)"),
        );
    }
    if o.antennas.len() > 1 {
        let first = serde_json::to_value(o.antennas[0].antenna).unwrap_or_default();
        c.push(Control::select(
            "antenna",
            "Antenna",
            o.antennas
                .iter()
                .map(|p| choice(serde_json::to_value(p.antenna).unwrap_or_default(), p.label.clone()))
                .collect(),
            first,
        ));
    }
    if o.notch_broadcast {
        c.push(Control::toggle("notch_broadcast", "Broadcast notch", true).help("MW and FM broadcast filtered out"));
    }
    if o.notch_dab {
        c.push(Control::toggle("notch_dab", "DAB notch", true));
    }
    if o.notch_am {
        c.push(Control::toggle("notch_am", "MW notch (Hi-Z)", false).when("antenna", "HiZ"));
    }
    if o.bias_t {
        c.push(
            Control::toggle("bias_t", "Bias-T", false)
                .help("Power on the antenna input: only with an active antenna or preamp that wants it"),
        );
    }
    // (an RSPduo's tuner while the other runs: low IF only, nothing to choose)
    if let Some(r) = rate_control(
        [sdrplay::WIDE12, sdrplay::WIDE14, sdrplay::LOW_IF]
            .iter()
            .filter(|f| f.usable <= o.max_span_hz + 1.0)
            .map(|f| (f.rate, f.usable))
            .collect(),
    ) {
        c.push(r);
    }
    Options {
        controls: c,
        lo_hz: sdrplay::min_hz(d.kind),
        hi_hz: 2e9,
        max_span_hz: o.max_span_hz,
        note: if o.other_tuner_in_use {
            "Its other tuner is in use: both run at once in dual-tuner mode, each up to 1.4 MHz wide".into()
        } else {
            String::new()
        },
    }
}

/// The page's flat RSP settings as the crate's `Gain` (JSON); empty: the crate's defaults.
fn rsp_settings(flat: &str) -> Result<sdrplay::Gain, String> {
    if flat.trim().is_empty() {
        return Ok(sdrplay::Gain::default());
    }
    let v: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(flat).map_err(|e| format!("its settings: {e}"))?;
    let d = sdrplay::Gain::default();
    let num = |k: &str| v.get(k).and_then(|x| x.as_f64());
    let flag = |k: &str, def: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(def);
    let agc = match v.get("agc").and_then(|x| x.as_str()).unwrap_or("loop") {
        "loop" => sdrplay::Agc::Loop,
        "api" => sdrplay::Agc::Api {
            setpoint_dbfs: num("setpoint_dbfs").unwrap_or(-30.0).round().clamp(-60.0, -10.0) as i32,
        },
        "off" => sdrplay::Agc::Off,
        x => return Err(format!("its gain: {x}?")),
    };
    let gr = num("gr_db").unwrap_or(d.gr_db as f64).round();
    if !(sdrplay::GR_MIN as f64..=sdrplay::GR_MAX as f64).contains(&gr) {
        return Err(format!("the IF gain reduction is {} to {} dB, not {gr}", sdrplay::GR_MIN, sdrplay::GR_MAX));
    }
    let antenna = match v.get("antenna") {
        Some(a) if !a.is_null() => Some(serde_json::from_value(a.clone()).map_err(|_| format!("its antenna: {a}?"))?),
        _ => None,
    };
    Ok(sdrplay::Gain {
        agc,
        gr_db: gr as u8,
        // (the LNA state is the loop's to set while it runs)
        lna_state: if agc == sdrplay::Agc::Loop {
            None
        } else {
            num("lna_state").map(|x| x.round().clamp(0.0, 30.0) as u8)
        },
        antenna,
        notch_broadcast: flag("notch_broadcast", d.notch_broadcast),
        notch_dab: flag("notch_dab", d.notch_dab),
        notch_am: flag("notch_am", d.notch_am),
        bias_t: flag("bias_t", d.bias_t),
    })
}

fn rsp_state(s: sdrplay::StepState) -> pb::usb_check_step::State {
    use pb::usb_check_step::State as P;
    use sdrplay::StepState as S;
    match s {
        S::Ok | S::Info => P::Ok,
        S::Warn => P::Warn,
        S::Fail => P::Fail,
        S::Skip => P::Skip,
    }
}

impl Kind for Rsp {
    fn kind(&self) -> &'static str {
        "sdrplay"
    }

    fn list(&self, here: &dyn Fn(&str) -> bool) -> Result<Vec<pb::UsbDevice>, String> {
        let devs = self.0.devices().map_err(|e| e.to_string())?;
        Ok(devs
            .into_iter()
            .map(|d| {
                let key = engine::usbsdr::rsp::key(&d.serial, d.tuner);
                pb::UsbDevice {
                    in_use: d.in_use && !here(&key),
                    key,
                    kind: "sdrplay".into(),
                    model: d.model.clone(),
                    serial: d.serial.clone(),
                    tuner: d.tuner.unwrap_or(0) as u32,
                    present: true,
                    detail: d.detail.clone(),
                    options_json: serde_json::to_string(&rsp_options(&d)).unwrap_or_default(),
                    ..Default::default()
                }
            })
            .collect())
    }

    fn check(&self, here: &dyn Fn(&str) -> bool) -> pb::UsbCheck {
        // (a short stream only while none streams here: on an RSPduo it would put the tuner in use into dual-tuner
        // mode)
        let busy =
            self.0.devices().unwrap_or_default().iter().any(|d| here(&engine::usbsdr::rsp::key(&d.serial, d.tuner)));
        let c = self.0.check_with((!busy).then(sdrplay::StreamTest::default));
        let summary = match c.steps.iter().find(|s| s.state == sdrplay::StepState::Fail) {
            Some(s) => format!("{}: {}", s.what, s.detail),
            None if c.devices.is_empty() => "No RSP found.".into(),
            None => format!(
                "Ready: {} found (API {:.2}).",
                c.devices.iter().map(|d| d.name()).collect::<Vec<_>>().join(", "),
                c.api_version
            ),
        };
        pb::UsbCheck {
            kind: "sdrplay".into(),
            steps: c
                .steps
                .iter()
                .map(|s| pb::UsbCheckStep {
                    name: s.what.clone(),
                    state: rsp_state(s.state) as i32,
                    detail: s.detail.clone(),
                    fix: s.fix.clone(),
                })
                .collect(),
            summary,
        }
    }

    fn opener(&self, key: &str) -> Option<Opener> {
        engine::usbsdr::rsp::parse_key(key)?;
        Some(engine::usbsdr::rsp::opener_in(self.0.clone(), key.to_string()))
    }

    fn validate(&self, settings_json: &str) -> Result<(), String> {
        rsp_settings(settings_json).map(|_| ())
    }

    fn device_settings(&self, settings_json: &str) -> Result<String, String> {
        Ok(serde_json::to_string(&rsp_settings(settings_json)?).unwrap_or_default())
    }
}

/// The Airspy HF+ family, through libairspyhf (built into this server, with libusb).
pub struct Airspy(pub airspyhf::Library);

impl Kind for Airspy {
    fn kind(&self) -> &'static str {
        "airspyhf"
    }

    fn list(&self, _here: &dyn Fn(&str) -> bool) -> Result<Vec<pb::UsbDevice>, String> {
        let devs = self.0.devices().map_err(|e| e.to_string())?;
        Ok(devs
            .into_iter()
            .map(|d| pb::UsbDevice {
                key: engine::usbsdr::airspy::key(&d.serial),
                kind: "airspyhf".into(),
                model: d.model.clone(),
                serial: d.serial.clone(),
                tuner: 0,
                present: true,
                in_use: d.in_use && !d.streaming_here,
                detail: if d.detail.is_empty() { format!("firmware {}", d.firmware) } else { d.detail.clone() },
                options_json: serde_json::to_string(&airspy_options(&d.capabilities(), &d.rates)).unwrap_or_default(),
                ..Default::default()
            })
            .collect())
    }

    fn check(&self, here: &dyn Fn(&str) -> bool) -> pb::UsbCheck {
        // (a stream for a moment from one not ours: the check opens it, so one this server streams from is skipped)
        let devs = self.0.devices().unwrap_or_default();
        let free = devs.iter().find(|d| !d.in_use && !here(&engine::usbsdr::airspy::key(&d.serial)));
        let test = free.map(|d| airspyhf::StreamTest { serial: d.serial.clone(), ..Default::default() });
        let c = airspyhf::check_with(&self.0, test.as_ref());
        let summary = match c.steps.iter().find(|s| s.state == airspyhf::StepState::Fail) {
            Some(s) => format!("{}: {}", s.what, s.detail),
            None if c.devices.is_empty() => "No Airspy HF+ plugged in.".into(),
            None => format!("Ready: {} Airspy HF+ found.", c.devices.len()),
        };
        pb::UsbCheck {
            kind: "airspyhf".into(),
            steps: c
                .steps
                .iter()
                .map(|s| pb::UsbCheckStep {
                    name: s.what.clone(),
                    state: step_state(s.state) as i32,
                    detail: s.detail.clone(),
                    fix: s.fix.clone(),
                })
                .collect(),
            summary,
        }
    }

    fn opener(&self, key: &str) -> Option<Opener> {
        let serial = key.strip_prefix("airspyhf:")?;
        airspyhf::parse_serial(serial)?;
        Some(engine::usbsdr::airspy::opener_in(self.0.clone(), serial.to_string()))
    }

    fn validate(&self, settings_json: &str) -> Result<(), String> {
        if settings_json.trim().is_empty() {
            return Ok(());
        }
        let g: airspyhf::Gain = serde_json::from_str(settings_json).map_err(|e| format!("its settings: {e}"))?;
        g.validate().map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests;
