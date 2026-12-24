//! The logbook's filters: conditions on a QSO's fields, all of which it must meet, answered in SQL so a log of
//! 100,000 QSOs stays quick. Each is a field, how it's compared and a value (several, comma-separated: any of them).
//!
//! The fields a page offers by name are in small letters: `call`, `band`, `mode` (a mode, or CW, PHONE or DATA as a
//! group), `date`, `country` (the DXCC entity its call is in, as the analytics count it), `cont`, `cq`, `itu`, `grid`,
//! `comment` (the comment or the notes), `confirmed` and `uploaded` (a service). Any other is an ADIF field, in
//! capitals.

use crate::cty::Countries;
use crate::upload;
use parking_lot::RwLock;
use rusqlite::functions::{Context, FunctionFlags};
use rusqlite::types::Value;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Cond {
    pub field: String,
    /// "is", "not", "has" (contains), "from", "to" (a number, or a date), "empty", "filled".
    pub op: String,
    #[serde(default)]
    pub value: String,
}

/// Conditions a QSO must all meet (none: every QSO).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Filter(pub Vec<Cond>);

/// The most conditions, and values in one (SQLite's own limits are far off).
const MAX_CONDS: usize = 40;
const MAX_VALUES: usize = 400;

/// The received fields that say a QSO is confirmed, by what (`any`: any of them; `award`: what most awards take).
const CONFIRMS: &[(&str, &str)] = &[
    ("lotw", "LOTW_QSL_RCVD"),
    ("card", "QSL_RCVD"),
    ("eqsl", "EQSL_QSL_RCVD"),
    ("qrz", "QRZCOM_QSO_DOWNLOAD_STATUS"),
    ("clublog", "APP_HL2TRX_CLUBLOG_MATCH"),
];

const PHONE: &str = "'SSB','USB','LSB','AM','FM','SAM','DIGITALVOICE','FREEDV','DMR','DSTAR','C4FM','M17'";

/// The SQL being made: its text's values, by number.
struct Sql {
    p: Vec<Value>,
}

impl Sql {
    fn bind(&mut self, v: impl Into<Value>) -> String {
        self.p.push(v.into());
        format!("?{}", self.p.len())
    }

    /// A column that is one of `values` (in capitals).
    fn one_of(&mut self, col: &str, values: &[String]) -> String {
        let marks: Vec<String> = values.iter().map(|v| self.bind(v.clone())).collect();
        format!("{col} IN ({})", marks.join(","))
    }

    /// Any of `values` anywhere in a column; or, `whole`, matching all of it ('*' any characters, '?' one).
    fn like(&mut self, col: &str, values: &[String], whole: bool) -> String {
        let any: Vec<String> = values
            .iter()
            .map(|v| {
                let e = v.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
                let m = self.bind(if whole { e.replace('*', "%").replace('?', "_") } else { format!("%{e}%") });
                format!("{col} LIKE {m} ESCAPE '\\'")
            })
            .collect();
        format!("({})", any.join(" OR "))
    }

    /// A number in any of `values`' ranges ("14", "20-25").
    fn ranges(&mut self, col: &str, values: &[String]) -> Result<String, String> {
        let mut any = Vec::new();
        for v in values {
            let (a, b) = v.split_once('-').unwrap_or((v, v));
            let n = |s: &str| s.trim().parse::<i64>().map_err(|_| format!("{v:?} isn't a zone, or zones as 14-16"));
            let (a, b) = (self.bind(n(a)?), self.bind(n(b)?));
            any.push(format!("{col} BETWEEN {a} AND {b}"));
        }
        Ok(format!("({})", any.join(" OR ")))
    }
}

/// An ADIF field of a QSO, in capitals and trimmed ('' if it hasn't it). `k`: a field's name, checked.
fn adif(k: &str) -> String {
    format!("UPPER(TRIM(COALESCE(json_extract(fields, '$.{k}'), '')))")
}

fn confirmed(by: &str) -> Result<String, String> {
    let yes = |k: &str| format!("{} IN ('Y','V')", adif(k));
    Ok(match by {
        "any" => format!("({})", CONFIRMS.iter().map(|(_, k)| yes(k)).collect::<Vec<_>>().join(" OR ")),
        "award" => format!("({} OR {})", yes("LOTW_QSL_RCVD"), yes("QSL_RCVD")),
        s => yes(CONFIRMS.iter().find(|(n, _)| *n == s).ok_or(format!("{s:?}: confirmed by what?"))?.1),
    })
}

