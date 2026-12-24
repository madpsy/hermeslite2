//! A copy of each logbook kept as an ADIF file, in a folder of the server the operator chooses (another disk, a folder
//! that is synchronised elsewhere): written a minute after the log settles (a quarter of an hour apart at least) and
//! once a day whatever happens, one file a day per logbook, the latest `keep` days kept.
//!
//! A file is written beside its place, flushed, and renamed into it: what's there is always whole. An older one is
//! removed only once the new one is there. The folder isn't made when it's missing at writing time: a disk that isn't
//! mounted would have its copies written under its mount point; that is an error, shown to every page (with the
//! logbooks: `/api/log/books`) until a write succeeds.
//!
//! `/api/log/copies` (GET: the settings, what was written, the error; PUT {on, dir, keep}), `/api/log/copies/now` (POST).

use crate::App;
use serde_json::{Value, json};
use station::{Db, adif};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The settings' key in the database, and what was last written of each logbook.
const KEY: &str = "log.copies";
const DONE: &str = "log.copies.done";
/// The suggested folder, in the data folder (left out of the backups: `station::backup`).
pub const FOLDER: &str = "adif-copies";
/// How long the log is still before it's copied, and the least time between copies.
const SETTLE_MS: i64 = 60_000;
const APART_MS: i64 = 15 * 60_000;
/// QSOs read at a time.
const PART: usize = 2000;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub dir: String,
    #[serde(default = "default_keep")]
    pub keep: usize,
}

fn default_keep() -> usize {
    14
}

impl Default for Settings {
    fn default() -> Self {
        Settings { on: false, dir: String::new(), keep: default_keep() }
    }
}

/// What was last written of a logbook.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Done {
    pub name: String,
    pub file: String,
    pub at_ms: i64,
    pub qsos: usize,
    /// The day it's of, and what the logbook was then.
    pub day: String,
    #[serde(default)]
    pub sig: String,
}

#[derive(Default)]
pub struct Copies {
    state: Mutex<State>,
    /// One writer at a time.
    writing: Mutex<()>,
}

#[derive(Default)]
struct State {
    /// The log's version as last looked at, and when it was seen to move.
    seen: u64,
    moved_ms: i64,
    error: Option<(String, i64)>,
}

pub fn settings(db: &Db) -> Settings {
    db.setting(KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn done(db: &Db) -> HashMap<i64, Done> {
    db.setting(DONE).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// A write's failure in words.
fn why(e: &std::io::Error, dir: &Path) -> String {
    use std::io::ErrorKind::*;
    let d = dir.display();
    match e.kind() {
        StorageFull | QuotaExceeded => format!("the disk with {d} is full"),
        PermissionDenied | ReadOnlyFilesystem => format!(
            "hl2trx isn't allowed to write in {d}: choose a folder it may write in (the suggested one always is), or give it the right to"
        ),
        NotFound | NotADirectory => format!("the folder {d} isn't there (a disk that isn't connected?)"),
        _ => format!("{d}: {e}"),
    }
}

/// A file's name part from a logbook's name (its number after it tells two alike apart).
fn stem(name: &str, id: i64) -> String {
    let p: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let p = p.trim_matches('_');
    format!("{}-{id}", if p.is_empty() { "log" } else { p })
}

/// The day of one of a logbook's copies, from its file's name: none if it isn't one of them.
fn day_of(file: &str, id: i64) -> Option<&str> {
    let (stem, day) = file.strip_suffix(".adi")?.rsplit_once('_')?;
    let own = stem.rsplit_once('-')?.1 == id.to_string();
    let b = day.as_bytes();
    let date = b.len() == 10
        && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() });
    (own && date).then_some(day)
}

/// Today (UTC): "2026-12-24".
fn day(now: i64) -> String {
    let d = adif::date_time(now).0;
    format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..])
}

