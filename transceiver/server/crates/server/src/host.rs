//! The server computer's own figures: processor, network, memory, load and disks, on Linux, macOS and Windows. Each
//! is measured as often as it's worth: the processor and the network every second, the memory and the load every
//! five, the disks every half minute (on a thread of their own: a network disk that doesn't answer holds up nothing
//! else). Sent to the pages each second, and kept at three paces, so a page's graphs have their past when it opens:
//! 1 s for 10 minutes, 10 s for an hour, 2 minutes for a day (each the mean, and the highest where a peak matters).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use sysinfo::{DiskRefreshKind, Disks, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::watch;
use wire::pb;

/// The memory and the load: every this many seconds.
const SLOW_S: u64 = 5;
const DISKS_EVERY: Duration = Duration::from_secs(30);
/// Disks not heard of for this long (one that hangs) aren't shown as if they were.
const DISKS_STALE: Duration = Duration::from_secs(300);

/// The history's paces: a point every so many seconds, and how many are kept.
const PACES: [(i64, usize); 3] = [(1, 600), (10, 360), (120, 720)];

/// This computer's time zone by its name ("Europe/London"), as a browser takes it: TZ's, where that names one, else the
/// system's. "": not known.
pub fn time_zone() -> String {
    let named = |z: &str| {
        !z.is_empty()
            && z.len() < 64
            && !z.starts_with('/')
            && z.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b))
    };
    let tz = std::env::var("TZ")
        .ok()
        .map(|z| z.trim_start_matches(':').to_string())
        .filter(|z| named(z) && (z.contains('/') || z == "UTC"));
    tz.or_else(|| iana_time_zone::get_timezone().ok().filter(|z| named(z))).unwrap_or_default()
}

/// One point of the history (NaN: not known).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    t_ms: i64,
    cpu: f64,
    cpu_max: f64,
    own: f64,
    rx: f64,
    rx_max: f64,
    tx: f64,
    tx_max: f64,
    mem: f64,
    load: f64,
    disk: f64,
}

/// A pace's points: the samples in each `step_ms` put together.
struct Pace {
    step_ms: i64,
    keep: usize,
    done: VecDeque<Point>,
    /// The step in hand: its number and its samples.
    at: i64,
    now: Vec<Point>,
}

fn mean(p: &[Point], f: impl Fn(&Point) -> f64) -> f64 {
    let (n, s) = p.iter().map(f).filter(|v| !v.is_nan()).fold((0u32, 0.0), |(n, s), v| (n + 1, s + v));
    if n == 0 { f64::NAN } else { s / f64::from(n) }
}

fn highest(p: &[Point], f: impl Fn(&Point) -> f64) -> f64 {
    p.iter().map(f).fold(f64::NAN, f64::max)
}

impl Pace {
    fn new((step_s, keep): (i64, usize)) -> Pace {
        Pace { step_ms: step_s * 1000, keep, done: VecDeque::new(), at: 0, now: vec![] }
    }

    fn together(&self) -> Option<Point> {
        let p = &self.now;
        let last = p.last()?;
        Some(Point {
            t_ms: if p.len() == 1 { last.t_ms } else { (p[0].t_ms + last.t_ms) / 2 },
            cpu: mean(p, |x| x.cpu),
            cpu_max: highest(p, |x| x.cpu_max),
            own: mean(p, |x| x.own),
            rx: mean(p, |x| x.rx),
            rx_max: highest(p, |x| x.rx_max),
            tx: mean(p, |x| x.tx),
            tx_max: highest(p, |x| x.tx_max),
            mem: mean(p, |x| x.mem),
            load: mean(p, |x| x.load),
            disk: last.disk,
        })
    }

    fn push(&mut self, p: Point) {
        let at = p.t_ms.div_euclid(self.step_ms);
        // (the clock set back: what's after now is from a time that hasn't come)
        if at < self.at {
            self.done.retain(|d| d.t_ms < p.t_ms);
            self.now.clear();
        } else if at > self.at
            && let Some(d) = self.together()
        {
            self.done.push_back(d);
            self.now.clear();
            while self.done.len() > self.keep {
                self.done.pop_front();
            }
        }
        self.at = at;
        self.now.push(p);
    }

