//! The server's process: started with its output in the log, stopped by closing its standard input (it lets the radio
//! and an amplifier go first), started again when it asks to be or when it falls over.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// The server's exit code when it wants to be started again (its `backup::RESTART_CODE`).
const RESTART_CODE: i32 = 75;
/// Set for that new start (its `backup::RESTARTED_ENV`).
const RESTARTED_ENV: &str = "HL2TRX_RESTARTED";
/// One that ran this long and then failed is started again by itself; one that fails sooner would only fail again.
const SETTLED: Duration = Duration::from_secs(60);
/// How long it's given to stop.
const STOP: Duration = Duration::from_secs(20);
const LOG_MAX: u64 = 5_000_000;

/// What the server is doing, as it's told to the menu.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Starting,
    /// Its page answers. The first time since a start or restart asked for: to be opened.
    Running,
    Stopped,
    /// It ended by itself: why, as its log says.
    Failed(String),
}

/// How it's to be started.
#[derive(Clone, Debug)]
pub struct Plan {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub log: PathBuf,
    /// Where its page is (HOST:PORT), to tell when it's up.
    pub page: String,
}

pub enum Ask {
    /// Started, or stopped and started, with this.
    Start(Plan),
    /// Stopped; then told.
    Stop(Sender<()>),
}

/// A command that shows no console window (Windows).
pub fn command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// The log, opened to add to: one that has grown is put aside as .old first.
fn open_log(p: &Path) -> std::io::Result<File> {
    if std::fs::metadata(p).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = std::fs::rename(p, p.with_extension("old.log"));
    }
    File::options().create(true).append(true).open(p)
}

/// The end of what the server wrote since `from`: its last lines, for a message.
pub fn log_tail(p: &Path, from: u64, lines: usize) -> String {
    let mut s = Vec::new();
    if let Ok(mut f) = File::open(p) {
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = f.seek(SeekFrom::Start(from.max(len.saturating_sub(8000)).min(len)));
        let _ = f.read_to_end(&mut s);
    }
    let s = String::from_utf8_lossy(&s);
    let l: Vec<&str> = s.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    l[l.len().saturating_sub(lines)..].join("\n")
}

struct Running {
    child: Child,
    since: Instant,
    log_from: u64,
    up: bool,
}

fn start(p: &Plan, again: bool) -> Result<Running, String> {
    let log = open_log(&p.log).map_err(|e| format!("{}: {e}", p.log.display()))?;
    let log_from = log.metadata().map(|m| m.len()).unwrap_or(0);
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let mut c = command(&p.program);
    c.args(&p.arguments).env("NO_COLOR", "1").stdin(Stdio::piped()).stdout(log).stderr(err);
    if again {
        c.env(RESTARTED_ENV, "1");
    }
    let child = c.spawn().map_err(|e| format!("{}: {e}", p.program.display()))?;
    Ok(Running { child, since: Instant::now(), log_from, up: false })
}

