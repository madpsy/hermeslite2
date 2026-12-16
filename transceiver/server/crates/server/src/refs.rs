//! The award programmes' reference lists, fetched from their own sites and kept in the database: POTA's parks
//! (pota.app), SOTA's summits (sota.org.uk), WWFF's areas (wwff.co). The logbook offers them as a reference is
//! typed and shows each one's name; each list is fetched again monthly, as the reference implementation does.
//!
//! `GET /api/refs`: each list's state. `GET /api/refs/{prog}?q=US-00`: the references starting so (100 at most);
//! `GET /api/refs/{prog}/{ref}`: one. `POST /api/refs/fetch`: every list fetched now.

use crate::App;
use station::Db;
use station::refdir::Ref;
use std::sync::Arc;
use std::time::Duration;

pub const PROGS: [&str; 3] = ["pota", "sota", "wwff"];
const MONTH_MS: i64 = 30 * 86_400_000;
const DAY_MS: i64 = 86_400_000;
/// Fewer from a fetch: not the list (an error page, a cut download), and the one kept stays.
const MIN_REFS: usize = 10_000;

fn url(prog: &str) -> &'static str {
    match prog {
        "pota" => "https://pota.app/all_parks_ext.csv",
        "sota" => "https://storage.sota.org.uk/summitslist.csv",
        _ => "https://wwff.co/wwff-data/wwff_directory.csv",
    }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Info {
    pub count: usize,
    pub at_ms: i64,
    pub error: String,
}

fn key(prog: &str) -> String {
    format!("refs.{prog}_info")
}

pub fn info(db: &Db, prog: &str) -> Info {
    db.setting(&key(prog))
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default()
}

fn put_info(db: &Db, prog: &str, i: &Info) {
    db.set_setting(&key(prog), Some(&serde_json::to_string(i).unwrap_or_default()));
}

/// CSV's records: fields split at commas, a quoted field's commas, line breaks and doubled quotes its own.
pub fn csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                if !(row.len() == 1 && row[0].is_empty()) {
                    rows.push(std::mem::take(&mut row));
                }
                row.clear();
            }
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// A 6-character locator of a place.
pub fn locator(lat: f64, lon: f64) -> String {
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return String::new();
    }
    let (x, y) = ((lon + 180.0).min(359.999_999), (lat + 90.0).min(179.999_999));
    let a = |n: f64| (b'A' + n as u8) as char;
    let s = |n: f64| (b'a' + n as u8) as char;
    let d = |n: f64| (b'0' + n as u8) as char;
    [
        a(x / 20.0),
        a(y / 10.0),
        d((x % 20.0) / 2.0),
        d(y % 10.0),
        s((x % 2.0) * 12.0),
        s((y % 1.0) * 24.0),
    ]
    .iter()
    .collect()
}

/// "DD/MM/YYYY" as "YYYYMMDD" (comparable).
fn dmy(s: &str) -> String {
    let p: Vec<&str> = s.trim().split('/').collect();
    if p.len() == 3 {
        format!("{}{}{}", p[2], p[1], p[0])
    } else {
        String::new()
    }
}

