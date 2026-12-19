//! A logbook's QSOs uploaded to the services it is set to send them to: QRZ.com's logbook, Club Log, eQSL and LoTW.
//! The work is kept in the database, beside the QSOs and changed with them in one transaction: so nothing is lost to
//! a restart, and each QSO is sent once however many pages log into the logbook. The server's uploader does the
//! sending (server/src/upload): this is what it sends, and what it has sent.
//!
//! - `log_accounts`: the accounts at each service, each for a callsign (its credentials: the server never gives
//!   those back to a page), and whether it has been stopped (`held`: its credentials were refused, say), which
//!   nothing is sent past until it is saved again, tested, or retried. Kept apart from the logbooks, so one account
//!   serves every logbook of its callsign.
//! - `log_services`: a logbook's settings for a service: on or off, the account it uses, how long a QSO waits.
//! - `log_uploads`: the work: a QSO to send ("send", read as it is when it goes, so an edit before then goes with
//!   it), or one to delete there ("delete", what the service finds it by kept in `data`: the QSO is gone here).
//!   Each waits until `due_ms`; one that keeps failing is retried later and later, and then given up (`failed`)
//!   until it is retried by hand.
//! - A QSO's `sync`: what each service has had of it (when, its id there, what it was sent as), and ADIF's own
//!   fields for the upload (QRZCOM_QSO_UPLOAD_STATUS, LOTW_QSL_SENT, ...) in its fields, for an export to carry.
//!   Those fields are the uploader's: a page's edit leaves them as they are.
//!
//! A QSO edited after it was sent goes again to the services that replace one (QRZ.com, Club Log); for those that
//! can't (eQSL, LoTW: a second upload is a second QSO there) it is marked changed, for the operator to see to. A
//! QSO deleted here is deleted there too (QRZ.com, Club Log), unless the logbook's settings say not to. QSOs
//! imported from a file aren't sent by themselves (they've likely been uploaded by the program they came from): a
//! service's "upload what hasn't been" sends them.

use crate::adif::Fields;
use crate::db::{Db, now_ms};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

pub const SERVICES: &[&str] = &["qrz", "clublog", "eqsl", "lotw"];

/// A service's ADIF fields for a QSO's upload: its status ("Y" sent, "M" changed since) and the date it was sent.
pub fn status_fields(service: &str) -> Option<(&'static str, &'static str)> {
    Some(match service {
        "qrz" => ("QRZCOM_QSO_UPLOAD_STATUS", "QRZCOM_QSO_UPLOAD_DATE"),
        "clublog" => ("CLUBLOG_QSO_UPLOAD_STATUS", "CLUBLOG_QSO_UPLOAD_DATE"),
        "eqsl" => ("EQSL_QSL_SENT", "EQSL_QSLSDATE"),
        "lotw" => ("LOTW_QSL_SENT", "LOTW_QSLSDATE"),
        _ => return None,
    })
}

/// The fields only the uploader sets (a page's edit keeps them as they were).
pub fn owned(field: &str) -> bool {
    SERVICES.iter().filter_map(|s| status_fields(s)).any(|(a, b)| a == field || b == field)
}

/// Whether a service takes a QSO again in place of the one it has (an edit), and deletes one (QRZ.com, Club Log).
pub fn follows_changes(service: &str) -> bool {
    matches!(service, "qrz" | "clublog")
}

/// How long after it's logged a QSO goes, unless the settings say: time to put a mistake right first. LoTW's
/// longer, so a run of QSOs goes in one signing.
pub fn default_delay_s(service: &str) -> i64 {
    if service == "lotw" { 300 } else { 60 }
}

/// After a failure, the next try this long after (the last repeated), until `GIVE_UP` tries.
const BACKOFF_S: &[i64] = &[60, 120, 300, 900, 1800, 3600];
pub const GIVE_UP: i64 = 30;

pub fn backoff_ms(tries: i64) -> i64 {
    BACKOFF_S[(tries.max(1) as usize - 1).min(BACKOFF_S.len() - 1)] * 1000
}

/// What a QSO is to a service: the call, the minute, the band, the mode. A QSO sent whose key changes is another
/// QSO there.
pub fn key(f: &Fields) -> String {
    let g = |k: &str| f.get(k).map(|v| v.trim().to_ascii_uppercase()).unwrap_or_default();
    let t = g("TIME_ON");
    format!("{}|{}{}|{}|{}", g("CALL"), g("QSO_DATE"), t.get(..4).unwrap_or(&t), g("BAND"), g("MODE"))
}

/// The settings of an account at a service that are its own (its credentials, and where it is): the rest of a
/// service's settings are a logbook's.
pub fn account_keys(service: &str) -> &'static [&'static str] {
    match service {
        "qrz" => &["api_key"],
        "clublog" => &["email", "password", "app_key"],
        "eqsl" => &["user", "password", "qth_nickname"],
        "lotw" => &["tqsl", "location", "cert_password", "web_user", "web_password"],
        _ => &[],
    }
}

/// An account at a service, for a callsign.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Account {
    pub id: i64,
    pub service: String,
    /// The callsign it's for (Club Log's: the callsign QSOs go to it under).
    pub callsign: String,
    /// A name for it, to tell two of one callsign apart.
    pub label: String,
    /// Its credentials and the like (never to a page).
    pub config: Map<String, Value>,
    /// Why it was stopped (empty: it isn't).
    pub held: String,
    pub last_ok_ms: i64,
    pub last_error: String,
    pub created_ms: i64,
}

/// A logbook's settings for one service, with the account it uses.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Service {
    pub book: i64,
    pub service: String,
    /// The logbook's: enabled, delay_s, delete_remote, account (its id).
    pub config: Map<String, Value>,
    pub account: Option<Account>,
}

impl Service {
    pub fn enabled(&self) -> bool {
        self.config.get("enabled").and_then(Value::as_bool).unwrap_or(false)
    }
    /// A setting: the account's, else the logbook's.
    pub fn text(&self, k: &str) -> String {
        self.account
            .as_ref()
            .and_then(|a| a.config.get(k))
            .or_else(|| self.config.get(k))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }
    /// The account's callsign ("": none).
    pub fn callsign(&self) -> String {
        self.account.as_ref().map(|a| a.callsign.clone()).unwrap_or_default()
    }
    /// Why its account is stopped ("": it isn't, or there's none).
    pub fn held(&self) -> &str {
        self.account.as_ref().map(|a| a.held.as_str()).unwrap_or("")
    }
    pub fn account_id(&self) -> Option<i64> {
        self.config.get("account").and_then(Value::as_i64)
    }
    pub fn flag(&self, k: &str, default: bool) -> bool {
        self.config.get(k).and_then(Value::as_bool).unwrap_or(default)
    }
    pub fn delay_ms(&self) -> i64 {
        self.config
            .get("delay_s")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| default_delay_s(&self.service))
            .clamp(0, 86_400)
            * 1000
    }
}

