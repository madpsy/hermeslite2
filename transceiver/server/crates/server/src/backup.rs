//! Backup and restore of the whole station: the database (logbooks, sessions and their settings, radios, accounts and
//! their secrets, LoTW certificates, everything else kept) and the data folder's other files (the https certificate
//! authority, the radios' clock records, spot outboxes), but not what's downloaded again on demand (speech models).
//!
//! A backup is encrypted with a passphrase the operator gives (it holds every password and key the server keeps):
//! PBKDF2-HMAC-SHA256 makes an AES-256-GCM key; the file is a header, then the sealed, gzipped contents. A restore
//! asks for the same passphrase, checks the database inside is sound and this program's, says what it holds, and
//! when asked to go ahead stages it and restarts the server, which puts it in place as it opens the database; what it
//! replaced is kept beside it.
//!
//! `POST /api/backup` {passphrase}: the file. `POST /api/restore?go=0|1`, the file as the body, its passphrase in
//! `X-Backup-Passphrase` (base64): what it holds (go=0), or that, staged, and the server restarting (go=1).

use crate::App;
use aws_lc_rs::{aead, pbkdf2, rand};
use std::io::{Read, Write};
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const MAGIC: &[u8; 10] = b"HL2TRXBK\x00\x01";
const SALT: usize = 16;
const NONCE: usize = 12;
const HEADER: usize = MAGIC.len() + SALT + 4 + NONCE;
const ITERATIONS: u32 = 600_000;
/// The contents' own mark, inside the seal.
const INNER: &[u8; 8] = b"HL2TRXC1";
/// A file of the data folder bigger than this isn't kept in a backup.
pub const MAX_FILE: u64 = 32 << 20;
/// The largest backup taken back.
pub const MAX_BACKUP: usize = 1 << 30;
/// The shortest passphrase.
pub const MIN_PASSPHRASE: usize = 8;

/// What a backup holds besides the database: when it was made, by which version, from where.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Meta {
    pub created_ms: i64,
    pub version: String,
    pub host: String,
}

/// A backup's contents.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contents {
    pub meta: Meta,
    pub db: Vec<u8>,
    pub files: Vec<(String, Vec<u8>)>,
}

fn put(out: &mut Vec<u8>, name: &str, data: &[u8]) {
    out.extend_from_slice(&(name.len() as u32).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&(data.len() as u64).to_le_bytes());
    out.extend_from_slice(data);
}

/// The contents as bytes: the mark, then each part (its name's length, its name, its length, itself): "meta.json",
/// "db", then each file as "files/<its path>".
pub fn pack(c: &Contents) -> Vec<u8> {
    let mut out = INNER.to_vec();
    put(&mut out, "meta.json", &serde_json::to_vec(&c.meta).unwrap_or_default());
    put(&mut out, "db", &c.db);
    for (name, data) in &c.files {
        put(&mut out, &format!("files/{name}"), data);
    }
    out
}

pub fn unpack(b: &[u8]) -> Result<Contents, String> {
    let bad = || "the backup is damaged".to_string();
    let rest = b.strip_prefix(INNER.as_slice()).ok_or_else(bad)?;
    let mut at = 0usize;
    let mut c = Contents::default();
    let mut has_db = false;
    while at < rest.len() {
        let take = |at: &mut usize, n: usize| -> Result<&[u8], String> {
            let s = rest.get(*at..at.checked_add(n).ok_or_else(bad)?).ok_or_else(bad)?;
            *at += n;
            Ok(s)
        };
        let nl = u32::from_le_bytes(take(&mut at, 4)?.try_into().map_err(|_| bad())?) as usize;
        let name = std::str::from_utf8(take(&mut at, nl)?).map_err(|_| bad())?.to_string();
        let dl = u64::from_le_bytes(take(&mut at, 8)?.try_into().map_err(|_| bad())?) as usize;
        let data = take(&mut at, dl)?;
        match name.as_str() {
            "meta.json" => c.meta = serde_json::from_slice(data).map_err(|_| bad())?,
            "db" => {
                c.db = data.to_vec();
                has_db = true;
            }
            n => {
                let f = n.strip_prefix("files/").ok_or_else(bad)?;
                station::backup::safe_rel(f).ok_or_else(|| format!("the backup names a file {f:?}: refused"))?;
                c.files.push((f.to_string(), data.to_vec()));
            }
        }
    }
    if !has_db {
        return Err(bad());
    }
    Ok(c)
}

