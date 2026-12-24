//! Which bands should be open, and to where: the hfprop crate's prediction (Recommendation ITU-R P.533) for the page's
//! openings window, and the layers its map can show.
//!
//! `GET /api/prop/path?from=LAT,LNG&to=LAT,LNG&watts=W&antenna=A`: the path by the hour (UTC) and the band, the short
//! way and the long way round. `GET /api/prop/reach?from=LAT,LNG&watts=W&antenna=A&mode=M&hour=H`: every direction and
//! distance from a place at an hour, by the band. Both for this month and the sunspot number NOAA expects of it: a
//! monthly median, which knows nothing of today. The figure for how open a band is runs 0 to 100, for words, not odds
//! (hfprop's `openness`). Answers are worked out once and kept: a path takes about a millisecond on a PC, a map of
//! every direction 40 (four or five times that on a Raspberry Pi 4).
//!
//! `GET /api/prop/layer/{muf|aurora|absorption}`: what's measured now, fetched from its public feed only while a page
//! asks, and never more often than the feed changes. One that fails keeps what it said last, with why.
//!
//! Nothing about the station is sent anywhere.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use hfprop::{Antenna, Circuit, Link, ManMade, Method, Month, Place};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::App;
use crate::access::Level;

/// NOAA's prediction of the solar cycle, by the month: smoothed sunspot numbers.
const CYCLE: &str = "https://services.swpc.noaa.gov/json/solar-cycle/predicted-solar-cycle.json";
const CYCLE_EVERY: Duration = Duration::from_secs(24 * 3600);
/// After one that failed.
const CYCLE_RETRY: Duration = Duration::from_secs(30 * 60);
/// Sunspot numbers since 2015 are on a new scale; the ionosphere's maps were made on the old one.
const OLD_SCALE: f64 = 0.7;
/// The sunspot number when nobody says: about the middle of a cycle.
const TYPICAL: f64 = 60.0;

/// The bands P.533 covers (1.6 to 30 MHz), at the frequency each is worked out for (about where its FT8 is).
const BANDS: [(&str, f64); 10] = [
    ("160m", 1.84),
    ("80m", 3.573),
    ("60m", 5.357),
    ("40m", 7.074),
    ("30m", 10.136),
    ("20m", 14.074),
    ("17m", 18.1),
    ("15m", 21.074),
    ("12m", 24.915),
    ("10m", 28.074),
];

/// The modes, and the signal-to-noise ratio each needs, in 1 Hz (dB): FT8's -21 dB in 2 500 Hz; CW by ear; speech that
/// can be followed, not armchair copy.
const MODES: [(&str, f64); 3] = [("ft8", 13.0), ("cw", 24.0), ("ssb", 38.0)];

/// The other station, about whom nothing is known: a wire at 10 m, among houses.
const THEIRS: Antenna = Antenna::Wire(10.0);
const THEIR_NOISE: ManMade = ManMade::Residential;

/// The map's distances (km): the skip zone's edge finely, the rest coarsely.
const BEARINGS: usize = 72;
fn distances() -> Vec<f64> {
    (1..=16).map(|i| f64::from(i) * 250.0).chain((9..=39).map(|i| f64::from(i) * 500.0)).collect()
}

/// Answers kept.
const KEPT: usize = 64;

fn antenna(name: &str) -> Option<Antenna> {
    Some(match name {
        "wire5" => Antenna::Wire(5.0),
        "wire10" => Antenna::Wire(10.0),
        "wire20" => Antenna::Wire(20.0),
        "vertical" => Antenna::Vertical,
        "beam10" => Antenna::Beam(10.0),
        "beam20" => Antenna::Beam(20.0),
        _ => return None,
    })
}

/// "51.5,-0.1" as a place.
fn place(s: &str) -> Option<Place> {
    let (lat, lng) = s.split_once(',')?;
    let (lat, lng) = (lat.trim().parse::<f64>().ok()?, lng.trim().parse::<f64>().ok()?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lng)).then(|| Place::deg(lat, lng))
}

/// The sunspot number a prediction is for, and where it's from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Sunspots {
    /// Smoothed over a year, on the maps' scale.
    r12: f64,
    /// "noaa" (its prediction for the month), "flux" (worked out from today's solar flux), "typical" (nobody said).
    from: &'static str,
}

/// NOAA's prediction for a month ("2026-12"), on the old scale.
fn parse_cycle(text: &str, month: &str) -> Option<f64> {
    let all: Vec<Value> = serde_json::from_str(text).ok()?;
    let ssn = all.iter().find(|m| m["time-tag"] == month)?["predicted_ssn"].as_f64()?;
    (0.0..500.0).contains(&ssn).then(|| (ssn * OLD_SCALE).round())
}

/// The sunspot number that goes with a 10.7 cm flux (P.1239's relation, the other way round).
fn from_flux(flux: f64) -> f64 {
    ((-0.728 + (0.728f64.powi(2) + 4.0 * 0.00089 * (flux - 63.7).max(0.0)).sqrt()) / (2.0 * 0.00089)).round()
}

/// A feed's answer as the page has it: what it said last, when it was fetched, and why it couldn't be since.
#[derive(Clone, Default)]
struct Layer {
    tried: Option<Instant>,
    data: Option<Value>,
    fetched_ms: i64,
    error: Option<String>,
}

