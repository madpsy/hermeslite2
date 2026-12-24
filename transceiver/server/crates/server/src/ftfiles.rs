//! What a session's FT8, FT4, FT2 and FST4 decoders heard, and what it sent, kept in files as WSJT-X keeps them: a line each in
//! ALL.TXT, split by month (`2026-12-ALL.TXT`), and the audio of each period (12 kHz, 16-bit, mono) as
//! `YYMMDD_HHMMSS.wav`. Off until asked for: the session's setting (`SETTINGS_KEY`), read here at each cycle.
//!
//! In `decodes/` beside the database, a folder a session (its name and the start of its id: found again by the latter
//! when it's renamed), the audio in `save/` in it, a folder a dial (two receivers' periods have the same names). The
//! audio is kept under the session's limit, the oldest removed first; the text is never removed.
//!
//! The pages decode, and more than one may decode the same receiver, or send a cycle again: a message is written
//! once a cycle.
//!
//! - `GET /api/sessions/{id}/ft-files`: `{dir, all: [{name, bytes}], wav: {files, bytes, limit, last: [{path, bytes}]},
//!   error}`; `GET …/ft-files/all/{name}` one month's file, `GET …/ft-files/wav/{dial}/{name}` one period's audio.
//! - `POST …/ft-files/wav?period=<ms>&mode=FT8|FT4|FT2|FST4-60&dial=<Hz>[&dx=CALL&dxgrid=GRID]` a period's audio (16-bit little endian).
//! - `DELETE …/ft-files/wav`: every period's audio removed.

use crate::App;
use crate::report::calls::{OwnCalls, extract_sender};
use crate::report::{Cycle, FtHeard};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The session's setting, as its pages write it (engine/ftfiles.ts): `{"all": bool, "wav": "off"|"decodes"|"all",
/// "mb": n}`, off unless it says so.
pub const SETTINGS_KEY: &str = "hl2trx.ftFiles";
/// The audio kept at most, MB (10^6): the setting's range, and without one.
const MB: (u64, u64) = (50, 100_000);
const DEFAULT_MB: u64 = 1_000;
/// A cycle's messages are remembered this long (a page sending it again is not written twice).
const SEEN_KEEP: Duration = Duration::from_secs(2 * 3600);
const RATE: u32 = 12_000;
const EOL: &str = if cfg!(windows) { "\r\n" } else { "\n" };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wav {
    Off,
    /// Periods with decodes in them.
    Decodes,
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub all: bool,
    pub wav: Wav,
    /// The audio's limit, bytes.
    pub limit: u64,
}

impl Config {
    pub fn parse(json: Option<&str>) -> Config {
        let v: serde_json::Value = json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
        Config {
            all: v.get("all").and_then(|x| x.as_bool()).unwrap_or(false),
            wav: match v.get("wav").and_then(|x| x.as_str()) {
                Some("decodes") => Wav::Decodes,
                Some("all") => Wav::All,
                _ => Wav::Off,
            },
            limit: v.get("mb").and_then(|x| x.as_u64()).unwrap_or(DEFAULT_MB).clamp(MB.0, MB.1) * 1_000_000,
        }
    }
}

fn utc(ms: i64) -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000)).unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
}

