//! The server's state: one SQLite database (`hl2trx.db` in the platform's data directory: `~/Library/Application
//! Support/hl2trx` on macOS, `~/.local/share/hl2trx` on Linux, `%APPDATA%\hl2trx` on Windows). Nothing in it is meant
//! to be edited by hand: every setting is made from the pages.
//!
//! - `settings`: the station's own (the remote-access password, the radios removed).
//! - `radios`: each radio's settings (by MAC), as JSON.
//! - `sessions` and `session_kv`: the saved sessions: each one everything a page remembers (its layout, receivers,
//!   profiles, memories, ...), chosen when a page loads. The browser keeps nothing.
//! - `blobs`: a session's larger things (voice keyer messages, recordings).

use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A session's state, at most (its keys and values together).
pub const MAX_SESSION_BYTES: usize = 32 << 20;
/// One blob, at most.
pub const MAX_BLOB_BYTES: usize = 512 << 20;

pub fn default_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("hl2trx").join("hl2trx.db"))
}

pub struct Db {
    c: Mutex<Connection>,
    path: Option<PathBuf>,
    /// Made by this open (nothing was there): the old config file is imported into it.
    pub fresh: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub id: String,
    pub name: String,
    pub created_ms: i64,
    pub used_ms: i64,
    pub bytes: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlobInfo {
    pub key: String,
    /// The page's own description of it (JSON).
    pub meta: String,
    pub bytes: i64,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A session's name: spaces collapsed, control characters dropped, 1–40 characters.
pub fn clean_name(name: &str) -> Result<String, String> {
    let s: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let s: String = s.chars().take(40).collect();
    if s.is_empty() { Err("a name, please".into()) } else { Ok(s) }
}

impl Db {
    /// Open (or make) the database at `path` (None: the default). One that can't be opened is reported, and an
    /// in-memory one used: the server runs, but keeps nothing this run.
    pub fn open(path: Option<PathBuf>) -> Db {
        let path = path.or_else(default_path);
        if let Some(p) = &path {
            let fresh = !p.exists();
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            match Connection::open(p).map_err(|e| e.to_string()).and_then(|c| Self::init(&c).map(|_| c)) {
                Ok(c) => {
                    tracing::info!("state: {}", p.display());
                    return Db { c: Mutex::new(c), path: path.clone(), fresh };
                }
                Err(e) => tracing::error!("state: {}: {e}; nothing will be kept this run", p.display()),
            }
        }
        Self::memory()
    }

    /// In memory (tests; or when the file can't be opened).
    pub fn memory() -> Db {
        let c = Connection::open_in_memory().expect("an in-memory database");
        Self::init(&c).expect("the schema");
        Db { c: Mutex::new(c), path: None, fresh: true }
    }

    fn init(c: &Connection) -> Result<(), String> {
        c.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS radios (mac TEXT PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS ps_corrections (
                 mac TEXT NOT NULL, key TEXT NOT NULL, json TEXT NOT NULL, PRIMARY KEY (mac, key));
             CREATE TABLE IF NOT EXISTS sessions (
                 id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 created_ms INTEGER NOT NULL, used_ms INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS session_kv (
                 session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                 key TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY (session, key));
             CREATE TABLE IF NOT EXISTS blobs (
                 session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                 store TEXT NOT NULL, key TEXT NOT NULL, meta TEXT NOT NULL, data BLOB NOT NULL,
                 PRIMARY KEY (session, store, key));",
        )
        .map_err(|e| e.to_string())
    }

    /// Where it is kept (the radios' caches go beside it).
    pub fn dir(&self) -> Option<PathBuf> {
        self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn report<T>(what: &str, r: rusqlite::Result<T>) -> Option<T> {
        r.map_err(|e| tracing::error!("state: {what}: {e}")).ok()
    }

    // The station's settings.

    pub fn setting(&self, key: &str) -> Option<String> {
        let c = self.c.lock();
        Self::report("reading a setting", c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()).flatten()
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) {
        let c = self.c.lock();
        let r = match value {
            Some(v) => c.execute("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2", params![key, v]),
            None => c.execute("DELETE FROM settings WHERE key = ?1", [key]),
        };
        Self::report("saving a setting", r);
    }

    // The radios' settings (JSON, by MAC).

    pub fn radios(&self) -> Vec<(String, String)> {
        let c = self.c.lock();
        let r = c.prepare("SELECT mac, json FROM radios ORDER BY rowid").and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect());
        Self::report("reading the radios", r).unwrap_or_default()
    }

    /// Every radio's settings, replacing those kept.
    pub fn save_radios(&self, radios: &[(String, String)]) {
        let mut c = self.c.lock();
        let r = (|| {
            let t = c.transaction()?;
            t.execute("DELETE FROM radios", [])?;
            for (mac, json) in radios {
                t.execute("INSERT OR REPLACE INTO radios (mac, json) VALUES (?1, ?2)", params![mac, json])?;
            }
            t.commit()
        })();
        Self::report("saving the radios", r);
    }

    // PureSignal's learnt corrections: a radio's, by key (its band and drive), JSON.

    pub fn ps_corrections(&self, mac: &str) -> Vec<(String, String)> {
        let c = self.c.lock();
        let r = c
            .prepare("SELECT key, json FROM ps_corrections WHERE mac = ?1 ORDER BY key")
            .and_then(|mut s| s.query_map([mac], |r| Ok((r.get(0)?, r.get(1)?)))?.collect());
        Self::report("reading the PureSignal corrections", r).unwrap_or_default()
    }

    /// Keep one (replacing what was kept under its key); None: forget it.
    pub fn put_ps_correction(&self, mac: &str, key: &str, json: Option<&str>) {
        let c = self.c.lock();
        let r = match json {
            Some(j) => c.execute(
                "INSERT INTO ps_corrections (mac, key, json) VALUES (?1, ?2, ?3) ON CONFLICT(mac, key) DO UPDATE SET json = ?3",
                params![mac, key, j],
            ),
            None => c.execute("DELETE FROM ps_corrections WHERE mac = ?1 AND key = ?2", params![mac, key]),
        };
        Self::report("saving a PureSignal correction", r);
    }

    // Saved sessions.

    pub fn sessions(&self) -> Vec<SessionInfo> {
        let c = self.c.lock();
        let r = c
            .prepare(
                "SELECT s.id, s.name, s.created_ms, s.used_ms,
                        COALESCE((SELECT SUM(LENGTH(key) + LENGTH(value)) FROM session_kv WHERE session = s.id), 0)
                 FROM sessions s ORDER BY s.used_ms DESC",
            )
            .and_then(|mut s| {
                s.query_map([], |r| Ok(SessionInfo { id: r.get(0)?, name: r.get(1)?, created_ms: r.get(2)?, used_ms: r.get(3)?, bytes: r.get(4)? }))?
                    .collect()
            });
        Self::report("listing the sessions", r).unwrap_or_default()
    }

    pub fn session(&self, id: &str) -> Option<SessionInfo> {
        self.sessions().into_iter().find(|s| s.id == id)
    }

    /// A new session (`data`: its state to start with). Its name must be free.
    pub fn create_session(&self, name: &str, data: &BTreeMap<String, String>) -> Result<SessionInfo, String> {
        let name = clean_name(name)?;
        if data.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > MAX_SESSION_BYTES {
            return Err(format!("more than {} MB of settings", MAX_SESSION_BYTES >> 20));
        }
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).map_err(|e| e.to_string())?;
        let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let now = now_ms();
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        if t.query_row("SELECT 1 FROM sessions WHERE name = ?1", [&name], |_| Ok(())).optional().map_err(|e| e.to_string())?.is_some() {
            return Err(format!("there's already a session called {name}"));
        }
        t.execute("INSERT INTO sessions (id, name, created_ms, used_ms) VALUES (?1, ?2, ?3, ?3)", params![id, name, now]).map_err(|e| e.to_string())?;
        for (k, v) in data {
            t.execute("INSERT INTO session_kv (session, key, value) VALUES (?1, ?2, ?3)", params![id, k, v]).map_err(|e| e.to_string())?;
        }
        t.commit().map_err(|e| e.to_string())?;
        Ok(SessionInfo { id, name, created_ms: now, used_ms: now, bytes: 0 })
    }

    /// A session's state.
    pub fn session_data(&self, id: &str) -> Option<BTreeMap<String, String>> {
        self.session(id)?;
        let c = self.c.lock();
        let r = c
            .prepare("SELECT key, value FROM session_kv WHERE session = ?1")
            .and_then(|mut s| s.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<BTreeMap<String, String>>>());
        Self::report("reading a session", r)
    }

    /// One key of a session's state.
    pub fn session_value(&self, id: &str, key: &str) -> Option<String> {
        let c = self.c.lock();
        c.query_row("SELECT value FROM session_kv WHERE session = ?1 AND key = ?2", params![id, key], |r| r.get(0)).ok()
    }

    /// Change a session's state: keys set, keys removed.
    pub fn patch_session(&self, id: &str, set: &BTreeMap<String, String>, del: &[String]) -> Result<(), String> {
        let info = self.session(id).ok_or("no such session")?;
        let adding: usize = set.iter().map(|(k, v)| k.len() + v.len()).sum();
        if info.bytes as usize + adding > MAX_SESSION_BYTES {
            return Err(format!("the session would be over {} MB", MAX_SESSION_BYTES >> 20));
        }
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        for (k, v) in set {
            t.execute(
                "INSERT INTO session_kv (session, key, value) VALUES (?1, ?2, ?3) ON CONFLICT(session, key) DO UPDATE SET value = ?3",
                params![id, k, v],
            )
            .map_err(|e| e.to_string())?;
        }
        for k in del {
            t.execute("DELETE FROM session_kv WHERE session = ?1 AND key = ?2", params![id, k]).map_err(|e| e.to_string())?;
        }
        t.execute("UPDATE sessions SET used_ms = ?2 WHERE id = ?1", params![id, now_ms()]).map_err(|e| e.to_string())?;
        t.commit().map_err(|e| e.to_string())
    }

    pub fn touch_session(&self, id: &str) {
        let c = self.c.lock();
        Self::report("a session's use", c.execute("UPDATE sessions SET used_ms = ?2 WHERE id = ?1", params![id, now_ms()]));
    }

    pub fn rename_session(&self, id: &str, name: &str) -> Result<SessionInfo, String> {
        let name = clean_name(name)?;
        let c = self.c.lock();
        match c.execute("UPDATE sessions SET name = ?2 WHERE id = ?1", params![id, name]) {
            Ok(0) => Err("no such session".into()),
            Ok(_) => {
                drop(c);
                self.session(id).ok_or_else(|| "no such session".into())
            }
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation => {
                Err(format!("there's already a session called {name}"))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Remove a session, with its state and blobs.
    pub fn delete_session(&self, id: &str) -> Result<(), String> {
        let c = self.c.lock();
        match c.execute("DELETE FROM sessions WHERE id = ?1", [id]) {
            Ok(0) => Err("no such session".into()),
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    // A session's blobs: (store, key) → bytes, with the page's description.

    pub fn blobs(&self, session: &str, store: &str) -> Vec<BlobInfo> {
        let c = self.c.lock();
        let r = c.prepare("SELECT key, meta, LENGTH(data) FROM blobs WHERE session = ?1 AND store = ?2 ORDER BY key").and_then(|mut s| {
            s.query_map(params![session, store], |r| Ok(BlobInfo { key: r.get(0)?, meta: r.get(1)?, bytes: r.get(2)? }))?.collect()
        });
        Self::report("listing blobs", r).unwrap_or_default()
    }

    pub fn blob(&self, session: &str, store: &str, key: &str) -> Option<Vec<u8>> {
        let c = self.c.lock();
        Self::report(
            "reading a blob",
            c.query_row("SELECT data FROM blobs WHERE session = ?1 AND store = ?2 AND key = ?3", params![session, store, key], |r| r.get(0)).optional(),
        )
        .flatten()
    }

    pub fn put_blob(&self, session: &str, store: &str, key: &str, meta: &str, data: &[u8]) -> Result<(), String> {
        if data.len() > MAX_BLOB_BYTES {
            return Err(format!("over {} MB", MAX_BLOB_BYTES >> 20));
        }
        self.session(session).ok_or("no such session")?;
        let c = self.c.lock();
        c.execute(
            "INSERT INTO blobs (session, store, key, meta, data) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(session, store, key) DO UPDATE SET meta = ?4, data = ?5",
            params![session, store, key, meta, data],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    pub fn delete_blob(&self, session: &str, store: &str, key: &str) -> bool {
        let c = self.c.lock();
        Self::report("removing a blob", c.execute("DELETE FROM blobs WHERE session = ?1 AND store = ?2 AND key = ?3", params![session, store, key]))
            .is_some_and(|n| n > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kv(p: &[(&str, &str)]) -> BTreeMap<String, String> {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn sessions_are_kept_patched_renamed_and_removed() {
        let dir = std::env::temp_dir().join(format!("hl2trx-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("hl2trx.db");
        let id = {
            let db = Db::open(Some(path.clone()));
            assert!(db.fresh);
            let s = db.create_session("  Shack\tPC ", &kv(&[("hl2trx.layout", "{\"a\":1}")])).unwrap();
            assert_eq!(s.name, "Shack PC");
            assert!(db.create_session("shack pc", &BTreeMap::new()).is_err(), "names are unique, whatever the case");
            assert!(db.create_session(" \u{7} ", &BTreeMap::new()).is_err());
            db.patch_session(&s.id, &kv(&[("hl2trx.volume", "0.5"), ("hl2trx.layout", "{\"a\":2}")]), &[]).unwrap();
            db.put_blob(&s.id, "voice", "1", "{\"name\":\"CQ\"}", &[1, 2, 3]).unwrap();
            s.id
        };
        let db = Db::open(Some(path));
        assert!(!db.fresh);
        let d = db.session_data(&id).unwrap();
        assert_eq!(d, kv(&[("hl2trx.layout", "{\"a\":2}"), ("hl2trx.volume", "0.5")]));
        db.patch_session(&id, &BTreeMap::new(), &["hl2trx.volume".into()]).unwrap();
        assert_eq!(db.session_data(&id).unwrap().len(), 1);
        assert_eq!(db.blobs(&id, "voice"), vec![BlobInfo { key: "1".into(), meta: "{\"name\":\"CQ\"}".into(), bytes: 3 }]);
        assert_eq!(db.blob(&id, "voice", "1").unwrap(), vec![1, 2, 3]);
        let other = db.create_session("Laptop", &BTreeMap::new()).unwrap();
        assert!(db.rename_session(&other.id, "SHACK PC").is_err());
        assert_eq!(db.rename_session(&other.id, "Portable").unwrap().name, "Portable");
        assert!(db.patch_session("nope", &BTreeMap::new(), &[]).is_err());
        db.delete_session(&id).unwrap();
        assert!(db.session_data(&id).is_none());
        assert!(db.blob(&id, "voice", "1").is_none(), "its blobs go with it");
        assert_eq!(db.sessions().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_and_radios() {
        let db = Db::memory();
        assert_eq!(db.setting("access.token"), None);
        db.set_setting("access.token", Some("pw"));
        assert_eq!(db.setting("access.token").as_deref(), Some("pw"));
        db.set_setting("access.token", None);
        assert_eq!(db.setting("access.token"), None);
        db.save_radios(&[("00:1c:c0:a2:3f:14".into(), "{}".into()), ("00:1c:c0:a2:3f:15".into(), "{\"name\":\"b\"}".into())]);
        db.save_radios(&[("00:1c:c0:a2:3f:15".into(), "{\"name\":\"c\"}".into())]);
        assert_eq!(db.radios(), vec![("00:1c:c0:a2:3f:15".to_string(), "{\"name\":\"c\"}".to_string())]);
    }
}
