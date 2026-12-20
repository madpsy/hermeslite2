//! The SDRplay API's functions as this crate calls them, through a table ([`Api`]): the API installed on this
//! computer loaded at run time (SDRplay's own, or OpenRSP's: the same library, `libsdrplay_api` /
//! `sdrplay_api.dll`, talking to its service; nothing tells the two apart and both are driven the same way), or a
//! pretend one (`fake.rs`) for tests. Ported from ubersdr-skimmer's `src/sdrplay_api_table.h` and the loading and
//! opening in `src/sdrplay.cpp`.

use crate::error::Error;
use crate::ffi::{self, CallbackFnsT, DeviceParamsT, DeviceT, ErrT, HANDLE, ReasonExt1T, ReasonT, TunerSelectT};
use parking_lot::Mutex;
use std::ffi::{CStr, c_uint, c_void};
use std::sync::Arc;

/// The API's functions (each as `sdrplay_api_<Name>`). Unsafe as the C functions are: the pointers must be valid
/// for the call, `dev` a handle `SelectDevice` gave and not yet released.
///
/// # Safety
///
/// Each unsafe method is the C function: its pointers valid for the call, as the API's documentation has them.
#[allow(clippy::missing_safety_doc)]
pub trait Api: Send + Sync {
    /// Where the library was loaded from.
    fn location(&self) -> String;
    unsafe fn open(&self) -> ErrT;
    unsafe fn close(&self) -> ErrT;
    unsafe fn api_version(&self, v: *mut f32) -> ErrT;
    unsafe fn lock_device_api(&self) -> ErrT;
    unsafe fn unlock_device_api(&self) -> ErrT;
    unsafe fn get_devices(&self, d: *mut DeviceT, n: *mut c_uint, max: c_uint) -> ErrT;
    unsafe fn select_device(&self, d: *mut DeviceT) -> ErrT;
    unsafe fn release_device(&self, d: *mut DeviceT) -> ErrT;
    /// The API's name for an error ("sdrplay_api_Fail"); None if it gave none.
    fn error_string(&self, e: ErrT) -> Option<String>;
    unsafe fn get_device_params(&self, dev: HANDLE, p: *mut *mut DeviceParamsT) -> ErrT;
    unsafe fn init(&self, dev: HANDLE, cb: *mut CallbackFnsT, ctx: *mut c_void) -> ErrT;
    unsafe fn uninit(&self, dev: HANDLE) -> ErrT;
    unsafe fn update(&self, dev: HANDLE, tuner: TunerSelectT, reason: ReasonT, ext1: ReasonExt1T) -> ErrT;
}

/// The oldest API taken.
pub const MIN_VERSION: f32 = 3.15;

/// What the API says of an error, with its number: "sdrplay_api_ServiceNotResponding (14)".
pub fn error_text(api: &dyn Api, e: ErrT) -> String {
    let s = api.error_string(e).filter(|s| !s.is_empty()).unwrap_or_else(|| "error".into());
    format!("{s} ({e})")
}

/// Whether this process runs in a Docker container.
pub(crate) fn in_docker() -> bool {
    cfg!(unix) && std::path::Path::new("/.dockerenv").exists()
}

/// The service not answering: what to do on this OS.
pub fn service_fix() -> String {
    if in_docker() {
        return "Start the SDRplay API's service in the container (it needs the host's USB: /dev/bus/usb), or see \
                its log for why it stopped"
            .into();
    }
    if cfg!(windows) {
        "Start the SDRplay API service: Services, SDRplayAPIService, Start (or the API's RestartService.bat, as \
         administrator)"
            .into()
    } else if cfg!(target_os = "macos") {
        "Start the SDRplay API service: sudo launchctl kickstart -k system/com.sdrplay.service".into()
    } else {
        "Start the SDRplay API service: sudo systemctl restart sdrplay (or run sdrplay_apiService as root)".into()
    }
}

/// An API with the process's Open and Close counted: opened while anything here has it open ([`Opened`]), and
/// the version its service said.
pub struct Lib {
    pub api: Arc<dyn Api>,
    state: Mutex<OpenState>,
}

#[derive(Default)]
struct OpenState {
    count: u32,
    version: f32,
}

impl Lib {
    pub fn new(api: Arc<dyn Api>) -> Arc<Lib> {
        Arc::new(Lib { api, state: Mutex::new(OpenState::default()) })
    }
    /// The version the service said when last opened (0 before).
    pub fn version(&self) -> f32 {
        self.state.lock().version
    }
}

/// The API open while it lives: Open on the first, Close after the last. Its version is asked (of its service:
/// only once open) and checked then.
pub struct Opened {
    lib: Arc<Lib>,
}

