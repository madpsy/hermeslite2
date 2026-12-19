//! The transcripts kept: what a receiver's speech-to-text wrote (and, where asked, the operator's own transmissions),
//! saved from its window, with where and when it was heard. Shared by the station's sessions, as the logbooks are.

use crate::db::{Db, now_ms};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// Lines in one, at most (a page keeps 5000), and their text.
pub const MAX_LINES: usize = 10_000;
pub const MAX_LINE: usize = 4000;

/// A line: when it was spoken (ms since the epoch), and whether the station itself said it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub at: i64,
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tx: bool,
}

/// What's known of one: the lists' rows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    pub id: i64,
    pub call: String,
    pub radio: String,
    pub freq_hz: i64,
    pub mode: String,
    /// The language spoken ("en").
    pub lang: String,
    pub from_ms: i64,
    pub to_ms: i64,
    pub saved_ms: i64,
    /// Lines in all, and the station's own among them.
    pub count: i64,
    pub tx_count: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transcript {
    #[serde(flatten)]
    pub info: Info,
    pub lines: Vec<Line>,
}

#[derive(Debug, Default, Serialize)]
pub struct Page {
    pub rows: Vec<Info>,
    /// How many match, and how many are kept in all.
    pub total: i64,
    pub all: i64,
}

const COLS: &str = "id, call, radio, freq_hz, mode, lang, from_ms, to_ms, saved_ms, count, tx_count";

fn info(r: &rusqlite::Row) -> rusqlite::Result<Info> {
    Ok(Info {
        id: r.get(0)?,
        call: r.get(1)?,
        radio: r.get(2)?,
        freq_hz: r.get(3)?,
        mode: r.get(4)?,
        lang: r.get(5)?,
        from_ms: r.get(6)?,
        to_ms: r.get(7)?,
        saved_ms: r.get(8)?,
        count: r.get(9)?,
        tx_count: r.get(10)?,
    })
}

impl Db {
    /// Keep one: a new one (`id` None), or in place of the one it was saved as before. Its id.
    pub fn transcript_put(&self, id: Option<i64>, t: &Transcript) -> Result<i64, String> {
        let lines: Vec<Line> = t.lines.iter().filter(|l| !l.text.trim().is_empty()).cloned().collect();
        if lines.is_empty() {
            return Err("nothing in it to keep".into());
        }
        if lines.len() > MAX_LINES || lines.iter().any(|l| l.text.len() > MAX_LINE) {
            return Err("too long to keep".into());
        }
        let short = |s: &str| s.chars().filter(|c| !c.is_control()).take(80).collect::<String>();
        let i = &t.info;
        let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        let data = serde_json::to_string(&lines).map_err(|e| e.to_string())?;
        // (from its lines: what a list sorts and shows is what's in it)
        let from = lines.iter().map(|l| l.at).min().unwrap_or(0);
        let to = lines.iter().map(|l| l.at).max().unwrap_or(0);
        let tx = lines.iter().filter(|l| l.tx).count() as i64;
        let c = self.c.lock();
        let p = params![
            short(&i.call),
            short(&i.radio),
            i.freq_hz,
            short(&i.mode),
            short(&i.lang),
            from,
            to,
            now_ms(),
            lines.len() as i64,
            tx,
            text,
            data,
            id
        ];
        match id {
            None => c
                .execute(
                    "INSERT INTO transcripts (call, radio, freq_hz, mode, lang, from_ms, to_ms, saved_ms, count, tx_count, text, data, id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    p,
                )
                .map(|_| c.last_insert_rowid())
                .map_err(|e| e.to_string()),
            Some(n) => match c.execute(
                "UPDATE transcripts SET call = ?1, radio = ?2, freq_hz = ?3, mode = ?4, lang = ?5, from_ms = ?6, to_ms = ?7, saved_ms = ?8,
                 count = ?9, tx_count = ?10, text = ?11, data = ?12 WHERE id = ?13",
                p,
            ) {
                Ok(0) => Err("no such transcript".into()),
                Ok(_) => Ok(n),
                Err(e) => Err(e.to_string()),
            },
        }
    }

    /// The ones kept, the newest first: those with `search` in what was said, the call, the radio, the mode or the
    /// frequency in kHz.
    pub fn transcripts(&self, search: &str, offset: u32, limit: u32) -> Result<Page, String> {
        let s = search.trim();
        // (contains, case ignored; the pattern's own % and _ taken literally; nothing: all of them)
        let like = format!("%{}%", s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let wh = "(text LIKE ?1 ESCAPE '\\' OR call LIKE ?1 ESCAPE '\\' OR radio LIKE ?1 ESCAPE '\\' OR mode LIKE ?1 ESCAPE '\\'
                   OR CAST(freq_hz / 1000 AS TEXT) LIKE ?1 ESCAPE '\\')";
        let limit = if limit == 0 { 50 } else { limit.min(200) };
        let c = self.c.lock();
        let run = || -> rusqlite::Result<Page> {
            Ok(Page {
                rows: c
                    .prepare(&format!("SELECT {COLS} FROM transcripts WHERE {wh} ORDER BY from_ms DESC, id DESC LIMIT {limit} OFFSET {offset}"))?
                    .query_map([&like], info)?
                    .collect::<rusqlite::Result<_>>()?,
                total: c.query_row(&format!("SELECT COUNT(*) FROM transcripts WHERE {wh}"), [&like], |r| r.get(0))?,
                all: c.query_row("SELECT COUNT(*) FROM transcripts", [], |r| r.get(0))?,
            })
        };
        run().map_err(|e| e.to_string())
    }