    /// From `since` on, the step in hand with it.
    fn since(&self, since_ms: i64) -> Vec<Point> {
        self.done.iter().copied().chain(self.together()).filter(|p| p.t_ms >= since_ms).collect()
    }
}

/// Load averages where the system has none (Windows), as Unix's kernels keep them: the tasks running and waiting to
/// run, averaged with time constants of 1, 5 and 15 minutes; until that long has been seen, over what has.
#[derive(Default)]
struct Loads {
    /// Each average's sum and the weight of what's in it.
    sums: [(f64, f64); 3],
}

impl Loads {
    fn push(&mut self, tasks: f64, dt_s: f64) {
        for ((sum, weight), m) in self.sums.iter_mut().zip([60.0, 300.0, 900.0]) {
            let k = 1.0 - (-dt_s / m).exp();
            *sum += (tasks - *sum) * k;
            *weight += (1.0 - *weight) * k;
        }
    }

    fn get(&self) -> Option<[f64; 3]> {
        (self.sums[0].1 > 0.0).then(|| self.sums.map(|(s, w)| s / w))
    }
}

/// A network interface that isn't hardware: its traffic is another's, counted there already (a VPN's, a bridge's, a
/// container's), or never leaves the computer.
fn made_up(os: &str, name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    match os {
        // (en0, en1, ...: Ethernet and Wi-Fi; the rest are tunnels, bridges, AirDrop's and the like)
        "macos" => !(n.starts_with("en") && n[2..].bytes().all(|b| b.is_ascii_digit())),
        "windows" => ["vethernet", "loopback", "local area connection*", "virtualbox", "vmware", "npcap", "bluetooth"]
            .iter()
            .any(|p| n.contains(p)),
        _ => [
            "lo",
            "veth",
            "docker",
            "br-",
            "virbr",
            "tun",
            "tap",
            "wg",
            "tailscale",
            "zt",
            "dummy",
            "ifb",
            "bond",
            "team",
            "vxlan",
            "cni",
            "flannel",
            "cali",
        ]
        .iter()
        .any(|p| n.starts_with(p) && (*p != "lo" || n == "lo")),
    }
}

/// Linux says which interfaces are hardware; elsewhere, and where none is (a container), by their names.
fn hardware(name: &str) -> bool {
    if cfg!(target_os = "linux") && Path::new("/sys/class/net").join(name).exists() {
        return Path::new("/sys/class/net").join(name).join("device").exists();
    }
    !made_up(std::env::consts::OS, name)
}

/// The interfaces to count of `all` (name, is it hardware): the hardware, or in a container (none) all but the
/// loopback.
fn counted(all: &[(String, bool)]) -> Vec<&str> {
    let hw: Vec<&str> = all.iter().filter(|(_, h)| *h).map(|(n, _)| n.as_str()).collect();
    if !hw.is_empty() {
        return hw;
    }
    all.iter()
        .map(|(n, _)| n.as_str())
        .filter(|n| {
            !matches!(n.to_ascii_lowercase().as_str(), "lo" | "lo0") && !n.to_ascii_lowercase().contains("loopback")
        })
        .collect()
}

/// The disk of `mounts` that `path` is on: the longest mount point it's under.
fn mount_of<'a>(path: &Path, mounts: &'a [PathBuf]) -> Option<&'a PathBuf> {
    mounts.iter().filter(|m| path.starts_with(m)).max_by_key(|m| m.components().count())
}

/// A path as mount points are written (Windows' canonical ones begin \\?\).
fn plain(p: &Path) -> PathBuf {
    let c = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    match c.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) if !s.starts_with("UNC") => PathBuf::from(s),
        _ => c,
    }
}

