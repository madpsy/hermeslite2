//! Spots to PSK Reporter (FT8, FT4, FST4, WSPR and FST4W) and WSPRnet (WSPR and FST4W), as the skimmer reports them, by the server.
//!
//! The decoders run in the pages; each page hands every cycle it decoded to the server as it was decoded
//! (`DigiSpots`: its raw decodes, none too), and the server does the rest: which session's station it is for (its
//! call and locator), whether that session reports at all (its settings), the radio's antenna, the station's own
//! calls (never reported, in any form), the skimmer's choice of spots, and the sending. Several pages may decode the
//! same receiver, and a page sends again what the server did not take (a dropped connection): a cycle is the same
//! cycle whichever page sends it, and each sender is reported once a cycle. WSPR's cycles are gathered for a while
//! (every page's), then written to WSPRnet's spool as the skimmer writes its decoders'; a page later still adds the
//! calls no page had given.

pub mod calls;
pub mod cty;
pub mod freedv;
pub mod fst4w;
pub mod psk;
#[cfg(test)]
mod psk_golden;
pub mod wsjtx;
pub mod wsjtxin;
pub mod wspr;
pub mod wsprnet;

use calls::{OwnCalls, extract_sender};
use cty::CtyDat;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wspr::Spot;

/// What PSK Reporter and WSPRnet show as the software.
pub const PROGRAM: &str = "HL2TRX";
/// A WSPR cycle's spots are gathered from every page this long after the last came, then spooled.
const GATHER: Duration = Duration::from_secs(20);
/// A cycle's senders are remembered this long (a page resending after a reconnect is not reported twice).
const SEEN_KEEP: Duration = Duration::from_secs(2 * 3600);
/// A cycle older than this when it comes is not reported (nor one in the future: a page's clock wrong).
const MAX_AGE_MS: i64 = 3600 * 1000;
pub(crate) const MAX_AHEAD_MS: i64 = 120 * 1000;
/// A station's PSK reporter idle this long, its queue sent, is closed.
const PSK_IDLE: Duration = Duration::from_secs(30 * 60);
/// The session setting (the page's engine/reporting.ts): {"psk": bool, "wsprnet": bool}, each on unless false.
pub const SETTINGS_KEY: &str = "hl2trx.reporting";

/// Who reports, and whether to each: the session's station, as the server reads it.
pub struct Station {
    pub call: String,
    pub locator: String,
    pub antenna: String,
    pub psk: bool,
    pub wsprnet: bool,
    /// The station's own calls (its call, and every session's on this server).
    pub own: OwnCalls,
}

impl Station {
    /// Whether it may report at all: a call and a locator PSK Reporter takes.
    pub fn complete(&self) -> bool {
        !self.call.is_empty() && psk::valid_locator(&self.locator)
    }
}

/// A session's settings: (PSK Reporter, WSPRnet), each on unless the session says false.
pub fn settings(json: Option<&str>) -> (bool, bool) {
    let v: serde_json::Value = json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    let on = |k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(true);
    (on("psk"), on("wsprnet"))
}

/// One decoder's cycle, as a page gives it.
#[derive(Clone, Debug)]
pub struct Cycle {
    /// "FT8", "FT4", "FT2", "FST4", "WSPR", "FST4W-120" (its period, s) or "JTTY".
    pub mode: String,
    pub dial_hz: f64,
    /// Its start, ms since 1970.
    pub period_ms: i64,
    /// FT8, FT4, FST4 and FST4W: each decode.
    pub ft: Vec<FtHeard>,
    /// WSPR: each decode's ALL_WSPR.TXT line.
    pub wspr: Vec<String>,
}

/// An FT8 or FT4 decode, as the page's decoder gave it.
#[derive(Clone, Debug)]
pub struct FtHeard {
    pub snr: i32,
    /// Its time offset, s.
    pub dt: f32,
    /// Its audio frequency, Hz above the dial.
    pub freq: f32,
    pub message: String,
    /// The decoder unsure of it (jt9's "?").
    pub low_confidence: bool,
    /// Its a-priori type (0: none).
    pub ap: u8,
}

/// A cycle as one, whichever page gives it: the reporter, the mode, the dial (to the Hz) and its start.
#[derive(Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
struct CycleKey {
    call: String,
    locator: String,
    mode: String,
    dial_hz: i64,
    period_ms: i64,
}

/// A WSPR cycle being gathered for WSPRnet.
struct Gather {
    call: String,
    grid: String,
    band: String,
    period_ms: i64,
    /// Every page's spots (the station's own calls out).
    spots: Vec<Spot>,
    /// Spots came since it was last spooled.
    open: bool,
    last: Instant,
    /// The calls spooled already, and how many files.
    written: HashSet<String>,
    files: u32,
}

#[derive(Default)]
struct Inner {
    psk: HashMap<(String, String, String), (psk::Reporter, Instant)>,
    seen: HashMap<CycleKey, (Instant, HashSet<String>)>,
    gather: BTreeMap<CycleKey, Gather>,
}

pub struct Reporting {
    /// The sessions' WSJT-X UDP broadcasters.
    pub udp: wsjtx::Udp,
    inner: Arc<Mutex<Inner>>,
    uploader: Arc<wsprnet::Uploader>,
    cty: Mutex<Option<Arc<CtyDat>>>,
    stop: Arc<AtomicBool>,
    /// (tests: spots given to PSK Reporter instead of sending them)
    #[cfg(test)]
    psk_sink: Mutex<Vec<(String, psk::Report)>>,
}

