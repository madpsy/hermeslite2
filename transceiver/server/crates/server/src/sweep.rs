//! SWR sweeps for a `/ws/tx` session: the bands asked for, one after another. For each: the receive filters set to
//! the band's own, the band listened to for half a second, its frequencies moved clear of signals, then the
//! transmitter's sweep of it (`engine::sweep`, which has the limits). What was measured is kept in the database.

use crate::App;
use engine::sweep::{self, Event, How};
use engine::tx::TxCmd;
use engine::{Engine, ViewSink, ViewSpec};
use station::sweeps::{Band, Info, Point, Sweep};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use wire::pb;

static NEXT_ID: AtomicU32 = AtomicU32::new(1);
/// The relays, then this much heard (from the first line), at most this long waiting for one.
const RELAYS: Duration = Duration::from_millis(100);
const LISTEN: Duration = Duration::from_millis(400);
const LISTEN_MOST: Duration = Duration::from_millis(1_500);

/// The amateur bands and CB, as they're swept: lowest first.
fn bands() -> impl Iterator<Item = &'static str> {
    engine::oc::BANDS.iter().map(|b| b.0)
}

fn points(n: u32) -> usize {
    if n == 0 { sweep::POINTS } else { (n as usize).clamp(5, sweep::MAX_POINTS) }
}

/// Each band: what a sweep of it takes, or why it can't be.
pub fn plan(engine: &Engine, can_transmit: bool, n: u32) -> pb::SweepPlan {
    let cfg = engine.tx.config.lock().clone();
    let n = points(n);
    pb::SweepPlan {
        points: n as u32,
        refused: if can_transmit { String::new() } else { "this radio is receive only".into() },
        bands: bands()
            .map(|b| {
                let (lo, hi) = span(&cfg, b);
                match sweep::plan(&cfg, b, n) {
                    Ok(f) => pb::SweepBandPlan {
                        band: b.into(),
                        points: f.len() as u32,
                        seconds: sweep::seconds(f.len()),
                        lo_hz: lo,
                        hi_hz: hi,
                        refused: String::new(),
                    },
                    Err(e) => {
                        pb::SweepBandPlan { band: b.into(), refused: e, lo_hz: lo, hi_hz: hi, ..Default::default() }
                    }
                }
            })
            .collect(),
        filters: cfg.filter_board != engine::FilterBoard::None,
    }
}

/// Where transmitting is allowed in a band, first to last (its edges as they are).
fn span(cfg: &engine::TxConfig, band: &str) -> (f64, f64) {
    let s = sweep::segments(cfg, band);
    s.first().zip(s.last()).map_or((0.0, 0.0), |(a, b)| (a.0 - sweep::EDGE_HZ, b.1 + sweep::EDGE_HZ))
}

enum Stage {
    /// The filters set at the first; a view of the band from then, its loudest at each frequency kept.
    Listen {
        since: Instant,
        view: Option<(u32, Arc<ViewSink>)>,
        heard: Option<Instant>,
        first_hz: f64,
        hz_per: f64,
        db: Vec<f32>,
    },
    Measure,
}

struct Run {
    /// The page's id for it, and the transmitter's for the band on the air.
    id: u32,
    engine_id: u32,
    bands: Vec<Band>,
    planned: Vec<Vec<f64>>,
    at: usize,
    stage: Stage,
    info: Info,
}

pub struct Sweeps {
    run: Option<Run>,
    tx: UnboundedSender<Event>,
    pub rx: UnboundedReceiver<Event>,
}

impl Default for Sweeps {
    fn default() -> Self {
        let (tx, rx) = unbounded_channel();
        Sweeps { run: None, tx, rx }
    }
}

fn refused(id: u32, why: &str) -> pb::SweepState {
    pb::SweepState { id, state: "refused".into(), reason: why.into(), ..Default::default() }
}

fn band_pb(b: &Band, planned: usize) -> pb::SweepBand {
    pb::SweepBand {
        band: b.band.clone(),
        lo_hz: b.lo_hz,
        hi_hz: b.hi_hz,
        planned: planned as u32,
        done: b.done,
        note: b.note.clone(),
        parts: b.parts.iter().flat_map(|p| [p.0, p.1]).collect(),
        points: b
            .points
            .iter()
            .map(|p| pb::SweepPoint {
                freq_hz: p.hz,
                fwd_w: p.fwd_w,
                rev_w: p.rev_w,
                swr: p.swr,
                fwd_raw: p.fwd_raw,
                rev_raw: p.rev_raw,
                zero_raw: p.zero_raw,
            })
            .collect(),
    }
}