/// "YYMMDD_HHMMSS" (UTC), as WSJT-X stamps its lines and names its files.
pub fn stamp(ms: i64) -> String {
    let t = utc(ms);
    format!(
        "{:02}{:02}{:02}_{:02}{:02}{:02}",
        t.year().rem_euclid(100),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

/// The month's file: "2026-12-ALL.TXT", by the line's own time.
pub fn month_file(ms: i64) -> String {
    let t = utc(ms);
    format!("{:04}-{:02}-ALL.TXT", t.year(), u8::from(t.month()))
}

fn is_month_file(name: &str) -> bool {
    let b = name.as_bytes();
    name.len() == 15
        && name.ends_with("-ALL.TXT")
        && b[4] == b'-'
        && b[..4].iter().chain(&b[5..7]).all(u8::is_ascii_digit)
}

fn is_wav(name: &str) -> bool {
    let b = name.as_bytes();
    name.len() == 17 && name.ends_with(".wav") && b[6] == b'_' && b[..6].iter().chain(&b[7..13]).all(u8::is_ascii_digit)
}

/// A decode's line, as WSJT-X writes one (jt9's `i4,f5.1,i5`, the message in 37 columns, its '?' in the last of them
/// where jt9 is unsure, then its a-priori type), its spaces at the end left off.
pub fn rx_line(period_ms: i64, dial_hz: f64, mode: &str, d: &FtHeard) -> String {
    let mut m: Vec<char> = d.message.chars().take(37).collect();
    m.resize(37, ' ');
    if d.low_confidence && d.ap != 0 {
        m[36] = '?';
    }
    let m: String = m.into_iter().collect();
    let ap = if d.ap != 0 { format!("a{}", d.ap) } else { String::new() };
    let l = format!(
        "{}{:10.3} Rx {:<6}{:4}{:5.1}{:5} {m} {ap}",
        stamp(period_ms),
        dial_hz / 1e6,
        mode,
        d.snr,
        d.dt,
        (d.freq as f64).round() as i64
    );
    l.trim_end().to_string()
}

/// A transmission's line, as WSJT-X writes one: its time that of its start.
pub fn tx_line(at_ms: i64, dial_hz: f64, mode: &str, audio_hz: f32, message: &str) -> String {
    let l = format!(
        "{}{:10.3} Tx {:<6}   0  0.0{:5} {message}",
        stamp(at_ms),
        dial_hz / 1e6,
        mode,
        (audio_hz as f64).round() as i64
    );
    l.trim_end().to_string()
}

/// Lines added to a file: all of them, or (a full disk) none.
fn append(path: &Path, text: &str) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    let was = f.metadata()?.len();
    let r = f.write_all(text.as_bytes()).and_then(|()| f.sync_data());
    if r.is_err() {
        let _ = f.set_len(was);
    }
    r
}

/// What a period's WAV says of itself (WSJT-X's LIST INFO: the station, the mode, the dial, the station worked).
pub struct WavInfo<'a> {
    pub call: &'a str,
    pub grid: &'a str,
    pub mode: &'a str,
    pub dial_hz: f64,
    pub dx: &'a str,
    pub dx_grid: &'a str,
    pub written_ms: i64,
}

/// A 12 kHz 16-bit mono WAV of `pcm` (little endian already): the sound at byte 44, where simple readers take it, its
/// description after.
pub fn wav(pcm: &[u8], i: &WavInfo) -> Vec<u8> {
    let t = utc(i.written_ms);
    let list: Vec<(&[u8; 4], String)> = vec![
        (b"ISRC", format!("{}; {}", i.call, i.grid)),
        (b"ISFT", format!("hl2trx {}", env!("CARGO_PKG_VERSION"))),
        (
            b"ICRD",
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
                t.year(),
                u8::from(t.month()),
                t.day(),
                t.hour(),
                t.minute(),
                t.second(),
                i.written_ms.rem_euclid(1000)
            ),
        ),
        (b"ICMT", format!("Mode={}; Freq={:.6}; DXCall={}; DXGrid={}", i.mode, i.dial_hz / 1e6, i.dx, i.dx_grid)),
    ];
    let mut info = b"INFO".to_vec();
    for (id, text) in list {
        let mut b = text.into_bytes();
        b.push(0);
        info.extend_from_slice(id);
        info.extend_from_slice(&(b.len() as u32).to_le_bytes());
        info.extend_from_slice(&b);
        if b.len() % 2 == 1 {
            info.push(0);
        }
    }
    let mut out = Vec::with_capacity(44 + pcm.len() + 8 + info.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + pcm.len() + 8 + info.len()) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // (PCM)
    out.extend_from_slice(&1u16.to_le_bytes()); // (mono)
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(pcm);
    out.extend_from_slice(b"LIST");
    out.extend_from_slice(&(info.len() as u32).to_le_bytes());
    out.extend_from_slice(&info);
    out
}

/// A session's audio files, the oldest first (by the period, then the folder), and their bytes: read once from the
/// disk, then kept.
#[derive(Default)]
struct Saved {
    files: BTreeMap<(String, String), u64>,
    bytes: u64,
}

