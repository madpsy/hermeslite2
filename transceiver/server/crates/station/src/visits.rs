//! Who has used the server's pages: one row a visit (a page with a session open, a sign-in that opened none, or wrong
//! passwords), and the addresses blocked.

use crate::db::Db;
use rusqlite::{OptionalExtension, params};

/// What a visit was.
pub const SESSION: &str = "session";
pub const SIGN_IN: &str = "in";
pub const REFUSED: &str = "refused";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Visit {
    pub id: i64,
    pub kind: String,
    pub ip: String,
    /// Two letters, where Cloudflare gives them.
    pub country: String,
    /// The browser, as it names itself.
    pub agent: String,
    /// By the internet link.
    pub tunnel: bool,
    /// Signed in (or this computer's), not only listening.
    pub full: bool,
    /// The saved session's id, and its name then.
    pub session_id: String,
    pub session: String,
    pub start_ms: i64,
    /// When it was last there.
    pub end_ms: i64,
    /// Connections (a page that reconnects goes on with its row), or wrong passwords.
    pub count: i64,
}

/// An address kept out (an IPv6 one by its network: "2001:db8:1:2::").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub net: String,
    pub at_ms: i64,
    /// 0: until it's unblocked.
    pub until_ms: i64,
}

const COLS: &str = "id, kind, ip, country, agent, tunnel, full, session_id, session, start_ms, end_ms, count";

fn visit(r: &rusqlite::Row) -> rusqlite::Result<Visit> {
    Ok(Visit {
        id: r.get(0)?,
        kind: r.get(1)?,
        ip: r.get(2)?,
        country: r.get(3)?,
        agent: r.get(4)?,
        tunnel: r.get(5)?,
        full: r.get(6)?,
        session_id: r.get(7)?,
        session: r.get(8)?,
        start_ms: r.get(9)?,
        end_ms: r.get(10)?,
        count: r.get(11)?,
    })
}

impl Db {
    pub(crate) fn visits_schema(c: &rusqlite::Connection) -> rusqlite::Result<()> {
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS visits (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, ip TEXT NOT NULL, country TEXT NOT NULL,
                 agent TEXT NOT NULL, tunnel INTEGER NOT NULL, full INTEGER NOT NULL, session_id TEXT NOT NULL,
                 session TEXT NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, count INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS visits_end ON visits (end_ms);
             CREATE TABLE IF NOT EXISTS blocks (net TEXT PRIMARY KEY, at_ms INTEGER NOT NULL, until_ms INTEGER NOT NULL);",
        )
    }

