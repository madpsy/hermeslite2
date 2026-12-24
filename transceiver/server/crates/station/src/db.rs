//! The server's state: one SQLite database (`hl2trx.db` in the platform's data directory: `~/Library/Application
//! Support/hl2trx` on macOS, `~/.local/share/hl2trx` on Linux, `%APPDATA%\hl2trx` on Windows). Nothing in it is meant
//! to be edited by hand: every setting is made from the pages.
//!
//! - `settings`: the station's own (the remote-access password, the radios removed).
//! - `radios`: each radio's settings (by MAC), as JSON.
//! - `sessions` and `session_kv`: the saved sessions: each one everything a page remembers (its layout, receivers,
//!   profiles, memories, ...), chosen when a page loads. The browser keeps nothing.
//! - `transcripts`: what speech-to-text wrote, saved from its window (transcripts.rs).
//! - `bookmarks`: named frequencies, shared by every session (bookmarks.rs).
//! - `visits` and `blocks`: who has used the pages, and the addresses kept out (visits.rs).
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
    pub(crate) c: Mutex<Connection>,
    path: Option<PathBuf>,
    /// The country file, for the logbook's filters (`logfilter`).
    countries: crate::logfilter::Table,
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

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A session's name: spaces collapsed, control characters dropped, 1–40 characters.
pub fn clean_name(name: &str) -> Result<String, String> {
    let s: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let s: String = s.chars().take(40).collect();
    if s.is_empty() { Err("a name, please".into()) } else { Ok(s) }
}

impl Db {
    /// Open (or make) the database at `path` (None: the default). One that can't be opened is reported, and an
    /// in-memory one used: the server runs, but keeps nothing this run.
    pub fn open(path: Option<PathBuf>) -> Db {
        let path = path.or_else(default_path);
        if let Some(p) = &path {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            // (a restore staged last run: put in place before anything reads the database)
            match crate::backup::apply_staged(p, now_ms()) {
                Ok(Some(kept)) => {
                    tracing::warn!("state: a backup restored; what it replaced is kept in {}", kept.display())
                }
                Ok(None) => {}
                Err(e) => tracing::error!("state: the restore couldn't be put in place: {e}"),
            }
            let fresh = !p.exists();
            let countries = crate::logfilter::Table::default();
            match Connection::open(p).map_err(|e| e.to_string()).and_then(|c| Self::init(&c, &countries).map(|_| c)) {
                Ok(c) => {
                    tracing::info!("state: {}", p.display());
                    return Db { c: Mutex::new(c), path: path.clone(), countries, fresh };
                }
                Err(e) => tracing::error!("state: {}: {e}; nothing will be kept this run", p.display()),
            }
        }
        Self::memory()
    }

    /// In memory (tests; or when the file can't be opened).
    pub fn memory() -> Db {
        let c = Connection::open_in_memory().expect("an in-memory database");
        let countries = crate::logfilter::Table::default();
        Self::init(&c, &countries).expect("the schema");
        Db { c: Mutex::new(c), path: None, countries, fresh: true }
    }

    /// The country file the logbook's filters look calls up in, from now on.
    pub fn set_countries(&self, t: crate::cty::Countries) {
        *self.countries.write() = std::sync::Arc::new(t);
    }