/// A QSO a service has: sent from here, or marked so by the program it came from.
fn uploaded(service: &str) -> Result<String, String> {
    if !upload::SERVICES.contains(&service) {
        return Err(format!("{service:?}: uploaded to what?"));
    }
    let ours = format!("json_extract(sync, '$.{service}') IS NOT NULL");
    // (a logger ADIF has no fields for: only what's been sent from here is known)
    Ok(match upload::status_fields(service) {
        Some((st, _)) => format!("({ours} OR {} IN ('Y','M'))", adif(st)),
        None => format!("({ours})"),
    })
}

/// The start of a UTC day (YYYY-MM-DD or YYYYMMDD), ms.
fn day(v: &str) -> Result<i64, String> {
    let d: String = v.trim().replace('-', "");
    crate::adif::when(&d, "0000").ok_or(format!("{v:?} isn't a date (2026-12-24)"))
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The condition as SQL on `qso_log`, with its values: QSOs of `book` that match, and that have `search` in the
    /// call or any field.
    pub fn sql(&self, book: i64, search: &str) -> Result<(String, Vec<Value>), String> {
        if self.0.len() > MAX_CONDS {
            return Err("too many conditions".into());
        }
        let mut s = Sql { p: Vec::new() };
        let mut all = vec![format!("book = {}", s.bind(book))];
        let q = search.trim();
        if !q.is_empty() {
            let e = q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            let m = s.bind(format!("%{e}%"));
            all.push(format!("(call LIKE {m} ESCAPE '\\' OR fields LIKE {m} ESCAPE '\\')"));
        }
        for c in &self.0 {
            all.push(cond(&mut s, c)?);
        }
        Ok((all.join(" AND "), s.p))
    }
}

