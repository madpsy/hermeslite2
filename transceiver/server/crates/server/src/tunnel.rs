//! The server reachable from the internet, if wanted: a Cloudflare quick tunnel, which needs no account. Cloudflare's
//! own program (cloudflared) runs as a child process and gives an `https://….trycloudflare.com` address, a new one
//! each time it starts. It isn't in the build (40 to 55 MB) but downloaded the first time it's wanted, checked against
//! the size and SHA-256 pinned here, and kept beside the database (`tunnel/`).
//!
//! What it's asked for, how its address is read, checked and replaced, and how long it's left before another follow
//! OpenRSP's openrsp-iqd (`IqdTunnel.cpp`), with one difference: a link that has worked is given up only once it has
//! been found not to answer for two minutes while the internet does (cloudflared itself comes back after an outage,
//! with the same address; a new one would shut out whoever is using it from afar).
//!
//! Its visitors come by a port of their own on localhost, where every request is marked as theirs (`mark`): never the
//! operator at the radio, though their connection is from this computer. They sign in with the remote-access password;
//! without one set there's no tunnel.

use crate::fetch::{What, file_sha};
use parking_lot::Mutex;
use serde::Serialize;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// Whether it's on, kept in the server's settings.
const SETTING: &str = "tunnel.on";
const WHAT: What = What { thing: "tunnel program (cloudflared)", site: "GitHub" };
const VERSION: &str = "2026.12.0";
const SUFFIX: &str = ".trycloudflare.com";

/// Cloudflare's release for this system: the file, its size and SHA-256, and those of the program in it where it's
/// packed (macOS).
struct Pin {
    file: &'static str,
    size: u64,
    sha256: &'static str,
    packed: Option<&'static str>,
}

const fn pinned() -> Option<Pin> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some(Pin {
            file: "cloudflared-darwin-arm64.tgz",
            size: 19_979_778,
            sha256: "898c3fbb9660b56c1badc03e9cb978e9c503c206dc9ce611126da681de726d60",
            packed: Some("95b34a85e06aa1d11e3b62fc305fa41078f33db0774f9c6ef5a298f52b1ba9dc"),
        })
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some(Pin {
            file: "cloudflared-darwin-amd64.tgz",
            size: 21_901_409,
            sha256: "09d1bf18ac1659e14d008e4111be2e312b0227173ace39f96219c8e1fa3bf5a7",
            packed: Some("0a36e20797f48bf8db09baa95a99a5f1293ebdc027b46ad9bc82b3166e0d791b"),
        })
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some(Pin {
            file: "cloudflared-linux-amd64",
            size: 40_420_102,
            sha256: "55a73f40dfac9bee4a3bde83d8e8ff9364ba35816c4921adca949dc4fb9ba3ef",
            packed: None,
        })
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some(Pin {
            file: "cloudflared-linux-arm64",
            size: 37_846_263,
            sha256: "113022beb797eb4bb1fa4a32f451aac7ea013dbfad1a55ee22b59c424bf2d373",
            packed: None,
        })
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some(Pin {
            file: "cloudflared-windows-amd64.exe",
            size: 55_584_112,
            sha256: "d0e5ea55d46d0d28e5b55029f5a960b08751594634eb75e43652aeeb0082bcba",
            packed: None,
        })
    } else {
        None
    }
}

/// The times it goes by.
#[derive(Clone, Copy)]
struct Times {
    first_check: Duration,
    check_until_up: Duration,
    check_every: Duration,
    up_within: Duration,
    /// A link that has worked is given up after not answering for this long.
    down_for: Duration,
    /// With no way to check it (this network keeps the checks from getting out), it's taken to work after this long.
    unchecked: Duration,
    wait: (Duration, Duration),
    limited: (Duration, Duration),
    reset_after: Duration,
}

const TIMES: Times = Times {
    first_check: Duration::from_secs(5),
    check_until_up: Duration::from_secs(5),
    check_every: Duration::from_secs(60),
    up_within: Duration::from_secs(120),
    down_for: Duration::from_secs(120),
    unchecked: Duration::from_secs(30),
    wait: (Duration::from_secs(5), Duration::from_secs(300)),
    limited: (Duration::from_secs(300), Duration::from_secs(1800)),
    reset_after: Duration::from_secs(600),
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Off,
    Downloading,
    Starting,
    /// It has an address, which doesn't answer yet.
    Checking,
    Up,
    /// Another is asked for in a while.
    Waiting,
    /// It can't run here.
    Failed,
}

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub on: bool,
    pub state: State,
    /// The link, once it answers.
    pub url: Option<String>,
    /// Why it's waiting, or can't.
    pub note: Option<String>,
    /// Until the next try, seconds.
    pub retry_s: Option<u64>,
    pub received: u64,
    pub total: u64,
}

const OFF: Status =
    Status { on: false, state: State::Off, url: None, note: None, retry_s: None, received: 0, total: 0 };

