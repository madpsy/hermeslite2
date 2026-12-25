//! A newer hl2trx: GitHub is asked once a day (unless that's switched off) and when asked for. It's only ever said,
//! in the sessions list, the Radios window and the menu of the server's icon, with how this copy is updated:
//! installing it restarts the server, so that's for whoever runs it.
//!
//! `/api/version` (GET: this version, the newest, how to get it; PUT {daily, later}), `/api/version/check` (POST:
//! now). For those who decide who gets in (`Access::trusted`): not a sign-in by a one-time link.

use crate::App;
use crate::firmware::{REPO, Release};
use parking_lot::Mutex;
use station::Db;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const APP: &str = env!("CARGO_PKG_VERSION");
const INFO: &str = "version.info";
const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Info {
    daily: bool,
    /// When GitHub was last asked, and answered (0: never).
    checked_ms: i64,
    /// When it was last tried.
    tried_ms: i64,
    /// Why the last try came to nothing ("": it didn't).
    error: String,
    /// The newest release's version ("": not known), and its files.
    newest: String,
    files: Vec<String>,
    /// The version put off ("Not now"): not said again until there's another.
    later: String,
}

impl Default for Info {
    fn default() -> Info {
        Info {
            daily: true,
            checked_ms: 0,
            tried_ms: 0,
            error: String::new(),
            newest: String::new(),
            files: Vec::new(),
            later: String::new(),
        }
    }
}

/// "1.10.0" as (1, 10, 0): None for anything else.
fn parts(v: &str) -> Option<(u32, u32, u32)> {
    let mut p = v.split('.').map(|n| n.bytes().all(|b| b.is_ascii_digit()).then(|| n.parse().ok()).flatten());
    let r = (p.next()??, p.next()??, p.next()??);
    p.next().is_none().then_some(r)
}

/// Whether version `a` is newer than `b`.
fn newer(a: &str, b: &str) -> bool {
    matches!((parts(a), parts(b)), (Some(a), Some(b)) if a > b)
}

/// How this copy was installed, and so how it's updated.
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    /// The .deb.
    Deb,
    /// install-linux.sh's service.
    Script,
    /// "hl2trx server" in the macOS menu bar.
    MacApp,
    /// The same on Windows, by its setup.
    WindowsApp,
    /// The program on its own.
    Program,
}

impl How {
    fn name(self) -> &'static str {
        match self {
            How::Deb => "deb",
            How::Script => "script",
            How::MacApp => "mac",
            How::WindowsApp => "windows",
            How::Program => "program",
        }
    }

    /// By where the program is; `there`: whether a file is.
    fn of(os: &str, exe: &Path, there: impl Fn(&Path) -> bool) -> How {
        let beside = |n: &str| there(&exe.with_file_name(n));
        match os {
            "linux" if exe == Path::new("/usr/bin/hl2trx") && there(Path::new("/var/lib/dpkg/info/hl2trx.list")) => {
                How::Deb
            }
            "linux" if exe.starts_with("/opt/hl2trx") => How::Script,
            "macos" if beside("hl2trx-server") && exe.parent().is_some_and(|d| d.ends_with("Contents/MacOS")) => {
                How::MacApp
            }
            "windows" if beside("hl2trx-server.exe") => How::WindowsApp,
            _ => How::Program,
        }
    }

    /// The release's file for it (None: there's none for this computer).
    fn file(self, os: &str, arch: &str) -> Option<String> {
        let cpu = match arch {
            "x86_64" => "x86_64",
            "aarch64" => "arm64",
            _ => return None,
        };
        Some(match (self, os) {
            (How::Deb, _) => format!("hl2trx-server-linux-{cpu}.deb"),
            (How::MacApp, _) => "hl2trx-server-macos-universal.dmg".into(),
            // (on Windows for Arm too, which runs it)
            (How::WindowsApp, _) => "hl2trx-server-windows-x86_64.exe".into(),
            (_, "linux") => format!("hl2trx-linux-{cpu}.tar.gz"),
            (_, "macos") => "hl2trx-macos-universal.zip".into(),
            (_, "windows") => "hl2trx-windows-x86_64.zip".into(),
            _ => return None,
        })
    }

    /// The line that updates it, where one does.
    fn command(self, file: &str, url: &str) -> Option<String> {
        match self {
            How::Deb => Some(format!("wget -O {file} {url} && sudo apt install ./{file}")),
            How::Script => Some(format!(
                "curl -fsSL https://raw.githubusercontent.com/{REPO}/main/transceiver/package/install-linux.sh | sudo sh"
            )),
            _ => None,
        }
    }
}

