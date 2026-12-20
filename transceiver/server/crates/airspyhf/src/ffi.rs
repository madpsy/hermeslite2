//! The built-in libairspyhf (vendor/airspyhf, built by build.rs) behind [`Api`], and the few libusb calls the USB
//! listing makes on macOS and Linux.

use crate::api::{Api, Handle, Sink, UsbHf};
use num_complex::Complex32;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void};

#[repr(C)]
struct Transfer {
    device: *mut c_void,
    ctx: *mut c_void,
    // (airspyhf_complex_float_t: { float re; float im; }, as Complex32 is laid out)
    samples: *mut Complex32,
    sample_count: c_int,
    dropped_samples: u64,
}

#[repr(C)]
#[derive(Default)]
struct LibVersion {
    major: u32,
    minor: u32,
    revision: u32,
}

type Callback = extern "C" fn(*mut Transfer) -> c_int;

unsafe extern "C" {
    fn airspyhf_lib_version(v: *mut LibVersion);
    fn airspyhf_list_devices(serials: *mut u64, count: c_int) -> c_int;
    fn airspyhf_open_sn(device: *mut *mut c_void, serial: u64) -> c_int;
    fn airspyhf_close(device: *mut c_void) -> c_int;
    fn airspyhf_get_samplerates(device: *mut c_void, buffer: *mut u32, len: u32) -> c_int;
    fn airspyhf_set_samplerate(device: *mut c_void, rate: u32) -> c_int;
    fn airspyhf_is_low_if(device: *mut c_void) -> c_int;
    fn airspyhf_set_freq_double(device: *mut c_void, hz: f64) -> c_int;
    fn airspyhf_set_lib_dsp(device: *mut c_void, flag: u8) -> c_int;
    fn airspyhf_set_hf_agc(device: *mut c_void, flag: u8) -> c_int;
    fn airspyhf_set_hf_agc_threshold(device: *mut c_void, flag: u8) -> c_int;
    fn airspyhf_set_hf_att(device: *mut c_void, index: u8) -> c_int;
    fn airspyhf_set_hf_lna(device: *mut c_void, flag: u8) -> c_int;
    fn airspyhf_start(device: *mut c_void, cb: Callback, ctx: *mut c_void) -> c_int;
    fn airspyhf_stop(device: *mut c_void) -> c_int;
    fn airspyhf_is_streaming(device: *mut c_void) -> c_int;
    fn airspyhf_version_string_read(device: *mut c_void, version: *mut c_char, length: u8) -> c_int;
}

/// A started stream's sink, owned here until stop() or close() returns (the library's threads joined: never called
/// again).
struct SinkBox(*mut Sink);
// (only touched under `System::sinks`'s lock, and by the library's one consumer thread while streaming)
unsafe impl Send for SinkBox {}

/// The built-in library.
#[derive(Default)]
pub(crate) struct System {
    sinks: Mutex<HashMap<Handle, SinkBox>>,
}

impl System {
    fn free_sink(&self, d: Handle) {
        if let Some(SinkBox(p)) = self.sinks.lock().remove(&d) {
            // Safety: from Box::into_raw in start(); the library no longer calls it (stopped or closed).
            drop(unsafe { Box::from_raw(p) });
        }
    }
}

/// The library's callback, on its consumer thread: the block to the stream's sink. (A panic must not unwind into C:
/// it is caught and the block dropped.)
extern "C" fn on_transfer(t: *mut Transfer) -> c_int {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // Safety: the library passes its transfer, valid for the call; ctx is the sink start() gave it.
        let t = unsafe { &*t };
        let sink = unsafe { &mut *(t.ctx as *mut Sink) };
        let n = t.sample_count.max(0) as usize;
        let samples: &[Complex32] =
            if n == 0 || t.samples.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(t.samples, n) } };
        sink(samples, t.dropped_samples);
    }));
    0
}

fn dev(d: Handle) -> *mut c_void {
    d as *mut c_void
}

