// Builds libairspyhf and libusb (vendor/, vendor/SOURCES.txt) into this crate, static, for the target: nothing to
// install on any platform, no pkg-config and no system libusb. Every vendored file is checked against its SHA-256
// first (src/vendor_sha256.rs): a file that differs never builds.
//
// libusb's backends per platform, as libusb-cmake builds them: macOS IOKit (darwin_usb.c, with the IOKit,
// CoreFoundation and Security frameworks); Windows WinUSB and UsbDk (both loaded by libusb at run time from the
// system's DLLs), its own events and threads; Linux usbfs, devices found through sysfs and netlink rather than udev
// (the same in a container, and no libudev to link). libusb-cmake's config.h, made by CMake's checks, is written here
// for each target with what those checks find on it.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

include!("src/vendor_sha256.rs");

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let vendor = root.join("vendor");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/vendor_sha256.rs");
    println!("cargo:rerun-if-changed=vendor");
    check_vendored(&vendor);

    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let gen_dir = out.join("libusb-config");
    std::fs::create_dir_all(&gen_dir).unwrap();
    std::fs::write(gen_dir.join("config.h"), config_h(&os)).unwrap();

    let usb = vendor.join("libusb/libusb");
    let hf = vendor.join("airspyhf/libairspyhf/src");

    // libairspyhf first: a static library goes before the libraries it uses (libusb) on the link line.
    let mut b = cc::Build::new();
    b.warnings(false)
        .flag_if_supported("-w")
        .flag_if_supported("-std=gnu11") // (its typedef given twice: C11)
        .define("STATIC_AIRSPYHFPLUS", None) // (Windows: no dllimport)
        .include(&usb)
        .include(&hf)
        .file(hf.join("airspyhf.c"))
        .file(hf.join("iqbalancer.c"));
    if os == "linux" {
        b.flag("-pthread");
    }
    b.compile("airspyhf_lib");

    let mut u = cc::Build::new();
    u.warnings(false)
        .flag_if_supported("-w")
        .flag_if_supported("-std=gnu11")
        .include(&gen_dir)
        .include(&usb)
        .include(usb.join("os"));
    for f in ["core.c", "descriptor.c", "hotplug.c", "io.c", "strerror.c", "sync.c"] {
        u.file(usb.join(f));
    }
    let os_files: &[&str] = match os.as_str() {
        "macos" => &["darwin_usb.c", "events_posix.c", "threads_posix.c"],
        "linux" => &["linux_usbfs.c", "linux_netlink.c", "events_posix.c", "threads_posix.c"],
        "windows" => {
            &["events_windows.c", "threads_windows.c", "windows_common.c", "windows_usbdk.c", "windows_winusb.c"]
        }
        other => panic!("airspyhf: no libusb backend built for target OS {other} (macOS, Linux and Windows are)"),
    };
    for f in os_files {
        u.file(usb.join("os").join(f));
    }
    if os == "linux" {
        u.flag("-pthread");
    }
    u.compile("airspyhf_usb");

    match os.as_str() {
        "macos" => {
            for fw in ["IOKit", "CoreFoundation", "Security"] {
                println!("cargo:rustc-link-lib=framework={fw}");
            }
        }
        "linux" => {
            println!("cargo:rustc-link-lib=pthread");
            println!("cargo:rustc-link-lib=m");
        }
        "windows" => {
            println!("cargo:rustc-link-lib=user32");
            if env == "gnu" {
                // libairspyhf's threads are POSIX ones: MinGW's winpthreads, linked in (no DLL beside the program).
                link_winpthread(&b);
            }
        }
        _ => {}
    }
}

fn check_vendored(vendor: &Path) {
    for (file, want) in VENDORED {
        let p = vendor.join(file);
        let bytes = std::fs::read(&p).unwrap_or_else(|e| panic!("airspyhf: vendored {} unreadable: {e}", p.display()));
        let got: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if got != *want {
            panic!("airspyhf: vendored {} has SHA-256 {got}, not {want}", p.display());
        }
    }
}

/// libusb-cmake's config.h.in, filled as its CMake checks fill it on each target (glibc for Linux, MinGW-w64 for
/// Windows).
fn config_h(os: &str) -> String {
    let mut s = String::from("/* Written by build.rs: libusb-cmake's config.h.in for this target. */\n");
    let posix = os != "windows";
    if posix {
        s += "#define DEFAULT_VISIBILITY __attribute__((visibility(\"default\")))\n";
        s += "#define PLATFORM_POSIX 1\n";
        s += "#define HAVE_CLOCK_GETTIME 1\n";
        s += "#define HAVE_NFDS_T 1\n";
        s += "#define HAVE_PTHREAD_SETNAME_NP 1\n";
        s += "#define HAVE_SYSLOG 1\n";
    } else {
        s += "#define DEFAULT_VISIBILITY\n";
        s += "#define PLATFORM_WINDOWS 1\n";
    }
    match os {
        "linux" => {
            s += "#define HAVE_ASM_TYPES_H\n";
            s += "#define HAVE_EVENTFD 1\n";
            s += "#define HAVE_PIPE2 1\n";
            s += "#define HAVE_PTHREAD_CONDATTR_SETCLOCK 1\n";
            s += "#define HAVE_TIMERFD 1\n";
        }
        "macos" => {
            s += "#define HAVE_PTHREAD_THREADID_NP 1\n";
        }
        _ => {}
    }
    s += "#define ENABLE_LOGGING 1\n";
    s += "#define HAVE_STRING_H 1\n";
    s += "#define HAVE_STRUCT_TIMESPEC 1\n";
    s += "#define HAVE_SYS_TIME_H 1\n";
    s += "#define _GNU_SOURCE 1\n";
    s += "#if defined(__GNUC__)\n#define PRINTF_FORMAT(a, b) __attribute__ ((format (__printf__, a, b)))\n#else\n#define PRINTF_FORMAT(a, b)\n#endif\n";
    s
}

/// MinGW's static winpthreads, found where the target's C compiler keeps it.
fn link_winpthread(b: &cc::Build) {
    let cc = b.get_compiler();
    for name in ["libwinpthread.a", "libpthread.a"] {
        let out = std::process::Command::new(cc.path()).arg(format!("-print-file-name={name}")).output();
        let Ok(out) = out else { continue };
        let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        // (a name alone back: the compiler doesn't have it)
        if path.is_absolute() && path.exists() {
            println!("cargo:rustc-link-search=native={}", path.parent().unwrap().display());
            let lib = name.trim_start_matches("lib").trim_end_matches(".a");
            println!("cargo:rustc-link-lib=static={lib}");
            return;
        }
    }
    panic!("airspyhf: MinGW's winpthreads (libwinpthread.a) not found by {}", cc.path().display());
}
