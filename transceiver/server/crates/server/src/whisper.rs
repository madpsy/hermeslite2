//! The speech models for the pages' transcription (Whisper, run in the browser as WebAssembly): not in the build (60
//! and 32 MB), but downloaded by the server the first time one is asked for, checked against the size and SHA-256
//! pinned here, and kept beside the database (`whisper/`), so after that no internet is needed, by any page. One
//! download at a time, followed by every page that asks. On a computer that never has internet, the files can be put
//! in that folder by hand: they're checked the same way.

use parking_lot::Mutex;
use serde::Serialize;
use sha2::Digest;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// A model file: where it's from (a commit, not a branch: it can't change under us), and what it must be.
#[derive(Debug, Clone)]
pub struct Pin {
    pub id: &'static str,
    pub label: &'static str,
    pub file: &'static str,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

/// Every transcription also needs this one: where there's speech at all (Silero VAD).
const VAD: &str = "vad";

/// whisper.cpp's own conversions of OpenAI's multilingual models (q5_1), and Silero VAD's: the ones UberSDR pins.
fn pins() -> Vec<Pin> {
    let p = |id, label, file, url: &str, size, sha256: &str| Pin { id, label, file, url: url.into(), size, sha256: sha256.into() };
    vec![
        p(
            "base",
            "Base",
            "ggml-base-q5_1.bin",
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base-q5_1.bin",
            59_707_625,
            "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
        ),
        p(
            "tiny",
            "Tiny",
            "ggml-tiny-q5_1.bin",
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny-q5_1.bin",
            32_152_673,
            "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7",
        ),
        p(
            VAD,
            "Voice activity",
            "ggml-silero-v6.2.0.bin",
            "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin",
            885_098,
            "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
        ),
    ]
}

/// A download with nothing arriving for this long has failed.
const STALLED: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    pub size: u64,
    pub installed: bool,
    /// Where a page reads it (the file's hash in it: what's there never changes).
    pub url: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct JobView {
    pub id: &'static str,
    pub received: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Status {
    pub models: Vec<Model>,
    pub vad: Model,
    pub job: Option<JobView>,
    /// Why the last download failed (None: it didn't, or another has been asked for since).
    pub error: Option<String>,
    /// Where the models are kept, for putting them there by hand.
    pub dir: String,
}

struct Job {
    n: u64,
    id: &'static str,
    received: u64,
    total: u64,
    moved: Instant,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Inner {
    job: Option<Job>,
    error: Option<String>,
    next: u64,
    /// Files found to be what they should be: not read through again unless they change.
    good: HashMap<PathBuf, (u64, Option<SystemTime>)>,
}

pub struct Whisper {
    dir: PathBuf,
    pins: Vec<Pin>,
    inner: Mutex<Inner>,
}

fn hex(h: impl AsRef<[u8]>) -> String {
    h.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn file_sha(p: &Path) -> Option<String> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match f.read(&mut buf).ok()? {
            0 => return Some(hex(h.finalize())),
            n => h.update(&buf[..n]),
        }
    }
}

fn http_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(c) => format!("the models' site answered HTTP {c}"),
        ureq::Error::Timeout(_) => "the models' site didn't answer in time".into(),
        ureq::Error::HostNotFound => "the models' site wasn't found: the server needs the internet once, to download the speech model".into(),
        ureq::Error::ConnectionFailed => "couldn't connect to the models' site: the server needs the internet once, to download the speech model".into(),
        _ => "couldn't reach the models' site".into(),
    }
}

impl Whisper {
    pub fn new(dir: PathBuf) -> Whisper {
        // (what a download cut off by the server's end left behind)
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if e.path().extension().is_some_and(|x| x == "part") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        Whisper::with(dir, pins())
    }

    fn with(dir: PathBuf, pins: Vec<Pin>) -> Whisper {
        Whisper { dir, pins, inner: Mutex::default() }
    }

