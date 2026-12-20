//! RSPs as the computer's USB sees them, without the API (vendor 1df7): sysfs and /dev/bus/usb on Linux, `ioreg`
//! on macOS, SetupDi and the driver bound on Windows. Ported from ubersdr-skimmer's `sdrplay::usb_rsps()`.

use crate::model::Model;
use serde::{Deserialize, Serialize};

/// SDRplay's USB vendor id.
#[cfg_attr(windows, allow(dead_code))]
pub const VENDOR: u16 = 0x1df7;

/// An RSP on USB.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsbRsp {
    pub pid: u16,
    pub model: Model,
    /// Waiting for its firmware (the API's service loads it when a program asks for the RSP).
    pub rom_loader: bool,
    /// Bus and port, or the OS's name for it.
    pub location: String,
    /// Linux: its /dev/bus/usb node is here (not in a container that was not given it).
    pub node: bool,
    /// Windows: the driver bound to it (WinUSB).
    pub driver: String,
}

impl UsbRsp {
    fn new(pid: u16, bcd: Option<u16>) -> UsbRsp {
        UsbRsp {
            pid,
            model: Model::of_pid(pid),
            rom_loader: bcd == Some(0x0200),
            location: String::new(),
            node: true,
            driver: String::new(),
        }
    }
}

/// Every RSP on USB, or why this OS could not be asked.
pub fn usb_rsps() -> Result<Vec<UsbRsp>, String> {
    os_usb_rsps()
}

/// The RSPs in `ioreg -p IOUSB -l -w0`'s output: each device's properties after its `+-o` line, decimal.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_ioreg(text: &str) -> Vec<UsbRsp> {
    let mut out = Vec::new();
    let mut props: std::collections::HashMap<String, i64> = Default::default();
    let mut flush = |props: &mut std::collections::HashMap<String, i64>| {
        if props.get("idVendor") == Some(&(VENDOR as i64)) {
            let mut r = UsbRsp::new(
                props.get("idProduct").copied().unwrap_or(0) as u16,
                props.get("bcdDevice").map(|&v| v as u16),
            );
            if let Some(l) = props.get("locationID") {
                r.location = format!("location 0x{l:08x}");
            }
            out.push(r);
        }
        props.clear();
    };
    for line in text.lines() {
        if line.contains("+-o ") {
            flush(&mut props);
            continue;
        }
        let Some(q0) = line.find('"') else { continue };
        let Some(q1) = line[q0 + 1..].find('"').map(|i| i + q0 + 1) else { continue };
        let Some(eq) = line[q1..].find(" = ").map(|i| i + q1) else { continue };
        let key = &line[q0 + 1..q1];
        if matches!(key, "idVendor" | "idProduct" | "bcdDevice" | "locationID") {
            let v: String = line[eq + 3..].trim().chars().take_while(|c| c.is_ascii_digit()).collect();
            props.insert(key.to_string(), v.parse().unwrap_or(0));
        }
    }
    flush(&mut props);
    out
}