/// A layer's feed: how often it's asked, how old its data may be, and how it's read.
struct Feed {
    url: &'static str,
    every: Duration,
    stale: Duration,
    parse: fn(&str, i64) -> Result<Value, String>,
}

const FEEDS: [(&str, Feed); 3] = [
    // (measured every quarter of an hour)
    (
        "muf",
        Feed {
            url: "https://prop.kc2g.com/api/stations.json",
            every: Duration::from_secs(15 * 60),
            stale: Duration::from_secs(2 * 3600),
            parse: parse_muf,
        },
    ),
    (
        "aurora",
        Feed {
            url: "https://services.swpc.noaa.gov/json/ovation_aurora_latest.json",
            every: Duration::from_secs(10 * 60),
            stale: Duration::from_secs(2 * 3600),
            parse: parse_aurora,
        },
    ),
    (
        "absorption",
        Feed {
            url: "https://services.swpc.noaa.gov/text/drap_global_frequencies.txt",
            every: Duration::from_secs(5 * 60),
            stale: Duration::from_secs(3600),
            parse: parse_absorption,
        },
    ),
];
/// A feed that failed is asked again after this.
const LAYER_RETRY: Duration = Duration::from_secs(2 * 60);

#[derive(Default)]
pub struct Prop {
    /// NOAA's prediction as last fetched, and when it was last asked for.
    cycle: tokio::sync::Mutex<(Option<Instant>, Option<String>)>,
    month: Mutex<Option<Arc<Month>>>,
    kept: Mutex<HashMap<String, (Instant, Arc<String>)>>,
    layers: [tokio::sync::Mutex<Layer>; 3],
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn utc(ms: i64) -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(ms / 1000).unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
}

/// A page of text, or why there's none in words.
fn get(url: &str, limit: Duration) -> Result<String, String> {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(limit)).user_agent("hl2trx").build().into();
    let mut r = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(c) => format!("it answered HTTP {c}"),
        ureq::Error::Timeout(_) => "it didn't answer in time".into(),
        _ => "it can't be reached".to_string(),
    })?;
    r.body_mut().with_config().limit(8 << 20).read_to_string().map_err(|_| "its answer was cut short".into())
}

async fn fetch(url: String, secs: u64) -> Result<String, String> {
    tokio::task::spawn_blocking(move || get(&url, Duration::from_secs(secs)))
        .await
        .unwrap_or_else(|_| Err("the fetch failed".into()))
}

impl Prop {
    /// The sunspot number for the month of `ms`, `flux` (10.7 cm) for when NOAA's prediction can't be had.
    async fn sunspots(&self, url: &str, ms: i64, flux: Option<f64>) -> Sunspots {
        let t = utc(ms);
        let month = format!("{:04}-{:02}", t.year(), u8::from(t.month()));
        let mut cycle = self.cycle.lock().await;
        let have = cycle.1.as_deref().and_then(|c| parse_cycle(c, &month));
        let wait = if have.is_some() { CYCLE_EVERY } else { CYCLE_RETRY };
        if cycle.0.is_none_or(|at| at.elapsed() >= wait) {
            cycle.0 = Some(Instant::now());
            match fetch(url.into(), 5).await {
                // (an answer that doesn't have the month doesn't take the place of one that does)
                Ok(text) if parse_cycle(&text, &month).is_some() => cycle.1 = Some(text),
                Ok(_) => tracing::info!("the solar cycle's prediction: nothing for {month}"),
                Err(e) => tracing::info!("the solar cycle's prediction: {e}"),
            }
        }
        if let Some(r12) = cycle.1.as_deref().and_then(|c| parse_cycle(c, &month)) {
            return Sunspots { r12, from: "noaa" };
        }
        match flux.filter(|f| *f >= 60.0) {
            Some(f) => Sunspots { r12: from_flux(f), from: "flux" },
            None => Sunspots { r12: TYPICAL, from: "typical" },
        }
    }

    fn month(&self, month: usize, r12: f64) -> Arc<Month> {
        let mut last = self.month.lock();
        if let Some(m) = last.as_ref().filter(|m| m.month == month && m.r12 == r12) {
            return m.clone();
        }
        let m = Arc::new(Month::new(month, r12));
        *last = Some(m.clone());
        m
    }

    /// `key`'s answer, worked out if it isn't kept.
    async fn kept(self: &Arc<Self>, key: String, work: impl FnOnce(&Self) -> Value + Send + 'static) -> Response {
        if let Some((_, body)) = self.kept.lock().get(&key) {
            return answer(body.as_str().to_owned());
        }
        let me = self.clone();
        let Ok(body) = tokio::task::spawn_blocking(move || Arc::new(work(&me).to_string())).await else {
            return refuse(StatusCode::INTERNAL_SERVER_ERROR, "The prediction failed");
        };
        let mut kept = self.kept.lock();
        if kept.len() >= KEPT
            && let Some(oldest) = kept.iter().min_by_key(|(_, v)| v.0).map(|(k, _)| k.clone())
        {
            kept.remove(&oldest);
        }
        kept.insert(key, (Instant::now(), body.clone()));
        answer(body.as_str().to_owned())
    }