    fn pin(&self, id: &str) -> Option<&Pin> {
        self.pins.iter().find(|p| p.id == id)
    }

    /// The pinned file, if it's here and is what it should be.
    fn have(&self, p: &Pin) -> Option<PathBuf> {
        let path = self.dir.join(p.file);
        let m = std::fs::metadata(&path).ok().filter(|m| m.is_file() && m.len() == p.size)?;
        let key = (m.len(), m.modified().ok());
        if self.inner.lock().good.get(&path) == Some(&key) {
            return Some(path);
        }
        if file_sha(&path)? != p.sha256 {
            return None;
        }
        self.inner.lock().good.insert(path.clone(), key);
        Some(path)
    }

    /// The file with this SHA-256, if it's one of ours and here.
    pub fn file(&self, sha256: &str) -> Option<PathBuf> {
        self.have(self.pins.iter().find(|p| p.sha256 == sha256)?)
    }

    pub fn status(&self) -> Status {
        let m = |p: &Pin| Model { id: p.id, label: p.label, size: p.size, installed: self.have(p).is_some(), url: format!("/api/whisper/model/{}", p.sha256) };
        let vad = m(self.pin(VAD).expect("the voice activity model is pinned"));
        let models = self.pins.iter().filter(|p| p.id != VAD).map(m).collect();
        let mut i = self.inner.lock();
        // (a connection that has gone quiet: given up on, its thread left to find out by itself)
        if i.job.as_ref().is_some_and(|j| j.moved.elapsed() > STALLED) {
            if let Some(j) = i.job.take() {
                j.cancel.store(true, Ordering::Relaxed);
            }
            i.error = Some("The download stopped arriving. Try again.".into());
        }
        let job = i.job.as_ref().map(|j| JobView { id: j.id, received: j.received, total: j.total });
        Status { models, vad, job, error: i.error.clone(), dir: self.dir.display().to_string() }
    }

    /// Download a model (and the voice activity one, if it isn't here). One already running for it goes on; one for
    /// another is refused. Nothing to do when both are here.
    pub fn start(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let pin = self.pin(id).filter(|p| p.id != VAD).ok_or_else(|| format!("there is no speech model called {id}"))?;
        // (a stalled one given up on first)
        let _ = self.status();
        let want: Vec<Pin> = [self.pin(VAD), Some(pin)].into_iter().flatten().filter(|p| self.have(p).is_none()).cloned().collect();
        let cancel = Arc::new(AtomicBool::new(false));
        let n = {
            let mut i = self.inner.lock();
            if let Some(j) = &i.job {
                return if j.id == pin.id { Ok(()) } else { Err("another speech model is downloading: try again when it's done".into()) };
            }
            i.error = None;
            if want.is_empty() {
                return Ok(());
            }
            i.next += 1;
            let n = i.next;
            i.job = Some(Job { n, id: pin.id, received: 0, total: want.iter().map(|p| p.size).sum(), moved: Instant::now(), cancel: cancel.clone() });
            n
        };
        tracing::info!("speech model {}: downloading to {}", pin.label, self.dir.display());
        let me = self.clone();
        let label = pin.label;
        let spawned = std::thread::Builder::new().name("whisper-get".into()).spawn(move || {
            let r = want.iter().try_for_each(|p| me.fetch(p, n, &cancel));
            // (cancelled, or given up on: not this job's to say any more)
            let mut i = me.inner.lock();
            if i.job.as_ref().is_none_or(|j| j.n != n) {
                return;
            }
            i.job = None;
            match r {
                Ok(()) => tracing::info!("speech model {label}: here"),
                Err(e) => {
                    tracing::warn!("speech model {label}: {e}");
                    i.error = Some(e);
                }
            }
        });
        if spawned.is_err() {
            self.inner.lock().job = None;
            return Err("the download couldn't start".into());
        }
        Ok(())
    }

