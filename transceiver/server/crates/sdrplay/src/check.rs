//! The check (ubersdr-skimmer's `--sdrplay-check`, `sdrplay::check()`): each layer in turn, as data the server can
//! show: the USB (without the API), the API's library and its version, its service, its devices, and a short
//! stream; each failure with what fixes it on this OS (and in a container).

use crate::api::{self, in_docker};
use crate::device::Device;
use crate::gain::{Agc, Gain};
use crate::model::Antenna;
use crate::stream::Ctx;
use crate::usb::UsbRsp;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    Ok,
    Info,
    Warn,
    Fail,
    Skip,
}

/// One layer: what it is, how it went, what was found, and what fixes it ("" none).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub what: String,
    pub state: StepState,
    pub detail: String,
    pub fix: String,
}

impl Step {
    fn new(what: &str) -> Step {
        Step { what: what.into(), state: StepState::Ok, detail: String::new(), fix: String::new() }
    }
}

/// The short stream's numbers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamResult {
    /// "RSPduo 223408D934 tuner 1".
    pub device: String,
    pub antenna: String,
    pub center_hz: f64,
    /// The rate claimed, and measured against this computer's clock.
    pub rate: f64,
    pub measured_rate: f64,
    pub level_dbfs: f32,
    pub peak_dbfs: f32,
    pub gain_db: f32,
    pub gr_db: u32,
    pub lna_state: u8,
    pub overloads: u64,
    /// Gaps, and blocks dropped.
    pub gaps: u64,
    pub samples: u64,
}

/// Which device the check streams from, where and for how long.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamTest {
    /// "" the first free one.
    pub serial: String,
    /// An RSPduo's tuner; 0 the first free.
    pub tuner: u8,
    pub antenna: Option<Antenna>,
    pub center_hz: f64,
    pub seconds: f64,
}

impl Default for StreamTest {
    fn default() -> Self {
        StreamTest { serial: String::new(), tuner: 0, antenna: None, center_hz: 14.05e6, seconds: 2.0 }
    }
}

/// The check's report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub steps: Vec<Step>,
    pub usb: Vec<UsbRsp>,
    pub devices: Vec<Device>,
    pub api_location: String,
    pub api_version: f32,
    pub stream: Option<StreamResult>,
}

impl Check {
    /// No step failed.
    pub fn ok(&self) -> bool {
        self.steps.iter().all(|s| s.state != StepState::Fail)
    }
    /// As ubersdr-skimmer's `--sdrplay-check` prints it.
    pub fn text(&self) -> String {
        let mut s = String::new();
        for x in &self.steps {
            let tag = match x.state {
                StepState::Ok => "ok",
                StepState::Info => "--",
                StepState::Warn => "!!",
                StepState::Fail => "XX",
                StepState::Skip => "  ",
            };
            s += &format!("[{tag}] {}: {}\n", x.what, x.detail);
            if !x.fix.is_empty() {
                s += &format!("     {}\n", x.fix);
            }
        }
        s += if self.ok() {
            "The SDRplay API works and sees its RSPs.\n"
        } else {
            "Not working yet: see the first step marked XX.\n"
        };
        s
    }
}

fn another_program() -> String {
    if cfg!(windows) {
        "Another program may have it (any SDR program using the SDRplay API): close it. Or reinstall the API (its \
         driver), and plug it in again"
            .into()
    } else if cfg!(target_os = "macos") {
        format!(
            "Another program may have it (any SDR program using the SDRplay API): close it. Or unplug it, plug it in \
             again, and restart the service: {}",
            api::service_fix()
        )
    } else if in_docker() {
        "Another program may have it: close it. On the host: the udev rule SUBSYSTEM==\"usb\", \
         ATTR{idVendor}==\"1df7\", MODE:=\"0666\" in /etc/udev/rules.d/66-sdrplay.rules, then unplug it and plug it \
         in again"
            .into()
    } else {
        "Another program may have it (any SDR program using the SDRplay API): close it. Or the service may not be \
         let open it: the API's udev rule (SUBSYSTEM==\"usb\", ATTR{idVendor}==\"1df7\", MODE:=\"0666\"), then unplug \
         it and plug it in again"
            .into()
    }
}

