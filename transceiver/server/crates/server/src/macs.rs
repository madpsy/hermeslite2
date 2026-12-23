//! A radio's MAC address changed from the Radios window (`hl2::eeprom`), while the station leaves that radio alone.
//! Hermes-Lites often ship with the same one, and two on a network clash. One change at a time.

use crate::App;
use hl2::eeprom::{self, Left, Step};
use hl2::flash;
use parking_lot::Mutex;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Job {
    pub radio: u32,
    pub radio_name: String,
    pub from: String,
    pub to: String,
    /// Its settings go with it (false: they stay for another radio with the old address).
    pub moves: bool,
    /// check, store, restart, done, failed
    pub stage: String,
    pub error: Option<String>,
    /// The new address is stored in the radio (a failure then is only of the restart).
    pub stored: bool,
    /// Where it came back.
    pub address: Option<String>,
    /// Where it was, when that's another address.
    pub was_at: Option<String>,
    pub warnings: Vec<String>,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
}

#[derive(Default)]
pub struct Macs {
    job: Mutex<Option<Job>>,
}

impl Macs {
    pub fn job(&self) -> Option<Job> {
        self.job.lock().clone()
    }

    fn set(&self, f: impl FnOnce(&mut Job)) {
        if let Some(j) = self.job.lock().as_mut() {
            f(j);
        }
    }

    fn fail(&self, e: String, stored: bool) {
        tracing::warn!("MAC address change: {e}");
        self.set(|j| {
            (j.stage, j.error, j.stored, j.ended_ms) = ("failed".into(), Some(e), stored, Some(station::now_ms()));
        });
    }
}

/// The address asked for: a Hermes-Lite's, and not one they ship with (which would clash again).
pub fn wanted(s: &str) -> Result<[u8; 6], String> {
    let mac = eeprom::mac_of(eeprom::parse_tail(s)?);
    if eeprom::is_shipped(&mac) {
        return Err(format!(
            "{} is the address Hermes-Lites ship with, the one that clashes: choose another",
            station::mac_string(&mac)
        ));
    }
    Ok(mac)
}

/// What holds radios' addresses in memory follows a change (the database has already).
pub fn follow(app: &Arc<App>) {
    let a = Arc::downgrade(app);
    app.station.on_mac_moved(move |from, to| {
        let Some(app) = a.upgrade() else { return };
        app.links.mac_moved(from, to);
        app.hpsdr.mac_moved(from, to);
        app.so2r.mac_moved(from, to);
        app.ctldevs.mac_moved(from, to);
    });
}

/// Start a change (the page has asked the user).
pub fn start(app: Arc<App>, radio: u32, mac: &str, moves: bool) -> Result<(), String> {
    let to = wanted(mac)?;
    let entry = app.station.radios().into_iter().find(|r| r.id == radio).ok_or("no such radio")?;
    if let Some(h) = entry.holder.as_ref().filter(|h| h.clients > 0) {
        return Err(format!("in use by {}: it must be released first", h.user));
    }
    {
        let mut j = app.macs.job.lock();
        if j.as_ref().is_some_and(|j| j.ended_ms.is_none()) {
            return Err("a change is already running: one radio at a time".into());
        }
        *j = Some(Job {
            radio,
            radio_name: entry.name.clone(),
            from: station::mac_string(&entry.mac),
            to: station::mac_string(&to),
            moves,
            stage: "check".into(),
            started_ms: station::now_ms(),
            ..Default::default()
        });
    }
    tracing::info!(
        "MAC address change: {} from {} to {}{}",
        entry.name,
        station::mac_string(&entry.mac),
        station::mac_string(&to),
        if moves { "" } else { " (its settings left for another radio with the old one)" }
    );
    std::thread::Builder::new()
        .name("mac".into())
        .spawn(move || run(app, radio, to, moves))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// The station's hold on the radio ends however the change does (nothing stored, unless `run` says otherwise).
struct Held<'a> {
    station: &'a station::Station,
    radio: u32,
    from: [u8; 6],
    to: [u8; 6],
    stored: bool,
    back: Option<(std::net::Ipv4Addr, hl2::proto::Reply)>,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.station.end_mac(self.radio, &self.from, &self.to, self.stored, self.back.take());
    }
}