    /// A layer, its feed asked if it's time.
    async fn layer(&self, i: usize, url: &str, ms: i64) -> Value {
        let feed = &FEEDS[i].1;
        let mut l = self.layers[i].lock().await;
        let wait = if l.error.is_some() { LAYER_RETRY } else { feed.every };
        if l.tried.is_none_or(|at| at.elapsed() >= wait) {
            l.tried = Some(Instant::now());
            match fetch(url.into(), 20).await.and_then(|t| (feed.parse)(&t, ms)) {
                Ok(v) => *l = Layer { tried: l.tried, data: Some(v), fetched_ms: ms, error: None },
                Err(e) => {
                    tracing::info!("{} for the map: {e}", FEEDS[i].0);
                    l.error = Some(e);
                }
            }
        }
        // (data too old to be called now isn't shown at all)
        let at = l.data.as_ref().and_then(|d| d["atMs"].as_i64()).unwrap_or(0);
        let fresh = ms - at <= feed.stale.as_millis() as i64;
        let error = l.error.clone().or_else(|| (l.data.is_some() && !fresh).then(|| "it has nothing recent".into()));
        json!({ "data": l.data.as_ref().filter(|_| fresh), "fetchedMs": l.fetched_ms, "error": error })
    }
}

/// The path both ways round, by the hour and the band.
fn path(month: &Month, from: Place, to: Place, watts: f64, tx: Antenna) -> Value {
    let ways = [false, true].map(|long| {
        let circuit = Circuit::new(month, from, to, long, Method::Text);
        let hours: Vec<_> = (0..24).map(|ut| circuit.hour(ut)).collect();
        let mufs = |f: &dyn Fn(&hfprop::Hour) -> f64| -> Vec<f64> {
            hours.iter().map(|h| (f(h) * 10.0).round() / 10.0).collect()
        };
        let bands: Vec<Value> = BANDS
            .iter()
            .map(|&(_, mhz)| {
                let link =
                    |wanted_snr: f64| Link { watts, tx, rx: THEIRS, man_made: THEIR_NOISE, bandwidth: 1.0, wanted_snr };
                let open: serde_json::Map<String, Value> = MODES
                    .iter()
                    .map(|&(mode, wanted)| {
                        let by_hour: Vec<u8> =
                            hours.iter().map(|h| h.openness(mhz, &link(wanted)).round() as u8).collect();
                        (mode.to_string(), json!(by_hour))
                    })
                    .collect();
                let median: Vec<_> = hours.iter().map(|h| h.at(mhz, &link(0.0))).collect();
                json!({
                    "open": open,
                    // (the signal over the noise in 1 Hz, dB)
                    "snr": median.iter().map(|p| p.snr.map(f64::round)).collect::<Vec<_>>(),
                    "hops": median.iter().map(|p| p.hops).collect::<Vec<_>>(),
                    "up": median.iter().map(|p| p.elevation.map(|e| e.to_degrees().round())).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({
            "long": long,
            "km": circuit.route.km.round(),
            "deg": circuit.route.bearing().to_degrees().round() % 360.0,
            "muf": mufs(&|h| h.operational),
            // (what 90 % and 10 % of the days reach)
            "muf90": mufs(&|h| if h.muf > 0.0 { h.operational * h.muf90 / h.muf } else { 0.0 }),
            "muf10": mufs(&|h| if h.muf > 0.0 { h.operational * h.muf10 / h.muf } else { 0.0 }),
            "bands": bands,
        })
    });
    json!({ "ways": ways })
}

/// How open each band is in every direction at an hour: for each band, a byte (0 to 100) for each distance of each
/// bearing, in base64.
fn reach(month: &Month, from: Place, watts: f64, tx: Antenna, wanted_snr: f64, ut: usize) -> Value {
    let km = distances();
    let link = Link { watts, tx, rx: THEIRS, man_made: THEIR_NOISE, bandwidth: 1.0, wanted_snr };
    let mut open = vec![Vec::with_capacity(BEARINGS * km.len()); BANDS.len()];
    for b in 0..BEARINGS {
        let bearing = (b as f64 * 360.0 / BEARINGS as f64).to_radians();
        for &d in &km {
            let circuit = Circuit::new(month, from, from.towards(bearing, d), false, Method::Text);
            let hour = circuit.hour(ut);
            for (band, &(_, mhz)) in open.iter_mut().zip(&BANDS) {
                band.push(hour.openness(mhz, &link).round() as u8);
            }
        }
    }
    let coded: Vec<String> = open.iter().map(|b| base64::engine::general_purpose::STANDARD.encode(b)).collect();
    json!({ "hour": ut, "bearings": BEARINGS, "km": km, "open": coded })
}

/// The ionosondes' MUF for a 3 000 km hop, as prop.kc2g.com collects them.
fn parse_muf(text: &str, now: i64) -> Result<Value, String> {
    let bad = || "its answer couldn't be read".to_string();
    let all: Vec<Value> = serde_json::from_str(text).map_err(|_| bad())?;
    // (some figures are numbers in quotes)
    let number = |v: &Value| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|x| x.is_finite());
    let mut newest = 0;
    let mut out = Vec::new();
    let mut known = 0;
    for s in &all {
        let station = &s["station"];
        let (Some(lat), Some(lon), Some(name), Some(at)) = (
            number(&station["latitude"]),
            number(&station["longitude"]),
            station["name"].as_str(),
            s["time"].as_str().and_then(iso_ms),
        ) else {
            continue;
        };
        known += 1;
        // (a confidence of -1 is one not given; what's doubtful isn't shown)
        let sure = number(&s["cs"]).is_none_or(|c| c < 0.0 || c >= 30.0);
        let muf = number(&s["mufd"]).filter(|m| (1.0..=100.0).contains(m));
        if let Some(muf) = muf
            && sure
            && now - at <= 2 * 3600 * 1000
            && lat.abs() <= 90.0
        {
            newest = newest.max(at);
            let round = |x: f64| (x * 10.0).round() / 10.0;
            out.push(json!({
                "name": name.chars().take(60).collect::<String>(),
                "lat": lat,
                "lon": (lon + 180.0).rem_euclid(360.0) - 180.0,
                "muf": round(muf),
                "fof2": number(&s["fof2"]).map(round),
                "atMs": at,
            }));
        }
    }
    if known == 0 {
        return Err(bad());
    }
    if out.is_empty() {
        return Err("no ionosonde has reported in the last two hours".into());
    }
    Ok(json!({ "atMs": newest, "stations": out }))
}

/// "2026-12-24T13:15:01" (or with a Z) as Unix ms.
fn iso_ms(s: &str) -> Option<i64> {
    let f = time::macros::format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]");
    let t = time::PrimitiveDateTime::parse(s.get(..19)?, &f).ok()?;
    Some(t.assume_utc().unix_timestamp() * 1000)
}

/// OVATION's aurora: the chance of seeing it overhead (%), 2° of longitude by 1° of latitude, from 0° E and the South
/// Pole, a byte each.
fn parse_aurora(text: &str, _now: i64) -> Result<Value, String> {
    let bad = || "its answer couldn't be read".to_string();
    #[derive(Deserialize)]
    struct Ovation {
        #[serde(rename = "Forecast Time")]
        at: String,
        coordinates: Vec<[f64; 3]>,
    }
    let o: Ovation = serde_json::from_str(text).map_err(|_| bad())?;
    let at = iso_ms(&o.at).ok_or_else(bad)?;
    let mut grid = vec![0u8; 180 * 181];
    let mut points = 0;
    for [lon, lat, chance] in o.coordinates {
        if !((0.0..360.0).contains(&lon) && (-90.0..=90.0).contains(&lat) && (0.0..=100.0).contains(&chance)) {
            continue;
        }
        points += 1;
        let cell = &mut grid[lon as usize / 2 * 181 + (lat + 90.0) as usize];
        *cell = (*cell).max(chance as u8);
    }
    // (part of a map isn't a quiet sky)
    if points < 60_000 {
        return Err(bad());
    }
    Ok(json!({ "atMs": at, "grid": base64::engine::general_purpose::STANDARD.encode(grid) }))
}

/// D-RAP: the highest frequency the D layer takes 1 dB from (MHz), by latitude and longitude.
fn parse_absorption(text: &str, _now: i64) -> Result<Value, String> {
    let bad = || "its answer couldn't be read".to_string();
    let stamp = text.lines().find_map(|l| l.split_once("Product Valid At :")).ok_or_else(bad)?.1.trim();
    // ("2026-12-24 13:21 UTC")
    let at = stamp.get(..16).and_then(|s| iso_ms(&format!("{}:00", s.replace(' ', "T")))).ok_or_else(bad)?;
    let numbers = |s: &str| s.split_whitespace().map(str::parse::<f64>).collect::<Result<Vec<_>, _>>();
    let mut lons: Option<Vec<f64>> = None;
    let mut rows: Vec<(f64, Vec<f64>)> = Vec::new();
    for l in text.lines().filter(|l| !l.starts_with('#') && !l.starts_with("---") && !l.trim().is_empty()) {
        if let Some((lat, row)) = l.split_once('|') {
            rows.push((lat.trim().parse().map_err(|_| bad())?, numbers(row).map_err(|_| bad())?));
        } else if lons.is_none() {
            lons = Some(numbers(l).map_err(|_| bad())?);
        }
    }
    let lons = lons.filter(|l| l.len() >= 2).ok_or_else(bad)?;
    let whole = rows.len() >= 2
        && rows
            .iter()
            .all(|(lat, r)| lat.abs() <= 90.0 && r.len() == lons.len() && r.iter().all(|x| (0.0..=100.0).contains(x)));
    if !whole {
        return Err(bad());
    }
    let most = rows.iter().flat_map(|r| &r.1).fold(0.0f64, |a, &b| a.max(b));
    let (lats, mhz): (Vec<f64>, Vec<Vec<f64>>) = rows.into_iter().unzip();
    Ok(json!({ "atMs": at, "lats": lats, "lons": lons, "mhz": mhz, "most": most }))
}

fn answer(body: String) -> Response {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], body).into_response()
}