fn table(text: &str) -> Option<Arc<CtyDat>> {
    Some(CtyDat::parse(text)).filter(|c| c.entities() > 0).map(Arc::new)
}

impl Reporting {
    /// Another cty.dat, used from now on.
    pub fn set_cty(&self, text: &str) {
        *self.cty.lock().unwrap() = table(text);
    }

    /// The reporters, their WSPRnet spool in `spool`, and cty.dat's text (None: no WSPR spot is reportable, as the
    /// skimmer's without one).
    pub fn new(spool: PathBuf, cty: Option<&str>) -> Reporting {
        let inner: Arc<Mutex<Inner>> = Arc::default();
        let mut o = wsprnet::Options::new(PROGRAM, spool);
        o.on_upload = Some(Box::new(|r: wsprnet::UploadReport| {
            tracing::info!(
                "wsprnet: {} at {}: {} ({} of {} spots): {}",
                r.call,
                r.grid,
                r.outcome,
                r.added,
                r.offered,
                r.reply
            )
        }));
        let busy = inner.clone();
        o.decoders_busy = Some(Box::new(move || busy.lock().unwrap().gather.values().filter(|g| g.open).count()));
        let cty = cty.and_then(table);
        if cty.is_none() {
            tracing::warn!("reporting: no cty.dat: no WSPR spot can be reported (only calls it knows are)");
        }
        Reporting {
            udp: wsjtx::Udp::default(),
            inner,
            uploader: Arc::new(wsprnet::Uploader::new(o)),
            cty: Mutex::new(cty),
            stop: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            psk_sink: Mutex::default(),
        }
    }