    /// One, whole.
    pub fn transcript(&self, id: i64) -> Result<Option<Transcript>, String> {
        let c = self.c.lock();
        let row = c
            .query_row(&format!("SELECT {COLS}, data FROM transcripts WHERE id = ?1"), [id], |r| {
                Ok((info(r)?, r.get::<_, String>(11)?))
            })
            .optional()
            .map_err(|e| e.to_string())?;
        row.map(|(info, data)| Ok(Transcript { info, lines: serde_json::from_str(&data).map_err(|e| e.to_string())? }))
            .transpose()
    }

    pub fn transcript_delete(&self, id: i64) -> Result<(), String> {
        match self.c.lock().execute("DELETE FROM transcripts WHERE id = ?1", [id]) {
            Ok(0) => Err("no such transcript".into()),
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(freq_hz: i64, mode: &str, lines: &[(i64, &str, bool)]) -> Transcript {
        Transcript {
            info: Info {
                call: "M9PSY".into(),
                radio: "HL2".into(),
                freq_hz,
                mode: mode.into(),
                lang: "en".into(),
                count: 99,
                ..Default::default()
            },
            lines: lines.iter().map(|&(at, text, tx)| Line { at, text: text.into(), tx }).collect(),
        }
    }

    #[test]
    fn kept_listed_read_and_deleted() {
        let d = Db::memory();
        let a = d
            .transcript_put(
                None,
                &said(
                    7_153_500,
                    "LSB",
                    &[(2000, "CQ contest", false), (5000, "M9PSY five nine", true), (3000, " ", false)],
                ),
            )
            .unwrap();
        let b = d.transcript_put(None, &said(14_250_000, "USB", &[(9000, "100% copy", false)])).unwrap();
        let p = d.transcripts("", 0, 0).unwrap();
        assert_eq!((p.total, p.all, p.rows.iter().map(|r| r.id).collect::<Vec<_>>()), (2, 2, vec![b, a]));
        // (its times and counts are its lines', whatever the page said; a blank one isn't kept)
        let i = &p.rows[1];
        assert_eq!((i.from_ms, i.to_ms, i.count, i.tx_count), (2000, 5000, 2, 1));
        let t = d.transcript(a).unwrap().unwrap();
        assert_eq!(&t.info, i);
        assert_eq!(t.lines[1], Line { at: 5000, text: "M9PSY five nine".into(), tx: true });
        // Found by what was said, the mode or the frequency; a % is a %.
        let ids = |s: &str| d.transcripts(s, 0, 0).unwrap().rows.iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(
            (ids("CONTEST"), ids("usb"), ids("7153"), ids("0%"), ids("%"), ids("nothing")),
            (vec![a], vec![b], vec![a], vec![b], vec![b], vec![])
        );
        assert_eq!(d.transcripts("", 1, 1).unwrap().rows[0].id, a);
        // Saved again as it goes on: in place.
        assert_eq!(
            d.transcript_put(Some(a), &said(7_153_500, "LSB", &[(2000, "CQ contest", false), (7000, "QSL", false)])),
            Ok(a)
        );
        assert_eq!(d.transcripts("qsl", 0, 0).unwrap().rows[0].to_ms, 7000);
        d.transcript_delete(a).unwrap();
        assert!(d.transcript(a).unwrap().is_none());
        assert!(d.transcript_delete(a).unwrap_err().starts_with("no such"));
        assert!(d.transcript_put(Some(a), &said(0, "", &[(1, "x", false)])).unwrap_err().starts_with("no such"));
    }

    #[test]
    fn nothing_or_too_much_is_refused() {
        let d = Db::memory();
        assert!(d.transcript_put(None, &said(0, "USB", &[])).is_err());
        assert!(d.transcript_put(None, &said(0, "USB", &[(1, "  ", false)])).is_err());
        assert!(d.transcript_put(None, &said(0, "USB", &[(1, &"x".repeat(MAX_LINE + 1), false)])).is_err());
        assert_eq!(d.transcripts("", 0, 0).unwrap().all, 0);
    }

    #[test]
    fn as_the_pages_send_and_read_it() {
        let t: Transcript = serde_json::from_str(r#"{"call":"M9PSY","freq_hz":7153500,"mode":"LSB","lines":[{"at":5,"text":"hi"},{"at":6,"text":"over","tx":true}]}"#).unwrap();
        let d = Db::memory();
        let id = d.transcript_put(None, &t).unwrap();
        let v = serde_json::to_value(d.transcript(id).unwrap().unwrap()).unwrap();
        assert_eq!(v["lines"], serde_json::json!([{"at":5,"text":"hi"},{"at":6,"text":"over","tx":true}]));
        assert_eq!(
            (v["id"].as_i64(), v["freq_hz"].as_i64(), v["tx_count"].as_i64()),
            (Some(id), Some(7_153_500), Some(1))
        );
    }
}