fn system_root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!("{}\\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())))
    } else {
        PathBuf::from("/")
    }
}

/// The disk with the data on it, then the system's if it's another. (Used: all that can't be had, as df counts it.)
fn disks_of(data: &Path, disks: &Disks) -> Vec<pb::HostDisk> {
    let mounts: Vec<PathBuf> =
        disks.iter().filter(|d| d.total_space() > 0).map(|d| d.mount_point().to_path_buf()).collect();
    let mut out: Vec<pb::HostDisk> = vec![];
    for (path, is_data) in [(plain(data), true), (system_root(), false)] {
        let Some(m) = mount_of(&path, &mounts) else { continue };
        let mount = m.display().to_string();
        let Some(d) = disks.iter().find(|d| d.mount_point() == m) else { continue };
        let (total, used) = (d.total_space(), d.total_space().saturating_sub(d.available_space()));
        // (the same disk seen twice: another mount point of it, a macOS volume sharing its space)
        if out.iter().any(|o| o.mount == mount || (o.total == total && o.used.abs_diff(used) < total / 1000)) {
            continue;
        }
        out.push(pb::HostDisk { mount, used, total, data: is_data });
    }
    out
}

/// macOS's memory pressure (1 normal, 2 warning, 4 critical): what it goes by itself. It keeps its memory full on
/// purpose, so how much is used says little.
#[cfg(target_os = "macos")]
fn pressure() -> u32 {
    let mut v: libc::c_int = 0;
    let mut n = std::mem::size_of::<libc::c_int>();
    // SAFETY: a NUL-terminated name, an int and its size.
    let r = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&raw mut v).cast(),
            &mut n,
            std::ptr::null_mut(),
            0,
        )
    };
    if r == 0 { v.max(0) as u32 } else { 0 }
}
#[cfg(not(target_os = "macos"))]
fn pressure() -> u32 {
    0
}

/// Windows' queue of threads ready to run and waiting for a processor.
#[cfg(windows)]
mod queue {
    use windows_sys::Win32::System::Performance::*;

    pub struct Queue(PDH_HQUERY, PDH_HCOUNTER);
    // (used by the one thread that measures)
    unsafe impl Send for Queue {}

    impl Queue {
        pub fn open() -> Option<Queue> {
            let path: Vec<u16> = "\\System\\Processor Queue Length\0".encode_utf16().collect();
            let mut q = Queue(std::ptr::null_mut(), std::ptr::null_mut());
            // SAFETY: handles of our own, and a NUL-terminated path.
            unsafe {
                if PdhOpenQueryW(std::ptr::null(), 0, &mut q.0) != 0 {
                    return None;
                }
                (PdhAddEnglishCounterW(q.0, path.as_ptr(), 0, &mut q.1) == 0).then_some(q)
            }
        }

        pub fn read(&mut self) -> Option<f64> {
            // SAFETY: an open query and its counter; the value read as the type asked for.
            unsafe {
                let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
                (PdhCollectQueryData(self.0) == 0
                    && PdhGetFormattedCounterValue(self.1, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut v) == 0)
                    .then(|| v.Anonymous.doubleValue)
            }
        }
    }

    impl Drop for Queue {
        fn drop(&mut self) {
            // SAFETY: opened by us, closed once.
            unsafe { PdhCloseQuery(self.0) };
        }
    }
}
#[cfg(not(windows))]
mod queue {
    pub struct Queue;
    impl Queue {
        pub fn open() -> Option<Queue> {
            None
        }
        pub fn read(&mut self) -> Option<f64> {
            None
        }
    }
}

/// What it is, said once.
struct About {
    name: String,
    os: String,
    cpu: String,
    cores: usize,
}

pub struct Host {
    now: watch::Sender<pb::HostStats>,
    paces: Mutex<[Pace; 3]>,
    disks: Mutex<Option<(Instant, Vec<pb::HostDisk>)>>,
    about: Mutex<Option<About>>,
}