    fn init(c: &Connection, countries: &crate::logfilter::Table) -> Result<(), String> {
        crate::logfilter::functions(c, countries).map_err(|e| e.to_string())?;
        c.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA cache_size = -32000; -- KiB, as much as is used: a change to a whole log goes round and round in 2 MB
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
                 PRIMARY KEY (session, store, key));
             CREATE TABLE IF NOT EXISTS tx_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 session TEXT NOT NULL, mac TEXT NOT NULL, start_ms INTEGER NOT NULL,
                 duration_s REAL NOT NULL, freq_hz REAL NOT NULL, band TEXT NOT NULL, mode TEXT NOT NULL,
                 label TEXT NOT NULL, text TEXT NOT NULL, result TEXT NOT NULL, cut INTEGER NOT NULL,
                 call TEXT NOT NULL, locator TEXT NOT NULL, address TEXT NOT NULL, radio_name TEXT NOT NULL,
                 peak_w REAL NOT NULL, swr_max REAL NOT NULL, data BLOB NOT NULL,
                 UNIQUE (session, mac, start_ms));
             CREATE INDEX IF NOT EXISTS tx_log_session ON tx_log (session, start_ms);
             CREATE TABLE IF NOT EXISTS logbooks (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 station_call TEXT NOT NULL, operator TEXT NOT NULL, my_grid TEXT NOT NULL, contest TEXT NOT NULL,
                 settings TEXT NOT NULL DEFAULT '{}', created_ms INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS qso_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 book INTEGER NOT NULL REFERENCES logbooks(id) ON DELETE CASCADE,
                 call TEXT NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, freq_hz REAL NOT NULL,
                 band TEXT NOT NULL, mode TEXT NOT NULL, fields TEXT NOT NULL,
                 created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS qso_log_book_time ON qso_log (book, start_ms);
             CREATE INDEX IF NOT EXISTS qso_log_call ON qso_log (call);
             CREATE TABLE IF NOT EXISTS lookup_cache (
                 source TEXT NOT NULL, key TEXT NOT NULL, json TEXT NOT NULL, data BLOB NOT NULL, at_ms INTEGER NOT NULL,
                 PRIMARY KEY (source, key));
             CREATE TABLE IF NOT EXISTS log_services (
                 book INTEGER NOT NULL REFERENCES logbooks(id) ON DELETE CASCADE, service TEXT NOT NULL,
                 config TEXT NOT NULL DEFAULT '{}', held TEXT NOT NULL DEFAULT '',
                 last_ok_ms INTEGER NOT NULL DEFAULT 0, last_error TEXT NOT NULL DEFAULT '',
                 PRIMARY KEY (book, service));
             CREATE TABLE IF NOT EXISTS log_uploads (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 book INTEGER NOT NULL REFERENCES logbooks(id) ON DELETE CASCADE,
                 qso INTEGER REFERENCES qso_log(id) ON DELETE CASCADE,
                 service TEXT NOT NULL, kind TEXT NOT NULL, data TEXT NOT NULL DEFAULT '{}',
                 due_ms INTEGER NOT NULL, tries INTEGER NOT NULL DEFAULT 0, rev INTEGER NOT NULL DEFAULT 0,
                 error TEXT NOT NULL DEFAULT '', failed INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL);
             CREATE UNIQUE INDEX IF NOT EXISTS log_uploads_send ON log_uploads (qso, service) WHERE kind = 'send';
             CREATE TABLE IF NOT EXISTS log_accounts (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, service TEXT NOT NULL, callsign TEXT NOT NULL,
                 label TEXT NOT NULL DEFAULT '', config TEXT NOT NULL DEFAULT '{}', held TEXT NOT NULL DEFAULT '',
                 last_ok_ms INTEGER NOT NULL DEFAULT 0, last_error TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS transcripts (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, call TEXT NOT NULL, radio TEXT NOT NULL, freq_hz INTEGER NOT NULL,
                 mode TEXT NOT NULL, lang TEXT NOT NULL, from_ms INTEGER NOT NULL, to_ms INTEGER NOT NULL,
                 saved_ms INTEGER NOT NULL, count INTEGER NOT NULL, tx_count INTEGER NOT NULL,
                 text TEXT NOT NULL, data TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS transcripts_time ON transcripts (from_ms);
             CREATE TABLE IF NOT EXISTS swr_sweeps (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, mac TEXT NOT NULL, radio TEXT NOT NULL,
                 antenna TEXT NOT NULL, name TEXT NOT NULL DEFAULT '', best TEXT NOT NULL, data TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS swr_sweeps_mac ON swr_sweeps (mac, at_ms);
             CREATE INDEX IF NOT EXISTS log_uploads_due ON log_uploads (failed, due_ms);",
        )
        .map_err(|e| e.to_string())?;
        // (columns added since: to a database made before them)
        Self::add_column(c, "qso_log", "sync", "TEXT NOT NULL DEFAULT '{}'")?;
        Self::visits_schema(c).map_err(|e| e.to_string())?;
        Self::bookmarks_schema(c).map_err(|e| e.to_string())?;
        Self::confirm_schema(c).map_err(|e| e.to_string())?;
        Self::logedit_schema(c).map_err(|e| e.to_string())?;
        crate::upload::migrate_accounts(c).map_err(|e| e.to_string())
    }

    fn add_column(c: &Connection, table: &str, column: &str, def: &str) -> Result<(), String> {
        let has = c
            .prepare(&format!("SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1"))
            .and_then(|mut s| s.exists([column]))
            .map_err(|e| e.to_string())?;
        if !has {
            c.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {def}")).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Where it is kept (the radios' caches go beside it).
    pub fn dir(&self) -> Option<PathBuf> {
        self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(crate) fn report<T>(what: &str, r: rusqlite::Result<T>) -> Option<T> {
        r.map_err(|e| tracing::error!("state: {what}: {e}")).ok()
    }

    // The station's settings.

    pub fn setting(&self, key: &str) -> Option<String> {
        let c = self.c.lock();
        Self::report(
            "reading a setting",
            c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional(),
        )
        .flatten()
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) {
        let c = self.c.lock();
        let r = match value {
            Some(v) => c.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
                params![key, v],
            ),
            None => c.execute("DELETE FROM settings WHERE key = ?1", [key]),
        };
        Self::report("saving a setting", r);
    }

    // The radios' settings (JSON, by MAC).

    pub fn radios(&self) -> Vec<(String, String)> {
        let c = self.c.lock();
        let r = c
            .prepare("SELECT mac, json FROM radios ORDER BY rowid")
            .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect());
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

    // Lookups kept (a QRZ.com record by call, and its picture): by source and key, JSON and bytes, with when kept.

    /// What `source` kept under `key` (its JSON; when it was kept, ms), if kept within `max_age_ms`.
    pub fn cached(&self, source: &str, key: &str, max_age_ms: i64) -> Option<(String, i64)> {
        let c = self.c.lock();
        let r = c
            .query_row(
                "SELECT json, at_ms FROM lookup_cache WHERE source = ?1 AND key = ?2 AND at_ms >= ?3",
                params![source, key, now_ms() - max_age_ms],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional();
        Self::report("reading a cached lookup", r).flatten()
    }

    /// The bytes kept with it (a picture), if any, however old.
    pub fn cached_data(&self, source: &str, key: &str) -> Option<Vec<u8>> {
        let c = self.c.lock();
        let r = c
            .query_row("SELECT data FROM lookup_cache WHERE source = ?1 AND key = ?2", params![source, key], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .optional();
        Self::report("reading a cached lookup's data", r).flatten().filter(|d| !d.is_empty())
    }

    /// Keep it (now), with its bytes (empty: none); and forget `source`'s older than `drop_after_ms`, so the table
    /// doesn't grow.
    pub fn put_cached(&self, source: &str, key: &str, json: &str, data: &[u8], drop_after_ms: i64) {
        let c = self.c.lock();
        let r = c.execute(
            "INSERT INTO lookup_cache (source, key, json, data, at_ms) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(source, key) DO UPDATE SET json = ?3, data = ?4, at_ms = ?5",
            params![source, key, json, data, now_ms()],
        );
        Self::report("caching a lookup", r);
        let r = c.execute(
            "DELETE FROM lookup_cache WHERE source = ?1 AND at_ms < ?2",
            params![source, now_ms() - drop_after_ms],
        );
        Self::report("pruning the lookup cache", r);
    }

    /// Forget everything `source` kept.
    pub fn clear_cached(&self, source: &str) {
        let c = self.c.lock();
        Self::report("clearing the lookup cache", c.execute("DELETE FROM lookup_cache WHERE source = ?1", [source]));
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

    /// A radio's MAC address changed: everything kept under the old one goes under the new (its corrections, its
    /// overs in the TX log and its sweeps, the server's settings that name it, and what each session keeps for it).
    /// The radios' own settings are `Config`'s to move. `not`: settings left alone.
    pub fn move_mac(&self, from: &str, to: &str, not: &[&str]) {
        let mut c = self.c.lock();
        let r = (|| {
            let t = c.transaction()?;
            let p = params![from, to];
            t.execute("DELETE FROM ps_corrections WHERE mac = ?2 AND ?1 <> ?2", p)?;
            t.execute("UPDATE ps_corrections SET mac = ?2 WHERE mac = ?1", p)?;
            t.execute("UPDATE OR IGNORE tx_log SET mac = ?2 WHERE mac = ?1", p)?;
            t.execute("UPDATE swr_sweeps SET mac = ?2 WHERE mac = ?1", p)?;
            let keys: Vec<String> = t
                .prepare("SELECT key FROM settings WHERE instr(key, ?1) OR instr(value, ?1)")?
                .query_map([from], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for k in keys.iter().filter(|k| !not.contains(&k.as_str())) {
                t.execute(
                    "UPDATE OR REPLACE settings SET key = replace(key, ?1, ?2), value = replace(value, ?1, ?2) WHERE key = ?3",
                    params![from, to, k],
                )?;
            }
            t.execute(
                "UPDATE OR REPLACE session_kv SET key = replace(key, ?1, ?2), value = replace(value, ?1, ?2)
                 WHERE instr(key, ?1) OR instr(value, ?1)",
                p,
            )?;
            t.commit()
        })();
        Self::report("moving a radio's settings to its new MAC address", r);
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
                s.query_map([], |r| {
                    Ok(SessionInfo {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        created_ms: r.get(2)?,
                        used_ms: r.get(3)?,
                        bytes: r.get(4)?,
                    })
                })?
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
        if t.query_row("SELECT 1 FROM sessions WHERE name = ?1", [&name], |_| Ok(()))
            .optional()
            .map_err(|e| e.to_string())?
            .is_some()
        {
            return Err(format!("there's already a session called {name}"));
        }
        t.execute(
            "INSERT INTO sessions (id, name, created_ms, used_ms) VALUES (?1, ?2, ?3, ?3)",
            params![id, name, now],
        )
        .map_err(|e| e.to_string())?;
        for (k, v) in data {
            t.execute("INSERT INTO session_kv (session, key, value) VALUES (?1, ?2, ?3)", params![id, k, v])
                .map_err(|e| e.to_string())?;
        }
        t.commit().map_err(|e| e.to_string())?;
        Ok(SessionInfo { id, name, created_ms: now, used_ms: now, bytes: 0 })
    }

    /// A session's state.
    pub fn session_data(&self, id: &str) -> Option<BTreeMap<String, String>> {
        self.session(id)?;
        let c = self.c.lock();
        let r = c.prepare("SELECT key, value FROM session_kv WHERE session = ?1").and_then(|mut s| {
            s.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<BTreeMap<String, String>>>()
        });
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
            t.execute("DELETE FROM session_kv WHERE session = ?1 AND key = ?2", params![id, k])
                .map_err(|e| e.to_string())?;
        }
        t.execute("UPDATE sessions SET used_ms = ?2 WHERE id = ?1", params![id, now_ms()])
            .map_err(|e| e.to_string())?;
        t.commit().map_err(|e| e.to_string())
    }

    pub fn touch_session(&self, id: &str) {
        let c = self.c.lock();
        Self::report(
            "a session's use",
            c.execute("UPDATE sessions SET used_ms = ?2 WHERE id = ?1", params![id, now_ms()]),
        );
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

    /// Remove a session, with its state, blobs and TX log.
    pub fn delete_session(&self, id: &str) -> Result<(), String> {
        let c = self.c.lock();
        match c.execute("DELETE FROM sessions WHERE id = ?1", [id]) {
            Ok(0) => Err("no such session".into()),
            Ok(_) => {
                Self::report("deleting a session's TX log", c.execute("DELETE FROM tx_log WHERE session = ?1", [id]));
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// A saved session's id by its name.
    pub fn session_id(&self, name: &str) -> Option<String> {
        let c = self.c.lock();
        Self::report(
            "finding a session",
            c.query_row("SELECT id FROM sessions WHERE name = ?1", [name], |r| r.get(0)).optional(),
        )
        .flatten()
    }

    // The TX log: each over a session sent, its columns for searching and the whole record (`data`, the server's
    // encoding) beside them.

    /// An over into `session`'s log; its id (the one already there, if every page of the session sent it: a copy
    /// with the station's call fills in one logged without, by a page that hadn't said it).
    pub fn put_tx_over(&self, r: &TxLogRow) -> Option<i64> {
        let c = self.c.lock();
        let ins = c.execute(
            "INSERT OR IGNORE INTO tx_log
                 (session, mac, start_ms, duration_s, freq_hz, band, mode, label, text, result, cut, call, locator, address, radio_name,
                  peak_w, swr_max, data)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
             ON CONFLICT (session, mac, start_ms) DO UPDATE SET call = excluded.call, locator = excluded.locator, data = excluded.data
                 WHERE tx_log.call = '' AND excluded.call != ''",
            params![
                r.session, r.mac, r.start_ms, r.duration_s, r.freq_hz, r.band, r.mode, r.label, r.text, r.result, r.cut, r.call, r.locator,
                r.address, r.radio_name, r.peak_w, r.swr_max, r.data
            ],
        );
        Self::report("logging an over", ins)?;
        Self::report(
            "logging an over",
            c.query_row(
                "SELECT id FROM tx_log WHERE session = ?1 AND mac = ?2 AND start_ms = ?3",
                params![r.session, r.mac, r.start_ms],
                |x| x.get(0),
            ),
        )
    }

    /// A page of `session`'s log as `f` asks, and what all of it that matches comes to.
    pub fn tx_history(&self, session: &str, f: &TxFilter) -> TxPage {
        let mut w = vec!["session = ?1".to_string()];
        let mut args: Vec<rusqlite::types::Value> = vec![session.to_string().into()];
        let s = f.search.trim();
        if !s.is_empty() {
            // (contains, case ignored; the pattern's own % and _ taken literally)
            let like = format!("%{}%", s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            args.push(like.into());
            let n = args.len();
            w.push(format!(
                "(mode LIKE ?{n} ESCAPE '\\' OR text LIKE ?{n} ESCAPE '\\' OR label LIKE ?{n} ESCAPE '\\' \
                  OR result LIKE ?{n} ESCAPE '\\' OR call LIKE ?{n} ESCAPE '\\' OR radio_name LIKE ?{n} ESCAPE '\\' OR address LIKE ?{n} ESCAPE '\\' OR CAST(CAST(freq_hz / 1000 AS INTEGER) AS TEXT) LIKE ?{n} ESCAPE '\\')"
            ));
        }
        let mut arg = |w: &mut Vec<String>, sql: &str, v: rusqlite::types::Value| {
            args.push(v);
            w.push(sql.replace('?', &format!("?{}", args.len())));
        };
        if !f.mode.is_empty() {
            arg(&mut w, "mode = ?", f.mode.clone().into());
        }
        if !f.band.is_empty() {
            arg(&mut w, "band = ?", f.band.clone().into());
        }
        if !f.radio.is_empty() {
            arg(&mut w, "mac = ?", f.radio.clone().into());
        }
        if f.from_ms > 0 {
            arg(&mut w, "start_ms >= ?", f.from_ms.into());
        }
        if f.to_ms > 0 {
            arg(&mut w, "start_ms < ?", f.to_ms.into());
        }
        if f.cut_only {
            w.push("cut = 1".into());
        }
        let wh = w.join(" AND ");
        let col = match f.sort.as_str() {
            "duration" => "duration_s",
            "freq" => "freq_hz",
            "mode" => "mode",
            "peak" => "peak_w",
            "swr" => "swr_max",
            _ => "start_ms",
        };
        let dir = if f.ascending { "ASC" } else { "DESC" };
        let limit = if f.limit == 0 { 25 } else { f.limit.min(200) };
        let c = self.c.lock();
        let p = rusqlite::params_from_iter(args.iter());
        let mut page = TxPage::default();
        if let Some((n, t, sw, pk)) = Self::report(
            "the TX log",
            c.query_row(
                &format!("SELECT COUNT(*), COALESCE(SUM(duration_s), 0), COALESCE(MAX(swr_max), 0), COALESCE(MAX(peak_w), 0) FROM tx_log WHERE {wh}"),
                p,
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?)),
            ),
        ) {
            (page.total, page.total_s, page.swr_max, page.peak_w) = (n as u32, t, sw, pk);
        }
        let rows = c
            .prepare(&format!(
                "SELECT id, session, mac, start_ms, duration_s, freq_hz, band, mode, label, text, result, cut, peak_w, swr_max, data, call, locator, address, radio_name
                 FROM tx_log WHERE {wh} ORDER BY {col} {dir}, id {dir} LIMIT {limit} OFFSET {}",
                f.offset
            ))
            .and_then(|mut st| st.query_map(rusqlite::params_from_iter(args.iter()), Self::tx_row)?.collect::<rusqlite::Result<Vec<_>>>());
        page.rows = Self::report("the TX log", rows).unwrap_or_default();
        let distinct = |col: &str| -> Vec<String> {
            let r = c
                .prepare(&format!("SELECT DISTINCT {col} FROM tx_log WHERE session = ?1 ORDER BY {col}"))
                .and_then(|mut st| st.query_map([session], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>());
            Self::report("the TX log", r).unwrap_or_default()
        };
        page.modes = distinct("mode");
        page.bands = distinct("band");
        page.radios = distinct("mac");
        // (each radio's latest name)
        page.radio_names = page
            .radios
            .iter()
            .map(|m| {
                c.query_row(
                    "SELECT radio_name FROM tx_log WHERE session = ?1 AND mac = ?2 ORDER BY start_ms DESC LIMIT 1",
                    params![session, m],
                    |r| r.get(0),
                )
                .unwrap_or_default()
            })
            .collect();
        page.all = Self::report(
            "the TX log",
            c.query_row("SELECT COUNT(*) FROM tx_log WHERE session = ?1", [session], |r| r.get::<_, i64>(0)),
        )
        .unwrap_or(0) as u32;
        page
    }

    fn tx_row(r: &rusqlite::Row) -> rusqlite::Result<TxLogRow> {
        Ok(TxLogRow {
            id: r.get(0)?,
            session: r.get(1)?,
            mac: r.get(2)?,
            start_ms: r.get(3)?,
            duration_s: r.get(4)?,
            freq_hz: r.get(5)?,
            band: r.get(6)?,
            mode: r.get(7)?,
            label: r.get(8)?,
            text: r.get(9)?,
            result: r.get(10)?,
            cut: r.get(11)?,
            peak_w: r.get(12)?,
            swr_max: r.get(13)?,
            data: r.get(14)?,
            call: r.get(15)?,
            locator: r.get(16)?,
            address: r.get(17)?,
            radio_name: r.get(18)?,
        })
    }

    /// One over of `session`'s log.
    pub fn tx_over(&self, session: &str, id: i64) -> Option<TxLogRow> {
        let c = self.c.lock();
        Self::report(
            "the TX log",
            c.query_row(
                "SELECT id, session, mac, start_ms, duration_s, freq_hz, band, mode, label, text, result, cut, peak_w, swr_max, data, call, locator, address, radio_name
                 FROM tx_log WHERE session = ?1 AND id = ?2",
                params![session, id],
                Self::tx_row,
            )
            .optional(),
        )
        .flatten()
    }

    /// Remove overs from `session`'s log (`all`: every one); how many went.
    pub fn delete_tx(&self, session: &str, ids: &[i64], all: bool) -> usize {
        let c = self.c.lock();
        if all {
            return Self::report("the TX log", c.execute("DELETE FROM tx_log WHERE session = ?1", [session]))
                .unwrap_or(0);
        }
        ids.iter()
            .map(|id| {
                Self::report(
                    "the TX log",
                    c.execute("DELETE FROM tx_log WHERE session = ?1 AND id = ?2", params![session, id]),
                )
                .unwrap_or(0)
            })
            .sum()
    }

    // A session's blobs: (store, key) → bytes, with the page's description.

    pub fn blobs(&self, session: &str, store: &str) -> Vec<BlobInfo> {
        let c = self.c.lock();
        let r = c
            .prepare("SELECT key, meta, LENGTH(data) FROM blobs WHERE session = ?1 AND store = ?2 ORDER BY key")
            .and_then(|mut s| {
                s.query_map(params![session, store], |r| {
                    Ok(BlobInfo { key: r.get(0)?, meta: r.get(1)?, bytes: r.get(2)? })
                })?
                .collect()
            });
        Self::report("listing blobs", r).unwrap_or_default()
    }

    pub fn blob(&self, session: &str, store: &str, key: &str) -> Option<Vec<u8>> {
        let c = self.c.lock();
        Self::report(
            "reading a blob",
            c.query_row(
                "SELECT data FROM blobs WHERE session = ?1 AND store = ?2 AND key = ?3",
                params![session, store, key],
                |r| r.get(0),
            )
            .optional(),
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
        Self::report(
            "removing a blob",
            c.execute("DELETE FROM blobs WHERE session = ?1 AND store = ?2 AND key = ?3", params![session, store, key]),
        )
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
    fn lookups_are_cached_for_a_time_with_their_data() {
        let db = Db::memory();
        db.put_cached("qrz", "G4ABC", "{\"call\":\"G4ABC\"}", b"JPEG", 7 * 86_400_000);
        db.put_cached("qrz", "ZZ9ZZZ", "null", b"", 7 * 86_400_000);
        assert_eq!(db.cached("qrz", "G4ABC", 1000).map(|c| c.0).as_deref(), Some("{\"call\":\"G4ABC\"}"));
        assert_eq!(db.cached_data("qrz", "G4ABC").as_deref(), Some(&b"JPEG"[..]));
        assert_eq!(db.cached_data("qrz", "ZZ9ZZZ"), None);
        assert_eq!(db.cached("other", "G4ABC", 1000), None);
        // too old for the asker: not given (still kept until dropped)
        db.c.lock().execute("UPDATE lookup_cache SET at_ms = at_ms - 5000 WHERE key = 'G4ABC'", []).unwrap();
        assert_eq!(db.cached("qrz", "G4ABC", 1000), None);
        assert!(db.cached("qrz", "G4ABC", 10_000).is_some());
        // a put drops the source's older than it says
        db.put_cached("qrz", "K1ABC", "{}", b"", 2000);
        assert!(db.cached("qrz", "G4ABC", 10_000).is_none());
        assert!(db.cached("qrz", "K1ABC", 1000).is_some());
        db.clear_cached("qrz");
        assert!(db.cached("qrz", "K1ABC", 1000).is_none());
    }

    #[test]
    fn the_tx_log_keeps_searches_pages_and_removes_overs() {
        let db = Db::memory();
        let s = db.create_session("Shack", &BTreeMap::new()).unwrap();
        assert_eq!(db.session_id("shack").as_deref(), Some(s.id.as_str()));
        let row =
            |start: i64, mode: &str, text: &str, freq: f64, band: &str, peak: f64, swr: f64, cut: bool| TxLogRow {
                session: s.id.clone(),
                mac: "00:1c:c0:a2:3f:14".into(),
                start_ms: start,
                duration_s: 12.9,
                freq_hz: freq,
                band: band.into(),
                mode: mode.into(),
                text: text.into(),
                result: if cut { "radio: overflow".into() } else { "data sent".into() },
                cut,
                peak_w: peak,
                swr_max: swr,
                data: vec![start as u8],
                call: "M9PSY".into(),
                radio_name: "Shack HL2".into(),
                ..Default::default()
            };
        let a = db.put_tx_over(&row(1_000, "FT8", "CQ M9PSY IO85", 7.074e6, "40m", 3.8, 1.1, false)).unwrap();
        // (every page of the session sends the same over: kept once)
        assert_eq!(db.put_tx_over(&row(1_000, "FT8", "CQ M9PSY IO85", 7.074e6, "40m", 3.8, 1.1, false)), Some(a));
        let blank = db
            .put_tx_over(&TxLogRow { call: String::new(), ..row(500, "FT8", "", 7.074e6, "40m", 1.0, 1.0, false) })
            .unwrap();
        assert_eq!(
            db.put_tx_over(&TxLogRow { data: vec![9], ..row(500, "FT8", "", 7.074e6, "40m", 1.0, 1.0, false) }),
            Some(blank)
        );
        let b = db.tx_over(&s.id, blank).unwrap();
        assert_eq!((b.call.as_str(), b.data.as_slice()), ("M9PSY", &[9u8][..]), "the call filled in");
        assert_eq!(
            db.put_tx_over(&TxLogRow { call: "X1X".into(), ..row(500, "FT8", "", 7.074e6, "40m", 1.0, 1.0, false) }),
            Some(blank)
        );
        assert_eq!(db.tx_over(&s.id, blank).unwrap().call, "M9PSY", "a call kept");
        db.delete_tx(&s.id, &[blank], false);
        db.put_tx_over(&row(2_000, "RTTY", "RYRY 50%_OFF", 14.08e6, "20m", 4.1, 1.4, false)).unwrap();
        db.put_tx_over(&row(3_000, "USB", "", 14.2e6, "20m", 5.0, 2.6, true)).unwrap();
        let page = |f: TxFilter| db.tx_history(&s.id, &f);
        let all = page(TxFilter::default());
        assert_eq!((all.total, all.all, all.rows.len()), (3, 3, 3));
        assert_eq!(all.rows.iter().map(|r| r.start_ms).collect::<Vec<_>>(), [3_000, 2_000, 1_000], "newest first");
        assert!((all.total_s - 38.7).abs() < 1e-6 && all.swr_max == 2.6 && all.peak_w == 5.0);
        assert_eq!(
            (all.modes.clone(), all.bands.clone()),
            (vec!["FT8".to_string(), "RTTY".into(), "USB".into()], vec!["20m".to_string(), "40m".into()])
        );
        // Search: text, mode, the frequency in kHz; % and _ literally.
        assert_eq!(page(TxFilter { search: "io85".into(), ..Default::default() }).total, 1);
        assert_eq!(page(TxFilter { search: "m9psy".into(), ..Default::default() }).total, 3, "the call too");
        assert_eq!(
            page(TxFilter { search: "shack hl2".into(), ..Default::default() }).total,
            3,
            "the radio's name too"
        );
        assert_eq!(all.radio_names, ["Shack HL2"]);
        let other = db.create_session("Other", &BTreeMap::new()).unwrap();
        assert!(
            db.put_tx_over(&TxLogRow {
                session: other.id.clone(),
                ..row(1_000, "FT8", "", 7.074e6, "40m", 1.0, 1.0, false)
            })
            .is_some_and(|i| i != a)
        );
        assert_eq!(page(TxFilter { search: "rtty".into(), ..Default::default() }).total, 1);
        assert_eq!(page(TxFilter { search: "14080".into(), ..Default::default() }).total, 1);
        assert_eq!(page(TxFilter { search: "50%_".into(), ..Default::default() }).total, 1);
        assert_eq!(page(TxFilter { search: "5_%".into(), ..Default::default() }).total, 0);
        // Filters, sorting, paging.
        assert_eq!(page(TxFilter { band: "20m".into(), ..Default::default() }).total, 2);
        assert_eq!(page(TxFilter { cut_only: true, ..Default::default() }).rows[0].mode, "USB");
        assert_eq!(page(TxFilter { from_ms: 1_500, to_ms: 2_500, ..Default::default() }).rows[0].mode, "RTTY");
        let by_swr = page(TxFilter { sort: "swr".into(), ascending: true, ..Default::default() });
        assert_eq!(by_swr.rows.iter().map(|r| r.swr_max).collect::<Vec<_>>(), [1.1, 1.4, 2.6]);
        let p2 = page(TxFilter { limit: 2, offset: 2, ..Default::default() });
        assert_eq!((p2.total, p2.rows.len(), p2.rows[0].start_ms), (3, 1, 1_000));
        // One in full; another session's log isn't this one's.
        assert_eq!(db.tx_over(&s.id, a).unwrap().data, vec![1_000i64 as u8]);
        assert!(db.tx_over("someone else", a).is_none());
        // Removing: some, then the session with the rest.
        assert_eq!(db.delete_tx(&s.id, &[a], false), 1);
        assert_eq!(page(TxFilter::default()).total, 2);
        db.delete_session(&s.id).unwrap();
        assert_eq!(db.tx_history(&s.id, &TxFilter::default()).all, 0);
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
        assert_eq!(
            db.blobs(&id, "voice"),
            vec![BlobInfo { key: "1".into(), meta: "{\"name\":\"CQ\"}".into(), bytes: 3 }]
        );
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
        db.save_radios(&[
            ("00:1c:c0:a2:3f:14".into(), "{}".into()),
            ("00:1c:c0:a2:3f:15".into(), "{\"name\":\"b\"}".into()),
        ]);
        db.save_radios(&[("00:1c:c0:a2:3f:15".into(), "{\"name\":\"c\"}".into())]);
        assert_eq!(db.radios(), vec![("00:1c:c0:a2:3f:15".to_string(), "{\"name\":\"c\"}".to_string())]);
    }
}

/// One over in the TX log: its searchable columns and the whole record (`data`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TxLogRow {
    pub id: i64,
    pub session: String,
    pub mac: String,
    pub start_ms: i64,
    pub duration_s: f64,
    pub freq_hz: f64,
    pub band: String,
    pub mode: String,
    pub label: String,
    pub text: String,
    pub result: String,
    pub cut: bool,
    pub peak_w: f64,
    pub swr_max: f64,
    pub data: Vec<u8>,
    /// The station as the session had it set (its call and locator) when the over went out.
    pub call: String,
    pub locator: String,
    /// The radio: its address and name then (`mac` is its identity).
    pub address: String,
    pub radio_name: String,
}

/// What a page of the TX log is to hold (empty or 0: no filter).
#[derive(Clone, Debug, Default)]
pub struct TxFilter {
    pub search: String,
    pub mode: String,
    pub band: String,
    pub radio: String,
    pub from_ms: i64,
    pub to_ms: i64,
    pub cut_only: bool,
    pub sort: String,
    pub ascending: bool,
    pub offset: u32,
    pub limit: u32,
}

/// A page of the TX log, what everything matching comes to, and what the session's log holds.
#[derive(Clone, Debug, Default)]
pub struct TxPage {
    pub rows: Vec<TxLogRow>,
    pub total: u32,
    pub total_s: f64,
    pub swr_max: f64,
    pub peak_w: f64,
    pub modes: Vec<String>,
    pub bands: Vec<String>,
    pub radios: Vec<String>,
    pub radio_names: Vec<String>,
    pub all: u32,
}
