//! The whole database as one file (a backup), and a backup put back (a restore).
//!
//! A backup's database is a consistent copy made while the server runs (`VACUUM INTO`). A restore is staged beside the
//! database (`restore/`: the database, the data folder's other files, then `READY` last) and put in place when the
//! server next opens it, before anything reads it: what was there is kept in `before-restore-<when>/`, the database
//! with its journal, and each file a restored one replaced.

use crate::db::Db;
use rusqlite::{Connection, OpenFlags};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The staged restore's folder, beside the database.
pub const STAGE: &str = "restore";
/// Written last: a stage without it was cut short, and is dropped.
const READY: &str = "READY";
/// Where a restore keeps what it replaced ("before-restore-20261216-123456").
pub const KEPT_PREFIX: &str = "before-restore-";

/// Tables of lists downloaded again on demand: kept out of a backup (a restored server fetches them again).
pub const DOWNLOADED: [&str; 2] = ["lotw_users", "ref_dir"];

/// What a backup's database holds, said before it's put back.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Summary {
    pub logbooks: i64,
    pub qsos: i64,
    pub sessions: i64,
    pub radios: i64,
    pub bookmarks: i64,
    pub bytes: usize,
}

/// A passing file's own name: no other's, though made in the same millisecond.
fn passing() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}-{}", std::process::id(), crate::db::now_ms(), N.fetch_add(1, Ordering::Relaxed))
}

impl Db {
    /// The database as it is now, consistent (its own copy made under its lock: writes wait for it).
    pub fn snapshot(&self) -> Result<Vec<u8>, String> {
        let dir = self.dir().unwrap_or_else(std::env::temp_dir);
        let tmp = dir.join(format!(".snapshot-{}.db", passing()));
        let _ = std::fs::remove_file(&tmp);
        let r = (|| {
            self.c.lock().execute("VACUUM INTO ?1", [tmp.to_string_lossy().as_ref()]).map_err(|e| e.to_string())?;
            // (without the lists fetched again in seconds: LoTW's users, the award programmes' references)
            {
                let c = Connection::open(&tmp).map_err(|e| e.to_string())?;
                for t in DOWNLOADED {
                    let _ = c.execute(&format!("DELETE FROM {t}"), []);
                }
                for key in [crate::SIGN_INS, crate::HUMAN_PASSES] {
                    c.execute("DELETE FROM settings WHERE key = ?1", [key]).map_err(|e| e.to_string())?;
                }
                c.execute_batch("VACUUM").map_err(|e| e.to_string())?;
            }
            std::fs::read(&tmp).map_err(|e| e.to_string())
        })();
        let _ = std::fs::remove_file(&tmp);
        r
    }
}

/// Whether bytes are a sound database of ours, and what it holds.
pub fn check(bytes: &[u8]) -> Result<Summary, String> {
    if !bytes.starts_with(b"SQLite format 3\0") {
        return Err("it holds no database".into());
    }
    let tmp = std::env::temp_dir().join(format!(".hl2trx-check-{}.db", passing()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("couldn't be checked: {e}"))?;
    let r = (|| {
        let c = Connection::open_with_flags(&tmp, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
        let ok: String = c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(|e| format!("its database is damaged: {e}"))?;
        if ok != "ok" {
            return Err(format!("its database is damaged: {ok}"));
        }
        let has = |t: &str| {
            c.query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [t], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0)
                > 0
        };
        for t in ["settings", "sessions", "logbooks", "qso_log"] {
            if !has(t) {
                return Err("its database isn't this program's".into());
            }
        }
        let count =
            |t: &str| c.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap_or(0);
        Ok(Summary {
            logbooks: count("logbooks"),
            qsos: count("qso_log"),
            sessions: count("sessions"),
            radios: if has("radios") { count("radios") } else { 0 },
            // (none in a backup made before there were any)
            bookmarks: if has("bookmarks") { count("bookmarks") } else { 0 },
            bytes: bytes.len(),
        })
    })();
    let _ = std::fs::remove_file(&tmp);
    r
}

/// A backup's file name as a path under the data folder: plain names only (no root, no `..`), or None.
pub fn safe_rel(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if name.is_empty() || name.contains('\\') || p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(p.to_path_buf())
}

/// A restore staged beside the database at `db_path` (its database; the data folder's files, by their paths in it):
/// put in place when the server next starts. One staged before is replaced.
pub fn stage(db_path: &Path, db: &[u8], files: &[(String, Vec<u8>)]) -> Result<(), String> {
    let dir = db_path.parent().ok_or("the database has no folder")?;
    let st = dir.join(STAGE);
    let _ = std::fs::remove_dir_all(&st);
    let r = (|| {
        std::fs::create_dir_all(st.join("files")).map_err(|e| e.to_string())?;
        std::fs::write(st.join("db"), db).map_err(|e| e.to_string())?;
        for (name, data) in files {
            let rel = safe_rel(name).ok_or_else(|| format!("a file named {name:?}: refused"))?;
            let to = st.join("files").join(rel);
            if let Some(p) = to.parent() {
                std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            std::fs::write(&to, data).map_err(|e| e.to_string())?;
        }
        std::fs::write(st.join(READY), b"").map_err(|e| e.to_string())
    })();
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&st);
    }
    r
}