fn unix_ms() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Host {
    /// Measuring from now on; `data`: where the server keeps its data.
    pub fn start(data: PathBuf) -> Arc<Host> {
        let h = Arc::new(Host {
            now: watch::Sender::new(pb::HostStats::default()),
            paces: Mutex::new(PACES.map(Pace::new)),
            disks: Mutex::new(None),
            about: Mutex::new(None),
        });
        let w = Arc::downgrade(&h);
        let _ = std::thread::Builder::new().name("host-disks".into()).spawn(move || {
            let mut disks = match Disks::new() {
                Ok(d) => d,
                Err(e) => return tracing::info!("host figures: no disks: {e}"),
            };
            loop {
                disks.refresh_specifics(true, DiskRefreshKind::nothing().with_storage());
                let found = disks_of(&data, &disks);
                let Some(h) = w.upgrade() else { return };
                *h.disks.lock().unwrap() = Some((Instant::now(), found));
                drop(h);
                std::thread::sleep(DISKS_EVERY);
            }
        });
        let w = Arc::downgrade(&h);
        let _ = std::thread::Builder::new().name("host-stats".into()).spawn(move || measure(&w));
        h
    }

    /// The figures, each second.
    pub fn subscribe(&self) -> watch::Receiver<pb::HostStats> {
        self.now.subscribe()
    }

    fn history(&self, span_s: i64) -> (i64, Vec<Point>) {
        let paces = self.paces.lock().unwrap();
        let p = paces.iter().find(|p| p.step_ms / 1000 * p.keep as i64 >= span_s).unwrap_or(&paces[2]);
        (p.step_ms / 1000, p.since(unix_ms() - span_s * 1000))
    }
}