/// A logbook written to `dir`: its file's name, and how many QSOs.
fn write_book(db: &Db, id: i64, name: &str, dir: &Path, now: i64) -> Result<(String, usize), String> {
    let io = |e: std::io::Error| why(&e, dir);
    if !dir.is_dir() {
        return Err(io(std::io::ErrorKind::NotFound.into()));
    }
    let file = format!("{}_{}.adi", stem(name, id), day(now));
    let tmp = dir.join(format!(".{file}.tmp"));
    let r = (|| {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(io)?);
        // (its user-defined fields are named in the header: read once for them, then once for the QSOs)
        let parts = |each: &mut dyn FnMut(&[adif::Fields]) -> Result<(), String>| -> Result<usize, String> {
            let (mut after, mut n) = (None, 0);
            loop {
                let (recs, next) = db.qsos_part(id, after, PART)?;
                n += recs.len();
                each(&recs)?;
                match next {
                    Some(x) if recs.len() == PART => after = Some(x),
                    _ => return Ok(n),
                }
            }
        };
        let mut user = std::collections::BTreeSet::new();
        parts(&mut |r| {
            user.extend(adif::user_fields(r));
            Ok(())
        })?;
        let user: Vec<String> = user.into_iter().collect();
        out.write_all(adif::adi_header(&user, now, env!("CARGO_PKG_VERSION")).as_bytes()).map_err(io)?;
        let n = parts(&mut |r| r.iter().try_for_each(|q| writeln!(out, "{}", adif::write_record(q))).map_err(io))?;
        out.flush().map_err(io)?;
        out.get_ref().sync_all().map_err(io)?;
        drop(out);
        std::fs::rename(&tmp, dir.join(&file)).map_err(io)?;
        // (the rename itself on the disk; some file systems can't, and lose nothing but that)
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(n)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.map(|n| (file, n))
}

/// A logbook's copies but the latest `keep` days' removed. (Nothing else in the folder is touched.)
fn prune(dir: &Path, id: i64, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<(String, String)> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_str()?.to_string();
            Some((day_of(&n, id)?.to_string(), n))
        })
        .collect();
    v.sort();
    let mut days: Vec<&String> = v.iter().map(|x| &x.0).collect();
    days.dedup();
    let from = days.len().saturating_sub(keep.max(1));
    let first = days.get(from).map(|d| d.to_string()).unwrap_or_default();
    for (_, n) in v.iter().filter(|x| x.0 < first) {
        let _ = std::fs::remove_file(dir.join(n));
    }
}

/// The logbooks that need it written (`all`: every one of them): what couldn't be, in words.
fn write_all(db: &Db, s: &Settings, all: bool, now: i64) -> Result<usize, String> {
    let dir = PathBuf::from(&s.dir);
    let today = day(now);
    let mut have = done(db);
    let books = db.log_signs()?;
    let mut n = 0;
    let mut failed = None;
    for (id, name, sig) in &books {
        let was = have.get(id);
        let fresh = was.is_some_and(|w| w.day == today && w.sig == *sig && w.name == *name);
        if fresh && !all {
            continue;
        }
        match write_book(db, *id, name, &dir, now) {
            Ok((file, qsos)) => {
                // (renamed today: its earlier file of the day is this one's older self)
                if let Some(w) = was.filter(|w| w.day == today && w.file != file && day_of(&w.file, *id).is_some()) {
                    let _ = std::fs::remove_file(dir.join(&w.file));
                }
                have.insert(
                    *id,
                    Done { name: name.clone(), file, at_ms: now, qsos, day: today.clone(), sig: sig.clone() },
                );
                prune(&dir, *id, s.keep);
                n += 1;
            }
            Err(e) => {
                failed = Some(format!("{name}: {e}"));
                break;
            }
        }
    }
    have.retain(|id, _| books.iter().any(|b| b.0 == *id));
    db.set_setting(DONE, serde_json::to_string(&have).ok().as_deref());
    match failed {
        Some(e) => Err(e),
        None => Ok(n),
    }
}

/// Whether it's time: the log has changed and settled, not too soon after the last, or a new day has begun.
fn due(now: i64, moved_ms: i64, last_ms: i64, last_day: &str) -> bool {
    let changed = moved_ms > last_ms && now - moved_ms >= SETTLE_MS && now - last_ms >= APART_MS;
    changed || last_day != day(now)
}

