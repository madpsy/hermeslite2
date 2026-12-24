//! Changing many QSOs at once, undoing it, and what was deleted: all of it in transactions, a batch all or nothing.
//!
//! - A batch: a field set on every QSO chosen, or they are moved or copied to another logbook, deleted, or
//!   duplicates merged. Tried first without being kept (`dry`: done, counted and rolled back, so what a page is told
//!   is what will happen), it gives a stamp of the QSOs it saw; doing it takes that stamp, and is refused if any of
//!   them has changed since.
//! - `log_batches` and `log_changes`: each change by the operator (an edit of one QSO too), with what each QSO was, for
//!   a month: undone QSO by QSO, each only if it is still as that change left it (another page's later change to it is
//!   never lost). An undo is an edit as any other to the services QSOs are uploaded to: `upload` knows what each has, so
//!   nothing is sent that is there already.
//! - `qso_trash`: the QSOs deleted, with what each service has of them, kept a month: restored with the same number and
//!   the same upload state. (Not those of a logbook deleted whole: that is asked for by typing its name.)
//! - Duplicates: QSOs with one call on one band and mode within a few minutes; merged into one, which keeps every
//!   confirmation and what the services have.

use crate::adif::{self, Fields};
use crate::db::{Db, now_ms};
use crate::logbook::{Logbook, QsoRow, ROW_COLS, clean, station_ok};
use crate::logfilter::Filter;
use crate::upload::{self, Effect, Service};
use crate::{confirm, upload::SERVICES};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How long changes and deleted QSOs are kept.
pub const KEEP_MS: i64 = 30 * 86_400_000;
/// The changed QSOs a page is shown of a batch, and the reasons given.
const SAMPLE: usize = 200;
/// The QSOs looked at have changed since the page was told what a batch would do.
pub const MOVED_ON: &str = "the log has changed since you looked (another page, perhaps): look again";

type Sync = Map<String, Value>;
type R<T> = Result<T, String>;

fn e(x: rusqlite::Error) -> String {
    if x.to_string().contains("FOREIGN KEY") {
        "no such logbook (deleted on another page?)".into()
    } else {
        x.to_string()
    }
}

/// A QSO as it is in the database.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    pub row: QsoRow,
    pub sync: Sync,
}

pub(crate) fn stored(t: &Connection, id: i64) -> R<Option<Stored>> {
    let mut s = t.prepare_cached(&format!("SELECT {ROW_COLS}, sync FROM qso_log WHERE id = ?1")).map_err(e)?;
    let r = s
        .query_row([id], |r| Ok((Db::row(r)?, r.get::<_, String>(2)?, r.get::<_, String>(5)?)))
        .optional()
        .map_err(e)?;
    let Some((row, fields, sync)) = r else { return Ok(None) };
    // (one that can't be read is left alone: never written over with nothing)
    if row.fields.is_empty() && fields.trim() != "{}" {
        return Err(format!("QSO {id} can't be read"));
    }
    Ok(Some(Stored { row, sync: serde_json::from_str(&sync).unwrap_or_default() }))
}

/// A QSO's row written over: its fields, book and upload state.
fn put(t: &Connection, id: i64, book: i64, f: &Fields, sync: &Sync, updated_ms: i64) -> R<()> {
    let q = adif::qso(f)?;
    t.prepare_cached(
        "UPDATE qso_log SET book = ?2, call = ?3, start_ms = ?4, end_ms = ?5, freq_hz = ?6, band = ?7, mode = ?8, fields = ?9, updated_ms = ?10, sync = ?11 WHERE id = ?1",
    )
    .map_err(e)?
    .execute(params![
        id,
        book,
        q.call,
        q.start_ms,
        q.end_ms,
        q.freq_hz,
        q.band,
        q.mode,
        serde_json::to_string(f).unwrap_or_default(),
        updated_ms,
        Value::Object(sync.clone()).to_string()
    ])
    .map_err(e)?;
    Ok(())
}

/// A QSO as an edit leaves it, what the services have of it, and what the edit means for them.
type Edited = (QsoRow, Sync, Vec<(String, Effect)>);

/// A QSO edited, or moved to `book` (`services`: that one's): the uploader's fields kept as it set them, its uploads
/// seen to. Each save a later revision, two in one ms too.
pub(crate) fn write_edit(
    t: &Connection,
    services: &[Service],
    old: &Stored,
    book: i64,
    mut f: Fields,
    by_operator: bool,
) -> R<Edited> {
    f.retain(|k, _| !upload::owned(k));
    f.extend(old.row.fields.iter().filter(|(k, _)| upload::owned(k)).map(|(k, v)| (k.clone(), v.clone())));
    let mut sync = old.sync.clone();
    let now = now_ms().max(old.row.updated_ms + 1);
    if book != old.row.book {
        // (what's still to go, goes as the logbook it's in now sends)
        t.prepare_cached("UPDATE log_uploads SET book = ?2 WHERE qso = ?1 AND kind = 'send'")
            .and_then(|mut s| s.execute(params![old.row.id, book]))
            .map_err(e)?;
    }
    let effects =
        upload::on_update(t, services, old.row.id, &old.row.fields, &mut f, &mut sync, now, by_operator).map_err(e)?;
    put(t, old.row.id, book, &f, &sync, now)?;
    let row = QsoRow {
        id: old.row.id,
        book,
        fields: f,
        created_ms: old.row.created_ms,
        updated_ms: now,
        up: Default::default(),
    };
    Ok((row, sync, effects))
}