impl Api for System {
    fn list_devices(&self, serials: &mut [u64]) -> i32 {
        // Safety: a NULL buffer asks for the count; otherwise the buffer's length is given.
        unsafe {
            if serials.is_empty() {
                airspyhf_list_devices(std::ptr::null_mut(), 0)
            } else {
                airspyhf_list_devices(serials.as_mut_ptr(), serials.len() as c_int)
            }
        }
    }
    fn open_sn(&self, serial: u64) -> Result<Handle, i32> {
        let mut d: *mut c_void = std::ptr::null_mut();
        let r = unsafe { airspyhf_open_sn(&mut d, serial) };
        if r != crate::SUCCESS || d.is_null() { Err(if r == 0 { -1 } else { r }) } else { Ok(d as Handle) }
    }
    fn close(&self, d: Handle) -> i32 {
        let r = unsafe { airspyhf_close(dev(d)) };
        self.free_sink(d);
        r
    }
    fn samplerate_count(&self, d: Handle, count: &mut u32) -> i32 {
        unsafe { airspyhf_get_samplerates(dev(d), count, 0) }
    }
    fn get_samplerates(&self, d: Handle, buf: &mut [u32]) -> i32 {
        if buf.is_empty() {
            return -1;
        }
        unsafe { airspyhf_get_samplerates(dev(d), buf.as_mut_ptr(), buf.len() as u32) }
    }
    fn set_samplerate(&self, d: Handle, rate: u32) -> i32 {
        unsafe { airspyhf_set_samplerate(dev(d), rate) }
    }
    fn is_low_if(&self, d: Handle) -> i32 {
        unsafe { airspyhf_is_low_if(dev(d)) }
    }
    fn set_freq_double(&self, d: Handle, hz: f64) -> i32 {
        unsafe { airspyhf_set_freq_double(dev(d), hz) }
    }
    fn set_lib_dsp(&self, d: Handle, on: u8) -> i32 {
        unsafe { airspyhf_set_lib_dsp(dev(d), on) }
    }
    fn set_hf_agc(&self, d: Handle, on: u8) -> i32 {
        unsafe { airspyhf_set_hf_agc(dev(d), on) }
    }
    fn set_hf_agc_threshold(&self, d: Handle, high: u8) -> i32 {
        unsafe { airspyhf_set_hf_agc_threshold(dev(d), high) }
    }
    fn set_hf_att(&self, d: Handle, index: u8) -> i32 {
        unsafe { airspyhf_set_hf_att(dev(d), index) }
    }
    fn set_hf_lna(&self, d: Handle, on: u8) -> i32 {
        unsafe { airspyhf_set_hf_lna(dev(d), on) }
    }
    fn start(&self, d: Handle, sink: Sink) -> i32 {
        // A stream already started on it: its sink goes once the library has stopped calling it.
        if self.sinks.lock().contains_key(&d) {
            unsafe { airspyhf_stop(dev(d)) };
            self.free_sink(d);
        }
        let p = Box::into_raw(Box::new(sink));
        self.sinks.lock().insert(d, SinkBox(p));
        let r = unsafe { airspyhf_start(dev(d), on_transfer, p as *mut c_void) };
        if r != crate::SUCCESS {
            self.free_sink(d);
        }
        r
    }
    fn stop(&self, d: Handle) -> i32 {
        let r = unsafe { airspyhf_stop(dev(d)) };
        self.free_sink(d);
        r
    }
    fn is_streaming(&self, d: Handle) -> i32 {
        unsafe { airspyhf_is_streaming(dev(d)) }
    }
    fn version_string_read(&self, d: Handle, out: &mut [u8]) -> i32 {
        let len = out.len().min(255) as u8;
        if len == 0 {
            return -1;
        }
        unsafe { airspyhf_version_string_read(dev(d), out.as_mut_ptr() as *mut c_char, len) }
    }
    fn lib_version(&self) -> (u32, u32, u32) {
        let mut v = LibVersion::default();
        unsafe { airspyhf_lib_version(&mut v) };
        (v.major, v.minor, v.revision)
    }
    fn libusb_version(&self) -> String {
        usb_version()
    }
    fn usb(&self) -> (Vec<UsbHf>, Option<String>) {
        crate::usb::usb_hfs()
    }
}

// --- libusb, for the USB listing -------------------------------------------------------------------------------

#[repr(C)]
struct LibusbVersion {
    major: u16,
    minor: u16,
    micro: u16,
    nano: u16,
    rc: *const c_char,
    describe: *const c_char,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct DeviceDescriptor {
    pub b_length: u8,
    pub b_descriptor_type: u8,
    pub bcd_usb: u16,
    pub b_device_class: u8,
    pub b_device_sub_class: u8,
    pub b_device_protocol: u8,
    pub b_max_packet_size0: u8,
    pub id_vendor: u16,
    pub id_product: u16,
    pub bcd_device: u16,
    pub i_manufacturer: u8,
    pub i_product: u8,
    pub i_serial_number: u8,
    pub b_num_configurations: u8,
}

unsafe extern "C" {
    fn libusb_get_version() -> *const LibusbVersion;
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn libusb_init(ctx: *mut *mut c_void) -> c_int;
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn libusb_exit(ctx: *mut c_void);
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn libusb_get_device_list(ctx: *mut c_void, list: *mut *mut *mut c_void) -> isize;
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn libusb_free_device_list(list: *mut *mut c_void, unref: c_int);
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn libusb_get_device_descriptor(dev: *mut c_void, desc: *mut DeviceDescriptor) -> c_int;
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn libusb_get_bus_number(dev: *mut c_void) -> u8;
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn libusb_get_device_address(dev: *mut c_void) -> u8;
}

fn usb_version() -> String {
    // Safety: libusb's static version record.
    let v = unsafe { &*libusb_get_version() };
    format!("{}.{}.{}", v.major, v.minor, v.micro)
}