/// A piece of the work, with the QSO as it is now (a send's).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Job {
    pub id: i64,
    pub book: i64,
    pub qso: Option<i64>,
    pub service: String,
    /// "send" or "delete".
    pub kind: String,
    /// A delete's: what the service finds the QSO by.
    pub data: Value,
    pub tries: i64,
    /// Bumped each time it's queued again (an edit): one done only if it hasn't been since it was read.
    pub rev: i64,
    pub fields: Fields,
    /// What the service has had of it (Null: nothing yet).
    pub sent: Value,
}

/// A piece of the work that was given up, for the settings to show.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Failed {
    pub id: i64,
    pub qso: Option<i64>,
    pub kind: String,
    pub call: String,
    pub start_ms: i64,
    pub band: String,
    pub error: String,
}

/// A service switched on that's stopped, or has QSOs it gave up on: for every page to show (not only the settings).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Problem {
    pub book: i64,
    pub service: String,
    /// Why it was stopped ("": it isn't).
    pub held: String,
    /// QSOs given up on.
    pub failed: i64,
}

/// A service's counts in a logbook.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Counts {
    pub sent: i64,
    pub pending: i64,
    pub failed: i64,
    /// QSOs neither sent nor queued (logged before it was set up, imported, ...): what "upload what hasn't been"
    /// would send.
    pub unsent: i64,
    /// Sent, and changed since, to a service that can't take it again.
    pub changed: i64,
}

fn date(ms: i64) -> String {
    crate::adif::date_time(ms).0
}

const ACCOUNT_COLS: &str =
    "a.id, a.service, a.callsign, a.label, a.config, a.held, a.last_ok_ms, a.last_error, a.created_ms";

fn account_at(r: &rusqlite::Row, i: usize) -> rusqlite::Result<Option<Account>> {
    let Some(id) = r.get::<_, Option<i64>>(i)? else { return Ok(None) };
    let c: String = r.get(i + 4)?;
    Ok(Some(Account {
        id,
        service: r.get(i + 1)?,
        callsign: r.get(i + 2)?,
        label: r.get(i + 3)?,
        config: serde_json::from_str(&c).unwrap_or_default(),
        held: r.get(i + 5)?,
        last_ok_ms: r.get(i + 6)?,
        last_error: r.get(i + 7)?,
        created_ms: r.get(i + 8)?,
    }))
}

fn service_row(r: &rusqlite::Row) -> rusqlite::Result<Service> {
    let c: String = r.get(2)?;
    Ok(Service {
        book: r.get(0)?,
        service: r.get(1)?,
        config: serde_json::from_str(&c).unwrap_or_default(),
        account: account_at(r, 3)?,
    })
}

fn services_sql(filter: &str) -> String {
    format!(
        "SELECT s.book, s.service, s.config, {ACCOUNT_COLS} FROM log_services s
         LEFT JOIN log_accounts a ON a.id = json_extract(s.config, '$.account') AND a.service = s.service WHERE {filter} ORDER BY s.service"
    )
}

/// A logbook's services (those it has settings for).
pub(crate) fn services_in(c: &Connection, book: i64) -> rusqlite::Result<Vec<Service>> {
    let mut s = c.prepare(&services_sql("s.book = ?1"))?;
    s.query_map([book], service_row)?.collect()
}

