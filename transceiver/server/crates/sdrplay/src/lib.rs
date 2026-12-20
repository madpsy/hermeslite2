//! SDRplay RSPs (RSP1, RSP1A, RSP1B, RSP2, RSPduo, RSPdx, RSPdx-R2) as receive-only wideband I/Q sources, through
//! the SDRplay API installed on this computer: SDRplay's own (3.15 or later) or OpenRSP's (ABI-identical), loaded
//! at run time (nothing of either is linked in: `libsdrplay_api.so.3`, `sdrplay_api.dll` from the registry's
//! `Install_Dir`, or [`api::ENV_API`] naming another). Ported from ubersdr-skimmer's RSP support
//! (`src/sdrplay.{h,cpp}`, `src/sdrplay_api_table.h`), which drives the same API live.
//!
//! - [`devices`]: what this machine sees now ([`Device`]: an RSPduo once a tuner), each with what its model offers
//!   for controls ([`Device::options`]: antennas, notches, bias-T, LNA states).
//! - [`plan`]: the window for a span the receivers need ([`Window`]: centre, exact rate, usable span, DC): low IF
//!   (2 MS/s, 1.4 MHz), else zero IF at 14 bits (6 MS/s, 4.8 MHz) or 12 (8 MS/s, 6.5 MHz), the DC spike off the
//!   span; never 10 or 8 bits.
//! - [`Stream::open`]: the RSP started with a window and a [`Gain`] (AGC or a fixed gain, the LNA state, antenna,
//!   notches, bias-T; stored by the server as JSON); [`Block`]s of [`Complex32`] at full scale 1.0 on a channel,
//!   each with its tuned frequency and the gain ahead of the ADC (dB) for levels in dBm; retuned and its gain set
//!   while running; [`Stream::status`] for the counts. An RSPduo's two tuners streaming together run in its
//!   dual-tuner mode (1.4 MHz each).
//! - [`check`]: the layers one by one (USB, the API and its version, its service, its devices, a short stream), as
//!   data with what fixes each failure.
//!
//! Every API call goes through a table ([`api::Api`]), so the pretend API (`fake`, the `fake` feature) drives all
//! of it in tests. Receive only: nothing here transmits.

pub mod api;
mod check;
mod device;
mod error;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod ffi;
mod gain;
mod model;
mod plan;
mod stream;
mod usb;

#[cfg(test)]
mod tests;

pub use check::{Check, Step, StepState, StreamResult, StreamTest};
pub use device::{Device, Options, options, parse_name};
pub use error::Error;
pub use gain::{Agc, GR_MAX, GR_MIN, Gain, GainLoop, GainSet, gain_text, parse_gain};
pub use model::{Antenna, Model, Port, default_lna, lna_gr_db, lna_state_for, lna_table, max_lna, port, ports};
pub use num_complex::Complex32;
pub use plan::{
    Band, DC_GUARD_HZ, Format, IMAGE_GUARD_HZ, LOW_IF, MAX_HZ, Plan, WIDE12, WIDE14, Window, groups, min_hz,
    plan_model, plan_spans, runs,
};
pub use stream::{Block, Status, Stream};
pub use usb::{UsbRsp, usb_rsps};

use std::sync::{Arc, OnceLock};

/// The API and the streams of this process on it: [`Sdrplay::system`] is the installed API's, which the free
/// functions use; another API (a pretend one in tests) has its own.
#[derive(Clone)]
pub struct Sdrplay(Arc<stream::Ctx>);

impl Sdrplay {
    /// The installed API's (loaded when first wanted).
    pub fn system() -> Sdrplay {
        static SYSTEM: OnceLock<Sdrplay> = OnceLock::new();
        SYSTEM.get_or_init(|| Sdrplay(Arc::new(stream::Ctx::new(None)))).clone()
    }

    /// Another API's (a pretend one).
    pub fn with_api(api: Arc<dyn api::Api>) -> Sdrplay {
        Sdrplay(Arc::new(stream::Ctx::new(Some(api::Lib::new(api)))))
    }

    /// What this machine sees now: the API's devices (an RSPduo once a tuner), with those streaming here marked.
    pub fn devices(&self) -> Result<Vec<Device>, Error> {
        self.0.devices()
    }

    /// The layers, with a 2 s stream from the first free RSP.
    pub fn check(&self) -> Check {
        check::check(&self.0, Some(StreamTest::default()))
    }

    /// The layers, with the stream asked for (or none).
    pub fn check_with(&self, stream: Option<StreamTest>) -> Check {
        check::check(&self.0, stream)
    }

    /// The window for [lo_hz, hi_hz] on a device as it is now (an RSPduo tuner beside its other one, or taken as a
    /// slave: low IF only); None if no window covers it.
    pub fn plan(&self, dev: &Device, lo_hz: f64, hi_hz: f64) -> Option<Window> {
        plan_model(dev.kind, lo_hz, hi_hz, self.0.beside_other(dev))
    }

    /// The device opened with the window and gain, and started; returns once samples come.
    pub fn open(&self, dev: &Device, w: &Window, g: &Gain) -> Result<Stream, Error> {
        self.0.open(dev, w, g)
    }

    #[cfg(test)]
    pub(crate) fn ctx_mut(&mut self) -> &mut stream::Ctx {
        Arc::get_mut(&mut self.0).expect("set before use")
    }
}

/// What this machine sees now (the installed API's devices).
pub fn devices() -> Result<Vec<Device>, Error> {
    Sdrplay::system().devices()
}

/// The layers, as data, with a 2 s stream from the first free RSP.
pub fn check() -> Check {
    Sdrplay::system().check()
}

/// The window for [lo_hz, hi_hz] on a device; None if no window covers it.
pub fn plan(dev: &Device, lo_hz: f64, hi_hz: f64) -> Option<Window> {
    Sdrplay::system().plan(dev, lo_hz, hi_hz)
}
