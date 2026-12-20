//! Airspy HF+ receivers (the HF+ Dual Port, the HF+ Discovery and the Ranger) as a receive-only wideband I/Q source,
//! through Airspy's libairspyhf and libusb, both built in (vendor/SOURCES.txt: libairspyhf's master at eebf116c,
//! whose fixes no packaged version has, and libusb 1.0.30 without udev). Nothing to install on macOS; on Linux, the
//! HF+'s udev rule for a user to open it; on Windows, the WinUSB driver Windows gives it (or Airspy's).
//!
//! Ported from ubersdr-skimmer's Airspy HF+ backend (src/airspy_hf.cpp, its pretend library in
//! tests/fake_airspyhf.h), step by step; what the skimmer did with the stream (cutting it into bands) is the
//! server's here: this crate hands over the HF+'s whole stream.
//!
//! - [`devices`]: every HF+ the library lists, each opened to ask its firmware and the rates it offers.
//! - [`plan`]: the stream for a span: the slowest rate the HF+ offers whose usable 80% holds it, centred so a zero-IF
//!   rate's DC spike is clear of it ([`Window`]); [`plan_why`] says why none does (firmware older than R6).
//! - [`Stream::open`]: the HF+ streaming at a [`Window`] with a [`Gain`]: [`Block`]s of [`Complex32`] samples (full
//!   scale 1) on a bounded channel, each dated by a running sample count. Retuned live, its gain changed live; lost
//!   samples counted, silence and removal noticed and the HF+ opened again.
//! - [`check`]: each layer in turn (the USB, the library, each HF+, a short stream) as [`Check`]'s steps, each with
//!   what to do when it fails.
//!
//! Every library call goes through [`Api`] (the skimmer's airspy_hf_api.h): [`Library::system`] is the built-in
//! library, and with the `fake` feature [`fake::FakeLib`] a pretend one, so everything here runs without an HF+.
//!
//! An HF+ gives one stream, centred where it is tuned, at a rate its firmware offers: up to 1475 kS/s with firmware
//! R6 (80% of it alias-free: 1180 kHz), up to 912 kS/s before it. Its HF input reaches 31 MHz (its VHF input, 60-260
//! MHz, is not used here). The library has no call that says which model it is: each is "Airspy HF+", with its
//! serial number and the firmware version it says.

mod api;
mod check;
mod error;
mod ffi;
mod gain;
mod plan;
mod stream;
mod usb;

#[cfg(any(test, feature = "fake"))]
pub mod fake;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod vendor_sha256;

pub use api::{Api, Handle, Sink, UsbHf};
pub use check::{Check, Step, StepState, StreamTest, check, check_with};
pub use error::Error;
pub use gain::{FULL_SCALE_DBM, Gain, OVERLOAD_LEVEL};
pub use num_complex::Complex32;
pub use plan::{DC_GUARD_HZ, FASTEST, MAX_HZ, USABLE, Window, parse_serial, plan, plan_why, serial_text, window_for};
pub use stream::{Block, Options, Status, Stream};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// USB vendor and product of every HF+ model.
pub const VID: u16 = 0x03eb;
pub const PID: u16 = 0x800c;
/// What every HF+ is called (the library has no call that tells the models apart).
pub const MODEL: &str = "Airspy HF+";
/// libairspyhf's AIRSPYHF_SUCCESS; its other codes are -1 (AIRSPYHF_ERROR) and -2 (AIRSPYHF_UNSUPPORTED).
pub const SUCCESS: i32 = 0;

/// An HF+ as the library lists it, opened to ask its firmware and rates.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Device {
    /// Its serial number: 16 hex digits, capitals ("3652DC2D6A7ED4BD").
    pub serial: String,
    /// "Airspy HF+" ([`MODEL`]).
    pub model: String,
    /// The version its firmware says ("R3.0.7", "R6.0.1"); empty when it couldn't be opened.
    pub firmware: String,
    /// It would not open: another program has it, or (with [`Device::streaming_here`]) this program streams from it.
    pub in_use: bool,
    /// Why it is in use, in plain words; empty otherwise.
    pub detail: String,
    /// The rates its firmware offers (S/s), slowest first, each with whether it is low IF (no DC spike in what it
    /// gives); empty when it couldn't be opened. What [`plan`] takes.
    pub rates: Vec<(u32, bool)>,
    /// A [`Stream`] of this program has it open (its firmware and rates as that stream found them).
    pub streaming_here: bool,
}

impl Device {
    /// Its serial as a number (0 if it isn't one).
    pub fn serial_number(&self) -> u64 {
        parse_serial(&self.serial).unwrap_or(0)
    }
    /// [`plan_why`] with this HF+'s rates.
    pub fn plan(&self, lo_hz: f64, hi_hz: f64) -> Result<Window, Error> {
        plan_why(&self.rates, lo_hz, hi_hz)
    }
    /// Its fastest rate (0 when it said none).
    pub fn fastest(&self) -> u32 {
        self.rates.iter().map(|r| r.0).max().unwrap_or(0)
    }
    /// What it offers, for a page to build its controls from.
    pub fn capabilities(&self) -> Capabilities {
        let fastest = self.fastest();
        Capabilities {
            model: if self.model.is_empty() { MODEL.into() } else { self.model.clone() },
            agc: true,
            agc_thresholds: vec!["high".into(), "low".into()],
            att_steps_db: (0..=8).map(|i| i * 6).collect(),
            preamp: true,
            preamp_db: 6.0,
            rates: self
                .rates
                .iter()
                .map(|&(rate, low_if)| RateInfo { rate, low_if, usable_hz: USABLE * rate as f64 })
                .collect(),
            max_span_hz: USABLE * fastest as f64,
            lo_hz: 0.0,
            hi_hz: MAX_HZ,
            firmware_r6_wider: fastest > 0 && fastest < FASTEST,
            full_scale_dbm: FULL_SCALE_DBM,
        }
    }
}