impl Saved {
    fn read(save: &Path) -> Saved {
        let mut s = Saved::default();
        for d in std::fs::read_dir(save).into_iter().flatten().flatten() {
            let dial = d.file_name().to_string_lossy().into_owned();
            for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                if let (true, Ok(m)) = (is_wav(&name), f.metadata()) {
                    s.add(&dial, &name, m.len());
                }
            }
        }
        s
    }

    fn add(&mut self, dial: &str, name: &str, bytes: u64) {
        let was = self.files.insert((name.into(), dial.into()), bytes).unwrap_or(0);
        self.bytes = self.bytes - was + bytes;
    }

    /// The oldest removed (one gone already is as good). False: none left, or it won't go.
    fn drop_oldest(&mut self, save: &Path) -> bool {
        let Some(((name, dial), bytes)) = self.files.pop_first() else { return false };
        self.bytes -= bytes;
        let dir = save.join(&dial);
        match std::fs::remove_file(dir.join(&name)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!("{}: {e}", dir.join(&name).display());
                return false;
            }
        }
        // (its dial's folder, once empty)
        let _ = std::fs::remove_dir(dir);
        true
    }

    fn trim(&mut self, save: &Path, limit: u64) {
        while self.bytes > limit && self.drop_oldest(save) {}
    }
}

type CycleKey = (String, i64, i64);

#[derive(Default)]
struct Session {
    seen: HashMap<CycleKey, (Instant, HashSet<String>)>,
    /// The transmission last written, and its text (one line each time what's on the air changes, as WSJT-X's).
    sent: (u32, String),
    saved: Option<Saved>,
    /// Why the last write failed ("" it didn't).
    error: String,
}

pub struct FtFiles {
    root: PathBuf,
    sessions: Mutex<HashMap<String, Session>>,
}

/// Whose files: the session's id, and its name (for the folder).
#[derive(Clone, Copy)]
pub struct Who<'a> {
    pub id: &'a str,
    pub name: &'a str,
}

fn why(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::StorageFull => "the server's disk is full".into(),
        std::io::ErrorKind::PermissionDenied => "the server may not write there".into(),
        _ => e.to_string(),
    }
}

impl FtFiles {
    pub fn new(root: PathBuf) -> FtFiles {
        FtFiles { root, sessions: Mutex::default() }
    }

    fn all(&self) -> MutexGuard<'_, HashMap<String, Session>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A session's folder: the one its id is on already, whatever its name was then, else a new one's path.
    pub fn dir(&self, who: Who) -> PathBuf {
        let tail: String = who.id.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
        let end = format!("-{tail}");
        for d in std::fs::read_dir(&self.root).into_iter().flatten().flatten() {
            if d.file_name().to_string_lossy().ends_with(&end) && d.path().is_dir() {
                return d.path();
            }
        }
        let name: String = who.name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(32).collect();
        self.root.join(format!("{name}{end}"))
    }

    /// A write's outcome, kept for the page to show; said once in the log.
    fn outcome(s: &mut Session, what: &Path, r: &std::io::Result<()>) {
        let error = r.as_ref().err().map(why).unwrap_or_default();
        if !error.is_empty() && error != s.error {
            tracing::warn!("{}: {error}", what.display());
        }
        s.error = error;
    }

    /// A decoder's cycle, its messages not written yet (nor `own`: this station's own signal heard back).
    pub fn heard(&self, who: Who, c: &Cycle, own: &OwnCalls) {
        if !matches!(c.mode.as_str(), "FT8" | "FT4" | "FT2" | "FST4") || c.ft.is_empty() || !c.dial_hz.is_finite() {
            return;
        }
        let mut all = self.all();
        let s = all.entry(who.id.to_string()).or_default();
        let now = Instant::now();
        s.seen.retain(|_, (t, _)| now.duration_since(*t) < SEEN_KEEP);
        let key = (c.mode.clone(), c.dial_hz.round() as i64, c.period_ms);
        let seen = s.seen.get(&key).map(|x| &x.1);
        let mut fresh = HashSet::new();
        let mut text = String::new();
        for d in &c.ft {
            if d.message.trim().is_empty()
                || d.message.chars().any(char::is_control)
                || seen.is_some_and(|m| m.contains(&d.message))
                || own.has(&extract_sender(&d.message).call)
                || !fresh.insert(d.message.clone())
            {
                continue;
            }
            text += &rx_line(c.period_ms, c.dial_hz, &c.mode, d);
            text += EOL;
        }
        if text.is_empty() {
            return;
        }
        let dir = self.dir(who);
        let path = dir.join(month_file(c.period_ms));
        let r = std::fs::create_dir_all(&dir).and_then(|()| append(&path, &text));
        // (not written: a page sending it again may have better luck)
        if r.is_ok() {
            s.seen.entry(key).or_insert_with(|| (now, HashSet::new())).1.extend(fresh);
        }
        Self::outcome(s, &path, &r);
    }

