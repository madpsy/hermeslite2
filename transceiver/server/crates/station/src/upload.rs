//! A logbook's QSOs uploaded to the services it is set to send them to: QRZ.com's logbook, Club Log, eQSL and LoTW,
//! and the operator's other loggers (Cloudlog, Wavelog, HRDLog.net, N1MM+'s contact broadcast, N3FJP, DXKeeper, and
//! plain ADIF over UDP or TCP).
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
//! QSO deleted here is deleted there too (QRZ.com, Club Log), unless the logbook's settings say not to. What each
//! service has had of a QSO is kept (`sync`: a hash of what was sent; for LoTW and eQSL, every version of it they
//! have), so an edit put back, or a deleted QSO restored, never sends a service what it has already. QSOs
//! imported from a file aren't sent by themselves (they've likely been uploaded by the program they came from): a
//! service's "upload what hasn't been" sends them.
//!
//! Some loggers never answer (`one_way`): a QSO that may have reached one is never sent again by itself, since that
//! could log it twice. So each is marked (`unsure`, in `data`) before its first byte goes, and the mark comes off
//! only when it's known how that went: what was going when the server stopped is given up, for the operator to look.

use crate::adif::Fields;
use crate::db::{Db, now_ms};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

pub const SERVICES: &[&str] =
    &["qrz", "clublog", "eqsl", "lotw", "cloudlog", "wavelog", "hrdlog", "n1mm", "n3fjp", "dxkeeper", "adif"];

/// The loggers that take a QSO and never say whether they logged it.
pub fn one_way(service: &str) -> bool {
    matches!(service, "n1mm" | "n3fjp" | "dxkeeper" | "adif")
}

/// What a QSO says that was on its way to such a logger when the server stopped.
const CUT_SHORT: &str =
    "the server stopped as it was being sent, so it may be there already: look before sending it again";