pub(crate) fn check(ctx: &Arc<Ctx>, stream: Option<StreamTest>) -> Check {
    let mut r = Check {
        steps: vec![],
        usb: vec![],
        devices: vec![],
        api_location: String::new(),
        api_version: 0.0,
        stream: None,
    };
    let docker = in_docker();
    // 1. The USB, without the API.
    {
        let mut s = Step::new("USB");
        match (ctx.usb)() {
            Err(how) => {
                s.state = StepState::Info;
                s.detail = format!("not looked at ({how})");
            }
            Ok(usb) if usb.is_empty() => {
                s.state = StepState::Fail;
                s.detail = "no SDRplay RSP on this computer's USB".into();
                s.fix = if docker {
                    "Plug it in, and give the container the host's USB: /dev/bus/usb:/dev/bus/usb as a volume and \
                     'c 189:* rmw' among its device cgroup rules (the RSP comes back as a new device once its \
                     firmware is loaded)"
                        .into()
                } else {
                    "Plug it in (straight into the computer, or a powered hub)".into()
                };
            }
            Ok(usb) => {
                let mut d = Vec::new();
                for u in &usb {
                    let mut x = format!("{} (1df7:{:04x})", u.model.name(), u.pid);
                    if !u.location.is_empty() {
                        x += &format!(" at {}", u.location);
                    }
                    x += if u.rom_loader { ", waiting for its firmware" } else { ", firmware loaded" };
                    if !u.driver.is_empty() {
                        x += &format!(", driver {}", u.driver);
                    }
                    d.push(x);
                }
                s.detail = d.join("; ");
                if usb.iter().any(|u| !u.node) {
                    s.state = StepState::Fail;
                    s.fix = "This container can see the RSP but not use it: give it /dev/bus/usb:/dev/bus/usb as a \
                             volume and 'c 189:* rmw' among its device cgroup rules"
                        .into();
                } else if usb.iter().any(|u| !u.driver.is_empty() && !u.driver.eq_ignore_ascii_case("winusb")) {
                    s.state = StepState::Fail;
                    s.fix = "Windows has another driver on it, not WinUSB: install SDRplay's API or OpenRSP, whose \
                             installer binds WinUSB, then plug it in again"
                        .into();
                } else if usb.iter().all(|u| u.rom_loader) {
                    s.state = StepState::Info;
                    s.fix = "Waiting for its firmware is as it should be until a program asks the API for it".into();
                }
                r.usb = usb;
            }
        }
        r.steps.push(s);
    }
    // 2. The API's library.
    let lib = {
        let mut s = Step::new("SDRplay API");
        let lib = match ctx.lib() {
            Ok(l) => {
                r.api_location = l.api.location();
                s.detail = r.api_location.clone();
                Some(l)
            }
            Err(e) => {
                s.state = StepState::Fail;
                s.detail = e.to_string();
                s.fix = "Install SDRplay's API 3.15 (sdrplay.com/api) or OpenRSP (openrsp.dev), then try again".into();
                None
            }
        };
        r.steps.push(s);
        lib
    };
    // 3. Its service, and 4. its devices.
    let mut svc = Step::new("Its service");
    let mut devs = Step::new("Devices");
    match &lib {
        None => {
            svc.state = StepState::Skip;
            devs.state = StepState::Skip;
            svc.detail = "no API".into();
            devs.detail = "no API".into();
        }
        Some(l) => match ctx.devices() {
            Ok(list) => {
                r.api_version = l.version();
                svc.detail = format!("answering, API {:.2}", r.api_version);
                r.devices = list;
                if r.devices.is_empty() {
                    devs.state = StepState::Fail;
                    if !r.usb.is_empty() {
                        devs.detail = format!(
                            "the API lists none of the {} RSP{} on USB",
                            r.usb.len(),
                            if r.usb.len() == 1 { "" } else { "s" }
                        );
                        devs.fix = another_program();
                    } else {
                        devs.detail = "none".into();
                        devs.fix = "Plug an RSP in".into();
                    }
                } else {
                    let mut d: Vec<String> = Vec::new();
                    for x in &r.devices {
                        let name = format!("{} {}", x.model, x.serial);
                        if let Some(t) = x.tuner {
                            if x.slave {
                                devs.state = StepState::Warn;
                                devs.fix = "Close the program that has the RSPduo, to have both its tuners".into();
                            }
                            d.push(format!("{name} tuner {t} ({})", x.detail));
                        } else {
                            d.push(if x.in_use { format!("{name} ({})", x.detail) } else { name });
                        }
                    }
                    devs.detail = d.join("; ");
                }
            }
            Err(e) => {
                svc.state = StepState::Fail;
                svc.detail = e.to_string();
                svc.fix = api::service_fix();
                devs.state = StepState::Skip;
                devs.detail = "the service did not answer".into();
            }
        },
    }
    r.steps.push(svc);
    r.steps.push(devs);
    // None seen on USB, yet the API has some (USB not readable here as it is to the service): not a failure.
    if !r.devices.is_empty() && r.usb.is_empty() && r.steps[0].state == StepState::Fail {
        r.steps[0].state = StepState::Info;
        r.steps[0].detail = "none seen on USB from here (the API lists some)".into();
        r.steps[0].fix.clear();
    }
    // 5. A short stream.
    if let Some(t) = stream {
        let mut s = Step::new("Stream");
        if !r.ok() {
            s.state = StepState::Skip;
            s.detail = "not tried (a step above failed)".into();
        } else {
            let pick = r.devices.iter().find(|d| {
                !d.in_use
                    && (t.serial.is_empty() || d.serial.eq_ignore_ascii_case(&t.serial))
                    && (t.tuner == 0 || d.tuner.unwrap_or(1) == t.tuner)
            });
            match pick {
                None => {
                    s.state = StepState::Skip;
                    s.detail = "not tried: no free RSP (or tuner) of those asked for".into();
                }
                Some(d) => match short_stream(ctx, d, &t) {
                    Ok((res, agc)) => {
                        s.detail = format!(
                            "{}, antenna {}, {:.3} MHz: {:.3} MS/s, ADC {:.1} dBFS (peak {:.1}), gain {:.1} dB (IF {} \
                             dB down, LNA state {}), {} overloads, {} gaps",
                            res.device,
                            res.antenna,
                            res.center_hz / 1e6,
                            res.measured_rate / 1e6,
                            res.level_dbfs,
                            res.peak_dbfs,
                            res.gain_db,
                            res.gr_db,
                            res.lna_state,
                            res.overloads,
                            res.gaps
                        );
                        if res.measured_rate < res.rate * 0.98 || res.gaps > 0 {
                            s.state = StepState::Warn;
                            s.fix = "Samples were lost: a USB port of its own (not a hub shared with disks or \
                                     cameras), or a shorter cable"
                                .into();
                        } else if agc && res.gr_db <= 21 && res.level_dbfs < -60.0 {
                            s.state = StepState::Warn;
                            s.fix = format!("Very little signal even at full gain: is an antenna on {}?", res.antenna);
                        }
                        r.stream = Some(res);
                    }
                    Err(e) => {
                        s.state = StepState::Fail;
                        s.detail = e.to_string();
                    }
                },
            }
        }
        r.steps.push(s);
    }
    r
}