fn key(passphrase: &str, salt: &[u8], iterations: u32) -> Result<aead::LessSafeKey, String> {
    let mut k = [0u8; 32];
    let n = NonZeroU32::new(iterations).ok_or("the backup is damaged")?;
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, n, salt, passphrase.as_bytes(), &mut k);
    let u = aead::UnboundKey::new(&aead::AES_256_GCM, &k).map_err(|_| "no key".to_string())?;
    Ok(aead::LessSafeKey::new(u))
}

/// Contents sealed with a passphrase: the header (mark, salt, iterations, nonce; also what the seal covers), then the
/// gzipped contents sealed, with its tag.
pub fn seal(c: &Contents, passphrase: &str, iterations: u32) -> Result<Vec<u8>, String> {
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
    z.write_all(&pack(c)).map_err(|e| e.to_string())?;
    let mut body = z.finish().map_err(|e| e.to_string())?;
    let mut salt = [0u8; SALT];
    let mut nonce = [0u8; NONCE];
    rand::fill(&mut salt).map_err(|_| "no random numbers".to_string())?;
    rand::fill(&mut nonce).map_err(|_| "no random numbers".to_string())?;
    let mut head = MAGIC.to_vec();
    head.extend_from_slice(&salt);
    head.extend_from_slice(&iterations.to_be_bytes());
    head.extend_from_slice(&nonce);
    key(passphrase, &salt, iterations)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(&head[..]),
            &mut body,
        )
        .map_err(|_| "couldn't be sealed".to_string())?;
    head.extend_from_slice(&body);
    Ok(head)
}

/// A backup opened with its passphrase.
pub fn open(file: &[u8], passphrase: &str) -> Result<Contents, String> {
    if !file.starts_with(MAGIC) {
        return Err("not a backup of this program".into());
    }
    if file.len() < HEADER + 16 {
        return Err("the backup is cut short".into());
    }
    let (head, sealed) = file.split_at(HEADER);
    let salt = &head[MAGIC.len()..MAGIC.len() + SALT];
    let iterations = u32::from_be_bytes(
        head[MAGIC.len() + SALT..MAGIC.len() + SALT + 4]
            .try_into()
            .unwrap_or_default(),
    );
    if !(1_000..=10_000_000).contains(&iterations) {
        return Err("the backup is damaged".into());
    }
    let nonce: [u8; NONCE] = head[HEADER - NONCE..].try_into().map_err(|_| "the backup is damaged")?;
    let mut body = sealed.to_vec();
    let plain = key(passphrase, salt, iterations)?
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(head),
            &mut body,
        )
        .map_err(|_| "wrong passphrase, or the backup is damaged".to_string())?;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(&plain[..])
        .take(MAX_BACKUP as u64 * 4)
        .read_to_end(&mut out)
        .map_err(|_| "the backup is damaged".to_string())?;
    unpack(&out)
}

/// The data folder's files that go in a backup (by their paths in it, '/' between), the database's own aside.
pub fn files(dir: &Path, db_name: &str) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            let Ok(rel) = p.strip_prefix(dir) else { continue };
            if !station::backup::backed_up(rel, db_name) || ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                todo.push(p);
            } else if ft.is_file() && e.metadata().is_ok_and(|m| m.len() <= MAX_FILE) {
                let name = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                if let Ok(data) = std::fs::read(&p) {
                    out.push((name, data));
                }
            }
        }
    }
    out.sort();
    out
}

/// Whether the server is to start again as it stops (a restore staged).
static RESTART: AtomicBool = AtomicBool::new(false);
static RESTART_NOW: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub fn restart_asked() -> bool {
    RESTART.load(Ordering::SeqCst)
}

/// Resolves when a restart is asked for (the server then stops as it does for Ctrl-C).
pub async fn restart_wait() {
    if restart_asked() {
        return;
    }
    RESTART_NOW.notified().await;
}