impl Copies {
    pub fn error(&self) -> Option<(String, i64)> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).error.clone()
    }

    /// Written now, those that need it (or `all`): true if what the pages show has changed.
    fn write(&self, db: &Db, all: bool, now: i64) -> (bool, Result<usize, String>) {
        let _one = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let r = write_all(db, &settings(db), all, now);
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let was = st.error.as_ref().map(|e| e.0.clone());
        st.error = r.as_ref().err().map(|e| (e.clone(), now));
        let is = st.error.as_ref().map(|e| e.0.clone());
        if let Some(e) = is.as_ref().filter(|_| was != is) {
            tracing::warn!("ADIF copies: {e}");
        }
        (was != is, r)
    }

    /// Looked at every few seconds: written when it's time. True if what the pages show has changed.
    fn tick(&self, db: &Db, version: u64, now: i64) -> bool {
        let s = settings(db);
        let moved = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.seen != version {
                // (since the server started: what was written before is held against the log all the same)
                st.seen = version;
                st.moved_ms = now;
            }
            st.moved_ms
        };
        if !s.on {
            return false;
        }
        let have = done(db);
        let last = have.values().map(|d| (d.at_ms, d.day.clone())).max().unwrap_or_default();
        // (after a failure: again in five minutes, not every few seconds)
        let wait = self.error().is_some_and(|(_, at)| now - at < 5 * 60_000);
        if wait || !due(now, moved, last.0, &last.1) && self.error().is_none() {
            return false;
        }
        self.write(db, false, now).0
    }
}

pub fn start(app: Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                r = stopping.changed() => if r.is_err() || *stopping.borrow() { break },
            }
            let a = app.clone();
            let changed =
                tokio::task::spawn_blocking(move || a.log.copies.tick(&a.log.db, a.log.version(), station::now_ms()))
                    .await
                    .unwrap_or(false);
            if changed {
                app.log.changed();
            }
        }
    });
}

/// Settings as a page sent them, checked: the folder's there (its last part made if only that is missing), and may be
/// written in.
fn check(s: &Settings) -> Result<Settings, String> {
    let dir = s.dir.trim();
    let s = Settings { on: s.on, dir: dir.to_string(), keep: s.keep.clamp(1, 3650) };
    if !s.on {
        return Ok(s);
    }
    let p = PathBuf::from(dir);
    if !p.is_absolute() {
        return Err("the folder's whole path on the server, from the top (/home/pi/logs, C:\\Logs)".into());
    }
    if !p.exists() {
        std::fs::create_dir(&p).map_err(|e| why(&e, &p))?;
    }
    if !p.is_dir() {
        return Err(format!("{dir} is a file, not a folder"));
    }
    let probe = p.join(format!(".hl2trx-{}.tmp", std::process::id()));
    std::fs::write(&probe, b"hl2trx").map_err(|e| why(&e, &p))?;
    let _ = std::fs::remove_file(&probe);
    Ok(s)
}

fn view(db: &Db, c: &Copies) -> Value {
    let s = settings(db);
    let mut last: Vec<(i64, Done)> = done(db).into_iter().collect();
    last.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    json!({
        "on": s.on, "dir": s.dir, "keep": s.keep,
        "suggested": db.dir().map(|d| d.join(FOLDER).display().to_string()),
        "error": c.error().filter(|_| s.on).map(|e| e.0),
        "last": last.iter().map(|(id, d)| json!({ "book": id, "name": d.name, "file": d.file, "at_ms": d.at_ms, "qsos": d.qsos })).collect::<Vec<_>>(),
    })
}

pub mod api {
    use super::*;
    use crate::logbook::api::{err, may};
    use axum::Json;
    use axum::extract::{ConnectInfo, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;

    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        Json(view(&app.log.db, &app.log.copies)).into_response()
    }

    /// The settings saved, and a copy written at once: whether it works is known before the page says so.
    pub async fn put(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(s): Json<Settings>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        run(app, move |app| {
            let s = check(&s)?;
            app.log.db.set_setting(KEY, serde_json::to_string(&s).ok().as_deref());
            if s.on { app.log.copies.write(&app.log.db, true, station::now_ms()).1.map(|_| ()) } else { Ok(()) }
        })
        .await
    }

    pub async fn now(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        run(app, |app| {
            if !settings(&app.log.db).on {
                return Err("switch the copies on first".into());
            }
            app.log.copies.write(&app.log.db, true, station::now_ms()).1.map(|_| ())
        })
        .await
    }