fn run(app: Arc<App>, radio: u32, to: [u8; 6], moves: bool) {
    let macs = &app.macs;
    // (who's on the network now: another radio with either address)
    for _ in 0..30 {
        if !app.station.scanning() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    app.station.scan();
    let target = match app.station.begin_mac(radio, &to, moves) {
        Ok(t) => t,
        Err(e) => return macs.fail(e, false),
    };
    let mut held = Held { station: &app.station, radio, from: target.mac, to, stored: false, back: None };
    if !target.clock_dependents.is_empty() {
        let w = format!(
            "{} takes its clock from this radio: it loses it while this one restarts.",
            target.clock_dependents.join(", ")
        );
        macs.set(|j| j.warnings.push(w));
    }
    let mut link = match flash::UdpLink::new() {
        Ok(l) => l,
        Err(e) => return macs.fail(format!("a socket: {e}"), false),
    };
    // (a hold just released: its stream may take a moment to stop)
    for _ in 0..10 {
        match flash::discover(&mut link, target.ip) {
            Some(r) if r.kind == flash::TYPE_RUNNING => std::thread::sleep(Duration::from_millis(300)),
            _ => break,
        }
    }
    let result = eeprom::set_mac(&mut link, target.ip, target.mac, to, &mut |s| {
        let stage = match s {
            Step::Checking => "check",
            Step::Storing => "store",
            Step::Restarting => "restart",
        };
        macs.set(|j| j.stage = stage.into());
    });
    match result {
        Ok(a) => {
            held.back = Some((
                a.from,
                hl2::proto::Reply {
                    running: a.kind == flash::TYPE_RUNNING,
                    mac: a.mac,
                    gateware_major: a.gateware_major,
                    gateware_minor: a.gateware_minor,
                    radio_id: a.radio_id,
                    board_id: a.board_id,
                    receivers: a.receivers,
                    caps: a.caps,
                    response: 0,
                },
            ));
            held.stored = true;
            drop(held);
            app.station.scan();
            tracing::info!("MAC address change: back at {} as {}", a.from, station::mac_string(&a.mac));
            macs.set(|j| {
                (j.stage, j.stored, j.address) = ("done".into(), true, Some(a.from.to_string()));
                j.was_at = (a.from != target.ip).then(|| target.ip.to_string());
                j.ended_ms = Some(station::now_ms());
            });
        }
        Err(e) => {
            // (unsure: it may come back with the new address, so its settings wait for that)
            held.stored = e.left != Left::Unchanged;
            drop(held);
            app.station.scan();
            macs.fail(e.message, e.left == Left::Stored);
        }
    }
}

pub mod api {
    use crate::App;
    use crate::access::{self, Level};
    use axum::Json;
    use axum::extract::{ConnectInfo, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use serde::Deserialize;
    use std::net::SocketAddr;
    use std::sync::Arc;

    fn no(code: StatusCode, e: impl Into<String>) -> Response {
        (code, Json(serde_json::json!({ "error": e.into() }))).into_response()
    }

    /// The change running or last run.
    pub async fn job(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if app.access.level(peer, &h) < Level::Full {
            return no(StatusCode::FORBIDDEN, "sign in to change a radio's MAC address");
        }
        Json(serde_json::json!({ "job": app.macs.job() })).into_response()
    }

    #[derive(Deserialize)]
    pub struct Change {
        radio: u32,
        /// "xx:yy", or the whole address.
        mac: String,
        /// Its settings go with it.
        moves: bool,
    }

    pub async fn change(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Json(r): Json<Change>,
    ) -> Response {
        if app.access.level(peer, &h) < Level::Full {
            return no(StatusCode::FORBIDDEN, "sign in to change a radio's MAC address");
        }
        if !access::same_origin(&h) {
            return StatusCode::FORBIDDEN.into_response();
        }
        match super::start(app.clone(), r.radio, &r.mac, r.moves) {
            Ok(()) => Json(serde_json::json!({ "job": app.macs.job() })).into_response(),
            Err(e) => no(StatusCode::CONFLICT, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_that_clashes_isnt_taken() {
        assert_eq!(wanted("3f:16"), Ok([0, 0x1c, 0xc0, 0xa2, 0x3f, 0x16]));
        assert_eq!(wanted("00:1c:c0:a2:3f:16"), wanted("3F-16"));
        assert!(wanted("13:dd").unwrap_err().contains("the one that clashes"));
        assert!(wanted("13:df").is_err() && wanted("nonsense").is_err());
    }
}