fn refuse(code: StatusCode, why: &str) -> Response {
    (code, axum::Json(json!({ "error": why }))).into_response()
}

#[derive(Deserialize)]
pub struct Asked {
    from: String,
    #[serde(default)]
    to: String,
    watts: f64,
    antenna: String,
    #[serde(default)]
    mode: String,
    hour: Option<usize>,
}

impl Asked {
    /// Where from, the power and the antenna; or what's wrong.
    fn station(&self) -> Result<(Place, f64, Antenna), &'static str> {
        let from = place(&self.from).ok_or("No such place to start from")?;
        let watts = Some(self.watts).filter(|w| (0.001..=5000.0).contains(w)).ok_or("The power is 1 mW to 5 kW")?;
        Ok((from, watts, antenna(&self.antenna).ok_or("No such antenna")?))
    }
}

/// What every answer says of itself.
fn head(month: usize, sun: Sunspots) -> Value {
    let bands: Vec<Value> = BANDS.iter().map(|(name, mhz)| json!({ "name": name, "mhz": mhz })).collect();
    json!({ "month": month + 1, "sunspots": sun, "bands": bands })
}

fn with(mut head: Value, rest: Value) -> Value {
    if let (Value::Object(h), Value::Object(r)) = (&mut head, rest) {
        h.extend(r);
    }
    head
}