impl Opened {
    pub fn new(lib: &Arc<Lib>) -> Result<Opened, Error> {
        let mut st = lib.state.lock();
        if st.count == 0 {
            let api = &*lib.api;
            let e = unsafe { api.open() };
            if e != ffi::SUCCESS {
                return Err(Error::NoService(format!(
                    "the SDRplay API's service did not answer: {}. {}",
                    error_text(api, e),
                    service_fix()
                )));
            }
            let mut v = 0f32;
            let ve = unsafe { api.api_version(&mut v) };
            if ve != ffi::SUCCESS {
                unsafe { api.close() };
                return Err(if ve == ffi::INVALID_SERVICE_VERSION {
                    Error::VersionMismatch(api.location())
                } else {
                    Error::NoService(format!(
                        "the SDRplay API's service did not say its version: {}. {}",
                        error_text(api, ve),
                        service_fix()
                    ))
                });
            }
            st.version = v;
            if v < MIN_VERSION - 0.001 {
                unsafe { api.close() };
                return Err(Error::WrongVersion(v));
            }
        }
        st.count += 1;
        Ok(Opened { lib: lib.clone() })
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let mut st = self.lib.state.lock();
        st.count -= 1;
        if st.count == 0 {
            unsafe { self.lib.api.close() };
        }
    }
}

// --- The installed API ---------------------------------------------------------------------------------------

/// The environment variable naming the library to load instead of looking for it.
pub const ENV_API: &str = "HL2TRX_SDRPLAY_API";

/// Where the API is looked for on this OS, in order.
pub fn candidates() -> Vec<String> {
    if let Ok(e) = std::env::var(ENV_API)
        && !e.is_empty()
    {
        return vec![e];
    }
    os_candidates()
}

#[cfg(windows)]
fn os_candidates() -> Vec<String> {
    let mut v = Vec::new();
    if let Some(dir) = windows_install_dir() {
        if cfg!(target_arch = "aarch64") {
            v.push(format!("{dir}\\arm64\\sdrplay_api.dll"));
        }
        v.push(format!("{dir}\\x64\\sdrplay_api.dll"));
    }
    v.push("C:\\Program Files\\SDRplay\\API\\x64\\sdrplay_api.dll".into());
    v.push("sdrplay_api.dll".into());
    v
}