fn stop(mut r: Running) {
    drop(r.child.stdin.take());
    let until = Instant::now() + STOP;
    while Instant::now() < until {
        if !matches!(r.child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = r.child.kill();
    let _ = r.child.wait();
}

fn answers(page: &str) -> bool {
    use std::net::ToSocketAddrs;
    page.to_socket_addrs()
        .is_ok_and(|mut a| a.any(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok()))
}

/// Looks after the server on a thread of its own, for as long as the sender returned lives.
pub fn look_after(tell: impl Fn(State) + Send + 'static) -> Sender<Ask> {
    let (tx, rx) = channel();
    std::thread::Builder::new().name("server".into()).spawn(move || keep(rx, tell)).expect("a thread");
    tx
}

fn keep(rx: Receiver<Ask>, tell: impl Fn(State)) {
    let mut run: Option<Running> = None;
    let mut plan: Option<Plan> = None;
    let begin = |p: &Plan, again| match start(p, again) {
        Ok(r) => {
            tell(State::Starting);
            Some(r)
        }
        Err(e) => {
            tell(State::Failed(e));
            None
        }
    };
    loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(Ask::Start(p)) => {
                if let Some(r) = run.take() {
                    stop(r);
                }
                run = begin(&p, false);
                plan = Some(p);
            }
            Ok(Ask::Stop(done)) => {
                if let Some(r) = run.take() {
                    stop(r);
                }
                tell(State::Stopped);
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(r) = run.take() {
                    stop(r);
                }
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let (Some(r), Some(p)) = (run.as_mut(), plan.as_ref()) else { continue };
        match r.child.try_wait() {
            Ok(None) => {
                if !r.up && answers(&p.page) {
                    // (its own, not another program's on that port, which this one is about to fail over)
                    std::thread::sleep(Duration::from_millis(200));
                    if matches!(r.child.try_wait(), Ok(None)) {
                        r.up = true;
                        tell(State::Running);
                    }
                }
            }
            Ok(Some(s)) if s.code() == Some(RESTART_CODE) => run = begin(p, true),
            ended => {
                if r.up && r.since.elapsed() > SETTLED {
                    run = begin(p, true);
                    continue;
                }
                let mut why = log_tail(&p.log, r.log_from, 6);
                if why.is_empty() {
                    why = match ended {
                        Ok(Some(s)) => format!("it ended: {s}"),
                        Ok(None) => unreachable!(),
                        Err(e) => e.to_string(),
                    };
                }
                run = None;
                tell(State::Failed(why));
            }
        }
    }
}

/// The remote-access password, asked of the server's program; Ok(None) when there's none.
pub fn password(program: &Path, arguments: &[String]) -> Result<Option<String>, String> {
    let o =
        command(program).args(arguments).arg("--show-password").env("NO_COLOR", "1").env("RUST_LOG", "error").output();
    let o = o.map_err(|e| format!("{}: {e}", program.display()))?;
    match o.status.code() {
        Some(0) => Ok(Some(String::from_utf8_lossy(&o.stdout).trim().to_string())),
        Some(3) => Ok(None),
        _ => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
    }
}

/// One made (the server stopped: it writes its settings back over it otherwise).
pub fn make_password(program: &Path, arguments: &[String]) -> Result<(), String> {
    let o = command(program).args(arguments).args(["--set-password", "auto"]).env("NO_COLOR", "1").output();
    let o = o.map_err(|e| format!("{}: {e}", program.display()))?;
    if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
}

/// This computer's address on its network: the one it would reach others from (nothing is sent).
pub fn lan_address() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|a| !a.is_unspecified() && !a.is_loopback())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct Bench {
        dir: PathBuf,
        plan: Plan,
        said: Arc<Mutex<Vec<State>>>,
        ask: Sender<Ask>,
    }

    /// A server made of shell, on a port that `listen` says is open or not.
    fn bench(name: &str, script: &str, page: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("hl2trx-run-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let said = Arc::new(Mutex::new(Vec::new()));
        let s2 = said.clone();
        let plan = Plan {
            program: "/bin/sh".into(),
            arguments: vec!["-c".into(), script.replace("DIR", &dir.display().to_string())],
            log: dir.join("server.log"),
            page: page.into(),
        };
        Bench { dir, plan, said, ask: look_after(move |s| s2.lock().unwrap().push(s)) }
    }

    impl Bench {
        fn wait(&self, what: &str, f: impl Fn(&[State]) -> bool) {
            for _ in 0..200 {
                if f(&self.said.lock().unwrap()) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("not {what}: {:?}", self.said.lock().unwrap());
        }
        fn file(&self, n: &str) -> String {
            std::fs::read_to_string(self.dir.join(n)).unwrap_or_default()
        }
        fn done(self) {
            std::fs::remove_dir_all(&self.dir).unwrap();
        }
    }

    const NOBODY: &str = "127.0.0.1:1";

    #[test]
    fn it_is_stopped_by_its_input_closing_and_given_time() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let page = l.local_addr().unwrap().to_string();
        let b = bench("stop", "echo up; cat; sleep 0.3; echo let go > DIR/gone", &page);
        b.ask.send(Ask::Start(b.plan.clone())).unwrap();
        b.wait("up", |s| s == [State::Starting, State::Running]);
        let (tx, rx) = channel();
        b.ask.send(Ask::Stop(tx)).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(b.file("gone"), "let go\n");
        assert_eq!(b.file("server.log"), "up\n");
        assert_eq!(b.said.lock().unwrap().last(), Some(&State::Stopped));
        b.done();
    }

    #[test]
    fn one_that_fails_at_once_says_why_and_is_left() {
        let b = bench(
            "fail",
            "echo run >> DIR/runs; echo; echo 'another hl2trx is using the database' >&2; exit 1",
            NOBODY,
        );
        std::fs::write(&b.plan.log, "from before\n").unwrap();
        b.ask.send(Ask::Start(b.plan.clone())).unwrap();
        b.wait("failed", |s| s.len() == 2);
        assert_eq!(b.said.lock().unwrap()[1], State::Failed("another hl2trx is using the database".into()));
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(b.file("runs"), "run\n");
        b.done();
    }

    #[test]
    fn it_is_started_again_when_it_asks() {
        let b = bench(
            "again",
            "echo \"[$HL2TRX_RESTARTED]\" >> DIR/runs; [ -n \"$HL2TRX_RESTARTED\" ] || exit 75; cat",
            NOBODY,
        );
        b.ask.send(Ask::Start(b.plan.clone())).unwrap();
        b.wait("started twice", |s| s == [State::Starting, State::Starting]);
        for _ in 0..40 {
            if b.file("runs").lines().count() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(b.file("runs"), "[]\n[1]\n");
        b.done();
    }

    #[test]
    fn a_new_start_stops_the_one_running_first() {
        let b = bench("restart", "echo in >> DIR/runs; cat; echo out >> DIR/runs", NOBODY);
        for _ in 0..2 {
            b.ask.send(Ask::Start(b.plan.clone())).unwrap();
            std::thread::sleep(Duration::from_millis(500));
        }
        let (tx, rx) = channel();
        b.ask.send(Ask::Stop(tx)).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(b.file("runs"), "in\nout\nin\nout\n");
        b.done();
    }

    #[test]
    fn the_program_missing_is_said() {
        let mut b = bench("missing", "", NOBODY);
        b.plan.program = "/nonexistent/hl2trx".into();
        b.ask.send(Ask::Start(b.plan.clone())).unwrap();
        b.wait("failed", |s| matches!(s, [State::Failed(e)] if e.starts_with("/nonexistent/hl2trx: ")));
        b.done();
    }

    #[test]
    fn the_password() {
        let sh = Path::new("/bin/sh");
        let ask = |s: &str| password(sh, &["-c".into(), s.into()]);
        assert_eq!(ask("echo ' secret'; echo weak >&2"), Ok(Some("secret".into())));
        assert_eq!(ask("exit 3"), Ok(None));
        assert_eq!(ask("echo bad option >&2; exit 2"), Err("bad option".into()));
    }

    #[test]
    fn the_logs_end() {
        let p = std::env::temp_dir().join(format!("hl2trx-tail-{}", std::process::id()));
        std::fs::write(&p, "old\n1\n\n2\r\n3\n").unwrap();
        assert_eq!(log_tail(&p, 4, 2), "2\n3");
        assert_eq!(log_tail(&p, 4, 9), "1\n2\n3");
        assert_eq!(log_tail(&p, 999, 9), "");
        std::fs::remove_file(&p).unwrap();
        assert_eq!(log_tail(&p, 0, 9), "");
    }
}