impl Sweeps {
    /// This session's, of the radio it has now.
    pub fn listen(&self, engine: &Engine) {
        self.join(&engine.tx.sweeps);
    }

    /// (once, however often the session binds the same radio: each reading comes once)
    fn join(&self, to: &engine::tx::SweepEvents) {
        let mut l = to.lock();
        if !l.iter().any(|t| t.same_channel(&self.tx)) {
            l.push(self.tx.clone());
        }
    }

    /// A page asks for these bands.
    pub fn start(&mut self, engine: &Engine, can_transmit: bool, info: Info, m: &pb::SweepStart) -> pb::SweepState {
        if !can_transmit {
            return refused(m.id, "this radio is receive only");
        }
        if self.run.is_some() {
            return refused(m.id, "a sweep is running already");
        }
        {
            let s = engine.tx.status.lock();
            if s.ptt || s.tune || s.keyed || s.sweep {
                return refused(m.id, "the transmitter is in use");
            }
        }
        let cfg = engine.tx.config.lock().clone();
        let n = points(m.points);
        // (in the bands' own order, each once)
        let (mut list, mut planned) = (Vec::new(), Vec::new());
        for b in bands().filter(|b| m.bands.iter().any(|x| x == b)) {
            match sweep::plan(&cfg, b, n) {
                Ok(f) => {
                    let (lo_hz, hi_hz) = span(&cfg, b);
                    let parts =
                        sweep::segments(&cfg, b).iter().map(|s| (s.0 - sweep::EDGE_HZ, s.1 + sweep::EDGE_HZ)).collect();
                    list.push(Band { band: b.into(), lo_hz, hi_hz, parts, ..Default::default() });
                    planned.push(f);
                }
                Err(e) => return refused(m.id, &format!("{b}: {e}")),
            }
        }
        if list.is_empty() {
            return refused(m.id, "no band chosen");
        }
        tracing::info!(
            "SWR sweep: {} ({n} points a band)",
            list.iter().map(|b| b.band.as_str()).collect::<Vec<_>>().join(", ")
        );
        let stage = hear(engine, &planned[0]);
        self.run = Some(Run { id: m.id, engine_id: 0, bands: list, planned, at: 0, stage, info });
        self.state("listening")
    }

    fn state(&self, state: &str) -> pb::SweepState {
        let Some(r) = &self.run else { return Default::default() };
        pb::SweepState {
            id: r.id,
            state: state.into(),
            band: r.bands[r.at].band.clone(),
            update: Some(band_pb(&r.bands[r.at], r.planned[r.at].len())),
            ..Default::default()
        }
    }

    /// Listening: when it has heard enough, the band's sweep started. (Several times a second.)
    pub fn tick(&mut self, engine: &Engine) -> Option<pb::SweepState> {
        let r = self.run.as_mut()?;
        let Stage::Listen { since, view, heard, first_hz, hz_per, db } = &mut r.stage else { return None };
        if since.elapsed() < RELAYS {
            return None;
        }
        let b = &r.bands[r.at];
        let (_, sink) = view.get_or_insert_with(|| {
            static NEXT_VIEW: AtomicU32 = AtomicU32::new(40_000);
            let id = engine.new_id(&NEXT_VIEW);
            let sink = ViewSink::new(Default::default());
            let span_hz = (b.hi_hz - b.lo_hz) * 1.1 + 5_000.0;
            let spec = ViewSpec {
                center_hz: (b.lo_hz + b.hi_hz) / 2.0,
                span_hz,
                width_px: 2_000,
                line_rate: 20,
                peak: true,
                allow_ddc: true,
            };
            engine.set_view(id, spec, sink.clone());
            (id, sink)
        });
        if let Some(l) = sink.line.lock().take() {
            // (a view that changes its source on the way starts again)
            if (l.first_px_hz, l.hz_per_px, l.db.len()) != (*first_hz, *hz_per, db.len()) {
                (*first_hz, *hz_per, *db) = (l.first_px_hz, l.hz_per_px, l.db.clone());
            } else {
                db.iter_mut().zip(&l.db).for_each(|(a, b)| *a = a.max(*b));
            }
            heard.get_or_insert_with(Instant::now);
        }
        if heard.is_none_or(|t| t.elapsed() < LISTEN) && since.elapsed() < LISTEN_MOST {
            return None;
        }
        let cfg = engine.tx.config.lock().clone();
        let (freqs, busy) = sweep::clear(&cfg, &b.band, &r.planned[r.at], *first_hz, *hz_per, db);
        let moved = freqs.iter().zip(&r.planned[r.at]).filter(|(a, b)| a != b).count();
        tracing::info!(
            "SWR sweep: {}: {} frequencies, {moved} moved clear of signals, {busy} with nothing clear near them",
            b.band,
            freqs.len()
        );
        if let Some((id, _)) = view.take() {
            engine.delete_view(id);
        }
        r.planned[r.at] = freqs.clone();
        r.engine_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        r.stage = Stage::Measure;
        let _ = engine.tx.cmd.send(TxCmd::Renew);
        let _ = engine.tx.cmd.send(TxCmd::Sweep(sweep::Req { id: r.engine_id, band: b.band.clone(), freqs }));
        Some(self.state("measuring"))
    }