/// A list's references, by programme, as its site publishes it (`today` YYYYMMDD: whether a summit is retired).
pub fn parse(prog: &str, text: &str, today: &str) -> Vec<Ref> {
    let rows = csv(text);
    let head = rows.iter().position(|r| {
        r.first()
            .is_some_and(|f| matches!(f.trim().to_ascii_lowercase().as_str(), "reference" | "summitcode"))
    });
    let Some(h) = head else { return Vec::new() };
    let names: Vec<String> = rows[h].iter().map(|f| f.trim().to_ascii_lowercase()).collect();
    let col = |n: &str| names.iter().position(|x| x == n);
    let get = |r: &Vec<String>, n: &str| {
        col(n)
            .and_then(|i| r.get(i))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let num = |r: &Vec<String>, n: &str| get(r, n).parse::<f64>().ok();
    let mut out = Vec::new();
    for r in &rows[h + 1..] {
        let reference = r.first().map(|s| s.trim().to_ascii_uppercase()).unwrap_or_default();
        if reference.is_empty() || reference.len() > 20 {
            continue;
        }
        let x = match prog {
            "pota" => Ref {
                name: get(r, "name"),
                place: get(r, "locationdesc"),
                grid: get(r, "grid"),
                active: get(r, "active") == "1",
                reference,
            },
            "sota" => {
                // (as the reference implementation: a summit's code has an association, "G/LD-001")
                if !reference.contains('/') {
                    continue;
                }
                let grid = match (num(r, "latitude"), num(r, "longitude")) {
                    (Some(la), Some(lo)) => locator(la, lo),
                    _ => String::new(),
                };
                let place = [get(r, "associationname"), get(r, "regionname")]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                let to = dmy(&get(r, "validto"));
                Ref {
                    name: get(r, "summitname"),
                    place,
                    grid,
                    active: to.is_empty() || to.as_str() >= today,
                    reference,
                }
            }
            _ => {
                let place = [get(r, "country"), get(r, "region")]
                    .into_iter()
                    .filter(|s| !s.is_empty() && s != "-")
                    .collect::<Vec<_>>()
                    .join(", ");
                let grid = get(r, "iarulocator");
                Ref {
                    name: get(r, "name"),
                    place,
                    grid: if grid == "-" { String::new() } else { grid },
                    active: get(r, "status").eq_ignore_ascii_case("active"),
                    reference,
                }
            }
        };
        out.push(x);
    }
    out
}

pub fn due(i: &Info, now_ms: i64) -> bool {
    i.count == 0 || now_ms - i.at_ms >= MONTH_MS
}

fn download(prog: &str) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let host = url(prog).split('/').nth(2).unwrap_or("").to_string();
    let mut r = agent.get(url(prog)).call().map_err(|e| match e {
        ureq::Error::StatusCode(c) => format!("{host} answered HTTP {c}"),
        ureq::Error::Timeout(_) => format!("{host} didn't answer in time"),
        ureq::Error::HostNotFound => format!("{host} not found (no DNS?)"),
        _ => format!("couldn't reach {host}"),
    })?;
    let b = r
        .body_mut()
        .with_config()
        .limit(96 << 20)
        .read_to_vec()
        .map_err(|_| "the download couldn't be read".to_string())?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// A list fetched now and kept, or the failure noted (the one kept before stays).
pub fn fetch(db: &Db, prog: &str) -> Result<Info, String> {
    let now = station::now_ms();
    let (d, _) = station::adif::date_time(now);
    let r = download(prog).and_then(|t| {
        let refs = parse(prog, &t, &d);
        if refs.len() < MIN_REFS {
            return Err(format!("it lists {} references: not the list", refs.len()));
        }
        db.refdir_replace(prog, &refs)?;
        Ok(Info {
            count: refs.len(),
            at_ms: now,
            error: String::new(),
        })
    });
    match &r {
        Ok(i) => put_info(db, prog, i),
        Err(e) => {
            let mut i = info(db, prog);
            i.error = e.clone();
            // (tried: again in a day)
            i.at_ms = now - MONTH_MS + DAY_MS;
            put_info(db, prog, &i);
        }
    }
    r
}

/// Kept fresh: checked a few minutes after start, then hourly; each list fetched when due.
pub fn start(app: Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(120)) => {}
            _ = stopping.wait_for(|s| *s) => return,
        }
        loop {
            for prog in PROGS {
                // (or none kept: a restored backup holds none)
                if due(&info(&app.log.db, prog), station::now_ms()) || app.log.db.refdir_count(prog) == 0 {
                    let db = app.log.db.clone();
                    match tokio::task::spawn_blocking(move || fetch(&db, prog)).await {
                        Ok(Ok(i)) => tracing::info!("references: {prog}: {} kept", i.count),
                        Ok(Err(e)) => tracing::warn!("references: {prog}: {e}"),
                        Err(_) => {}
                    }
                }
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(3600)) => {}
                _ = stopping.wait_for(|s| *s) => return,
            }
        }
    });
}

