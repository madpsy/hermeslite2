//! The bookmarks: named frequencies with what a receiver is set to there, in groups, marked on the pages' spectrum.
//! Shared by the station's sessions, as the logbooks are.
//!
//! A change is a patch, of the fields it changes only: two pages editing one bookmark each keep what the other changed.
//! Ids are never used again, so a change to a bookmark deleted meanwhile finds nothing (it never comes back by one).

use crate::db::{Db, now_ms};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

/// Bookmarks kept, at most.
pub const MAX: usize = 5000;
pub const MAX_NAME: usize = 80;
pub const MAX_GROUP: usize = 40;
pub const MAX_NOTES: usize = 2000;
/// The highest frequency one may have (on the air, a transverter's band included), Hz.
pub const MAX_HZ: i64 = 500_000_000_000;
/// A filter edge's limit, Hz from the frequency.
const MAX_EDGE: i32 = 24_000;
/// One setting's JSON, at most.
const MAX_SETTING: usize = 400;

/// The receiver's modes, as the protocol names them ("": the mode is left as it is).
const MODES: [&str; 9] = ["USB", "LSB", "CWU", "CWL", "AM", "SAM", "FM", "IQ", "RADE"];
/// The settings one may hold besides (web/src/engine/bookmarks.ts says what each is); one it hasn't is left as it is.
const SETTINGS: [&str; 10] = ["pitch", "agc", "squelch", "nr", "nb", "anf", "step", "rit", "split", "decoder"];
/// What a patch may change.
const FIELDS: [&str; 10] = ["name", "hz", "mode", "low", "high", "set", "group", "colour", "notes", "shown"];

pub const GONE: &str = "no such bookmark: it has been deleted";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bookmark {
    pub id: i64,
    pub name: String,
    /// On the air, Hz.
    pub hz: i64,
    pub mode: String,
    /// The filter's edges, Hz from the frequency (none: the mode's usual filter).
    pub low: Option<i32>,
    pub high: Option<i32>,
    pub set: Map<String, Value>,
    /// "": in none.
    pub group: String,
    /// "#rrggbb"; "": the default.
    pub colour: String,
    pub notes: String,
    /// Marked on the spectrum.
    pub shown: bool,
    pub created_ms: i64,
    pub updated_ms: i64,
    /// When it was last tuned to (0: not yet).
    pub used_ms: i64,
}

impl Default for Bookmark {
    fn default() -> Self {
        Bookmark {
            id: 0,
            name: String::new(),
            hz: 0,
            mode: String::new(),
            low: None,
            high: None,
            set: Map::new(),
            group: String::new(),
            colour: String::new(),
            notes: String::new(),
            shown: true,
            created_ms: 0,
            updated_ms: 0,
            used_ms: 0,
        }
    }
}

/// One line: control characters and runs of spaces to one space.
fn line(s: &str, max: usize) -> String {
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s.chars().take(max).collect::<String>().trim_end().to_string()
}

fn colour_ok(c: &str) -> bool {
    c.is_empty() || (c.len() == 7 && c.starts_with('#') && c.bytes().skip(1).all(|b| b.is_ascii_hexdigit()))
}

/// As it's kept, or what's wrong with it.
fn clean(mut b: Bookmark) -> Result<Bookmark, String> {
    b.name = line(&b.name, MAX_NAME);
    if b.name.is_empty() {
        return Err("a bookmark needs a name".into());
    }
    if !(1..=MAX_HZ).contains(&b.hz) {
        return Err(format!("{}: its frequency isn't one", b.name));
    }
    if !b.mode.is_empty() && !MODES.contains(&b.mode.as_str()) {
        return Err(format!("{}: there's no mode {}", b.name, line(&b.mode, 20)));
    }
    // (a filter goes with its mode)
    if b.mode.is_empty() {
        (b.low, b.high) = (None, None);
    }
    match (b.low, b.high) {
        (None, None) => {}
        (Some(l), Some(h)) if l < h && l >= -MAX_EDGE && h <= MAX_EDGE => {}
        _ => return Err(format!("{}: its filter's low edge must be under its high one, within ±24 kHz", b.name)),
    }
    for (k, v) in &b.set {
        if !SETTINGS.contains(&k.as_str()) {
            return Err(format!("{}: there's no setting {}", b.name, line(k, 20)));
        }
        if v.is_null() || v.to_string().len() > MAX_SETTING {
            return Err(format!("{}: its {k} setting isn't one", b.name));
        }
    }
    b.group = line(&b.group, MAX_GROUP);
    b.colour = b.colour.to_ascii_lowercase();
    if !colour_ok(&b.colour) {
        return Err(format!("{}: its colour isn't one (#rrggbb)", b.name));
    }
    b.notes = b.notes.chars().filter(|c| !c.is_control() || *c == '\n').take(MAX_NOTES).collect();
    Ok(b)
}