/// A QSO taken out of the log and kept with the deleted ones.
pub(crate) fn write_delete(
    t: &Connection,
    services: &[Service],
    old: &Stored,
    batch: i64,
    now: i64,
) -> R<Vec<(String, Effect)>> {
    let id = old.row.id;
    let q = adif::qso(&old.row.fields).unwrap_or(adif::Qso {
        call: old.row.fields.get("CALL").cloned().unwrap_or_default(),
        start_ms: 0,
        end_ms: 0,
        freq_hz: 0.0,
        band: String::new(),
        mode: String::new(),
    });
    let pending = upload::waiting(t, id).map_err(e)?;
    t.prepare_cached(
        "INSERT OR REPLACE INTO qso_trash (id, batch, book, book_name, call, start_ms, band, mode, fields, sync, pending, created_ms, updated_ms, deleted_ms)
         VALUES (?1, ?2, ?3, COALESCE((SELECT name FROM logbooks WHERE id = ?3), ''), ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )
    .map_err(e)?
    .execute(params![
        id,
        batch,
        old.row.book,
        q.call,
        q.start_ms,
        q.band,
        q.mode,
        serde_json::to_string(&old.row.fields).unwrap_or_default(),
        Value::Object(old.sync.clone()).to_string(),
        json!(pending).to_string(),
        old.row.created_ms,
        old.row.updated_ms,
        now
    ])
    .map_err(e)?;
    let effects = upload::on_delete(t, services, id, &old.row.fields, &old.sync, now).map_err(e)?;
    t.prepare_cached("DELETE FROM qso_log WHERE id = ?1").and_then(|mut s| s.execute([id])).map_err(e)?;
    keep(t, batch, id, "delete", &json!({}), old.row.updated_ms, 0)?;
    Ok(effects)
}

// ---------------------------------------------------------------------------------------------------------------
// What was changed, kept to undo it

pub(crate) fn batch_new(t: &Connection, book: i64, kind: &str, what: &str) -> R<i64> {
    t.execute(
        "INSERT INTO log_batches (at_ms, book, kind, what) VALUES (?1, ?2, ?3, ?4)",
        params![now_ms(), book, kind, what],
    )
    .map_err(e)?;
    Ok(t.last_insert_rowid())
}

/// A batch's counts brought up to date: its QSOs, and those not undone.
pub(crate) fn batch_count(t: &Connection, batch: i64) -> R<()> {
    t.execute(
        "UPDATE log_batches SET n = (SELECT COUNT(*) FROM log_changes WHERE batch = ?1),
           left = (SELECT COUNT(*) FROM log_changes WHERE batch = ?1 AND undone = 0) WHERE id = ?1",
        [batch],
    )
    .map_err(e)?;
    Ok(())
}

fn keep(t: &Connection, batch: i64, qso: i64, kind: &str, before: &Value, before_ms: i64, after_ms: i64) -> R<()> {
    t.prepare_cached(
        "INSERT INTO log_changes (batch, qso, kind, before, before_ms, after_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .map_err(e)?
    .execute(params![batch, qso, kind, before.to_string(), before_ms, after_ms])
    .map_err(e)?;
    Ok(())
}

/// The fields (but the uploader's own) that differ: each as it was, and as it is.
fn delta(old: &Fields, new: &Fields) -> (BTreeMap<String, Option<String>>, BTreeMap<String, Option<String>>) {
    let (mut was, mut is) = (BTreeMap::new(), BTreeMap::new());
    let keys: std::collections::BTreeSet<&String> =
        old.keys().chain(new.keys()).filter(|k| !upload::owned(k)).collect();
    for k in keys {
        if old.get(k) != new.get(k) {
            was.insert(k.clone(), old.get(k).cloned());
            is.insert(k.clone(), new.get(k).cloned());
        }
    }
    (was, is)
}

/// An edit kept: the fields it changed as they were, the logbook it was in, and what a merge did to its uploads.
pub(crate) fn keep_edit(t: &Connection, batch: i64, old: &Stored, new: &QsoRow, merge: Option<Value>) -> R<()> {
    let mut b = json!({ "book": old.row.book, "fields": delta(&old.row.fields, &new.fields).0 });
    if let Some(m) = merge {
        b["merge"] = m;
    }
    keep(t, batch, old.row.id, "edit", &b, old.row.updated_ms, new.updated_ms)
}

/// "G4ABC 20m FT8".
pub(crate) fn name_of(f: &Fields) -> String {
    let g = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    [g("CALL"), g("BAND"), &adif::mode_shown(f)].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

/// The fields an edit changed, by name ("" for none).
pub(crate) fn edited(old: &Fields, new: &Fields) -> String {
    let (was, _) = delta(old, new);
    let k: Vec<&str> = was.keys().map(String::as_str).collect();
    if k.len() > 5 { format!("{} and {} more", k[..4].join(", "), k.len() - 4) } else { k.join(", ") }
}

// ---------------------------------------------------------------------------------------------------------------
// A batch

/// The QSOs a batch is for: these, or all of a logbook's that match but a few.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(untagged)]
pub enum Select {
    Ids {
        ids: Vec<i64>,
    },
    Matching {
        book: i64,
        #[serde(default)]
        q: String,
        #[serde(default)]
        filter: Filter,
        #[serde(default)]
        except: Vec<i64>,
    },
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Action {
    /// Fields set ("": taken off); `only_empty`: only where a QSO has none.
    Set {
        set: Fields,
        #[serde(default)]
        only_empty: bool,
    },
    Move {
        to: i64,
    },
    Copy {
        to: i64,
    },
    Delete,
    /// Duplicates: in each group, the others merged into the first. (The selection isn't used.)
    Merge {
        groups: Vec<Vec<i64>>,
    },
}

/// A QSO and why.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Why {
    pub id: i64,
    pub qso: String,
    pub start_ms: i64,
    pub why: String,
}

/// A QSO as a batch changes it: the fields that differ (None: hasn't it).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Change {
    pub id: i64,
    pub qso: String,
    pub start_ms: i64,
    pub was: BTreeMap<String, Option<String>>,
    pub is: BTreeMap<String, Option<String>>,
}

/// What a batch did, or would do.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Outcome {
    /// The QSOs it was for.
    pub asked: usize,
    pub changed: usize,
    /// Left as they are: already so.
    pub same: usize,
    /// Left out: already in the logbook they were to go to.
    pub skipped: usize,
    pub skips: Vec<Why>,
    /// Those that can't be changed so: while there are any, nothing is.
    pub refused: usize,
    pub problems: Vec<Why>,
    /// Per service, how many QSOs each effect is on (`Effect`).
    pub uploads: BTreeMap<String, BTreeMap<String, usize>>,
    pub sample: Vec<Change>,
    /// The QSOs as seen: to give with the batch when it's to be done.
    pub stamp: String,
    pub what: String,
    /// Its number, once done: to undo it.
    pub batch: Option<i64>,
}

impl Outcome {
    fn uploads(&mut self, effects: Vec<(String, Effect)>) {
        for (s, x) in effects {
            let k = serde_json::to_value(x).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            *self.uploads.entry(s).or_default().entry(k).or_default() += 1;
        }
    }

    fn problem(&mut self, q: &QsoRow, why: String) {
        self.refused += 1;
        if self.problems.len() < SAMPLE {
            self.problems.push(why_of(q, why));
        }
    }

    fn change(&mut self, old: &QsoRow, new: &Fields) {
        self.changed += 1;
        if self.sample.len() < SAMPLE {
            let (was, is) = delta(&old.fields, new);
            self.sample.push(Change { id: old.id, qso: name_of(&old.fields), start_ms: start(&old.fields), was, is });
        }
    }
}

fn start(f: &Fields) -> i64 {
    adif::qso(f).map_or(0, |q| q.start_ms)
}

fn why_of(q: &QsoRow, why: impl Into<String>) -> Why {
    Why { id: q.id, qso: name_of(&q.fields), start_ms: start(&q.fields), why: why.into() }
}

/// The QSOs chosen, latest first, each with its revision.
fn chosen(t: &Connection, sel: &Select) -> R<Vec<(i64, i64)>> {
    match sel {
        Select::Ids { ids } => {
            let mut s = t.prepare_cached("SELECT start_ms, id, updated_ms FROM qso_log WHERE id = ?1").map_err(e)?;
            let mut v = Vec::with_capacity(ids.len());
            let mut seen = HashSet::new();
            for id in ids.iter().filter(|i| seen.insert(**i)) {
                let r: Option<(i64, i64, i64)> =
                    s.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(e)?;
                // (one of them deleted on another page: they aren't what was chosen any more)
                v.push(r.ok_or(MOVED_ON)?);
            }
            v.sort_by(|a, b| b.cmp(a));
            Ok(v.into_iter().map(|(_, id, u)| (id, u)).collect())
        }
        Select::Matching { book, q, filter, except } => {
            let (wh, p) = filter.sql(*book, q)?;
            let except: HashSet<i64> = except.iter().copied().collect();
            let mut s = t
                .prepare(&format!("SELECT id, updated_ms FROM qso_log WHERE {wh} ORDER BY start_ms DESC, id DESC"))
                .map_err(e)?;
            let v = s
                .query_map(rusqlite::params_from_iter(p), |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(e)?
                .collect::<rusqlite::Result<Vec<(i64, i64)>>>()
                .map_err(e)?;
            Ok(v.into_iter().filter(|(id, _)| !except.contains(id)).collect())
        }
    }
}

fn stamp(v: &[(i64, i64)]) -> String {
    let mut ids = v.to_vec();
    ids.sort_unstable();
    format!("{}-{}", ids.len(), upload::hash(ids.iter().map(|(a, b)| format!("{a}:{b}"))))
}

/// A field's set applied to a QSO: what goes with it too (the submode with the mode, the band with the frequency, the
/// end's date with the start's).
fn with_set(old: &Fields, set: &Fields, only_empty: bool) -> R<Fields> {
    let mut f = old.clone();
    let has = |f: &Fields, k: &str| f.get(k).is_some_and(|v| !v.trim().is_empty());
    for (k, v) in set {
        let k = k.trim().to_ascii_uppercase();
        let v = v.trim();
        if only_empty && has(old, &k) {
            continue;
        }
        if v.is_empty() {
            f.remove(&k);
        } else {
            f.insert(k.clone(), v.to_string());
        }
        let alone = |other: &str| !set.keys().any(|x| x.trim().eq_ignore_ascii_case(other));
        match k.as_str() {
            "MODE" if alone("SUBMODE") => {
                let (m, sub) = adif::mode_fields(v);
                f.remove("SUBMODE");
                if !v.is_empty() {
                    f.insert("MODE".into(), m);
                }
                if !sub.is_empty() {
                    f.insert("SUBMODE".into(), sub);
                }
            }
            "FREQ" if alone("BAND") => {
                let b = v.parse::<f64>().map(|mhz| adif::band_of(mhz * 1e6)).unwrap_or("");
                if !v.is_empty() && !v.parse::<f64>().is_ok_and(|x| x.is_finite() && x > 0.0) {
                    return Err(format!("{v:?} isn't a frequency in MHz"));
                }
                if !b.is_empty() {
                    f.insert("BAND".into(), b.into());
                }
            }
            "BAND" if alone("FREQ") => {
                let hz = old.get("FREQ").and_then(|x| x.trim().parse::<f64>().ok()).unwrap_or(0.0) * 1e6;
                let b = adif::band_of(hz);
                if !v.is_empty() && !b.is_empty() && !b.eq_ignore_ascii_case(v) {
                    return Err(format!("its frequency, {} MHz, is in {b}: set FREQ instead", old["FREQ"].trim()));
                }
            }
            "QSO_DATE" if alone("QSO_DATE_OFF") => {
                let day = |d: &str| adif::when(d, "0000");
                if let (Some(a), Some(b), Some(new)) =
                    (old.get("QSO_DATE").and_then(|d| day(d)), old.get("QSO_DATE_OFF").and_then(|d| day(d)), day(v))
                {
                    f.insert("QSO_DATE_OFF".into(), adif::date_time(new + b - a).0);
                }
            }
            _ => {}
        }
    }
    clean(&f)
}

/// A QSO in a logbook already, as an import counts them: the call, the minute, the band, the mode.
fn place(f: &Fields) -> Option<(String, i64, String, String)> {
    adif::qso(f).ok().map(|q| (q.call, q.start_ms.div_euclid(60_000), q.band, q.mode))
}

fn places(t: &Connection, book: i64) -> R<HashSet<(String, i64, String, String)>> {
    let mut s = t.prepare("SELECT call, start_ms, band, mode FROM qso_log WHERE book = ?1").map_err(e)?;
    s.query_map([book], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.div_euclid(60_000), r.get(2)?, r.get(3)?)))
        .map_err(e)?
        .collect::<rusqlite::Result<HashSet<_>>>()
        .map_err(e)
}