/// Whether an address answers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Check {
    Answers,
    Not,
    /// The internet can't be asked from here just now.
    CantTell,
}

enum Ev {
    /// (of the cloudflared started n-th)
    Line(u32, String),
    Eof(u32),
    Checked(u32, Check),
    Stop,
}

struct Run {
    tx: Sender<Ev>,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

type Checker = Arc<dyn Fn(&str) -> Check + Send + Sync>;

pub struct Tunnel {
    dir: PathBuf,
    db: Arc<station::Db>,
    /// The visitors' port (0: not served yet).
    port: AtomicU16,
    status: Mutex<(Status, Option<Instant>)>,
    run: Mutex<Option<Run>>,
    times: Times,
    check: Checker,
    /// (tests': another program in its place)
    program: Option<PathBuf>,
}

impl Tunnel {
    pub fn new(dir: PathBuf, db: Arc<station::Db>) -> Arc<Tunnel> {
        Arc::new(Tunnel {
            dir,
            db,
            port: AtomicU16::new(0),
            status: Mutex::new((OFF, None)),
            run: Mutex::new(None),
            times: TIMES,
            check: Arc::new(answers),
            program: None,
        })
    }

    /// The port its visitors are served at.
    pub fn serves_at(&self, port: u16) {
        self.port.store(port, Ordering::Relaxed);
    }

    /// Whether it was left on.
    pub fn kept_on(&self) -> bool {
        self.db.setting(SETTING).as_deref() == Some("1")
    }

    pub fn is_on(&self) -> bool {
        self.status.lock().0.on
    }

    pub fn status(&self) -> Status {
        let s = self.status.lock();
        Status {
            retry_s: s.1.map(|t| t.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u64),
            ..s.0.clone()
        }
    }

    fn now(&self, state: State, f: impl FnOnce(&mut Status)) {
        let mut s = self.status.lock();
        let mut n = Status { on: true, state, ..OFF };
        f(&mut n);
        *s = (n, None);
    }

    /// On or off, and kept so. Off ends it (and every visitor's connection) before returning.
    pub fn set(self: &Arc<Self>, on: bool) {
        self.db.set_setting(SETTING, on.then_some("1"));
        if on { self.start() } else { self.halt() }
    }

    pub fn start(self: &Arc<Self>) {
        let mut run = self.run.lock();
        // (one that can't run here has ended: asked again, it's tried again)
        if run.as_ref().is_some_and(|r| !r.thread.is_finished()) {
            return;
        }
        self.now(State::Starting, |_| {});
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (me, tx2, stop2) = (self.clone(), tx.clone(), stop.clone());
        match std::thread::Builder::new().name("tunnel".into()).spawn(move || me.keep(&tx2, &rx, &stop2)) {
            Ok(thread) => *run = Some(Run { tx, stop, thread }),
            Err(e) => self.now(State::Failed, |s| s.note = Some(format!("it couldn't start: {e}"))),
        }
    }

    /// Ended, without changing whether it's kept on (the server is stopping).
    pub fn halt(&self) {
        let mut run = self.run.lock();
        if let Some(r) = run.take() {
            r.stop.store(true, Ordering::Relaxed);
            let _ = r.tx.send(Ev::Stop);
            let _ = r.thread.join();
            tracing::info!("tunnel: off");
        }
        *self.status.lock() = (OFF, None);
    }