pub struct Updates {
    db: Arc<Db>,
    info: Mutex<Info>,
    how: How,
    host: String,
}

impl Updates {
    pub fn new(db: Arc<Db>) -> Updates {
        // (as it starts: a program replaced while it runs is no longer where it was)
        let exe = std::env::current_exe().and_then(std::fs::canonicalize).unwrap_or_default();
        let host = sysinfo::System::host_name().unwrap_or_default();
        Updates {
            info: Mutex::new(db.setting(INFO).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()),
            db,
            how: How::of(std::env::consts::OS, &exe, |p| p.exists()),
            host: host.split('.').next().unwrap_or_default().to_string(),
        }
    }

    fn change(&self, f: impl FnOnce(&mut Info)) {
        let mut i = self.info.lock();
        f(&mut i);
        self.db.set_setting(INFO, serde_json::to_string(&*i).ok().as_deref());
    }

    /// Whether the daily look is due: a day after the last that was answered; an hour after one that wasn't. (A clock
    /// that has been put back makes it due.)
    fn due(&self, now: i64) -> bool {
        let i = self.info.lock();
        i.daily && (now - i.checked_ms).abs() >= DAY_MS && (now - i.tried_ms).abs() >= HOUR_MS
    }

    /// GitHub's newest release, or why it isn't known (what was known stays).
    fn found(&self, r: Result<Release, String>, now: i64) {
        let r = r.and_then(|r| {
            parts(&r.app).map(|_| r).ok_or_else(|| "GitHub's newest release has no version that can be read".into())
        });
        self.change(|i| {
            i.tried_ms = now;
            match r {
                Ok(r) => {
                    if newer(&r.app, APP) && r.app != i.newest {
                        tracing::info!("hl2trx {} is available (this is {APP}): {}", r.app, notes(&r.app));
                    }
                    (i.checked_ms, i.error, i.newest, i.files) = (now, String::new(), r.app, r.files);
                }
                Err(e) => i.error = e,
            }
        });
    }

    fn view(&self) -> serde_json::Value {
        let i = self.info.lock().clone();
        let known = parts(&i.newest).is_some();
        let is_newer = newer(&i.newest, APP);
        let file = self.how.file(std::env::consts::OS, std::env::consts::ARCH).filter(|f| i.files.contains(f));
        let url = file.as_ref().map(|f| format!("https://github.com/{REPO}/releases/download/v{}/{f}", i.newest));
        let command = file.as_ref().zip(url.as_ref()).and_then(|(f, u)| self.how.command(f, u));
        serde_json::json!({
            "app": APP,
            "newest": known.then_some(&i.newest),
            "newer": is_newer,
            "notes": known.then(|| notes(&i.newest)),
            "how": self.how.name(),
            "url": url.filter(|_| is_newer),
            "command": command.filter(|_| is_newer),
            "host": self.host,
            "daily": i.daily,
            "later": is_newer && i.later == i.newest,
            "checked_ms": i.checked_ms,
            "error": i.error,
        })
    }
}

/// What's new in a version.
fn notes(v: &str) -> String {
    format!("https://github.com/{REPO}/releases/tag/v{v}")
}

fn check_now(app: &App) {
    let r = app.firmware.release(true);
    if let Err(e) = &r {
        tracing::warn!("looking for a newer hl2trx: {e}");
    }
    app.updates.found(r, station::now_ms());
}

