//! The check (the skimmer's --airspyhf-check): each layer in turn, the USB, the library, the HF+s it lists (each
//! opened) and a short stream, as steps a page can show, each saying what to do when it fails.

use crate::api::UsbHf;
use crate::plan::{FASTEST, USABLE, parse_serial, plan_why, serial_text};
use crate::stream::{Options, Stream};
use crate::{Device, Gain, Library};
use serde::Serialize;
use std::time::{Duration, Instant};

/// A step's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    Ok,
    /// Worth saying, nothing wrong (older firmware, the USB not looked at).
    Info,
    /// Works, with something to put right (one HF+ in use, samples lost).
    Warn,
    Fail,
    /// Not tried: an earlier step left nothing to try it on.
    Skip,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    /// "USB", "Library", "Devices", "Stream".
    pub what: String,
    pub state: StepState,
    pub detail: String,
    /// What to do about it; empty when nothing.
    pub fix: String,
}

impl Step {
    fn new(what: &str) -> Step {
        Step { what: what.into(), state: StepState::Ok, detail: String::new(), fix: String::new() }
    }
}

/// The short stream: from which HF+ (empty: the only one, or the first listed that isn't in use), where, how long.
#[derive(Clone, Debug)]
pub struct StreamTest {
    pub serial: String,
    pub center_hz: f64,
    pub seconds: f64,
}

impl Default for StreamTest {
    fn default() -> StreamTest {
        StreamTest { serial: String::new(), center_hz: 14.05e6, seconds: 2.0 }
    }
}

/// The check's steps and what it found.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Check {
    pub steps: Vec<Step>,
    pub usb: Vec<UsbHf>,
    pub devices: Vec<Device>,
    /// libairspyhf's version.
    pub library: String,
    /// The stream's, when one ran: samples a second, mean and peak level (dBFS), samples lost.
    pub rate: f64,
    pub level_dbfs: f32,
    pub peak_dbfs: f32,
    pub dropped: u64,
}

impl Check {
    /// No step failed.
    pub fn ok(&self) -> bool {
        self.steps.iter().all(|s| s.state != StepState::Fail)
    }

    /// As the skimmer's --airspyhf-check prints it.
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
        s += if self.ok() { "The HF+ works.\n" } else { "Not working yet: see the first step marked XX.\n" };
        s
    }

    pub fn step(&self, what: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.what == what)
    }
}

/// Every layer of the built-in library, and a 2 s stream from 14.05 MHz.
pub fn check() -> Check {
    check_with(&Library::system(), Some(&StreamTest::default()))
}

fn in_docker() -> bool {
    !cfg!(windows) && std::path::Path::new("/.dockerenv").exists()
}

fn rates_text(rates: &[(u32, bool)]) -> String {
    if rates.is_empty() {
        return "none said".into();
    }
    let v: Vec<String> = rates.iter().map(|r| (r.0 / 1000).to_string()).collect();
    format!("{} kS/s", v.join(", "))
}

const UDEV_RULE: &str = "the udev rule SUBSYSTEM==\"usb\", ATTR{idVendor}==\"03eb\", ATTR{idProduct}==\"800c\", \
     MODE:=\"0666\" in /etc/udev/rules.d/52-airspyhf.rules, then sudo udevadm control --reload and unplug it and plug \
     it in again";