    /// The threads: WSPRnet's uploads (a look at the spool every 10 s), and the gathered cycles spooled, idle PSK
    /// reporters closed, what is remembered aged (every 2 s).
    pub fn start(self: &Arc<Self>) {
        let up = self.uploader.clone();
        let stop = self.stop.clone();
        let _ = std::thread::Builder::new().name("wsprnet".into()).spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                up.pass(false);
                for _ in 0..100 {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
        let me = Arc::downgrade(self);
        let _ = std::thread::Builder::new().name("reporting".into()).spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(2));
                let Some(me) = me.upgrade() else { return };
                if me.stop.load(Ordering::SeqCst) {
                    return;
                }
                me.housekeep(Instant::now());
            }
        });
        // (the WSJT-X UDP broadcasters' heartbeats, every 15 s to the second; and the requests that come back, looked
        // for more often while a session takes them: a halt mustn't wait)
        let me = Arc::downgrade(self);
        let _ = std::thread::Builder::new().name("wsjtx-udp".into()).spawn(move || {
            const POLL: Duration = Duration::from_millis(50);
            let mut quick = false;
            loop {
                std::thread::sleep(if quick { POLL } else { Duration::from_millis(500) });
                let Some(me) = me.upgrade() else { return };
                if me.stop.load(Ordering::SeqCst) {
                    return;
                }
                me.udp.tick();
                quick = me.udp.poll();
            }
        });
        tracing::info!("reporting: WSPRnet's spool in {}", self.uploader.spool().display());
    }

    /// How reporting is going for a station (its call and locator): its PSK Reporter spots (every antenna's), and
    /// WSPRnet's uploads (the server's: one spool).
    pub fn status(&self, call: &str, locator: &str) -> serde_json::Value {
        let inner = self.inner.lock().unwrap();
        let mut psk: Option<psk::Stats> = None;
        for ((c, l, _), (r, _)) in &inner.psk {
            if c != call || l != locator {
                continue;
            }
            let s = r.stats();
            let t = psk.get_or_insert_with(Default::default);
            t.sent += s.sent;
            t.packets += s.packets;
            t.duplicates += s.duplicates;
            t.queued += s.queued;
            t.send_errors += s.send_errors;
            if s.last_packet > t.last_packet {
                t.last_packet = s.last_packet;
            }
            if !s.last_error.is_empty() {
                t.last_error = s.last_error;
            }
        }
        drop(inner);
        let w = self.uploader.status();
        serde_json::json!({
            "psk": psk.map(|s| serde_json::json!({
                "sent": s.sent, "packets": s.packets, "duplicates": s.duplicates, "queued": s.queued,
                "send_errors": s.send_errors, "last_packet": s.last_packet, "last_error": s.last_error,
            })),
            "wsprnet": {
                "uploads": w.uploads, "offered": w.spots_offered, "added": w.spots_added, "rejected": w.spots_rejected,
                "waiting": w.waiting_spots, "network_errors": w.network_errors, "last_reply": w.last_reply,
                "last_at": w.last_at, "last_error": w.last_error,
            },
        })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.udp.stop();
        let all: Vec<_> = self.inner.lock().unwrap().psk.drain().collect();
        drop(all); // (each reporter's thread stopped)
    }

    /// A page's cycle for a station: reported as the session says. Returns at once (the sending is the threads').
    pub fn submit(&self, st: &Station, c: &Cycle) {
        if !st.complete() || !(st.psk || st.wsprnet) || !c.dial_hz.is_finite() || c.dial_hz <= 0.0 {
            return;
        }
        let now_ms = station::db::now_ms();
        if c.period_ms < now_ms - MAX_AGE_MS || c.period_ms > now_ms + MAX_AHEAD_MS {
            return;
        }
        let key = CycleKey {
            call: st.call.clone(),
            locator: st.locator.clone(),
            mode: c.mode.clone(),
            dial_hz: c.dial_hz.round() as i64,
            period_ms: c.period_ms,
        };
        match c.mode.as_str() {
            "FT8" | "FT4" | "FT2" | "FST4" => {
                if st.psk {
                    let reports = ft_reports(st, c);
                    self.to_psk(st, &key, reports);
                }
            }
            "WSPR" => {
                let spots = c.wspr.iter().filter_map(|l| wspr::parse_all_wspr(l)).collect();
                self.beacons(st, &key, c, spots, "WSPR", 120);
            }
            "JTTY" => {
                if st.psk {
                    let reports = jtty_reports(st, c);
                    self.to_psk(st, &key, reports);
                }
            }
            "JS8" if st.psk => {
                let reports = js8_reports(st, c);
                self.to_psk(st, &key, reports);
            }
            m => {
                if let Some(period_s) = fst4w::period(m) {
                    self.beacons(st, &key, c, fst4w::spots(c, period_s), "FST4W", period_s);
                }
            }
        }
    }

    /// Spots to the station's PSK reporter, those of senders this cycle gave it already left out.
    fn to_psk(&self, st: &Station, key: &CycleKey, reports: Vec<psk::Report>) {
        if reports.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap();
        let now = Instant::now();
        let seen = &mut inner.seen.entry(key.clone()).or_insert_with(|| (now, HashSet::new())).1;
        let fresh: Vec<psk::Report> = reports.into_iter().filter(|r| seen.insert(r.call.clone())).collect();
        if fresh.is_empty() {
            return;
        }
        #[cfg(test)]
        {
            self.psk_sink.lock().unwrap().extend(fresh.into_iter().map(|r| (st.antenna.clone(), r)));
        }
        #[cfg(not(test))]
        {
            let id = (st.call.clone(), st.locator.clone(), st.antenna.clone());
            let entry = inner.psk.entry(id).or_insert_with(|| {
                let mut r = psk::Reporter::new(psk::Options::new(&st.call, &st.locator, PROGRAM, &st.antenna));
                r.start();
                (r, now)
            });
            entry.1 = now;
            for r in &fresh {
                entry.0.submit(r);
            }
        }
    }

    /// WSPR's and FST4W's cycles.
    fn beacons(&self, st: &Station, key: &CycleKey, c: &Cycle, spots: Vec<Spot>, mode: &str, period_s: u32) {
        // The station's own call (it heard itself transmit): nowhere.
        let spots: Vec<Spot> = spots.into_iter().filter(|s| !st.own.has(&s.call)).collect();
        let cty = self.cty.lock().unwrap().clone();
        let cty = cty.as_deref();
        if st.wsprnet {
            let band = station::adif::band_of(c.dial_hz);
            let band = if band.is_empty() { format!("{}", key.dial_hz / 1000) } else { band.to_string() };
            let mut inner = self.inner.lock().unwrap();
            let g = inner.gather.entry(key.clone()).or_insert_with(|| Gather {
                call: st.call.clone(),
                grid: st.locator.clone(),
                band: format!("{band}_{period_s}"),
                period_ms: c.period_ms,
                spots: vec![],
                open: true,
                last: Instant::now(),
                written: HashSet::new(),
                files: 0,
            });
            g.spots.extend(spots.iter().cloned());
            g.open = true;
            g.last = Instant::now();
        }
        if st.psk {
            // PSK Reporter, the map and the page one a call and mode.
            let at = c.period_ms.div_euclid(1000);
            let reports = wspr::best_per_call_and_mode(&spots)
                .into_iter()
                .filter(|s| wspr::for_pskreporter(s, cty))
                .map(|s| psk::Report {
                    call: s.call.clone(),
                    locator: s.grid.clone(),
                    snr: s.snr,
                    freq_hz: (s.freq_mhz * 1e6).round() as u64,
                    at,
                    mode: mode.into(),
                })
                .collect();
            self.to_psk(st, key, reports);
        }
    }

    /// Gathered WSPR cycles spooled (each band's file as the skimmer writes it: one a call, cty.dat's calls with a
    /// power; a page later still adds a file of the calls not spooled yet); idle reporters closed; old memories gone.
    fn housekeep(&self, now: Instant) {
        let cty = self.cty.lock().unwrap().clone();
        let mut closed = vec![];
        {
            let mut inner = self.inner.lock().unwrap();
            for g in inner.gather.values_mut() {
                if !g.open || now.duration_since(g.last) < GATHER {
                    continue;
                }
                g.open = false;
                let spots: Vec<Spot> = wspr::for_wsprnet(&g.spots, cty.as_deref())
                    .into_iter()
                    .filter(|s| !g.written.contains(&s.call))
                    .collect();
                if g.files > 0 && spots.is_empty() {
                    continue;
                }
                // (a name of its own: a file still waiting is never written over)
                let dir = self.uploader.spool().join(wsprnet::Uploader::reporter_dir(&g.call, &g.grid));
                let cycle = wspr::period_name(g.period_ms);
                let exists = |band: &str| dir.join(format!("{cycle}_{band}_spots.txt")).exists();
                let mut band = g.band.clone();
                if g.files > 0 || exists(&band) {
                    let mut n = 0;
                    loop {
                        n += 1;
                        band = format!("{}-{n}", g.band);
                        if !exists(&band) {
                            break;
                        }
                    }
                }
                if self.uploader.queue(&g.call, &g.grid, &band, &cycle, &spots) {
                    g.files += 1;
                    g.written.extend(spots.into_iter().map(|s| s.call));
                }
            }
            inner.gather.retain(|_, g| g.open || now.duration_since(g.last) < SEEN_KEEP);
            inner.seen.retain(|_, (at, _)| now.duration_since(*at) < SEEN_KEEP);
            let idle: Vec<_> = inner
                .psk
                .iter()
                .filter(|(_, (r, at))| now.duration_since(*at) >= PSK_IDLE && r.queued() == 0)
                .map(|(k, _)| k.clone())
                .collect();
            for k in idle {
                if let Some(r) = inner.psk.remove(&k) {
                    closed.push(r);
                }
            }
        }
        drop(closed); // (their threads stopped outside the lock)
    }
}