fn ask_restart() {
    RESTART.store(true, Ordering::SeqCst);
    RESTART_NOW.notify_waiters();
    RESTART_NOW.notify_one();
}

/// Set in a restarted server's environment: no browser opened again.
pub const RESTARTED_ENV: &str = "HL2TRX_RESTARTED";

/// The server started again, as it was started (stopped first: its ports, radios and amplifiers let go). On Unix the
/// process becomes the new one (the same id: a service manager sees no change); elsewhere the new one is started and
/// this one ends.
pub fn restart_process() -> ! {
    let exe = std::env::current_exe().unwrap_or_else(|_| "hl2trx".into());
    let mut cmd = std::process::Command::new(&exe);
    cmd.args(std::env::args_os().skip(1)).env(RESTARTED_ENV, "1");
    tracing::warn!("restarting: {}", exe.display());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        tracing::error!("couldn't restart ({e}): start it again");
        std::process::exit(1);
    }
    #[cfg(not(unix))]
    {
        match cmd.spawn() {
            Ok(_) => std::process::exit(0),
            Err(e) => {
                tracing::error!("couldn't restart ({e}): start it again");
                std::process::exit(1);
            }
        }
    }
}

pub mod api {
    use super::*;
    use crate::logbook::api::err;
    use axum::Json;
    use axum::body::Bytes;
    use axum::extract::{ConnectInfo, Query, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use base64::Engine;
    use std::collections::HashMap;
    use std::net::SocketAddr;
    use std::sync::Arc;

    fn may(app: &App, peer: SocketAddr, h: &HeaderMap) -> Result<(), Response> {
        if app.access.level(peer, h) < crate::access::Level::Full {
            return Err(err(StatusCode::FORBIDDEN, "sign in to back up or restore"));
        }
        if !crate::access::same_origin(h) {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        Ok(())
    }

    fn passphrase_problem(p: &str) -> Option<String> {
        (p.chars().count() < MIN_PASSPHRASE).then(|| format!("a passphrase of {MIN_PASSPHRASE} or more characters"))
    }

    #[derive(serde::Deserialize)]
    pub struct Ask {
        passphrase: String,
    }

    pub async fn backup(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(a): Json<Ask>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h) {
            return r;
        }
        if let Some(p) = passphrase_problem(&a.passphrase) {
            return err(StatusCode::BAD_REQUEST, p);
        }
        let db = app.station.db().clone();
        let r = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, String), String> {
            let snap = db.snapshot()?;
            let name = db
                .path()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let files = db.dir().map(|d| files(&d, &name)).unwrap_or_default();
            let now = station::now_ms();
            let host = hostname();
            let meta = Meta {
                created_ms: now,
                version: env!("CARGO_PKG_VERSION").into(),
                host: host.clone(),
            };
            let n = files.len();
            let file = seal(&Contents { meta, db: snap, files }, &a.passphrase, ITERATIONS)?;
            let (d, t) = station::adif::date_time(now);
            tracing::info!("backup: made ({} bytes, the database and {n} files)", file.len());
            let host = host
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>();
            Ok((
                file,
                format!(
                    "hl2trx-{}{d}-{t}.hl2bak",
                    if host.is_empty() {
                        String::new()
                    } else {
                        format!("{host}-")
                    }
                ),
            ))
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        match r {
            Ok((file, name)) => (
                [
                    (header::CONTENT_TYPE, "application/octet-stream".to_string()),
                    (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
                    (header::CACHE_CONTROL, "no-store".to_string()),
                ],
                file,
            )
                .into_response(),
            Err(e) => err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("the backup couldn't be made: {e}"),
            ),
        }
    }

    pub async fn restore(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Query<HashMap<String, String>>,
        body: Bytes,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h) {
            return r;
        }
        let pass = h
            .get("x-backup-passphrase")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| base64::engine::general_purpose::STANDARD.decode(v.trim()).ok())
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default();
        if pass.is_empty() {
            return err(StatusCode::BAD_REQUEST, "the backup's passphrase");
        }
        let go = q.get("go").is_some_and(|v| v == "1");
        let db = app.station.db().clone();
        let r = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, String> {
            let c = open(&body, &pass)?;
            let s = station::backup::check(&c.db)?;
            if go {
                let path = db
                    .path()
                    .ok_or("this server keeps nothing (no database file): nothing to restore into")?
                    .to_path_buf();
                station::backup::stage(&path, &c.db, &c.files)?;
                let (d, t) = station::adif::date_time(c.meta.created_ms);
                tracing::warn!(
                    "restore: a backup made {d} {t} on {} staged: restarting to put it in place",
                    c.meta.host
                );
            }
            Ok(serde_json::json!({ "meta": c.meta, "summary": s, "files": c.files.len(), "restarting": go }))
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        match r {
            Ok(v) => {
                if go {
                    // (after the answer has gone)
                    tokio::spawn(async {
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                        ask_restart();
                    });
                }
                Json(v).into_response()
            }
            Err(e) => err(StatusCode::BAD_REQUEST, e),
        }
    }