fn qsos(n: usize) -> String {
    format!("{n} QSO{}", if n == 1 { "" } else { "s" })
}

/// The services of each logbook, read once.
#[derive(Default)]
struct Services(HashMap<i64, Vec<Service>>);

impl Services {
    fn of(&mut self, t: &Connection, book: i64) -> R<&[Service]> {
        if let std::collections::hash_map::Entry::Vacant(v) = self.0.entry(book) {
            v.insert(upload::services_in(t, book).map_err(e)?);
        }
        Ok(&self.0[&book])
    }
}

impl Db {
    pub(crate) fn logedit_schema(c: &Connection) -> rusqlite::Result<()> {
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS log_batches (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, book INTEGER NOT NULL, kind TEXT NOT NULL,
                 what TEXT NOT NULL, n INTEGER NOT NULL DEFAULT 0, left INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS log_changes (
                 batch INTEGER NOT NULL REFERENCES log_batches(id) ON DELETE CASCADE, qso INTEGER NOT NULL,
                 kind TEXT NOT NULL, before TEXT NOT NULL, before_ms INTEGER NOT NULL, after_ms INTEGER NOT NULL,
                 undone INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (batch, qso)) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS log_changes_qso ON log_changes (qso);
             CREATE TABLE IF NOT EXISTS qso_trash (
                 id INTEGER PRIMARY KEY, batch INTEGER NOT NULL, book INTEGER NOT NULL, book_name TEXT NOT NULL,
                 call TEXT NOT NULL, start_ms INTEGER NOT NULL, band TEXT NOT NULL, mode TEXT NOT NULL, fields TEXT NOT NULL,
                 sync TEXT NOT NULL, pending TEXT NOT NULL, created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL,
                 deleted_ms INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS qso_trash_time ON qso_trash (deleted_ms);
             CREATE INDEX IF NOT EXISTS qso_trash_call ON qso_trash (call);
             CREATE INDEX IF NOT EXISTS log_uploads_qso ON log_uploads (qso);
             CREATE INDEX IF NOT EXISTS log_uploads_gone ON log_uploads (json_extract(data, '$.qso')) WHERE kind = 'delete';",
        )
    }

    /// What was changed or deleted over a month ago forgotten.
    pub fn log_forget_old(&self, now: i64) {
        let c = self.c.lock();
        for sql in ["DELETE FROM qso_trash WHERE deleted_ms < ?1", "DELETE FROM log_batches WHERE at_ms < ?1"] {
            Self::report("forgetting old changes", c.execute(sql, [now - KEEP_MS]));
        }
    }

    /// The QSOs chosen, as their fields, oldest first: for an export.
    pub fn log_chosen(&self, sel: &Select) -> R<Vec<Fields>> {
        let c = self.c.lock();
        let mut out = Vec::new();
        for (id, _) in chosen(&c, sel)?.into_iter().rev() {
            out.push(stored(&c, id)?.ok_or(MOVED_ON)?.row.fields);
        }
        Ok(out)
    }

    /// A batch done (`dry`: only tried, and said what it would do), all of it or none. `expect`: the stamp it was
    /// tried with: refused if a QSO it's for has changed since.
    pub fn log_batch(&self, sel: &Select, action: &Action, expect: Option<&str>, dry: bool) -> R<Outcome> {
        let mut c = self.c.lock();
        let t = c.transaction().map_err(e)?;
        let list = match action {
            Action::Merge { groups } => chosen(&t, &Select::Ids { ids: groups.iter().flatten().copied().collect() })?,
            _ => chosen(&t, sel)?,
        };
        let mut out = Outcome { asked: list.len(), stamp: stamp(&list), ..Default::default() };
        if !dry && expect.is_some_and(|x| x != out.stamp) {
            return Err(MOVED_ON.into());
        }
        let mut books: HashMap<i64, Logbook> = Db::books_on(&t).map_err(e)?.into_iter().map(|b| (b.id, b)).collect();
        let mut svc = Services::default();
        let batch = batch_new(&t, 0, "", "")?;
        let now = now_ms();
        let (kind, what) = match action {
            Action::Set { set, only_empty } => {
                if set.is_empty() {
                    return Err("which field?".into());
                }
                if let Some(k) = set.keys().find(|k| upload::owned(&k.trim().to_ascii_uppercase())) {
                    return Err(format!("{k} is the uploads' own: Uploads… marks a QSO sent"));
                }
                let mut names = Vec::new();
                for (id, _) in &list {
                    let old = stored(&t, *id)?.ok_or(MOVED_ON)?;
                    let f = match with_set(&old.row.fields, set, *only_empty).and_then(|f| {
                        let b = books.get(&old.row.book).ok_or("no such logbook")?;
                        adif::qso(&f)?;
                        station_ok(b, &f).map(|()| f)
                    }) {
                        Ok(f) => f,
                        Err(m) => {
                            out.problem(&old.row, m);
                            continue;
                        }
                    };
                    if f == old.row.fields {
                        out.same += 1;
                        continue;
                    }
                    let (row, _, effects) = write_edit(&t, svc.of(&t, old.row.book)?, &old, old.row.book, f, true)?;
                    keep_edit(&t, batch, &old, &row, None)?;
                    out.uploads(effects);
                    out.change(&old.row, &row.fields);
                    if out.changed == 1 {
                        names.push(name_of(&old.row.fields));
                    }
                }
                let sets: Vec<String> = set
                    .iter()
                    .map(|(k, v)| match v.trim() {
                        "" => format!("{k} taken off"),
                        v if v.chars().count() > 40 => format!("{k} set"),
                        v => format!("{k} set to {v}"),
                    })
                    .collect();
                ("edit", format!("{} on {}", sets.join(", "), qsos(out.changed)))
            }
            Action::Move { to } | Action::Copy { to } => {
                let copy = matches!(action, Action::Copy { .. });
                let into = books.remove(to).ok_or("no such logbook")?;
                let mut have = places(&t, *to)?;
                let mut from = HashSet::new();
                for (id, _) in list.iter().rev() {
                    let old = stored(&t, *id)?.ok_or(MOVED_ON)?;
                    if old.row.book == *to && !copy {
                        out.same += 1;
                        continue;
                    }
                    if let Err(m) = station_ok(&into, &old.row.fields) {
                        out.problem(&old.row, m);
                        continue;
                    }
                    if place(&old.row.fields).is_some_and(|p| !have.insert(p)) {
                        out.skipped += 1;
                        if out.skips.len() < SAMPLE {
                            out.skips.push(why_of(&old.row, format!("already in {}", into.name)));
                        }
                        continue;
                    }
                    if copy {
                        let new = write_copy(&t, &old, *to, now)?;
                        keep(&t, batch, new, "add", &json!({}), 0, now)?;
                    } else {
                        from.insert(old.row.book);
                        let f = old.row.fields.clone();
                        let (row, _, effects) = write_edit(&t, svc.of(&t, *to)?, &old, *to, f, true)?;
                        keep_edit(&t, batch, &old, &row, None)?;
                        out.uploads(effects);
                    }
                    out.change(&old.row, &old.row.fields);
                }
                let one = from.iter().next().filter(|_| from.len() == 1).and_then(|b| books.get(b));
                let from = one.map(|b| format!(" from {}", b.name)).unwrap_or_default();
                let did = if copy { "copied" } else { "moved" };
                (if copy { "copy" } else { "move" }, format!("{} {did}{from} to {}", qsos(out.changed), into.name))
            }
            Action::Delete => {
                for (id, _) in &list {
                    let old = stored(&t, *id)?.ok_or(MOVED_ON)?;
                    let effects = write_delete(&t, svc.of(&t, old.row.book)?, &old, batch, now)?;
                    out.uploads(effects);
                    out.change(&old.row, &old.row.fields);
                }
                ("delete", format!("{} deleted", qsos(out.changed)))
            }
            Action::Merge { groups } => {
                let mut seen = HashSet::new();
                for g in groups {
                    if g.len() < 2 || !g.iter().all(|id| seen.insert(*id)) {
                        return Err("each group of duplicates is two QSOs or more, each in one group".into());
                    }
                    merge(&t, &mut svc, g, batch, now, &mut out)?;
                }
                {
                    let n = out.asked - groups.len();
                    (
                        "merge",
                        format!("{n} duplicate{} merged into {}", if n == 1 { "" } else { "s" }, qsos(groups.len())),
                    )
                }
            }
        };
        if out.refused > 0 && !dry {
            let p = &out.problems[0];
            return Err(format!("nothing was changed: {} can't be. {}: {}", qsos(out.refused), p.qso, p.why));
        }
        out.what = what;
        if dry || out.changed == 0 {
            // (nothing of it kept: the transaction goes back)
            return Ok(out);
        }
        let book: i64 = match list.first() {
            _ if matches!(action, Action::Move { .. } | Action::Copy { .. }) => match action {
                Action::Move { to } | Action::Copy { to } => *to,
                _ => 0,
            },
            Some((id, _)) => t
                .query_row(
                    "SELECT COALESCE((SELECT book FROM qso_log WHERE id = ?1), (SELECT book FROM qso_trash WHERE id = ?1), 0)",
                    [id],
                    |r| r.get(0),
                )
                .map_err(e)?,
            None => 0,
        };
        t.execute(
            "UPDATE log_batches SET book = ?2, kind = ?3, what = ?4 WHERE id = ?1",
            params![batch, book, kind, out.what],
        )
        .map_err(e)?;
        batch_count(&t, batch)?;
        t.commit().map_err(e)?;
        out.batch = Some(batch);
        Ok(out)
    }
}

/// A copy of a QSO in another logbook: its own from then on, so not uploaded by itself (the services have the one it's
/// a copy of, and it's marked as they have it).
fn write_copy(t: &Connection, old: &Stored, to: i64, now: i64) -> R<i64> {
    let mut f = old.row.fields.clone();
    for s in SERVICES {
        let Some((st, _)) = upload::status_fields(s) else { continue };
        let sent = old.sync.contains_key(*s) || f.get(st).is_some_and(|v| v == "Y" || v == "M");
        if sent {
            f.insert(st.into(), "Y".into());
        }
    }
    let sync = upload::of_copy(&old.row.fields, &old.sync);
    let q = adif::qso(&f)?;
    t.prepare_cached(
        "INSERT INTO qso_log (book, call, start_ms, end_ms, freq_hz, band, mode, fields, created_ms, updated_ms, sync) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10)",
    )
    .map_err(e)?
    .execute(params![
        to,
        q.call,
        q.start_ms,
        q.end_ms,
        q.freq_hz,
        q.band,
        q.mode,
        serde_json::to_string(&f).unwrap_or_default(),
        now,
        Value::Object(sync).to_string()
    ])
    .map_err(e)?;
    Ok(t.last_insert_rowid())
}

// ---------------------------------------------------------------------------------------------------------------
// Duplicates

/// Whether two QSOs with one call and band may be one contact logged twice: the same mode (as LoTW files them: USB and
/// SSB are one), and nothing that says they are two (another station callsign, another county or reference: a
/// county line, a two-park activation).
fn alike(a: &Fields, b: &Fields) -> bool {
    let g = |f: &Fields, k: &str| f.get(k).map(|v| v.trim().to_ascii_uppercase()).unwrap_or_default();
    let mode = |f: &Fields| {
        let (m, s) = (g(f, "MODE"), g(f, "SUBMODE"));
        let (m, s) = if s.is_empty() { adif::mode_fields(&m) } else { (m, s) };
        let l = confirm::lotw_mode(&m, &s);
        if l == "DATA" { format!("{m}/{s}") } else { l }
    };
    let apart = |k: &str| {
        let (x, y) = (g(a, k), g(b, k));
        !x.is_empty() && !y.is_empty() && x != y
    };
    mode(a) == mode(b)
        && !confirm::county::differs(&g(a, "CNTY"), &g(b, "CNTY"))
        && ![
            "STATION_CALLSIGN",
            "POTA_REF",
            "SOTA_REF",
            "WWFF_REF",
            "IOTA",
            "SIG_INFO",
            "MY_POTA_REF",
            "MY_SOTA_REF",
            "MY_WWFF_REF",
            "MY_SIG_INFO",
            "SAT_NAME",
        ]
        .iter()
        .any(|k| apart(k))
}

/// QSOs that look like one contact logged more than once.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Duplicates {
    /// Oldest first.
    pub qsos: Vec<QsoRow>,
    /// The one suggested to keep: the most confirmed, then the most uploaded, then with the most fields.
    pub keep: i64,
    /// They say the same in every field (but the uploads', and other programs' own).
    pub exact: bool,
}