    /// A new one's id (0: not kept).
    pub fn visit_add(&self, v: &Visit) -> i64 {
        let c = self.c.lock();
        let r = c.execute(
            "INSERT INTO visits (kind, ip, country, agent, tunnel, full, session_id, session, start_ms, end_ms, count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                v.kind,
                v.ip,
                v.country,
                v.agent,
                v.tunnel,
                v.full,
                v.session_id,
                v.session,
                v.start_ms,
                v.end_ms,
                v.count
            ],
        );
        Self::report("the access log", r).map_or(0, |_| c.last_insert_rowid())
    }

    /// One changed: everything but how it began.
    pub fn visit_update(&self, v: &Visit) {
        let c = self.c.lock();
        let r = c.execute(
            "UPDATE visits SET kind = ?2, full = ?3, session_id = ?4, session = ?5, end_ms = ?6, count = ?7 WHERE id = ?1",
            params![v.id, v.kind, v.full, v.session_id, v.session, v.end_ms, v.count],
        );
        Self::report("the access log", r);
    }

    pub fn visit_remove(&self, id: i64) {
        let c = self.c.lock();
        Self::report("the access log", c.execute("DELETE FROM visits WHERE id = ?1", [id]));
    }

    /// These were there at `ms`.
    pub fn visits_seen(&self, ids: &[i64], ms: i64) {
        let c = self.c.lock();
        for id in ids {
            Self::report(
                "the access log",
                c.execute("UPDATE visits SET end_ms = MAX(end_ms, ?2) WHERE id = ?1", params![id, ms]),
            );
        }
    }

    /// The last of a kind from an address and browser, there since `since`, but none of `but`.
    pub fn visit_recent(
        &self,
        kind: &str,
        ip: &str,
        agent: &str,
        session_id: &str,
        since: i64,
        but: &[i64],
    ) -> Option<Visit> {
        let c = self.c.lock();
        let r = c
            .prepare(&format!(
                "SELECT {COLS} FROM visits WHERE end_ms >= ?1 AND kind = ?2 AND ip = ?3 AND agent = ?4 AND session_id = ?5 ORDER BY end_ms DESC, id DESC"
            ))
            .and_then(|mut s| s.query_map(params![since, kind, ip, agent, session_id], visit)?.collect::<rusqlite::Result<Vec<_>>>());
        Self::report("the access log", r)?.into_iter().find(|v| !but.contains(&v.id))
    }

    /// The last `n`, newest first.
    pub fn visits(&self, n: usize) -> Vec<Visit> {
        let c = self.c.lock();
        let r = c
            .prepare(&format!("SELECT {COLS} FROM visits ORDER BY end_ms DESC, id DESC LIMIT ?1"))
            .and_then(|mut s| s.query_map([n as i64], visit)?.collect::<rusqlite::Result<Vec<_>>>());
        Self::report("the access log", r).unwrap_or_default()
    }

    /// Those that ended before `before` go, and all but the last `keep` of each kind (wrong passwords, however many,
    /// push no session out).
    pub fn visits_trim(&self, before: i64, keep: usize) {
        let c = self.c.lock();
        let r = c.execute("DELETE FROM visits WHERE end_ms < ?1", [before]).and_then(|_| {
            [SESSION, SIGN_IN, REFUSED].iter().try_for_each(|k| {
                c.execute("DELETE FROM visits WHERE kind = ?1 AND id NOT IN (SELECT id FROM visits WHERE kind = ?1 ORDER BY end_ms DESC, id DESC LIMIT ?2)", params![k, keep as i64])
                    .map(|_| ())
            })
        });
        Self::report("the access log", r);
    }

    pub fn blocks(&self) -> Vec<Block> {
        let c = self.c.lock();
        let r = c.prepare("SELECT net, at_ms, until_ms FROM blocks").and_then(|mut s| {
            s.query_map([], |r| Ok(Block { net: r.get(0)?, at_ms: r.get(1)?, until_ms: r.get(2)? }))?
                .collect::<rusqlite::Result<Vec<_>>>()
        });
        Self::report("the blocked addresses", r).unwrap_or_default()
    }

    pub fn block_put(&self, b: &Block) -> bool {
        let c = self.c.lock();
        let r = c.execute(
            "INSERT OR REPLACE INTO blocks (net, at_ms, until_ms) VALUES (?1, ?2, ?3)",
            params![b.net, b.at_ms, b.until_ms],
        );
        Self::report("the blocked addresses", r).is_some()
    }

    pub fn block_remove(&self, net: &str) -> bool {
        let c = self.c.lock();
        Self::report("the blocked addresses", c.execute("DELETE FROM blocks WHERE net = ?1", [net])).is_some()
    }

    #[doc(hidden)]
    pub fn visit(&self, id: i64) -> Option<Visit> {
        let c = self.c.lock();
        Self::report(
            "the access log",
            c.query_row(&format!("SELECT {COLS} FROM visits WHERE id = ?1"), [id], visit).optional(),
        )
        .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(kind: &str, ip: &str, end: i64) -> Visit {
        Visit {
            kind: kind.into(),
            ip: ip.into(),
            agent: "B".into(),
            session_id: "s".into(),
            start_ms: end - 5,
            end_ms: end,
            count: 1,
            ..Default::default()
        }
    }

    #[test]
    fn kept_found_again_and_trimmed() {
        let db = Db::memory();
        let a = db.visit_add(&v(SESSION, "1.2.3.4", 100));
        let b = db.visit_add(&v(SESSION, "1.2.3.4", 200));
        db.visit_add(&v(REFUSED, "1.2.3.4", 300));
        let find = |since, but: &[i64]| db.visit_recent(SESSION, "1.2.3.4", "B", "s", since, but).map(|v| v.id);
        assert_eq!((find(0, &[]), find(0, &[b]), find(150, &[b]), find(0, &[a, b])), (Some(b), Some(a), None, None));
        assert!(db.visit_recent(SESSION, "1.2.3.4", "other", "s", 0, &[]).is_none());
        db.visits_seen(&[a], 400);
        db.visits_seen(&[a], 50);
        assert_eq!(db.visit(a).unwrap().end_ms, 400, "never earlier");
        db.visit_update(&Visit { count: 3, session: "Home".into(), ..db.visit(b).unwrap() });
        assert_eq!(
            (db.visit(b).unwrap().count, db.visit(b).unwrap().session.as_str(), db.visit(b).unwrap().start_ms),
            (3, "Home", 195)
        );
        assert_eq!(db.visits(2).iter().map(|v| v.end_ms).collect::<Vec<_>>(), [400, 300]);
        // Any number of wrong passwords leave the sessions.
        for i in 0..20 {
            db.visit_add(&v(REFUSED, "9.9.9.9", 1000 + i));
        }
        db.visits_trim(150, 5);
        let left = db.visits(100);
        assert_eq!(
            (left.iter().filter(|v| v.kind == SESSION).count(), left.iter().filter(|v| v.kind == REFUSED).count()),
            (2, 5)
        );
        db.visits_trim(250, 5);
        assert!(db.visit(b).is_none() && db.visit(a).is_some());
    }

    #[test]
    fn blocks_are_kept() {
        let db = Db::memory();
        db.block_put(&Block { net: "1.2.3.4".into(), at_ms: 1, until_ms: 9 });
        db.block_put(&Block { net: "1.2.3.4".into(), at_ms: 2, until_ms: 0 });
        assert_eq!(db.blocks(), [Block { net: "1.2.3.4".into(), at_ms: 2, until_ms: 0 }]);
        db.block_remove("1.2.3.4");
        assert!(db.blocks().is_empty());
    }
}