/// The API's install directory as its installer records it (`HKLM\SOFTWARE\SDRplay\Service\API`, `Install_Dir`),
/// in the 64-bit view of the registry, else the 32-bit one.
#[cfg(windows)]
fn windows_install_dir() -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY, RegGetValueA,
    };
    for view in [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY] {
        let mut buf = [0u8; 520];
        let mut size = buf.len() as u32;
        let r = unsafe {
            RegGetValueA(
                HKEY_LOCAL_MACHINE,
                c"SOFTWARE\\SDRplay\\Service\\API".as_ptr() as *const u8,
                c"Install_Dir".as_ptr() as *const u8,
                RRF_RT_REG_SZ | view,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut c_void,
                &mut size,
            )
        };
        if r == ERROR_SUCCESS && buf[0] != 0 {
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            return Some(String::from_utf8_lossy(&buf[..end]).into_owned());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn os_candidates() -> Vec<String> {
    let mut v: Vec<String> =
        vec!["/usr/local/lib/libsdrplay_api.so.3".into(), "/usr/local/lib/libsdrplay_api.so".into()];
    // SDRplay's installer puts the library in /Library/SDRplayAPI/<version>/lib (and links it from /usr/local/lib):
    // the newest version first.
    if let Ok(rd) = std::fs::read_dir("/Library/SDRplayAPI") {
        let mut dirs: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(version_key(d)));
        for d in dirs {
            if let Ok(rl) = std::fs::read_dir(format!("/Library/SDRplayAPI/{d}/lib")) {
                let mut libs: Vec<String> = rl
                    .flatten()
                    .map(|e| e.path().to_string_lossy().into_owned())
                    .filter(|p| p.contains("libsdrplay_api.so") || p.ends_with("libsdrplay_api.dylib"))
                    .collect();
                libs.sort();
                v.extend(libs);
            }
        }
    }
    v.push("/opt/homebrew/lib/libsdrplay_api.so.3".into());
    v.push("libsdrplay_api.so.3".into());
    v
}

#[cfg(target_os = "macos")]
fn version_key(s: &str) -> Vec<u32> {
    s.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn os_candidates() -> Vec<String> {
    vec![
        "libsdrplay_api.so.3".into(),
        "/usr/local/lib/libsdrplay_api.so.3".into(),
        "/usr/lib/libsdrplay_api.so.3".into(),
        "libsdrplay_api.so".into(),
    ]
}

/// The functions as loaded (sdrplay_api.h's `*_t` pointer types).
struct Table {
    open: ffi::OpenFn,
    close: ffi::CloseFn,
    api_version: ffi::ApiVersionFn,
    lock_device_api: ffi::LockDeviceApiFn,
    unlock_device_api: ffi::UnlockDeviceApiFn,
    get_devices: ffi::GetDevicesFn,
    select_device: ffi::SelectDeviceFn,
    release_device: ffi::ReleaseDeviceFn,
    get_error_string: ffi::GetErrorStringFn,
    get_device_params: ffi::GetDeviceParamsFn,
    init: ffi::InitFn,
    uninit: ffi::UninitFn,
    update: ffi::UpdateFn,
}

/// The installed API, loaded.
pub struct Loaded {
    location: String,
    f: Table,
    _lib: libloading::Library,
}

impl Api for Loaded {
    fn location(&self) -> String {
        self.location.clone()
    }
    unsafe fn open(&self) -> ErrT {
        unsafe { (self.f.open)() }
    }
    unsafe fn close(&self) -> ErrT {
        unsafe { (self.f.close)() }
    }
    unsafe fn api_version(&self, v: *mut f32) -> ErrT {
        unsafe { (self.f.api_version)(v) }
    }
    unsafe fn lock_device_api(&self) -> ErrT {
        unsafe { (self.f.lock_device_api)() }
    }
    unsafe fn unlock_device_api(&self) -> ErrT {
        unsafe { (self.f.unlock_device_api)() }
    }
    unsafe fn get_devices(&self, d: *mut DeviceT, n: *mut c_uint, max: c_uint) -> ErrT {
        unsafe { (self.f.get_devices)(d, n, max) }
    }
    unsafe fn select_device(&self, d: *mut DeviceT) -> ErrT {
        unsafe { (self.f.select_device)(d) }
    }
    unsafe fn release_device(&self, d: *mut DeviceT) -> ErrT {
        unsafe { (self.f.release_device)(d) }
    }
    fn error_string(&self, e: ErrT) -> Option<String> {
        let p = unsafe { (self.f.get_error_string)(e) };
        if p.is_null() { None } else { Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()) }
    }
    unsafe fn get_device_params(&self, dev: HANDLE, p: *mut *mut DeviceParamsT) -> ErrT {
        unsafe { (self.f.get_device_params)(dev, p) }
    }
    unsafe fn init(&self, dev: HANDLE, cb: *mut CallbackFnsT, ctx: *mut c_void) -> ErrT {
        unsafe { (self.f.init)(dev, cb, ctx) }
    }
    unsafe fn uninit(&self, dev: HANDLE) -> ErrT {
        unsafe { (self.f.uninit)(dev) }
    }
    unsafe fn update(&self, dev: HANDLE, tuner: TunerSelectT, reason: ReasonT, ext1: ReasonExt1T) -> ErrT {
        unsafe { (self.f.update)(dev, tuner, reason, ext1) }
    }
}

#[cfg(unix)]
fn open_library(path: &str) -> Result<libloading::Library, String> {
    use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};
    unsafe { Library::open(Some(path), RTLD_NOW | RTLD_LOCAL) }.map(Into::into).map_err(|e| e.to_string())
}

#[cfg(windows)]
fn open_library(path: &str) -> Result<libloading::Library, String> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    let flags = if path.contains('\\') { LOAD_WITH_ALTERED_SEARCH_PATH } else { 0 };
    unsafe { Library::load_with_flags(path, flags) }.map(Into::into).map_err(|e| e.to_string())
}

/// Where the function at `f` was loaded from (the library's path as the loader has it).
#[cfg(unix)]
fn location_of(f: *const c_void, path: &str) -> String {
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    if unsafe { libc::dladdr(f, &mut info) } != 0 && !info.dli_fname.is_null() {
        return unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy().into_owned();
    }
    path.into()
}

#[cfg(windows)]
fn location_of(_f: *const c_void, path: &str) -> String {
    path.into()
}

/// Loads the API from the first candidate that is it: its path, or why none was.
pub fn load() -> Result<Loaded, String> {
    load_from(&candidates())
}

