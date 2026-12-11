//! The logbooks: QSOs kept in the database, in logbooks the whole station shares (every session and page): one for
//! everyday operating, one for each contest or callsign. A logbook names the station it is for (its callsign,
//! operator and locator) and a contest (ADIF's CONTEST_ID), which each QSO logged into it takes unless it says
//! otherwise.
//!
//! A QSO is its ADIF fields, all of them (`adif::Fields`), kept whole as JSON, so any field ADIF has (and any other
//! program's, from an import) is kept and written out again: new fields need nothing here. The columns beside it
//! (call, start, frequency, band, mode) are what's searched and sorted on, read from the fields as they're kept.

use crate::adif::{self, Fields};
use crate::db::{Db, now_ms};
use rusqlite::{OptionalExtension, params};

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Logbook {
    pub id: i64,
    pub name: String,
    pub station_call: String,
    pub operator: String,
    pub my_grid: String,
    pub contest: String,
    /// The rest of what the page keeps for it (how dupes are counted, the exchange sent, ...): its own, kept as
    /// given (any keys, so a new setting needs nothing here).
    pub settings: serde_json::Map<String, serde_json::Value>,
    pub created_ms: i64,
    /// Its QSOs, and the latest one's start (0: none).
    pub count: i64,
    pub last_ms: i64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct QsoRow {
    pub id: i64,
    pub book: i64,
    pub fields: Fields,
    pub created_ms: i64,
    pub updated_ms: i64,
}

/// One QSO in the index every page keeps to look calls up as they're typed: in all the logbooks.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct IndexRow {
    pub id: i64,
    pub book: i64,
    pub call: String,
    pub start_ms: i64,
    pub band: String,
    pub mode: String,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Imported {
    pub added: usize,
    /// Already in the logbook (the same call, minute, band and mode).
    pub duplicates: usize,
    /// Records that aren't QSOs: their number in the file (from 1) and why.
    pub invalid: Vec<(usize, String)>,
}

/// A QSO saved on another page since this one read it.
pub const CONFLICT: &str = "changed on another page since you opened it: look again and redo your change";

const MAX_NAME: usize = 64;
const MAX_VALUE: usize = 4000;
const MAX_NOTES: usize = 65_536;

/// A field's name as ADIF has it (capitals, digits, underscores; an application's APP_X_Y too).
fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// The fields as kept: names in capitals, values trimmed (NOTES and COMMENT keep their lines), empty ones dropped,
/// the band from the frequency if it hasn't one, the mode in capitals. Refused: a bad name, a value too long.
pub fn clean(f: &Fields) -> Result<Fields, String> {
    let mut out = Fields::new();
    for (k, v) in f {
        let k = k.trim().to_ascii_uppercase();
        if !name_ok(&k) {
            return Err(format!("{k:?} isn't an ADIF field name"));
        }
        let v = if k == "NOTES" || k == "NOTES_INTL" || k == "COMMENT" { v.trim().replace("\r\n", "\n") } else { v.trim().to_string() };
        let max = if k.starts_with("NOTES") { MAX_NOTES } else { MAX_VALUE };
        if v.len() > max {
            return Err(format!("{k} is too long"));
        }
        if !v.is_empty() {
            out.insert(k, v);
        }
    }
    for k in ["CALL", "MODE", "SUBMODE", "STATION_CALLSIGN", "OPERATOR", "GRIDSQUARE", "MY_GRIDSQUARE"] {
        if let Some(v) = out.get_mut(k) {
            *v = if k.ends_with("GRIDSQUARE") { grid_case(v) } else { v.to_ascii_uppercase() };
        }
    }
    if !out.contains_key("BAND")
        && let Some(hz) = out.get("FREQ").and_then(|v| v.parse::<f64>().ok())
    {
        let b = adif::band_of(hz * 1e6);
        if !b.is_empty() {
            out.insert("BAND".into(), b.into());
        }
    }
    if let Some(b) = out.get_mut("BAND") {
        *b = b.to_ascii_lowercase();
    }
    Ok(out)
}

/// A locator as written: field letters in capitals, subsquare letters small ("IO75tv").
fn grid_case(g: &str) -> String {
    g.char_indices().map(|(i, c)| if (4..6).contains(&(i % 8)) { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() }).collect()
}

fn book_in(b: &Logbook) -> Result<Logbook, String> {
    let name = b.name.trim().to_string();
    if name.is_empty() {
        return Err("a logbook needs a name".into());
    }
    if name.len() > MAX_NAME {
        return Err("the name is too long".into());
    }
    let up = |s: &str| s.trim().to_ascii_uppercase();
    let out = Logbook {
        name,
        station_call: up(&b.station_call),
        operator: up(&b.operator),
        my_grid: grid_case(b.my_grid.trim()),
        contest: up(&b.contest),
        settings: b.settings.clone(),
        ..Default::default()
    };
    if serde_json::to_string(&out.settings).map_or(0, |s| s.len()) > 16_384 {
        return Err("its settings are too long".into());
    }
    for (what, v) in [("callsign", &out.station_call), ("operator", &out.operator), ("locator", &out.my_grid), ("contest", &out.contest)] {
        if v.len() > MAX_NAME {
            return Err(format!("the {what} is too long"));
        }
    }
    Ok(out)
}

fn unique(e: rusqlite::Error, name: &str) -> String {
    if e.to_string().contains("UNIQUE") { format!("there is already a logbook called {name}") } else { e.to_string() }
}

impl Db {
    // The logbooks.

    pub fn logbooks(&self) -> Vec<Logbook> {
        self.books_where("", None)
    }

    pub fn logbook(&self, id: i64) -> Option<Logbook> {
        self.books_where("WHERE b.id = ?1", Some(id)).pop()
    }

    fn books_where(&self, filter: &str, id: Option<i64>) -> Vec<Logbook> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(&format!(
                "SELECT b.id, b.name, b.station_call, b.operator, b.my_grid, b.contest, b.settings, b.created_ms,
                        (SELECT COUNT(*) FROM qso_log q WHERE q.book = b.id), (SELECT COALESCE(MAX(start_ms), 0) FROM qso_log q WHERE q.book = b.id)
                 FROM logbooks b {filter} ORDER BY b.name COLLATE NOCASE"
            ))?;
            let p: Vec<i64> = id.into_iter().collect();
            s.query_map(rusqlite::params_from_iter(p), |r| {
                Ok(Logbook {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    station_call: r.get(2)?,
                    operator: r.get(3)?,
                    my_grid: r.get(4)?,
                    contest: r.get(5)?,
                    settings: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
                    created_ms: r.get(7)?,
                    count: r.get(8)?,
                    last_ms: r.get(9)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading the logbooks", r).unwrap_or_default()
    }

    pub fn logbook_create(&self, b: &Logbook) -> Result<i64, String> {
        let b = book_in(b)?;
        let c = self.c.lock();
        c.execute(
            "INSERT INTO logbooks (name, station_call, operator, my_grid, contest, settings, created_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![b.name, b.station_call, b.operator, b.my_grid, b.contest, serde_json::to_string(&b.settings).unwrap_or_default(), now_ms()],
        )
        .map_err(|e| unique(e, &b.name))?;
        Ok(c.last_insert_rowid())
    }

    pub fn logbook_update(&self, id: i64, b: &Logbook) -> Result<(), String> {
        let b = book_in(b)?;
        let n = self
            .c
            .lock()
            .execute(
                "UPDATE logbooks SET name = ?2, station_call = ?3, operator = ?4, my_grid = ?5, contest = ?6, settings = ?7 WHERE id = ?1",
                params![id, b.name, b.station_call, b.operator, b.my_grid, b.contest, serde_json::to_string(&b.settings).unwrap_or_default()],
            )
            .map_err(|e| unique(e, &b.name))?;
        if n == 0 { Err("no such logbook".into()) } else { Ok(()) }
    }

    /// A logbook deleted with every QSO in it, only when `confirm` is its name (as the page has it typed): how many
    /// QSOs went.
    pub fn logbook_delete(&self, id: i64, confirm: &str) -> Result<i64, String> {
        let b = self.logbook(id).ok_or("no such logbook")?;
        if !confirm.trim().eq_ignore_ascii_case(&b.name) {
            return Err(format!("type the logbook's name ({}) to delete it", b.name));
        }
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        t.execute("DELETE FROM qso_log WHERE book = ?1", [id]).map_err(|e| e.to_string())?;
        t.execute("DELETE FROM logbooks WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
        t.commit().map_err(|e| e.to_string())?;
        Ok(b.count)
    }

    // Their QSOs.

    /// A QSO logged into a book: its fields cleaned, the book's station, operator, locator and contest where it
    /// doesn't give them.
    pub fn qso_add(&self, book: i64, fields: &Fields) -> Result<QsoRow, String> {
        let b = self.logbook(book).ok_or("no such logbook")?;
        let mut f = clean(fields)?;
        for (k, v) in [("STATION_CALLSIGN", &b.station_call), ("OPERATOR", &b.operator), ("MY_GRIDSQUARE", &b.my_grid), ("CONTEST_ID", &b.contest)] {
            if !v.is_empty() && !f.contains_key(k) {
                f.insert(k.into(), v.clone());
            }
        }
        let q = adif::qso(&f)?;
        let now = now_ms();
        let c = self.c.lock();
        // (the book deleted on another page since: the foreign key refuses it)
        c.execute(
            "INSERT INTO qso_log (book, call, start_ms, end_ms, freq_hz, band, mode, fields, created_ms, updated_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            params![book, q.call, q.start_ms, q.end_ms, q.freq_hz, q.band, q.mode, serde_json::to_string(&f).unwrap_or_default(), now],
        )
        .map_err(|e| if e.to_string().contains("FOREIGN KEY") { "no such logbook (deleted on another page?)".to_string() } else { e.to_string() })?;
        Ok(QsoRow { id: c.last_insert_rowid(), book, fields: f, created_ms: now, updated_ms: now })
    }

    /// A QSO's fields replaced (all of them: what's left out goes), or it moved to another book. `expect`: its
    /// `updated_ms` as the page read it: if it has changed since (another page saved it), nothing is written
    /// (CONFLICT), so no one's edit is lost. Read and written under one lock.
    pub fn qso_update(&self, id: i64, book: Option<i64>, fields: &Fields, expect: Option<i64>) -> Result<QsoRow, String> {
        let f = clean(fields)?;
        let q = adif::qso(&f)?;
        let c = self.c.lock();
        let old = c
            .query_row("SELECT id, book, fields, created_ms, updated_ms FROM qso_log WHERE id = ?1", [id], Self::row)
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or("no such QSO (deleted on another page?)")?;
        if expect.is_some_and(|e| e != old.updated_ms) {
            return Err(CONFLICT.into());
        }
        let book = book.unwrap_or(old.book);
        // (each save a later revision, two in one ms too)
        let now = now_ms().max(old.updated_ms + 1);
        c.execute(
            "UPDATE qso_log SET book = ?2, call = ?3, start_ms = ?4, end_ms = ?5, freq_hz = ?6, band = ?7, mode = ?8, fields = ?9, updated_ms = ?10 WHERE id = ?1",
            params![id, book, q.call, q.start_ms, q.end_ms, q.freq_hz, q.band, q.mode, serde_json::to_string(&f).unwrap_or_default(), now],
        )
        .map_err(|e| if e.to_string().contains("FOREIGN KEY") { "no such logbook".to_string() } else { e.to_string() })?;
        Ok(QsoRow { id, book, fields: f, created_ms: old.created_ms, updated_ms: now })
    }

    /// Other QSOs in a book sent the same serial (STX): their calls (a warning: it went out on the air already).
    pub fn serial_clash(&self, book: i64, id: i64, stx: &str) -> Vec<String> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare("SELECT call FROM qso_log WHERE book = ?1 AND id != ?2 AND json_extract(fields, '$.STX') = ?3")?;
            s.query_map(params![book, id, stx], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("checking a serial", r).unwrap_or_default()
    }

    pub fn qso_delete(&self, id: i64) -> Result<(), String> {
        let n = self.c.lock().execute("DELETE FROM qso_log WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
        if n == 0 { Err("no such QSO".into()) } else { Ok(()) }
    }

    fn row(r: &rusqlite::Row) -> rusqlite::Result<QsoRow> {
        let f: String = r.get(2)?;
        Ok(QsoRow { id: r.get(0)?, book: r.get(1)?, fields: serde_json::from_str(&f).unwrap_or_default(), created_ms: r.get(3)?, updated_ms: r.get(4)? })
    }

    pub fn qso(&self, id: i64) -> Option<QsoRow> {
        let c = self.c.lock();
        Self::report("reading a QSO", c.query_row("SELECT id, book, fields, created_ms, updated_ms FROM qso_log WHERE id = ?1", [id], Self::row).optional()).flatten()
    }

    /// A book's QSOs, latest first: those matching `search` (in the call, or any field: a name, a note, an
    /// exchange), at most `limit`, from before `before_ms` (0: from now) for the next page.
    pub fn qsos(&self, book: i64, search: &str, limit: usize, before: Option<(i64, i64)>) -> Vec<QsoRow> {
        let c = self.c.lock();
        let like = format!("%{}%", search.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let (bt, bid) = before.unwrap_or((i64::MAX, i64::MAX));
        let r = (|| {
            let mut s = c.prepare(
                "SELECT id, book, fields, created_ms, updated_ms FROM qso_log
                 WHERE book = ?1 AND (?2 = '%%' OR call LIKE ?2 ESCAPE '\\' OR fields LIKE ?2 ESCAPE '\\')
                   AND (start_ms < ?3 OR (start_ms = ?3 AND id < ?4))
                 ORDER BY start_ms DESC, id DESC LIMIT ?5",
            )?;
            s.query_map(params![book, like, bt, bid, limit.clamp(1, 5000) as i64], Self::row)?.collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading QSOs", r).unwrap_or_default()
    }

    /// Every QSO of a book, oldest first, as its fields: for an export.
    pub fn qsos_all(&self, book: i64) -> Vec<Fields> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare("SELECT fields FROM qso_log WHERE book = ?1 ORDER BY start_ms, id")?;
            s.query_map([book], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading QSOs", r).unwrap_or_default().into_iter().map(|j| serde_json::from_str(&j).unwrap_or_default()).collect()
    }

    /// Every QSO in every book, briefly (call, start, band, mode): the pages' index for looking calls up.
    pub fn qso_index(&self) -> Vec<IndexRow> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare("SELECT id, book, call, start_ms, band, mode FROM qso_log ORDER BY start_ms, id")?;
            s.query_map([], |r| Ok(IndexRow { id: r.get(0)?, book: r.get(1)?, call: r.get(2)?, start_ms: r.get(3)?, band: r.get(4)?, mode: r.get(5)? }))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading the QSO index", r).unwrap_or_default()
    }

    /// Records from an ADIF file added to a book as they are (every field kept; nothing of the book's added):
    /// those already in it skipped, those that aren't QSOs counted with why. In one transaction.
    pub fn qso_import(&self, book: i64, records: &[Fields]) -> Result<Imported, String> {
        if self.logbook(book).is_none() {
            return Err("no such logbook".into());
        }
        let mut out = Imported::default();
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        {
            let mut have = std::collections::HashSet::new();
            let mut s = t.prepare("SELECT call, start_ms, band, mode FROM qso_log WHERE book = ?1").map_err(|e| e.to_string())?;
            let rows = s
                .query_map([book], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? / 60_000, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))
                .map_err(|e| e.to_string())?;
            for r in rows.flatten() {
                have.insert(r);
            }
            let mut ins = t
                .prepare("INSERT INTO qso_log (book, call, start_ms, end_ms, freq_hz, band, mode, fields, created_ms, updated_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)")
                .map_err(|e| e.to_string())?;
            let now = now_ms();
            for (i, rec) in records.iter().enumerate() {
                let f = match clean(rec) {
                    Ok(f) => f,
                    Err(e) => {
                        out.invalid.push((i + 1, e));
                        continue;
                    }
                };
                let q = match adif::qso(&f) {
                    Ok(q) => q,
                    Err(e) => {
                        out.invalid.push((i + 1, e));
                        continue;
                    }
                };
                if !have.insert((q.call.clone(), q.start_ms / 60_000, q.band.clone(), q.mode.clone())) {
                    out.duplicates += 1;
                    continue;
                }
                ins.execute(params![book, q.call, q.start_ms, q.end_ms, q.freq_hz, q.band, q.mode, serde_json::to_string(&f).unwrap_or_default(), now])
                    .map_err(|e| e.to_string())?;
                out.added += 1;
            }
        }
        t.commit().map_err(|e| e.to_string())?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn db(tag: &str) -> Arc<Db> {
        let dir = std::env::temp_dir().join(format!("hl2trx-logbook-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Arc::new(Db::open(Some(dir.join("hl2trx.db"))))
    }

    fn f(p: &[(&str, &str)]) -> Fields {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn book(name: &str, call: &str, contest: &str) -> Logbook {
        Logbook { name: name.into(), station_call: call.into(), contest: contest.into(), ..Default::default() }
    }

    #[test]
    fn logbooks_made_renamed_and_deleted_only_by_name() {
        let d = db("books");
        let a = d.logbook_create(&book("Main", "m9psy", "")).unwrap();
        let b = d.logbook_create(&book("CQWW CW 2026", "gm9psy", "cq-ww-cw")).unwrap();
        assert!(d.logbook_create(&book("main", "", "")).unwrap_err().contains("already"));
        assert!(d.logbook_create(&book("  ", "", "")).is_err());
        let all = d.logbooks();
        assert_eq!(all.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["CQWW CW 2026", "Main"]);
        assert_eq!((all[0].station_call.as_str(), all[0].contest.as_str()), ("GM9PSY", "CQ-WW-CW"));
        let mut settings = serde_json::Map::new();
        settings.insert("dupe".into(), "band-mode".into());
        d.logbook_update(a, &Logbook { my_grid: "io75TV".into(), settings: settings.clone(), ..book("Home", "M9PSY", "") }).unwrap();
        assert_eq!(d.logbook(a).unwrap().my_grid, "IO75tv");
        assert_eq!(d.logbook(a).unwrap().settings, settings);
        d.qso_add(b, &f(&[("CALL", "DL1ABC"), ("QSO_DATE", "20261128"), ("TIME_ON", "0005"), ("MODE", "CW"), ("FREQ", "7.025")])).unwrap();
        // not without its name typed
        assert!(d.logbook_delete(b, "yes").unwrap_err().contains("CQWW CW 2026"));
        assert_eq!(d.logbooks().len(), 2);
        assert_eq!(d.logbook_delete(b, "cqww cw 2026").unwrap(), 1);
        assert_eq!(d.logbooks().len(), 1);
        assert!(d.qso_index().is_empty(), "its QSOs went with it");
    }

    #[test]
    fn a_qso_takes_its_books_station_and_keeps_every_field() {
        let d = db("qso");
        let b = d.logbook_create(&Logbook { operator: "m9psy".into(), my_grid: "IO75".into(), ..book("Contest", "GM9PSY", "CQ-WW-CW") }).unwrap();
        let r = d
            .qso_add(b, &f(&[("call", "dl1abc"), ("QSO_DATE", "20261128"), ("TIME_ON", "000512"), ("MODE", "cw"), ("FREQ", "7.025300"), ("SRX_STRING", "14"), ("NOTES", " line\r\nline 2 "), ("APP_N1MM_POINTS", "3"), ("NAME", "")]))
            .unwrap();
        assert_eq!(r.fields.get("CALL").unwrap(), "DL1ABC");
        assert_eq!(r.fields.get("BAND").unwrap(), "40m");
        assert_eq!(r.fields.get("STATION_CALLSIGN").unwrap(), "GM9PSY");
        assert_eq!(r.fields.get("OPERATOR").unwrap(), "M9PSY");
        assert_eq!(r.fields.get("CONTEST_ID").unwrap(), "CQ-WW-CW");
        assert_eq!(r.fields.get("NOTES").unwrap(), "line\nline 2");
        assert_eq!(r.fields.get("APP_N1MM_POINTS").unwrap(), "3");
        assert!(!r.fields.contains_key("NAME"), "empty fields dropped");
        // its own station wins over the book's
        let r2 = d.qso_add(b, &f(&[("CALL", "K1ABC"), ("QSO_DATE", "20261128"), ("TIME_ON", "0010"), ("STATION_CALLSIGN", "GM9PSY/P")])).unwrap();
        assert_eq!(r2.fields.get("STATION_CALLSIGN").unwrap(), "GM9PSY/P");
        assert!(d.qso_add(b, &f(&[("CALL", "K1ABC")])).is_err(), "no time");
        assert!(d.qso_add(b, &f(&[("CALL", "K1ABC"), ("QSO_DATE", "20261128"), ("TIME_ON", "0010"), ("BAD NAME", "x")])).is_err());
        assert!(d.qso_add(999, &f(&[("CALL", "K1ABC"), ("QSO_DATE", "20261128"), ("TIME_ON", "0010")])).is_err());

        // edited: all its fields replaced, moved to another book
        let other = d.logbook_create(&book("Main", "", "")).unwrap();
        let mut g = r.fields.clone();
        g.insert("NAME".into(), "Hans".into());
        g.insert("FREQ".into(), "14.025".into());
        g.remove("BAND");
        let u = d.qso_update(r.id, Some(other), &g, Some(r.updated_ms)).unwrap();
        assert_eq!((u.book, u.fields.get("BAND").unwrap().as_str(), u.fields.get("NAME").unwrap().as_str()), (other, "20m", "Hans"));
        assert_eq!(d.qso(r.id).unwrap(), u);
        // another page, which read it before that save: refused, the first save kept
        g.insert("NAME".into(), "Fritz".into());
        assert_eq!(d.qso_update(r.id, None, &g, Some(r.updated_ms)).unwrap_err(), CONFLICT);
        assert_eq!(d.qso(r.id).unwrap().fields.get("NAME").unwrap(), "Hans");
        // and two saves in the same ms: each a later revision
        let a = d.qso_update(r.id, None, &g, Some(u.updated_ms)).unwrap();
        let b = d.qso_update(r.id, None, &g, Some(a.updated_ms)).unwrap();
        assert!(b.updated_ms > a.updated_ms && a.updated_ms > u.updated_ms);
        assert!(d.qso_update(r.id, Some(999), &g, None).unwrap_err().contains("no such logbook"));
        // a serial sent twice
        d.qso_add(other, &f(&[("CALL", "W1AW"), ("QSO_DATE", "20261128"), ("TIME_ON", "0020"), ("STX", "7")])).unwrap();
        let x = d.qso_add(other, &f(&[("CALL", "W2AW"), ("QSO_DATE", "20261128"), ("TIME_ON", "0021"), ("STX", "7")])).unwrap();
        assert_eq!(d.serial_clash(other, x.id, "7"), ["W1AW"]);
        assert!(d.serial_clash(other, x.id, "8").is_empty());
        d.qso_delete(r2.id).unwrap();
        assert!(d.qso_delete(r2.id).is_err());
    }

    #[test]
    fn searched_latest_first_a_page_at_a_time() {
        let d = db("search");
        let b = d.logbook_create(&book("Main", "", "")).unwrap();
        for (i, call) in ["G4ABC", "DL1ABC", "K1XYZ", "G4XYZ"].iter().enumerate() {
            d.qso_add(b, &f(&[("CALL", call), ("QSO_DATE", "20261201"), ("TIME_ON", &format!("12{i:02}")), ("MODE", "SSB"), ("NAME", if i == 2 { "Bob_100%" } else { "" })])).unwrap();
        }
        let calls = |v: Vec<QsoRow>| v.into_iter().map(|r| r.fields["CALL"].clone()).collect::<Vec<_>>();
        assert_eq!(calls(d.qsos(b, "", 10, None)), ["G4XYZ", "K1XYZ", "DL1ABC", "G4ABC"]);
        assert_eq!(calls(d.qsos(b, "abc", 10, None)), ["DL1ABC", "G4ABC"]);
        assert_eq!(calls(d.qsos(b, "bob_100%", 10, None)), ["K1XYZ"], "a field, and % and _ as themselves");
        assert_eq!(calls(d.qsos(b, "b_b", 10, None)), Vec::<String>::new());
        let first = d.qsos(b, "", 2, None);
        let last = &first[1];
        let start = adif::when("20261201", "1202").unwrap();
        assert_eq!(calls(d.qsos(b, "", 2, Some((start, last.id)))), ["DL1ABC", "G4ABC"]);
        let idx = d.qso_index();
        assert_eq!(idx.len(), 4);
        assert_eq!((idx[0].call.as_str(), idx[0].mode.as_str(), idx[0].band.as_str()), ("G4ABC", "SSB", ""));
    }

    #[test]
    fn an_adif_file_imported_and_exported_unchanged() {
        let d = db("import");
        let b = d.logbook_create(&book("Main", "M9PSY", "")).unwrap();
        let text = "<ADIF_VER:5>3.1.4 <EOH>\n\
            <CALL:5>G4ABC <QSO_DATE:8>20261211 <TIME_ON:4>1345 <BAND:3>20m <MODE:2>CW <MY_SIG:4>WWFF <APP_LOGGER_X:2>42 <EOR>\n\
            <CALL:5>G4ABC <QSO_DATE:8>20261211 <TIME_ON:6>134530 <BAND:3>20m <MODE:2>CW <EOR>\n\
            <CALL:6>DL1XYZ <QSO_DATE:8>20261211 <TIME_ON:4>1400 <FREQ:6>7.0745 <MODE:3>FT8 <EOR>\n\
            <QSO_DATE:8>20261211 <TIME_ON:4>1400 <EOR>\n\
            <CALL:4>W1AW <TIME_ON:4>1400 <EOR>\n";
        let (_, recs) = adif::read(text);
        let r = d.qso_import(b, &recs).unwrap();
        assert_eq!((r.added, r.duplicates), (2, 1));
        assert_eq!(r.invalid.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [4, 5]);
        // again: all already there
        assert_eq!(d.qso_import(b, &recs).unwrap().added, 0);
        let all = d.qsos_all(b);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].get("APP_LOGGER_X").unwrap(), "42");
        assert!(!all[0].contains_key("STATION_CALLSIGN"), "an import is kept as it is");
        assert_eq!(all[1].get("BAND").unwrap(), "40m");
        // out and back in to another book: the same fields
        let out = adif::write_adi(&all, now_ms(), "test");
        let c = d.logbook_create(&book("Copy", "", "")).unwrap();
        assert_eq!(d.qso_import(c, &adif::read(&out).1).unwrap().added, 2);
        assert_eq!(d.qsos_all(c), all);
    }
}
