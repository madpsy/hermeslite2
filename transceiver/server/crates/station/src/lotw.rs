//! LoTW's callsign certificates, kept here to sign QSOs with (in place of TQSL): each one an account's, by its
//! callsign and DXCC entity (one of each pair: a newer one replaces it), with what LoTW's certificate says (its
//! dates, the QSO dates it signs) and its private key, which never leaves the server.

use crate::db::Db;
use rusqlite::{OptionalExtension, params};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LotwCert {
    pub id: i64,
    /// The LoTW account it's for.
    pub account: i64,
    pub callsign: String,
    /// Its DXCC entity (ADIF's number).
    pub dxcc: String,
    /// Whose it is (the certificate's name).
    pub name: String,
    /// When it may be used, UTC ms.
    pub valid_from_ms: i64,
    pub valid_to_ms: i64,
    /// The QSOs it signs: from this day, to the end of that (YYYY-MM-DD).
    pub qso_first: String,
    pub qso_end: String,
    /// The certificate (PEM), and its private key (DER: PKCS#8, or PKCS#1).
    pub cert_pem: String,
    pub key_der: Vec<u8>,
    pub last_upload_ms: i64,
    pub added_ms: i64,
}

impl Db {
    pub(crate) fn lotw_schema(c: &rusqlite::Connection) -> rusqlite::Result<()> {
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS lotw_certs (
                 id INTEGER PRIMARY KEY, account INTEGER NOT NULL, callsign TEXT NOT NULL, dxcc TEXT NOT NULL,
                 name TEXT NOT NULL DEFAULT '', valid_from_ms INTEGER NOT NULL, valid_to_ms INTEGER NOT NULL,
                 qso_first TEXT NOT NULL, qso_end TEXT NOT NULL, cert_pem TEXT NOT NULL, key_der BLOB NOT NULL,
                 last_upload_ms INTEGER NOT NULL DEFAULT 0, added_ms INTEGER NOT NULL,
                 UNIQUE (account, callsign, dxcc));
             CREATE TABLE IF NOT EXISTS lotw_users (call TEXT PRIMARY KEY, last_ms INTEGER NOT NULL) WITHOUT ROWID;",
        )
    }

    /// LoTW's users (each callsign and its last upload, UTC ms) kept in place of those kept before.
    pub fn lotw_users_replace(&self, users: &[(String, i64)]) -> Result<(), String> {
        let mut c = self.c.lock();
        let t = c.transaction().map_err(|e| e.to_string())?;
        t.execute("DELETE FROM lotw_users", []).map_err(|e| e.to_string())?;
        {
            let mut ins = t
                .prepare("INSERT OR REPLACE INTO lotw_users (call, last_ms) VALUES (?1, ?2)")
                .map_err(|e| e.to_string())?;
            for (call, ms) in users {
                ins.execute(params![call, ms]).map_err(|e| e.to_string())?;
            }
        }
        t.commit().map_err(|e| e.to_string())
    }

    /// Of these callsigns (capitals), those LoTW's users, with their last upload.
    pub fn lotw_users_of(&self, calls: &[String]) -> Vec<(String, i64)> {
        let c = self.c.lock();
        let Ok(mut q) = c.prepare_cached("SELECT last_ms FROM lotw_users WHERE call = ?1") else {
            return Vec::new();
        };
        calls
            .iter()
            .filter_map(|k| q.query_row([k], |r| r.get::<_, i64>(0)).ok().map(|ms| (k.clone(), ms)))
            .collect()
    }

    pub fn lotw_users_count(&self) -> i64 {
        self.c
            .lock()
            .query_row("SELECT count(*) FROM lotw_users", [], |r| r.get(0))
            .unwrap_or(0)
    }

    /// A certificate kept for an account: in place of the one of its callsign and DXCC entity, if there's one.
    /// Its id, and whether it replaced one.
    pub fn lotw_cert_store(&self, c: &LotwCert) -> Result<(i64, bool), String> {
        let conn = self.c.lock();
        let had: Option<i64> = conn
            .query_row(
                "SELECT id FROM lotw_certs WHERE account = ?1 AND callsign = ?2 AND dxcc = ?3",
                params![c.account, c.callsign, c.dxcc],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match had {
            Some(id) => {
                conn.execute(
                    "UPDATE lotw_certs SET name = ?2, valid_from_ms = ?3, valid_to_ms = ?4, qso_first = ?5, qso_end = ?6,
                     cert_pem = ?7, key_der = ?8 WHERE id = ?1",
                    params![id, c.name, c.valid_from_ms, c.valid_to_ms, c.qso_first, c.qso_end, c.cert_pem, c.key_der],
                )
                .map_err(|e| e.to_string())?;
                Ok((id, true))
            }
            None => {
                conn.execute(
                    "INSERT INTO lotw_certs (account, callsign, dxcc, name, valid_from_ms, valid_to_ms, qso_first, qso_end,
                     cert_pem, key_der, added_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        c.account,
                        c.callsign,
                        c.dxcc,
                        c.name,
                        c.valid_from_ms,
                        c.valid_to_ms,
                        c.qso_first,
                        c.qso_end,
                        c.cert_pem,
                        c.key_der,
                        crate::now_ms()
                    ],
                )
                .map_err(|e| e.to_string())?;
                Ok((conn.last_insert_rowid(), false))
            }
        }
    }

    /// An account's certificates, by callsign and DXCC entity.
    pub fn lotw_certs(&self, account: i64) -> Vec<LotwCert> {
        let c = self.c.lock();
        let r = (|| {
            let mut s = c.prepare(
                "SELECT id, account, callsign, dxcc, name, valid_from_ms, valid_to_ms, qso_first, qso_end, cert_pem, key_der,
                 last_upload_ms, added_ms FROM lotw_certs WHERE account = ?1 ORDER BY callsign, dxcc",
            )?;
            s.query_map([account], |r| {
                Ok(LotwCert {
                    id: r.get(0)?,
                    account: r.get(1)?,
                    callsign: r.get(2)?,
                    dxcc: r.get(3)?,
                    name: r.get(4)?,
                    valid_from_ms: r.get(5)?,
                    valid_to_ms: r.get(6)?,
                    qso_first: r.get(7)?,
                    qso_end: r.get(8)?,
                    cert_pem: r.get(9)?,
                    key_der: r.get(10)?,
                    last_upload_ms: r.get(11)?,
                    added_ms: r.get(12)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })();
        Self::report("reading LoTW certificates", r).unwrap_or_default()
    }

    /// An account's certificate removed: whether there was one.
    pub fn lotw_cert_delete(&self, account: i64, id: i64) -> bool {
        let c = self.c.lock();
        Self::report(
            "removing a LoTW certificate",
            c.execute(
                "DELETE FROM lotw_certs WHERE id = ?1 AND account = ?2",
                params![id, account],
            ),
        )
        .is_some_and(|n| n > 0)
    }

    /// A certificate's QSOs sent: when.
    pub fn lotw_cert_uploaded(&self, id: i64, at_ms: i64) {
        let c = self.c.lock();
        Self::report(
            "noting a LoTW upload",
            c.execute(
                "UPDATE lotw_certs SET last_upload_ms = ?2 WHERE id = ?1",
                params![id, at_ms],
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_kept_and_replaced_by_its_callsign_and_entity() {
        let d = Db::memory();
        let c = LotwCert {
            account: 7,
            callsign: "M9PSY".into(),
            dxcc: "223".into(),
            valid_from_ms: 1,
            valid_to_ms: 2,
            qso_first: "2020-01-01".into(),
            qso_end: "2030-12-31".into(),
            cert_pem: "pem".into(),
            key_der: vec![1, 2, 3],
            ..Default::default()
        };
        let (id, replaced) = d.lotw_cert_store(&c).unwrap();
        assert!(!replaced);
        let (id2, replaced) = d
            .lotw_cert_store(&LotwCert {
                valid_to_ms: 9,
                key_der: vec![4],
                ..c.clone()
            })
            .unwrap();
        assert_eq!((id2, replaced), (id, true));
        d.lotw_cert_store(&LotwCert {
            dxcc: "291".into(),
            ..c.clone()
        })
        .unwrap();
        let all = d.lotw_certs(7);
        assert_eq!(
            all.iter()
                .map(|c| (c.dxcc.as_str(), c.valid_to_ms, c.key_der.clone()))
                .collect::<Vec<_>>(),
            [("223", 9, vec![4]), ("291", 2, vec![1, 2, 3])]
        );
        assert!(d.lotw_certs(8).is_empty());
        d.lotw_cert_uploaded(id, 55);
        assert_eq!(d.lotw_certs(7)[0].last_upload_ms, 55);
        assert!(!d.lotw_cert_delete(8, id), "another account's");
        assert!(d.lotw_cert_delete(7, id));
        assert_eq!(d.lotw_certs(7).len(), 1);
    }
}