    /// A transmission on the air (`id` the page's own), or what it sends changed while it is.
    #[allow(clippy::too_many_arguments)]
    pub fn sent(&self, who: Who, id: u32, at_ms: i64, dial_hz: f64, mode: &str, audio_hz: f32, message: &str) {
        let mut all = self.all();
        let s = all.entry(who.id.to_string()).or_default();
        if s.sent.0 == id && s.sent.1 == message {
            return;
        }
        s.sent = (id, message.to_string());
        let dir = self.dir(who);
        let path = dir.join(month_file(at_ms));
        let line = tx_line(at_ms, dial_hz, mode, audio_hz, message) + EOL;
        let r = std::fs::create_dir_all(&dir).and_then(|()| append(&path, &line));
        Self::outcome(s, &path, &r);
    }

    /// A period's audio kept, the oldest making room for it (under `limit`, and on a full disk).
    pub fn save(&self, who: Who, period_ms: i64, dial_hz: f64, bytes: &[u8], limit: u64) -> Result<(), String> {
        let mut all = self.all();
        let s = all.entry(who.id.to_string()).or_default();
        let save = self.dir(who).join("save");
        let mut saved = s.saved.take().unwrap_or_else(|| Saved::read(&save));
        let dial = format!("{:.0}", dial_hz / 1e3);
        let name = format!("{}.wav", stamp(period_ms));
        // (the same period again takes its own place)
        let was = saved.files.get(&(name.clone(), dial.clone())).copied().unwrap_or(0);
        saved.trim(&save, limit.saturating_add(was).saturating_sub(bytes.len() as u64));
        let dir = save.join(&dial);
        let path = dir.join(&name);
        // (written beside, then named: never half a file under a period's name)
        let part = dir.join(format!("{name}.part"));
        let mut r;
        loop {
            r = std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&part, bytes))
                .and_then(|()| std::fs::rename(&part, &path));
            let Err(e) = &r else { break };
            let full = e.kind() == std::io::ErrorKind::StorageFull;
            let _ = std::fs::remove_file(&part);
            if !full || !saved.drop_oldest(&save) {
                break;
            }
        }
        if r.is_ok() {
            saved.add(&dial, &name, bytes.len() as u64);
        }
        s.saved = Some(saved);
        Self::outcome(s, &path, &r);
        r.map_err(|e| why(&e))
    }

    /// Every period's audio removed.
    pub fn clear_audio(&self, who: Who) -> Result<(), String> {
        let mut all = self.all();
        let s = all.entry(who.id.to_string()).or_default();
        s.saved = None;
        match std::fs::remove_dir_all(self.dir(who).join("save")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(why(&e)),
            _ => Ok(()),
        }
    }

    pub fn status(&self, who: Who, limit: u64) -> serde_json::Value {
        let mut all = self.all();
        let s = all.entry(who.id.to_string()).or_default();
        let dir = self.dir(who);
        let save = dir.join("save");
        // (the disk as it is: files may have been taken away by hand)
        let mut saved = Saved::read(&save);
        saved.trim(&save, limit);
        let mut months: Vec<(String, u64)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|f| {
                let n = f.file_name().to_string_lossy().into_owned();
                is_month_file(&n).then(|| (n, f.metadata().map(|m| m.len()).unwrap_or(0)))
            })
            .collect();
        months.sort_by(|a, b| b.cmp(a));
        let v = serde_json::json!({
            "dir": dir.display().to_string(),
            "all": months.iter().map(|(name, bytes)| serde_json::json!({ "name": name, "bytes": bytes })).collect::<Vec<_>>(),
            "wav": {
                "files": saved.files.len(),
                "bytes": saved.bytes,
                "limit": limit,
                "last": saved.files.iter().rev().take(50)
                    .map(|((name, dial), bytes)| serde_json::json!({ "path": format!("{dial}/{name}"), "bytes": bytes }))
                    .collect::<Vec<_>>(),
            },
            "error": s.error,
        });
        s.saved = Some(saved);
        v
    }

    /// The session's gone: its audio with it (the limit has nobody to keep it); its text stays, as a log would.
    pub fn forget(&self, who: Who) {
        let _ = self.clear_audio(who);
        self.all().remove(who.id);
    }
}