pub mod api {
    use super::*;
    use crate::logbook::api::may;
    use axum::Json;
    use axum::extract::{ConnectInfo, Path, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use std::collections::HashMap;
    use std::net::SocketAddr;

    fn prog_ok(p: &str) -> Result<&'static str, Response> {
        PROGS.into_iter().find(|x| *x == p).ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "no such list" })),
            )
                .into_response()
        })
    }

    pub async fn state(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        // (the count the database holds: none after a restore, until fetched again)
        let m: serde_json::Map<String, serde_json::Value> = PROGS
            .iter()
            .map(|p| {
                (
                    p.to_string(),
                    serde_json::to_value(Info {
                        count: app.log.db.refdir_count(p) as usize,
                        ..info(&app.log.db, p)
                    })
                    .unwrap_or_default(),
                )
            })
            .collect();
        Json(m).into_response()
    }

    pub async fn search(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(prog): Path<String>,
        Query(q): Query<HashMap<String, String>>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        let prog = match prog_ok(&prog) {
            Ok(p) => p,
            Err(r) => return r,
        };
        let query = q.get("q").cloned().unwrap_or_default();
        let db = app.log.db.clone();
        Json(
            tokio::task::spawn_blocking(move || db.refdir_search(prog, &query, 100))
                .await
                .unwrap_or_default(),
        )
        .into_response()
    }

    pub async fn one(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path((prog, reference)): Path<(String, String)>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        let prog = match prog_ok(&prog) {
            Ok(p) => p,
            Err(r) => return r,
        };
        match app.log.db.refdir_get(prog, &reference) {
            Some(x) => Json(x).into_response(),
            // (no list yet, as after a restore: not known, rather than not in it)
            None if app.log.db.refdir_count(prog) == 0 => (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "error": "no list yet" })),
            )
                .into_response(),
            None => (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "not in the list" })),
            )
                .into_response(),
        }
    }

    pub async fn fetch(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        let db = app.log.db.clone();
        let r = tokio::task::spawn_blocking(move || {
            PROGS
                .iter()
                .map(|p| (p.to_string(), super::fetch(&db, p).map_err(|e| e.to_string())))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        let m: serde_json::Map<String, serde_json::Value> = r
            .into_iter()
            .map(|(p, x)| {
                (
                    p,
                    match x {
                        Ok(i) => serde_json::to_value(i).unwrap_or_default(),
                        Err(e) => serde_json::json!({ "error": e }),
                    },
                )
            })
            .collect();
        Json(m).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_as_written() {
        let t = "a,\"b, c\",\"say \"\"hi\"\"\"\r\n\"multi\nline\",x\n\nlast,y";
        assert_eq!(
            csv(t),
            [
                vec!["a", "b, c", "say \"hi\""],
                vec!["multi\nline", "x"],
                vec!["last", "y"]
            ]
        );
    }

    #[test]
    fn locators_of_places() {
        assert_eq!(locator(44.31, -68.2034), "FN54vh");
        assert_eq!(locator(59.0908, -156.463), "BO19sc");
        assert_eq!(locator(54.4542, -3.2115), "IO84jk");
        assert_eq!(locator(91.0, 0.0), "");
    }

    #[test]
    fn each_programmes_list_as_published() {
        let pota = "\"reference\",\"name\",\"active\",\"entityId\",\"locationDesc\",\"latitude\",\"longitude\",\"grid\"\n\"US-0001\",\"Acadia National Park\",\"1\",\"291\",\"US-ME\",\"44.31\",\"-68.2034\",\"FN54vh\"\n\"US-0099\",\"Gone\",\"0\",\"291\",\"US-ME\",\"\",\"\",\"\"\n";
        let p = parse("pota", pota, "20261216");
        assert_eq!(
            p[0],
            Ref {
                reference: "US-0001".into(),
                name: "Acadia National Park".into(),
                place: "US-ME".into(),
                grid: "FN54vh".into(),
                active: true
            }
        );
        assert!(!p[1].active);
        let sota = "SOTA Summits List (Date=16/12/2026)\nSummitCode,AssociationName,RegionName,SummitName,AltM,AltFt,GridRef1,GridRef2,Longitude,Latitude,Points,BonusPoints,ValidFrom,ValidTo,ActivationCount,ActivationDate,ActivationCall\nG/LD-001,England,Lake District,Scafell Pike,978,3209,NY215072,,-3.2115,54.4542,10,3,01/07/2002,31/12/2099,500,01/12/2026,M9PSY\nG/LD-999,England,Lake District,Old,1,1,,,-3.2,54.4,1,0,01/07/2002,31/12/2020,0,,\n";
        let s = parse("sota", sota, "20261216");
        assert_eq!(
            s[0],
            Ref {
                reference: "G/LD-001".into(),
                name: "Scafell Pike".into(),
                place: "England, Lake District".into(),
                grid: "IO84jk".into(),
                active: true
            }
        );
        assert!(!s[1].active, "retired");
        let wwff = "reference,status,name,program,dxcc,state,county,continent,iota,iaruLocator,latitude,longitude,IUCNcat,validFrom,validTo,notes,lastMod,changeLog,reviewFlag,specialFlags,website,country,region,dxccEnum,qsoCount,lastAct\n3AFF-0001,active,\"Reserve sous-marine du Larvotto\",3AFF,3A,3A,3A,EU,-,JN33RR,43.74560,7.43761,\"Cat IV\",0000-00-00,0000-00-00,-,\"x\",\"a<br>\nb\",0,,https://x,Monaco,-,260,1404,2025-01-05\n";
        let w = parse("wwff", wwff, "20261216");
        assert_eq!(
            w,
            [Ref {
                reference: "3AFF-0001".into(),
                name: "Reserve sous-marine du Larvotto".into(),
                place: "Monaco".into(),
                grid: "JN33RR".into(),
                active: true
            }]
        );
        assert!(parse("pota", "<html>error</html>", "20261216").is_empty());
    }
}