/// `b` with a patch's fields in place of its own: `set` setting by setting (null: that one goes).
fn patched(b: &Bookmark, patch: &Map<String, Value>) -> Result<Bookmark, String> {
    let Ok(Value::Object(mut v)) = serde_json::to_value(b) else { return Err("it couldn't be changed".into()) };
    for (k, x) in patch {
        if !FIELDS.contains(&k.as_str()) {
            return Err(format!("a bookmark's {} can't be changed", line(k, 20)));
        }
        match (k.as_str(), x) {
            ("set", Value::Object(p)) => {
                if let Some(Value::Object(s)) = v.get_mut("set") {
                    for (n, x) in p {
                        if x.is_null() {
                            s.remove(n);
                        } else {
                            s.insert(n.clone(), x.clone());
                        }
                    }
                }
            }
            _ => {
                v.insert(k.clone(), x.clone());
            }
        }
    }
    clean(serde_json::from_value(Value::Object(v)).map_err(|e| format!("{}: {e}", b.name))?)
}

const COLS: &str =
    "id, name, hz, mode, low, high, settings, grp, colour, notes, shown, created_ms, updated_ms, used_ms";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Bookmark> {
    Ok(Bookmark {
        id: r.get(0)?,
        name: r.get(1)?,
        hz: r.get(2)?,
        mode: r.get(3)?,
        low: r.get(4)?,
        high: r.get(5)?,
        set: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
        group: r.get(7)?,
        colour: r.get(8)?,
        notes: r.get(9)?,
        shown: r.get(10)?,
        created_ms: r.get(11)?,
        updated_ms: r.get(12)?,
        used_ms: r.get(13)?,
    })
}

fn one(c: &Connection, id: i64) -> rusqlite::Result<Option<Bookmark>> {
    c.prepare_cached(&format!("SELECT {COLS} FROM bookmarks WHERE id = ?1"))?.query_row([id], row).optional()
}

fn groups(c: &Connection) -> rusqlite::Result<Vec<String>> {
    c.prepare("SELECT DISTINCT grp FROM bookmarks WHERE grp <> '' ORDER BY grp")?.query_map([], |r| r.get(0))?.collect()
}

/// A group's name as it's spelt already ("nets" goes in "Nets"), or as given.
fn spelt(known: &mut Vec<String>, name: String) -> String {
    if name.is_empty() {
        return name;
    }
    let low = name.to_lowercase();
    if let Some(k) = known.iter().find(|k| k.to_lowercase() == low) {
        return k.clone();
    }
    known.push(name.clone());
    name
}