    /// What the transmitter says: a frequency measured, or the band over (and the next one begun, or all of it kept).
    pub fn event(&mut self, app: &App, engine: &Engine, e: Event) -> Option<pb::SweepState> {
        let r = self.run.as_mut()?;
        match e {
            Event::Point { id, point: p } if id == r.engine_id => {
                r.bands[r.at].points.push(Point {
                    hz: p.freq_hz,
                    fwd_w: p.fwd_w,
                    rev_w: p.rev_w,
                    swr: p.swr,
                    fwd_raw: p.fwd_raw,
                    rev_raw: p.rev_raw,
                    zero_raw: p.zero_raw,
                });
                Some(self.state("measuring"))
            }
            Event::Ended { id, how, level_db } if id == r.engine_id => {
                let b = &mut r.bands[r.at];
                let (text, stop) = match how {
                    How::Done => {
                        b.done = true;
                        (summary(b, level_db), None)
                    }
                    How::Band(why) => {
                        b.note = why.clone();
                        (why, None)
                    }
                    How::Stopped(why) => {
                        b.note = why.clone();
                        (why.clone(), Some(why))
                    }
                };
                tracing::info!("SWR sweep: {}: {text}", b.band);
                if stop.is_none() && r.at + 1 < r.bands.len() {
                    r.at += 1;
                    r.stage = hear(engine, &r.planned[r.at]);
                    return Some(self.state("listening"));
                }
                Some(self.finish(app, engine, stop))
            }
            _ => None,
        }
    }

    /// Over: the filters as they were, what was measured kept.
    fn finish(&mut self, app: &App, engine: &Engine, stopped: Option<String>) -> pb::SweepState {
        let mut last = self.state(if stopped.is_some() { "stopped" } else { "done" });
        let Some(r) = self.run.take() else { return last };
        if let Stage::Listen { view: Some((id, _)), .. } = r.stage {
            engine.delete_view(id);
        }
        let _ = engine.tx.cmd.send(TxCmd::SweepListen(None));
        last.reason = stopped.unwrap_or_default();
        if r.bands.iter().any(|b| !b.points.is_empty()) {
            match app.station.db().sweep_put(&Sweep { info: r.info, bands: r.bands }) {
                Ok(id) => last.saved = id,
                Err(e) => tracing::warn!("SWR sweep: not kept: {e}"),
            }
        }
        last
    }

    /// The page says stop (or the session goes, or its radio). On the air, the transmitter's end of it follows (`event`).
    pub fn stop(&mut self, app: &App, engine: &Engine, gone: bool) -> Option<pb::SweepState> {
        let r = self.run.as_ref()?;
        if matches!(r.stage, Stage::Measure) {
            let _ = engine.tx.cmd.send(TxCmd::SweepStop);
            if !gone {
                return None;
            }
        }
        Some(self.finish(app, engine, Some("stopped".into())))
    }
}

/// The receive filters as this band wants them, and then to listen.
fn hear(engine: &Engine, freqs: &[f64]) -> Stage {
    let _ = engine.tx.cmd.send(TxCmd::SweepListen(Some(freqs[freqs.len() / 2])));
    Stage::Listen { since: Instant::now(), view: None, heard: None, first_hz: 0.0, hz_per: 0.0, db: Vec::new() }
}