/// Whether a restore is staged, ready to be put in place at the next start.
pub fn staged(db_path: &Path) -> bool {
    db_path.parent().is_some_and(|d| d.join(STAGE).join(READY).is_file())
}

/// A staged restore put in place (before the database is opened): what it replaces kept in `before-restore-<when>/`.
/// The folder kept, if one was put in place; a stage cut short is dropped.
pub fn apply_staged(db_path: &Path, now_ms: i64) -> Result<Option<PathBuf>, String> {
    let Some(dir) = db_path.parent() else { return Ok(None) };
    let st = dir.join(STAGE);
    if !st.join(READY).is_file() || !st.join("db").is_file() {
        if st.exists() {
            let _ = std::fs::remove_dir_all(&st);
        }
        return Ok(None);
    }
    let (d, t) = crate::adif::date_time(now_ms);
    let mut keep = dir.join(format!("{KEPT_PREFIX}{d}-{t}"));
    let mut n = 1;
    while keep.exists() {
        n += 1;
        keep = dir.join(format!("{KEPT_PREFIX}{d}-{t}-{n}"));
    }
    std::fs::create_dir_all(&keep).map_err(|e| e.to_string())?;
    let name = db_path.file_name().ok_or("the database has no name")?.to_string_lossy().to_string();
    // the database as it was, with its journal; then the restored one in its place
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let p = dir.join(format!("{name}{suffix}"));
        if p.exists() {
            std::fs::rename(&p, keep.join(format!("{name}{suffix}"))).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    std::fs::rename(st.join("db"), db_path).map_err(|e| e.to_string())?;
    // each file: the one it replaces kept first
    let files = st.join("files");
    let mut todo = vec![files.clone()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
                continue;
            }
            let rel = p.strip_prefix(&files).map_err(|e| e.to_string())?.to_path_buf();
            let to = dir.join(&rel);
            if to.is_file() {
                let old = keep.join(&rel);
                if let Some(pp) = old.parent() {
                    std::fs::create_dir_all(pp).map_err(|e| e.to_string())?;
                }
                std::fs::rename(&to, &old).map_err(|e| e.to_string())?;
            }
            if let Some(pp) = to.parent() {
                std::fs::create_dir_all(pp).map_err(|e| e.to_string())?;
            }
            std::fs::rename(&p, &to).map_err(|e| e.to_string())?;
        }
    }
    let _ = std::fs::remove_dir_all(&st);
    Ok(Some(keep))
}