impl Db {
    pub(crate) fn bookmarks_schema(c: &Connection) -> rusqlite::Result<()> {
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS bookmarks (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, hz INTEGER NOT NULL, mode TEXT NOT NULL,
                 low INTEGER, high INTEGER, settings TEXT NOT NULL DEFAULT '{}', grp TEXT NOT NULL DEFAULT '',
                 colour TEXT NOT NULL DEFAULT '', notes TEXT NOT NULL DEFAULT '', shown INTEGER NOT NULL DEFAULT 1,
                 created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL, used_ms INTEGER NOT NULL DEFAULT 0);
             CREATE INDEX IF NOT EXISTS bookmarks_hz ON bookmarks (hz);",
        )
    }

    /// Every one, up the bands.
    pub fn bookmarks(&self) -> Result<Vec<Bookmark>, String> {
        let c = self.c.lock();
        c.prepare(&format!("SELECT {COLS} FROM bookmarks ORDER BY hz, id"))
            .and_then(|mut s| s.query_map([], row)?.collect())
            .map_err(|e| e.to_string())
    }

    /// New ones, all or (one of them wrong, or too many) none: their ids, in the order given.
    pub fn bookmarks_add(&self, list: &[Bookmark]) -> Result<Vec<i64>, String> {
        if list.is_empty() {
            return Err("no bookmarks to add".into());
        }
        let list = list.iter().cloned().map(clean).collect::<Result<Vec<_>, _>>()?;
        let mut c = self.c.lock();
        let run = || -> rusqlite::Result<Option<Vec<i64>>> {
            let t = c.transaction()?;
            let have: i64 = t.query_row("SELECT count(*) FROM bookmarks", [], |r| r.get(0))?;
            if have as usize + list.len() > MAX {
                return Ok(None);
            }
            let mut known = groups(&t)?;
            let now = now_ms();
            let mut ids = Vec::with_capacity(list.len());
            for b in list {
                // (one put back after a delete, or imported, keeps when it was made)
                let made = if (1..=now).contains(&b.created_ms) { b.created_ms } else { now };
                t.prepare_cached(
                    "INSERT INTO bookmarks (name, hz, mode, low, high, settings, grp, colour, notes, shown, created_ms, updated_ms, used_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                )?
                .execute(params![
                    b.name,
                    b.hz,
                    b.mode,
                    b.low,
                    b.high,
                    Value::Object(b.set).to_string(),
                    spelt(&mut known, b.group),
                    b.colour,
                    b.notes,
                    b.shown,
                    made,
                    now,
                    b.used_ms.clamp(0, now),
                ])?;
                ids.push(t.last_insert_rowid());
            }
            t.commit()?;
            Ok(Some(ids))
        };
        run().map_err(|e| e.to_string())?.ok_or_else(|| format!("at most {MAX} bookmarks are kept: delete some first"))
    }

    /// A patch to each of `ids`: only the fields it names change. How many it changed, and those that are gone; an
    /// error (nothing changed) if one would be wrong after it, or they're all gone.
    pub fn bookmarks_patch(&self, ids: &[i64], patch: &Map<String, Value>) -> Result<(usize, Vec<i64>), String> {
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        let mut known = groups(&t).map_err(|e| e.to_string())?;
        let (now, mut n, mut gone) = (now_ms(), 0, Vec::new());
        let mut seen = HashSet::new();
        for id in ids.iter().copied().filter(|i| seen.insert(*i)) {
            let Some(was) = one(&t, id).map_err(|e| e.to_string())? else {
                gone.push(id);
                continue;
            };
            let mut b = patched(&was, patch)?;
            if b.group != was.group {
                b.group = spelt(&mut known, b.group);
            }
            t.prepare_cached(
                "UPDATE bookmarks SET name = ?2, hz = ?3, mode = ?4, low = ?5, high = ?6, settings = ?7, grp = ?8, colour = ?9,
                 notes = ?10, shown = ?11, updated_ms = ?12 WHERE id = ?1",
            )
            .and_then(|mut s| {
                s.execute(params![
                    id,
                    b.name,
                    b.hz,
                    b.mode,
                    b.low,
                    b.high,
                    Value::Object(b.set).to_string(),
                    b.group,
                    b.colour,
                    b.notes,
                    b.shown,
                    now
                ])
            })
            .map_err(|e| e.to_string())?;
            n += 1;
        }
        if n == 0 {
            return Err(GONE.into());
        }
        t.commit().map_err(|e| e.to_string())?;
        Ok((n, gone))
    }

    /// Deleted: as they were (to put back, `bookmarks_add`). Those gone already are left out.
    pub fn bookmarks_delete(&self, ids: &[i64]) -> Result<Vec<Bookmark>, String> {
        let mut c = self.c.lock();
        let mut run = || -> rusqlite::Result<Vec<Bookmark>> {
            let t = c.transaction()?;
            let mut out = Vec::new();
            for id in ids {
                if let Some(b) = one(&t, *id)? {
                    t.execute("DELETE FROM bookmarks WHERE id = ?1", [id])?;
                    out.push(b);
                }
            }
            t.commit()?;
            Ok(out)
        };
        run().map_err(|e| e.to_string())
    }

    /// A group renamed (into another there already: the two together), or, `to` empty, its bookmarks left in none. All
    /// that are in it now, whichever page put them there. How many.
    pub fn bookmarks_regroup(&self, from: &str, to: &str) -> Result<usize, String> {
        let to = line(to, MAX_GROUP);
        if from.is_empty() {
            return Err("which group?".into());
        }
        let c = self.c.lock();
        let run = || -> rusqlite::Result<usize> {
            let mut known: Vec<String> = groups(&c)?.into_iter().filter(|g| g != from).collect();
            c.execute(
                "UPDATE bookmarks SET grp = ?2, updated_ms = ?3 WHERE grp = ?1",
                params![from, spelt(&mut known, to), now_ms()],
            )
        };
        match run() {
            Ok(0) => Err(format!("no such group: {}", line(from, MAX_GROUP))),
            Ok(n) => Ok(n),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Tuned to now.
    pub fn bookmark_used(&self, id: i64) {
        let c = self.c.lock();
        Self::report(
            "a bookmark's use",
            c.execute("UPDATE bookmarks SET used_ms = ?2 WHERE id = ?1", params![id, now_ms()]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn b(name: &str, hz: i64) -> Bookmark {
        Bookmark { name: name.into(), hz, ..Default::default() }
    }
    fn patch(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }
    fn get(d: &Db, id: i64) -> Option<Bookmark> {
        d.bookmarks().unwrap().into_iter().find(|x| x.id == id)
    }

    #[test]
    fn everything_one_holds_comes_back_as_it_was() {
        let d = Db::memory();
        let full = Bookmark {
            name: "  Top\tband  net ".into(),
            hz: 144_300_123,
            mode: "LSB".into(),
            low: Some(-2750),
            high: Some(-150),
            set: patch(json!({ "agc": { "speed": "SLOW" }, "rit": { "on": true, "hz": -120 }, "decoder": "ft8" })),
            group: "Nets".into(),
            colour: "#FFAA00".into(),
            notes: "Sundays\n0900 UTC".into(),
            shown: false,
            created_ms: 1_700_000_000_000,
            ..Default::default()
        };
        let ids = d.bookmarks_add(&[full.clone(), b("Low", 100)]).unwrap();
        let all = d.bookmarks().unwrap();
        assert_eq!(all.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Low", "Top band net"], "up the bands");
        let got = get(&d, ids[0]).unwrap();
        assert!(got.updated_ms > 0);
        let want = Bookmark {
            id: ids[0],
            name: "Top band net".into(),
            colour: "#ffaa00".into(),
            updated_ms: got.updated_ms,
            ..full
        };
        assert_eq!(got, want);
        // (one made now: when, and shown unless said)
        let low = get(&d, ids[1]).unwrap();
        assert!(low.shown && low.created_ms == low.updated_ms && low.low.is_none() && low.set.is_empty());
    }

    #[test]
    fn a_wrong_one_is_refused_and_nothing_of_its_lot_kept() {
        let d = Db::memory();
        let usb = |low, high| Bookmark { mode: "USB".into(), low, high, ..b("x", 1) };
        let set = |v| Bookmark { set: patch(v), ..b("x", 1) };
        let bad: Vec<(Bookmark, &str)> = vec![
            (b(" \n", 7_000_000), "name"),
            (b("x", 0), "frequency"),
            (b("x", -5), "frequency"),
            (b("x", MAX_HZ + 1), "frequency"),
            (Bookmark { mode: "PKT".into(), ..b("x", 1) }, "mode"),
            (usb(Some(100), None), "filter"),
            (usb(Some(300), Some(300)), "filter"),
            (usb(Some(-30_000), Some(300)), "filter"),
            (Bookmark { colour: "red".into(), ..b("x", 1) }, "colour"),
            (Bookmark { colour: "#1234é".into(), ..b("x", 1) }, "colour"),
            (set(json!({ "ptt": true })), "setting"),
            (set(json!({ "agc": null })), "setting"),
            (set(json!({ "agc": "x".repeat(500) })), "setting"),
        ];
        for (x, why) in bad {
            let e = d.bookmarks_add(&[b("good", 1), x.clone()]).unwrap_err();
            assert!(e.contains(why), "{x:?}: {e}");
        }
        assert!(d.bookmarks_add(&[]).is_err());
        assert!(d.bookmarks().unwrap().is_empty());
        // (no mode: no filter either)
        let id = d.bookmarks_add(&[Bookmark { mode: String::new(), ..usb(Some(100), Some(200)) }]).unwrap()[0];
        assert_eq!(get(&d, id).unwrap().low, None);
    }

    #[test]
    fn two_pages_changing_one_each_keep_the_others_change() {
        let d = Db::memory();
        let id = d
            .bookmarks_add(&[Bookmark { set: patch(json!({ "anf": true, "step": 100 })), ..b("A", 7_100_000) }])
            .unwrap()[0];
        d.bookmarks_patch(&[id], &patch(json!({ "name": "B", "set": { "agc": { "speed": "FAST" }, "step": null } })))
            .unwrap();
        d.bookmarks_patch(&[id], &patch(json!({ "notes": "n", "set": { "anf": false } }))).unwrap();
        let x = get(&d, id).unwrap();
        assert_eq!((x.name.as_str(), x.notes.as_str(), x.hz), ("B", "n", 7_100_000));
        assert_eq!(Value::Object(x.set), json!({ "agc": { "speed": "FAST" }, "anf": false }));
    }

    #[test]
    fn a_change_never_brings_back_a_deleted_one_nor_lands_on_a_new_one() {
        let d = Db::memory();
        let ids = d.bookmarks_add(&[b("A", 1), b("B", 2)]).unwrap();
        let was = d.bookmarks_delete(&[ids[1], 999]).unwrap();
        assert_eq!(was.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["B"]);
        assert_eq!(d.bookmarks_patch(&[ids[1]], &patch(json!({ "name": "back" }))).unwrap_err(), GONE);
        // (put back, or a new one: another id, so the late change still finds nothing)
        let new = d.bookmarks_add(&was).unwrap()[0];
        assert!(new > ids[1]);
        assert!(d.bookmarks_patch(&[ids[1]], &patch(json!({ "name": "back" }))).is_err());
        assert_eq!(get(&d, new).unwrap().name, "B");
        // several, one of them gone: the rest changed, the one said
        assert_eq!(
            d.bookmarks_patch(&[ids[0], ids[1], ids[0]], &patch(json!({ "shown": false }))).unwrap(),
            (1, vec![ids[1]])
        );
        assert!(!get(&d, ids[0]).unwrap().shown);
        assert!(d.bookmarks_delete(&[ids[1]]).unwrap().is_empty());
    }

    #[test]
    fn a_wrong_patch_changes_none_of_them() {
        let d = Db::memory();
        let usb = Bookmark { mode: "USB".into(), low: Some(100), high: Some(2800), ..b("A", 1) };
        let ids = d.bookmarks_add(&[usb, b("B", 2)]).unwrap();
        for p in [
            json!({ "name": "" }),
            json!({ "hz": "7100" }),
            json!({ "id": 7 }),
            json!({ "created_ms": 7 }),
            json!({ "low": 5000 }),
            json!({ "set": { "ptt": 1 } }),
            json!({ "set": 5 }),
        ] {
            assert!(d.bookmarks_patch(&ids, &patch(p.clone())).is_err(), "{p}");
        }
        let all = d.bookmarks().unwrap();
        assert_eq!((all[0].name.as_str(), all[1].name.as_str(), all[0].low), ("A", "B", Some(100)));
        // (its mode taken off: its filter goes with it)
        d.bookmarks_patch(&ids[..1], &patch(json!({ "mode": "" }))).unwrap();
        assert_eq!(get(&d, ids[0]).unwrap().high, None);
    }

    #[test]
    fn groups_keep_one_spelling_are_renamed_joined_and_left() {
        let d = Db::memory();
        let g = |n: &str, hz, g: &str| Bookmark { group: g.into(), ..b(n, hz) };
        let ids = d.bookmarks_add(&[g("A", 1, "Nets"), g("B", 2, "nets"), g("C", 3, "Beacons")]).unwrap();
        let of = |id| get(&d, id).unwrap().group;
        assert_eq!(of(ids[1]), "Nets");
        d.bookmarks_patch(&ids[2..], &patch(json!({ "group": "NETS" }))).unwrap();
        assert_eq!(of(ids[2]), "Nets");
        assert_eq!(d.bookmarks_regroup("Nets", "nets").unwrap(), 3, "its own spelling can be changed");
        assert_eq!(of(ids[0]), "nets");
        d.bookmarks_patch(&ids[..1], &patch(json!({ "group": "DX" }))).unwrap();
        assert_eq!(d.bookmarks_regroup("nets", " dx ").unwrap(), 2, "into one there already");
        assert!(ids.iter().all(|i| of(*i) == "DX"));
        assert!(d.bookmarks_regroup("nets", "x").unwrap_err().starts_with("no such group"));
        assert!(d.bookmarks_regroup("", "x").is_err());
        assert_eq!(d.bookmarks_regroup("DX", "").unwrap(), 3);
        assert_eq!(of(ids[0]), "");
    }

    #[test]
    fn no_more_than_the_limit() {
        let d = Db::memory();
        let many: Vec<Bookmark> = (1..=MAX as i64).map(|i| b("x", i)).collect();
        d.bookmarks_add(&many).unwrap();
        assert!(d.bookmarks_add(&[b("one more", 1)]).unwrap_err().contains("at most"));
        assert_eq!(d.bookmarks().unwrap().len(), MAX);
    }

    #[test]
    fn used_when_tuned_to_and_in_a_backup() {
        let d = Db::memory();
        let id = d.bookmarks_add(&[b("A", 1)]).unwrap()[0];
        assert_eq!(get(&d, id).unwrap().used_ms, 0);
        d.bookmark_used(id);
        d.bookmark_used(77);
        assert!(get(&d, id).unwrap().used_ms > 0);
        assert_eq!(crate::backup::check(&d.snapshot().unwrap()).unwrap().bookmarks, 1);
    }
}
