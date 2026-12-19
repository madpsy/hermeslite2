//! The page opened in the user's browser when the server starts, if there's a screen to show it on: not over SSH, as a
//! service, or on a computer without a desktop. That it can't is no fault: the address is in the log.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// The page's address from this computer: an address that means "every one" is asked at localhost.
pub fn url(listen: SocketAddr) -> String {
    let ip = match listen.ip() {
        IpAddr::V4(a) if a.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(a) if a.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        a => a,
    };
    format!("http://{}", SocketAddr::new(ip, listen.port()))
}

/// Whether someone is at this computer's screen, as far as the environment says: it was not started over SSH and, where
/// a desktop is told by it (`x11`: Linux and the like), there is one.
fn at_the_screen(var: impl Fn(&str) -> Option<String>, x11: bool) -> bool {
    let set = |k: &str| var(k).is_some_and(|v| !v.is_empty());
    !["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"].into_iter().any(set)
        && (!x11 || set("DISPLAY") || set("WAYLAND_DISPLAY"))
}

/// Opens `listen`'s page in the default browser, if it can; returns at once.
pub fn open(listen: SocketAddr) {
    if !at_the_screen(|k| std::env::var(k).ok(), cfg!(all(unix, not(target_os = "macos")))) || !sys::session() {
        return;
    }
    let url = url(listen);
    // (a thread: the system may take its time, and on Linux the opener can last as long as the browser)
    let _ = std::thread::Builder::new().name("open-browser".into()).spawn(move || match sys::open(&url) {
        Ok(()) => tracing::info!("opened {url} in the browser (--no-open: don't)"),
        Err(e) => tracing::info!("open {url} in a browser (it couldn't be opened from here: {e})"),
    });
}

#[cfg(unix)]
mod sys {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    /// Not as root on Linux: the browser would run as root too (and most refuse).
    pub fn session() -> bool {
        use std::os::unix::fs::MetadataExt;
        cfg!(target_os = "macos") || std::fs::metadata("/proc/self").is_ok_and(|m| m.uid() != 0)
    }

    pub fn open(url: &str) -> Result<(), String> {
        let opener = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
        // In a process group of its own: Ctrl-C here stops the server, not a browser this started.
        let mut child = Command::new(opener)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("{opener}: {e}"))?;
        // It fails soon or not at all; one still running has the browser in it.
        for _ in 0..50 {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(()),
                Ok(Some(s)) => return Err(format!("{opener}: {s}")),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
                Err(e) => return Err(e.to_string()),
            }
        }
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

#[cfg(windows)]
mod sys {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    /// Not from session 0, the services': it has no screen.
    pub fn session() -> bool {
        let mut id = 0;
        unsafe { ProcessIdToSessionId(std::process::id(), &mut id) != 0 && id != 0 }
    }

    pub fn open(url: &str) -> Result<(), String> {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, url) = (wide("open"), wide(url));
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // (over 32 is success, by its documentation)
        if r as usize > 32 { Ok(()) } else { Err(format!("ShellExecute: {}", r as usize)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_to_open() {
        let u = |s: &str| url(s.parse().unwrap());
        assert_eq!(u("127.0.0.1:8073"), "http://127.0.0.1:8073");
        assert_eq!(u("0.0.0.0:9000"), "http://127.0.0.1:9000");
        assert_eq!(u("[::]:8073"), "http://[::1]:8073");
        assert_eq!(u("192.168.1.5:8073"), "http://192.168.1.5:8073");
    }

    #[test]
    fn only_with_someone_at_the_screen() {
        let at = |env: &[(&str, &str)], x11| {
            at_the_screen(|k| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string()), x11)
        };
        assert!(at(&[], false));
        assert!(!at(&[("SSH_CONNECTION", "10.0.0.2 5 10.0.0.1 22")], false));
        assert!(!at(&[], true));
        assert!(!at(&[("DISPLAY", "")], true));
        assert!(at(&[("DISPLAY", ":0")], true));
        assert!(at(&[("WAYLAND_DISPLAY", "wayland-0")], true));
        // X forwarded over SSH shows on another computer, where localhost isn't this one.
        assert!(!at(&[("DISPLAY", "localhost:10.0"), ("SSH_TTY", "/dev/pts/1")], true));
    }
}