/// A cycle a page handed over, for the session's files, if it keeps them.
pub fn cycle(app: &App, id: &str, c: &Cycle, call: &str) {
    if !Config::parse(app.station.db().session_value(id, SETTINGS_KEY).as_deref()).all {
        return;
    }
    let Some(s) = app.station.db().session(id) else { return };
    app.ftfiles.heard(Who { id, name: &s.name }, c, &OwnCalls::new(&[call]));
}

/// A contact mode's name in the files, from its encoder's ("fst4-60" is FST4); none for a mode not kept.
fn file_mode(encoder: &str) -> Option<&'static str> {
    match encoder {
        "ft8" => Some("FT8"),
        "ft4" => Some("FT4"),
        "ft2" => Some("FT2"),
        e => crate::fst4tx::mode(e).filter(|(wspr, _)| !wspr).map(|_| "FST4"),
    }
}

/// A data transmission's state, as the session's page is told it: on the air, it's written (off the socket's thread).
pub fn on_air(app: &std::sync::Arc<App>, user: Option<&str>, st: &wire::pb::DataTxState) {
    if st.state != wire::pb::data_tx_state::State::OnAir as i32 || file_mode(&st.encoder).is_none() {
        return;
    }
    let Some(user) = user.map(str::to_string) else { return };
    let (app, st) = (app.clone(), st.clone());
    let at_ms = if st.start_utc_ns > 0 { st.start_utc_ns / 1_000_000 } else { station::now_ms() };
    // (keyed a little before the signal, or its period, starts: the period's second, not the one before)
    let at_ms = at_ms + 300;
    tokio::task::spawn_blocking(move || {
        let id = crate::txlog::key(&app, &user);
        let db = app.station.db();
        if !Config::parse(db.session_value(&id, SETTINGS_KEY).as_deref()).all {
            return;
        }
        let Some(s) = db.session(&id) else { return };
        let who = Who { id: &id, name: &s.name };
        app.ftfiles.sent(
            who,
            st.id,
            at_ms,
            st.dial_mhz as f64 / 1e3,
            file_mode(&st.encoder).unwrap_or_default(),
            st.audio_hz,
            &st.sent,
        );
    });
}