type Peer = ConnectInfo<std::net::SocketAddr>;

/// For whoever may listen: it's work for the server, and asks others' feeds.
fn may(app: &App, ConnectInfo(peer): Peer, h: &HeaderMap) -> Result<(), Response> {
    if app.access.level(peer, h) < Level::Listen { Err(refuse(StatusCode::FORBIDDEN, "Sign in first")) } else { Ok(()) }
}

pub async fn path_api(State(app): State<Arc<App>>, peer: Peer, h: HeaderMap, Query(q): Query<Asked>) -> Response {
    if let Err(r) = may(&app, peer, &h) {
        return r;
    }
    let flux = app.solar.flux();
    app.prop.clone().path_answer(CYCLE, now_ms(), flux, q).await
}

pub async fn reach_api(State(app): State<Arc<App>>, peer: Peer, h: HeaderMap, Query(q): Query<Asked>) -> Response {
    if let Err(r) = may(&app, peer, &h) {
        return r;
    }
    let flux = app.solar.flux();
    app.prop.clone().reach_answer(CYCLE, now_ms(), flux, q).await
}

pub async fn layer_api(State(app): State<Arc<App>>, peer: Peer, h: HeaderMap, Path(name): Path<String>) -> Response {
    if let Err(r) = may(&app, peer, &h) {
        return r;
    }
    let Some(i) = FEEDS.iter().position(|f| f.0 == name) else {
        return refuse(StatusCode::NOT_FOUND, "No such layer");
    };
    answer(app.prop.layer(i, FEEDS[i].1.url, now_ms()).await.to_string())
}

impl Prop {
    async fn path_answer(self: Arc<Self>, cycle: &str, ms: i64, flux: Option<f64>, q: Asked) -> Response {
        let (from, watts, tx) = match q.station() {
            Ok(s) => s,
            Err(e) => return refuse(StatusCode::BAD_REQUEST, e),
        };
        let Some(to) = place(&q.to) else { return refuse(StatusCode::BAD_REQUEST, "No such place to go to") };
        let sun = self.sunspots(cycle, ms, flux).await;
        let month = usize::from(u8::from(utc(ms).month())) - 1;
        let key = format!("path {from:?} {to:?} {watts} {} {month} {sun:?}", q.antenna);
        self.kept(key, move |me| with(head(month, sun), path(&me.month(month, sun.r12), from, to, watts, tx))).await
    }

    async fn reach_answer(self: Arc<Self>, cycle: &str, ms: i64, flux: Option<f64>, q: Asked) -> Response {
        let (from, watts, tx) = match q.station() {
            Ok(s) => s,
            Err(e) => return refuse(StatusCode::BAD_REQUEST, e),
        };
        let Some(&(mode, wanted)) = MODES.iter().find(|m| m.0 == q.mode) else {
            return refuse(StatusCode::BAD_REQUEST, "No such mode");
        };
        // (now: the nearest hour)
        let ut = match q.hour {
            Some(h) if h < 24 => h,
            Some(_) => return refuse(StatusCode::BAD_REQUEST, "The hour is 0 to 23"),
            None => usize::from(utc(ms + 30 * 60 * 1000).hour()),
        };
        let sun = self.sunspots(cycle, ms, flux).await;
        let month = usize::from(u8::from(utc(ms).month())) - 1;
        let key = format!("reach {from:?} {watts} {} {mode} {ut} {month} {sun:?}", q.antenna);
        self.kept(key, move |me| with(head(month, sun), reach(&me.month(month, sun.r12), from, watts, tx, wanted, ut)))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const DEC_24: i64 = 1_798_070_400_000 + 13 * 3600 * 1000 + 25 * 60 * 1000;

    /// A web server of our own: what `say` answers (a status and a body), and how often it was asked.
    fn feed(say: impl Fn(usize) -> (u16, String) + Send + 'static) -> (String, Arc<AtomicUsize>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let n = asked.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let mut buf = [0u8; 4096];
                let k = s.read(&mut buf).unwrap_or(0);
                // (nothing of the station in what's sent)
                let sent = String::from_utf8_lossy(&buf[..k]).to_lowercase();
                assert!(sent.contains("user-agent: hl2trx\r\n"), "{sent}");
                let (code, body) = say(n.fetch_add(1, Ordering::SeqCst));
                let _ =
                    write!(s, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        (url, asked)
    }

    /// An address nobody answers at.
    fn nobody() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}/x", l.local_addr().unwrap())
    }

