//! Every HF+ on the computer's USB, without libairspyhf (the skimmer's usb_hfs()): what the check sets the library's
//! list against. macOS and Linux: libusb's device list (and on Linux, whether each one's /dev/bus/usb node is here).
//! Windows: SetupDi's USB devices and the driver bound to each, since libusb opens only a WinUSB one.

use crate::api::UsbHf;

#[cfg(not(windows))]
pub(crate) fn usb_hfs() -> (Vec<UsbHf>, Option<String>) {
    use crate::ffi::*;
    use std::ffi::c_void;
    let mut out = Vec::new();
    let mut ctx: *mut c_void = std::ptr::null_mut();
    // Safety: libusb's calls as documented; the list freed (devices unreferenced) and the context ended before return.
    unsafe {
        if libusb_init(&mut ctx) != 0 {
            return (out, Some("libusb could not start (no USB here?)".into()));
        }
        let mut list: *mut *mut c_void = std::ptr::null_mut();
        let n = libusb_get_device_list(ctx, &mut list);
        for i in 0..n.max(0) as usize {
            let d = *list.add(i);
            let mut desc = DeviceDescriptor::default();
            if libusb_get_device_descriptor(d, &mut desc) != 0
                || desc.id_vendor != crate::VID
                || desc.id_product != crate::PID
            {
                continue;
            }
            let (bus, addr) = (libusb_get_bus_number(d), libusb_get_device_address(d));
            let node = if cfg!(target_os = "linux") {
                std::path::Path::new(&format!("/dev/bus/usb/{bus:03}/{addr:03}")).exists()
            } else {
                true
            };
            out.push(UsbHf { location: format!("bus {bus} device {addr}"), node, driver: String::new() });
        }
        if !list.is_null() {
            libusb_free_device_list(list, 1);
        }
        libusb_exit(ctx);
        if n < 0 {
            return (out, Some("libusb could not list the USB devices".into()));
        }
    }
    (out, None)
}

#[cfg(windows)]
pub(crate) fn usb_hfs() -> (Vec<UsbHf>, Option<String>) {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    let mut out = Vec::new();
    // Safety: SetupDi's calls as documented, each buffer's size given; the set destroyed before return.
    unsafe {
        let set = SetupDiGetClassDevsA(
            std::ptr::null(),
            c"USB".as_ptr() as *const u8,
            std::ptr::null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        );
        if set == -1 {
            return (out, Some("Windows would not list its USB devices".into()));
        }
        let prop = |info: &SP_DEVINFO_DATA, which: u32, size: usize| -> Option<String> {
            let mut buf = vec![0u8; size];
            let ok = SetupDiGetDeviceRegistryPropertyA(
                set,
                info,
                which,
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                (size - 2) as u32,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                return None;
            }
            // (a list of strings for the hardware ids, NUL between them: all of them kept, a space between)
            while buf.last() == Some(&0) {
                buf.pop();
            }
            let s: Vec<u8> = buf.into_iter().map(|b| if b == 0 { b' ' } else { b }).collect();
            Some(String::from_utf8_lossy(&s).into_owned())
        };
        let mut i = 0u32;
        loop {
            let mut info =
                SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(set, i, &mut info) == 0 {
                break;
            }
            i += 1;
            let Some(ids) = prop(&info, SPDRP_HARDWAREID, 2048) else { continue };
            if !ids.to_ascii_lowercase().contains("vid_03eb&pid_800c") {
                continue;
            }
            out.push(UsbHf {
                location: prop(&info, SPDRP_LOCATION_INFORMATION, 256).unwrap_or_default(),
                node: true,
                driver: prop(&info, SPDRP_SERVICE, 256).unwrap_or_default(),
            });
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    (out, None)
}
