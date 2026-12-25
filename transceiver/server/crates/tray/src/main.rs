//! hl2trx's server as an app: an icon in the macOS menu bar or the Windows notification area that starts the server
//! (the hl2trx program beside this one), opens its page in the browser, and stops it. Opened again, it opens the page.
//!
//!   hl2trx-server [--at-login]   (--at-login: without opening the page)
//!   hl2trx-server --quit         Windows: has the one that's running stop, and waits for it (the installer's)
//!
//! HL2TRX_SERVER_DIR: a folder for the options, the log and the database, instead of the user's (for tests).
#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]

mod conf;
#[cfg(any(target_os = "macos", windows))]
mod login;
#[cfg(any(target_os = "macos", windows))]
mod menu;
mod newer;
#[cfg(windows)]
mod once;
mod run;

#[cfg(any(target_os = "macos", windows))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if args.iter().any(|a| a == "--quit") {
        std::process::exit(if once::quit_running() { 0 } else { 1 });
    }
    menu::run(args.iter().any(|a| a == "--at-login"));
}

#[cfg(not(any(target_os = "macos", windows)))]
fn main() {
    eprintln!("On Linux the hl2trx server is a systemd service: see transceiver/README.md");
    std::process::exit(1);
}