/// The thread that measures, until the server goes.
fn measure(host: &std::sync::Weak<Host>) {
    let (mut sys, mut nets) = match (System::new(), Networks::new_with_refreshed_list()) {
        (Ok(s), Ok(n)) => (s, n),
        (s, n) => return tracing::info!("host figures: none on this system ({:?}, {:?})", s.err(), n.err()),
    };
    let me = Pid::from_u32(std::process::id());
    let own = ProcessRefreshKind::nothing().with_cpu().with_memory();
    sys.refresh_cpu_all();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[me]), true, own);
    if let Some(h) = host.upgrade() {
        *h.about.lock().unwrap() = Some(About {
            name: System::host_name().unwrap_or_default(),
            os: System::long_os_version().unwrap_or_else(|_| std::env::consts::OS.into()),
            cpu: sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
            cores: sys.cpus().len(),
        });
    }
    let mut queue = queue::Queue::open();
    let mut loads = Loads::default();
    let mut s = pb::HostStats::default();
    let mut last = Instant::now();
    let mut due = last + Duration::from_secs(1);
    let mut n = 0u64;
    loop {
        // (on the second's beat; after a stop, the computer asleep say, from now again)
        let now = Instant::now();
        if due + Duration::from_secs(1) < now {
            due = now;
        }
        std::thread::sleep(due.saturating_duration_since(now));
        due += Duration::from_secs(1);
        let Some(h) = host.upgrade() else { return };

        sys.refresh_cpu_usage();
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[me]), true, own);
        nets.refresh(true);
        let dt = last.elapsed().as_secs_f64();
        last = Instant::now();
        if dt < 0.2 {
            continue; // (too short to say anything)
        }
        s.time_ms = unix_ms();
        s.cpu = sys.global_cpu_usage().clamp(0.0, 100.0);
        s.cores = sys.cpus().iter().map(|c| c.usage().clamp(0.0, 100.0)).collect();
        if let Some(p) = sys.process(me) {
            (s.own_cpu, s.own_mem) = (p.cpu_usage(), p.memory());
        }
        let all: Vec<(String, bool)> = nets
            .iter()
            .map(|(name, _)| (name.to_string_lossy().into_owned(), hardware(&name.to_string_lossy())))
            .collect();
        let counted = counted(&all);
        s.nets = nets
            .iter()
            .filter(|(name, d)| {
                counted.contains(&name.to_string_lossy().as_ref()) && d.total_received() + d.total_transmitted() > 0
            })
            .map(|(name, d)| pb::HostNet {
                name: name.to_string_lossy().into_owned(),
                rx_bps: d.received() as f64 * 8.0 / dt,
                tx_bps: d.transmitted() as f64 * 8.0 / dt,
                link_bps: d.receive_link_speed().or(d.transmit_link_speed()).unwrap_or(0),
            })
            .collect();
        s.nets.sort_by(|a, b| a.name.cmp(&b.name));
        s.rx_bps = s.nets.iter().map(|n| n.rx_bps).sum();
        s.tx_bps = s.nets.iter().map(|n| n.tx_bps).sum();

        // (no load average from the system: the threads running and those waiting)
        if let Some(waiting) = queue.as_mut().and_then(queue::Queue::read) {
            loads.push(waiting + f64::from(s.cpu) / 100.0 * s.cores.len() as f64, dt);
        }
        if n.is_multiple_of(SLOW_S) {
            sys.refresh_memory();
            (s.mem_used, s.mem_total, s.swap_used, s.swap_total) =
                (sys.used_memory(), sys.total_memory(), sys.used_swap(), sys.total_swap());
            s.mem_pressure = pressure();
            s.load_estimated = loads.get().is_some();
            s.load = match (loads.get(), System::load_average()) {
                (Some(a), _) => a.map(|v| v as f32).to_vec(),
                (None, Ok(l)) => vec![l.one as f32, l.five as f32, l.fifteen as f32],
                (None, Err(_)) => vec![],
            };
        }
        s.disks = h
            .disks
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(at, _)| at.elapsed() < DISKS_STALE)
            .map(|(_, d)| d.clone())
            .unwrap_or_default();
        n += 1;

        let pct = |used: u64, total: u64| if total > 0 { used as f64 / total as f64 * 100.0 } else { f64::NAN };
        let cpu = f64::from(s.cpu);
        let p = Point {
            t_ms: s.time_ms,
            cpu,
            cpu_max: cpu,
            own: f64::from(s.own_cpu),
            rx: s.rx_bps,
            rx_max: s.rx_bps,
            tx: s.tx_bps,
            tx_max: s.tx_bps,
            mem: pct(s.mem_used, s.mem_total),
            load: s.load.first().map_or(f64::NAN, |v| f64::from(*v)),
            disk: s.disks.first().map_or(f64::NAN, |d| pct(d.used, d.total)),
        };
        for pace in h.paces.lock().unwrap().iter_mut() {
            pace.push(p);
        }
        h.now.send_replace(s.clone());
    }
}

#[derive(serde::Deserialize)]
pub struct Span {
    /// Seconds back.
    span: Option<i64>,
}