/// The daily look: a moment after start, then as it comes due (looked at often: a computer that sleeps is late).
pub fn start(app: Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        let mut wait = Duration::from_secs(20);
        loop {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = stopping.wait_for(|s| *s) => return,
            }
            wait = Duration::from_secs(600);
            if app.updates.due(station::now_ms()) {
                let a = app.clone();
                let _ = tokio::task::spawn_blocking(move || check_now(&a)).await;
            }
        }
    });
}

pub mod api {
    use super::*;
    use axum::Json;
    use axum::extract::{ConnectInfo, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;

    fn answer(app: &App, peer: SocketAddr, h: &HeaderMap) -> Response {
        let mut v = app.updates.view();
        // (the page is on the server's own computer: what it downloads is where it's wanted)
        v["here"] = crate::access::is_local(peer, h).into();
        ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response()
    }

    fn untrusted() -> Response {
        (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": crate::visitors::UNTRUSTED }))).into_response()
    }

    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if !app.access.trusted(peer, &h) {
            return untrusted();
        }
        answer(&app, peer, &h)
    }

    #[derive(serde::Deserialize)]
    pub struct Put {
        daily: Option<bool>,
        /// The newest put off, or said again.
        later: Option<bool>,
    }

    pub async fn put(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(p): Json<Put>,
    ) -> Response {
        if !app.access.trusted(peer, &h) {
            return untrusted();
        }
        app.updates.change(|i| {
            i.daily = p.daily.unwrap_or(i.daily);
            if let Some(l) = p.later {
                i.later = if l { i.newest.clone() } else { String::new() };
            }
        });
        answer(&app, peer, &h)
    }

    pub async fn check(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if !app.access.trusted(peer, &h) {
            return untrusted();
        }
        let a = app.clone();
        let _ = tokio::task::spawn_blocking(move || check_now(&a)).await;
        answer(&app, peer, &h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn updates(how: How) -> Updates {
        Updates { db: Arc::new(Db::memory()), info: Mutex::default(), how, host: "pi".into() }
    }

    fn release(v: &str) -> Result<Release, String> {
        let names = [
            "hl2trx-server-linux-x86_64.deb",
            "hl2trx-server-linux-arm64.deb",
            "hl2trx-server-macos-universal.dmg",
            "hl2trx-server-windows-x86_64.exe",
        ];
        let assets: Vec<_> = names.iter().map(|n| serde_json::json!({ "name": n, "size": 1 })).collect();
        crate::firmware::parse_release(
            &serde_json::json!({ "tag_name": format!("v{v}"), "assets": assets }).to_string(),
        )
    }

    #[test]
    fn which_is_newer() {
        assert!(newer("0.21.0", "0.20.9") && newer("0.10.0", "0.9.3") && newer("1.0.0", "0.99.99"));
        assert!(!newer("0.20.0", "0.20.0") && !newer("0.19.9", "0.20.0"));
        for v in ["", "0.21", "0.21.0.1", "0.21.x", "v0.21.0", "+1.0.0", "0..1", "latest"] {
            assert!(!newer(v, "0.1.0"), "{v}");
        }
    }

    #[test]
    fn how_it_was_installed() {
        let of =
            |os, exe: &str, files: &[&str]| How::of(os, Path::new(exe), |p| files.iter().any(|f| Path::new(f) == p));
        let list = "/var/lib/dpkg/info/hl2trx.list";
        assert_eq!(of("linux", "/usr/bin/hl2trx", &[list]), How::Deb);
        // (another package's, or put there by hand)
        assert_eq!(of("linux", "/usr/bin/hl2trx", &[]), How::Program);
        assert_eq!(of("linux", "/opt/hl2trx/hl2trx", &[]), How::Script);
        assert_eq!(of("linux", "/home/me/hl2trx", &[list]), How::Program);
        let mac = "/Applications/hl2trx server.app/Contents/MacOS";
        assert_eq!(of("macos", &format!("{mac}/hl2trx"), &[&format!("{mac}/hl2trx-server")]), How::MacApp);
        assert_eq!(of("macos", "/Users/me/hl2trx", &["/Users/me/hl2trx-server"]), How::Program);
        assert_eq!(of("windows", "/x/hl2trx.exe", &["/x/hl2trx-server.exe"]), How::WindowsApp);
        assert_eq!(of("windows", "/x/hl2trx.exe", &[]), How::Program);
    }

    #[test]
    fn what_updates_it() {
        let deb = How::Deb.file("linux", "aarch64").unwrap();
        assert_eq!(deb, "hl2trx-server-linux-arm64.deb");
        assert_eq!(
            How::Deb.command(&deb, "https://x/y.deb").unwrap(),
            "wget -O hl2trx-server-linux-arm64.deb https://x/y.deb && sudo apt install ./hl2trx-server-linux-arm64.deb"
        );
        assert!(How::Script.command("", "").unwrap().ends_with("/package/install-linux.sh | sudo sh"));
        assert_eq!(How::Program.file("linux", "x86_64").unwrap(), "hl2trx-linux-x86_64.tar.gz");
        assert_eq!(How::Program.file("windows", "x86_64").unwrap(), "hl2trx-windows-x86_64.zip");
        assert_eq!(How::Program.file("linux", "arm"), None);
        assert!(How::MacApp.command("f", "u").is_none() && How::Program.command("f", "u").is_none());
    }

    #[test]
    fn a_newer_one_is_said_until_put_off() {
        let u = updates(How::MacApp);
        assert_eq!((u.view()["newer"].clone(), u.view()["newest"].clone()), (false.into(), serde_json::Value::Null));
        u.found(release("99.1.0"), 5);
        let v = u.view();
        assert_eq!((&v["newer"], &v["later"], &v["newest"]), (&true.into(), &false.into(), &"99.1.0".into()));
        assert_eq!(v["notes"], format!("https://github.com/{REPO}/releases/tag/v99.1.0"));
        if cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
            let url = format!("https://github.com/{REPO}/releases/download/v99.1.0/hl2trx-server-macos-universal.dmg");
            assert_eq!(v["url"], url);
        }
        u.change(|i| i.later = i.newest.clone());
        assert_eq!(u.view()["later"], true);
        // (the next is said again; and it's all kept over a restart)
        u.found(release("99.2.0"), 6);
        assert_eq!(u.view()["later"], false);
        let kept: Info = serde_json::from_str(&u.db.setting(INFO).unwrap()).unwrap();
        assert_eq!(kept, *u.info.lock());
        // The same as this one: nothing to say, nothing to get.
        u.found(release(APP), 7);
        let v = u.view();
        assert_eq!((&v["newer"], &v["url"], &v["newest"]), (&false.into(), &serde_json::Value::Null, &APP.into()));
    }

    #[test]
    fn a_release_without_its_file_gives_none() {
        let u = updates(How::Program);
        u.found(release("99.1.0"), 5);
        assert_eq!((&u.view()["newer"], &u.view()["url"]), (&true.into(), &serde_json::Value::Null));
    }

    #[test]
    fn a_look_that_fails_keeps_what_was_known() {
        let u = updates(How::Deb);
        u.found(release("99.1.0"), 5);
        u.found(Err("no".into()), 9);
        let v = u.view();
        assert_eq!((&v["newer"], &v["error"], &v["checked_ms"]), (&true.into(), &"no".into(), &5.into()));
        u.found(release("nightly"), 10);
        assert!(u.view()["error"].as_str().unwrap().contains("no version") && u.view()["newer"] == true);
        u.found(release("99.1.0"), 11);
        assert_eq!(u.view()["error"], "");
    }

    #[test]
    fn when_it_looks() {
        let u = updates(How::Deb);
        let t = 1_800_000_000_000;
        assert!(u.due(t));
        u.found(Err("no".into()), t);
        assert!(!u.due(t + HOUR_MS - 1) && u.due(t + HOUR_MS));
        u.found(release("99.1.0"), t);
        assert!(!u.due(t + DAY_MS - 1) && u.due(t + DAY_MS));
        assert!(u.due(t - DAY_MS));
        u.change(|i| i.daily = false);
        assert!(!u.due(t + 9 * DAY_MS));
    }
}