    async fn run(app: Arc<App>, f: impl FnOnce(&App) -> Result<(), String> + Send + 'static) -> Response {
        let a = app.clone();
        let r = tokio::task::spawn_blocking(move || f(&a)).await;
        app.log.changed();
        match r {
            Ok(Ok(())) => Json(view(&app.log.db, &app.log.copies)).into_response(),
            Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
            Err(_) => err(StatusCode::INTERNAL_SERVER_ERROR, "the copy failed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use station::adif::Fields;
    use station::logbook::Logbook;

    const NOON: i64 = 1_798_113_600_000; // 2026-12-24 12:00 UTC

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hl2trx-copies-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn files(d: &Path) -> Vec<String> {
        let mut v: Vec<String> =
            std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    fn qso(i: usize) -> Fields {
        [
            ("CALL", format!("G{}ABC", i % 10)),
            ("QSO_DATE", "20261201".into()),
            ("TIME_ON", format!("{:02}{:02}", i / 60 % 24, i % 60)),
            ("BAND", "20m".into()),
            ("MODE", "FT8".into()),
            ("NOTES", format!("line 1\nZoë <eor> {i}")),
            ("APP_OTHER_X", "7".into()),
            ("MY_OWN_FIELD", format!("v{i}")),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .into()
    }

    fn log(n: usize) -> (Db, i64) {
        let db = Db::memory();
        let b = db.logbook_create(&Logbook { name: "Main / home".into(), ..Default::default() }).unwrap();
        db.qso_import(b, &(0..n).map(qso).collect::<Vec<_>>()).unwrap();
        (db, b)
    }

    fn set(db: &Db, d: &Path, keep: usize) {
        let s = Settings { on: true, dir: d.display().to_string(), keep };
        db.set_setting(KEY, serde_json::to_string(&s).ok().as_deref());
    }

    #[test]
    fn a_copy_read_back_is_the_logbook_field_by_field() {
        // (more than one part of it: read in turn)
        let (db, b) = log(PART * 2 / 3);
        for i in 0..2 {
            let more: Vec<Fields> = (0..PART * 2 / 3)
                .map(|n| {
                    let mut q = qso(n);
                    q.insert("QSO_DATE".into(), format!("2026110{}", i + 1));
                    q
                })
                .collect();
            db.qso_import(b, &more).unwrap();
        }
        let d = folder("whole");
        let (file, n) = write_book(&db, b, "Main / home", &d, NOON).unwrap();
        assert_eq!(file, format!("Main___home-{b}_2026-12-24.adi"));
        let (_, back) = adif::read(&std::fs::read_to_string(d.join(&file)).unwrap());
        let want = db.qsos_all(b);
        assert_eq!((n, want.len()), (PART * 2 / 3 * 3, n));
        assert_eq!(back, want);
        assert_eq!(files(&d), [file], "nothing left beside it");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_day_a_file_the_latest_kept_and_nothing_else_touched() {
        let (db, b) = log(3);
        let d = folder("days");
        for f in [
            "notes.txt".to_string(),
            format!("Old-{b}_2026-12-01.adi"),
            "Main-77_2026-01-01.adi".into(),
            format!("x-{b}_2026-1-1.adi"),
        ] {
            std::fs::write(d.join(f), "mine").unwrap();
        }
        set(&db, &d, 3);
        let s = settings(&db);
        for i in 0..5 {
            assert_eq!(write_all(&db, &s, false, NOON + i * 86_400_000).unwrap(), 1);
            assert_eq!(write_all(&db, &s, false, NOON + i * 86_400_000 + 1000).unwrap(), 0, "written already");
        }
        assert_eq!(
            files(&d),
            [
                "Main-77_2026-01-01.adi".to_string(),
                format!("Main___home-{b}_2026-12-26.adi"),
                format!("Main___home-{b}_2026-12-27.adi"),
                format!("Main___home-{b}_2026-12-28.adi"),
                "notes.txt".into(),
                format!("x-{b}_2026-1-1.adi")
            ]
        );
        // changed the same day: the day's file is the new log
        let mut q = qso(1);
        q.insert("CALL".into(), "K1ABC".into());
        db.qso_add(b, &q).unwrap();
        assert_eq!(write_all(&db, &s, false, NOON + 4 * 86_400_000 + 9000).unwrap(), 1);
        let t = std::fs::read_to_string(d.join(format!("Main___home-{b}_2026-12-28.adi"))).unwrap();
        assert!(t.contains("K1ABC"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn when_it_is_written() {
        let today = day(NOON);
        let min = 60_000;
        // (the log moved at, the last copy at)
        assert!(!due(NOON, NOON - 30_000, NOON - 60 * min, &today), "still being changed");
        assert!(due(NOON, NOON - 2 * min, NOON - 60 * min, &today));
        assert!(!due(NOON, NOON - 2 * min, NOON - 10 * min, &today), "too soon after the last");
        assert!(!due(NOON, NOON - 60 * min, NOON - 30 * min, &today), "nothing since");
        assert!(due(NOON, NOON - 900 * min, NOON - 800 * min, "2026-12-23"), "a day old");
        assert!(due(NOON, 0, 0, ""), "never yet");
    }

    #[test]
    fn a_failure_is_said_and_leaves_the_last_copy() {
        let (db, b) = log(3);
        let d = folder("gone");
        let c = Copies::default();
        set(&db, &d, 3);
        assert!(!c.tick(&db, 1, NOON), "written, nothing to say");
        let file = d.join(format!("Main___home-{b}_2026-12-24.adi"));
        let was = std::fs::read(&file).unwrap();
        // the folder isn't there (a disk not mounted): said, and not made
        let moved = d.with_extension("away");
        let _ = std::fs::remove_dir_all(&moved);
        std::fs::rename(&d, &moved).unwrap();
        assert!(c.tick(&db, 1, NOON + 86_400_000));
        assert!(c.error().unwrap().0.contains("isn't there"), "{:?}", c.error());
        assert!(!d.exists());
        assert!(!c.tick(&db, 1, NOON + 86_400_000 + 10_000), "not tried again at once");
        std::fs::rename(&moved, &d).unwrap();
        assert!(c.tick(&db, 1, NOON + 86_400_000 + 301_000), "written again: the error goes");
        assert_eq!((c.error(), files(&d).len()), (None, 2));
        assert_eq!(std::fs::read(&file).unwrap(), was);
        // not allowed to write
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o555)).unwrap();
            let e = write_book(&db, b, "Main / home", &d, NOON).unwrap_err();
            let s = check(&Settings { on: true, dir: d.display().to_string(), keep: 3 });
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(e.contains("isn't allowed to write"), "{e}");
            assert!(s.unwrap_err().contains("isn't allowed to write"));
            assert_eq!(std::fs::read(&file).unwrap(), was);
        }
        std::fs::remove_dir_all(&d).unwrap();
        assert!(why(&std::io::ErrorKind::StorageFull.into(), &d).contains("is full"));
    }

    #[test]
    fn what_a_folder_can_be() {
        let d = folder("check");
        let s = |p: &str| Settings { on: true, dir: p.into(), keep: 0 };
        assert!(check(&s("logs")).unwrap_err().contains("whole path"));
        let one = d.join("new");
        assert_eq!(check(&s(&format!(" {} ", one.display()))).unwrap().keep, 1);
        assert!(one.is_dir() && files(&one).is_empty());
        assert!(check(&s(&d.join("a/b").display().to_string())).unwrap_err().contains("isn't there"));
        std::fs::write(d.join("f"), "x").unwrap();
        assert!(check(&s(&d.join("f").display().to_string())).unwrap_err().contains("not a folder"));
        assert!(check(&Settings { on: false, dir: "anything".into(), keep: 5 }).is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn its_own_files_only() {
        assert_eq!(day_of("Main-3_2026-12-24.adi", 3), Some("2026-12-24"));
        assert_eq!(day_of("My-club-3_2026-12-24.adi", 3), Some("2026-12-24"));
        for f in [
            "Main-13_2026-12-24.adi",
            "Main-3_2026-12-24.adi.bak",
            "Main-3_20261224.adi",
            "Main_2026-12-24.adi",
            ".Main-3_2026-12-24.adi.tmp",
        ] {
            assert_eq!(day_of(f, 3), None, "{f}");
        }
        assert_eq!(stem("///", 4), "log-4");
    }
}