    /// One after another, until stopped.
    fn keep(&self, tx: &Sender<Ev>, rx: &Receiver<Ev>, stop: &AtomicBool) {
        let t = self.times;
        let (mut wait, mut limited) = (t.wait.0, t.limited.0);
        for n in 1u32.. {
            let t0 = Instant::now();
            let ended = match self.program(stop) {
                Ok(p) => self.once(n, &p, tx, rx, stop),
                Err(Missing::Never(e)) => {
                    tracing::warn!("tunnel: {e}");
                    return self.now(State::Failed, |s| s.note = Some(e));
                }
                Err(Missing::Now(e)) => Ended { why: Why::Over(e), limited: false, was_up: false },
            };
            let note = match ended.why {
                Why::Stopped => return,
                _ if stop.load(Ordering::Relaxed) => return,
                Why::Over(e) => e,
            };
            if t0.elapsed() > t.reset_after {
                wait = t.wait.0;
            }
            let pause = if ended.limited {
                let w = limited;
                limited = (limited * 2).min(t.limited.1);
                w
            } else {
                if ended.was_up {
                    limited = t.limited.0;
                }
                let w = wait;
                wait = (wait * 2).min(t.wait.1);
                w
            };
            tracing::warn!("tunnel: {note}; another in {} s", pause.as_secs());
            let until = Instant::now() + pause;
            self.now(State::Waiting, |s| s.note = Some(note));
            self.status.lock().1 = Some(until);
            loop {
                match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                    Ok(Ev::Stop) => return,
                    Ok(_) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    }

    /// One cloudflared, from its start to its end.
    fn once(&self, n: u32, program: &Path, tx: &Sender<Ev>, rx: &Receiver<Ev>, stop: &AtomicBool) -> Ended {
        let t = self.times;
        self.now(State::Starting, |_| {});
        let over = |e: String| Ended { why: Why::Over(e), limited: false, was_up: false };
        let mut child = match self.spawn(program) {
            Ok(c) => c,
            Err(e) => return over(format!("{} couldn't be started: {e}", program.display())),
        };
        let Some(err) = child.0.stderr.take() else { return over("its messages can't be read".into()) };
        let tx2 = tx.clone();
        let _ = std::thread::Builder::new().name("tunnel-log".into()).spawn(move || {
            let mut r = std::io::BufReader::new(err);
            let mut b = Vec::new();
            while r.read_until(b'\n', &mut b).is_ok_and(|k| k > 0) {
                let _ = tx2.send(Ev::Line(n, String::from_utf8_lossy(&b).trim_end().to_string()));
                b.clear();
            }
            let _ = tx2.send(Ev::Eof(n));
        });
        let mut log = Log::default();
        let mut host: Option<String> = None;
        let (mut created, mut next, mut checking) = (Instant::now(), Instant::now(), false);
        let mut was_up = false;
        let mut failing: Option<Instant> = None;
        let why = loop {
            let left = match &host {
                Some(_) if !checking => next.saturating_duration_since(Instant::now()),
                _ => Duration::from_secs(60),
            };
            match rx.recv_timeout(left) {
                Ok(Ev::Stop) | Err(RecvTimeoutError::Disconnected) => break Why::Stopped,
                _ if stop.load(Ordering::Relaxed) => break Why::Stopped,
                Ok(Ev::Line(k, l)) if k == n => {
                    if let Some(e) = log.error(&l, host.is_some()) {
                        tracing::warn!("cloudflared: {e}");
                    }
                    if let (None, Some(h)) = (&host, log.take(&l)) {
                        tracing::info!("tunnel: https://{h} made, waiting for it to answer");
                        created = Instant::now();
                        next = created + t.first_check;
                        host = Some(h);
                        self.now(State::Checking, |_| {});
                    }
                }
                Ok(Ev::Eof(k)) if k == n => {
                    break Why::Over(if log.limited {
                        "Cloudflare isn't giving out new links for now (too many asked for)".into()
                    } else if host.is_none() {
                        "Cloudflare couldn't be reached".into()
                    } else {
                        "the link has ended".into()
                    });
                }
                Ok(Ev::Checked(k, c)) if k == n => {
                    checking = false;
                    let Some(h) = &host else { continue };
                    let now = Instant::now();
                    let blind = c == Check::CantTell && now - created >= t.unchecked;
                    if c != Check::Not {
                        failing = None;
                    }
                    if !was_up && (c == Check::Answers || blind) {
                        was_up = true;
                        let url = format!("https://{h}/");
                        // (in the log as well as the banner: a service's log is where its address is looked for)
                        tracing::info!(
                            "tunnel: up: the internet link is {url} (sign in there with the remote-access password; a new address each time it starts)"
                        );
                        banner(&url);
                        self.now(State::Up, |s| {
                            s.url = Some(url);
                            s.note = blind.then(|| "It couldn't be checked from this network: it may not work.".into());
                        });
                    } else if was_up && c == Check::Answers {
                        self.status.lock().0.note = None;
                    }
                    if c == Check::Not {
                        let since = *failing.get_or_insert(now);
                        if if was_up { now - since >= t.down_for } else { now - created > t.up_within } {
                            break Why::Over("the link didn't answer".into());
                        }
                    }
                    next = now + if was_up && c == Check::Answers { t.check_every } else { t.check_until_up };
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            }
            if let (Some(h), false) = (&host, checking)
                && Instant::now() >= next
            {
                checking = true;
                let (h, tx, check) = (h.clone(), tx.clone(), self.check.clone());
                let started = std::thread::Builder::new().name("tunnel-check".into()).spawn(move || {
                    let _ = tx.send(Ev::Checked(n, check(&h)));
                });
                if started.is_err() {
                    checking = false;
                    next = Instant::now() + t.check_until_up;
                }
            }
        };
        drop(child);
        Ended { why, limited: log.limited, was_up }
    }

    fn spawn(&self, program: &Path) -> std::io::Result<Helper> {
        std::fs::create_dir_all(&self.dir)?;
        // (a configuration of its own: the user's ~/.cloudflared/config.yml isn't for this)
        let config = self.dir.join("cloudflared.yml");
        std::fs::write(&config, "# hl2trx's tunnel: nothing but what it's started with\nno-autoupdate: true\n")?;
        let mut args: Vec<std::ffi::OsString> = vec!["tunnel".into(), "--config".into(), config.into()];
        args.extend(["--no-autoupdate", "--grace-period", "1s", "--metrics", "127.0.0.1:0", "--url"].map(Into::into));
        args.push(format!("http://127.0.0.1:{}", self.port.load(Ordering::Relaxed)).into());
        let mut c = sys::command(program, &args);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("TUNNEL_") {
                c.env_remove(k);
            }
        }
        sys::spawn(c.stdout(Stdio::null()).stderr(Stdio::piped()))
    }

    /// cloudflared: ours, or one put beside the server, or downloaded, or (where that can't be) one installed.
    fn program(&self, stop: &AtomicBool) -> Result<PathBuf, Missing> {
        if let Some(p) = &self.program {
            return Ok(p.clone());
        }
        let exe = if cfg!(windows) { ".exe" } else { "" };
        let beside = std::env::current_exe()
            .ok()
            .and_then(|p| Some(p.parent()?.join(format!("cloudflared{exe}"))))
            .filter(|p| p.is_file());
        let installed = || {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .map(|d| d.join(format!("cloudflared{exe}")))
                .find(|p| p.is_file())
        };
        let Some(pin) = pinned() else {
            return beside.or_else(installed).ok_or_else(|| {
                Missing::Never(
                    "there's no cloudflared for this system to download: install it, then turn this on again".into(),
                )
            });
        };
        let ours = self.dir.join(format!("cloudflared-{VERSION}{exe}"));
        if file_sha(&ours).as_deref() == Some(pin.packed.unwrap_or(pin.sha256)) {
            return Ok(ours);
        }
        if let Some(p) = beside {
            return Ok(p);
        }
        self.download(&pin, &ours, stop).map(|()| ours).or_else(|e| installed().ok_or(Missing::Now(e)))
    }

    fn download(&self, pin: &Pin, to: &Path, stop: &AtomicBool) -> Result<(), String> {
        let disk = |e: std::io::Error| WHAT.disk(&self.dir, e);
        // (what an earlier one left: part of a download, a version before)
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with("cloudflared-") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        std::fs::create_dir_all(&self.dir).map_err(disk)?;
        tracing::info!("tunnel: downloading Cloudflare's cloudflared {VERSION} to {}", self.dir.display());
        self.now(State::Downloading, |s| s.total = pin.size);
        let part = self.dir.join("cloudflared-new.part");
        let url = format!("https://github.com/cloudflare/cloudflared/releases/download/{VERSION}/{}", pin.file);
        let r = WHAT
            .get(&url, pin.size, pin.sha256, &part, &mut |k| {
                self.status.lock().0.received += k;
                !stop.load(Ordering::Relaxed)
            })
            .and_then(|()| match pin.packed {
                None => std::fs::rename(&part, to).map_err(disk),
                Some(sha) => unpack(&self.dir, &part, to, sha),
            })
            .and_then(|()| sys::runnable(to).map_err(disk));
        let _ = std::fs::remove_file(&part);
        r
    }
}

/// The one program in Cloudflare's macOS archive (whose SHA-256 has been checked), with the system's tar.
fn unpack(dir: &Path, tgz: &Path, to: &Path, sha: &str) -> Result<(), String> {
    let tmp = dir.join("unpack");
    let _ = std::fs::remove_dir_all(&tmp);
    let r = std::fs::create_dir_all(&tmp)
        .and_then(|()| {
            Command::new("/usr/bin/tar")
                .arg("-xzf")
                .arg(tgz)
                .arg("-C")
                .arg(&tmp)
                .arg("cloudflared")
                .stdin(Stdio::null())
                .output()
        })
        .map_err(|e| format!("the tunnel program couldn't be unpacked: {e}"))
        .and_then(|_| {
            let p = tmp.join("cloudflared");
            if file_sha(&p).as_deref() != Some(sha) {
                return Err("the tunnel program couldn't be unpacked".into());
            }
            std::fs::rename(p, to).map_err(|e| WHAT.disk(dir, e))
        });
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

enum Missing {
    /// Not just now: tried again later.
    Now(String),
    Never(String),
}

enum Why {
    Stopped,
    Over(String),
}

struct Ended {
    why: Why,
    /// Cloudflare refused a new one (its rate limit).
    limited: bool,
    was_up: bool,
}

/// The link on the server's own output, where it can't be missed.
fn banner(url: &str) {
    let rule = "-".repeat(78);
    let _ = write!(
        std::io::stdout(),
        "{rule}\nInternet link (a Cloudflare tunnel; a new address each time it starts):\n\n    {url}\n\nSign in there with the remote-access password.\n{rule}\n"
    );
    let _ = std::io::stdout().flush();
}

/// What cloudflared says, read for the address it was given.
#[derive(Default)]
struct Log {
    /// Rows left of the box the address is in.
    rows: u32,
    limited: bool,
}

/// A line's level ("<time> INF …").
fn level(line: &str) -> &str {
    line.split(' ').nth(1).filter(|l| l.len() == 3).unwrap_or("")
}

impl Log {
    /// The host, when this line gives it: only a row of the "Your quick Tunnel has been created" box, never any other
    /// address in a message.
    fn take(&mut self, line: &str) -> Option<String> {
        if line.contains("429 Too Many Requests") || line.contains("error code: 1015") {
            self.limited = true;
        }
        if level(line) != "INF" {
            return None;
        }
        if line.contains("Your quick Tunnel has been created") {
            self.rows = 2;
            return None;
        }
        if self.rows == 0 {
            return None;
        }
        self.rows -= 1;
        let h = box_host(line)?;
        self.rows = 0;
        Some(h)
    }

    /// A line worth logging: its errors until it has an address (after, they're about single requests); a fatal one
    /// always.
    fn error<'a>(&self, line: &'a str, made: bool) -> Option<&'a str> {
        let l = level(line);
        (l == "FTL" || (l == "ERR" && !made)).then(|| line.split_once(' ').map_or(line, |x| x.1))
    }
}

/// The host of a row of the box: "|  https://<host>  |".
fn box_host(line: &str) -> Option<String> {
    let row = &line[line.find('|')?..];
    let rest = &row[row.find("https://")? + 8..];
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.')).unwrap_or(rest.len());
    let host = rest[..end].to_ascii_lowercase();
    let after = rest[end..].chars().next();
    let ok = host.strip_suffix(SUFFIX).is_some_and(|n| !n.is_empty() && n != "api")
        && after.is_none_or(|c| " |/".contains(c));
    ok.then_some(host)
}

/// Whether the server answers at `host`, seen from outside: the name asked of public DNS servers (this computer's own
/// may remember that it didn't exist a moment ago), then the server asked for itself there.
fn answers(host: &str) -> Check {
    let config = || {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(8)))
            .http_status_as_error(false)
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
    };
    let dns: ureq::Agent = config().into();
    let mut ip = None;
    let mut asked = false;
    for at in ["https://1.1.1.1/dns-query", "https://8.8.8.8/resolve"] {
        let r = dns.get(format!("{at}?name={host}&type=A")).header("accept", "application/dns-json").call();
        let Some(v) = r
            .ok()
            .filter(|r| r.status() == 200)
            .and_then(|mut r| r.body_mut().with_config().limit(65_536).read_to_string().ok())
        else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&v) else { continue };
        asked = true;
        ip = dns_address(&v);
        if ip.is_some() {
            break;
        }
    }
    let Some(ip) = ip else { return if asked { Check::Not } else { Check::CantTell } };
    let there = ureq::Agent::with_parts(
        config(),
        ureq::unversioned::transport::DefaultConnector::default(),
        At((ip, 443).into()),
    );
    match there.get(format!("https://{host}/api/info")).call() {
        Ok(mut r) => {
            let ours = r.status() == 200
                && r.body_mut().with_config().limit(65_536).read_to_string().is_ok_and(|b| b.contains("\"hl2trx "));
            if ours { Check::Answers } else { Check::Not }
        }
        Err(ureq::Error::ConnectionFailed | ureq::Error::Io(_)) => Check::CantTell,
        Err(_) => Check::Not,
    }
}