/// Whether a file of the data folder goes in a backup: not the database (it goes as itself) or its journal, not
/// downloads made again on demand (speech models), nor the logbooks' ADIF copies (they're in the database), not a restore's stage or what one kept, nor a passing copy.
pub fn backed_up(rel: &Path, db_name: &str) -> bool {
    let first = rel.components().next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default();
    let name = rel.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    // (the database, its journal, and the lock a running server holds beside it)
    if rel.components().count() == 1
        && (name == db_name || name.starts_with(&format!("{db_name}-")) || name.ends_with(".lock"))
    {
        return false;
    }
    !(first == "whisper"
        || first == "adif-copies"
        || first == STAGE
        || first.starts_with(KEPT_PREFIX)
        || name.starts_with(".snapshot-")
        || name.ends_with(".tmp"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_is_a_sound_database_and_says_what_it_holds() {
        let dir = std::env::temp_dir().join(format!("hl2trx-bk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(Some(dir.join("hl2trx.db")));
        db.logbook_create(&crate::logbook::Logbook {
            name: "Main".into(),
            station_call: "M9PSY".into(),
            ..Default::default()
        })
        .unwrap();
        db.lotw_users_replace(&[("K1ABC".into(), 1)]).unwrap();
        let bytes = db.snapshot().unwrap();
        let s = check(&bytes).unwrap();
        assert_eq!((s.logbooks, s.qsos), (1, 0));
        // (the lists fetched again on demand left out)
        let tmp = dir.join("copy.db");
        std::fs::write(&tmp, &bytes).unwrap();
        let n: i64 =
            Connection::open(&tmp).unwrap().query_row("SELECT count(*) FROM lotw_users", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        assert_eq!(db.lotw_users_count(), 1, "the live one keeps them");
        assert!(check(b"SQLite format 3\0garbage").is_err());
        assert!(check(b"not one").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn checks_at_the_same_moment_dont_mix() {
        let of = |books: i64| {
            let db = Db::memory();
            for n in 0..books {
                let b = crate::logbook::Logbook { name: format!("L{n}"), ..Default::default() };
                db.logbook_create(&b).unwrap();
            }
            db.snapshot().unwrap()
        };
        std::thread::scope(|s| {
            for books in 0..4 {
                let bytes = of(books);
                s.spawn(move || (0..50).for_each(|_| assert_eq!(check(&bytes).unwrap().logbooks, books)));
            }
        });
    }

    #[test]
    fn only_plain_names_are_taken() {
        assert_eq!(safe_rel("tls/ca.pem"), Some(PathBuf::from("tls/ca.pem")));
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "a\\b", "./x"] {
            assert_eq!(safe_rel(bad), None, "{bad}");
        }
    }

    #[test]
    fn what_goes_in_a_backup() {
        let b = |p: &str| backed_up(Path::new(p), "hl2trx.db");
        assert!(b("tls/ca.pem") && b("clock-001cc0a23f15.txt") && b("wsprnet/M9PSY_IO86ha/x"));
        assert!(!b("hl2trx.db") && !b("hl2trx.db-wal") && !b("hl2trx.db-shm") && !b("hl2trx.lock"));
        assert!(
            !b("whisper/ggml-base-q5_1.bin")
                && !b("restore/db")
                && !b("before-restore-20261216-120000/hl2trx.db")
                && !b(".snapshot-1-2.db")
        );
    }

    #[test]
    fn a_staged_restore_is_put_in_place_at_the_next_open_and_what_it_replaced_kept() {
        let dir = std::env::temp_dir().join(format!("hl2trx-rs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tls")).unwrap();
        let path = dir.join("hl2trx.db");
        // the backup: a database with one logbook, and a certificate
        let backup = {
            let d = Db::open(Some(dir.join("other").join("x.db")));
            d.logbook_create(&crate::logbook::Logbook {
                name: "Restored".into(),
                station_call: "M9PSY".into(),
                ..Default::default()
            })
            .unwrap();
            d.snapshot().unwrap()
        };
        // what's here now: none, and an old certificate
        {
            let d = Db::open(Some(path.clone()));
            assert!(d.logbooks().is_empty());
        }
        std::fs::write(dir.join("tls").join("ca.pem"), "old").unwrap();
        stage(&path, &backup, &[("tls/ca.pem".into(), b"new".to_vec()), ("clock-1.txt".into(), b"c".to_vec())])
            .unwrap();
        assert!(staged(&path));
        assert!(stage(&path, &backup, &[("../escape".into(), vec![])]).is_err());
        assert!(!staged(&path), "a refused stage leaves none");
        stage(&path, &backup, &[("tls/ca.pem".into(), b"new".to_vec()), ("clock-1.txt".into(), b"c".to_vec())])
            .unwrap();
        let d = Db::open(Some(path.clone()));
        assert_eq!(d.logbooks().iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Restored"]);
        assert_eq!(std::fs::read_to_string(dir.join("tls").join("ca.pem")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(dir.join("clock-1.txt")).unwrap(), "c");
        assert!(!dir.join(STAGE).exists());
        let kept: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(KEPT_PREFIX))
            .map(|e| e.path())
            .collect();
        assert_eq!(kept.len(), 1);
        assert!(kept[0].join("hl2trx.db").is_file());
        assert_eq!(std::fs::read_to_string(kept[0].join("tls").join("ca.pem")).unwrap(), "old");
        drop(d);
        // a stage cut short (no READY): dropped, nothing replaced
        std::fs::create_dir_all(dir.join(STAGE)).unwrap();
        std::fs::write(dir.join(STAGE).join("db"), b"x").unwrap();
        assert_eq!(apply_staged(&path, 0).unwrap(), None);
        assert!(!dir.join(STAGE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