fn short_stream(ctx: &Arc<Ctx>, d: &Device, t: &StreamTest) -> Result<(StreamResult, bool), crate::Error> {
    let w = crate::plan::plan_model(d.kind, t.center_hz - 24e3, t.center_hz + 24e3, ctx.beside_other(d))
        .ok_or_else(|| crate::Error::Refused(format!("no window at {:.3} MHz", t.center_hz / 1e6)))?;
    let g = Gain { antenna: t.antenna, ..Gain::default() };
    let s = ctx.open(d, &w, &g)?;
    let rx = s.blocks();
    let end = Instant::now() + Duration::from_secs_f64(t.seconds);
    while Instant::now() < end {
        let _ = rx.recv_timeout(Duration::from_millis(50));
    }
    let st = s.status();
    drop(s);
    Ok((
        StreamResult {
            device: d.name(),
            antenna: st.antenna.clone(),
            center_hz: st.center_hz,
            rate: st.rate,
            measured_rate: st.measured_rate,
            level_dbfs: st.adc_level_dbfs,
            peak_dbfs: st.adc_peak_dbfs,
            gain_db: st.gain_db,
            gr_db: st.gr_db,
            lna_state: st.lna_state,
            overloads: st.overloads,
            gaps: st.gaps + st.blocks_dropped,
            samples: st.samples,
        },
        g.agc != Agc::Off,
    ))
}