/// Credentials kept with a logbook's settings, from before accounts: each made an account (for the logbook's
/// callsign) the logbook uses.
pub(crate) fn migrate_accounts(c: &Connection) -> rusqlite::Result<()> {
    let rows: Vec<(i64, String, String, String, String)> = {
        let mut s = c.prepare(
            "SELECT s.book, s.service, s.config, s.held, COALESCE(b.station_call, '') FROM log_services s JOIN logbooks b ON b.id = s.book
             WHERE json_extract(s.config, '$.account') IS NULL",
        )?;
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (book, service, config, held, call) in rows {
        let mut cfg: Map<String, Value> = serde_json::from_str(&config).unwrap_or_default();
        let mut acc = Map::new();
        for k in account_keys(&service) {
            if let Some(v) = cfg.remove(*k) {
                acc.insert(k.to_string(), v);
            }
        }
        let call = cfg
            .remove("callsign")
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(call);
        if acc.is_empty() {
            continue;
        }
        c.execute(
            "INSERT INTO log_accounts (service, callsign, label, config, held, created_ms) VALUES (?1, ?2, '', ?3, ?4, ?5)",
            params![service, call.trim().to_ascii_uppercase(), Value::Object(acc).to_string(), held, now_ms()],
        )?;
        cfg.insert("account".into(), json!(c.last_insert_rowid()));
        c.execute(
            "UPDATE log_services SET config = ?3 WHERE book = ?1 AND service = ?2",
            params![book, service, Value::Object(cfg).to_string()],
        )?;
    }
    Ok(())
}

/// A QSO logged: queued for each service its logbook sends to, but those the session logging it has switched off
/// for its own QSOs (`skip`).
pub(crate) fn on_add(c: &Connection, book: i64, qso: i64, skip: &[String], now: i64) -> rusqlite::Result<()> {
    for s in services_in(c, book)?.into_iter().filter(|s| s.enabled() && !skip.iter().any(|k| k == &s.service)) {
        c.execute(
            "INSERT OR IGNORE INTO log_uploads (book, qso, service, kind, data, due_ms, created_ms) VALUES (?1, ?2, ?3, 'send', '{}', ?4, ?5)",
            params![book, qso, s.service, now + s.delay_ms(), now],
        )?;
    }
    Ok(())
}

/// Whether an edit changed what LoTW and eQSL know a QSO by, so it must go to them again: as the reference decides
/// (call, band, mode and submode, frequency to the Hz, DXCC entity, satellite and its mode, propagation, the
/// receive band and frequency, locator, VUCC squares, start time), each compared in capitals, trimmed.
pub fn requires_qsl_reupload(old: &Fields, new: &Fields) -> bool {
    let g = |f: &Fields, k: &str| f.get(k).map(|v| v.trim().to_ascii_uppercase()).unwrap_or_default();
    let hz = |f: &Fields, k: &str| crate::cabrillo::freq_hz(&g(f, k)).unwrap_or(0);
    let int = |f: &Fields, k: &str| crate::cabrillo::leading_int(&g(f, k));
    let squares = |f: &Fields| g(f, "VUCC_GRIDS").split_whitespace().collect::<String>();
    // (to the second, a time without seconds at :00)
    let start = |f: &Fields| {
        let t = g(f, "TIME_ON");
        format!("{}{}", g(f, "QSO_DATE"), if t.len() == 4 { format!("{t}00") } else { t })
    };
    ["CALL", "BAND", "MODE", "SUBMODE", "SAT_NAME", "SAT_MODE", "PROP_MODE", "BAND_RX", "GRIDSQUARE"]
        .iter()
        .any(|k| g(old, k) != g(new, k))
        || hz(old, "FREQ") != hz(new, "FREQ")
        || hz(old, "FREQ_RX") != hz(new, "FREQ_RX")
        || int(old, "DXCC") != int(new, "DXCC")
        || squares(old) != squares(new)
        || start(old) != start(new)
}

/// A QSO edited (`f`: its new fields, the uploader's own taken from `old` already): queued again for the services
/// it was sent to that replace one; for LoTW and eQSL, which can't, sent again as a new QSO when what they know it
/// by changed (its sent mark back to N, as the reference does), else marked changed; its upload fields and `sync`
/// as they are to be kept. `by_operator`: an edit (not what a service's confirmation put on it, which never sends
/// it again).
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_update(
    c: &Connection,
    book: i64,
    qso: i64,
    old: &Fields,
    f: &mut Fields,
    sync: &mut Map<String, Value>,
    now: i64,
    by_operator: bool,
) -> rusqlite::Result<()> {
    let content =
        |x: &Fields| x.iter().filter(|(k, _)| !owned(k)).map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>();
    if content(old) == content(f) {
        return Ok(());
    }
    let reupload = by_operator && requires_qsl_reupload(old, f);
    let mut again: Vec<&str> = Vec::new();
    for service in ["lotw", "eqsl"] {
        let Some((st, d)) = status_fields(service) else { continue };
        if reupload && f.get(st).is_some_and(|v| v.trim().eq_ignore_ascii_case("Y")) {
            f.insert(st.into(), "N".into());
            f.remove(d);
            sync.remove(service);
            again.push(service);
        }
    }
    for s in services_in(c, book)?.into_iter().filter(Service::enabled) {
        if again.contains(&s.service.as_str()) {
            c.execute(
                "INSERT INTO log_uploads (book, qso, service, kind, data, due_ms, created_ms) VALUES (?1, ?2, ?3, 'send', '{}', ?4, ?5)
                 ON CONFLICT (qso, service) WHERE kind = 'send' DO UPDATE SET due_ms = excluded.due_ms, tries = 0, failed = 0, error = '', rev = rev + 1",
                params![book, qso, s.service, now + s.delay_ms(), now],
            )?;
            continue;
        }
        let Some(entry) = sync.get_mut(&s.service).and_then(Value::as_object_mut) else { continue };
        if follows_changes(&s.service) {
            c.execute(
                "INSERT INTO log_uploads (book, qso, service, kind, data, due_ms, created_ms) VALUES (?1, ?2, ?3, 'send', '{}', ?4, ?5)
                 ON CONFLICT (qso, service) WHERE kind = 'send' DO UPDATE SET due_ms = excluded.due_ms, tries = 0, failed = 0, error = '', rev = rev + 1",
                params![book, qso, s.service, now + s.delay_ms(), now],
            )?;
            if let Some((st, _)) = status_fields(&s.service) {
                f.insert(st.into(), "M".into());
            }
        } else if entry.get("key").and_then(Value::as_str).is_some_and(|k| k != key(f)) {
            entry.insert("changed".into(), Value::Bool(true));
        }
    }
    Ok(())
}

/// A QSO deleted (its fields and `sync` as they were): deleted there too, from the services that delete and have
/// it, unless the logbook says not to. (Its sends still waiting go with it: the foreign key.)
pub(crate) fn on_delete(
    c: &Connection,
    book: i64,
    f: &Fields,
    sync: &Map<String, Value>,
    now: i64,
) -> rusqlite::Result<()> {
    for s in services_in(c, book)?
        .into_iter()
        .filter(|s| s.enabled() && follows_changes(&s.service) && s.flag("delete_remote", true))
    {
        let Some(entry) = sync.get(&s.service).and_then(Value::as_object) else { continue };
        let g = |k: &str| f.get(k).cloned().unwrap_or_default();
        // (what the service has: as it was sent, which an edit not yet sent again may differ from)
        let data = json!({
            "sent": entry,
            "call": g("CALL"), "qso_date": g("QSO_DATE"), "time_on": g("TIME_ON"), "band": g("BAND"),
            "station_call": g("STATION_CALLSIGN"),
        });
        c.execute(
            "INSERT INTO log_uploads (book, qso, service, kind, data, due_ms, created_ms) VALUES (?1, NULL, ?2, 'delete', ?3, ?4, ?4)",
            params![book, s.service, data.to_string(), now],
        )?;
    }
    Ok(())
}

impl Db {
    pub fn log_services(&self, book: i64) -> Vec<Service> {
        Self::report("reading upload settings", services_in(&self.c.lock(), book)).unwrap_or_default()
    }

    pub fn log_service(&self, book: i64, service: &str) -> Option<Service> {
        let c = self.c.lock();
        Self::report(
            "reading upload settings",
            c.query_row(&services_sql("s.book = ?1 AND s.service = ?2"), params![book, service], service_row)
                .optional(),
        )
        .flatten()
    }

    /// A logbook's settings for a service saved (whole: the caller has checked them): what was given up is tried
    /// again.
    pub fn log_service_save(&self, book: i64, service: &str, config: &Map<String, Value>) -> Result<(), String> {
        if !SERVICES.contains(&service) {
            return Err("no such service".into());
        }
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        t.execute(
            "INSERT INTO log_services (book, service, config) VALUES (?1, ?2, ?3)
             ON CONFLICT (book, service) DO UPDATE SET config = excluded.config",
            params![book, service, Value::Object(config.clone()).to_string()],
        )
        .map_err(|e| {
            if e.to_string().contains("FOREIGN KEY") { "no such logbook".to_string() } else { e.to_string() }
        })?;
        t.execute(
            "UPDATE log_uploads SET failed = 0, tries = 0, due_ms = ?3 WHERE book = ?1 AND service = ?2 AND failed = 1",
            params![book, service, now_ms()],
        )
        .map_err(|e| e.to_string())?;
        t.commit().map_err(|e| e.to_string())
    }

    /// An account stopped (`held`: why), or how its last try went.
    pub fn log_account_status(&self, account: i64, held: Option<&str>, ok_ms: Option<i64>, error: Option<&str>) {
        let c = self.c.lock();
        let r = c.execute(
            "UPDATE log_accounts SET held = COALESCE(?2, held), last_ok_ms = COALESCE(?3, last_ok_ms), last_error = COALESCE(?4, last_error) WHERE id = ?1",
            params![account, held, ok_ms, error],
        );
        Self::report("keeping an upload's status", r);
    }

    // The accounts.

    pub fn log_accounts(&self) -> Vec<Account> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(&format!(
                "SELECT {ACCOUNT_COLS} FROM log_accounts a ORDER BY a.service, a.callsign, a.label, a.id"
            ))?;
            s.query_map([], |r| account_at(r, 0).map(Option::unwrap_or_default))?.collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading accounts", r).unwrap_or_default()
    }

    pub fn log_account(&self, id: i64) -> Option<Account> {
        let c = self.c.lock();
        Self::report(
            "reading an account",
            c.query_row(&format!("SELECT {ACCOUNT_COLS} FROM log_accounts a WHERE a.id = ?1"), [id], |r| {
                account_at(r, 0)
            })
            .optional(),
        )
        .flatten()
        .flatten()
    }

    /// An account made (its settings checked by the caller): its id.
    pub fn log_account_create(
        &self,
        service: &str,
        callsign: &str,
        label: &str,
        config: &Map<String, Value>,
    ) -> Result<i64, String> {
        if !SERVICES.contains(&service) {
            return Err("no such service".into());
        }
        let c = self.c.lock();
        c.execute(
            "INSERT INTO log_accounts (service, callsign, label, config, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                service,
                callsign.trim().to_ascii_uppercase(),
                label.trim(),
                Value::Object(config.clone()).to_string(),
                now_ms()
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(c.last_insert_rowid())
    }

    /// An account saved (whole): it starts again if it was stopped, and what its logbooks gave up is tried again.
    pub fn log_account_update(
        &self,
        id: i64,
        callsign: &str,
        label: &str,
        config: &Map<String, Value>,
    ) -> Result<(), String> {
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        let n = t
            .execute(
                "UPDATE log_accounts SET callsign = ?2, label = ?3, config = ?4, held = '', last_error = '' WHERE id = ?1",
                params![id, callsign.trim().to_ascii_uppercase(), label.trim(), Value::Object(config.clone()).to_string()],
            )
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("no such account".into());
        }
        t.execute(
            "UPDATE log_uploads SET failed = 0, tries = 0, due_ms = ?2 WHERE failed = 1 AND EXISTS (SELECT 1 FROM log_services s
               WHERE s.book = log_uploads.book AND s.service = log_uploads.service AND json_extract(s.config, '$.account') = ?1)",
            params![id, now_ms()],
        )
        .map_err(|e| e.to_string())?;
        t.commit().map_err(|e| e.to_string())
    }

    /// An account deleted: the logbooks that used it stop uploading to its service (switched off, none chosen).
    /// How many did.
    pub fn log_account_delete(&self, id: i64) -> Result<usize, String> {
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        let n = t
            .execute(
                "UPDATE log_services SET config = json_set(json_remove(config, '$.account'), '$.enabled', json('false')) WHERE json_extract(config, '$.account') = ?1",
                [id],
            )
            .map_err(|e| e.to_string())?;
        if t.execute("DELETE FROM log_accounts WHERE id = ?1", [id]).map_err(|e| e.to_string())? == 0 {
            return Err("no such account".into());
        }
        // (a LoTW account's certificates and their keys with it)
        t.execute("DELETE FROM lotw_certs WHERE account = ?1", [id]).map_err(|e| e.to_string())?;
        t.commit().map_err(|e| e.to_string())?;
        Ok(n)
    }

    /// The logbooks using an account (their ids).
    pub fn log_account_books(&self, id: i64) -> Vec<i64> {
        let c = self.c.lock();
        let r = (|| {
            let mut s =
                c.prepare("SELECT book FROM log_services WHERE json_extract(config, '$.account') = ?1 ORDER BY book")?;
            s.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()
        })();
        Self::report("reading an account's logbooks", r).unwrap_or_default()
    }

    /// The work due now, of services set to send and not stopped: the oldest first.
    pub fn log_jobs_due(&self, now: i64, limit: usize) -> Vec<Job> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(
                "SELECT u.id, u.book, u.qso, u.service, u.kind, u.data, u.tries, u.rev, q.fields, q.sync
                 FROM log_uploads u JOIN log_services s ON s.book = u.book AND s.service = u.service
                 JOIN log_accounts a ON a.id = json_extract(s.config, '$.account') AND a.service = s.service
                 LEFT JOIN qso_log q ON q.id = u.qso
                 WHERE u.failed = 0 AND u.due_ms <= ?1 AND a.held = '' AND json_extract(s.config, '$.enabled') = 1
                 ORDER BY u.due_ms, u.id LIMIT ?2",
            )?;
            s.query_map(params![now, limit as i64], |r| {
                let service: String = r.get(3)?;
                let data: String = r.get(5)?;
                let fields: Option<String> = r.get(8)?;
                let sync: Option<String> = r.get(9)?;
                let sync: Map<String, Value> = sync.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                Ok(Job {
                    id: r.get(0)?,
                    book: r.get(1)?,
                    qso: r.get(2)?,
                    sent: sync.get(&service).cloned().unwrap_or(Value::Null),
                    service,
                    kind: r.get(4)?,
                    data: serde_json::from_str(&data).unwrap_or(Value::Null),
                    tries: r.get(6)?,
                    rev: r.get(7)?,
                    fields: fields.and_then(|f| serde_json::from_str(&f).ok()).unwrap_or_default(),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading uploads due", r).unwrap_or_default()
    }

    /// A send done: what the service now has (`entry`: its id there, ...), kept with the QSO with ADIF's fields
    /// for it (its `updated_ms` as it was: a page editing it isn't refused for this). If the QSO was queued
    /// again meanwhile (an edit), that stays to go. A delete done: gone.
    pub fn log_job_done(&self, job: &Job, sent: &Fields, mut entry: Map<String, Value>) {
        let now = now_ms();
        let mut c = self.c.lock();
        let r = (|| {
            let t = c.transaction()?;
            let gone = t.execute("DELETE FROM log_uploads WHERE id = ?1 AND rev = ?2", params![job.id, job.rev])? == 1;
            if let Some(q) = job.qso {
                let row: Option<(String, String)> = t
                    .query_row("SELECT fields, sync FROM qso_log WHERE id = ?1", [q], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?;
                if let Some((fj, sj)) = row {
                    let mut f: Fields = serde_json::from_str(&fj).unwrap_or_default();
                    let mut sync: Map<String, Value> = serde_json::from_str(&sj).unwrap_or_default();
                    entry.insert("at".into(), json!(now));
                    entry.insert("key".into(), json!(key(sent)));
                    // (changed since it was read, where it can't go again: so marked)
                    if !follows_changes(&job.service) && key(&f) != key(sent) {
                        entry.insert("changed".into(), Value::Bool(true));
                    }
                    sync.insert(job.service.clone(), Value::Object(entry));
                    if let Some((st, d)) = status_fields(&job.service) {
                        f.insert(st.into(), if gone { "Y" } else { "M" }.into());
                        f.insert(d.into(), date(now));
                    }
                    t.execute(
                        "UPDATE qso_log SET fields = ?2, sync = ?3 WHERE id = ?1",
                        params![q, serde_json::to_string(&f).unwrap_or_default(), Value::Object(sync).to_string()],
                    )?;
                }
            }
            t.execute("UPDATE log_accounts SET last_ok_ms = ?3, last_error = '' WHERE id = (SELECT json_extract(config, '$.account') FROM log_services WHERE book = ?1 AND service = ?2)", params![job.book, job.service, now])?;
            t.commit()
        })();
        Self::report("keeping an upload done", r);
    }

    /// A try that failed, to be tried again at `due_ms`, or given up (`give_up`: failed until retried by hand).
    pub fn log_job_failed(&self, job: &Job, error: &str, give_up: bool, due_ms: i64) {
        let c = self.c.lock();
        let r = c.execute(
            "UPDATE log_uploads SET tries = tries + 1, error = ?2, failed = ?3, due_ms = ?4 WHERE id = ?1 AND rev = ?5",
            params![job.id, error, give_up as i64, due_ms, job.rev],
        );
        Self::report("keeping an upload's failure", r);
        let r = c.execute("UPDATE log_accounts SET last_error = ?3 WHERE id = (SELECT json_extract(config, '$.account') FROM log_services WHERE book = ?1 AND service = ?2)", params![job.book, job.service, error]);
        Self::report("keeping an upload's failure", r);
    }

    /// What was given up, of a service in a logbook (and why).
    pub fn log_failed(&self, book: i64, service: &str) -> Vec<Failed> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(
                "SELECT u.id, u.qso, u.kind, COALESCE(q.call, json_extract(u.data, '$.call'), ''), COALESCE(q.start_ms, 0), COALESCE(q.band, json_extract(u.data, '$.band'), ''), u.error, u.data
                 FROM log_uploads u LEFT JOIN qso_log q ON q.id = u.qso WHERE u.book = ?1 AND u.service = ?2 AND u.failed = 1 ORDER BY u.id",
            )?;
            s.query_map(params![book, service], |r| {
                let mut start_ms: i64 = r.get(4)?;
                if start_ms == 0 {
                    let d: Value = serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or(Value::Null);
                    let g = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                    start_ms = crate::adif::when(&g("qso_date"), &g("time_on")).unwrap_or(0);
                }
                Ok(Failed {
                    id: r.get(0)?,
                    qso: r.get(1)?,
                    kind: r.get(2)?,
                    call: r.get(3)?,
                    start_ms,
                    band: r.get(5)?,
                    error: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading failed uploads", r).unwrap_or_default()
    }

    /// A service in a logbook started again: no longer stopped; what was given up tried now (`job`: just that one).
    pub fn log_retry(&self, book: i64, service: &str, job: Option<i64>) -> usize {
        let now = now_ms();
        let c = self.c.lock();
        let r = c.execute("UPDATE log_accounts SET held = '', last_error = '' WHERE id = (SELECT json_extract(config, '$.account') FROM log_services WHERE book = ?1 AND service = ?2)", params![book, service]);
        Self::report("retrying uploads", r);
        let r = c.execute(
            "UPDATE log_uploads SET failed = 0, tries = 0, error = '', due_ms = ?3 WHERE book = ?1 AND service = ?2 AND failed = 1 AND (?4 IS NULL OR id = ?4)",
            params![book, service, now, job],
        );
        Self::report("retrying uploads", r).unwrap_or(0)
    }

    /// A piece of the work dropped (a failure the operator has seen to elsewhere).
    pub fn log_job_drop(&self, book: i64, service: &str, job: i64) -> bool {
        let c = self.c.lock();
        Self::report(
            "dropping an upload",
            c.execute(
                "DELETE FROM log_uploads WHERE id = ?1 AND book = ?2 AND service = ?3",
                params![job, book, service],
            ),
        )
        .unwrap_or(0)
            == 1
    }

    /// A QSO marked sent to a service by hand (it's there already: sent from elsewhere), its sending dropped.
    pub fn log_mark_sent(&self, qso: i64, service: &str) -> Result<(), String> {
        let (st, d) = status_fields(service).ok_or("no such service")?;
        let now = now_ms();
        let mut c = self.c.lock();
        let r = (|| {
            let t = c.transaction()?;
            let row: Option<(String, String)> = t
                .query_row("SELECT fields, sync FROM qso_log WHERE id = ?1", [qso], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let Some((fj, sj)) = row else { return Ok(false) };
            let mut f: Fields = serde_json::from_str(&fj).unwrap_or_default();
            let mut sync: Map<String, Value> = serde_json::from_str(&sj).unwrap_or_default();
            sync.insert(service.into(), json!({ "at": now, "key": key(&f), "by_hand": true }));
            f.insert(st.into(), "Y".into());
            f.insert(d.into(), date(now));
            t.execute(
                "UPDATE qso_log SET fields = ?2, sync = ?3 WHERE id = ?1",
                params![qso, serde_json::to_string(&f).unwrap_or_default(), Value::Object(sync).to_string()],
            )?;
            t.execute(
                "DELETE FROM log_uploads WHERE qso = ?1 AND service = ?2 AND kind = 'send'",
                params![qso, service],
            )?;
            t.commit()?;
            Ok(true)
        })();
        match Self::report("marking a QSO sent", r) {
            Some(true) => Ok(()),
            Some(false) => Err("no such QSO".into()),
            None => Err("couldn't mark it".into()),
        }
    }

    /// A changed QSO's mark cleared (the operator has seen to it there).
    pub fn log_clear_changed(&self, qso: i64, service: &str) {
        let c = self.c.lock();
        let r = c.execute(
            &format!("UPDATE qso_log SET sync = json_remove(sync, '$.{service}.changed') WHERE id = ?1"),
            [qso],
        );
        Self::report("clearing a changed mark", r);
    }

    /// The QSOs of a logbook not sent to a service, nor queued, nor marked uploaded in their own fields (by the
    /// program an import came from): queued to go now. How many.
    pub fn log_queue_unsent(&self, book: i64, service: &str) -> Result<usize, String> {
        let (st, _) = status_fields(service).ok_or("no such service")?;
        let c = self.c.lock();
        c.execute(
            &format!(
                "INSERT OR IGNORE INTO log_uploads (book, qso, service, kind, data, due_ms, created_ms)
                 SELECT book, id, ?2, 'send', '{{}}', ?3, ?3 FROM qso_log
                 WHERE book = ?1 AND json_extract(sync, '$.{service}') IS NULL AND COALESCE(json_extract(fields, '$.{st}'), '') != 'Y'"
            ),
            params![book, service, now_ms()],
        )
        .map_err(|e| e.to_string())
    }

    /// Every logbook's services switched on that are stopped or have given up on QSOs.
    pub fn log_upload_problems(&self) -> Vec<Problem> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(
                "SELECT book, service, held, failed FROM (
                   SELECT s.book, s.service, COALESCE(a.held, '') AS held,
                     (SELECT COUNT(*) FROM log_uploads u WHERE u.book = s.book AND u.service = s.service AND u.failed = 1) AS failed
                   FROM log_services s LEFT JOIN log_accounts a ON a.id = json_extract(s.config, '$.account')
                   WHERE json_extract(s.config, '$.enabled') = 1)
                 WHERE held != '' OR failed > 0 ORDER BY book, service",
            )?;
            s.query_map([], |r| {
                Ok(Problem { book: r.get(0)?, service: r.get(1)?, held: r.get(2)?, failed: r.get(3)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading upload problems", r).unwrap_or_default()
    }

    pub fn log_counts(&self, book: i64, service: &str) -> Counts {
        let Some((st, _)) = status_fields(service) else { return Counts::default() };
        let c = self.c.lock();
        let r = c.query_row(
            &format!(
                "SELECT
                   (SELECT COUNT(*) FROM qso_log WHERE book = ?1 AND json_extract(sync, '$.{service}') IS NOT NULL),
                   (SELECT COUNT(*) FROM log_uploads WHERE book = ?1 AND service = ?2 AND failed = 0),
                   (SELECT COUNT(*) FROM log_uploads WHERE book = ?1 AND service = ?2 AND failed = 1),
                   (SELECT COUNT(*) FROM qso_log q WHERE book = ?1 AND json_extract(sync, '$.{service}') IS NULL
                      AND COALESCE(json_extract(fields, '$.{st}'), '') != 'Y'
                      AND NOT EXISTS (SELECT 1 FROM log_uploads u WHERE u.qso = q.id AND u.service = ?2)),
                   (SELECT COUNT(*) FROM qso_log WHERE book = ?1 AND json_extract(sync, '$.{service}.changed') = 1)"
            ),
            params![book, service],
            |r| {
                Ok(Counts {
                    sent: r.get(0)?,
                    pending: r.get(1)?,
                    failed: r.get(2)?,
                    unsent: r.get(3)?,
                    changed: r.get(4)?,
                })
            },
        );
        Self::report("counting uploads", r).unwrap_or_default()
    }

    /// Each QSO's uploads as a page shows them: per service, "sent" (and when), "changed" (sent, and changed since,
    /// where it can't go again), "pending", "stopped" (waiting on a service that's stopped: why) or "failed" (why).
    pub(crate) fn uploads_of(c: &Connection, ids: &[i64], syncs: &[Map<String, Value>]) -> Vec<Map<String, Value>> {
        let mut out: Vec<Map<String, Value>> = syncs
            .iter()
            .map(|s| {
                s.iter()
                    .filter_map(|(k, v)| {
                        let changed = v.get("changed").and_then(Value::as_bool).unwrap_or(false);
                        Some((
                            k.clone(),
                            json!({ "state": if changed { "changed" } else { "sent" }, "at": v.get("at")? }),
                        ))
                    })
                    .collect()
            })
            .collect();
        if ids.is_empty() {
            return out;
        }
        let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let r = (|| {
            let mut s = c.prepare(&format!(
                "SELECT u.qso, u.service, u.failed, u.error, COALESCE(a.held, '') FROM log_uploads u
                 LEFT JOIN log_services s ON s.book = u.book AND s.service = u.service
                 LEFT JOIN log_accounts a ON a.id = json_extract(s.config, '$.account') WHERE u.kind = 'send' AND u.qso IN ({list})"
            ))?;
            s.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })();
        for (q, service, failed, error, held) in Self::report("reading uploads", r).unwrap_or_default() {
            if let Some(i) = ids.iter().position(|&x| x == q) {
                let was = out[i].get(&service).cloned();
                let (state, error) = if failed {
                    ("failed", error)
                } else if !held.is_empty() {
                    ("stopped", held)
                } else {
                    ("pending", error)
                };
                let mut v = json!({ "state": state, "error": error });
                if let Some(at) = was.as_ref().and_then(|w| w.get("at")) {
                    v["at"] = at.clone();
                }
                out[i].insert(service, v);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logbook::Logbook;

    fn f(p: &[(&str, &str)]) -> Fields {
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn qso(call: &str) -> Fields {
        f(&[
            ("CALL", call),
            ("QSO_DATE", "20261211"),
            ("TIME_ON", "120000"),
            ("BAND", "20m"),
            ("MODE", "CW"),
            ("FREQ", "14.025"),
        ])
    }

    fn setup() -> (Db, i64) {
        let d = Db::memory();
        let b = d
            .logbook_create(&Logbook { name: "Main".into(), station_call: "M9PSY".into(), ..Default::default() })
            .unwrap();
        (d, b)
    }

    fn on(d: &Db, b: i64, service: &str, delay: i64) -> i64 {
        let acc = d.log_account_create(service, "M9PSY", "", &Map::new()).unwrap();
        let mut m = Map::new();
        m.insert("enabled".into(), json!(true));
        m.insert("delay_s".into(), json!(delay));
        m.insert("account".into(), json!(acc));
        d.log_service_save(b, service, &m).unwrap();
        acc
    }

    fn job(d: &Db, service: &str) -> Job {
        // (a few seconds ahead: edits in the same millisecond each move a QSO's revision, and its send, on by one)
        d.log_jobs_due(now_ms() + 5_000, 100).into_iter().find(|j| j.service == service).expect("a job")
    }

    #[test]
    fn logged_qsos_queued_only_for_services_switched_on_and_after_their_delay() {
        let (d, b) = setup();
        d.qso_add(b, &qso("G4ABC")).unwrap();
        assert!(d.log_jobs_due(i64::MAX, 100).is_empty(), "nothing set up: nothing queued");
        let qrz = on(&d, b, "qrz", 0);
        on(&d, b, "lotw", 300);
        let mut m = Map::new();
        m.insert("enabled".into(), json!(false));
        d.log_service_save(b, "eqsl", &m).unwrap();
        let r = d.qso_add(b, &qso("G4XYZ")).unwrap();
        let due = d.log_jobs_due(now_ms() + 1, 100);
        assert_eq!(due.iter().map(|j| (j.service.as_str(), j.qso)).collect::<Vec<_>>(), [("qrz", Some(r.id))]);
        assert_eq!(due[0].fields.get("CALL").map(String::as_str), Some("G4XYZ"));
        assert_eq!(d.log_jobs_due(now_ms() + 301_000, 100).len(), 2, "LoTW's after its delay");
        // a session that has switched QRZ.com off for its QSOs
        let quiet = d.qso_add_from(b, &qso("G4QQQ"), &["qrz".to_string()]).unwrap();
        assert!(d.log_jobs_due(i64::MAX, 100).iter().all(|j| !(j.qso == Some(quiet.id) && j.service == "qrz")));
        assert!(d.log_jobs_due(i64::MAX, 100).iter().any(|j| j.qso == Some(quiet.id) && j.service == "lotw"));
        // a stopped service: nothing of it due
        d.log_account_status(qrz, Some("its key was refused"), None, None);
        assert!(d.log_jobs_due(now_ms() + 1, 100).is_empty());
        // shown to every page: in the problems, and on the QSO waiting
        assert_eq!(
            d.log_upload_problems(),
            [Problem { book: b, service: "qrz".into(), held: "its key was refused".into(), failed: 0 }]
        );
        let up = d.qso(r.id).unwrap().up;
        assert_eq!(up.get("qrz").and_then(|v| v.get("state")).and_then(Value::as_str), Some("stopped"));
        assert_eq!(up.get("qrz").and_then(|v| v.get("error")).and_then(Value::as_str), Some("its key was refused"));
        d.log_retry(b, "qrz", None);
        assert_eq!(d.log_jobs_due(now_ms() + 1, 100).len(), 1);
    }

    #[test]
    fn a_send_done_is_kept_with_the_qso_without_a_new_revision_and_a_page_cant_overwrite_it() {
        let (d, b) = setup();
        on(&d, b, "qrz", 0);
        let r = d.qso_add(b, &qso("G4ABC")).unwrap();
        let j = job(&d, "qrz");
        let mut e = Map::new();
        e.insert("logid".into(), json!("123"));
        d.log_job_done(&j, &j.fields, e);
        let after = d.qso(r.id).unwrap();
        assert_eq!(after.updated_ms, r.updated_ms, "no new revision: a page editing it isn't refused");
        assert_eq!(after.fields.get("QRZCOM_QSO_UPLOAD_STATUS").map(String::as_str), Some("Y"));
        assert!(after.fields.contains_key("QRZCOM_QSO_UPLOAD_DATE"));
        assert!(d.log_jobs_due(i64::MAX, 100).is_empty());
        // the page's edit, from its copy without the upload fields: they're kept; the QSO goes again, marked changed
        let mut edit = r.fields.clone();
        edit.insert("NAME".into(), "Bob".into());
        let saved = d.qso_update(r.id, None, &edit, Some(r.updated_ms)).unwrap();
        assert_eq!(saved.fields.get("QRZCOM_QSO_UPLOAD_STATUS").map(String::as_str), Some("M"));
        let again = job(&d, "qrz");
        assert_eq!(again.sent.get("logid").and_then(Value::as_str), Some("123"), "it knows its id there: replaced");
        assert_eq!(again.fields.get("NAME").map(String::as_str), Some("Bob"));
        // an edit while it's being sent: that send done doesn't drop the newer one
        let mut edit2 = saved.fields.clone();
        edit2.insert("NAME".into(), "Robert".into());
        d.qso_update(r.id, None, &edit2, Some(saved.updated_ms)).unwrap();
        d.log_job_done(&again, &again.fields, Map::new());
        let last = job(&d, "qrz");
        assert_eq!(last.fields.get("NAME").map(String::as_str), Some("Robert"));
        assert_eq!(d.qso(r.id).unwrap().fields.get("QRZCOM_QSO_UPLOAD_STATUS").map(String::as_str), Some("M"));
        // an edit that changes nothing but the uploader's fields: nothing queued
        d.log_job_done(&last, &last.fields, Map::new());
        let cur = d.qso(r.id).unwrap();
        let mut same = cur.fields.clone();
        same.insert("QRZCOM_QSO_UPLOAD_STATUS".into(), "N".into());
        let kept = d.qso_update(r.id, None, &same, None).unwrap();
        assert_eq!(kept.fields.get("QRZCOM_QSO_UPLOAD_STATUS").map(String::as_str), Some("Y"));
        assert!(d.log_jobs_due(i64::MAX, 100).is_empty());
    }

    #[test]
    fn an_edit_lotw_knows_a_qso_by_sends_it_again_and_deletes_reach_only_those_that_can() {
        let (d, b) = setup();
        on(&d, b, "lotw", 0);
        on(&d, b, "clublog", 0);
        let r = d.qso_add(b, &qso("G4ABC")).unwrap();
        for s in ["lotw", "clublog"] {
            let j = job(&d, s);
            d.log_job_done(&j, &j.fields, Map::new());
        }
        // a name: LoTW doesn't care; a call corrected: it does
        let mut e = r.fields.clone();
        e.insert("NAME".into(), "Bob".into());
        let r2 = d.qso_update(r.id, None, &e, None).unwrap();
        assert_eq!(d.log_counts(b, "lotw").changed, 0);
        let mut e = r2.fields.clone();
        e.insert("CALL".into(), "G4ABD".into());
        let r3 = d.qso_update(r.id, None, &e, None).unwrap();
        // (as the reference: its sent mark back to N, and it goes again, as a new QSO there)
        assert_eq!(r3.fields.get("LOTW_QSL_SENT").map(String::as_str), Some("N"));
        assert!(!r3.fields.contains_key("LOTW_QSLSDATE"));
        assert_eq!((d.log_counts(b, "lotw").changed, d.log_counts(b, "lotw").pending), (0, 1));
        assert_eq!(d.log_counts(b, "clublog").pending, 1);
        // deleted: Club Log's copy deleted too (found by what it was sent as); the send still waiting goes
        d.qso_delete(r.id).unwrap();
        let due = d.log_jobs_due(i64::MAX, 100);
        assert_eq!(due.len(), 1);
        assert_eq!((due[0].service.as_str(), due[0].kind.as_str(), due[0].qso), ("clublog", "delete", None));
        assert_eq!(due[0].data.get("call").and_then(Value::as_str), Some("G4ABD"));
        assert_eq!(due[0].data.pointer("/sent/key").and_then(Value::as_str), Some("G4ABC|202612111200|20M|CW"));
    }

    #[test]
    fn what_lotw_and_eqsl_know_a_qso_by() {
        let f = |kv: &[(&str, &str)]| -> Fields { kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        let base = f(&[
            ("CALL", "G4ABC"),
            ("BAND", "20m"),
            ("MODE", "FT8"),
            ("FREQ", "14.074"),
            ("QSO_DATE", "20261216"),
            ("TIME_ON", "1200"),
            ("GRIDSQUARE", "IO86"),
        ]);
        let with = |k: &str, v: &str| {
            let mut x = base.clone();
            x.insert(k.into(), v.into());
            x
        };
        assert!(!requires_qsl_reupload(&base, &base));
        assert!(!requires_qsl_reupload(&base, &with("NAME", "Bob")));
        assert!(!requires_qsl_reupload(&base, &with("CALL", " g4abc ")), "case and spaces");
        assert!(!requires_qsl_reupload(&base, &with("FREQ", "14.0740000")), "the same Hz");
        assert!(!requires_qsl_reupload(&base, &with("TIME_ON", "120000")), "the same second");
        assert!(!requires_qsl_reupload(&with("VUCC_GRIDS", "IO86,IO87"), &with("VUCC_GRIDS", "IO86, IO87")));
        for (k, v) in [
            ("CALL", "G4ABD"),
            ("BAND", "40m"),
            ("MODE", "FT4"),
            ("SUBMODE", "X"),
            ("FREQ", "14.075"),
            ("DXCC", "223"),
            ("SAT_NAME", "AO-7"),
            ("PROP_MODE", "SAT"),
            ("BAND_RX", "2m"),
            ("FREQ_RX", "1"),
            ("GRIDSQUARE", "IO85"),
            ("TIME_ON", "1201"),
            ("QSO_DATE", "20261217"),
        ] {
            assert!(requires_qsl_reupload(&base, &with(k, v)), "{k}");
        }
    }

    #[test]
    fn accounts_are_shared_by_logbooks_and_deleting_one_switches_its_logbooks_off() {
        let (d, b) = setup();
        let b2 = d
            .logbook_create(&Logbook { name: "Contest".into(), station_call: "M9PSY".into(), ..Default::default() })
            .unwrap();
        let acc = on(&d, b, "qrz", 0);
        let mut m = Map::new();
        m.insert("enabled".into(), json!(true));
        m.insert("account".into(), json!(acc));
        m.insert("delay_s".into(), json!(0));
        d.log_service_save(b2, "qrz", &m).unwrap();
        assert_eq!(d.log_account_books(acc), [b, b2]);
        let mut k = Map::new();
        k.insert("api_key".into(), json!("K"));
        d.log_account_update(acc, "m9psy", "home", &k).unwrap();
        let s = d.log_service(b2, "qrz").unwrap();
        assert_eq!(
            (s.text("api_key"), s.callsign(), s.account.as_ref().map(|a| a.label.as_str())),
            ("K".into(), "M9PSY".into(), Some("home"))
        );
        // a stop is the account's: every logbook using it waits
        d.qso_add(b, &qso("G4AAA")).unwrap();
        d.qso_add(b2, &qso("G4BBB")).unwrap();
        assert_eq!(d.log_jobs_due(now_ms() + 1, 100).len(), 2);
        d.log_account_status(acc, Some("refused"), None, None);
        assert!(d.log_jobs_due(now_ms() + 1, 100).is_empty());
        assert_eq!(d.log_upload_problems().len(), 2);
        assert_eq!(d.log_retry(b2, "qrz", None), 0);
        assert_eq!(d.log_jobs_due(now_ms() + 1, 100).len(), 2, "started again: for both");
        assert_eq!(d.log_account_delete(acc).unwrap(), 2);
        assert!(!d.log_service(b, "qrz").unwrap().enabled());
        assert!(d.log_service(b, "qrz").unwrap().account.is_none());
        assert!(d.log_jobs_due(i64::MAX, 100).is_empty());
    }

    #[test]
    fn credentials_kept_with_a_logbook_before_accounts_become_one() {
        let (d, b) = setup();
        {
            let c = d.c.lock();
            c.execute("INSERT INTO log_services (book, service, config, held) VALUES (?1, 'qrz', '{\"enabled\":true,\"delay_s\":60,\"api_key\":\"SECRET\"}', 'stopped')", [b]).unwrap();
            migrate_accounts(&c).unwrap();
            migrate_accounts(&c).unwrap();
        }
        let s = d.log_service(b, "qrz").unwrap();
        assert!(s.enabled());
        assert!(!s.config.contains_key("api_key"), "the key is the account's now");
        assert_eq!((s.text("api_key"), s.callsign(), s.held()), ("SECRET".into(), "M9PSY".into(), "stopped"));
        assert_eq!(d.log_accounts().len(), 1, "made once");
    }

    #[test]
    fn failures_back_off_then_wait_for_a_retry_and_unsent_qsos_can_be_queued() {
        let (d, b) = setup();
        let imported = d
            .qso_import(
                b,
                &[qso("G4AAA"), {
                    let mut q = qso("G4BBB");
                    q.insert("EQSL_QSL_SENT".into(), "Y".into());
                    q
                }],
            )
            .unwrap();
        assert_eq!(imported.added, 2);
        on(&d, b, "eqsl", 0);
        assert!(d.log_jobs_due(i64::MAX, 100).is_empty(), "imports aren't sent by themselves");
        assert_eq!(d.log_counts(b, "eqsl").unsent, 1, "the one its program uploaded isn't counted");
        assert_eq!(d.log_queue_unsent(b, "eqsl").unwrap(), 1);
        assert_eq!(d.log_queue_unsent(b, "eqsl").unwrap(), 0, "queued once");
        let j = job(&d, "eqsl");
        d.log_job_failed(&j, "eQSL.cc is down", false, now_ms() + backoff_ms(1));
        assert!(d.log_jobs_due(now_ms() + 1, 100).is_empty());
        assert_eq!(d.log_jobs_due(now_ms() + 61_000, 100).len(), 1);
        let j = d.log_jobs_due(now_ms() + 61_000, 100).remove(0);
        d.log_job_failed(&j, "Bad Callsign", true, 0);
        assert!(d.log_jobs_due(i64::MAX, 100).is_empty());
        let failed = d.log_failed(b, "eqsl");
        assert_eq!((failed.len(), failed[0].call.as_str(), failed[0].error.as_str()), (1, "G4AAA", "Bad Callsign"));
        assert_eq!(d.log_retry(b, "eqsl", Some(failed[0].id)), 1);
        assert_eq!(d.log_jobs_due(now_ms() + 1, 100).len(), 1);
        // marked sent by hand: its sending dropped
        d.log_mark_sent(failed[0].qso.unwrap(), "eqsl").unwrap();
        assert!(d.log_jobs_due(i64::MAX, 100).is_empty());
        assert_eq!(d.log_counts(b, "eqsl").sent, 1);
        assert_eq!(backoff_ms(1), 60_000);
        assert_eq!(backoff_ms(99), 3_600_000);
    }
}