/// Loads the API from the first of these paths that is it.
pub fn load_from(paths: &[String]) -> Result<Loaded, String> {
    let mut tried = Vec::new();
    let mut sys = String::new();
    let mut wrong = String::new();
    for path in paths.iter().cloned() {
        let lib = match open_library(&path) {
            Ok(l) => l,
            Err(e) => {
                sys = e;
                tried.push(path);
                continue;
            }
        };
        let mut missing = Vec::new();
        macro_rules! sym {
            ($t:ty, $name:literal) => {
                match unsafe { lib.get::<$t>(concat!($name, "\0").as_bytes()) } {
                    Ok(s) => Some(*s),
                    Err(_) => {
                        missing.push($name);
                        None
                    }
                }
            };
        }
        let open = sym!(ffi::OpenFn, "sdrplay_api_Open");
        let close = sym!(ffi::CloseFn, "sdrplay_api_Close");
        let api_version = sym!(ffi::ApiVersionFn, "sdrplay_api_ApiVersion");
        let lock_device_api = sym!(ffi::LockDeviceApiFn, "sdrplay_api_LockDeviceApi");
        let unlock_device_api = sym!(ffi::UnlockDeviceApiFn, "sdrplay_api_UnlockDeviceApi");
        let get_devices = sym!(ffi::GetDevicesFn, "sdrplay_api_GetDevices");
        let select_device = sym!(ffi::SelectDeviceFn, "sdrplay_api_SelectDevice");
        let release_device = sym!(ffi::ReleaseDeviceFn, "sdrplay_api_ReleaseDevice");
        let get_error_string = sym!(ffi::GetErrorStringFn, "sdrplay_api_GetErrorString");
        let get_device_params = sym!(ffi::GetDeviceParamsFn, "sdrplay_api_GetDeviceParams");
        let init = sym!(ffi::InitFn, "sdrplay_api_Init");
        let uninit = sym!(ffi::UninitFn, "sdrplay_api_Uninit");
        let update = sym!(ffi::UpdateFn, "sdrplay_api_Update");
        if !missing.is_empty() {
            // Not it: let go, and the next looked at.
            if wrong.is_empty() {
                wrong = format!("{path} is not the SDRplay API: it has no {}", missing.join(", "));
            }
            continue;
        }
        let f = Table {
            open: open.unwrap(),
            close: close.unwrap(),
            api_version: api_version.unwrap(),
            lock_device_api: lock_device_api.unwrap(),
            unlock_device_api: unlock_device_api.unwrap(),
            get_devices: get_devices.unwrap(),
            select_device: select_device.unwrap(),
            release_device: release_device.unwrap(),
            get_error_string: get_error_string.unwrap(),
            get_device_params: get_device_params.unwrap(),
            init: init.unwrap(),
            uninit: uninit.unwrap(),
            update: update.unwrap(),
        };
        let location = location_of(f.open as *const c_void, &path);
        return Ok(Loaded { location, f, _lib: lib });
    }
    if !wrong.is_empty() {
        return Err(wrong);
    }
    Err(format!(
        "no SDRplay API installed (looked for {}{}): install SDRplay's API 3.15 (sdrplay.com/api) or OpenRSP \
         (openrsp.dev)",
        tried.join(", "),
        if sys.is_empty() { String::new() } else { format!("; {sys}") }
    ))
}

static INSTALLED: Mutex<Option<Arc<Lib>>> = Mutex::new(None);

/// The installed API, loaded once a process; not found, looked for again each time (it may be installed
/// meanwhile).
pub fn installed() -> Result<Arc<Lib>, Error> {
    let mut g = INSTALLED.lock();
    if let Some(l) = &*g {
        return Ok(l.clone());
    }
    let l = Lib::new(Arc::new(load().map_err(Error::NoApi)?));
    *g = Some(l.clone());
    Ok(l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_env_var_names_the_library_alone_and_a_missing_one_says_where_to_get_one() {
        // (Only this test sets the variable.)
        unsafe { std::env::set_var(ENV_API, "/nonexistent/libsdrplay_api.so.3") };
        assert_eq!(candidates(), ["/nonexistent/libsdrplay_api.so.3"]);
        let e = load().err().unwrap();
        unsafe { std::env::remove_var(ENV_API) };
        assert!(e.starts_with("no SDRplay API installed (looked for /nonexistent/libsdrplay_api.so.3"), "{e}");
        assert!(e.contains("openrsp.dev"));
        assert!(e.contains("sdrplay.com/api"));
    }

    #[test]
    fn a_library_that_is_not_the_api_is_said_so() {
        #[cfg(target_os = "macos")]
        let other = "/usr/lib/libz.dylib";
        #[cfg(all(unix, not(target_os = "macos")))]
        let other = "libc.so.6";
        #[cfg(windows)]
        let other = "kernel32.dll";
        let e = load_from(&[other.to_string()]).err().unwrap();
        assert!(e.contains("is not the SDRplay API: it has no sdrplay_api_Open"), "{e}");
    }

    #[test]
    fn where_it_is_looked_for_on_this_os() {
        let c = os_candidates();
        #[cfg(target_os = "macos")]
        {
            assert_eq!(c[0], "/usr/local/lib/libsdrplay_api.so.3");
            assert_eq!(c.last().unwrap(), "libsdrplay_api.so.3");
            assert!(c.contains(&"/opt/homebrew/lib/libsdrplay_api.so.3".to_string()));
            assert!(version_key("3.15.1") > version_key("3.9.0"));
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        assert_eq!(c[0], "libsdrplay_api.so.3");
        #[cfg(windows)]
        assert_eq!(c.last().unwrap(), "sdrplay_api.dll");
        assert!(!service_fix().is_empty());
    }
}
