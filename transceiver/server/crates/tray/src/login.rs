//! Started when the user signs in: macOS, a launch agent of theirs; Windows, their Run key.

#[cfg(target_os = "macos")]
pub use mac::{is_on, set};
#[cfg(windows)]
pub use win::{is_on, set};

#[cfg(target_os = "macos")]
mod mac {
    use std::path::{Path, PathBuf};

    const LABEL: &str = "com.hl2trx.server.login";

    fn agent() -> Option<PathBuf> {
        Some(dirs::home_dir()?.join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
    }

    /// The app this program is in.
    fn app() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
    }

    /// (`open`, so that it's the app that is started, as from the Finder: one of it, with its name and permissions)
    pub fn text(app: &Path) -> String {
        let app = app.display().to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LABEL}</string>
    <key>AssociatedBundleIdentifiers</key>
    <string>com.hl2trx.server</string>
    <key>ProgramArguments</key>
    <array>
        <string>/usr/bin/open</string>
        <string>-g</string>
        <string>{app}</string>
        <string>--args</string>
        <string>--at-login</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#
        )
    }

    pub fn is_on() -> bool {
        agent().is_some_and(|p| p.exists())
    }

    pub fn set(on: bool) -> Result<(), String> {
        let p = agent().ok_or("no home folder")?;
        let done = if on {
            let app = app().ok_or("this isn't running from its app")?;
            std::fs::create_dir_all(p.parent().expect("a folder")).and_then(|()| std::fs::write(&p, text(&app)))
        } else {
            std::fs::remove_file(&p)
        };
        done.map_err(|e| format!("{}: {e}", p.display()))
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn the_agent_is_a_property_list() {
            let p = std::env::temp_dir().join(format!("hl2trx-agent-{}.plist", std::process::id()));
            std::fs::write(&p, super::text(std::path::Path::new("/Applications/R&D/hl2trx server.app"))).unwrap();
            let o = std::process::Command::new("/usr/bin/plutil")
                .args(["-extract", "ProgramArguments.2", "raw", "-o", "-"])
                .arg(&p)
                .output();
            std::fs::remove_file(&p).unwrap();
            assert_eq!(String::from_utf8_lossy(&o.unwrap().stdout).trim(), "/Applications/R&D/hl2trx server.app");
        }
    }
}

#[cfg(windows)]
mod win {
    use crate::once::wide;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };

    // (the uninstaller takes this value away: windows-server.nsi has the same names)
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "hl2trx server";

    pub fn is_on() -> bool {
        let (k, n) = (wide(KEY), wide(NAME));
        use std::ptr::null_mut;
        unsafe {
            RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut())
                == 0
        }
    }

    pub fn set(on: bool) -> Result<(), String> {
        let (k, n) = (wide(KEY), wide(NAME));
        let r = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let v = wide(&format!("\"{}\" --at-login", exe.display()));
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    k.as_ptr(),
                    n.as_ptr(),
                    REG_SZ,
                    v.as_ptr().cast(),
                    (v.len() * 2) as u32,
                )
            }
        } else {
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr()) }
        };
        if r == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(r as i32).to_string()) }
    }
}