/// What the computer is, and its figures' past: a column each, to three figures or so (null: not known).
pub async fn history(
    State(app): State<Arc<crate::App>>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    h: HeaderMap,
    Query(q): Query<Span>,
) -> Response {
    if app.access.level(peer, &h) < crate::access::Level::Full {
        return StatusCode::FORBIDDEN.into_response();
    }
    let (step_s, p) = app.host.history(q.span.unwrap_or(300).clamp(60, 86_400));
    let col = |f: fn(&Point) -> f64, to: f64| {
        p.iter().map(|x| Some((f(x) * to).round() / to).filter(|v| v.is_finite())).collect::<Vec<_>>()
    };
    let about = app
        .host
        .about
        .lock()
        .unwrap()
        .as_ref()
        .map(|a| serde_json::json!({ "name": a.name, "os": a.os, "cpu": a.cpu, "cores": a.cores }));
    axum::Json(serde_json::json!({
        "host": about,
        "uptime_s": System::uptime().ok(),
        "step_s": step_s,
        "t": p.iter().map(|x| x.t_ms).collect::<Vec<_>>(),
        "cpu": col(|x| x.cpu, 10.0),
        "cpu_max": col(|x| x.cpu_max, 10.0),
        "own": col(|x| x.own, 10.0),
        "rx": col(|x| x.rx, 1.0),
        "rx_max": col(|x| x.rx_max, 1.0),
        "tx": col(|x| x.tx, 1.0),
        "tx_max": col(|x| x.tx_max, 1.0),
        "mem": col(|x| x.mem, 10.0),
        "load": col(|x| x.load, 100.0),
        "disk": col(|x| x.disk, 100.0),
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t_ms: i64, cpu: f64) -> Point {
        Point {
            t_ms,
            cpu,
            cpu_max: cpu,
            own: 5.0,
            rx: cpu * 1e6,
            rx_max: cpu * 1e6,
            tx: 0.0,
            tx_max: 0.0,
            mem: f64::NAN,
            load: 1.0,
            disk: cpu,
        }
    }

    #[test]
    fn the_time_zone_is_a_name_or_nothing() {
        let z = time_zone();
        assert!(z.is_empty() || z == "UTC" || z.contains('/') || z.bytes().all(|b| b.is_ascii_alphanumeric()), "{z}");
    }

    #[test]
    fn a_pace_keeps_means_and_peaks_and_only_so_many() {
        let mut p = Pace::new((10, 3));
        for s in 0..45 {
            p.push(at(s * 1000, if s == 13 { 90.0 } else { 10.0 }));
        }
        // 0–9 gone (three kept), 10–19, 20–29, 30–39, and 40–44 in hand.
        let got = p.since(0);
        assert_eq!(got.iter().map(|x| x.t_ms).collect::<Vec<_>>(), [14_500, 24_500, 34_500, 42_000]);
        assert_eq!((got[0].cpu, got[0].cpu_max, got[0].rx_max), (18.0, 90.0, 90.0e6));
        assert!(got[0].mem.is_nan(), "not known stays so");
        assert_eq!(p.since(30_000).len(), 2);
        // The disks: as last measured, not a mean.
        p.push(at(45_000, 50.0));
        assert_eq!(p.since(40_000)[0].disk, 50.0);
    }

    #[test]
    fn a_clock_set_back_leaves_no_points_from_the_future() {
        let mut p = Pace::new((1, 600));
        for s in 100..110 {
            p.push(at(s * 1000, 1.0));
        }
        p.push(at(105_000, 2.0));
        p.push(at(106_000, 2.0));
        let t: Vec<i64> = p.since(0).iter().map(|x| x.t_ms / 1000).collect();
        assert_eq!(t, [100, 101, 102, 103, 104, 105, 106]);
    }

    #[test]
    fn the_paces_cover_their_spans() {
        assert_eq!(PACES.map(|(s, n)| s * n as i64), [600, 3600, 86_400]);
    }

    #[test]
    fn load_averages_as_unix_keeps_them() {
        let mut l = Loads::default();
        assert_eq!(l.get(), None);
        // A busy moment at the start is soon only a moment, in the long averages too.
        l.push(100.0, 1.0);
        for _ in 0..99 {
            l.push(0.0, 1.0);
        }
        let a = l.get().unwrap();
        assert!(a[0] < 0.5 && a[1] < 1.0 && (0.9..1.0).contains(&a[2]), "{a:?}");
        // Long after, as the kernels': 1 − 1/e of the way in one time constant.
        for _ in 0..20_000 {
            l.push(0.0, 1.0);
        }
        for _ in 0..60 {
            l.push(4.0, 1.0);
        }
        let a = l.get().unwrap();
        assert!((a[0] - 4.0 * (1.0 - (-1.0f64).exp())).abs() < 1e-6, "{a:?}");
        assert!((a[1] - 4.0 * (1.0 - (-0.2f64).exp())).abs() < 1e-6 && a[2] < a[1], "{a:?}");
    }

    #[test]
    fn the_hardware_is_counted_once() {
        for (os, name, out) in [
            ("macos", "en0", false),
            ("macos", "en10", false),
            ("macos", "utun3", true),
            ("macos", "bridge0", true),
            ("macos", "awdl0", true),
            ("macos", "lo0", true),
            ("macos", "enx", true),
            ("linux", "eth0", false),
            ("linux", "enp3s0", false),
            ("linux", "wlan0", false),
            ("linux", "lo", true),
            ("linux", "docker0", true),
            ("linux", "veth12ab", true),
            ("linux", "br-3f", true),
            ("linux", "wg0", true),
            ("windows", "Ethernet", false),
            ("windows", "Wi-Fi", false),
            ("windows", "vEthernet (WSL)", true),
            ("windows", "Loopback Pseudo-Interface 1", true),
            ("windows", "Local Area Connection* 2", true),
        ] {
            assert_eq!(made_up(os, name), out, "{os} {name}");
        }
        let all = |v: &[(&str, bool)]| v.iter().map(|(n, h)| (n.to_string(), *h)).collect::<Vec<_>>();
        assert_eq!(counted(&all(&[("eth0", true), ("docker0", false), ("lo", false)])), ["eth0"]);
        // (in a container no interface is hardware)
        assert_eq!(counted(&all(&[("eth0", false), ("lo", false)])), ["eth0"]);
    }

    #[test]
    fn the_disk_a_path_is_on() {
        let m: Vec<PathBuf> = ["/", "/home", "/home/nas"].iter().map(PathBuf::from).collect();
        assert_eq!(mount_of(Path::new("/home/me/.local"), &m), Some(&m[1]));
        assert_eq!(mount_of(Path::new("/homework"), &m), Some(&m[0]));
        assert_eq!(mount_of(Path::new("/home/nas/x"), &m), Some(&m[2]));
        assert_eq!(mount_of(Path::new("/x"), &m[1..]), None);
    }

    /// Twenty seconds of this computer's figures, to hold against its own tools'.
    #[test]
    #[ignore = "to be read beside the system's own figures"]
    fn this_computer_for_a_while() {
        let h = Host::start(std::env::temp_dir());
        for _ in 0..20 {
            std::thread::sleep(Duration::from_secs(1));
            let s = h.now.borrow().clone();
            println!(
                "cpu {:.1} own {:.1} rx {:.1} tx {:.1} Mb/s mem {:.2} GiB load {:?}",
                s.cpu,
                s.own_cpu,
                s.rx_bps / 1e6,
                s.tx_bps / 1e6,
                s.mem_used as f64 / 1_073_741_824.0,
                s.load
            );
        }
    }

    /// This computer's own, whatever it is: measured, and sane.
    #[test]
    fn this_computer_measured() {
        let h = Host::start(std::env::temp_dir());
        let t0 = Instant::now();
        while h.now.borrow().time_ms == 0 || h.now.borrow().disks.is_empty() || h.history(60).1.len() < 2 {
            assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", h.now.borrow());
            std::thread::sleep(Duration::from_millis(100));
        }
        let s = h.now.borrow().clone();
        assert!((0.0..=100.0).contains(&s.cpu) && !s.cores.is_empty() && s.own_mem > 0, "{s:?}");
        assert!(s.mem_used > 0 && s.mem_used <= s.mem_total, "{s:?}");
        assert!(s.disks[0].data && s.disks[0].used <= s.disks[0].total && s.disks[0].total > 0, "{s:?}");
        assert!(s.load.len() == 3 && s.load.iter().all(|l| *l >= 0.0), "{s:?}");
        assert_eq!(s.load_estimated, cfg!(windows));
        assert!(cfg!(not(target_os = "macos")) || [1, 2, 4].contains(&s.mem_pressure), "{s:?}");
        let a = h.about.lock().unwrap();
        assert_eq!(a.as_ref().unwrap().cores, s.cores.len());
        println!("{s:#?} {:?} {:?}", a.as_ref().unwrap().os, a.as_ref().unwrap().cpu);
    }
}