    fn cycle(ssn: f64) -> String {
        format!(
            r#"[{{"time-tag": "2026-11", "predicted_ssn": 80.6, "predicted_f10.7": 120.9}}, {{"time-tag": "2026-12", "predicted_ssn": {ssn}, "predicted_f10.7": 121.0}}]"#
        )
    }

    async fn body(r: Response) -> (StatusCode, Value) {
        let code = r.status();
        let b = axum::body::to_bytes(r.into_body(), 32 << 20).await.unwrap();
        (code, serde_json::from_slice(&b).unwrap())
    }

    fn asked(from: &str, to: &str, mode: &str, hour: Option<usize>) -> Asked {
        let (from, to, mode) = (from.into(), to.into(), mode.into());
        Asked { from, to, watts: 100.0, antenna: "wire10".into(), mode, hour }
    }

    #[test]
    fn the_date_is_the_one_meant() {
        assert_eq!(utc(DEC_24).to_string(), "2026-12-24 13:25:00.0 +00:00:00");
        assert_eq!(iso_ms("2026-12-24T13:25:00Z"), Some(DEC_24));
        assert_eq!(iso_ms("2026-12-24"), None);
        assert_eq!(iso_ms("rubbish, rubbish, rubbish"), None);
    }

    #[test]
    fn places_and_antennas() {
        assert_eq!(place("51.5,-0.1"), Some(Place::deg(51.5, -0.1)));
        for bad in ["", "51.5", "91,0", "0,181", "x,y", "NaN,0", "inf,0"] {
            assert_eq!(place(bad), None, "{bad}");
        }
        for a in ["wire5", "wire10", "wire20", "vertical", "beam10", "beam20"] {
            assert!(antenna(a).is_some());
        }
        assert!(antenna("dish").is_none());
    }

    #[test]
    fn sunspots_as_predicted() {
        // (81 on the new scale is 57 on the maps')
        assert_eq!(parse_cycle(&cycle(80.9), "2026-12"), Some(57.0));
        assert_eq!(parse_cycle(&cycle(80.9), "2031-01"), None);
        assert_eq!(parse_cycle(&cycle(-1.0), "2026-12"), None);
        assert_eq!(parse_cycle("<html>", "2026-12"), None);
        // (P.1239: R12 = 100 is a flux of 145.4)
        assert_eq!(from_flux(145.4), 100.0);
        assert_eq!(from_flux(60.0), 0.0);
    }

    /// NOAA's number, asked for once a day; the flux when it's down or has nothing for the month, and nothing at all.
    #[tokio::test]
    async fn sunspots_with_noaa_up_and_down() {
        let p = Prop::default();
        let (url, n) = feed(|_| (200, cycle(80.9)));
        for _ in 0..3 {
            assert_eq!(p.sunspots(&url, DEC_24, Some(150.0)).await, Sunspots { r12: 57.0, from: "noaa" });
        }
        assert_eq!(n.load(Ordering::SeqCst), 1);
        for url in [nobody(), feed(|_| (500, "no".into())).0, feed(|_| (200, "[]".into())).0] {
            let p = Prop::default();
            assert_eq!(p.sunspots(&url, DEC_24, Some(145.4)).await, Sunspots { r12: 100.0, from: "flux" });
            assert_eq!(p.sunspots(&url, DEC_24, None).await, Sunspots { r12: TYPICAL, from: "typical" });
        }
    }

    /// The openings every operator knows: across the Atlantic in December, from London to New York.
    #[tokio::test]
    async fn a_path_by_the_hour_and_the_band() {
        let p = Arc::new(Prop::default());
        let (url, _) = feed(|_| (200, cycle(128.0)));
        let ask = || p.clone().path_answer(&url, DEC_24, None, asked("51.5,-0.1", "40.7,-74", "", None));
        let (code, v) = body(ask().await).await;
        assert_eq!(code, 200);
        assert_eq!((v["month"].as_i64(), v["sunspots"]["r12"].as_f64()), (Some(12), Some(90.0)));
        let (short, long) = (&v["ways"][0], &v["ways"][1]);
        assert_eq!((short["km"].as_f64(), short["deg"].as_f64()), (Some(5573.0), Some(288.0)));
        assert_eq!((long["km"].as_f64(), long["deg"].as_f64()), (Some(34457.0), Some(108.0)));
        let open = |band: &str, mode: &str, h: usize| {
            let i = BANDS.iter().position(|b| b.0 == band).unwrap();
            short["bands"][i]["open"][mode][h].as_u64().unwrap()
        };
        // 20 and 15 m in the afternoon, shut in the small hours; 40 and 80 m all night, shut at midday.
        assert!(open("20m", "ft8", 15) > 80 && open("15m", "ft8", 15) > 80);
        assert!(open("20m", "ft8", 6) < 15 && open("15m", "ft8", 3) < 15 && open("10m", "ft8", 22) < 15);
        assert!(open("40m", "ft8", 2) > 70 && open("80m", "ft8", 2) > 70);
        assert!(open("40m", "ft8", 14) < 15 && open("80m", "ft8", 13) < 15);
        // A weaker signal will do for FT8 than for CW, and for CW than for speech.
        for h in 0..24 {
            assert!(open("20m", "ft8", h) >= open("20m", "cw", h) && open("20m", "cw", h) >= open("20m", "ssb", h));
        }
        assert_eq!(short["muf"].as_array().unwrap().len(), 24);
        // The same again is the one kept.
        assert_eq!(body(ask().await).await.1, v);
        assert_eq!(p.kept.lock().len(), 1);
    }