fn cond(s: &mut Sql, c: &Cond) -> Result<String, String> {
    let field = c.field.trim();
    let op = c.op.as_str();
    let raw = c.value.trim();
    let split = |v: &str| -> Vec<String> {
        v.split(',').map(|x| x.trim().to_ascii_uppercase()).filter(|x| !x.is_empty()).take(MAX_VALUES).collect()
    };
    let values = split(raw);
    if values.is_empty() && !matches!(op, "empty" | "filled") {
        return Err(format!("{field}: nothing to compare with"));
    }
    let not = |x: String| if op == "not" { format!("NOT {x}") } else { x };
    let is_not = || match op {
        "is" | "not" => Ok(()),
        _ => Err(format!("{field} can't be compared so ({op})")),
    };
    Ok(match field {
        "call" => match op {
            "has" => s.like("call", &values, false),
            _ => {
                is_not()?;
                not(s.like("call", &values, true))
            }
        },
        "band" => {
            is_not()?;
            not(s.one_of("UPPER(band)", &values))
        }
        "mode" => {
            is_not()?;
            // (a group, or a mode: SSB is every sideband QSO, however it was logged)
            let mut any = Vec::new();
            let mut names = Vec::new();
            for v in values {
                match v.as_str() {
                    "PHONE" => any.push(format!("UPPER(mode) IN ({PHONE})")),
                    "DATA" => any.push(format!("UPPER(mode) NOT IN ('CW',{PHONE})")),
                    "SSB" => names.extend(["SSB".to_string(), "USB".into(), "LSB".into()]),
                    _ => names.push(v),
                }
            }
            if !names.is_empty() {
                any.push(s.one_of("UPPER(mode)", &names));
            }
            not(format!("({})", any.join(" OR ")))
        }
        "date" => match op {
            "from" => format!("start_ms >= {}", s.bind(day(raw)?)),
            "to" => format!("start_ms < {}", s.bind(day(raw)? + 86_400_000)),
            _ => {
                is_not()?;
                let d = day(raw)?;
                let (a, b) = (s.bind(d), s.bind(d + 86_400_000));
                not(format!("(start_ms >= {a} AND start_ms < {b})"))
            }
        },
        "country" => {
            is_not()?;
            // (an entity's name can have a comma in it: '|' between several)
            let names: Vec<String> =
                raw.split('|').map(|x| x.trim().to_ascii_uppercase()).filter(|x| !x.is_empty()).collect();
            not(s.one_of(&format!("UPPER(log_country(call, {}))", adif("COUNTRY")), &names))
        }
        "cont" => {
            is_not()?;
            not(s.one_of(&format!("log_where(call, 0, {})", adif("CONT")), &values))
        }
        "cq" | "itu" => {
            is_not()?;
            let (n, k) = if field == "cq" { (1, "CQZ") } else { (2, "ITUZ") };
            not(s.ranges(&format!("CAST(log_where(call, {n}, {}) AS INTEGER)", adif(k)), &values)?)
        }
        "grid" => match op {
            "empty" => format!("{} = ''", adif("GRIDSQUARE")),
            "filled" => format!("{} != ''", adif("GRIDSQUARE")),
            _ => {
                is_not()?;
                // (a field, a square or more of it: IO, IO75, IO75tv)
                let starts: Vec<String> = values.iter().map(|v| format!("{v}*")).collect();
                not(s.like(&adif("GRIDSQUARE"), &starts, true))
            }
        },
        "comment" => {
            let col = format!("{} || char(10) || {}", adif("COMMENT"), adif("NOTES"));
            match op {
                "empty" => format!("({} = '' AND {} = '')", adif("COMMENT"), adif("NOTES")),
                "filled" => format!("({} != '' OR {} != '')", adif("COMMENT"), adif("NOTES")),
                // (commas are a comment's own)
                "has" => s.like(&format!("({col})"), &[raw.to_string()], false),
                "not" => format!("NOT {}", s.like(&format!("({col})"), &[raw.to_string()], false)),
                _ => return Err(format!("comment can't be compared so ({op})")),
            }
        }
        "confirmed" => {
            is_not()?;
            let any = values.iter().map(|v| confirmed(&v.to_ascii_lowercase())).collect::<Result<Vec<_>, _>>()?;
            not(format!("({})", any.join(" OR ")))
        }
        "uploaded" => {
            is_not()?;
            let any = values.iter().map(|v| uploaded(&v.to_ascii_lowercase())).collect::<Result<Vec<_>, _>>()?;
            not(format!("({})", any.join(" OR ")))
        }
        k => {
            let k = k.to_ascii_uppercase();
            if !crate::logbook::name_ok(&k) {
                return Err(format!("{field:?} isn't an ADIF field name"));
            }
            let col = adif(&k);
            match op {
                "empty" => format!("{col} = ''"),
                "filled" => format!("{col} != ''"),
                "has" => s.like(&col, &[raw.to_string()], false),
                "is" | "not" => not(s.like(&col, &values, true)),
                "from" | "to" => {
                    let n: f64 = raw.parse().map_err(|_| format!("{field}: {raw:?} isn't a number"))?;
                    let m = s.bind(n);
                    // (one without the field, or without a number in it, is in no range)
                    let cmp = if op == "from" { ">=" } else { "<=" };
                    format!("({col} GLOB '*[0-9]*' AND CAST({col} AS REAL) {cmp} {m})")
                }
                _ => return Err(format!("{field} can't be compared so ({op})")),
            }
        }
    })
}

/// The country file as the filters' SQL asks it: `log_country(call, COUNTRY)` its DXCC entity's name (else what the
/// QSO says), `log_where(call, 0|1|2, field)` its continent, CQ zone or ITU zone (the QSO's own first).
pub(crate) type Table = Arc<RwLock<Arc<Countries>>>;