/// The first address in a DNS server's JSON answer.
fn dns_address(v: &serde_json::Value) -> Option<std::net::Ipv4Addr> {
    v.get("Answer")?.as_array()?.iter().filter(|a| a["type"] == 1).find_map(|a| a["data"].as_str()?.parse().ok())
}

/// Every name at one address.
#[derive(Debug)]
struct At(std::net::SocketAddr);

impl ureq::unversioned::resolver::Resolver for At {
    fn resolve(
        &self,
        _: &ureq::http::Uri,
        _: &ureq::config::Config,
        _: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut a = self.empty();
        a.push(self.0);
        Ok(a)
    }
}

/// cloudflared running: ended when this is dropped, and (by the system) when the server's process ends however it does.
struct Helper(Child, #[allow(dead_code)] sys::Tied);

impl Drop for Helper {
    fn drop(&mut self) {
        sys::end(&mut self.0);
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
mod sys {
    use super::*;
    use std::os::unix::process::CommandExt;

    pub struct Tied;

    /// Started by a shell that first leaves a watcher: when the pipe from the server closes (it let go of it, or it's
    /// gone, however it went), cloudflared (which has the shell's process) is ended.
    const TIE: &str = r#"exec 3<&0 </dev/null; (read -r _ <&3; kill -TERM $$) >/dev/null 2>&1 & exec "$@" 3<&-"#;

    pub fn command(program: &Path, args: &[std::ffi::OsString]) -> Command {
        let mut c = Command::new("/bin/sh");
        // (a process group of its own: Ctrl-C is the server's, which then ends it)
        c.args(["-c", TIE, "hl2trx-tunnel"]).arg(program).args(args).stdin(Stdio::piped()).process_group(0);
        c
    }

    pub fn spawn(c: &mut Command) -> std::io::Result<Helper> {
        Ok(Helper(c.spawn()?, Tied))
    }

    /// Asked to end, and given a moment to.
    pub fn end(c: &mut Child) {
        drop(c.stdin.take());
        for _ in 0..30 {
            if !matches!(c.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn runnable(p: &Path) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    /// A job whose processes end when it's closed: by us, or by Windows when the server's process ends.
    pub struct Tied(HANDLE);

    unsafe impl Send for Tied {}

    impl Drop for Tied {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    pub fn command(program: &Path, args: &[std::ffi::OsString]) -> Command {
        let mut c = Command::new(program);
        c.args(args).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
        c
    }

    pub fn spawn(c: &mut Command) -> std::io::Result<Helper> {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let tied = Tied(job);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = std::mem::size_of_val(&limits) as u32;
            if SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let h = Helper(c.spawn()?, tied);
            if AssignProcessToJobObject(job, h.0.as_raw_handle()) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(h)
        }
    }

    pub fn end(_: &mut Child) {}

    pub fn runnable(_: &Path) -> std::io::Result<()> {
        Ok(())
    }
}

/// Over the visitors' port: every request marked as theirs, whatever it says of itself (`visitors::guard`, after this,
/// lets nothing but the page through before they've signed in).
pub async fn mark(mut r: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    r.headers_mut().insert(crate::access::TUNNEL, axum::http::HeaderValue::from_static("1"));
    r.extensions_mut().insert(crate::visitors::ByTunnel);
    // (the browser's end of it is https)
    r.extensions_mut().insert(crate::access::Secure);
    next.run(r).await
}

pub mod api {
    use super::Tunnel;
    use crate::App;
    use crate::access::{self, Level};
    use axum::Json;
    use axum::extract::{ConnectInfo, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;
    use std::sync::Arc;

    fn status(app: &App, peer: SocketAddr, h: &HeaderMap) -> Response {
        let mut v = serde_json::to_value(app.tunnel.status()).unwrap_or_default();
        // Whether the page asking came by it; whether there's a password, and may be set from here.
        v["via"] = access::through_tunnel(h).into();
        v["password"] = app.access.has_token().into();
        // (one weaker than the rule: the link won't turn on with it)
        v["weak"] = app.access.weak().into();
        v["local"] = access::is_local(peer, h).into();
        ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response()
    }

    fn no(code: StatusCode, e: &str) -> Response {
        (code, Json(serde_json::json!({ "error": e }))).into_response()
    }

    /// How it is, with its link: to pages with full access.
    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if app.access.level(peer, &h) < Level::Full {
            return no(StatusCode::FORBIDDEN, "sign in to see the internet link");
        }
        status(&app, peer, &h)
    }

    #[derive(serde::Deserialize)]
    pub struct Put {
        on: bool,
        /// With none set, the remote-access password to set first (from this computer only).
        password: Option<String>,
    }

    /// On or off.
    pub async fn put(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(p): Json<Put>,
    ) -> Response {
        if app.access.level(peer, &h) < Level::Full || !access::same_origin(&h) {
            return no(StatusCode::FORBIDDEN, "sign in to change the internet link");
        }
        if p.on && !app.access.has_token() {
            let Some(pw) = p.password.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
                return no(StatusCode::CONFLICT, "set a password first: anyone with the link could use the radios");
            };
            if !access::is_local(peer, &h) {
                return no(StatusCode::FORBIDDEN, "the remote-access password is set from the server's own machine");
            }
            if let Some(e) = access::password_problem(&pw) {
                return no(StatusCode::BAD_REQUEST, &format!("the password needs {e}"));
            }
            if let Err(e) = app.access.set_token(Some(pw.clone())) {
                return no(StatusCode::CONFLICT, e);
            }
            app.station.set_access_token(Some(pw));
            tracing::info!("remote access: password set");
            // (a private network's pages, listening without one, sign in now)
            app.visitors.sign_out();
        } else if p.on && app.access.weak() {
            // (one from before the rule, or given on the command line: fine on a private network, not the internet)
            return no(
                StatusCode::CONFLICT,
                "the password is too weak for the internet: change it first (Remote access, in the Radios window)",
            );
        }
        let t = app.tunnel.clone();
        if !p.on && access::through_tunnel(&h) {
            // (its own answer has to get out first)
            let t = t.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(700)).await;
                let _ = tokio::task::spawn_blocking(move || t.set(false)).await;
            });
        } else {
            let on = p.on;
            let _ = tokio::task::spawn_blocking(move || Tunnel::set(&t, on)).await;
        }
        status(&app, peer, &h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What cloudflared 2026.12.0 said on being started.
    const SAID: &str = "\
2026-12-12T14:33:16Z INF Thank you for trying Cloudflare Tunnel. Doing so, without a Cloudflare account, is a quick way to experiment
2026-12-12T14:33:16Z INF Requesting new quick Tunnel on trycloudflare.com...
2026-12-12T14:33:20Z INF +--------------------------------------------------------------------------------------------+
2026-12-12T14:33:20Z INF |  Your quick Tunnel has been created! Visit it at (it may take some time to be reachable):  |
2026-12-12T14:33:20Z INF |  https://lay-sci-occasion-fusion.trycloudflare.com                                         |
2026-12-12T14:33:20Z INF +--------------------------------------------------------------------------------------------+
2026-12-12T14:33:21Z INF Registered tunnel connection connIndex=0 location=lhr20 protocol=quic";

    #[test]
    fn its_address_is_read_from_the_box_only() {
        let read = |s: &str| {
            let mut l = Log::default();
            (s.lines().filter_map(|x| l.take(x)).collect::<Vec<_>>(), l.limited)
        };
        assert_eq!(read(SAID), (vec!["lay-sci-occasion-fusion.trycloudflare.com".to_string()], false));
        let boxed = |row: &str| read(&format!("t INF |  Your quick Tunnel has been created! |\n{row}")).0;
        assert_eq!(boxed("t INF |  https://A-b.trycloudflare.com/  |"), ["a-b.trycloudflare.com"]);
        for no in [
            "t ERR |  https://a-b.trycloudflare.com  |",
            "t INF |  https://api.trycloudflare.com  |",
            "t INF |  https://a-b.trycloudflare.com.evil.example  |",
            "t INF |  https://a-b.trycloudflare.com@evil.example  |",
            "t INF |  https://.trycloudflare.com  |",
            "t INF https://a-b.trycloudflare.com",
            "",
        ] {
            assert!(boxed(no).is_empty(), "{no}");
        }
        assert!(read("t INF |  https://a-b.trycloudflare.com  |").0.is_empty(), "no box");
        assert!(
            read(
                "t ERR Error unmarshaling QuickTunnel response: error code: 1015 status_code=\"429 Too Many Requests\""
            )
            .1
        );
    }

    #[test]
    fn its_errors_are_logged_until_it_has_an_address() {
        let l = Log::default();
        assert_eq!(l.error("t ERR no such host", false), Some("ERR no such host"));
        assert_eq!(l.error("t ERR  error=\"context canceled\"", true), None);
        assert_eq!(l.error("t FTL gone", true), Some("FTL gone"));
        assert_eq!(l.error("t INF ok", false), None);
    }

    #[test]
    fn an_address_from_dns_json() {
        let v = |s: &str| dns_address(&serde_json::from_str(s).unwrap());
        assert_eq!(
            v(r#"{"Status":0,"Answer":[{"type":5,"data":"x."},{"type":1,"data":"104.16.230.132"}]}"#),
            Some([104, 16, 230, 132].into())
        );
        assert_eq!(v(r#"{"Status":3}"#), None);
    }

    #[cfg(unix)]
    mod run {
        use super::*;

        const MS: Duration = Duration::from_millis(1);

        fn setup(
            name: &str,
            script: &str,
            check: impl Fn(&str) -> Check + Send + Sync + 'static,
        ) -> (Arc<Tunnel>, PathBuf) {
            let d = std::env::temp_dir().join(format!("hl2trx-tunnel-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let p = d.join("fake");
            // (its pid, and what it was started with, for the tests; each start counted)
            std::fs::write(&p, format!("#!/bin/sh\ncd '{}'\necho $$ >> pids\necho \"$@\" > args\nN=$(wc -l < pids | tr -d ' ')\n{script}\n", d.display())).unwrap();
            sys::runnable(&p).unwrap();
            let t = Times {
                first_check: 10 * MS,
                check_until_up: 10 * MS,
                check_every: 20 * MS,
                up_within: 300 * MS,
                down_for: 200 * MS,
                unchecked: 100 * MS,
                wait: (50 * MS, 200 * MS),
                limited: (5000 * MS, 9000 * MS),
                reset_after: Duration::from_secs(600),
            };
            let tunnel = Tunnel {
                dir: d.clone(),
                db: Arc::new(station::Db::open(Some(d.join("t.db")))),
                port: AtomicU16::new(4321),
                status: Mutex::new((OFF, None)),
                run: Mutex::new(None),
                times: t,
                check: Arc::new(check),
                program: Some(p),
            };
            (Arc::new(tunnel), d)
        }

        const BOX: &str = "echo 't INF | Your quick Tunnel has been created! |' >&2; echo \"t INF | https://n$N.trycloudflare.com |\" >&2";

        fn until(t: &Tunnel, what: &str, f: impl Fn(&Status) -> bool) -> Status {
            for _ in 0..1000 {
                let s = t.status();
                if f(&s) {
                    return s;
                }
                std::thread::sleep(5 * MS);
            }
            panic!("never {what}: {:?}", t.status());
        }

        fn alive(d: &Path, n: usize) -> bool {
            let pids = std::fs::read_to_string(d.join("pids")).unwrap();
            let pid = pids.lines().nth(n - 1).unwrap().to_string();
            Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().unwrap().success()
        }

        #[test]
        fn on_until_turned_off_and_kept_so() {
            let (t, d) = setup("on", &format!("{BOX}\nexec sleep 30"), |h| {
                if h == "n1.trycloudflare.com" { Check::Answers } else { Check::Not }
            });
            assert!(!t.kept_on() && !t.is_on() && t.status().state == State::Off);
            t.set(true);
            assert!(t.kept_on() && t.is_on());
            let s = until(&t, "up", |s| s.state == State::Up);
            assert_eq!(s.url.as_deref(), Some("https://n1.trycloudflare.com/"));
            assert!(alive(&d, 1));
            let args = std::fs::read_to_string(d.join("args")).unwrap();
            assert!(
                args.starts_with("tunnel --config ") && args.trim_end().ends_with("--url http://127.0.0.1:4321"),
                "{args}"
            );
            // (on again: the same one)
            t.set(true);
            assert_eq!(t.status().url, s.url);
            t.set(false);
            assert!(!t.kept_on() && t.status().state == State::Off && t.status().url.is_none());
            assert!(!alive(&d, 1));
            // Stopped with the server: still kept on.
            t.set(true);
            t.halt();
            assert!(t.kept_on() && !t.is_on());
            let _ = std::fs::remove_dir_all(d);
        }

        #[test]
        fn one_that_ends_is_followed_by_another_with_its_own_address() {
            let (t, d) =
                setup("ends", &format!("{BOX}\n[ $N = 1 ] && {{ sleep 0.3; exit 1; }}\nexec sleep 30"), |_| {
                    Check::Answers
                });
            t.set(true);
            until(&t, "up", |s| s.url.as_deref() == Some("https://n1.trycloudflare.com/"));
            let s = until(&t, "waiting", |s| s.state == State::Waiting);
            assert!(s.url.is_none() && s.retry_s.is_some() && s.note.as_deref() == Some("the link has ended"), "{s:?}");
            until(&t, "up again", |s| s.url.as_deref() == Some("https://n2.trycloudflare.com/"));
            t.halt();
            let _ = std::fs::remove_dir_all(d);
        }

        #[test]
        fn one_that_never_answers_is_replaced() {
            let (t, d) = setup("silent", &format!("{BOX}\nexec sleep 30"), |h| {
                if h.starts_with("n1.") { Check::Not } else { Check::Answers }
            });
            t.set(true);
            until(&t, "up", |s| s.url.as_deref() == Some("https://n2.trycloudflare.com/"));
            assert!(!alive(&d, 1));
            t.halt();
            let _ = std::fs::remove_dir_all(d);
        }

        /// No internet here isn't the link's fault: it's kept, with its address; one that can't be checked at all is
        /// given all the same, saying so.
        #[test]
        fn a_link_outlasts_an_outage_and_is_given_unchecked() {
            let now = Arc::new(Mutex::new(Check::CantTell));
            let n2 = now.clone();
            let (t, d) = setup("outage", &format!("{BOX}\nexec sleep 30"), move |_| *n2.lock());
            t.set(true);
            let s = until(&t, "up, unchecked", |s| s.state == State::Up);
            assert!(s.note.is_some());
            *now.lock() = Check::Answers;
            until(&t, "checked", |s| s.state == State::Up && s.note.is_none());
            *now.lock() = Check::CantTell;
            std::thread::sleep(500 * MS);
            assert_eq!(t.status().url, s.url);
            // Found not to answer, for long enough: another.
            *now.lock() = Check::Not;
            until(&t, "given up", |s| s.url.is_none());
            *now.lock() = Check::Answers;
            until(&t, "another", |s| s.url.as_deref() == Some("https://n2.trycloudflare.com/"));
            t.halt();
            let _ = std::fs::remove_dir_all(d);
        }

        #[test]
        fn cloudflares_limit_is_waited_out_longer() {
            let (t, d) =
                setup("limited", "echo 't ERR status_code=\"429 Too Many Requests\"' >&2; exit 1", |_| Check::Answers);
            t.set(true);
            let s = until(&t, "waiting", |s| s.state == State::Waiting);
            assert!(s.retry_s.is_some_and(|r| r >= 4) && s.note.as_deref().unwrap().contains("too many"), "{s:?}");
            // Off at once, though it's waiting.
            let t0 = Instant::now();
            t.set(false);
            assert!(t0.elapsed() < Duration::from_secs(1));
            let _ = std::fs::remove_dir_all(d);
        }

        /// The server gone without a word (its end of the pipe closes): cloudflared goes too.
        #[test]
        fn it_ends_with_the_server() {
            let (t, d) = setup("tied", "exec sleep 30", |_| Check::Answers);
            let mut h = t.spawn(t.program.as_ref().unwrap()).unwrap();
            for _ in 0..400 {
                if d.join("pids").exists() && d.join("args").exists() {
                    break;
                }
                std::thread::sleep(5 * MS);
            }
            assert!(alive(&d, 1));
            drop(h.0.stdin.take());
            for _ in 0..400 {
                if h.0.try_wait().unwrap().is_some() {
                    break;
                }
                std::thread::sleep(5 * MS);
            }
            assert!(h.0.try_wait().unwrap().is_some());
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