    /// The skip zone: 20 m at noon is shut close by, open further out; 80 m the other way about.
    #[tokio::test]
    async fn the_reach_of_each_band() {
        let p = Arc::new(Prop::default());
        let url = nobody();
        let ask =
            |mode: &str, hour| p.clone().reach_answer(&url, DEC_24, Some(120.0), asked("51.5,-0.1", "", mode, hour));
        let (_, v) = body(ask("ft8", None).await).await;
        // (13:25 is nearest 13)
        assert_eq!((v["hour"].as_u64(), v["sunspots"]["from"].as_str()), (Some(13), Some("flux")));
        let km: Vec<f64> = serde_json::from_value(v["km"].clone()).unwrap();
        assert_eq!((km[0], km.last()), (250.0, Some(&19_500.0)));
        assert!(km.windows(2).all(|w| w[1] > w[0]));
        let band = |i: usize| {
            let b = base64::engine::general_purpose::STANDARD.decode(v["open"][i].as_str().unwrap()).unwrap();
            assert_eq!(b.len(), BEARINGS * km.len());
            assert!(b.iter().all(|x| *x <= 100));
            b
        };
        // Southwards (bearing 180): a byte for each distance.
        let south = |i: usize, d: f64| band(i)[36 * km.len() + km.iter().position(|k| *k == d).unwrap()];
        assert!(south(5, 250.0) < 15 && south(5, 2000.0) > 70, "{} {}", south(5, 250.0), south(5, 2000.0));
        assert!(south(1, 250.0) > 70 && south(1, 4000.0) < 15);
        assert_eq!(body(ask("ft8", Some(24)).await).await.0, 400);
        assert_eq!(body(ask("am", None).await).await.0, 400);
    }

    #[tokio::test]
    async fn what_cant_be_asked() {
        let p = Arc::new(Prop::default());
        let url = nobody();
        for (from, to, watts, ant) in [
            ("", "1,1", 100.0, "wire10"),
            ("1,1", "95,1", 100.0, "wire10"),
            ("1,1", "2,2", 0.0, "wire10"),
            ("1,1", "2,2", f64::NAN, "wire10"),
            ("1,1", "2,2", 1e9, "wire10"),
            ("1,1", "2,2", 100.0, "dish"),
        ] {
            let q = Asked { watts, antenna: ant.into(), ..asked(from, to, "", None) };
            let (code, v) = body(p.clone().path_answer(&url, DEC_24, None, q).await).await;
            assert!(code == 400 && v["error"].is_string(), "{from} {to} {watts} {ant}");
        }
        // (the same place, the antipode and a pole are all answered)
        for to in ["51.5,-0.1", "-51.5,179.9", "90,0"] {
            let (code, _) =
                body(p.clone().path_answer(&url, DEC_24, None, asked("51.5,-0.1", to, "", None)).await).await;
            assert_eq!(code, 200, "{to}");
        }
    }

    #[tokio::test]
    async fn no_more_answers_kept_than_there_is_room_for() {
        let p = Arc::new(Prop::default());
        for i in 0..KEPT + 5 {
            p.kept(format!("{i}"), move |_| json!(i)).await;
        }
        let kept = p.kept.lock();
        assert_eq!(kept.len(), KEPT);
        assert!(!kept.contains_key("0") && kept.contains_key(&format!("{}", KEPT + 4)));
    }