/// Each layer through `lib`, and (with `stream`) a short stream.
pub fn check_with(lib: &Library, stream: Option<&StreamTest>) -> Check {
    let mut r = Check { library: lib.version(), level_dbfs: -200.0, peak_dbfs: -200.0, ..Default::default() };
    let docker = in_docker();

    let mut usb = Step::new("USB");
    let (list, how) = lib.api().usb();
    r.usb = list;
    if let Some(how) = how {
        usb.state = StepState::Info;
        usb.detail = how;
    } else if r.usb.is_empty() {
        usb.state = StepState::Fail;
        usb.detail = "no Airspy HF+ (03EB:800C) on USB".into();
        usb.fix = if docker {
            "Plug it into the host, and give the container its USB: /dev/bus/usb:/dev/bus/usb and a \
             device_cgroup_rules line for USB (c 189:* rmw)"
                .into()
        } else {
            "Plug it in (a USB port of its own, not a hub shared with disks or cameras)".into()
        };
    } else {
        let mut where_ = Vec::new();
        let (mut nodes, mut winusb) = (true, true);
        for u in &r.usb {
            let mut w = if u.location.is_empty() { "found".to_string() } else { u.location.clone() };
            if !u.driver.is_empty() {
                w += &format!(" (driver {})", u.driver);
            }
            where_.push(w);
            nodes &= u.node;
            winusb &= u.driver.is_empty() || u.driver.eq_ignore_ascii_case("winusb");
        }
        usb.detail = format!("{} HF+: {}", r.usb.len(), where_.join("; "));
        if !nodes {
            usb.state = StepState::Fail;
            usb.fix = "This container was not given the host's USB: /dev/bus/usb:/dev/bus/usb in its volumes, and a \
                       device_cgroup_rules line for USB (c 189:* rmw)"
                .into();
        } else if !winusb {
            usb.state = StepState::Fail;
            usb.fix = "Windows has another driver on it: install Airspy's WinUSB driver (airspy.com/download), or \
                       with Zadig (zadig.akeo.ie) put WinUSB on the AirSpy HF+, then unplug it and plug it in again"
                .into();
        }
    }
    r.steps.push(usb);

    let mut libs = Step::new("Library");
    libs.state = StepState::Info;
    libs.detail = format!("libairspyhf {} and libusb {}, built in", r.library, lib.api().libusb_version());
    r.steps.push(libs);

    let mut devs = Step::new("Devices");
    match lib.devices() {
        Ok(d) => r.devices = d,
        Err(e) => {
            devs.state = StepState::Fail;
            devs.detail = e.to_string();
        }
    }
    if devs.state != StepState::Fail {
        if r.devices.len() < r.usb.len() {
            devs.state = StepState::Fail;
            devs.detail = format!("the library lists {} of the {} HF+ on USB", r.devices.len(), r.usb.len());
            devs.fix = if cfg!(windows) {
                "Windows may not have WinUSB on it: Airspy's WinUSB driver (airspy.com/download) or Zadig; or unplug \
                 it and plug it in again"
                    .into()
            } else if cfg!(target_os = "macos") {
                "Unplug it and plug it in again".into()
            } else if docker {
                format!("On the host: {UDEV_RULE}")
            } else {
                format!("This user may not open it: {UDEV_RULE}")
            };
        } else if r.devices.is_empty() {
            devs.state = if r.usb.is_empty() { StepState::Skip } else { StepState::Fail };
            devs.detail = "the library lists none".into();
        } else {
            let mut d = Vec::new();
            let (mut busy, mut old) = (false, false);
            for x in &r.devices {
                if x.in_use && !x.streaming_here {
                    d.push(format!("{}: in use", x.serial));
                    busy = true;
                    continue;
                }
                let fw = if x.firmware.is_empty() { "?" } else { &x.firmware };
                let here = if x.streaming_here { " (streaming here)" } else { "" };
                d.push(format!("{}, firmware {fw}, {}{here}", x.serial, rates_text(&x.rates)));
                old |= x.fastest() < FASTEST;
            }
            devs.detail = d.join("; ");
            if busy {
                devs.state = StepState::Warn;
                devs.fix = format!("One {}", crate::error::IN_USE);
            } else if old {
                devs.state = StepState::Info;
                devs.fix = format!(
                    "Firmware R6 (airspy.com/downloads) gives 1475 kS/s ({:.0} kHz) and retunes without a gap; this \
                     one is fine for one band",
                    USABLE * FASTEST as f64 / 1e3
                );
            }
        }
    }
    let devs_failed = devs.state == StepState::Fail;
    r.steps.push(devs);

    if let Some(t) = stream {
        let s = stream_step(lib, t, devs_failed, &mut r);
        r.steps.push(s);
    }
    r
}

fn stream_step(lib: &Library, t: &StreamTest, devs_failed: bool, r: &mut Check) -> Step {
    let mut s = Step::new("Stream");
    // Which: the one named, or the only one, or the first listed not in use (a deviation from the skimmer, which
    // refuses to choose between two: a check should still stream).
    let wanted = parse_serial(&t.serial).unwrap_or(0);
    let pick: Option<&Device> = if devs_failed || r.devices.is_empty() {
        None
    } else if wanted != 0 {
        let d = r.devices.iter().find(|d| d.serial_number() == wanted);
        if d.is_none() {
            s.detail = format!("no HF+ {} listed", serial_text(wanted));
        }
        d
    } else {
        r.devices.iter().find(|d| !d.in_use).or(r.devices.first())
    };
    let Some(dev) = pick.cloned() else {
        s.state = StepState::Skip;
        if s.detail.is_empty() {
            s.detail = "no HF+ to stream from".into();
        }
        return s;
    };
    if dev.streaming_here {
        s.state = StepState::Skip;
        s.detail = format!("{}: streaming in this program already (its stream's status says how it goes)", dev.serial);
        return s;
    }
    if dev.in_use {
        s.state = StepState::Fail;
        s.detail = format!("{}: {}", dev.serial, if dev.detail.is_empty() { "in use" } else { &dev.detail });
        return s;
    }
    let w = match plan_why(&dev.rates, t.center_hz - 10e3, t.center_hz + 10e3) {
        Ok(w) => w,
        Err(e) => {
            s.state = StepState::Fail;
            s.detail = e.to_string();
            return s;
        }
    };
    let gain = Gain::default();
    match Stream::open_in(lib, &dev, &w, &gain, &Options::default()) {
        Err(e) => {
            s.state = StepState::Fail;
            s.detail = e.to_string();
        }
        Ok(st) => {
            let blocks = st.blocks();
            let end = Instant::now() + Duration::from_secs_f64(t.seconds.max(0.0));
            while Instant::now() < end {
                let _ = blocks.recv_timeout(end.saturating_duration_since(Instant::now()));
            }
            let st2 = st.status();
            st.close();
            r.rate = st2.measured_rate;
            r.level_dbfs = st2.level_dbfs;
            r.peak_dbfs = st2.peak_dbfs;
            r.dropped = st2.dropped + st2.queue_dropped;
            s.detail = format!(
                "{}, {:.3} MHz: {:.3} MS/s ({} kS/s set), level {:.1} dBFS (peak {:.1}), {}, {} samples dropped",
                dev.serial,
                t.center_hz / 1e6,
                st2.measured_rate / 1e6,
                w.sample_rate() / 1000,
                st2.level_dbfs,
                st2.peak_dbfs,
                gain,
                r.dropped
            );
            if st2.measured_rate < w.rate * 0.98 || r.dropped > 0 {
                s.state = StepState::Warn;
                s.fix = "Samples were lost: a USB port of its own (not a hub shared with disks or cameras), or a \
                         shorter cable"
                    .into();
            } else if st2.level_dbfs < -100.0 {
                s.state = StepState::Warn;
                s.fix = "Very little signal: is the antenna on its HF input?".into();
            }
        }
    }
    s
}