pub(crate) fn functions(c: &rusqlite::Connection, table: &Table) -> rusqlite::Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8;
    let t = table.clone();
    c.create_scalar_function("log_country", 2, flags, move |x: &mut Context| {
        let call = x.get_raw(0).as_str().unwrap_or("");
        Ok(match t.read().dxcc(call) {
            Some(n) => n.to_string(),
            None => x.get_raw(1).as_str().unwrap_or("").to_string(),
        })
    })?;
    let t = table.clone();
    c.create_scalar_function("log_where", 3, flags, move |x: &mut Context| {
        let own = x.get_raw(2).as_str().unwrap_or("");
        if !own.is_empty() {
            return Ok(own.to_string());
        }
        let t = t.read();
        let e = t.find(x.get_raw(0).as_str().unwrap_or(""));
        Ok(e.map(|e| match x.get_raw(1).as_i64() {
            Ok(0) => e.continent.clone(),
            Ok(1) => e.cq.to_string(),
            _ => e.itu.to_string(),
        })
        .unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adif::Fields;
    use crate::db::Db;
    use crate::logbook::Logbook;

    const CTY: &str = include_str!("../../../../web/public/cty/cty.dat");

    fn f(p: &[(&str, &str)]) -> Fields {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn log() -> (Db, i64) {
        let d = Db::memory();
        d.set_countries(Countries::parse(CTY));
        let b = d.logbook_create(&Logbook { name: "Main".into(), ..Default::default() }).unwrap();
        let q = |call: &str, date: &str, band: &str, mode: &str, more: &[(&str, &str)]| {
            let mut x = f(&[("CALL", call), ("QSO_DATE", date), ("TIME_ON", "2359"), ("BAND", band), ("MODE", mode)]);
            x.extend(f(more));
            d.qso_import(b, &[x]).unwrap();
        };
        q(
            "G4ABC",
            "20261201",
            "20m",
            "FT8",
            &[("GRIDSQUARE", "IO91wm"), ("LOTW_QSL_RCVD", "Y"), ("LOTW_QSL_SENT", "Y")],
        );
        q("G4ABC/P", "20261202", "40m", "SSB", &[("SUBMODE", "LSB"), ("COMMENT", "50% off, nice_one"), ("CQZ", "15")]);
        q("K1ABC", "20261203", "20m", "CW", &[("QSL_RCVD", "v"), ("STATE", "ma"), ("TX_PWR", "100"), ("CONT", "NA")]);
        q("JA1XYZ", "20261204", "15m", "MFSK", &[("SUBMODE", "FT4"), ("EQSL_QSL_RCVD", "Y"), ("TX_PWR", "5")]);
        q("IT9AAA", "20261205", "10m", "SSB", &[("NOTES", "Etna"), ("TX_PWR", "QRP")]);
        q("QQ1AA", "20261206", "6m", "AM", &[("COUNTRY", "Atlantis"), ("GRIDSQUARE", "HM00")]);
        (d, b)
    }

    fn found(d: &Db, b: i64, conds: &[(&str, &str, &str)]) -> Vec<String> {
        let fl = Filter(
            conds
                .iter()
                .map(|(a, o, v)| Cond { field: a.to_string(), op: o.to_string(), value: v.to_string() })
                .collect(),
        );
        let mut v: Vec<String> =
            d.qsos_where(b, "", &fl, 100, None).unwrap().into_iter().map(|r| r.fields["CALL"].clone()).collect();
        assert_eq!(d.qsos_count(b, "", &fl).unwrap() as usize, v.len(), "{conds:?}");
        v.sort();
        v
    }

    #[test]
    fn each_field_is_compared_as_it_says() {
        let (d, b) = log();
        for (cond, want) in [
            (("call", "is", "g4abc"), vec!["G4ABC"]),
            (("call", "is", "G4ABC*"), vec!["G4ABC", "G4ABC/P"]),
            (("call", "is", "?1ABC, JA*"), vec!["JA1XYZ", "K1ABC"]),
            (("call", "has", "1a"), vec!["K1ABC", "QQ1AA"]),
            (("call", "not", "G4*"), vec!["IT9AAA", "JA1XYZ", "K1ABC", "QQ1AA"]),
            (("band", "is", "20M,15m"), vec!["G4ABC", "JA1XYZ", "K1ABC"]),
            (("band", "not", "20m"), vec!["G4ABC/P", "IT9AAA", "JA1XYZ", "QQ1AA"]),
            (("mode", "is", "phone"), vec!["G4ABC/P", "IT9AAA", "QQ1AA"]),
            (("mode", "is", "DATA"), vec!["G4ABC", "JA1XYZ"]),
            (("mode", "is", "CW,FT4"), vec!["JA1XYZ", "K1ABC"]),
            (("mode", "is", "SSB"), vec!["G4ABC/P", "IT9AAA"]),
            (("mode", "not", "data,cw"), vec!["G4ABC/P", "IT9AAA", "QQ1AA"]),
            (("country", "is", "england"), vec!["G4ABC", "G4ABC/P"]),
            (("country", "is", "Italy|United States"), vec!["IT9AAA", "K1ABC"]),
            (("country", "is", "Atlantis"), vec!["QQ1AA"]),
            (("country", "not", "England"), vec!["IT9AAA", "JA1XYZ", "K1ABC", "QQ1AA"]),
            (("cont", "is", "EU"), vec!["G4ABC", "G4ABC/P", "IT9AAA"]),
            (("cont", "is", "NA,AS"), vec!["JA1XYZ", "K1ABC"]),
            (("cq", "is", "14"), vec!["G4ABC"]),
            (("cq", "is", "14-15"), vec!["G4ABC", "G4ABC/P", "IT9AAA"]),
            (("itu", "is", "27, 45"), vec!["G4ABC", "G4ABC/P", "JA1XYZ"]),
            (("date", "from", "2026-12-04"), vec!["IT9AAA", "JA1XYZ", "QQ1AA"]),
            (("date", "to", "20261202"), vec!["G4ABC", "G4ABC/P"]),
            (("date", "is", "2026-12-03"), vec!["K1ABC"]),
            (("grid", "is", "io"), vec!["G4ABC"]),
            (("grid", "is", "HM00,IO91WM"), vec!["G4ABC", "QQ1AA"]),
            (("grid", "empty", ""), vec!["G4ABC/P", "IT9AAA", "JA1XYZ", "K1ABC"]),
            (("comment", "has", "50% off, nice_one"), vec!["G4ABC/P"]),
            (("comment", "has", "etna"), vec!["IT9AAA"]),
            (("comment", "has", "%"), vec!["G4ABC/P"]),
            (("comment", "filled", ""), vec!["G4ABC/P", "IT9AAA"]),
            (("confirmed", "is", "award"), vec!["G4ABC", "K1ABC"]),
            (("confirmed", "is", "any"), vec!["G4ABC", "JA1XYZ", "K1ABC"]),
            (("confirmed", "is", "eqsl,card"), vec!["JA1XYZ", "K1ABC"]),
            (("confirmed", "not", "any"), vec!["G4ABC/P", "IT9AAA", "QQ1AA"]),
            (("uploaded", "is", "lotw"), vec!["G4ABC"]),
            (("uploaded", "not", "lotw"), vec!["G4ABC/P", "IT9AAA", "JA1XYZ", "K1ABC", "QQ1AA"]),
            (("STATE", "is", "MA"), vec!["K1ABC"]),
            (("state", "filled", ""), vec!["K1ABC"]),
            (("TX_PWR", "from", "10"), vec!["K1ABC"]),
            (("TX_PWR", "to", "10"), vec!["JA1XYZ"]),
            (("NOTES", "has", "TN"), vec!["IT9AAA"]),
        ] {
            assert_eq!(found(&d, b, &[cond]), want, "{cond:?}");
        }
        assert_eq!(found(&d, b, &[]).len(), 6);
        assert_eq!(
            found(&d, b, &[("cont", "is", "EU"), ("mode", "is", "PHONE"), ("date", "to", "2026-12-02")]),
            ["G4ABC/P"]
        );
        assert_eq!(found(&d, b + 1, &[]).len(), 0, "another logbook's aren't found");
    }

    #[test]
    fn with_no_country_file_a_qsos_own_fields_answer() {
        let (d, b) = log();
        d.set_countries(Countries::default());
        assert_eq!(found(&d, b, &[("cont", "is", "NA")]), ["K1ABC"]);
        assert_eq!(found(&d, b, &[("country", "is", "Atlantis")]), ["QQ1AA"]);
        assert!(found(&d, b, &[("country", "is", "England")]).is_empty());
    }

    #[test]
    fn what_makes_no_sense_is_refused_in_words_and_nothing_reaches_the_sql() {
        let (d, b) = log();
        for (a, o, v) in [
            ("band", "is", ""),
            ("band", "has", "20"),
            ("date", "from", "yesterday"),
            ("cq", "is", "14-x"),
            ("confirmed", "is", "hope"),
            ("uploaded", "is", "x') OR 1=1 --"),
            ("STATE') OR 1=1 --", "is", "MA"),
            ("NAME", "sounds like", "Bob"),
            ("TX_PWR", "from", "lots"),
        ] {
            let e = Filter(vec![Cond { field: a.into(), op: o.into(), value: v.into() }]).sql(b, "");
            assert!(e.is_err(), "{a} {o} {v}: {e:?}");
        }
        let many = Filter(vec![Cond { field: "band".into(), op: "is".into(), value: "20m".into() }; 41]);
        assert!(many.sql(b, "").is_err());
        // values are only ever values
        assert!(found(&d, b, &[("NAME", "is", "x') OR 1=1 --")]).is_empty());
        assert_eq!(d.qsos(b, "%' OR 1=1 --", 10, None).len(), 0);
    }
}