    /// Real answers, cut down to a few stations.
    const STATIONS: &str = r#"[
      {"time": "2026-03-19T22:10:05", "mufd": 28.827, "cs": 100.0, "fof2": 8.6, "station": {"longitude": "262.3", "name": "Austin, TX, USA", "latitude": "30.4"}},
      {"time": "2026-12-24T13:15:00", "mufd": 25.542, "cs": 95.0, "fof2": 7.14, "station": {"longitude": "23.5", "name": "Athens, Greece", "latitude": "38"}},
      {"time": "2026-12-24T13:15:00", "mufd": 16.171, "cs": 90.0, "fof2": 4.675, "station": {"longitude": "288.5", "name": "Millstone Hill, MA, USA", "latitude": "42.6"}},
      {"time": "2026-12-24T13:00:00", "mufd": 27.75, "cs": -1.0, "fof2": 7.5, "station": {"longitude": "12.5", "name": "Rome, Italy", "latitude": "41.9"}},
      {"time": "2026-12-24T13:15:01", "mufd": 24.393, "cs": 0.0, "fof2": 6.85, "station": {"longitude": "0.5", "name": "Roquetes, Spain", "latitude": "40.8"}},
      {"time": "2026-12-24T13:19:29", "mufd": null, "cs": 75.0, "fof2": null, "station": {"longitude": "19.2", "name": "Tromso, Norway", "latitude": "69.6"}}]"#;

    #[test]
    fn the_ionosondes() {
        let v = parse_muf(STATIONS, DEC_24).unwrap();
        let names: Vec<_> = v["stations"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
        // (not March's, nor the one that isn't sure, nor the one that hears nothing)
        assert_eq!(names, ["Athens, Greece", "Millstone Hill, MA, USA", "Rome, Italy"]);
        assert_eq!((v["stations"][1]["lon"].as_f64(), v["stations"][1]["muf"].as_f64()), (Some(-71.5), Some(16.2)));
        assert_eq!(v["atMs"], DEC_24 - 10 * 60 * 1000);
        assert_eq!(
            parse_muf(STATIONS, DEC_24 + 86_400_000).unwrap_err(),
            "no ionosonde has reported in the last two hours"
        );
        for bad in ["", "{}", "[]", "[1,2]", r#"[{"station": 5}]"#] {
            assert_eq!(parse_muf(bad, DEC_24).unwrap_err(), "its answer couldn't be read", "{bad}");
        }
    }

    fn ovation(points: usize) -> String {
        let all: Vec<String> = (0..360 * 181)
            .take(points)
            .map(|i| format!("[{}, {}, {}]", i / 181, i % 181 - 90, if i % 181 - 90 == 67 { 58 } else { 0 }))
            .collect();
        let all = all.join(", ");
        format!(
            r#"{{"Observation Time": "2026-12-24T13:18:00Z", "Forecast Time": "2026-12-24T13:58:00Z", "coordinates": [{all}]}}"#
        )
    }

    #[test]
    fn the_aurora() {
        let v = parse_aurora(&ovation(65_160), DEC_24).unwrap();
        let grid = base64::engine::general_purpose::STANDARD.decode(v["grid"].as_str().unwrap()).unwrap();
        assert_eq!((grid.len(), grid[10 * 181 + 157], grid[10 * 181 + 156]), (180 * 181, 58, 0));
        assert_eq!(v["atMs"], iso_ms("2026-12-24T13:58:00Z").unwrap());
        for bad in ["", "{}", &ovation(500), r#"{"Forecast Time": "soon", "coordinates": []}"#] {
            assert!(parse_aurora(bad, DEC_24).is_err());
        }
    }

    const DRAP: &str = "# DRAP Tabular Values
# Product Valid At : 2026-12-24 13:21 UTC
#
# Frequency (MHz) as a function of Latitude and Longitude
#
      -178 -174 -170
-------------------
 89 |  0.0  0.0  0.4
 -1 |  5.2  7.1  0.0
";

    #[test]
    fn the_absorption() {
        let v = parse_absorption(DRAP, DEC_24).unwrap();
        assert_eq!((v["lats"].clone(), v["lons"].clone()), (json!([89.0, -1.0]), json!([-178.0, -174.0, -170.0])));
        assert_eq!((v["mhz"][1][1].as_f64(), v["most"].as_f64()), (Some(7.1), Some(7.1)));
        assert_eq!(v["atMs"], iso_ms("2026-12-24T13:21:00").unwrap());
        for (from, to) in
            [("13:21 UTC", ""), (" 89 |  0.0  0.0  0.4", " 89 |  0.0  0.0"), ("7.1", "x"), ("7.1", "NaN"), ("-178", "")]
        {
            assert!(parse_absorption(&DRAP.replace(from, to), DEC_24).is_err(), "{from}");
        }
        assert!(parse_absorption("<html>down</html>", DEC_24).is_err());
    }

    /// A feed asked once however many pages look; down, what it said last stays with why; too old, it isn't shown.
    #[tokio::test]
    async fn a_layer_up_down_and_stale() {
        let p = Prop::default();
        let (url, n) = feed(|i| if i == 0 { (200, DRAP.into()) } else { (503, "sorry".into()) });
        let v = p.layer(2, &url, DEC_24).await;
        assert_eq!((v["data"]["most"].as_f64(), &v["error"]), (Some(7.1), &Value::Null));
        p.layer(2, &url, DEC_24).await;
        assert_eq!(n.load(Ordering::SeqCst), 1);
        // (its time come round)
        p.layers[2].lock().await.tried = Instant::now().checked_sub(Duration::from_secs(301));
        let v = p.layer(2, &url, DEC_24 + 301_000).await;
        assert_eq!((v["data"]["most"].as_f64(), v["error"].as_str()), (Some(7.1), Some("it answered HTTP 503")));
        assert_eq!(v["fetchedMs"], DEC_24);
        // (just failed: not asked again at once)
        p.layer(2, &url, DEC_24 + 302_000).await;
        assert_eq!(n.load(Ordering::SeqCst), 2);
        let v = p.layer(2, &url, DEC_24 + 2 * 3600 * 1000).await;
        assert_eq!((&v["data"], v["error"].as_str()), (&Value::Null, Some("it answered HTTP 503")));

        // Never up; and up, but with last week's data.
        let v = Prop::default().layer(0, &nobody(), DEC_24).await;
        assert_eq!((&v["data"], v["error"].as_str()), (&Value::Null, Some("it can't be reached")));
        let (url, _) = feed(|_| (200, DRAP.into()));
        let v = Prop::default().layer(2, &url, DEC_24 + 7 * 86_400_000).await;
        assert_eq!((&v["data"], v["error"].as_str()), (&Value::Null, Some("it has nothing recent")));
        let (url, _) = feed(|_| (200, "<html>maintenance</html>".into()));
        let v = Prop::default().layer(1, &url, DEC_24).await;
        assert_eq!(v["error"].as_str(), Some("its answer couldn't be read"));
    }
}
