//! The bookmarks over HTTP, for every page and session alike (they're the station's: `station::bookmarks`), and their
//! version, which moves at every change: each page's receive connection is sent it (rx.rs: BookmarksVersion), as the
//! logbooks' is, so one added on a phone is on every other page's spectrum at once.
//!
//! `/api/bookmarks` (GET; POST {bookmarks}: new ones; PATCH {ids, patch}: only the fields given), and by POST
//! `/api/bookmarks/delete` {ids} (answered with them as they were, to put back), `/api/bookmarks/group` {from, to} (""
//! none) and `/api/bookmarks/used` {id}. Read by whoever may listen; changed by those who may operate, from this
//! server's own page.

use crate::App;
use crate::access::{self, Level};
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use station::Db;
use station::bookmarks::Bookmark;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::watch;

/// A request's body, at most (an import).
pub const MAX_BYTES: usize = 8 << 20;

pub struct Bookmarks {
    db: Arc<Db>,
    version: watch::Sender<u64>,
}

impl Bookmarks {
    pub fn new(db: Arc<Db>) -> Self {
        Bookmarks { db, version: watch::channel(station::now_ms() as u64).0 }
    }

    fn changed(&self) {
        self.version.send_modify(|v| *v += 1);
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.version.subscribe()
    }

    fn list(&self) -> Result<serde_json::Value, String> {
        // (the version first: a change meanwhile is read again)
        let version = *self.version.borrow();
        Ok(serde_json::json!({ "version": version, "bookmarks": self.db.bookmarks()? }))
    }

    fn change(&self, c: Change) -> Result<serde_json::Value, String> {
        let r = match c {
            Change::Add(list) => serde_json::json!({ "ids": self.db.bookmarks_add(&list)? }),
            Change::Patch(p) => {
                let (changed, gone) = self.db.bookmarks_patch(&p.ids, &p.patch)?;
                serde_json::json!({ "changed": changed, "gone": gone })
            }
            Change::Delete(ids) => serde_json::json!({ "deleted": self.db.bookmarks_delete(&ids)? }),
            Change::Group(from, to) => serde_json::json!({ "changed": self.db.bookmarks_regroup(&from, &to)? }),
        };
        self.changed();
        Ok(r)
    }
}

enum Change {
    Add(Vec<Bookmark>),
    Patch(Patch),
    Delete(Vec<i64>),
    Group(String, String),
}

#[derive(Deserialize)]
pub struct Add {
    bookmarks: Vec<Bookmark>,
}

#[derive(Deserialize)]
pub struct Patch {
    ids: Vec<i64>,
    patch: serde_json::Map<String, serde_json::Value>,
}

#[derive(Deserialize)]
pub struct Ids {
    ids: Vec<i64>,
}

#[derive(Deserialize)]
pub struct Group {
    from: String,
    to: String,
}

#[derive(Deserialize)]
pub struct Used {
    id: i64,
}

/// Whether a request may read them (`change`: change them), or the answer that says why not.
fn may(level: Level, h: &HeaderMap, change: bool) -> Result<(), Response> {
    if level < if change { Level::Full } else { Level::Listen } {
        return Err(err(
            StatusCode::FORBIDDEN,
            if change { "sign in to change the bookmarks" } else { "sign in to see the bookmarks" },
        ));
    }
    if change && !access::same_origin(h) {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Ok(())
}

fn err(status: StatusCode, e: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": e.into() }))).into_response()
}

fn answer(r: Result<serde_json::Value, String>) -> Response {
    match r {
        Ok(v) => ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response(),
        Err(e) => err(if e.starts_with("no such") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST }, e),
    }
}

fn change(app: &App, peer: SocketAddr, h: &HeaderMap, c: Change) -> Response {
    if let Err(r) = may(app.access.level(peer, h), h, true) {
        return r;
    }
    answer(app.bookmarks.change(c))
}

type Peer = ConnectInfo<SocketAddr>;

pub async fn list(State(app): State<Arc<App>>, ConnectInfo(peer): Peer, h: HeaderMap) -> Response {
    if let Err(r) = may(app.access.level(peer, &h), &h, false) {
        return r;
    }
    answer(app.bookmarks.list())
}

pub async fn add(State(app): State<Arc<App>>, ConnectInfo(peer): Peer, h: HeaderMap, Json(b): Json<Add>) -> Response {
    change(&app, peer, &h, Change::Add(b.bookmarks))
}

pub async fn patch(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Peer,
    h: HeaderMap,
    Json(p): Json<Patch>,
) -> Response {
    change(&app, peer, &h, Change::Patch(p))
}

pub async fn delete(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Peer,
    h: HeaderMap,
    Json(b): Json<Ids>,
) -> Response {
    change(&app, peer, &h, Change::Delete(b.ids))
}

pub async fn group(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): Peer,
    h: HeaderMap,
    Json(g): Json<Group>,
) -> Response {
    change(&app, peer, &h, Change::Group(g.from, g.to))
}

/// Tuned to: kept for the lists' "last used", without telling every page (they read it with the next change).
pub async fn used(State(app): State<Arc<App>>, ConnectInfo(peer): Peer, h: HeaderMap, Json(u): Json<Used>) -> Response {
    if let Err(r) = may(app.access.level(peer, &h), &h, true) {
        return r;
    }
    app.bookmarks.db.bookmark_used(u.id);
    answer(Ok(serde_json::json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listeners_read_operators_change_and_no_other_site_does() {
        let mut h = HeaderMap::new();
        assert!(may(Level::None, &h, false).is_err());
        assert!(may(Level::Listen, &h, false).is_ok());
        assert_eq!(may(Level::Listen, &h, true).unwrap_err().status(), StatusCode::FORBIDDEN);
        assert!(may(Level::Full, &h, true).is_ok());
        h.insert(header::HOST, "radio.local:8080".parse().unwrap());
        h.insert(header::ORIGIN, "https://elsewhere.example".parse().unwrap());
        assert!(may(Level::Full, &h, true).is_err());
    }

    #[test]
    fn every_change_that_happens_is_told_and_no_other() {
        let b = Bookmarks::new(Arc::new(Db::memory()));
        let mut w = b.subscribe();
        let mut told = || {
            let t = w.has_changed().unwrap();
            w.mark_unchanged();
            t
        };
        let one = Bookmark { name: "A".into(), hz: 7_074_000, group: "G".into(), ..Default::default() };
        let id = b.change(Change::Add(vec![one])).unwrap()["ids"][0].as_i64().unwrap();
        assert!(told());
        let patch = |ids: Vec<i64>, p: serde_json::Value| {
            b.change(Change::Patch(Patch { ids, patch: p.as_object().unwrap().clone() }))
        };
        patch(vec![id], serde_json::json!({ "name": "B" })).unwrap();
        assert!(told());
        assert!(patch(vec![id], serde_json::json!({ "hz": 0 })).is_err());
        assert!(patch(vec![id + 1], serde_json::json!({ "name": "C" })).unwrap_err().starts_with("no such"));
        assert!(!told(), "a refused change moves nothing");
        b.change(Change::Group("G".into(), "H".into())).unwrap();
        assert!(told());
        let l = b.list().unwrap();
        assert_eq!((&l["bookmarks"][0]["name"], &l["bookmarks"][0]["group"]), (&"B".into(), &"H".into()));
        assert_eq!(l["version"], *b.version.borrow());
        let gone = b.change(Change::Delete(vec![id])).unwrap();
        assert_eq!(gone["deleted"][0]["name"], "B");
        assert!(told());
    }
}
