//! The award programmes' reference lists (POTA parks, SOTA summits, WWFF areas), as their own sites publish them:
//! each reference's name, where it is and its locator, for the logbook's autocompletion and names.

use crate::db::Db;
use rusqlite::params;

/// One reference of a programme's list.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Ref {
    #[serde(rename = "ref")]
    pub reference: String,
    pub name: String,
    /// Where it is ("US-ME"; "England, Lake District"; "Monaco").
    pub place: String,
    /// Its locator (6 characters), if known.
    pub grid: String,
    /// Still valid (a park active, a summit not retired, an area active).
    pub active: bool,
}

impl Db {
    pub(crate) fn refdir_schema(c: &rusqlite::Connection) -> rusqlite::Result<()> {
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS ref_dir (
                 prog TEXT NOT NULL, ref TEXT NOT NULL, name TEXT NOT NULL, place TEXT NOT NULL, grid TEXT NOT NULL,
                 active INTEGER NOT NULL, PRIMARY KEY (prog, ref)) WITHOUT ROWID;",
        )
    }

    /// A programme's list kept in place of the one kept before.
    pub fn refdir_replace(&self, prog: &str, refs: &[Ref]) -> Result<(), String> {
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        t.execute("DELETE FROM ref_dir WHERE prog = ?1", [prog])
            .map_err(|e| e.to_string())?;
        {
            let mut ins = t
                .prepare("INSERT OR REPLACE INTO ref_dir (prog, ref, name, place, grid, active) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")
                .map_err(|e| e.to_string())?;
            for r in refs {
                ins.execute(params![prog, r.reference, r.name, r.place, r.grid, r.active])
                    .map_err(|e| e.to_string())?;
            }
        }
        t.commit().map_err(|e| e.to_string())
    }

    fn refdir_rows(&self, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Vec<Ref> {
        let c = self.c.lock();
        let Ok(mut q) = c.prepare_cached(sql) else {
            return Vec::new();
        };
        q.query_map(p, |r| {
            Ok(Ref {
                reference: r.get(0)?,
                name: r.get(1)?,
                place: r.get(2)?,
                grid: r.get(3)?,
                active: r.get(4)?,
            })
        })
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    /// A programme's references starting with `prefix` (capitals), in order, at most `limit`.
    pub fn refdir_search(&self, prog: &str, prefix: &str, limit: usize) -> Vec<Ref> {
        let p = prefix.trim().to_ascii_uppercase();
        if p.is_empty() {
            return Vec::new();
        }
        // (a range on the key: every reference from the prefix to the prefix's last)
        let hi = format!("{p}\u{10FFFF}");
        self.refdir_rows(
            "SELECT ref, name, place, grid, active FROM ref_dir WHERE prog = ?1 AND ref >= ?2 AND ref < ?3 ORDER BY ref LIMIT ?4",
            &[&prog, &p, &hi, &(limit as i64)],
        )
    }

    /// One reference of a programme's.
    pub fn refdir_get(&self, prog: &str, reference: &str) -> Option<Ref> {
        let r = reference.trim().to_ascii_uppercase();
        self.refdir_rows(
            "SELECT ref, name, place, grid, active FROM ref_dir WHERE prog = ?1 AND ref = ?2",
            &[&prog, &r],
        )
        .into_iter()
        .next()
    }

    pub fn refdir_count(&self, prog: &str) -> i64 {
        self.c
            .lock()
            .query_row("SELECT count(*) FROM ref_dir WHERE prog = ?1", [prog], |r| r.get(0))
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_searched_by_prefix_and_found() {
        let d = Db::memory();
        let r = |x: &str, n: &str| Ref {
            reference: x.into(),
            name: n.into(),
            active: true,
            ..Default::default()
        };
        d.refdir_replace(
            "pota",
            &[
                r("US-0001", "Acadia"),
                r("US-0002", "Alagnak"),
                r("US-0100", "X"),
                r("GB-0001", "Y"),
            ],
        )
        .unwrap();
        d.refdir_replace("sota", &[r("G/LD-001", "Scafell Pike")]).unwrap();
        assert_eq!(
            d.refdir_search("pota", "us-000", 10)
                .iter()
                .map(|x| x.reference.as_str())
                .collect::<Vec<_>>(),
            ["US-0001", "US-0002"]
        );
        assert_eq!(d.refdir_search("pota", "US", 1).len(), 1);
        assert!(d.refdir_search("pota", "", 10).is_empty());
        assert_eq!(
            d.refdir_get("sota", " g/ld-001").map(|x| x.name),
            Some("Scafell Pike".into())
        );
        assert_eq!(d.refdir_count("pota"), 4);
        d.refdir_replace("pota", &[r("US-9999", "Z")]).unwrap();
        assert_eq!(
            (d.refdir_count("pota"), d.refdir_count("sota")),
            (1, 1),
            "one programme's replaced, not another's"
        );
    }
}