/// A service's ADIF fields for a QSO's upload: its status ("Y" sent, "M" changed since) and the date it was sent
/// (None: ADIF has none for it, and `sync` alone says).
pub fn status_fields(service: &str) -> Option<(&'static str, &'static str)> {
    Some(match service {
        "qrz" => ("QRZCOM_QSO_UPLOAD_STATUS", "QRZCOM_QSO_UPLOAD_DATE"),
        "clublog" => ("CLUBLOG_QSO_UPLOAD_STATUS", "CLUBLOG_QSO_UPLOAD_DATE"),
        "eqsl" => ("EQSL_QSL_SENT", "EQSL_QSLSDATE"),
        "lotw" => ("LOTW_QSL_SENT", "LOTW_QSLSDATE"),
        "hrdlog" => ("HRDLOG_QSO_UPLOAD_STATUS", "HRDLOG_QSO_UPLOAD_DATE"),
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
/// longer, so a run of QSOs goes in one signing; a logger on the operator's own network's shorter, being watched.
pub fn default_delay_s(service: &str) -> i64 {
    match service {
        "lotw" => 300,
        s if one_way(s) => 10,
        _ => 60,
    }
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
        "cloudlog" | "wavelog" => &["url", "station_id", "api_key"],
        "hrdlog" => &["code"],
        "n1mm" | "n3fjp" | "dxkeeper" => &["host", "port"],
        "adif" => &["host", "port", "proto"],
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
    /// It may have arrived (`one_way`): sent again only when the operator says so for it alone.
    pub unsure: bool,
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

/// A QSO not sent to a service: not by us, nor (by its own fields, where ADIF has them) by the program an import
/// came from.
fn not_sent_sql(service: &str) -> String {
    let ours = format!("json_extract(sync, '$.{service}') IS NULL");
    match status_fields(service) {
        Some((st, _)) => format!("{ours} AND COALESCE(json_extract(fields, '$.{st}'), '') != 'Y'"),
        None => ours,
    }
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
    let mut s = c.prepare_cached(&services_sql("s.book = ?1"))?;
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

/// The services that keep a QSO as it was sent, and take an edited one as another QSO.
pub(crate) const QSL: [&str; 2] = ["lotw", "eqsl"];
/// `sync`'s own key (no service's): the versions of the QSO that LoTW and eQSL have besides the one its entry says.
const HAD: &str = "_had";

/// A short hash that stays the same from one version of the program to the next (FNV-1a).
pub(crate) fn hash(parts: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.as_ref().bytes().chain([0]) {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// A QSO's fields but the uploader's own, as a hash: what QRZ.com and Club Log are sent.
fn content_hash(f: &Fields) -> String {
    hash(f.iter().filter(|(k, _)| !owned(k)).flat_map(|(k, v)| [k, v]))
}

/// What LoTW and eQSL know a QSO by, as the reference decides (call, band, mode and submode, frequency to the Hz,
/// DXCC entity, satellite and its mode, propagation, the receive band and frequency, locator, VUCC squares, start
/// time), each in capitals, trimmed: as a hash.
pub fn qsl_id(f: &Fields) -> String {
    let g = |k: &str| f.get(k).map(|v| v.trim().to_ascii_uppercase()).unwrap_or_default();
    let hz = |k: &str| crate::cabrillo::freq_hz(&g(k)).unwrap_or(0).to_string();
    // (to the second, a time without seconds at :00)
    let t = g("TIME_ON");
    let start = format!("{}{}", g("QSO_DATE"), if t.len() == 4 { format!("{t}00") } else { t });
    let squares = g("VUCC_GRIDS").split_whitespace().collect::<String>();
    let mut v: Vec<String> =
        ["CALL", "BAND", "MODE", "SUBMODE", "SAT_NAME", "SAT_MODE", "PROP_MODE", "BAND_RX", "GRIDSQUARE"].map(g).into();
    v.extend([hz("FREQ"), hz("FREQ_RX"), format!("{:?}", crate::cabrillo::leading_int(&g("DXCC"))), squares, start]);
    hash(v)
}

/// Whether an edit changed what LoTW and eQSL know a QSO by, so it must go to them again.
pub fn requires_qsl_reupload(old: &Fields, new: &Fields) -> bool {
    qsl_id(old) != qsl_id(new)
}

/// What an edit or a delete means for a service that has the QSO.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    /// Sent again in place of what it has (QRZ.com, Club Log).
    Replace,
    /// Sent again, as another QSO there (LoTW, eQSL).
    Again,
    /// It keeps what it has, which is different now: for the operator to see to.
    Changed,
    /// It has exactly this already: what was waiting to go is dropped.
    Has,
    /// Deleted there too.
    Delete,
}

/// The QSO's sends to a service that are waiting (or given up) dropped.
fn drop_send(c: &Connection, qso: i64, service: &str) -> rusqlite::Result<bool> {
    Ok(c.execute("DELETE FROM log_uploads WHERE qso = ?1 AND service = ?2 AND kind = 'send'", params![qso, service])?
        > 0)
}

/// The status of a QSO sent, and changed on its way: ADIF has no "M" for LoTW and eQSL, whose new QSO it is.
fn waits(service: &str) -> &'static str {
    if QSL.contains(&service) { "N" } else { "M" }
}

/// The services a QSO is waiting to go to (or was given up on). One that may have it already (`unsure`) with a "?":
/// `on_wait` puts it back so, not to be sent.
pub(crate) fn waiting(c: &Connection, qso: i64) -> rusqlite::Result<Vec<String>> {
    let mut s = c.prepare_cached(
        "SELECT service || CASE WHEN json_extract(data, '$.unsure') IS NULL THEN '' ELSE '?' END FROM log_uploads
         WHERE qso = ?1 AND kind = 'send' ORDER BY service",
    )?;
    s.query_map([qso], |r| r.get(0))?.collect()
}

fn is_waiting(c: &Connection, qso: i64, service: &str) -> rusqlite::Result<bool> {
    c.prepare_cached("SELECT 1 FROM log_uploads WHERE qso = ?1 AND service = ?2 AND kind = 'send'")?
        .exists(params![qso, service])
}

/// Whether a service takes a QSO once and for all: what's changed since can't go again (the other loggers).
fn once(service: &str) -> bool {
    !follows_changes(service) && !QSL.contains(&service)
}

const MAYBE: &str = "it may be there already: look before sending it again";

/// A QSO that may have reached a logger that never answers, noted so: only the operator sends it again.
fn queue_unsure(c: &Connection, service: &str, qso: i64, now: i64) -> rusqlite::Result<()> {
    c.prepare_cached(
        "INSERT INTO log_uploads (book, qso, service, kind, data, due_ms, created_ms, failed, error)
         SELECT book, id, ?2, 'send', '{\"unsure\":1}', ?3, ?3, 1, ?4 FROM qso_log WHERE id = ?1
         ON CONFLICT (qso, service) WHERE kind = 'send' DO UPDATE SET data = excluded.data, failed = 1, error = excluded.error, rev = rev + 1",
    )?
    .execute(params![qso, service, now, MAYBE])?;
    Ok(())
}

/// A send queued, or one waiting made to go as the QSO is now.
fn queue_send(c: &Connection, s: &Service, qso: i64, now: i64) -> rusqlite::Result<()> {
    c.prepare_cached(
        "INSERT INTO log_uploads (book, qso, service, kind, data, due_ms, created_ms) VALUES (?1, ?2, ?3, 'send', '{}', ?4, ?5)
         ON CONFLICT (qso, service) WHERE kind = 'send' DO UPDATE SET book = excluded.book, due_ms = excluded.due_ms, tries = 0, failed = 0, error = '', rev = rev + 1",
    )?
    .execute(params![s.book, qso, s.service, now + s.delay_ms(), now])?;
    Ok(())
}

/// A send that's waiting: queued again as the QSO is now (one being sent this moment then goes once more).
fn bump_send(c: &Connection, qso: i64, service: &str) -> rusqlite::Result<()> {
    c.prepare_cached("UPDATE log_uploads SET rev = rev + 1 WHERE qso = ?1 AND service = ?2 AND kind = 'send'")?
        .execute(params![qso, service])?;
    Ok(())
}

/// The versions of a QSO LoTW or eQSL has besides its entry's: each {id, entry, date}.
fn had(sync: &Map<String, Value>, service: &str) -> Vec<Value> {
    sync.get(HAD).and_then(|h| h.get(service)).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn set_had(sync: &mut Map<String, Value>, service: &str, v: Vec<Value>) {
    let mut h = sync.get(HAD).and_then(Value::as_object).cloned().unwrap_or_default();
    if v.is_empty() {
        h.remove(service);
    } else {
        h.insert(service.into(), Value::Array(v));
    }
    if h.is_empty() {
        sync.remove(HAD);
    } else {
        sync.insert(HAD.into(), Value::Object(h));
    }
}

fn is_y(f: &Fields, k: &str) -> bool {
    f.get(k).is_some_and(|v| v.trim().eq_ignore_ascii_case("Y"))
}

/// A QSO now as LoTW or eQSL has it already (`id`: `qsl_id`; `versions`: those they have besides its entry's): that
/// is its entry again, with its date, and nothing goes. None: they haven't it so.
fn has_already(
    c: &Connection,
    service: &str,
    qso: i64,
    id: &str,
    f: &mut Fields,
    sync: &mut Map<String, Value>,
    versions: &mut Vec<Value>,
) -> rusqlite::Result<Option<Effect>> {
    let Some((st, d)) = status_fields(service) else { return Ok(None) };
    let Some(i) = versions.iter().position(|v| v["id"].as_str() == Some(id)) else { return Ok(None) };
    let v = versions.remove(i);
    drop_send(c, qso, service)?;
    f.insert(st.into(), "Y".into());
    match v["date"].as_str() {
        Some(x) => f.insert(d.into(), x.into()),
        None => f.remove(d),
    };
    // (another version went meanwhile: it's still there, for the operator to see to)
    let others = !versions.is_empty();
    match v["entry"].as_object() {
        Some(e) => {
            let mut e = e.clone();
            // (a mark from before versions were kept says nothing of which it has: it stays)
            if e.contains_key("id") {
                e.remove("changed");
            }
            if others {
                e.insert("changed".into(), Value::Bool(true));
            }
            sync.insert(service.into(), Value::Object(e));
        }
        None => drop(sync.remove(service)),
    }
    Ok(Some(if others { Effect::Changed } else { Effect::Has }))
}

/// A QSO edited (`f`: its new fields, the uploader's own taken from `old` already): queued again for the services
/// it was sent to that replace one; for LoTW and eQSL, which can't, sent again as a new QSO when what they know it
/// by changed (its sent mark back to N, as the reference does), else marked changed. One put back as a service has
/// it already isn't sent (a send waiting is dropped). Its upload fields and `sync` as they are to be kept.
/// `services`: its logbook's (`services_in`). `by_operator`: an edit (not what a service's confirmation put on it,
/// which never sends it again).
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_update(
    c: &Connection,
    services: &[Service],
    qso: i64,
    old: &Fields,
    f: &mut Fields,
    sync: &mut Map<String, Value>,
    now: i64,
    by_operator: bool,
) -> rusqlite::Result<Vec<(String, Effect)>> {
    let mut out = Vec::new();
    let same = old.iter().filter(|(k, _)| !owned(k)).eq(f.iter().filter(|(k, _)| !owned(k)));
    if same {
        return Ok(out);
    }
    let on = |service: &str| services.iter().find(|s| s.service == service && s.enabled());
    let (was_id, id) = (qsl_id(old), qsl_id(f));
    let reupload = by_operator && was_id != id;
    let mut settled: Vec<&str> = Vec::new();
    for service in QSL {
        let Some((st, d)) = status_fields(service) else { continue };
        if !reupload {
            continue;
        }
        // (every version it has: its entry's, or the one its fields say was sent, by the program it came from)
        let mut versions = had(sync, service);
        let entry = sync.get(service).cloned();
        let delivered = entry.is_some() || is_y(f, st);
        if delivered {
            let id = entry.as_ref().and_then(|e| e.get("id")).and_then(Value::as_str).unwrap_or(&was_id).to_string();
            versions.retain(|v| v.get("id").and_then(Value::as_str) != Some(&id));
            versions.push(json!({ "id": id, "entry": entry, "date": f.get(d) }));
        }
        if let Some(x) = has_already(c, service, qso, &id, f, sync, &mut versions)? {
            out.push((service.into(), x));
        } else if delivered {
            sync.remove(service);
            // (another QSO of the log is that one there: a copy of this, put right first)
            if has_as_another(c, service, &id, qso, f.get("CALL").map_or("", String::as_str))? {
                drop_send(c, qso, service)?;
                f.insert(st.into(), "Y".into());
                out.push((service.into(), Effect::Has));
                set_had(sync, service, versions);
                settled.push(service);
                continue;
            }
            f.insert(st.into(), "N".into());
            f.remove(d);
            if let Some(s) = on(service) {
                queue_send(c, s, qso, now)?;
                out.push((service.into(), Effect::Again));
            }
        } else {
            bump_send(c, qso, service)?;
        }
        set_had(sync, service, versions);
        settled.push(service);
    }
    for service in SERVICES {
        if settled.contains(service) {
            continue;
        }
        let Some(entry) = sync.get_mut(*service).and_then(Value::as_object_mut) else {
            if follows_changes(service) {
                bump_send(c, qso, service)?;
            }
            continue;
        };
        if follows_changes(service) {
            let Some((st, _)) = status_fields(service) else { continue };
            // (one sent before its hash was kept, and not changed since: what it was)
            if entry.get("hash").is_none() && is_y(f, st) {
                entry.insert("hash".into(), json!(content_hash(old)));
            }
            if entry.get("hash").and_then(Value::as_str) == Some(&content_hash(f)) {
                drop_send(c, qso, service)?;
                f.insert(st.into(), "Y".into());
                out.push((service.to_string(), Effect::Has));
            } else if let Some(s) = on(service) {
                queue_send(c, s, qso, now)?;
                f.insert(st.into(), "M".into());
                out.push((service.to_string(), Effect::Replace));
            }
        } else if entry.get("key").and_then(Value::as_str).is_some_and(|k| k != key(f)) {
            if on(service).is_some() {
                entry.insert("changed".into(), Value::Bool(true));
                out.push((service.to_string(), Effect::Changed));
            }
        } else if once(service) {
            // (put back as it was sent)
            entry.remove("changed");
        }
    }
    Ok(out)
}

/// Whether two services' entries are one record there (two QSOs here can claim one: copies of it, imported twice).
pub(crate) fn same_record(service: &str, a: &Value, b: &Value) -> bool {
    let g = |v: &Value, k: &str| {
        let s = v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_ascii_uppercase();
        if k == "time_on" { s.get(..4).unwrap_or(&s).to_string() } else { s }
    };
    let all = |ks: &[&str]| !g(a, ks[0]).is_empty() && ks.iter().all(|k| g(a, k) == g(b, k));
    match service {
        "qrz" => all(&["logid"]),
        "clublog" => all(&["call", "qso_date", "time_on", "band", "station_call"]),
        _ => all(&["id"]) || all(&["key"]),
    }
}

/// Whether another QSO in the log has the same record at a service (so it isn't deleted there with this one).
pub(crate) fn shared(c: &Connection, service: &str, entry: &Value, qso: i64, call: &str) -> rusqlite::Result<bool> {
    let mut s = c.prepare_cached("SELECT sync FROM qso_log WHERE call = ?1 AND id != ?2")?;
    let rows = s.query_map(params![call, qso], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.iter().any(|j| {
        let m: Map<String, Value> = serde_json::from_str(j).unwrap_or_default();
        m.get(service).is_some_and(|e| same_record(service, e, entry))
    }))
}

/// Whether LoTW or eQSL has a QSO (`id`: `qsl_id`) as another of the log's, or one deleted from it, now or before.
fn has_as_another(c: &Connection, service: &str, id: &str, qso: i64, call: &str) -> rusqlite::Result<bool> {
    let mut s = c.prepare_cached(
        "SELECT sync FROM qso_log WHERE call = ?1 AND id != ?2 UNION ALL SELECT sync FROM qso_trash WHERE call = ?1 AND id != ?2",
    )?;
    let rows = s
        .query_map(params![call.trim().to_ascii_uppercase(), qso], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.iter().any(|j| {
        let m: Map<String, Value> = serde_json::from_str(j).unwrap_or_default();
        let is = |v: &Value| v["id"].as_str() == Some(id);
        m.get(service).is_some_and(is) || had(&m, service).iter().any(is)
    }))
}

/// LoTW or eQSL has taken a QSO: any other of the log's that is that one there (a copy) isn't sent as well.
fn copies_have_it(
    c: &Connection,
    service: &str,
    id: &str,
    qso: i64,
    call: &str,
    day: &str,
    entry: Map<String, Value>,
) -> rusqlite::Result<()> {
    let Some((st, d)) = status_fields(service) else { return Ok(()) };
    let mut s = c.prepare_cached(
        "SELECT q.id, q.fields, q.sync FROM qso_log q JOIN log_uploads u ON u.qso = q.id AND u.kind = 'send' AND u.service = ?1
         WHERE q.call = ?2 AND q.id != ?3",
    )?;
    let rows = s
        .query_map(params![service, call, qso], |r| Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(i64, String, String)>>>()?;
    for (other, j, sj) in rows {
        let mut f: Fields = serde_json::from_str(&j).unwrap_or_default();
        if qsl_id(&f) != id {
            continue;
        }
        drop_send(c, other, service)?;
        // (sent itself before, as it was then: it has this version now, and that one besides)
        let mut sync: Map<String, Value> = serde_json::from_str(&sj).unwrap_or_default();
        if sync.contains_key(service) || !had(&sync, service).is_empty() {
            put_entry(&mut sync, service, entry.clone(), f.get(d));
        }
        f.insert(st.into(), "Y".into());
        f.insert(d.into(), day.into());
        keep_in(c, "qso_log", other, &f, &sync)?;
    }
    Ok(())
}

/// A QSO deleted (its fields and `sync` as they were): deleted there too, from the services that delete and have
/// it, unless the logbook says not to, after the time an edit waits (it can be restored before then). (Its sends
/// still waiting go with it: the foreign key.)
pub(crate) fn on_delete(
    c: &Connection,
    services: &[Service],
    qso: i64,
    f: &Fields,
    sync: &Map<String, Value>,
    now: i64,
) -> rusqlite::Result<Vec<(String, Effect)>> {
    let mut out = Vec::new();
    for s in services {
        let Some(entry) = sync.get(&s.service).filter(|e| e.is_object()) else { continue };
        let g = |k: &str| f.get(k).cloned().unwrap_or_default();
        if !deletes(s) {
            continue;
        }
        // (at Club Log it may be another QSO's too: waits like any, and as it's due that one is sent instead)
        let others = shared(c, &s.service, entry, qso, &g("CALL"))?;
        if others && s.service != "clublog" {
            continue;
        }
        // (what the service has: as it was sent, which an edit not yet sent again may differ from)
        let data = json!({
            "qso": qso, "sent": entry,
            "call": g("CALL"), "qso_date": g("QSO_DATE"), "time_on": g("TIME_ON"), "band": g("BAND"),
            "station_call": g("STATION_CALLSIGN"),
        });
        c.execute(
            "INSERT INTO log_uploads (book, qso, service, kind, data, due_ms, created_ms) VALUES (?1, NULL, ?2, 'delete', ?3, ?4, ?5)",
            params![s.book, s.service, data.to_string(), now + s.delay_ms(), now],
        )?;
        if !others {
            out.push((s.service.clone(), Effect::Delete));
        }
    }
    Ok(out)
}

/// Whether a QSO deleted from this logbook is deleted at the service.
fn deletes(s: &Service) -> bool {
    s.enabled() && follows_changes(&s.service) && s.flag("delete_remote", true)
}

/// A deleted QSO back in the log (`sync`: what each service has of it now): its deletes still waiting dropped, and
/// sent to those it was waiting to go to (`pending`), or that have deleted it, if the logbook sends to them.
pub(crate) fn on_restore(
    c: &Connection,
    services: &[Service],
    qso: i64,
    pending: &[String],
    now: i64,
) -> rusqlite::Result<()> {
    c.prepare_cached(
        "DELETE FROM log_uploads WHERE kind = 'delete' AND qso IS NULL AND json_extract(data, '$.qso') = ?1",
    )?
    .execute([qso])?;
    let Some((_, mut f, mut sync)) = kept_in(c, "qso_log", qso)? else { return Ok(()) };
    for service in
        pending.iter().filter(|p| !once(p.trim_end_matches('?')) || !sync.contains_key(p.trim_end_matches('?')))
    {
        on_wait(c, services, service, qso, now)?;
    }
    // (what was on its way there as it was deleted may have come to be what they have)
    let was = f.clone();
    settle(c, services, qso, &was, &mut f, &mut sync, now)?;
    keep_in(c, "qso_log", qso, &f, &sync)
}

/// A record at Club Log that was two QSOs' and is one's no more: the other goes again, for what's there may be as the
/// first was.
fn left_to_others(t: &Connection, service: &str, record: &Value, now: i64) -> rusqlite::Result<()> {
    if service != "clublog" || !record.is_object() {
        return Ok(());
    }
    let call = record["call"].as_str().unwrap_or("").to_ascii_uppercase();
    let ids = t
        .prepare_cached("SELECT id FROM qso_log WHERE call = ?1")?
        .query_map([&call], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        let Some((book, _, sync)) = kept_in(t, "qso_log", id)? else { continue };
        if sync.get(service).is_some_and(|e| same_record(service, e, record))
            && let Some(s) = services_in(t, book)?.iter().find(|s| s.service == service && s.enabled())
        {
            queue_send(t, s, id, now)?;
        }
    }
    Ok(())
}

/// A record QRZ.com or Club Log hasn't any more (deleted; or, there, replaced by one of another call, minute or band):
/// any QSO it is of by now (one it was merged into while that was on its way, one deleted that is one with it there)
/// goes again, or will if it's restored.
fn gone_there(t: &Connection, service: &str, record: &Value, now: i64) -> rusqlite::Result<()> {
    if !follows_changes(service) || !record.is_object() {
        return Ok(());
    }
    let s = |k: &str| record[k].as_str().unwrap_or("");
    let call =
        if s("call").is_empty() { s("key").split('|').next().unwrap_or("") } else { s("call") }.to_ascii_uppercase();
    let ids = t
        .prepare_cached("SELECT id FROM qso_log WHERE call = ?1 UNION SELECT id FROM qso_trash WHERE call = ?1")?
        .query_map([&call], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        for table in ["qso_log", "qso_trash"] {
            let its = kept_in(t, table, id)?
                .is_some_and(|(_, _, sync)| sync.get(service).is_some_and(|e| same_record(service, e, record)));
            if its {
                deleted_there(t, id, service, now)?;
            }
        }
    }
    Ok(())
}

/// What a service has of a QSO after sending it (`sent`): its entry, with when, and the hashes an edit is held
/// against.
fn entry_of(mut entry: Map<String, Value>, service: &str, sent: &Fields, now: i64) -> Map<String, Value> {
    entry.insert("at".into(), json!(now));
    entry.insert("key".into(), json!(key(sent)));
    if QSL.contains(&service) {
        entry.insert("id".into(), json!(qsl_id(sent)));
    } else {
        entry.insert("hash".into(), json!(content_hash(sent)));
    }
    entry
}

/// An entry put in a QSO's `sync`: for LoTW and eQSL, the version it takes the place of remembered.
fn put_entry(sync: &mut Map<String, Value>, service: &str, entry: Map<String, Value>, date: Option<&String>) {
    if QSL.contains(&service) {
        let mut versions = had(sync, service);
        if let Some(was) = sync.get(service).filter(|w| w.get("id").is_some() && w.get("id") != entry.get("id")) {
            versions.push(json!({ "id": was.get("id"), "entry": was, "date": date }));
        }
        versions.retain(|v| v.get("id") != entry.get("id"));
        set_had(sync, service, versions);
    }
    sync.insert(service.into(), Value::Object(entry));
}

/// What the services have of a duplicate being merged into a QSO (`f` and `sync`: the kept one's) made the kept one's,
/// where it has nothing of its own there: the services it took over. (LoTW and eQSL then have it: the kept one isn't
/// sent to them. What the duplicate was only waiting to go to, the kept one goes to.)
#[allow(clippy::too_many_arguments)]
pub(crate) fn take_over(
    c: &Connection,
    services: &[Service],
    qso: i64,
    f: &mut Fields,
    sync: &mut Map<String, Value>,
    from: i64,
    df: &Fields,
    dsync: &Map<String, Value>,
    now: i64,
) -> rusqlite::Result<Vec<String>> {
    let mut took = Vec::new();
    let waits = waiting(c, from)?;
    for service in SERVICES {
        let theirs = dsync.get(*service).and_then(Value::as_object);
        let maybe = waits.iter().any(|w| w.strip_suffix('?') == Some(service));
        let Some((st, d)) = status_fields(service) else {
            // (a logger ADIF has no fields for: `sync` alone says)
            if sync.contains_key(*service) {
                continue;
            }
            if let Some(e) = theirs {
                sync.insert(service.to_string(), Value::Object(e.clone()));
                drop_send(c, qso, service)?;
            } else if maybe {
                queue_unsure(c, service, qso, now)?;
            } else if waits.iter().any(|w| w == service) && !is_waiting(c, qso, service)? {
                on_wait(c, services, service, qso, now)?;
            } else {
                continue;
            }
            took.push(service.to_string());
            continue;
        };
        // (every version LoTW and eQSL have of either, so none of them is ever sent again)
        if QSL.contains(service) {
            let mut v = had(sync, service);
            v.extend(had(dsync, service));
            if let Some(e) = theirs.filter(|e| e.contains_key("id") && sync.contains_key(*service)) {
                v.push(json!({ "id": e.get("id"), "entry": e, "date": df.get(d) }));
            }
            let mut seen = std::collections::HashSet::new();
            v.retain(|v| seen.insert(v["id"].to_string()));
            set_had(sync, service, v);
        }
        if sync.contains_key(*service) || is_y(f, st) {
            continue;
        }
        if theirs.is_some() || is_y(df, st) {
            if let Some(e) = theirs {
                let mut e = e.clone();
                if follows_changes(service) && !e.contains_key("hash") && is_y(df, st) {
                    e.insert("hash".into(), json!(content_hash(df)));
                }
                if QSL.contains(service) && !e.contains_key("id") {
                    e.insert("id".into(), json!(qsl_id(df)));
                }
                sync.insert(service.to_string(), Value::Object(e));
            } else if QSL.contains(service) {
                sync.insert(service.to_string(), marked_as(df, d, now));
            }
            drop_send(c, qso, service)?;
            f.insert(st.into(), "Y".into());
            match df.get(d) {
                Some(x) => f.insert(d.into(), x.clone()),
                None => f.remove(d),
            };
            took.push(service.to_string());
        } else if waits.iter().any(|w| w == service) && !is_waiting(c, qso, service)? {
            on_wait(c, services, service, qso, now)?;
            took.push(service.to_string());
        }
    }
    Ok(took)
}

/// A QSO a service has, whatever was waiting to go there: not sent, and marked so.
pub(crate) fn has_it(c: &Connection, qso: i64, f: &mut Fields, service: &str) -> rusqlite::Result<()> {
    drop_send(c, qso, service)?;
    if let Some((st, _)) = status_fields(service) {
        f.insert(st.into(), "Y".into());
    }
    Ok(())
}

/// A QSO queued for a service, if its logbook sends to it. (One that may have it already, "?": noted so, not sent.)
pub(crate) fn on_wait(c: &Connection, services: &[Service], service: &str, qso: i64, now: i64) -> rusqlite::Result<()> {
    if let Some(service) = service.strip_suffix('?') {
        return queue_unsure(c, service, qso, now);
    }
    match services.iter().find(|s| s.service == service && s.enabled()) {
        Some(s) => queue_send(c, s, qso, now),
        None => Ok(()),
    }
}

/// A QSO as it stands held against what the services have of it: sent again to those that replace one and have it
/// otherwise; marked changed for the rest. (`old`: its fields before, for a record kept before its hash was.)
pub(crate) fn settle(
    c: &Connection,
    services: &[Service],
    qso: i64,
    old: &Fields,
    f: &mut Fields,
    sync: &mut Map<String, Value>,
    now: i64,
) -> rusqlite::Result<Vec<(String, Effect)>> {
    let mut out = Vec::new();
    for service in SERVICES {
        let on = services.iter().find(|s| s.service == *service && s.enabled());
        if once(service) {
            let Some(entry) = sync.get_mut(*service).and_then(Value::as_object_mut) else { continue };
            if entry.get("key").and_then(Value::as_str).is_none_or(|k| k == key(f)) {
                entry.remove("changed");
            } else if on.is_some() {
                entry.insert("changed".into(), Value::Bool(true));
                out.push((service.to_string(), Effect::Changed));
            }
            continue;
        }
        let Some((st, d)) = status_fields(service) else { continue };
        if QSL.contains(service) {
            let id = qsl_id(f);
            if !sync.contains_key(*service) && is_y(old, st) && is_y(f, st) && qsl_id(old) != id {
                sync.insert(service.to_string(), marked_as(old, d, now));
            }
            let is = sync.get(*service).and_then(|e| e["id"].as_str()).is_some_and(|x| x == id);
            let mut versions = had(sync, service);
            if !is && versions.iter().any(|v| v["id"].as_str() == Some(&id)) {
                if let Some(e) = sync.get(*service).filter(|e| e["id"].is_string()) {
                    versions
                        .push(json!({ "id": e["id"], "entry": e, "date": status_fields(service).map(|x| f.get(x.1)) }));
                }
                if let Some(x) = has_already(c, service, qso, &id, f, sync, &mut versions)? {
                    out.push((service.to_string(), x));
                }
                set_had(sync, service, versions);
                continue;
            }
        }
        let Some(entry) = sync.get_mut(*service).and_then(Value::as_object_mut) else { continue };
        if follows_changes(service) {
            if !entry.contains_key("hash") && is_y(f, st) {
                entry.insert("hash".into(), json!(content_hash(old)));
            }
            if entry.get("hash").and_then(Value::as_str) == Some(&content_hash(f)) {
                drop_send(c, qso, service)?;
                f.insert(st.into(), "Y".into());
            } else if let Some(s) = on {
                queue_send(c, s, qso, now)?;
                f.insert(st.into(), "M".into());
                out.push((service.to_string(), Effect::Replace));
            }
        } else if match entry.get("id").and_then(Value::as_str) {
            Some(id) => id != qsl_id(f),
            None => entry.get("key").and_then(Value::as_str).is_some_and(|k| k != key(f)),
        } {
            entry.insert("changed".into(), Value::Bool(true));
            out.push((service.to_string(), Effect::Changed));
        } else if entry.contains_key("id") {
            entry.remove("changed");
            // (as they have it again: nothing waits)
            if drop_send(c, qso, service)? {
                f.insert(st.into(), "Y".into());
            }
        }
    }
    Ok(out)
}

/// A merge undone, for a service whose record the kept QSO took over: the record (as it is now) given back to the one it
/// was of, which is sent again if the service has had something else since.
pub(crate) fn give_back(
    c: &Connection,
    services: &[Service],
    service: &str,
    kept: (i64, &mut Fields, &mut Map<String, Value>),
    other: (i64, &mut Fields, &mut Map<String, Value>),
    now: i64,
) -> rusqlite::Result<()> {
    let (id, f, sync) = kept;
    let (oid, of, osync) = other;
    let fields = status_fields(service);
    drop_send(c, id, service)?;
    let date = fields.and_then(|(st, d)| {
        f.remove(st);
        f.remove(d)
    });
    let Some(entry) = sync.remove(service) else { return Ok(()) };
    if QSL.contains(&service) {
        // (it may have been sent as this one is since: they have that too)
        let mut v = had(sync, service);
        v.push(json!({ "id": entry.get("id"), "entry": null, "date": date }));
        set_had(sync, service, v);
    }
    drop_send(c, oid, service)?;
    let mut v = had(osync, service);
    v.retain(|x| x["id"] != entry["id"]);
    set_had(osync, service, v);
    osync.insert(service.into(), entry);
    if let Some((st, d)) = fields {
        of.insert(st.into(), "Y".into());
        if let Some(x) = date {
            of.insert(d.into(), x);
        }
    }
    let was = of.clone();
    let one: Vec<Service> = services.iter().filter(|s| s.service == service).cloned().collect();
    settle(c, &one, oid, &was, of, osync, now)?;
    Ok(())
}

/// A QSO's logbook, fields and what the services have of it.
type Kept = (i64, Fields, Map<String, Value>);

fn kept_in(t: &Connection, table: &str, qso: i64) -> rusqlite::Result<Option<Kept>> {
    t.query_row(&format!("SELECT book, fields, sync FROM {table} WHERE id = ?1"), [qso], |r| {
        Ok((
            r.get(0)?,
            serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or_default(),
            serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
        ))
    })
    .optional()
}

fn keep_in(t: &Connection, table: &str, qso: i64, f: &Fields, sync: &Map<String, Value>) -> rusqlite::Result<()> {
    t.execute(
        &format!("UPDATE {table} SET fields = ?2, sync = ?3 WHERE id = ?1"),
        params![qso, serde_json::to_string(f).unwrap_or_default(), Value::Object(sync.clone()).to_string()],
    )?;
    Ok(())
}

/// The services a deleted QSO would go to if it's restored.
fn trash_pending(t: &Connection, qso: i64, change: impl FnOnce(&mut Vec<String>)) -> rusqlite::Result<()> {
    let j: String = t.query_row("SELECT pending FROM qso_trash WHERE id = ?1", [qso], |r| r.get(0))?;
    let mut p: Vec<String> = serde_json::from_str(&j).unwrap_or_default();
    change(&mut p);
    t.execute("UPDATE qso_trash SET pending = ?2 WHERE id = ?1", params![qso, json!(p).to_string()])?;
    Ok(())
}

/// A service has deleted a QSO that was deleted here: it hasn't it any more, so one restored goes to it again.
fn deleted_there(t: &Connection, qso: i64, service: &str, now: i64) -> rusqlite::Result<()> {
    // (restored and deleted again meanwhile: once is enough)
    t.execute(
        "DELETE FROM log_uploads WHERE kind = 'delete' AND qso IS NULL AND service = ?2 AND json_extract(data, '$.qso') = ?1",
        params![qso, service],
    )?;
    for table in ["qso_trash", "qso_log"] {
        let Some((book, mut f, mut sync)) = kept_in(t, table, qso)? else { continue };
        sync.remove(service);
        if let Some((st, d)) = status_fields(service) {
            f.remove(st);
            f.remove(d);
        }
        keep_in(t, table, qso, &f, &sync)?;
        if table == "qso_trash" {
            trash_pending(t, qso, |p| {
                if !p.iter().any(|s| s == service) {
                    p.push(service.into());
                }
            })?;
        } else if let Some(s) = services_in(t, book)?.iter().find(|s| s.service == service && s.enabled()) {
            // (restored while it was being deleted there)
            queue_send(t, s, qso, now)?;
        }
    }
    Ok(())
}

/// Whether a service that was sent a QSO has it as it is.
fn is_as(service: &str, f: &Fields, sent: &Fields) -> bool {
    if QSL.contains(&service) { qsl_id(f) == qsl_id(sent) } else { content_hash(f) == content_hash(sent) }
}

/// A deleted QSO's record there is another than the one that was to be deleted: this one is, once.
fn redelete(
    t: &Connection,
    services: &[Service],
    service: &str,
    qso: i64,
    f: &Fields,
    sync: &Map<String, Value>,
    now: i64,
) -> rusqlite::Result<()> {
    t.execute(
        "DELETE FROM log_uploads WHERE kind = 'delete' AND qso IS NULL AND service = ?2 AND json_extract(data, '$.qso') = ?1",
        params![qso, service],
    )?;
    on_delete(t, services, qso, f, sync, now).map(|_| ())
}

/// A record that was sent in place of one another QSO has by now (merged, or a merge undone, while it was on its way):
/// what's there is that one's, which is sent again as it is.
fn given_away(
    t: &Connection,
    qso: i64,
    job: &Job,
    entry: &Map<String, Value>,
    gone: bool,
    now: i64,
) -> rusqlite::Result<bool> {
    let service = job.service.as_str();
    if !follows_changes(service) || !same_record(service, &job.sent, &job.sent) {
        return Ok(false);
    }
    let its = |sync: &Map<String, Value>| sync.get(service).is_some_and(|e| same_record(service, e, &job.sent));
    for table in ["qso_log", "qso_trash"] {
        if kept_in(t, table, qso)?.is_some_and(|(_, _, sync)| its(&sync)) {
            return Ok(false);
        }
    }
    // (by what names the record: its call may have been changed since)
    let name = job.sent[if service == "qrz" { "logid" } else { "key" }].as_str().unwrap_or("");
    let mut holder = None;
    for table in ["qso_log", "qso_trash"] {
        let mut s = t.prepare_cached(&format!("SELECT id FROM {table} WHERE id != ?1 AND instr(sync, ?2)"))?;
        let ids = s.query_map(params![qso, name], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            if holder.is_none() && kept_in(t, table, id)?.is_some_and(|(_, _, sync)| its(&sync)) {
                holder = Some((table, id));
            }
        }
    }
    let Some((table, id)) = holder else { return Ok(false) };
    let Some((book, mut f, mut sync)) = kept_in(t, table, id)? else { return Ok(false) };
    sync.insert(service.into(), Value::Object(entry.clone()));
    let services: Vec<Service> = services_in(t, book)?.into_iter().filter(|s| s.service == service).collect();
    if table == "qso_log" {
        let was = f.clone();
        settle(t, &services, id, &was, &mut f, &mut sync, now)?;
    }
    keep_in(t, table, id, &f, &sync)?;
    if table == "qso_trash" {
        // (and sent as it is, if it's restored)
        trash_pending(t, id, |p| {
            if !p.iter().any(|s| s == service) {
                p.push(service.into());
            }
        })?;
        redelete(t, &services, service, id, &f, &sync, now)?;
    }
    // (and the one it was sent for, if nothing else has it go)
    if gone
        && let Some((book, ..)) = kept_in(t, "qso_log", qso)?
        && let Some(s) = services_in(t, book)?.iter().find(|s| s.service == service && s.enabled())
    {
        queue_send(t, s, qso, now)?;
    }
    Ok(true)
}

/// The record a QSO took over from a duplicate while its own first one was on its way there: one is enough, this one goes.
fn spare_there(service: &str, sync: &Map<String, Value>, new: &Map<String, Value>, replaced: &Value) -> Option<Value> {
    sync.get(service).cloned().filter(|w| {
        follows_changes(service)
            // (one that names a record)
            && same_record(service, w, w)
            && !same_record(service, w, &Value::Object(new.clone()))
            && !same_record(service, w, replaced)
    })
}

/// What a QSO's copy keeps of `sync`: the versions LoTW and eQSL have, if any isn't it as it is now; and that a logger
/// ADIF has no fields for has it.
pub(crate) fn of_copy(f: &Fields, sync: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for service in QSL {
        if let Some(e) = sync.get(service).filter(|e| e["id"].as_str().is_some_and(|id| id != qsl_id(f))) {
            let mut e = e.clone();
            e["changed"] = Value::Bool(true);
            out.insert(service.into(), e);
        }
        set_had(&mut out, service, had(sync, service));
    }
    for service in SERVICES.iter().filter(|s| status_fields(s).is_none()) {
        if let Some(e) = sync.get(*service) {
            out.insert(service.to_string(), e.clone());
        }
    }
    out
}

/// What LoTW or eQSL has of a QSO only marked sent (by the program it came from, or as its copy): it as it is.
fn marked_as(f: &Fields, date: &str, now: i64) -> Value {
    let at = f.get(date).and_then(|x| crate::adif::when(x, "0000")).unwrap_or(now);
    json!({ "id": qsl_id(f), "key": key(f), "at": at })
}

/// A QSO that LoTW or eQSL has as it is without a record of its sending (it's marked sent: by the program it came from,
/// or as its copy) noted as a version they have, as another is being sent there. Whether it was.
fn known_as_it_is(service: &str, f: &Fields, sync: &mut Map<String, Value>) -> bool {
    let Some((st, d)) = status_fields(service) else { return false };
    if !QSL.contains(&service) || sync.contains_key(service) || !is_y(f, st) {
        return false;
    }
    let id = json!(qsl_id(f));
    let mut v = had(sync, service);
    v.retain(|x| x["id"] != id);
    v.push(json!({ "id": id, "entry": null, "date": f.get(d) }));
    set_had(sync, service, v);
    true
}

/// A service has taken a QSO (as `sent`): kept with it, in the log or (deleted meanwhile) in the deleted ones.
fn sent_there(
    t: &Connection,
    qso: i64,
    job: &Job,
    sent: &Fields,
    entry: Map<String, Value>,
    gone: bool,
    now: i64,
) -> rusqlite::Result<()> {
    let service = job.service.as_str();
    let mut entry = entry_of(entry, service, sent, now);
    if given_away(t, qso, job, &entry, gone, now)? {
        return Ok(());
    }
    if let Some((book, mut f, mut sync)) = kept_in(t, "qso_log", qso)? {
        let services = services_in(t, book)?;
        // (put back, or edited to and fro, while this was on its way: it has it as it is)
        let has = is_as(service, &f, sent);
        if has || once(service) {
            drop_send(t, qso, service)?;
        }
        let mut again = is_waiting(t, qso, service)?;
        // (changed since it was read, and not queued: put back while this was on its way. Sent again, where it can)
        if !again
            && follows_changes(service)
            && content_hash(&f) != content_hash(sent)
            && let Some(s) = services.iter().find(|s| s.service == service && s.enabled())
        {
            queue_send(t, s, qso, now)?;
            again = true;
        }
        let fields = status_fields(service);
        let spare = spare_there(service, &sync, &entry, &job.sent);
        // (put back as it had it before, while an edit was on its way there: that one is what it has besides)
        let now_is = sync.get(service).filter(|w| !has && QSL.contains(&service) && w["id"] == json!(qsl_id(&f)));
        if let Some(mut was) = now_is.and_then(Value::as_object).cloned() {
            put_entry(&mut sync, service, entry, fields.and_then(|(_, d)| f.get(d)));
            was.insert("changed".into(), Value::Bool(true));
            entry = was;
        } else if !follows_changes(service) && !has && !again {
            // (changed since it was read, where it can't go again: so marked)
            if QSL.contains(&service) || key(&f) != key(sent) {
                entry.insert("changed".into(), Value::Bool(true));
            }
        }
        let besides = !has && !again && known_as_it_is(service, &f, &mut sync);
        put_entry(&mut sync, service, entry, fields.and_then(|(_, d)| f.get(d)));
        if let Some((st, d)) = fields {
            f.insert(st.into(), if gone || !again { "Y" } else { waits(service) }.into());
            f.insert(d.into(), date(now));
        }
        if besides {
            let was = f.clone();
            settle(t, &[], qso, &was, &mut f, &mut sync, now)?;
        }
        if QSL.contains(&service) {
            let call = sent.get("CALL").map(|c| c.trim().to_ascii_uppercase()).unwrap_or_default();
            let entry = entry_of(Map::new(), service, sent, now);
            copies_have_it(t, service, &qsl_id(sent), qso, &call, &date(now), entry)?;
        }
        keep_in(t, "qso_log", qso, &f, &sync)?;
        if let Some(w) = spare {
            let s: Vec<Service> = services.into_iter().filter(|s| s.service == service).collect();
            on_delete(t, &s, 0, &f, &Map::from_iter([(service.to_string(), w)]), now)?;
        }
        Ok(())
    } else if let Some((book, mut f, mut sync)) = kept_in(t, "qso_trash", qso)? {
        // (merged into another while it was being sent again: its record there is that one's now)
        if job.sent.is_object() && !sync.contains_key(service) {
            return Ok(());
        }
        let fields = status_fields(service);
        let has = is_as(service, &f, sent);
        if !has {
            known_as_it_is(service, &f, &mut sync);
        }
        let spare = spare_there(service, &sync, &entry, &job.sent);
        put_entry(&mut sync, service, entry, fields.and_then(|(_, d)| f.get(d)));
        if let Some((st, d)) = fields {
            f.insert(st.into(), if has { "Y" } else { waits(service) }.into());
            f.insert(d.into(), date(now));
        }
        keep_in(t, "qso_trash", qso, &f, &sync)?;
        // (edited, or an edit taken back, before it was deleted: if it's restored, it goes as it is)
        trash_pending(t, qso, |p| {
            if has || once(service) {
                p.retain(|s| s.trim_end_matches('?') != service);
            } else if follows_changes(service) && !p.iter().any(|s| s == service) {
                p.push(service.into());
            }
        })?;
        // (deleted while it was on its way there: deleted there too, now that it has it)
        let s: Vec<Service> = services_in(t, book)?.into_iter().filter(|s| s.service == service).collect();
        redelete(t, &s, service, qso, &f, &sync, now)?;
        match spare {
            Some(w) => on_delete(t, &s, 0, &f, &Map::from_iter([(service.to_string(), w)]), now).map(|_| ()),
            None => Ok(()),
        }
    } else {
        Ok(())
    }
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
    /// again (but not what may have arrived).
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
            "UPDATE log_uploads SET failed = 0, tries = 0, due_ms = ?3 WHERE book = ?1 AND service = ?2 AND failed = 1 AND json_extract(data, '$.unsure') IS NULL",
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
            "UPDATE log_uploads SET failed = 0, tries = 0, due_ms = ?2 WHERE failed = 1 AND json_extract(data, '$.unsure') IS NULL AND EXISTS (SELECT 1 FROM log_services s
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
            .and_then(|v| Self::not_anothers(&c, v))
        })();
        Self::report("reading uploads due", r).unwrap_or_default()
    }

    /// Club Log knows a QSO by its call, minute and band, so two of the log's can be one there: what is another's too
    /// isn't taken off it, by a delete or an edit that would replace it.
    fn not_anothers(c: &Connection, jobs: Vec<Job>) -> rusqlite::Result<Vec<Job>> {
        let mut out = Vec::with_capacity(jobs.len());
        for mut j in jobs {
            let was = if j.kind == "delete" { &j.data["sent"] } else { &j.sent };
            if j.service == "clublog" && was.is_object() {
                let call = was["call"].as_str().unwrap_or("").to_string();
                if shared(c, "clublog", was, j.qso.unwrap_or(0), &call)? {
                    if j.kind == "delete" {
                        c.execute("DELETE FROM log_uploads WHERE id = ?1", [j.id])?;
                        left_to_others(c, "clublog", was, now_ms())?;
                        continue;
                    }
                    j.sent = Value::Null;
                }
            }
            out.push(j);
        }
        Ok(out)
    }

    /// A send done: what the service now has (`entry`: its id there, ...), kept with the QSO with ADIF's fields
    /// for it (its `updated_ms` as it was: a page editing it isn't refused for this). If the QSO was queued
    /// again meanwhile (an edit), that stays to go. A delete done: gone. A QSO deleted, or put back, while it was
    /// on its way is put right: what the service has now is what's kept with it.
    pub fn log_job_done(&self, job: &Job, sent: &Fields, entry: Map<String, Value>) {
        let now = now_ms();
        let mut c = self.c.lock();
        let r = (|| {
            let t = c.transaction()?;
            let gone = t.execute("DELETE FROM log_uploads WHERE id = ?1 AND rev = ?2", params![job.id, job.rev])? == 1;
            if job.kind == "delete" {
                if let Some(q) = job.data.get("qso").and_then(Value::as_i64) {
                    deleted_there(&t, q, &job.service, now)?;
                }
                gone_there(&t, &job.service, &job.data["sent"], now)?;
            } else if let Some(q) = job.qso {
                let is = Value::Object(entry_of(entry.clone(), &job.service, sent, now));
                let was =
                    kept_in(&t, "qso_log", q)?.and_then(|(_, _, mut s)| s.remove(&job.service)).unwrap_or(Value::Null);
                sent_there(&t, q, job, sent, entry, gone, now)?;
                if job.sent.is_null() && !same_record(&job.service, &was, &is) {
                    left_to_others(&t, &job.service, &was, now)?;
                }
                if !same_record(&job.service, &job.sent, &is) {
                    gone_there(&t, &job.service, &job.sent, now)?;
                }
            }
            t.execute("UPDATE log_accounts SET last_ok_ms = ?3, last_error = '' WHERE id = (SELECT json_extract(config, '$.account') FROM log_services WHERE book = ?1 AND service = ?2)", params![job.book, job.service, now])?;
            t.commit()
        })();
        Self::report("keeping an upload done", r);
    }

    /// A QSO about to go to a logger that never answers: given up, as one that may have arrived, until the try's
    /// outcome is kept over it (`log_job_done`, `log_job_failed`), so a server stopped between the two never sends
    /// it twice. False if the work has gone or changed since it was read: not to be sent.
    pub fn log_job_begin(&self, job: &Job) -> bool {
        let c = self.c.lock();
        let r = c.execute(
            "UPDATE log_uploads SET failed = 1, error = ?3, data = json_set(data, '$.unsure', 1) WHERE id = ?1 AND rev = ?2 AND failed = 0",
            params![job.id, job.rev, CUT_SHORT],
        );
        Self::report("marking an upload begun", r) == Some(1)
    }

    /// A try after which the QSO may be there or not (`error`: what happened): given up, and left so until the
    /// operator retries that one.
    pub fn log_job_unsure(&self, job: &Job, error: &str) {
        self.log_job_ended(job, error, true, true, 0);
    }

    /// A try that failed, to be tried again at `due_ms`, or given up (`give_up`: failed until retried by hand).
    pub fn log_job_failed(&self, job: &Job, error: &str, give_up: bool, due_ms: i64) {
        self.log_job_ended(job, error, give_up, false, due_ms);
    }

    fn log_job_ended(&self, job: &Job, error: &str, give_up: bool, unsure: bool, due_ms: i64) {
        let c = self.c.lock();
        let r = c.execute(
            "UPDATE log_uploads SET tries = tries + 1, error = ?2, failed = ?3, due_ms = ?4,
               data = CASE WHEN ?6 THEN json_set(data, '$.unsure', 1) ELSE json_remove(data, '$.unsure') END WHERE id = ?1 AND rev = ?5",
            params![job.id, error, give_up as i64, due_ms, job.rev, unsure],
        );
        // (deleted while it was on its way, and it never got there: restored, it goes)
        let r = r.and_then(|n| match job.qso {
            Some(q) if n == 0 && !unsure && kept_in(&c, "qso_trash", q)?.is_some() => trash_pending(&c, q, |p| {
                for s in p.iter_mut().filter(|s| s.strip_suffix('?') == Some(job.service.as_str())) {
                    s.pop();
                }
            }),
            _ => Ok(()),
        });
        Self::report("keeping an upload's failure", r);
        let r = c.execute("UPDATE log_accounts SET last_error = ?3 WHERE id = (SELECT json_extract(config, '$.account') FROM log_services WHERE book = ?1 AND service = ?2)", params![job.book, job.service, error]);
        Self::report("keeping an upload's failure", r);
    }

    /// What was given up, of a service in a logbook (and why).
    pub fn log_failed(&self, book: i64, service: &str) -> Vec<Failed> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(
                "SELECT u.id, u.qso, u.kind, COALESCE(q.call, json_extract(u.data, '$.call'), ''), COALESCE(q.start_ms, 0), COALESCE(q.band, json_extract(u.data, '$.band'), ''), u.error, u.data, json_extract(u.data, '$.unsure') IS NOT NULL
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
                    unsure: r.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading failed uploads", r).unwrap_or_default()
    }

    /// A service in a logbook started again: no longer stopped; what was given up, or tried and waiting to be
    /// again, tried now (`job`: just that one, and the only way one that may have arrived goes again).
    pub fn log_retry(&self, book: i64, service: &str, job: Option<i64>) -> usize {
        let now = now_ms();
        let c = self.c.lock();
        let r = c.execute("UPDATE log_accounts SET held = '', last_error = '' WHERE id = (SELECT json_extract(config, '$.account') FROM log_services WHERE book = ?1 AND service = ?2)", params![book, service]);
        Self::report("retrying uploads", r);
        let r = c.execute(
            "UPDATE log_uploads SET failed = 0, tries = 0, error = '', due_ms = ?3, data = json_remove(data, '$.unsure')
             WHERE book = ?1 AND service = ?2 AND (failed = 1 OR tries > 0)
               AND (id = ?4 OR (?4 IS NULL AND json_extract(data, '$.unsure') IS NULL))",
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
        if !SERVICES.contains(&service) {
            return Err("no such service".into());
        }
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
            let by_hand = Map::from_iter([("by_hand".to_string(), Value::Bool(true))]);
            let fields = status_fields(service);
            put_entry(&mut sync, service, entry_of(by_hand, service, &f, now), fields.and_then(|(_, d)| f.get(d)));
            if let Some((st, d)) = fields {
                f.insert(st.into(), "Y".into());
                f.insert(d.into(), date(now));
            }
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
        if !SERVICES.contains(&service) {
            return Err("no such service".into());
        }
        let not_sent = not_sent_sql(service);
        let c = self.c.lock();
        c.execute(
            &format!(
                "INSERT OR IGNORE INTO log_uploads (book, qso, service, kind, data, due_ms, created_ms)
                 SELECT book, id, ?2, 'send', '{{}}', ?3, ?3 FROM qso_log
                 WHERE book = ?1 AND {not_sent}"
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
        if !SERVICES.contains(&service) {
            return Counts::default();
        }
        let not_sent = not_sent_sql(service);
        let c = self.c.lock();
        let r = c.query_row(
            &format!(
                "SELECT
                   (SELECT COUNT(*) FROM qso_log WHERE book = ?1 AND json_extract(sync, '$.{service}') IS NOT NULL),
                   (SELECT COUNT(*) FROM log_uploads WHERE book = ?1 AND service = ?2 AND failed = 0),
                   (SELECT COUNT(*) FROM log_uploads WHERE book = ?1 AND service = ?2 AND failed = 1),
                   (SELECT COUNT(*) FROM qso_log q WHERE book = ?1 AND {not_sent}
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
    /// where it can't go again), "pending", "stopped" (waiting on a service that's stopped: why), "unsure" (it may
    /// have arrived) or "failed" (why).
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
                "SELECT u.qso, u.service, u.failed, u.error, COALESCE(a.held, ''), json_extract(u.data, '$.unsure') IS NOT NULL FROM log_uploads u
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
                    r.get::<_, bool>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })();
        for (q, service, failed, error, held, unsure) in Self::report("reading uploads", r).unwrap_or_default() {
            if let Some(i) = ids.iter().position(|&x| x == q) {
                let was = out[i].get(&service).cloned();
                let (state, error) = if failed {
                    (if unsure { "unsure" } else { "failed" }, error)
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

    fn state(d: &Db, qso: i64, service: &str) -> String {
        let up = d.qso(qso).unwrap().up;
        up.get(service).and_then(|v| v.get("state")).and_then(Value::as_str).unwrap_or("").to_string()
    }

    /// A logger that never answers: once a QSO may have reached it, nothing but the operator's retry of that very
    /// QSO sends it again.
    #[test]
    fn a_qso_that_may_have_arrived_never_goes_again_by_itself() {
        let (d, b) = setup();
        let acc = on(&d, b, "dxkeeper", 0);
        let q = d.qso_add(b, &qso("G4ABC")).unwrap().id;
        let j = job(&d, "dxkeeper");
        assert!(d.log_job_begin(&j));
        // (the server stopped here: nothing more is known)
        assert!(!d.log_job_begin(&j), "begun once");
        assert!(d.log_jobs_due(i64::MAX, 100).is_empty());
        assert_eq!(state(&d, q, "dxkeeper"), "unsure");
        let failed = d.log_failed(b, "dxkeeper");
        assert!(failed[0].unsure && failed[0].error.contains("may be there already"), "{failed:?}");
        // saving the logbook's settings, or the account's, "retry all", "send what's not sent": none sends it
        let mut m = Map::new();
        m.insert("enabled".into(), json!(true));
        m.insert("delay_s".into(), json!(0));
        m.insert("account".into(), json!(acc));
        d.log_service_save(b, "dxkeeper", &m).unwrap();
        d.log_account_update(acc, "M9PSY", "", &Map::new()).unwrap();
        assert_eq!(d.log_retry(b, "dxkeeper", None), 0);
        assert_eq!(d.log_queue_unsent(b, "dxkeeper").unwrap(), 0);
        assert!(d.log_jobs_due(i64::MAX, 100).is_empty());
        // its own Retry does, and then it's as any other
        assert_eq!(d.log_retry(b, "dxkeeper", Some(failed[0].id)), 1);
        let j = job(&d, "dxkeeper");
        assert_eq!(j.data, json!({}));
        assert!(d.log_job_begin(&j));
        d.log_job_failed(&j, "nothing listening", false, 0);
        assert_eq!(state(&d, q, "dxkeeper"), "pending", "known not to have arrived: tried again");
        let j = job(&d, "dxkeeper");
        assert!(d.log_job_begin(&j));
        d.log_job_unsure(&j, "cut off");
        assert_eq!(
            (state(&d, q, "dxkeeper").as_str(), d.log_failed(b, "dxkeeper")[0].error.as_str()),
            ("unsure", "cut off")
        );
        // a failure that's known not to have arrived is still retried by a save
        let q2 = d.qso_add(b, &qso("G4DEF")).unwrap().id;
        let j2 = job(&d, "dxkeeper");
        d.log_job_failed(&j2, "refused", true, 0);
        assert_eq!(state(&d, q2, "dxkeeper"), "failed");
        assert_eq!(d.log_retry(b, "dxkeeper", None), 1);
    }

    /// The services ADIF has no upload fields for: counted, queued and marked by `sync` alone.
    #[test]
    fn services_without_adif_fields_are_counted_and_marked() {
        let (d, b) = setup();
        d.qso_import(b, &[qso("G4AAA"), qso("G4BBB")]).unwrap();
        on(&d, b, "wavelog", 0);
        assert_eq!(d.log_counts(b, "wavelog").unsent, 2);
        assert_eq!(d.log_queue_unsent(b, "wavelog").unwrap(), 2);
        assert_eq!(d.log_queue_unsent(b, "wavelog").unwrap(), 0);
        let j = job(&d, "wavelog");
        d.log_job_done(&j, &j.fields, Map::new());
        d.log_mark_sent(job(&d, "wavelog").qso.unwrap(), "wavelog").unwrap();
        let c = d.log_counts(b, "wavelog");
        assert_eq!((c.sent, c.pending, c.unsent), (2, 0, 0));
        assert!(d.log_mark_sent(1, "nonsense").is_err() && d.log_queue_unsent(b, "nonsense").is_err());
    }

    /// An edit after a QSO went to a logger isn't sent (it would be there twice): marked, if what it's known by
    /// changed; before it went, the edit goes with it.
    #[test]
    fn an_edited_qso_isnt_sent_to_a_logger_again() {
        for service in ["cloudlog", "wavelog", "hrdlog", "n1mm", "n3fjp", "dxkeeper", "adif"] {
            let (d, b) = setup();
            on(&d, b, service, 0);
            let r = d.qso_add(b, &qso("G4ABC")).unwrap();
            let mut f = r.fields.clone();
            f.insert("CALL".into(), "G4ABD".into());
            let r = d.qso_update(r.id, None, &f, None).unwrap();
            let j = job(&d, service);
            assert_eq!(j.fields["CALL"], "G4ABD", "{service}: as edited");
            d.log_job_done(&j, &j.fields, Map::new());
            let mut f = r.fields.clone();
            f.insert("NAME".into(), "Ann".into());
            let r = d.qso_update(r.id, None, &f, None).unwrap();
            assert_eq!(state(&d, r.id, service), "sent");
            f.insert("CALL".into(), "G4XYZ".into());
            let r = d.qso_update(r.id, None, &f, None).unwrap();
            assert_eq!(state(&d, r.id, service), "changed", "{service}");
            assert!(d.log_jobs_due(i64::MAX, 100).is_empty(), "{service}: not sent again");
            d.qso_delete(r.id).unwrap();
            assert!(d.log_jobs_due(i64::MAX, 100).is_empty(), "{service}: nor deleted there");
        }
    }
}