/// What an HF+ offers ([`Device::capabilities`]), as data a page builds its controls from: its gain's choices
/// ([`Gain`]'s fields take these) and its rates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Capabilities {
    pub model: String,
    /// Its own AGC can be on ([`Gain::agc`]).
    pub agc: bool,
    /// Its AGC's thresholds: "high" (Airspy's default) and "low" ([`Gain::low_threshold`]).
    pub agc_thresholds: Vec<String>,
    /// The attenuator's settings with its AGC off, dB: 0, 6, ... 48 ([`Gain::att_db`]).
    pub att_steps_db: Vec<u8>,
    /// It has a preamp ([`Gain::preamp`]), of `preamp_db` (which the library makes up for in its digital gain: the
    /// levels don't move with it, the noise figure does).
    pub preamp: bool,
    pub preamp_db: f32,
    /// The rates its firmware offers, slowest first.
    pub rates: Vec<RateInfo>,
    /// The widest span one stream holds (80% of its fastest rate), Hz.
    pub max_span_hz: f64,
    /// Where its HF input tunes (to 31 MHz).
    pub lo_hz: f64,
    pub hi_hz: f64,
    /// Its firmware is older than R6, which offers 1475 kS/s (1180 kHz).
    pub firmware_r6_wider: bool,
    /// [`FULL_SCALE_DBM`] (unmeasured).
    pub full_scale_dbm: f32,
}

/// A rate its firmware offers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RateInfo {
    /// S/s.
    pub rate: u32,
    /// No DC spike in what it gives.
    pub low_if: bool,
    /// Its alias-free width, Hz.
    pub usable_hz: f64,
}

/// Every HF+ the built-in library lists ([`Library::devices`]).
pub fn devices() -> Result<Vec<Device>, Error> {
    Library::system().devices()
}

/// libairspyhf (the built-in one, or a pretend one), and the HF+s this program's streams have open: listing those
/// would mean opening them a second time, which the library refuses, so they are said from what their stream found.
#[derive(Clone)]
pub struct Library {
    inner: Arc<LibInner>,
}

struct LibInner {
    api: Arc<dyn Api>,
    held: Mutex<HashMap<u64, Device>>,
}

impl Library {
    /// The built-in libairspyhf and libusb, one for the program.
    pub fn system() -> Library {
        static SYSTEM: OnceLock<Library> = OnceLock::new();
        SYSTEM.get_or_init(|| Library::with_api(Arc::new(ffi::System::default()))).clone()
    }

    /// Another library behind [`Api`] (a pretend one, for tests).
    pub fn with_api(api: Arc<dyn Api>) -> Library {
        Library { inner: Arc::new(LibInner { api, held: Mutex::new(HashMap::new()) }) }
    }

    pub fn api(&self) -> &Arc<dyn Api> {
        &self.inner.api
    }

    /// The library's version ("1.8.1").
    pub fn version(&self) -> String {
        let (a, b, c) = self.inner.api.lib_version();
        format!("{a}.{b}.{c}")
    }

    /// Every HF+ the library lists, each opened (and closed) to ask its firmware and rates; one that would not open is
    /// said in use. Fails only if the library could not list them at all (libusb would not start).
    pub fn devices(&self) -> Result<Vec<Device>, Error> {
        let a = &self.inner.api;
        let n = a.list_devices(&mut []);
        if n < 0 {
            return Err(Error::Usb("libairspyhf could not list the HF+s (libusb would not start)".into()));
        }
        let mut serials = vec![0u64; n as usize];
        let got = if n > 0 { a.list_devices(&mut serials) } else { 0 };
        let mut out = Vec::new();
        for &serial in serials.iter().take(n.min(got.max(0)) as usize) {
            if let Some(held) = self.inner.held.lock().get(&serial) {
                out.push(held.clone());
                continue;
            }
            let mut d = Device { serial: serial_text(serial), model: MODEL.into(), ..Default::default() };
            match a.open_sn(serial) {
                Ok(h) => {
                    d.firmware = api::firmware_of(a.as_ref(), h);
                    d.rates = api::rates_of(a.as_ref(), h);
                    a.close(h);
                }
                Err(_) => {
                    d.in_use = true;
                    d.detail = error::IN_USE.into();
                }
            }
            out.push(d);
        }
        Ok(out)
    }

    pub(crate) fn hold(&self, d: &Device) {
        let mut held = d.clone();
        held.in_use = true;
        held.streaming_here = true;
        held.detail = "streaming in this program".into();
        self.inner.held.lock().insert(d.serial_number(), held);
    }

    pub(crate) fn release(&self, serial: u64) {
        self.inner.held.lock().remove(&serial);
    }
}