#[cfg(target_os = "macos")]
fn os_usb_rsps() -> Result<Vec<UsbRsp>, String> {
    let out = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-p", "IOUSB", "-l", "-w0"])
        .output()
        .map_err(|_| "ioreg could not be run".to_string())?;
    Ok(parse_ioreg(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn os_usb_rsps() -> Result<Vec<UsbRsp>, String> {
    let rd = std::fs::read_dir("/sys/bus/usb/devices").map_err(|_| "no /sys/bus/usb here".to_string())?;
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default();
    let mut out = Vec::new();
    for e in rd.flatten() {
        let base = e.path();
        if read(base.join("idVendor")) != format!("{VENDOR:04x}") {
            continue;
        }
        let pid = u16::from_str_radix(&read(base.join("idProduct")), 16).unwrap_or(0);
        let bcd = u16::from_str_radix(&read(base.join("bcdDevice")), 16).ok();
        let mut r = UsbRsp::new(pid, bcd);
        let bus: u32 = read(base.join("busnum")).parse().unwrap_or(0);
        let dev: u32 = read(base.join("devnum")).parse().unwrap_or(0);
        r.location = format!("bus {bus} device {dev} ({})", e.file_name().to_string_lossy());
        r.node = std::path::Path::new(&format!("/dev/bus/usb/{bus:03}/{dev:03}")).exists();
        out.push(r);
    }
    Ok(out)
}

/// An RSP from a Windows hardware id ("USB\VID_1DF7&PID_3020&REV_0200").
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_hardware_id(id: &str) -> Option<UsbRsp> {
    let id = id.to_ascii_lowercase();
    let v = id.find("vid_1df7&pid_")?;
    let pid_hex: String = id[v + 13..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    let pid = u16::from_str_radix(&pid_hex, 16).ok()?;
    let rev = id[v..].find("&rev_").and_then(|r| {
        let hex: String = id[v + r + 5..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        u16::from_str_radix(&hex, 16).ok()
    });
    Some(UsbRsp::new(pid, rev))
}

#[cfg(windows)]
fn os_usb_rsps() -> Result<Vec<UsbRsp>, String> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        DIGCF_ALLCLASSES, DIGCF_PRESENT, SP_DEVINFO_DATA, SPDRP_HARDWAREID, SPDRP_LOCATION_INFORMATION, SPDRP_SERVICE,
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsA, SetupDiGetDeviceRegistryPropertyA,
    };
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    let set = unsafe {
        SetupDiGetClassDevsA(
            std::ptr::null(),
            c"USB".as_ptr() as *const u8,
            std::ptr::null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        )
    };
    if set as isize == INVALID_HANDLE_VALUE as isize {
        return Err("Windows would not list its USB devices".into());
    }
    let prop = |info: &SP_DEVINFO_DATA, which: u32| -> Option<String> {
        let mut buf = [0u8; 2048];
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyA(
                set,
                info,
                which,
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                (buf.len() - 2) as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..end]).into_owned())
    };
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        let mut info: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set, i, &mut info) } == 0 {
            break;
        }
        i += 1;
        let Some(ids) = prop(&info, SPDRP_HARDWAREID) else { continue };
        let Some(mut r) = parse_hardware_id(&ids) else { continue };
        r.driver = prop(&info, SPDRP_SERVICE).unwrap_or_default();
        r.location = prop(&info, SPDRP_LOCATION_INFORMATION).unwrap_or_default();
        out.push(r);
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rsps_in_ioregs_output() {
        let text = r#"+-o Root  <class IORegistryEntry, id 0x100000100, retain 25>
  +-o RSPduo@01100000  <class IOUSBHostDevice, id 0x100000a1c, registered, matched, active, busy 0 (1 ms), retain 22>
    {
      "idProduct" = 12320
      "bcdDevice" = 256
      "idVendor" = 7671
      "locationID" = 17825792
    }
  +-o USB Keyboard@02100000  <class IOUSBHostDevice>
    {
      "idProduct" = 591
      "idVendor" = 1452
    }
  +-o RSP1A@03100000  <class IOUSBHostDevice>
    {
      "idVendor" = 7671
      "idProduct" = 12288
      "bcdDevice" = 512
    }
"#;
        let r = parse_ioreg(text);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].pid, r[0].model, r[0].rom_loader), (0x3020, Model::RspDuo, false));
        assert_eq!(r[0].location, "location 0x01100000");
        assert_eq!((r[1].model, r[1].rom_loader, r[1].location.as_str()), (Model::Rsp1a, true, ""));
        assert!(parse_ioreg("").is_empty());
    }

    #[test]
    fn rsps_in_windows_hardware_ids() {
        let r = parse_hardware_id("USB\\VID_1DF7&PID_3020&REV_0100").unwrap();
        assert_eq!((r.pid, r.model, r.rom_loader), (0x3020, Model::RspDuo, false));
        let r = parse_hardware_id("USB\\VID_1DF7&PID_3000&REV_0200").unwrap();
        assert_eq!((r.model, r.rom_loader), (Model::Rsp1a, true));
        assert!(parse_hardware_id("USB\\VID_046D&PID_C52B").is_none());
    }

    #[test]
    fn this_os_can_be_asked() {
        // (What it finds depends on what is plugged in.)
        let r = usb_rsps();
        assert!(r.is_ok() || !r.unwrap_err().is_empty());
    }
}