    fn hostname() -> String {
        std::env::var("HOSTNAME")
            .ok()
            .or_else(|| std::env::var("COMPUTERNAME").ok())
            .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
            .or_else(|| {
                std::process::Command::new("hostname")
                    .output()
                    .ok()
                    .and_then(|o| String::from_utf8(o.stdout).ok())
            })
            .map(|h| h.trim().split('.').next().unwrap_or("").to_string())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contents() -> Contents {
        Contents {
            meta: Meta {
                created_ms: 1_800_000_000_000,
                version: "0.8.2".into(),
                host: "pi5b".into(),
            },
            db: b"SQLite format 3\0...".to_vec(),
            files: vec![("tls/ca.pem".into(), b"PEM".to_vec()), ("clock-1.txt".into(), vec![])],
        }
    }

    #[test]
    fn sealed_and_opened_with_its_passphrase_only() {
        let c = contents();
        let f = seal(&c, "correct horse", 1_000).unwrap();
        assert!(f.starts_with(MAGIC));
        assert!(
            !f.windows(3).any(|w| w == b"PEM"),
            "nothing readable without the passphrase"
        );
        assert_eq!(open(&f, "correct horse").unwrap(), c);
        assert!(open(&f, "correct horsE").unwrap_err().contains("wrong passphrase"));
        // any byte changed: refused
        for at in [3, MAGIC.len() + 1, HEADER - 1, HEADER + 5, f.len() - 1] {
            let mut g = f.clone();
            g[at] ^= 1;
            assert!(open(&g, "correct horse").is_err(), "{at}");
        }
        assert!(open(&f[..HEADER + 3], "correct horse").is_err());
        assert!(open(b"SQLite format 3\0", "x").unwrap_err().contains("not a backup"));
        // two seals of the same differ (their salt and nonce)
        assert_ne!(seal(&c, "correct horse", 1_000).unwrap(), f);
    }

    #[test]
    fn contents_packed_and_unpacked() {
        let c = contents();
        assert_eq!(unpack(&pack(&c)).unwrap(), c);
        let mut bad = pack(&Contents {
            files: vec![("../x".into(), vec![1])],
            ..c.clone()
        });
        assert!(unpack(&bad).unwrap_err().contains("refused"));
        bad.truncate(bad.len() - 1);
        assert!(unpack(&bad).is_err());
        let no_db = {
            let mut o = INNER.to_vec();
            put(&mut o, "meta.json", b"{}");
            o
        };
        assert!(unpack(&no_db).is_err());
    }

    #[test]
    fn the_data_folders_files_without_the_database_or_models() {
        let dir = std::env::temp_dir().join(format!("hl2trx-bkf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (p, b) in [
            ("hl2trx.db", "d"),
            ("hl2trx.db-wal", "w"),
            ("tls/ca.pem", "c"),
            ("whisper/m.bin", "m"),
            ("clock-1.txt", "k"),
            ("restore/db", "s"),
        ] {
            let f = dir.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b).unwrap();
        }
        let got: Vec<_> = files(&dir, "hl2trx.db").into_iter().map(|(n, _)| n).collect();
        assert_eq!(got, ["clock-1.txt", "tls/ca.pem"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