impl Drop for Reporting {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// A cycle's FT spots as the skimmer chooses them: each sender heard (its strongest decode; its locator from any of
/// its decodes, the strongest's first), the station's own calls left out, timed by the cycle's start, at the dial
/// plus its audio frequency; in call order.
fn ft_reports(st: &Station, c: &Cycle) -> Vec<psk::Report> {
    struct Best {
        snr: i32,
        freq: i64,
        locator: String,
    }
    let mut best: BTreeMap<String, Best> = BTreeMap::new();
    for FtHeard { snr, freq, message, .. } in &c.ft {
        let s = extract_sender(message);
        if s.call.is_empty() || st.own.has(&s.call) {
            continue;
        }
        // (jt9's audio frequency is printed to the Hz)
        let freq = (*freq as f64).round() as i64;
        let b = best.entry(s.call.clone()).or_insert_with(|| Best { snr: *snr, freq, locator: s.locator.clone() });
        if *snr > b.snr {
            b.snr = *snr;
            b.freq = freq;
            if !s.locator.is_empty() {
                b.locator = s.locator.clone();
            }
        }
        if b.locator.is_empty() {
            b.locator = s.locator.clone();
        }
    }
    let dial = c.dial_hz.round() as i64;
    let at = c.period_ms.div_euclid(1000);
    best.into_iter()
        .filter(|(_, b)| dial + b.freq > 0)
        .map(|(call, b)| psk::Report {
            call,
            locator: b.locator,
            snr: b.snr,
            freq_hz: (dial + b.freq) as u64,
            at,
            mode: c.mode.clone(),
        })
        .collect()
}

/// Radio::is_standard_callsign: `^\s*([A-Z]{0,2}|[A-Z][0-9]|[0-9][A-Z])([0-9][A-Z]{0,3})(/R|/P)?\s*$`, case aside.
pub(crate) fn is_standard_call(w: &str) -> bool {
    let w = w.trim_matches(|c: char| c.is_ascii_whitespace()).to_ascii_uppercase();
    let body = w.strip_suffix("/R").or_else(|| w.strip_suffix("/P")).unwrap_or(&w).as_bytes();
    let (letter, digit) = (|c: u8| c.is_ascii_uppercase(), |c: u8| c.is_ascii_digit());
    let part2 = |p: &[u8]| !p.is_empty() && p.len() <= 4 && digit(p[0]) && p[1..].iter().all(|&c| letter(c));
    (0..=2.min(body.len())).any(|n| {
        let (p1, p2) = body.split_at(n);
        let first = p1.iter().all(|&c| letter(c))
            || (n == 2 && ((letter(p1[0]) && digit(p1[1])) || (digit(p1[0]) && letter(p1[1]))));
        first && part2(p2)
    })
}

/// Radio::decoded_grid_pattern: `\A(?![Rr]{2}73)[A-Ra-r]{2}[0-9]{2}([A-Xa-x]{2}){0,1}\z`.
pub(crate) fn is_decoded_grid(w: &str) -> bool {
    let b = w.as_bytes();
    let (field, sub) = (
        |c: u8| (b'A'..=b'R').contains(&c.to_ascii_uppercase()),
        |c: u8| (b'A'..=b'X').contains(&c.to_ascii_uppercase()),
    );
    (b.len() == 4 || b.len() == 6)
        && !w.to_ascii_uppercase().starts_with("RR73")
        && field(b[0])
        && field(b[1])
        && b[2].is_ascii_digit()
        && b[3].is_ascii_digit()
        && b[4..].iter().all(|&c| sub(c))
}

/// JTTY's spots as WSJT-X makes them (JttyReceiveResultController::apply): each message ended complete (a cycle is one
/// message, its start the cycle's), its words split on spaces (its filler already gone), reported when the first is
/// CQ, DE or a standard call and the second the sender's standard call (not the station's own), with a grid if the
/// third is one; at the dial plus its audio frequency (to the Hz).
fn jtty_reports(st: &Station, c: &Cycle) -> Vec<psk::Report> {
    let dial = c.dial_hz.round() as i64;
    let at = c.period_ms.div_euclid(1000);
    let mut out: Vec<psk::Report> = Vec::new();
    for FtHeard { snr, freq, message, .. } in &c.ft {
        let f: Vec<&str> = message.split(' ').filter(|w| !w.is_empty()).collect();
        if f.len() < 2 {
            continue;
        }
        let structured = (f[0].eq_ignore_ascii_case("CQ") || f[0].eq_ignore_ascii_case("DE") || is_standard_call(f[0]))
            && is_standard_call(f[1]);
        if !structured || st.own.has(&f[1].to_ascii_uppercase()) {
            continue;
        }
        let locator = if f.len() >= 3 && is_decoded_grid(f[2]) { f[2].to_string() } else { String::new() };
        let freq = dial + (*freq as f64).round() as i64;
        if freq > 0 && !out.iter().any(|r| r.call == f[1]) {
            out.push(psk::Report {
                call: f[1].to_string(),
                locator,
                snr: *snr,
                freq_hz: freq as u64,
                at,
                mode: c.mode.clone(),
            });
        }
    }
    out
}

/// JS8's spots, as JS8Call makes them: each frame that says who sent it (the page sends no others: a heartbeat, a CQ, a
/// directed one, a call in full), read "CALL: ..." with the sender's grid square the last word if it gave one; at the
/// dial plus its audio frequency. Not the station's own, nor one the decoder was unsure of.
fn js8_reports(st: &Station, c: &Cycle) -> Vec<psk::Report> {
    let dial = c.dial_hz.round() as i64;
    let mut out: Vec<psk::Report> = Vec::new();
    for h in c.ft.iter().filter(|h| !h.low_confidence) {
        let Some((call, rest)) = h.message.split_once(':') else { continue };
        let call = call.trim().to_ascii_uppercase();
        // (a group, or "<....>": the call wasn't in the frame)
        if call.starts_with(['@', '<']) || js8::pack::valid_call(&call).is_none() || st.own.has(&call) {
            continue;
        }
        let last = rest.split_whitespace().next_back().unwrap_or("");
        let locator = if is_decoded_grid(last) { last.to_string() } else { String::new() };
        let freq = dial + (h.freq as f64).round() as i64;
        match out.iter_mut().find(|r| r.call == call) {
            Some(r) if r.locator.is_empty() => r.locator = locator,
            Some(_) => {}
            None if freq > 0 => out.push(psk::Report {
                call,
                locator,
                snr: h.snr,
                freq_hz: freq as u64,
                at: c.period_ms.div_euclid(1000),
                mode: c.mode.clone(),
            }),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js8_spots_who_sent_each_frame_once() {
        let dir = spool("js8");
        let r = Reporting::new(dir.0.clone(), None);
        let mut c = ft(now_cycle(15_000), &[]);
        c.mode = "JS8".into();
        c.dial_hz = 14_078_000.0;
        for (m, low) in [
            ("K1ABC: @HB HEARTBEAT FN42", false),
            ("K1ABC: M9PSY SNR +05", false),
            ("G4ABC: K1ABC HELLO", false),
            ("G4ABC: @ALLCALL CQ CQ CQ IO91", false),
            ("F/G4ABC: JN18", false),
            ("M9PSY: @HB HEARTBEAT IO86", false),
            ("<....>: K1ABC SNR", false),
            ("@HB: X", false),
            ("DL1ABC: @HB HEARTBEAT JO62", true),
            ("HELLO", false),
        ] {
            c.ft.push(FtHeard { snr: -9, dt: 0.0, freq: 1200.4, message: m.into(), low_confidence: low, ap: 0 });
        }
        r.submit(&station(false, true), &c);
        assert!(sent(&r).is_empty(), "not asked to");
        r.submit(&station(true, false), &c);
        r.submit(&station(true, false), &c);
        let s = sent(&r);
        let got: Vec<_> = s.iter().map(|r| (r.call.as_str(), r.locator.as_str(), r.freq_hz, r.mode.as_str())).collect();
        let want = [("K1ABC", "FN42"), ("G4ABC", "IO91"), ("F/G4ABC", "JN18")].map(|(c, g)| (c, g, 14_079_200, "JS8"));
        assert_eq!(got, want);
    }

    fn station(psk: bool, wsprnet: bool) -> Station {
        Station {
            call: "M9PSY".into(),
            locator: "IO86ha".into(),
            antenna: "Dipole".into(),
            psk,
            wsprnet,
            own: OwnCalls::new(&["M9PSY", "G0OTHER"]),
        }
    }

    fn cty() -> String {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../web/public/cty/cty.dat")).unwrap()
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn spool(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("hl2trx-reporting-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Dir(d)
    }

    fn now_cycle(ms: i64) -> i64 {
        station::db::now_ms().div_euclid(ms) * ms - ms
    }

    fn ft(period_ms: i64, decodes: &[(i32, f32, &str)]) -> Cycle {
        Cycle {
            mode: "FT8".into(),
            dial_hz: 14_074_000.0,
            period_ms,
            ft: decodes
                .iter()
                .map(|(s, f, m)| FtHeard {
                    snr: *s,
                    dt: 0.0,
                    freq: *f,
                    message: m.to_string(),
                    low_confidence: false,
                    ap: 0,
                })
                .collect(),
            wspr: vec![],
        }
    }

    fn sent(r: &Reporting) -> Vec<psk::Report> {
        r.psk_sink.lock().unwrap().iter().map(|(_, r)| r.clone()).collect()
    }

    #[test]
    fn jtty_spots_as_wsjtx_makes_them() {
        // test_jtty_receive_results' reportSyntax rows (the station N0ME)
        let st = Station {
            call: "N0ME".into(),
            locator: "IO86ha".into(),
            antenna: String::new(),
            psk: true,
            wsprnet: false,
            own: OwnCalls::new(&["N0ME"]),
        };
        let rows = [
            ("cq  k1abc fn42ab", Some("fn42ab")),
            ("De K1ABC", Some("")),
            ("W9XYZ K1ABC FN42", Some("FN42")),
            ("CQ K1ABC/P FN42", Some("FN42")),
            ("CQ K1ABC ZZ99", Some("")),
            ("CQ K1ABC RR73", Some("")),
            ("HELLO K1ABC FN42", None),
            ("CQ EA8/K1ABC FN42", None),
            ("CQ n0me FN42", None),
            ("CQ", None),
        ];
        for (text, want) in rows {
            let c = Cycle {
                mode: "JTTY".into(),
                dial_hz: 14_078_000.0,
                period_ms: 1_000_000,
                ft: vec![FtHeard {
                    snr: -3,
                    dt: 0.0,
                    freq: 1501.4,
                    message: text.into(),
                    low_confidence: false,
                    ap: 0,
                }],
                wspr: vec![],
            };
            let r = jtty_reports(&st, &c);
            assert_eq!(r.first().map(|r| r.locator.as_str()), want, "{text}");
            if let Some(r) = r.first() {
                assert_eq!((r.freq_hz, r.snr, r.at, r.mode.as_str()), (14_079_501, -3, 1000, "JTTY"));
            }
        }
        for (w, ok) in [
            ("K1ABC", true),
            ("k1abc/r", true),
            ("2E0ABC", true),
            ("M9PSY", true),
            ("EA8/K1ABC", false),
            ("K1ABCDE", false),
            ("CQ", false),
            ("123", false),
            (" W1AW ", true),
        ] {
            assert_eq!(is_standard_call(w), ok, "{w}");
        }
        for (w, ok) in [
            ("FN42", true),
            ("fn42ab", true),
            ("RR73", false),
            ("RR73AB", false),
            ("ZZ99", false),
            ("FN42AY", false),
            ("FN4", false),
        ] {
            assert_eq!(is_decoded_grid(w), ok, "{w}");
        }
    }

    #[test]
    fn ft2_goes_to_psk_reporter_as_ft4_does() {
        let d = spool("ft2");
        let r = Reporting::new(d.0.clone(), Some(&cty()));
        let mut c = ft(now_cycle(3_750), &[(-9, 1_234.4, "CQ K1ABC FN42"), (-3, 800.0, "K1ABC W9XYZ -05")]);
        (c.mode, c.dial_hz) = ("FT2".into(), 14_084_000.0);
        r.submit(&station(false, true), &c);
        assert!(sent(&r).is_empty(), "reporting off: nothing goes");
        r.submit(&station(true, false), &c);
        let s = sent(&r);
        let got: Vec<_> = s.iter().map(|x| (x.call.as_str(), x.mode.as_str(), x.freq_hz, x.snr)).collect();
        assert_eq!(got, [("K1ABC", "FT2", 14_085_234, -9), ("W9XYZ", "FT2", 14_084_800, -3)]);
        // (another mode name: nobody's)
        c.mode = "FT1".into();
        r.submit(&station(true, false), &c);
        assert_eq!(sent(&r).len(), 2);
    }

    #[test]
    fn ft_senders_as_the_skimmer_chooses_them() {
        let d = spool("ft");
        let r = Reporting::new(d.0.clone(), Some(&cty()));
        let p = now_cycle(15_000);
        r.submit(
            &station(true, true),
            &ft(
                p,
                &[
                    (-10, 1200.4, "CQ DL1ABC JO62"),
                    (-3, 1201.6, "G4XYZ DL1ABC -05"), // stronger: its SNR and frequency, the locator kept
                    (-15, 800.0, "M9PSY K1ABC FN42"), // to us: K1ABC sends
                    (-1, 900.0, "K1ABC M9PSY IO86"),  // we sent it (heard ourselves): never
                    (5, 950.0, "CQ M9PSY/P IO86"),    // nor in another form
                    (2, 975.0, "CQ G0OTHER IO91"),    // nor another session's call on this server
                    (-20, 1500.0, "TNX 73"),          // no sender
                    (-8, 2000.0, "W1AW G4XYZ RR73"),  // RR73 is no locator
                ],
            ),
        );
        let got = sent(&r);
        let at = p / 1000;
        assert_eq!(
            got,
            [
                psk::Report {
                    call: "DL1ABC".into(),
                    locator: "JO62".into(),
                    snr: -3,
                    freq_hz: 14_075_202,
                    at,
                    mode: "FT8".into()
                },
                psk::Report {
                    call: "G4XYZ".into(),
                    locator: "".into(),
                    snr: -8,
                    freq_hz: 14_076_000,
                    at,
                    mode: "FT8".into()
                },
                psk::Report {
                    call: "K1ABC".into(),
                    locator: "FN42".into(),
                    snr: -15,
                    freq_hz: 14_074_800,
                    at,
                    mode: "FT8".into()
                },
            ]
        );
        assert_eq!(r.psk_sink.lock().unwrap()[0].0, "Dipole");
    }

    #[test]
    fn a_cycle_is_reported_once_whichever_page_gives_it() {
        let d = spool("once");
        let r = Reporting::new(d.0.clone(), Some(&cty()));
        let p = now_cycle(15_000);
        let a = ft(p, &[(-10, 1200.0, "CQ DL1ABC JO62")]);
        r.submit(&station(true, true), &a);
        // Another page's (or the same, sent again): DL1ABC is not reported again; a sender it missed is.
        r.submit(&station(true, true), &ft(p, &[(-9, 1200.0, "CQ DL1ABC JO62"), (-12, 600.0, "CQ F5ABC JN18")]));
        // The next cycle's DL1ABC is (PSK Reporter's own 120 s then decides).
        r.submit(&station(true, true), &ft(p + 15_000, &[(-10, 1200.0, "CQ DL1ABC JO62")]));
        let calls: Vec<(String, i64)> = sent(&r).into_iter().map(|x| (x.call, x.at)).collect();
        assert_eq!(calls, [("DL1ABC".into(), p / 1000), ("F5ABC".into(), p / 1000), ("DL1ABC".into(), p / 1000 + 15)]);
    }

    #[test]
    fn nothing_without_a_station_or_with_reporting_off_or_from_another_time() {
        let d = spool("off");
        let r = Reporting::new(d.0.clone(), Some(&cty()));
        let p = now_cycle(15_000);
        let c = ft(p, &[(-10, 1200.0, "CQ DL1ABC JO62")]);
        r.submit(&Station { call: String::new(), ..station(true, true) }, &c);
        r.submit(&Station { locator: "IO8".into(), ..station(true, true) }, &c);
        r.submit(&station(false, true), &c);
        r.submit(&station(true, true), &ft(p - 2 * MAX_AGE_MS, &[(-10, 1200.0, "CQ DL1ABC JO62")]));
        r.submit(&station(true, true), &ft(p + 10 * 60_000, &[(-10, 1200.0, "CQ DL1ABC JO62")]));
        r.submit(&station(true, true), &Cycle { mode: "JT65".into(), ..ft(p, &[(-10, 1200.0, "CQ DL1ABC JO62")]) });
        assert!(sent(&r).is_empty());
        assert_eq!(settings(None), (true, true));
        assert_eq!(settings(Some("{\"psk\":false}")), (false, true));
        assert_eq!(settings(Some("{\"psk\":true,\"wsprnet\":false}")), (true, false));
        assert_eq!(settings(Some("garbage")), (true, true));
    }

    fn line(p: i64, snr: i32, mhz: f64, msg: &str) -> String {
        let n = wspr::period_name(p);
        format!("{} {} {snr:3} -0.20  {mhz:10.7}  {msg:<22}  0  0.41  1  1    0  0   0     1 33931", &n[..6], &n[7..])
    }

    #[test]
    fn wspr_to_psk_reporter_and_gathered_for_wsprnet_from_every_page() {
        let d = spool("wspr");
        let r = Reporting::new(d.0.clone(), Some(&cty()));
        let p = now_cycle(120_000);
        let cyc = |lines: Vec<String>| Cycle {
            mode: "WSPR".into(),
            dial_hz: 14_095_600.0,
            period_ms: p,
            ft: vec![],
            wspr: lines,
        };
        let page_a = cyc(vec![
            line(p, -18, 14.097033, "K1ABC FN42 37"),
            line(p, -25, 14.097100, "M9PSY IO86 23"), // ourselves: nowhere
            line(p, -12, 14.097077, "K1ABC/P 23"),    // no locator: wsprnet's, not PSK Reporter's
            line(p, -29, 14.097099, "QQ1QQQ AA00 0"), // a call cty.dat doesn't know: neither
        ]);
        let page_b = cyc(vec![line(p, -17, 14.097034, "K1ABC FN42 37"), line(p, -20, 14.097150, "DL1XYZ JO62 30")]);
        r.submit(&station(true, true), &page_a);
        r.submit(&station(true, true), &page_b);
        let psk: Vec<(String, String, i32, u64)> =
            sent(&r).into_iter().map(|x| (x.call, x.locator, x.snr, x.freq_hz)).collect();
        assert_eq!(
            psk,
            [("K1ABC".into(), "FN42".into(), -18, 14_097_033), ("DL1XYZ".into(), "JO62".into(), -20, 14_097_150)]
        );
        assert!(sent(&r).iter().all(|x| x.mode == "WSPR" && x.at == p / 1000));
        // Gathered: nothing spooled until the pages have had their say, the uploader waiting for it.
        let t0 = Instant::now();
        r.housekeep(t0);
        let dir = d.0.join("M9PSY_IO86ha");
        assert!(!dir.exists());
        assert_eq!(r.uploader.status().waiting_files, 0);
        let later = t0 + GATHER + Duration::from_secs(1);
        r.housekeep(later);
        let name = format!("{}_20m_120_spots.txt", wspr::period_name(p));
        let text = std::fs::read_to_string(dir.join(&name)).unwrap();
        // One a call, the best of every page's, in frequency order; ours and cty.dat's unknowns out.
        let calls: Vec<&str> = text.lines().map(|l| wspr::words(l)[6]).collect();
        assert_eq!(calls, ["K1ABC", "K1ABC/P", "DL1XYZ"]);
        assert!(text.lines().next().unwrap().contains(" -17 "));
        // A page later still: a file of its own, the calls not spooled yet.
        r.submit(
            &station(true, true),
            &cyc(vec![line(p, -17, 14.097034, "K1ABC FN42 37"), line(p, -22, 14.097180, "F5ABC JN18 33")]),
        );
        r.housekeep(later + GATHER + Duration::from_secs(1));
        let more = std::fs::read_to_string(dir.join(format!("{}_20m_120-1_spots.txt", wspr::period_name(p)))).unwrap();
        assert_eq!(more.lines().map(|l| wspr::words(l)[6]).collect::<Vec<_>>(), ["F5ABC"]);
        assert_eq!(std::fs::read_to_string(dir.join(&name)).unwrap(), text, "the first file untouched");
        // WSPRnet off: nothing gathered; PSK Reporter off: none sent there.
        let d2 = spool("wspr-off");
        let r2 = Reporting::new(d2.0.clone(), Some(&cty()));
        r2.submit(&station(true, false), &page_b);
        r2.housekeep(Instant::now() + GATHER * 2);
        assert!(!d2.0.join("M9PSY_IO86ha").exists());
        r2.submit(&Station { call: "G4OWN".into(), ..station(false, true) }, &page_b);
        assert_eq!(sent(&r2).len(), 2);
        // No cty.dat: no WSPR spot is reportable.
        let r3 = Reporting::new(spool("nocty").0.clone(), None);
        r3.submit(&station(true, true), &page_b);
        assert!(sent(&r3).is_empty());
        // One given later is used from then on.
        let r4 = Reporting::new(spool("latecty").0.clone(), None);
        r4.set_cty(&cty());
        r4.submit(&station(true, true), &page_b);
        assert!(!sent(&r4).is_empty());
        r4.set_cty("");
        assert!(r4.cty.lock().unwrap().is_none());
    }

    #[test]
    fn fst4_and_fst4w_go_where_wsjtx_sends_them() {
        let d = spool("fst4w");
        let r = Reporting::new(d.0.clone(), Some(&cty()));
        let p = now_cycle(1_800_000);
        // (the page's, half an hour after it began)
        let heard = |mode: &str, dial_hz: f64, messages: &[(i32, f32, &str)]| Cycle {
            mode: mode.into(),
            dial_hz,
            ..ft(p, messages)
        };
        let fst4w = |mode: &str| {
            heard(
                mode,
                136_000.0,
                &[
                    (-41, 1_500.2, "K1ABC FN42 37"),
                    (-38, 1_510.0, "PJ4/K1ABC 23"),      // no locator: WSPRnet's alone
                    (-39, 1_520.0, "<KH6/W1AW> BL11AA"), // no power: PSK Reporter's alone
                    (-20, 1_530.0, "M9PSY IO86 23"),     // ourselves: nowhere
                ],
            )
        };
        r.submit(&station(true, true), &fst4w("FST4W-1800"));
        r.submit(&station(true, true), &fst4w("FST4W-1800")); // (another page's, the same)
        r.submit(&station(true, true), &fst4w("FST4W-60")); // (no such period)
        let psk: Vec<_> = sent(&r).into_iter().map(|x| (x.call, x.locator, x.snr, x.freq_hz, x.mode)).collect();
        let k1abc = ("K1ABC".into(), "FN42".into(), -41, 137_500, "FST4W".into());
        assert_eq!(psk, [k1abc, ("KH6/W1AW".into(), "BL11AA".into(), -39, 137_520, "FST4W".into())]);
        r.housekeep(Instant::now() + GATHER + Duration::from_secs(1));
        let f = d.0.join("M9PSY_IO86ha").join(format!("{}_2190m_1800_spots.txt", wspr::period_name(p)));
        let text = std::fs::read_to_string(f).unwrap();
        let lines: Vec<Vec<&str>> = text.lines().map(wspr::words).collect();
        assert_eq!(
            lines.iter().map(|w| (w[6], *w.last().unwrap())).collect::<Vec<_>>(),
            [("K1ABC", "30"), ("PJ4/K1ABC", "30")]
        );
        // FST4: PSK Reporter alone, as FT8.
        let r = Reporting::new(spool("fst4").0.clone(), Some(&cty()));
        r.submit(&station(true, true), &heard("FST4", 474_200.0, &[(-20, 1_000.0, "CQ DL1ABC JO62")]));
        assert_eq!(sent(&r).iter().map(|x| (x.freq_hz, x.mode.as_str())).collect::<Vec<_>>(), [(475_200, "FST4")]);
        r.housekeep(Instant::now() + GATHER * 2);
        assert_eq!(r.uploader.status().waiting_files, 0);
    }
}