    pub fn cancel(&self) {
        if let Some(j) = self.inner.lock().job.take() {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// One file: to a name of its own while it arrives, checked, then put in its place whole.
    fn fetch(&self, p: &Pin, n: u64, cancel: &AtomicBool) -> Result<(), String> {
        let disk = |e: std::io::Error| format!("the speech model couldn't be kept in {}: {e}", self.dir.display());
        std::fs::create_dir_all(&self.dir).map_err(disk)?;
        let part = self.dir.join(format!("{}.{}.{n}.part", p.file, std::process::id()));
        let r = self.arrive(p, n, cancel, &part).and_then(|()| std::fs::rename(&part, self.dir.join(p.file)).map_err(disk));
        if r.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        r
    }

    fn arrive(&self, p: &Pin, n: u64, cancel: &AtomicBool, part: &Path) -> Result<(), String> {
        let disk = |e: std::io::Error| format!("the speech model couldn't be kept in {}: {e}", self.dir.display());
        // (no limit on the whole: it's 60 MB, over whatever the line is; a stall is `status`'s to notice)
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut r = agent.get(&p.url).call().map_err(http_err)?;
        let mut body = r.body_mut().as_reader();
        let mut out = std::fs::File::create(part).map_err(disk)?;
        let mut h = sha2::Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        let mut got = 0u64;
        loop {
            let k = body.read(&mut buf).map_err(|_| "The download was cut short. Try again.".to_string())?;
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            if k == 0 {
                break;
            }
            got += k as u64;
            if got > p.size {
                return Err("The download was larger than the model should be, so it was thrown away.".into());
            }
            h.update(&buf[..k]);
            out.write_all(&buf[..k]).map_err(disk)?;
            let mut i = self.inner.lock();
            if let Some(j) = i.job.as_mut().filter(|j| j.n == n) {
                j.received += k as u64;
                j.moved = Instant::now();
            }
        }
        if got != p.size {
            return Err(format!("The download stopped short ({got} of {} bytes). Try again.", p.size));
        }
        if hex(h.finalize()) != p.sha256 {
            return Err("The download did not match the model it should be, so it was thrown away. Try again.".into());
        }
        out.sync_all().map_err(disk)
    }
}

pub mod api {
    use crate::App;
    use crate::access::{self, Level};
    use axum::Json;
    use axum::extract::{ConnectInfo, Path, Request, State};
    use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;
    use std::sync::Arc;

    async fn status(app: Arc<App>) -> Response {
        // (a file's first look reads it through)
        match tokio::task::spawn_blocking(move || app.whisper.status()).await {
            Ok(s) => ([(header::CACHE_CONTROL, "no-store")], Json(s)).into_response(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }

    /// The models: which are here, and the download running.
    pub async fn get(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
        if app.access.level(peer, &h) < Level::Listen {
            return StatusCode::FORBIDDEN.into_response();
        }
        status(app).await
    }

    /// Download one: `{"id": "base"}`. From whoever may listen: what's fetched is fixed.
    pub async fn download(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, Json(v): Json<serde_json::Value>) -> Response {
        if app.access.level(peer, &h) < Level::Listen || !access::same_origin(&h) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let id = v["id"].as_str().unwrap_or_default().to_string();
        let a2 = app.clone();
        match tokio::task::spawn_blocking(move || a2.whisper.start(&id)).await {
            Ok(Ok(())) => status(app).await,
            Ok(Err(e)) => (StatusCode::CONFLICT, Json(serde_json::json!({ "error": e }))).into_response(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }

    pub async fn cancel(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap) -> Response {
        if app.access.level(peer, &h) < Level::Listen || !access::same_origin(&h) {
            return StatusCode::FORBIDDEN.into_response();
        }
        app.whisper.cancel();
        status(app).await
    }

    /// A model, by its SHA-256 (so a browser may keep it for good).
    pub async fn model(State(app): State<Arc<App>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(sha): Path<String>, req: Request) -> Response {
        if app.access.level(peer, req.headers()) < Level::Listen {
            return StatusCode::FORBIDDEN.into_response();
        }
        let Ok(Some(path)) = tokio::task::spawn_blocking(move || app.whisper.file(&sha)).await else {
            return (StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-store")], "the speech model isn't on the server").into_response();
        };
        match tower_http::services::ServeFile::new(path).try_call(req).await {
            Ok(r) => {
                let ok = r.status().is_success() || r.status() == StatusCode::NOT_MODIFIED;
                let mut r = r.into_response();
                r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(if ok { "private, max-age=31536000, immutable" } else { "no-store" }));
                r
            }
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hl2trx-whisper-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// A site answering each path with what it's given (and, for "slow", a piece, then nothing until told).
    fn site(files: Vec<(&'static str, Vec<u8>)>, hold: Option<Arc<AtomicBool>>) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let a2 = asked.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let mut b = [0u8; 4096];
                let n = s.read(&mut b).unwrap_or(0);
                let req = String::from_utf8_lossy(&b[..n]).into_owned();
                let path = req.split(' ').nth(1).unwrap_or("").trim_start_matches('/').to_string();
                a2.lock().push(path.clone());
                let Some((_, body)) = files.iter().find(|(f, _)| *f == path) else {
                    let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                };
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                let half = body.len() / 2;
                let _ = s.write_all(&body[..half]);
                while hold.as_ref().is_some_and(|h| h.load(Ordering::Relaxed)) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let _ = s.write_all(&body[half..]);
            }
        });
        (base, asked)
    }

    fn pin(id: &'static str, base: &str, body: &[u8]) -> Pin {
        Pin { id, label: id, file: id, url: format!("{base}/{id}"), size: body.len() as u64, sha256: hex(sha2::Sha256::digest(body)) }
    }

    fn until(w: &Arc<Whisper>, f: impl Fn(&Status) -> bool) -> Status {
        for _ in 0..1000 {
            let s = w.status();
            if f(&s) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never: {:?}", w.status());
    }

    #[test]
    fn the_pins_are_whole() {
        let p = pins();
        assert_eq!(p.iter().map(|p| p.id).collect::<Vec<_>>(), ["base", "tiny", "vad"]);
        for p in &p {
            assert_eq!(p.sha256.len(), 64, "{}", p.id);
            let commit = p.url.split("/resolve/").nth(1).and_then(|s| s.split('/').next()).unwrap();
            assert!(commit.len() == 40 && commit.chars().all(|c| c.is_ascii_hexdigit()), "{}: pinned to a commit", p.id);
            assert!(p.url.ends_with(p.file));
        }
    }

    #[test]
    fn a_model_is_fetched_once_with_the_voice_activity_one_and_stays() {
        let (base, tiny, vad) = (vec![1u8; 300_000], vec![2u8; 5000], vec![3u8; 700]);
        let (url, asked) = site(vec![("base", base.clone()), ("tiny", tiny.clone()), ("vad", vad.clone())], None);
        let d = dir("once");
        let pins = vec![pin("base", &url, &base), pin("tiny", &url, &tiny), pin("vad", &url, &vad)];
        let w = Arc::new(Whisper::with(d.clone(), pins.clone()));
        let s = w.status();
        assert!(s.models.iter().all(|m| !m.installed) && !s.vad.installed && s.job.is_none());
        assert!(w.file(&pins[0].sha256).is_none());
        w.start("base").unwrap();
        let s = until(&w, |s| s.job.is_none());
        assert_eq!(s.error, None);
        assert!(s.models[0].installed && !s.models[1].installed && s.vad.installed);
        assert_eq!(std::fs::read(w.file(&pins[0].sha256).unwrap()).unwrap(), base);
        assert_eq!(s.models[0].url, format!("/api/whisper/model/{}", pins[0].sha256));
        // here already: nothing asked for
        w.start("base").unwrap();
        assert!(w.status().job.is_none());
        // the other: without the voice activity one again
        w.start("tiny").unwrap();
        until(&w, |s| s.models[1].installed && s.job.is_none());
        assert_eq!(*asked.lock(), ["vad", "base", "tiny"]);
        // a new server finds them, and nothing is left of the downloads
        let again = Arc::new(Whisper::with(d.clone(), pins));
        assert!(again.status().models.iter().all(|m| m.installed));
        let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["base", "tiny", "vad"]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_wrong_short_long_or_missing_download_is_thrown_away_and_said() {
        let good = vec![7u8; 4000];
        let vad = vec![3u8; 70];
        for (name, sent, says) in [
            ("wrong", Some(vec![8u8; 4000]), "did not match"),
            ("short", Some(vec![7u8; 100]), "stopped short (100 of 4000"),
            ("long", Some(vec![7u8; 5000]), "larger than"),
            ("gone", None, "HTTP 404"),
        ] {
            let mut files = vec![("vad", vad.clone())];
            files.extend(sent.map(|s| ("base", s)));
            let (url, _) = site(files, None);
            let d = dir(name);
            let w = Arc::new(Whisper::with(d.clone(), vec![pin("base", &url, &good), pin("vad", &url, &vad)]));
            w.start("base").unwrap();
            let s = until(&w, |s| s.job.is_none());
            assert!(s.error.as_deref().is_some_and(|e| e.contains(says)), "{name}: {:?}", s.error);
            assert!(!s.models[0].installed, "{name}");
            assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "{name}: only the voice activity model is kept");
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn one_download_at_a_time_followed_by_all_and_cancelled() {
        let hold = Arc::new(AtomicBool::new(true));
        let (body, vad) = (vec![9u8; 200_000], vec![3u8; 70]);
        let (url, asked) = site(vec![("base", body.clone()), ("tiny", body.clone())], Some(hold.clone()));
        let d = dir("cancel");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("vad"), &vad).unwrap();
        let w = Arc::new(Whisper::with(d.clone(), vec![pin("base", &url, &body), pin("tiny", &url, &body), pin("vad", &url, &vad)]));
        assert!(w.start("vad").is_err() && w.start("huge").is_err());
        w.start("base").unwrap();
        let s = until(&w, |s| s.job.as_ref().is_some_and(|j| j.received > 0));
        assert_eq!(s.job.as_ref().map(|j| (j.id, j.total)), Some(("base", 200_000)), "the voice activity model was here already");
        assert!(w.start("base").is_ok(), "joined");
        assert!(w.start("tiny").is_err());
        assert_eq!(asked.lock().len(), 1);
        w.cancel();
        let s = w.status();
        assert!(s.job.is_none() && s.error.is_none());
        hold.store(false, Ordering::Relaxed);
        for _ in 0..1000 {
            if std::fs::read_dir(&d).unwrap().count() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "nothing left of it");
        assert!(!w.status().models[0].installed);
        // and asked for again, it comes
        w.start("base").unwrap();
        until(&w, |s| s.models[0].installed && s.job.is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_file_put_there_by_hand_is_used_only_if_its_the_right_one() {
        let (body, vad) = (vec![5u8; 1000], vec![3u8; 70]);
        let d = dir("hand");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("base"), vec![6u8; 1000]).unwrap();
        std::fs::write(d.join("vad"), &vad).unwrap();
        let w = Whisper::with(d.clone(), vec![pin("base", "", &body), pin("vad", "", &vad)]);
        assert!(!w.status().models[0].installed && w.status().vad.installed);
        std::fs::write(d.join("base"), &body).unwrap();
        assert!(w.status().models[0].installed);
        // changed under us: looked at again
        std::fs::write(d.join("base"), &body[..10]).unwrap();
        assert!(!w.status().models[0].installed);
        let _ = std::fs::remove_dir_all(d);
    }
}