fn worth(q: &QsoRow) -> (usize, usize, usize, std::cmp::Reverse<i64>) {
    let yes = |k: &str| q.fields.get(k).is_some_and(|v| matches!(v.trim(), "Y" | "V" | "y" | "v"));
    (
        RECEIVED.iter().filter(|(k, _)| yes(k)).count(),
        SERVICES.iter().filter(|s| q.up.get(**s).is_some_and(|u| u.get("at").is_some())).count(),
        q.fields.len(),
        std::cmp::Reverse(q.id),
    )
}

/// The received fields and their dates: a merge keeps each that's a yes.
const RECEIVED: &[(&str, &str)] = &[
    ("LOTW_QSL_RCVD", "LOTW_QSLRDATE"),
    ("QSL_RCVD", "QSLRDATE"),
    ("EQSL_QSL_RCVD", "EQSL_QSLRDATE"),
    ("QRZCOM_QSO_DOWNLOAD_STATUS", "QRZCOM_QSO_DOWNLOAD_DATE"),
    ("APP_HL2TRX_CLUBLOG_MATCH", "APP_HL2TRX_CLUBLOG_MATCHDATE"),
    ("QSL_SENT", "QSLSDATE"),
];

impl Db {
    /// A logbook's duplicates: QSOs with one call, band and mode starting within `minutes` of the first of them. The
    /// first `limit` groups, latest first, and how many there are.
    pub fn log_duplicates(&self, book: i64, minutes: i64, limit: usize) -> R<(Vec<Duplicates>, usize)> {
        let c = self.c.lock();
        let rows: Vec<(i64, String, String, i64)> = {
            let mut s = c
                .prepare(
                    "SELECT id, call, band, start_ms FROM qso_log WHERE book = ?1 ORDER BY call, band, start_ms, id",
                )
                .map_err(e)?;
            s.query_map([book], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .map_err(e)?
                .collect::<rusqlite::Result<_>>()
                .map_err(e)?
        };
        let span = minutes.clamp(0, 24 * 60) * 60_000;
        let near = |a: &(i64, String, String, i64), b: &(i64, String, String, i64)| {
            a.1 == b.1 && a.2 == b.2 && (b.3 - a.3) / 60_000 * 60_000 <= span
        };
        let mut groups: Vec<Vec<i64>> = Vec::new();
        let mut i = 0;
        while i < rows.len() {
            // (a run of QSOs each near the one before: only those are read whole)
            let mut j = i + 1;
            while j < rows.len() && near(&rows[j - 1], &rows[j]) {
                j += 1;
            }
            if j - i > 1 {
                let mut left: Vec<(i64, Fields)> = Vec::new();
                for (k, r) in rows.iter().enumerate().take(j).skip(i) {
                    left.push((k as i64, stored(&c, r.0)?.map(|s| s.row.fields).unwrap_or_default()));
                }
                while !left.is_empty() {
                    let (k, f) = left.remove(0);
                    let mut g = vec![rows[k as usize].0];
                    left.retain(|(m, x)| {
                        let same = near(&rows[k as usize], &rows[*m as usize]) && alike(&f, x);
                        if same {
                            g.push(rows[*m as usize].0);
                        }
                        !same
                    });
                    if g.len() > 1 {
                        groups.push(g);
                    }
                }
            }
            i = j;
        }
        let n = groups.len();
        let when: HashMap<i64, i64> = rows.iter().map(|r| (r.0, r.3)).collect();
        groups.sort_by_key(|g| std::cmp::Reverse(when[&g[0]]));
        let mut out = Vec::new();
        for g in groups.into_iter().take(limit) {
            let kept: Vec<Stored> = g.iter().filter_map(|id| stored(&c, *id).transpose()).collect::<R<_>>()?;
            let ups = Db::uploads_of(&c, &g, &kept.iter().map(|s| s.sync.clone()).collect::<Vec<_>>());
            let qsos: Vec<QsoRow> = kept.into_iter().zip(ups).map(|(s, up)| QsoRow { up, ..s.row }).collect();
            let own = |f: &Fields| -> Vec<(String, String)> {
                f.iter()
                    .filter(|(k, _)| {
                        !upload::owned(k) && !k.starts_with("APP_") && !RECEIVED.iter().any(|(a, b)| a == k || b == k)
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            };
            let exact = qsos.iter().all(|q| own(&q.fields) == own(&qsos[0].fields));
            let keep = qsos.iter().max_by_key(|q| worth(q)).map_or(0, |q| q.id);
            out.push(Duplicates { qsos, keep, exact });
        }
        Ok((out, n))
    }
}

/// What the kept QSO takes from one merged into it: every field it hasn't, each confirmation, and both comments and
/// notes when they say different things.
fn take_fields(k: &mut Fields, d: &Fields) {
    let yes = |f: &Fields, k: &str| f.get(k).is_some_and(|v| matches!(v.trim(), "Y" | "V" | "y" | "v"));
    for (r, date) in RECEIVED {
        if !yes(k, r) && yes(d, r) {
            k.insert(r.to_string(), d[*r].clone());
            match d.get(*date) {
                Some(x) => k.insert(date.to_string(), x.clone()),
                None => k.remove(*date),
            };
        }
    }
    for (n, sep) in [("NOTES", "\n"), ("COMMENT", "; ")] {
        if let (Some(a), Some(b)) = (k.get(n), d.get(n))
            && !a.contains(b.as_str())
        {
            let both = if b.contains(a.as_str()) { b.clone() } else { format!("{a}{sep}{b}") };
            k.insert(n.into(), both);
        }
    }
    let one_mode = k.get("MODE") == d.get("MODE");
    // (its end only with the day it ends on, and its start is the kept one's)
    let ends = !k.contains_key("TIME_OFF") && !k.contains_key("QSO_DATE_OFF");
    for (n, v) in d {
        let skip = upload::owned(n)
            || RECEIVED.iter().any(|(a, b)| a == n || b == n)
            || (n == "SUBMODE" && !one_mode)
            || (matches!(n.as_str(), "TIME_OFF" | "QSO_DATE_OFF") && !ends);
        if !skip && !k.contains_key(n) {
            k.insert(n.clone(), v.clone());
        }
    }
}

/// A group of duplicates merged into its first: that one's fields filled from the others', what the services have of
/// them its own, and the others deleted (from a service only if it has them as well as the kept one).
fn merge(t: &Connection, svc: &mut Services, group: &[i64], batch: i64, now: i64, out: &mut Outcome) -> R<()> {
    let old = stored(t, group[0])?.ok_or(MOVED_ON)?;
    let services = svc.of(t, old.row.book)?.to_vec();
    let mut f = old.row.fields.clone();
    let mut sync = old.sync.clone();
    let waited = upload::waiting(t, old.row.id).map_err(e)?;
    let mut took: Map<String, Value> = Map::new();
    let mut others = Vec::new();
    for id in &group[1..] {
        let mut d = stored(t, *id)?.ok_or(MOVED_ON)?;
        if d.row.book != old.row.book || d.row.fields.get("CALL") != old.row.fields.get("CALL") {
            return Err("duplicates to merge are one logbook's QSOs with one call".into());
        }
        take_fields(&mut f, &d.row.fields);
        let took_now = upload::take_over(t, &services, old.row.id, &mut f, &mut sync, *id, &d.row.fields, &d.sync, now)
            .map_err(e)?;
        for s in &took_now {
            took.insert(s.clone(), json!(id));
            // (the kept one's from now on: nothing of it is this one's to delete, or to be sent again if restored. What
            // LoTW, eQSL and the other loggers were sent they keep, so that's noted with both)
            if upload::follows_changes(s) && d.sync.remove(s).is_some() {
                upload::has_it(t, *id, &mut d.row.fields, s).map_err(e)?;
            }
        }
        others.push(d);
    }
    let mut f = clean(&f)?;
    let effects = upload::settle(t, &services, old.row.id, &old.row.fields, &mut f, &mut sync, now).map_err(e)?;
    out.uploads(effects);
    let updated = now_ms().max(old.row.updated_ms + 1);
    put(t, old.row.id, old.row.book, &f, &sync, updated)?;
    let row = QsoRow { fields: f, updated_ms: updated, ..old.row.clone() };
    keep_edit(t, batch, &old, &row, Some(json!({ "took": took, "waited": waited, "group": group })))?;
    out.change(&old.row, &row.fields);
    for d in others {
        out.uploads(write_delete(t, &services, &d, batch, now)?);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Undo, and the deleted ones

/// A change that can be undone.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Batch {
    pub id: i64,
    pub at_ms: i64,
    pub book: i64,
    /// "edit", "move", "copy", "delete", "merge".
    pub kind: String,
    pub what: String,
    /// Its QSOs, and those not undone (or restored) yet.
    pub n: i64,
    pub left: i64,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Undone {
    /// QSOs put back.
    pub undone: usize,
    pub refused: usize,
    pub why: Vec<Why>,
}

impl Undone {
    fn no(&mut self, w: Why) {
        self.refused += 1;
        if self.why.len() < SAMPLE {
            self.why.push(w);
        }
    }
}

/// A deleted QSO.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Trashed {
    pub id: i64,
    pub book: i64,
    pub book_name: String,
    /// Its logbook is still there.
    pub book_there: bool,
    pub fields: Fields,
    pub deleted_ms: i64,
}

/// What an edit's change kept.
#[derive(serde::Deserialize)]
struct Before {
    book: i64,
    fields: BTreeMap<String, Option<String>>,
    merge: Option<Merged>,
}

#[derive(serde::Deserialize)]
struct Merged {
    /// The services whose record of a merged QSO the kept one took over: that QSO.
    took: BTreeMap<String, i64>,
    /// Those the kept one was waiting to go to before.
    waited: Vec<String>,
}

const CHANGED_SINCE: &str = "changed since (another page, or a confirmation): left as it is";

fn unknown(id: i64, why: &str) -> Why {
    Why { id, qso: format!("QSO {id}"), start_ms: 0, why: why.into() }
}

/// A deleted QSO put back in the log, in its logbook or `into` another.
fn restore(t: &Connection, id: i64, into: Option<i64>, now: i64) -> R<Result<(), Why>> {
    let r = t
        .query_row(
            "SELECT book, book_name, fields, sync, pending, created_ms, updated_ms, batch FROM qso_trash WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                ))
            },
        )
        .optional()
        .map_err(e)?;
    let Some((was_in, book_name, fields, sync, pending, created_ms, updated_ms, batch)) = r else {
        let there = stored(t, id)?;
        return Ok(Err(match there {
            Some(s) => why_of(&s.row, "in the log already"),
            None => unknown(id, "not among the deleted ones any more"),
        }));
    };
    let mut f: Fields = serde_json::from_str(&fields).map_err(|_| format!("deleted QSO {id} can't be read"))?;
    let mut sync: Sync = serde_json::from_str(&sync).unwrap_or_default();
    let mut pending: Vec<String> = serde_json::from_str(&pending).unwrap_or_default();
    let no = |why: String| Why { id, qso: name_of(&f), start_ms: start(&f), why };
    let book = into.unwrap_or(was_in);
    let books = Db::books_on(t).map_err(e)?;
    let Some(b) = books.iter().find(|b| b.id == book) else {
        return Ok(Err(no(format!("its logbook, {book_name}, has been deleted: choose another to restore it into"))));
    };
    if into.is_some_and(|i| i != was_in)
        && let Err(m) = station_ok(b, &f)
    {
        return Ok(Err(no(m)));
    }
    // (a record at QRZ.com that another QSO has too: that one's, and not sent again. Elsewhere two can be one)
    let call = f.get("CALL").cloned().unwrap_or_default();
    for s in &["qrz"] {
        let Some(entry) = sync.get(*s) else { continue };
        if upload::shared(t, s, entry, id, &call).map_err(e)? {
            sync.remove(*s);
            pending.retain(|p| p != s);
            if let Some((st, _)) = upload::status_fields(s) {
                f.insert(st.into(), "Y".into());
            }
        }
    }
    let q = adif::qso(&f)?;
    t.prepare_cached(
        "INSERT INTO qso_log (id, book, call, start_ms, end_ms, freq_hz, band, mode, fields, created_ms, updated_ms, sync) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )
    .map_err(e)?
    .execute(params![
        id,
        book,
        q.call,
        q.start_ms,
        q.end_ms,
        q.freq_hz,
        q.band,
        q.mode,
        serde_json::to_string(&f).unwrap_or_default(),
        created_ms,
        updated_ms,
        Value::Object(sync).to_string()
    ])
    .map_err(e)?;
    t.prepare_cached("DELETE FROM qso_trash WHERE id = ?1").and_then(|mut s| s.execute([id])).map_err(e)?;
    upload::on_restore(t, &upload::services_in(t, book).map_err(e)?, id, &pending, now).map_err(e)?;
    t.prepare_cached("UPDATE log_changes SET undone = 1 WHERE batch = ?1 AND qso = ?2 AND kind = 'delete'")
        .and_then(|mut s| s.execute([batch, id]))
        .map_err(e)?;
    batch_count_later(t, batch)?;
    Ok(Ok(()))
}

/// A batch another than the one being undone has fewer to undo: counted (cheaply: one less).
fn batch_count_later(t: &Connection, batch: i64) -> R<()> {
    t.prepare_cached("UPDATE log_batches SET left = MAX(left - 1, 0) WHERE id = ?1")
        .and_then(|mut s| s.execute([batch]))
        .map_err(e)?;
    Ok(())
}

/// An edit put back, if the QSO is as the edit left it.
fn undo_edit(
    t: &Connection,
    svc: &mut Services,
    qso: i64,
    b: &Before,
    after_ms: i64,
    before_ms: i64,
) -> R<Result<(), Why>> {
    let Some(cur) = stored(t, qso)? else { return Ok(Err(unknown(qso, "deleted since: restore it first"))) };
    if cur.row.updated_ms != after_ms {
        return Ok(Err(why_of(&cur.row, CHANGED_SINCE)));
    }
    if t.prepare_cached("SELECT 1 FROM logbooks WHERE id = ?1").and_then(|mut s| s.exists([b.book])).map_err(e)? {
        let mut f = cur.row.fields.clone();
        for (k, v) in &b.fields {
            match v {
                Some(v) => f.insert(k.clone(), v.clone()),
                None => f.remove(k),
            };
        }
        let (row, _, _) = match &b.merge {
            None => write_edit(t, svc.of(t, b.book)?, &cur, b.book, f, true)?,
            Some(m) => undo_merge(t, svc.of(t, b.book)?, &cur, f, m)?,
        };
        // (as the change before this one left it: that can be undone next)
        t.prepare_cached(
            "UPDATE log_changes SET after_ms = ?3 WHERE qso = ?1 AND after_ms = ?2 AND undone = 0 AND kind != 'delete'",
        )
        .and_then(|mut s| s.execute(params![qso, before_ms, row.updated_ms]))
        .map_err(e)?;
        Ok(Ok(()))
    } else {
        Ok(Err(why_of(&cur.row, "the logbook it was in has been deleted")))
    }
}

/// The kept one of a merge as it was: what it took over given back to those it was merged from (in the log again).
fn undo_merge(t: &Connection, services: &[Service], cur: &Stored, mut f: Fields, m: &Merged) -> R<Edited> {
    let now = now_ms().max(cur.row.updated_ms + 1);
    let mut sync = cur.sync.clone();
    for (service, from) in &m.took {
        if let Some(mut d) = stored(t, *from)? {
            // (restored before this, and sent again as its own: what it took over stays the kept one's)
            if d.sync
                .get(service)
                .is_some_and(|x| !cur.sync.get(service).is_some_and(|y| upload::same_record(service, x, y)))
            {
                continue;
            }
            upload::give_back(
                t,
                services,
                service,
                (cur.row.id, &mut f, &mut sync),
                (*from, &mut d.row.fields, &mut d.sync),
                now,
            )
            .map_err(e)?;
            put(t, *from, d.row.book, &d.row.fields, &d.sync, d.row.updated_ms)?;
        }
        if let Some(w) = m.waited.iter().find(|w| w.trim_end_matches('?') == service) {
            upload::on_wait(t, services, w, cur.row.id, now).map_err(e)?;
        }
    }
    let effects = upload::settle(t, services, cur.row.id, &cur.row.fields, &mut f, &mut sync, now).map_err(e)?;
    put(t, cur.row.id, cur.row.book, &f, &sync, now)?;
    let row = QsoRow { fields: f, updated_ms: now, ..cur.row.clone() };
    Ok((row, sync, effects))
}

impl Db {
    /// The changes of the last month, latest first.
    pub fn log_history(&self, limit: usize) -> Vec<Batch> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare_cached(
                "SELECT id, at_ms, book, kind, what, n, left FROM log_batches ORDER BY id DESC LIMIT ?1",
            )?;
            s.query_map([limit as i64], |r| {
                Ok(Batch {
                    id: r.get(0)?,
                    at_ms: r.get(1)?,
                    book: r.get(2)?,
                    kind: r.get(3)?,
                    what: r.get(4)?,
                    n: r.get(5)?,
                    left: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading the changes", r).unwrap_or_default()
    }

    /// A change undone: each of its QSOs that is still as it left it. The rest are left alone, and said why.
    pub fn log_undo(&self, batch: i64) -> R<Undone> {
        let mut c = self.c.lock();
        let t = c.transaction().map_err(e)?;
        let what: Option<i64> =
            t.query_row("SELECT id FROM log_batches WHERE id = ?1", [batch], |r| r.get(0)).optional().map_err(e)?;
        what.ok_or("no such change (they are kept for a month)")?;
        type Row = (i64, String, String, i64, i64);
        let rows: Vec<Row> = {
            let mut s = t
                .prepare(
                    "SELECT qso, kind, before, before_ms, after_ms FROM log_changes WHERE batch = ?1 AND undone = 0",
                )
                .map_err(e)?;
            s.query_map([batch], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                .map_err(e)?
                .collect::<rusqlite::Result<_>>()
                .map_err(e)?
        };
        if rows.is_empty() {
            return Err("undone already".into());
        }
        let now = now_ms();
        let mut out = Undone::default();
        let mut svc = Services::default();
        let mut done = Vec::new();
        // (a merge's kept QSO changed since: those merged into it stay as they are too, for it has what they had)
        let mut held: HashSet<i64> = HashSet::new();
        for (qso, kind, before, _, after_ms) in &rows {
            if kind == "edit" && before.contains("\"merge\"") {
                let v: Value = serde_json::from_str(before).unwrap_or_default();
                let group: Vec<i64> = serde_json::from_value(v["merge"]["group"].clone()).unwrap_or_default();
                let cur = stored(&t, *qso)?;
                if cur.as_ref().is_none_or(|c| c.row.updated_ms != *after_ms) {
                    held.extend(group);
                }
            }
        }
        let order = |k: &str| if k == "delete" { 0 } else { 1 };
        let mut rows = rows;
        rows.sort_by_key(|r| (order(&r.1), r.0));
        for (qso, kind, before, before_ms, after_ms) in &rows {
            let r = match kind.as_str() {
                "delete" if held.contains(qso) => {
                    Err(unknown(*qso, "the QSO it was merged into has changed since: restore it from the deleted ones"))
                }
                "delete" => restore(&t, *qso, None, now)?,
                "add" => match stored(&t, *qso)? {
                    None => Ok(()),
                    Some(s) if s.row.updated_ms != *after_ms => Err(why_of(&s.row, CHANGED_SINCE)),
                    Some(s) if s.sync.is_empty() => {
                        t.execute("DELETE FROM qso_log WHERE id = ?1", [qso]).map_err(e)?;
                        Ok(())
                    }
                    Some(s) => {
                        let b = batch_new(&t, s.row.book, "delete", &format!("{} deleted", name_of(&s.row.fields)))?;
                        write_delete(&t, svc.of(&t, s.row.book)?, &s, b, now)?;
                        batch_count(&t, b)?;
                        Ok(())
                    }
                },
                _ => {
                    let b: Before = serde_json::from_str(before).map_err(|_| "the change can't be read")?;
                    undo_edit(&t, &mut svc, *qso, &b, *after_ms, *before_ms)?
                }
            };
            match r {
                Ok(()) => {
                    out.undone += 1;
                    done.push(*qso);
                }
                Err(w) => out.no(w),
            }
        }
        {
            let mut s =
                t.prepare_cached("UPDATE log_changes SET undone = 1 WHERE batch = ?1 AND qso = ?2").map_err(e)?;
            for q in done {
                s.execute([batch, q]).map_err(e)?;
            }
        }
        batch_count(&t, batch)?;
        t.commit().map_err(e)?;
        Ok(out)
    }

    /// The deleted QSOs, latest deleted first: those with `search` in the call or any field; and how many.
    pub fn log_trash(&self, search: &str, limit: usize) -> (Vec<Trashed>, i64) {
        let c = self.c.lock();
        let like = format!("%{}%", search.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        const WH: &str = "(?1 = '%%' OR call LIKE ?1 ESCAPE '\\' OR fields LIKE ?1 ESCAPE '\\')";
        let r = (|| {
            let n = c.query_row(&format!("SELECT COUNT(*) FROM qso_trash WHERE {WH}"), [&like], |r| r.get(0))?;
            let mut s = c.prepare(&format!(
                "SELECT id, book, COALESCE((SELECT name FROM logbooks b WHERE b.id = book), book_name),
                        EXISTS (SELECT 1 FROM logbooks b WHERE b.id = book), fields, deleted_ms
                 FROM qso_trash WHERE {WH} ORDER BY deleted_ms DESC, start_ms DESC, id DESC LIMIT ?2"
            ))?;
            let v = s
                .query_map(params![like, limit as i64], |r| {
                    Ok(Trashed {
                        id: r.get(0)?,
                        book: r.get(1)?,
                        book_name: r.get(2)?,
                        book_there: r.get(3)?,
                        fields: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                        deleted_ms: r.get(5)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((v, n))
        })();
        Self::report("reading the deleted QSOs", r).unwrap_or_default()
    }

    /// Deleted QSOs restored (`into`: another logbook than theirs).
    pub fn log_restore(&self, ids: &[i64], into: Option<i64>) -> R<Undone> {
        let mut c = self.c.lock();
        let t = c.transaction().map_err(e)?;
        let now = now_ms();
        let mut out = Undone::default();
        for id in ids {
            match restore(&t, *id, into, now)? {
                Ok(()) => out.undone += 1,
                Err(w) => out.no(w),
            }
        }
        t.commit().map_err(e)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