/// A band for the log.
fn summary(b: &Band, level_db: f32) -> String {
    let s: Vec<&Point> = b.points.iter().filter(|p| p.swr.is_some()).collect();
    let by = |a: &&&Point, b: &&&Point| a.swr.partial_cmp(&b.swr).unwrap_or(std::cmp::Ordering::Equal);
    let (Some(lo), Some(hi)) = (s.iter().min_by(by), s.iter().max_by(by)) else { return "no readings".into() };
    let avg = |f: fn(&Point) -> f32| b.points.iter().map(f).sum::<f32>() / b.points.len() as f32 * 1e3;
    format!(
        "{} points, SWR {:.2} at {:.4} MHz to {:.2} at {:.4} MHz; forward {:.0} mW, reflected {:.1} mW (averages), level {level_db:.1} dB",
        b.points.len(),
        lo.swr.unwrap(),
        lo.hz / 1e6,
        hi.swr.unwrap(),
        hi.hz / 1e6,
        avg(|p| p.fwd_w),
        avg(|p| p.rev_w),
    )
}

/// The sweeps kept, for the pages: for whoever may use the station.
pub mod api {
    use crate::App;
    use crate::logbook::api::{err, may};
    use axum::Json;
    use axum::extract::{ConnectInfo, Path, Query, State};
    use axum::http::{HeaderMap, StatusCode, header};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;
    use std::sync::Arc;

    #[derive(serde::Deserialize, Default)]
    #[serde(default)]
    pub struct Of {
        mac: String,
    }

    #[derive(serde::Deserialize)]
    pub struct Name {
        name: String,
    }

    fn answer(r: Result<serde_json::Value, String>) -> Response {
        match r {
            Ok(v) => ([(header::CACHE_CONTROL, "no-store")], Json(v)).into_response(),
            Err(e) => err(if e.starts_with("no such") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST }, e),
        }
    }

    pub async fn list(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Query(q): Query<Of>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        answer(app.station.db().sweeps(&q.mac).map(|v| serde_json::json!(v)))
    }

    pub async fn get(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, false) {
            return r;
        }
        answer(
            app.station
                .db()
                .sweep(id)
                .and_then(|s| s.map(|s| serde_json::json!(s)).ok_or_else(|| "no such sweep".into())),
        )
    }

    pub async fn name(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
        Json(n): Json<Name>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        answer(app.station.db().sweep_name(id, &n.name).map(|()| serde_json::json!({ "ok": true })))
    }

    pub async fn delete(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
        Path(id): Path<i64>,
    ) -> Response {
        if let Err(r) = may(&app, peer, &h, true) {
            return r;
        }
        answer(app.station.db().sweep_delete(id).map(|()| serde_json::json!({ "ok": true })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_hears_each_reading_once_however_often_it_binds() {
        let radio = engine::tx::SweepEvents::default();
        let (mut a, b) = (Sweeps::default(), Sweeps::default());
        a.join(&radio);
        a.join(&radio);
        b.join(&radio);
        assert_eq!(radio.lock().len(), 2);
        for t in radio.lock().iter() {
            t.send(Event::Ended { id: 1, how: How::Done, level_db: 0.0 }).unwrap();
        }
        assert!(a.rx.try_recv().is_ok() && a.rx.try_recv().is_err());
    }

    #[test]
    fn a_band_for_the_log() {
        let p = |hz: f64, swr: Option<f32>| Point { hz, fwd_w: 0.05, rev_w: 0.001, swr, ..Default::default() };
        let b = Band {
            band: "40m".into(),
            points: vec![p(7e6, Some(2.0)), p(7.1e6, Some(1.2)), p(7.2e6, None)],
            ..Default::default()
        };
        assert_eq!(
            summary(&b, -10.4),
            "3 points, SWR 1.20 at 7.1000 MHz to 2.00 at 7.0000 MHz; forward 50 mW, reflected 1.0 mW (averages), level -10.4 dB"
        );
        assert_eq!(summary(&Band::default(), 0.0), "no readings");
        assert_eq!(
            (points(0), points(31), points(101), points(9_999), points(1)),
            (sweep::POINTS, 31, 101, sweep::MAX_POINTS, 5)
        );
    }
}
