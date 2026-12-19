//! The SWR sweeps kept: each with its radio, the antenna as it was described then, and every frequency measured.
//! Shared by the station's sessions, as the transcripts are.

use crate::db::{Db, now_ms};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// A frequency as measured: forward and reflected power, the SWR from them (None: too little power to say), and the
/// meter's counts they were read from (the reflected one's zero taken off).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Point {
    pub hz: f64,
    pub fwd_w: f32,
    pub rev_w: f32,
    pub swr: Option<f32>,
    pub fwd_raw: f32,
    pub rev_raw: f32,
    pub zero_raw: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Band {
    pub band: String,
    /// Where transmitting is allowed in it, first to last.
    pub lo_hz: f64,
    pub hi_hz: f64,
    /// The parts of it that is: from, to.
    pub parts: Vec<(f64, f64)>,
    pub points: Vec<Point>,
    /// All of it measured; what there is to say if not (or of it).
    pub done: bool,
    pub note: String,
}

/// A band in a list: its lowest SWR and where.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Best {
    pub band: String,
    pub swr: Option<f32>,
    pub hz: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    pub id: i64,
    pub at_ms: i64,
    pub mac: String,
    pub radio: String,
    pub antenna: String,
    /// The operator's own name for it.
    pub name: String,
    pub best: Vec<Best>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sweep {
    #[serde(flatten)]
    pub info: Info,
    pub bands: Vec<Band>,
}

fn info(r: &rusqlite::Row) -> rusqlite::Result<Info> {
    Ok(Info {
        id: r.get(0)?,
        at_ms: r.get(1)?,
        mac: r.get(2)?,
        radio: r.get(3)?,
        antenna: r.get(4)?,
        name: r.get(5)?,
        best: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
    })
}

const COLS: &str = "id, at_ms, mac, radio, antenna, name, best";
/// Kept for each radio, the newest.
const KEEP: i64 = 500;

impl Db {
    /// Keep one (its time now, its bands' best worked out); its id.
    pub fn sweep_put(&self, s: &Sweep) -> Result<i64, String> {
        let bands: Vec<&Band> = s.bands.iter().filter(|b| !b.points.is_empty()).collect();
        if bands.is_empty() {
            return Err("nothing measured".into());
        }
        let best: Vec<Best> = bands
            .iter()
            .map(|b| {
                let p = b
                    .points
                    .iter()
                    .filter(|p| p.swr.is_some())
                    .min_by(|x, y| x.swr.partial_cmp(&y.swr).unwrap_or(std::cmp::Ordering::Equal));
                Best { band: b.band.clone(), swr: p.and_then(|p| p.swr), hz: p.map_or(0.0, |p| p.hz) }
            })
            .collect();
        let j = |v: serde_json::Result<String>| v.map_err(|e| e.to_string());
        let (best, data) = (j(serde_json::to_string(&best))?, j(serde_json::to_string(&bands))?);
        let at = if s.info.at_ms > 0 { s.info.at_ms } else { now_ms() };
        let c = self.c.lock();
        c.execute(
            "INSERT INTO swr_sweeps (at_ms, mac, radio, antenna, name, best, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![at, s.info.mac, s.info.radio, s.info.antenna, s.info.name, best, data],
        )
        .map_err(|e| e.to_string())?;
        let id = c.last_insert_rowid();
        let _ = c.execute(
            "DELETE FROM swr_sweeps WHERE mac = ?1 AND id NOT IN (SELECT id FROM swr_sweeps WHERE mac = ?1 ORDER BY id DESC LIMIT ?2)",
            params![s.info.mac, KEEP],
        );
        Ok(id)
    }

    /// A radio's (every radio's, if empty), the newest first.
    pub fn sweeps(&self, mac: &str) -> Result<Vec<Info>, String> {
        let c = self.c.lock();
        let run = || -> rusqlite::Result<Vec<Info>> {
            c.prepare(&format!("SELECT {COLS} FROM swr_sweeps WHERE ?1 = '' OR mac = ?1 ORDER BY at_ms DESC, id DESC"))?
                .query_map([mac], info)?
                .collect()
        };
        run().map_err(|e| e.to_string())
    }

    pub fn sweep(&self, id: i64) -> Result<Option<Sweep>, String> {
        let c = self.c.lock();
        let r = c
            .query_row(&format!("SELECT {COLS}, data FROM swr_sweeps WHERE id = ?1"), [id], |r| {
                Ok((info(r)?, r.get::<_, String>(7)?))
            })
            .optional()
            .map_err(|e| e.to_string())?;
        r.map(|(info, d)| serde_json::from_str(&d).map(|bands| Sweep { info, bands }).map_err(|e| e.to_string()))
            .transpose()
    }

    pub fn sweep_name(&self, id: i64, name: &str) -> Result<(), String> {
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(80).collect();
        match self.c.lock().execute("UPDATE swr_sweeps SET name = ?2 WHERE id = ?1", params![id, name]) {
            Ok(0) => Err("no such sweep".into()),
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn sweep_delete(&self, id: i64) -> Result<(), String> {
        match self.c.lock().execute("DELETE FROM swr_sweeps WHERE id = ?1", [id]) {
            Ok(0) => Err("no such sweep".into()),
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_named_listed_and_deleted() {
        let db = Db::memory();
        let p = |hz: f64, swr: Option<f32>| Point {
            hz,
            fwd_w: 0.05,
            rev_w: 0.0021,
            swr,
            fwd_raw: 265.0,
            rev_raw: 21.4,
            zero_raw: 2.5,
        };
        let s = Sweep {
            info: Info {
                at_ms: 5_000,
                mac: "aa".into(),
                radio: "Shack".into(),
                antenna: "Doublet".into(),
                ..Default::default()
            },
            bands: vec![
                Band {
                    band: "40m".into(),
                    lo_hz: 7e6,
                    hi_hz: 7.2e6,
                    parts: vec![(7e6, 7.2e6)],
                    points: vec![p(7.0e6, Some(2.1)), p(7.1e6, Some(1.31)), p(7.2e6, None)],
                    done: true,
                    note: String::new(),
                },
                Band { band: "20m".into(), note: "no filter".into(), ..Default::default() },
            ],
        };
        let id = db.sweep_put(&s).unwrap();
        let back = db.sweep(id).unwrap().unwrap();
        // (a band with nothing measured isn't kept; every number of a point is, as it was)
        assert_eq!(back.bands, s.bands[..1]);
        assert_eq!(back.info.best, vec![Best { band: "40m".into(), swr: Some(1.31), hz: 7.1e6 }]);
        let other = db
            .sweep_put(&Sweep { info: Info { at_ms: 9_000, mac: "bb".into(), ..Default::default() }, ..s.clone() })
            .unwrap();
        assert_eq!(db.sweeps("").unwrap().iter().map(|i| i.id).collect::<Vec<_>>(), [other, id]);
        assert_eq!(db.sweeps("aa").unwrap().len(), 1);
        db.sweep_name(id, "  before the new balun\n").unwrap();
        assert_eq!(db.sweeps("aa").unwrap()[0].name, "before the new balun");
        db.sweep_delete(id).unwrap();
        assert!(db.sweep(id).unwrap().is_none() && db.sweep_delete(id).is_err() && db.sweep_name(id, "x").is_err());
        assert!(db.sweep_put(&Sweep::default()).is_err());
    }
}