pub mod api {
    use super::*;
    use crate::access::{self, Level};
    use axum::Json;
    use axum::extract::{ConnectInfo, Path as UrlPath, Query, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;
    use std::sync::Arc;

    /// A whole period of the longest mode (FST4-300), and a little.
    pub const MAX_WAV: usize = 7_300_000;

    fn bad(status: StatusCode, e: impl Into<String>) -> Response {
        (status, Json(serde_json::json!({ "error": e.into() }))).into_response()
    }

    /// The session, for a page that may operate (its files are on the server's disk).
    fn may(app: &App, peer: SocketAddr, h: &HeaderMap, id: &str) -> Result<(String, Config), Response> {
        if app.access.level(peer, h) < Level::Full || !access::same_origin(h) {
            return Err(bad(StatusCode::FORBIDDEN, "sign in to see or change the kept decodes"));
        }
        let Some(s) = app.station.db().session(id) else { return Err(bad(StatusCode::NOT_FOUND, "no such session")) };
        Ok((s.name, Config::parse(app.station.db().session_value(id, SETTINGS_KEY).as_deref())))
    }

    async fn status_of(app: Arc<App>, id: String, name: String, limit: u64) -> Response {
        let v = tokio::task::spawn_blocking(move || app.ftfiles.status(Who { id: &id, name: &name }, limit)).await;
        v.map(|v| Json(v).into_response()).unwrap_or_else(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    }

    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        UrlPath(id): UrlPath<String>,
    ) -> Response {
        match may(&app, peer, &h, &id) {
            Ok((name, c)) => status_of(app, id, name, c.limit).await,
            Err(r) => r,
        }
    }

    async fn file(path: PathBuf, name: &str, kind: &'static str) -> Response {
        match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
            Ok(Ok(b)) => (
                [
                    (header::CONTENT_TYPE, kind.to_string()),
                    (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
                ],
                b,
            )
                .into_response(),
            _ => bad(StatusCode::NOT_FOUND, "no such file"),
        }
    }

    pub async fn text(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        UrlPath((id, name)): UrlPath<(String, String)>,
    ) -> Response {
        let (sname, _) = match may(&app, peer, &h, &id) {
            Ok(x) => x,
            Err(r) => return r,
        };
        if !is_month_file(&name) {
            return bad(StatusCode::NOT_FOUND, "no such file");
        }
        let path = app.ftfiles.dir(Who { id: &id, name: &sname }).join(&name);
        file(path, &name, "text/plain; charset=utf-8").await
    }

    pub async fn sound(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        UrlPath((id, dial, name)): UrlPath<(String, String, String)>,
    ) -> Response {
        let (sname, _) = match may(&app, peer, &h, &id) {
            Ok(x) => x,
            Err(r) => return r,
        };
        if !is_wav(&name) || dial.is_empty() || dial.len() > 8 || !dial.bytes().all(|b| b.is_ascii_digit()) {
            return bad(StatusCode::NOT_FOUND, "no such file");
        }
        let path = app.ftfiles.dir(Who { id: &id, name: &sname }).join("save").join(&dial).join(&name);
        file(path, &name, "audio/wav").await
    }

    #[derive(serde::Deserialize)]
    pub struct Period {
        period: i64,
        mode: String,
        dial: f64,
        #[serde(default)]
        dx: String,
        #[serde(default)]
        dxgrid: String,
    }

    /// A period's audio is a period's: a whole number of samples, no longer than it, at a time it could have been.
    pub fn check(p: &Period, bytes: usize, now_ms: i64) -> Result<(), &'static str> {
        let ms = match p.mode.as_str() {
            "FT8" => 15_000,
            "FT4" => 7_500,
            "FT2" => 3_750,
            m => match crate::fst4tx::mode(&m.to_lowercase()) {
                Some((false, t)) => i64::from(t.seconds()) * 1_000,
                _ => return Err("the mode is FT8, FT4, FT2 or FST4 with its period (FST4-60)"),
            },
        };
        let word = |s: &str| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/');
        if bytes == 0 || !bytes.is_multiple_of(2) || bytes as i64 > ms * 24 {
            Err("the audio is a period's, 12 kHz, 16 bits, mono")
        } else if p.period % ms != 0 || p.period < now_ms - 3_600_000 || p.period > now_ms + 120_000 {
            Err("the period isn't one of the last hour's")
        } else if !(100e3..1e9).contains(&p.dial) {
            Err("the dial is its frequency in Hz")
        } else if !word(&p.dx) || !word(&p.dxgrid) {
            Err("the station worked is a callsign and a locator")
        } else {
            Ok(())
        }
    }

    pub async fn put_sound(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        UrlPath(id): UrlPath<String>,
        Query(p): Query<Period>,
        body: axum::body::Bytes,
    ) -> Response {
        let (name, c) = match may(&app, peer, &h, &id) {
            Ok(x) => x,
            Err(r) => return r,
        };
        if c.wav == Wav::Off {
            return bad(StatusCode::CONFLICT, "this session keeps no audio");
        }
        let now = station::now_ms();
        if let Err(e) = check(&p, body.len(), now) {
            return bad(StatusCode::BAD_REQUEST, e);
        }
        let r = tokio::task::spawn_blocking(move || {
            let (call, grid) = crate::sessions::station_of(&app, &id);
            let i = WavInfo {
                call: &call,
                grid: &grid,
                mode: file_mode(&p.mode.to_lowercase()).unwrap_or_default(),
                dial_hz: p.dial,
                dx: &p.dx,
                dx_grid: &p.dxgrid,
                written_ms: now,
            };
            app.ftfiles.save(Who { id: &id, name: &name }, p.period, p.dial, &wav(&body, &i), c.limit)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        match r {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(e) => bad(StatusCode::INSUFFICIENT_STORAGE, e),
        }
    }

    pub async fn clear(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        UrlPath(id): UrlPath<String>,
    ) -> Response {
        let (name, c) = match may(&app, peer, &h, &id) {
            Ok(x) => x,
            Err(r) => return r,
        };
        let (a, i, n) = (app.clone(), id.clone(), name.clone());
        match tokio::task::spawn_blocking(move || a.ftfiles.clear_audio(Who { id: &i, name: &n })).await {
            Ok(Ok(())) => status_of(app, id, name, c.limit).await,
            Ok(Err(e)) => bad(StatusCode::INTERNAL_SERVER_ERROR, e),
            Err(e) => bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    }
}

#[cfg(test)]
#[path = "ftfiles_tests.rs"]
mod tests;
