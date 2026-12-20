//! libairspyhf's calls this crate makes, as a trait (the skimmer's airspy_hf_api.h): [`crate::Library::system`]
//! fills it with the built-in library's own (ffi.rs), [`crate::fake::FakeLib`] with a pretend HF+. Each call keeps
//! the C call's meaning and return code (0 success, -1 error, -2 unsupported), so the logic above it is the skimmer's.

use num_complex::Complex32;
use serde::Serialize;

/// An open HF+: the library's device pointer, or the pretend library's number for it.
pub type Handle = usize;

/// What streaming calls, on the library's own thread, for each block: its samples (full scale ±1; 4096 a block from
/// the real library) and how many the library lost just before them.
pub type Sink = Box<dyn FnMut(&[Complex32], u64) + Send>;

/// An HF+ as the computer's USB sees it, without the library (libusb on macOS and Linux, SetupDi on Windows).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UsbHf {
    /// Bus and device ("bus 1 device 5"), or Windows' location for it.
    pub location: String,
    /// Linux: its /dev/bus/usb node is here (not so in a container that wasn't given the host's USB).
    pub node: bool,
    /// Windows: the driver bound to it (libusb opens only a WinUSB one); empty elsewhere.
    pub driver: String,
}

pub trait Api: Send + Sync {
    /// airspyhf_list_devices: with `serials` empty, how many HF+s there are; otherwise each one's serial into it,
    /// returning how many were written. Negative if it could not list (libusb would not start).
    fn list_devices(&self, serials: &mut [u64]) -> i32;
    fn open_sn(&self, serial: u64) -> Result<Handle, i32>;
    fn close(&self, d: Handle) -> i32;
    /// airspyhf_get_samplerates with len 0: how many rates its firmware offers, into `count`.
    fn samplerate_count(&self, d: Handle, count: &mut u32) -> i32;
    /// airspyhf_get_samplerates: the rates (`buf.len()` of them; more than there are is an error).
    fn get_samplerates(&self, d: Handle, buf: &mut [u32]) -> i32;
    fn set_samplerate(&self, d: Handle, rate: u32) -> i32;
    /// 1 if the rate set is low IF (no DC spike in what it gives), 0 if zero IF.
    fn is_low_if(&self, d: Handle) -> i32;
    fn set_freq_double(&self, d: Handle, hz: f64) -> i32;
    /// The library's own DSP: IQ correction, IF shift and fine tuning.
    fn set_lib_dsp(&self, d: Handle, on: u8) -> i32;
    fn set_hf_agc(&self, d: Handle, on: u8) -> i32;
    /// With its AGC on: 0 low, 1 high.
    fn set_hf_agc_threshold(&self, d: Handle, high: u8) -> i32;
    /// Its attenuator: 0-8, 6 dB a step.
    fn set_hf_att(&self, d: Handle, index: u8) -> i32;
    fn set_hf_lna(&self, d: Handle, on: u8) -> i32;
    /// Streaming: `sink` called on the library's thread until stop() (or close()), which return once it no longer is.
    fn start(&self, d: Handle, sink: Sink) -> i32;
    fn stop(&self, d: Handle) -> i32;
    /// 1 while it streams; 0 once it stopped (unplugged, or a USB error ended it).
    fn is_streaming(&self, d: Handle) -> i32;
    /// airspyhf_version_string_read: the firmware's version, NUL-terminated, into `out`.
    fn version_string_read(&self, d: Handle, out: &mut [u8]) -> i32;
    /// The library's version (1, 8, 1).
    fn lib_version(&self) -> (u32, u32, u32);
    /// libusb's version ("1.0.30").
    fn libusb_version(&self) -> String;
    /// Every HF+ on USB (03EB:800C), without the library; the text why none could be looked for, if so.
    fn usb(&self) -> (Vec<UsbHf>, Option<String>);
}

/// libairspyhf's MAX_VERSION_STRING_SIZE.
pub(crate) const MAX_VERSION_STRING_SIZE: usize = 64;

/// The rates its firmware offers, each with whether it is low IF (said only for the rate set: each set in turn),
/// slowest first. Empty if it says none, or an implausible number (over 100).
pub(crate) fn rates_of(a: &dyn Api, d: Handle) -> Vec<(u32, bool)> {
    let mut n = 0u32;
    if a.samplerate_count(d, &mut n) != crate::SUCCESS || n == 0 || n > 100 {
        return Vec::new();
    }
    let mut v = vec![0u32; n as usize];
    if a.get_samplerates(d, &mut v) != crate::SUCCESS {
        return Vec::new();
    }
    let mut out = Vec::new();
    for r in v {
        if r == 0 || a.set_samplerate(d, r) != crate::SUCCESS {
            continue;
        }
        out.push((r, a.is_low_if(d) == 1));
    }
    out.sort_by_key(|r| r.0);
    out
}

/// The firmware's version string, trailing spaces and line ends taken off; empty if it would not say.
pub(crate) fn firmware_of(a: &dyn Api, d: Handle) -> String {
    let mut v = [0u8; MAX_VERSION_STRING_SIZE + 1];
    if a.version_string_read(d, &mut v[..MAX_VERSION_STRING_SIZE]) != crate::SUCCESS {
        return String::new();
    }
    let end = v.iter().position(|&b| b == 0).unwrap_or(MAX_VERSION_STRING_SIZE);
    String::from_utf8_lossy(&v[..end]).trim_end_matches([' ', '\n', '\r']).to_string()
}
