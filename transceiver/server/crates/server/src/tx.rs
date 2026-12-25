//! `/ws/tx`: the transmit session. It binds to the radio its user holds (taken on `/ws/rx` with the same session),
//! takes settings, PTT and lease renewals, decodes mic audio for the engine's transmitter, and reports its status.
//! A closed socket ends any over at once; a silent one is cut by the lease in the engine.

use crate::App;
use crate::rx::{NEXT_CLIENT, error, msg, user_name};
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use dsp::tx::Profile;
use engine::{Engine, TxCmd, TxMode, TxParams, TxSpec};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use wire::meters::audio as af;
use wire::pb::{self, client_message::Msg as C, server_message::Msg as S};

#[derive(serde::Deserialize)]
pub struct ResponseQ {
    mode: String,
    lo: f32,
    hi: f32,
    #[serde(default)]
    hp: f32,
    #[serde(default = "four")]
    hpo: u32,
    #[serde(default)]
    lp: f32,
    #[serde(default = "four")]
    lpo: u32,
    /// The graph's span: points spaced logarithmically from 20 Hz to here.
    fmax: f32,
    #[serde(default = "points")]
    n: usize,
}

fn four() -> u32 {
    4
}

fn points() -> usize {
    200
}

/// The passband and the pre-filter's response, as the chain runs them, at points spaced logarithmically from
/// 20 Hz to `fmax`: the TX audio window's passband graph.
pub fn response(q: &ResponseQ) -> (Vec<f32>, Vec<f32>) {
    let mode = match q.mode.as_str() {
        "lsb" => TxMode::Lsb,
        "am" => TxMode::Am,
        "fm" => TxMode::Fm,
        "digu" => TxMode::DigU,
        "digl" => TxMode::DigL,
        _ => TxMode::Usb,
    };
    let mut p = TxParams::full(mode);
    let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
    (p.low_hz, p.high_hz) = (fin(q.lo, 50.0), fin(q.hi, 3_000.0));
    p.prefilter_hp_hz = fin(q.hp, 0.0).clamp(0.0, 1_000.0);
    p.prefilter_lp_hz = if fin(q.lp, 0.0) <= 0.0 { 0.0 } else { q.lp.clamp(1_000.0, 12_000.0) };
    (p.prefilter_hp_order, p.prefilter_lp_order) = (q.hpo.clamp(1, 8), q.lpo.clamp(1, 8));
    let n = q.n.clamp(16, 400);
    let top = fin(q.fmax, 6_000.0).clamp(1_000.0, 20_000.0);
    let hz: Vec<f32> = (0..n).map(|i| 20.0 * (top / 20.0).powf(i as f32 / (n - 1) as f32)).collect();
    let db = dsp::tx::passband_response_db(&p, &hz);
    (hz, db)
}

pub async fn response_api(
    State(app): State<Arc<App>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<ResponseQ>,
) -> Response {
    use axum::response::IntoResponse;
    if app.access.level(peer, &headers) < crate::access::Level::Full {
        return (axum::http::StatusCode::FORBIDDEN, "sign in to transmit").into_response();
    }
    let (hz, db) = tokio::task::spawn_blocking(move || response(&q)).await.unwrap_or_default();
    axum::Json(serde_json::json!({ "hz": hz, "db": db })).into_response()
}

pub async fn upgrade(
    ws: WebSocketUpgrade,
    State(app): State<Arc<App>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
) -> Response {
    use axum::response::IntoResponse;
    // (before the sign-in is looked at: a password changed after it closes the connection)
    let generation = app.visitors.generation();
    if app.access.level(peer, &headers) < crate::access::Level::Full {
        return (axum::http::StatusCode::FORBIDDEN, "sign in to transmit").into_response();
    }
    let who = crate::visitors::Visitor::of(peer, &headers);
    let local = crate::access::is_local(peer, &headers);
    let by = app.access.sign_ins(&headers);
    ws.protocols([wire::SUBPROTOCOL_TX]).on_upgrade(move |s| async move {
        let here = app.visitors.open(who, true, local, generation, Some((by, &app.access)));
        if let Err(e) = session(s, app, &here).await {
            tracing::debug!("tx session ended: {e}");
        }
    })
}

struct Bound {
    engine: Arc<Engine>,
    can_transmit: bool,
    /// Marked receive only in the radio's settings (not just unable to).
    marked: bool,
    /// The radio as the TX log names it: its MAC, address and name.
    radio: crate::txlog::Radio,
}

/// The PureSignal panel's tap: a raw receiver at the TX frequency and the analyser of what it hears while keyed.
struct Ps {
    id: u32,
    sink: Arc<engine::AudioSink>,
    notify: Arc<tokio::sync::Notify>,
    an: engine::ps::PsAnalyser,
    freq_hz: f64,
    keyed: bool,
    feedback_dbfs: f32,
    last_sent: Instant,
    /// Correction: on, the feedback gathered for the next fit, the correction learnt, its updates, the last fit and
    /// why learning is held (if it is).
    correct: bool,
    fb: Vec<num_complex::Complex32>,
    pd: dsp::pd::Predistorter,
    updates: u32,
    fit: Option<dsp::pd::Fit>,
    frozen: Option<String>,
    /// The gateware's loopback: the feedback is the DAC's samples, not the ADC's (whose peak then means nothing).
    loopback: bool,
    /// The ADC's peak while this block of feedback was gathered.
    block_peak: f32,
    keyed_at: Instant,
    /// The correction kept per band and 4-bit drive (in the station's database): where, this band and drive, changed
    /// since kept, when kept last, and what's kept (for the panel). The drive is the PA's analogue gain, after the
    /// DAC where the correction acts: its curve moves with it (the digital drive and level don't).
    store: Option<Store>,
    band: &'static str,
    drive4: u8,
    dirty: bool,
    saved_at: Instant,
    kept: String,
    /// Why this over teaches nothing, when that's no fault (CW, a constant envelope): the panel's note.
    idle: Option<String>,
    /// Automatic feedback level: on, the TX-time LNA gain, when it last changed.
    auto: bool,
    lna: i32,
    lna_at: Option<Instant>,
}

/// A band's kept correction.
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    table: Vec<[f32; 2]>,
    updates: u32,
    saved_ms: i64,
    tx_lna_db: i32,
}

/// Kept by "<band>@<drive>" ("20@15"); a key of the band alone was kept before the drive was.
type KeptFile = std::collections::BTreeMap<String, Kept>;

fn kept_key(band: &str, drive4: u8) -> String {
    format!("{band}@{drive4}")
}

/// The correction to start from on a band at a drive: its own; else the nearest drive's on that band (closer than
/// none: learning takes it from there); else one kept for the band before drives were.
fn kept_for<'a>(file: &'a KeptFile, band: &str, drive4: u8) -> Option<(&'a str, &'a Kept)> {
    if let Some((k, v)) = file.get_key_value(&kept_key(band, drive4)) {
        return Some((k.as_str(), v));
    }
    let near = file
        .iter()
        .filter_map(|(k, v)| {
            let (b, d) = k.split_once('@')?;
            (b == band).then(|| (d.parse::<i32>().ok().map_or(i32::MAX, |d| (d - drive4 as i32).abs()), k, v))
        })
        .min_by_key(|x| x.0);
    near.map(|(_, k, v)| (k.as_str(), v)).or_else(|| file.get_key_value(band).map(|(k, v)| (k.as_str(), v)))
}

/// A radio's corrections in the station's database.
struct Store {
    db: Arc<station::db::Db>,
    mac: String,
}

impl Store {
    /// `legacy`: the file they were kept in before (`ps-<mac>.json`): taken into the database the first time, then
    /// renamed out of the way.
    fn new(db: Arc<station::db::Db>, mac: String, legacy: Option<std::path::PathBuf>) -> Store {
        let s = Store { db, mac };
        if let Some(p) = legacy.filter(|p| p.exists()) {
            let old: KeptFile =
                std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            let have = s.read();
            for (k, v) in &old {
                if !have.contains_key(k) {
                    s.put(k, Some(v));
                }
            }
            let _ = std::fs::rename(&p, p.with_extension("json.imported"));
            tracing::info!("PureSignal: {} corrections taken from {} into the database", old.len(), p.display());
        }
        s
    }

    fn read(&self) -> KeptFile {
        self.db
            .ps_corrections(&self.mac)
            .into_iter()
            .filter_map(|(k, j)| Some((k, serde_json::from_str(&j).ok()?)))
            .collect()
    }

    fn put(&self, key: &str, k: Option<&Kept>) {
        let j = k.and_then(|k| serde_json::to_string(k).ok());
        self.db.put_ps_correction(&self.mac, key, j.as_deref());
    }
}

fn kept_text(k: &Kept) -> String {
    let when = chrono_utc(k.saved_ms);
    format!("kept {when} ({} updates)", k.updates)
}

/// "2026-12-10 02:15Z" from Unix ms.
fn chrono_utc(ms: i64) -> String {
    let s = ms.div_euclid(1000);
    let days = s.div_euclid(86_400);
    let (h, m) = (s.rem_euclid(86_400) / 3600, s.rem_euclid(3600) / 60);
    // (civil from days: Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y}-{mo:02}-{d:02} {h:02}:{m:02}Z")
}

/// The feedback's level window (the ADC's peak while keyed, dBFS) and the gain step that keeps it there.
const FB_HIGH_DBFS: f32 = -3.0;
const FB_LOW_DBFS: f32 = -25.0;
const FB_STEP_DB: i32 = 6;

/// Feedback gathered per fit (0.5 s at 48 kHz).
const PD_BLOCK: usize = 24_000;
/// How far each fit moves the correction.
const PD_MU: f32 = 0.5;

fn ps_spec(freq_hz: f64) -> engine::ReceiverSpec {
    let span = engine::ps::SPAN_HZ as f64 + 500.0;
    engine::ReceiverSpec {
        freq_hz,
        mode: engine::Mode::Iq,
        low_hz: -span,
        high_hz: span,
        cw_pitch_hz: 0.0,
        agc: engine::AgcSpeed::Off,
        gain_db: 0.0,
        rate: 48_000,
        nr: None,
        raw: true,
        agc_tuning: Default::default(),
        eq_on: false,
        eq_graphic: false,
        eq: vec![],
        squelch: None,
        squelch_hang_s: 0.5,
        nb: None,
        notches: Vec::new(),
        anf: false,
        apf: None,
        sam_sideband: 0,
        binaural: false,
        ctcss_hz: 0.0,
        adaptive: None,
        diversity: None,
        othr: None,
    }
}

impl Ps {
    fn start(e: &Engine, freq_hz: f64, drive4: u8, store: Option<Store>) -> Ps {
        let id = e.new_id(&crate::rx::NEXT_RX);
        let notify = Arc::new(tokio::sync::Notify::new());
        let sink = engine::AudioSink::new(notify.clone());
        e.set_receiver(id, ps_spec(freq_hz), sink.clone());
        Ps {
            id,
            sink,
            notify,
            an: engine::ps::PsAnalyser::new(48_000.0),
            freq_hz,
            keyed: false,
            feedback_dbfs: -120.0,
            last_sent: Instant::now(),
            correct: false,
            fb: Vec::new(),
            pd: Default::default(),
            updates: 0,
            fit: None,
            frozen: None,
            loopback: false,
            block_peak: -120.0,
            keyed_at: Instant::now(),
            store,
            band: engine::oc::band_name(freq_hz),
            drive4,
            dirty: false,
            saved_at: Instant::now(),
            kept: String::new(),
            idle: None,
            auto: false,
            lna: e.tx.status.lock().tx_lna_db,
            lna_at: None,
        }
        .restored(e)
    }

    /// This band's kept correction (and its feedback gain), if there is one.
    fn restored(mut self, e: &Engine) -> Ps {
        self.restore(e);
        self
    }

    fn restore(&mut self, e: &Engine) {
        self.kept.clear();
        let Some(store) = &self.store else { return };
        let file = store.read();
        let want = kept_key(self.band, self.drive4);
        let Some((key, k)) = kept_for(&file, self.band, self.drive4) else { return };
        let table = k.table.iter().map(|&[re, im]| num_complex::Complex32::new(re, im)).collect();
        let Some(pd) = dsp::pd::Predistorter::from_table(table) else {
            tracing::warn!("PureSignal: the correction kept for {key} is unusable: ignored");
            return;
        };
        self.pd = pd;
        self.updates = k.updates;
        self.kept = if key == want { kept_text(k) } else { format!("from {key}'s, {}", kept_text(k)) };
        // (one taken from another drive's is this drive's to learn: kept as its own once it has been)
        self.dirty = key != want;
        self.lna = k.tx_lna_db.clamp(-12, 31);
        let _ = e.tx.cmd.send(TxCmd::TxLna(self.lna));
        tracing::info!("PureSignal: {want} restored: {}", self.kept);
        self.publish(e);
    }

    /// Keep this band's correction (if it changed).
    fn save(&mut self) {
        if !self.dirty || self.updates == 0 {
            return;
        }
        let Some(store) = &self.store else { return };
        let k = Kept {
            table: self.pd.table().iter().map(|c| [c.re, c.im]).collect(),
            updates: self.updates,
            saved_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64),
            tx_lna_db: self.lna,
        };
        self.kept = kept_text(&k);
        store.put(&kept_key(self.band, self.drive4), Some(&k));
        self.dirty = false;
        self.saved_at = Instant::now();
    }

    /// Forget this band's kept correction.
    fn forget(&mut self) {
        self.kept.clear();
        self.dirty = false;
        let Some(store) = &self.store else { return };
        store.put(&kept_key(self.band, self.drive4), None);
    }

    /// Follow the TX frequency and drive: another band, or another 4-bit drive, has its own correction (the amplifier,
    /// its filter and where on its curve it works differ): this one kept, that one restored.
    fn retune(&mut self, e: &Engine, freq_hz: f64, drive4: u8) {
        if drive4 != self.drive4 {
            self.save();
            self.reset(e);
            self.drive4 = drive4;
            self.restore(e);
        }
        if freq_hz != self.freq_hz {
            if (freq_hz - self.freq_hz).abs() > 100e3 {
                self.save();
                self.reset(e);
                self.band = engine::oc::band_name(freq_hz);
                self.restore(e);
            }
            self.freq_hz = freq_hz;
            e.set_receiver(self.id, ps_spec(freq_hz), self.sink.clone());
            // (the analyser keeps the last over's measurement on show: it starts again at the next key-down)
        }
    }

    fn set_correct(&mut self, e: &Engine, on: bool) {
        self.correct = on;
        self.fb.clear();
        self.publish(e);
    }

    fn reset(&mut self, e: &Engine) {
        self.pd = Default::default();
        self.updates = 0;
        self.fit = None;
        self.frozen = None;
        self.fb.clear();
        self.publish(e);
    }

    /// The correction the transmitter applies: the learnt one while correcting.
    fn publish(&self, e: &Engine) {
        *e.tx.pd.table.lock() = (self.correct && self.updates > 0).then(|| self.pd.clone());
    }

    /// Stop correcting (the measurement or the session is ending); the correction kept.
    fn stop(&mut self, e: &Engine) {
        self.save();
        self.correct = false;
        self.publish(e);
    }

    /// One fit from the feedback gathered and what was sent.
    fn learn(&mut self, e: &Engine) {
        let n = self.fb.len();
        // CW goes out as the gateware keys it, not through the correction: nothing of it to learn from (and its
        // keying is clean at full drive as it is).
        if e.tx.status.lock().on_air.as_ref().is_some_and(|o| o.cw) {
            self.fb.clear();
            self.idle = Some("CW is sent as keyed: clean at full drive, nothing to correct".into());
            return;
        }
        self.fit_block(e);
        if let Some(f) = &self.frozen {
            tracing::debug!("PS fit held ({n} samples): {f}");
        }
    }

    fn fit_block(&mut self, e: &Engine) {
        use dsp::pd;
        let fb = std::mem::take(&mut self.fb);
        let peak = std::mem::replace(&mut self.block_peak, -120.0);
        if peak > -1.0 && !self.loopback {
            self.frozen = Some("the feedback clips the ADC: lower the TX-time LNA gain".into());
            return;
        }
        let rms = (fb.iter().map(|v| v.norm_sqr()).sum::<f32>() / fb.len().max(1) as f32).sqrt();
        if rms < 3e-5 {
            self.frozen = Some("the feedback is too weak to learn from".into());
            return;
        }
        let sent: Vec<num_complex::Complex32> = e.tx.pd.sent.lock().iter().copied().collect();
        const PAD: usize = 20;
        let Some((o, d)) = pd::locate(&sent, &fb) else {
            self.frozen = Some("the feedback doesn't match what was sent".into());
            return;
        };
        // The reference at the feedback's instants: sent[o + i + d], from a stretch with room for the interpolator.
        if o < PAD || o + fb.len() + PAD > sent.len() {
            return; // at the edge of what's kept: the next block
        }
        let seg = pd::shift(&sent[o - PAD..o + fb.len() + PAD], -d);
        let reference = &seg[PAD..PAD + fb.len()];
        let mut l = pd::Learner::default();
        l.push(reference, &fb);
        let Some(fit) = l.fit() else {
            // A constant envelope (FT8, WSPR, FM, a single tone) has one amplitude: nothing to learn from, and no
            // intermodulation to correct. Otherwise the signal stays too low to reach the amplifier's curve.
            let (lo, hi) = reference.iter().map(|v| v.norm()).fold((f32::MAX, 0f32), |(a, b), v| (a.min(v), b.max(v)));
            if hi > 0.0 && lo > 0.7 * hi {
                self.idle = Some("a constant-envelope signal: nothing to learn from, and nothing to correct".into());
            } else {
                self.frozen = Some("drive higher to learn (the signal stays in the linear range)".into());
            }
            return;
        };
        if fit.residual_db > -15.0 {
            self.frozen = Some(format!("the feedback is too noisy or distorted to trust ({:.0} dB)", fit.residual_db));
            self.fit = Some(fit);
            return;
        }
        if !pd::plausible(&fit.table) {
            self.frozen = Some(format!(
                "the feedback asks for a correction no amplifier needs (more than {:.0} dB of cut): check the antenna's match and the feedback",
                pd::MAX_CUT_DB
            ));
            self.fit = Some(fit);
            return;
        }
        tracing::debug!("PS fit: residual {:.1} dB, peak {:.2}, gain {:.4}", fit.residual_db, fit.peak, fit.gain);
        self.pd.update(&fit.table, PD_MU);
        self.updates += 1;
        self.dirty = true;
        self.frozen = None;
        self.idle = None;
        self.fit = Some(fit);
        self.publish(e);
    }

    /// Take what the tap has heard: into the analyser while keyed (a new over starts it again).
    fn drain(&mut self, e: &Engine) {
        // (an SWR sweep's carrier says nothing about the PA)
        let keyed = {
            let s = e.tx.status.lock();
            s.keyed && !s.sweep
        };
        if keyed && !self.keyed {
            self.idle = None;
            self.an.reset();
            self.feedback_dbfs = -120.0;
            self.fb.clear();
            self.block_peak = -120.0;
            self.keyed_at = Instant::now();
        }
        if keyed != self.keyed {
            tracing::debug!("PS tap: keyed {keyed}, window {}", self.sink.info.lock().window.is_some());
        }
        // (each over's learning is kept as it ends: the database always holds the latest)
        if !keyed && self.keyed {
            self.save();
        }
        self.keyed = keyed;
        let frames: Vec<engine::AudioFrame> = self.sink.frames.lock().drain(..).collect();
        if !keyed {
            return;
        }
        // (The ADC's peak is over the last second: the first after key-down holds the switch-over, not the feedback.)
        let adc = e.status().adc_peak_dbfs;
        let settled = self.lna_at.is_none_or(|t| t.elapsed() > Duration::from_millis(1_200));
        if self.keyed_at.elapsed() > Duration::from_millis(1_200) && settled {
            self.feedback_dbfs = self.feedback_dbfs.max(adc);
            if self.correct {
                self.block_peak = self.block_peak.max(adc);
            }
            // Automatic feedback level: a step down when the feedback nears clipping, up when it's weak.
            if self.auto && !self.loopback {
                let step = if adc > FB_HIGH_DBFS {
                    -FB_STEP_DB
                } else if adc < FB_LOW_DBFS && adc > -100.0 {
                    FB_STEP_DB
                } else {
                    0
                };
                let next = (self.lna + step).clamp(-12, 31);
                if next != self.lna {
                    tracing::debug!("PS feedback {adc:.1} dBFS: TX-time LNA {} → {next} dB", self.lna);
                    self.lna = next;
                    let _ = e.tx.cmd.send(TxCmd::TxLna(next));
                    self.lna_at = Some(Instant::now());
                    // (a level from before the change means nothing now; nor does feedback across it)
                    self.feedback_dbfs = -120.0;
                    self.block_peak = -120.0;
                    self.fb.clear();
                    self.dirty |= self.updates > 0;
                }
            }
        }
        if self.dirty && self.saved_at.elapsed() > Duration::from_secs(10) {
            self.save();
        }
        for f in frames {
            let iq: Vec<num_complex::Complex32> =
                f.samples.chunks_exact(2).map(|c| num_complex::Complex32::new(c[0], c[1])).collect();
            self.an.push(&iq);
            if self.correct {
                if f.discontinuity {
                    self.fb.clear();
                }
                self.fb.extend_from_slice(&iq);
                if self.fb.len() >= PD_BLOCK {
                    self.learn(e);
                }
            }
        }
    }

    fn state(&self, e: &Engine, spec: &TxSpec) -> pb::PsState {
        let on_air = e.tx.status.lock().on_air.clone();
        let window = self.sink.info.lock().window.is_some();
        let tones =
            spec.test.as_ref().and_then(|t| t.f2.map(|f2| (t.f1, f2))).and_then(|(a, b)| match spec.params.mode {
                TxMode::Usb | TxMode::DigU => Some((a, b)),
                TxMode::Lsb | TxMode::DigL => Some((-a, -b)),
                _ => None,
            });
        let r = self.an.result(tones);
        let imd = r.imd.as_ref();
        pb::PsState {
            monitor: true,
            measuring: self.keyed && window,
            blocks: r.blocks,
            feedback_dbfs: self.feedback_dbfs,
            span_hz: engine::ps::SPAN_HZ,
            spectrum_db: r.spectrum.iter().map(|v| v.max(-140.0)).collect(),
            imd3_dbc: imd.map(|i| i.imd3_dbc),
            imd5_dbc: imd.map(|i| i.imd5_dbc),
            imd7_dbc: imd.map(|i| i.imd7_dbc),
            tone_balance_db: imd.map(|i| i.tone_balance_db),
            note: if !window {
                "no DDC free for the measurement".into()
            } else if let Some(f) = self.frozen.as_ref().filter(|_| self.correct) {
                f.clone()
            } else if let Some(f) = self.idle.as_ref().filter(|_| self.correct) {
                f.clone()
            } else if r.blocks == 0 && !self.keyed {
                "transmit to measure (a two-tone test gives the IMD)".into()
            } else {
                String::new()
            },
            correction: if !self.correct {
                pb::PsCorrection::PsOff
            } else if self.frozen.is_some() {
                pb::PsCorrection::PsFrozen
            } else if self.updates == 0 {
                pb::PsCorrection::PsCollecting
            } else {
                pb::PsCorrection::PsCorrecting
            } as i32,
            updates: self.updates,
            am_am: self
                .fit
                .as_ref()
                .map(|f| f.am_am.iter().map(|v| if v.is_nan() { -1.0 } else { *v }).collect())
                .unwrap_or_default(),
            am_pm_deg: self
                .fit
                .as_ref()
                .map(|f| f.am_pm_deg.iter().map(|v| if v.is_nan() { 0.0 } else { *v }).collect())
                .unwrap_or_default(),
            correction_db: self.pd.table().iter().map(|c| 20.0 * c.norm().max(1e-6).log10()).collect(),
            correction_deg: self.pd.table().iter().map(|c| c.arg().to_degrees()).collect(),
            residual_db: self.fit.as_ref().map_or(0.0, |f| f.residual_db),
            peak: self.fit.as_ref().map_or(0.0, |f| f.peak),
            tx_lna_db: self.lna,
            auto_feedback: self.auto,
            kept: if self.kept.is_empty() {
                String::new()
            } else {
                format!("{}: {}", kept_key(self.band, self.drive4), self.kept)
            },
            splatter_db: {
                // The passband, Hz from the carrier (CW: the keyed carrier's own)
                // (the last over's: what was measured)
                let (cw, mode, l, h) = on_air
                    .map_or((spec.cw, spec.params.mode, spec.params.low_hz, spec.params.high_hz), |o| {
                        (o.cw, o.mode, o.low_hz, o.high_hz)
                    });
                let (lo, hi) = if cw {
                    (-100.0, 100.0)
                } else {
                    match mode {
                        TxMode::Usb | TxMode::DigU => (l, h),
                        TxMode::Lsb | TxMode::DigL => (-h, -l),
                        TxMode::Am | TxMode::Fm => (-h, h),
                    }
                };
                self.an.splatter_db(lo, hi)
            },
            level_adjust_db: if self.correct && self.updates > 0 { 20.0 * self.pd.full_scale().log10() } else { 0.0 },
        }
    }
}

async fn session(mut ws: WebSocket, app: Arc<App>, here: &crate::visitors::Here) -> Result<(), axum::Error> {
    let client = NEXT_CLIENT.fetch_add(1, Ordering::Relaxed);
    tracing::info!("client {client}: transmit link");
    let mut bound: Option<Bound> = None;
    let mut ps: Option<Ps> = None;
    let mut data = crate::data::DataSession::default();
    let mut sweeps = crate::sweep::Sweeps::default();
    let r = run(&mut ws, &app, here, client, &mut bound, &mut ps, &mut data, &mut sweeps).await;
    if let (Some(b), Some(mut p)) = (bound.as_ref(), ps.take()) {
        p.stop(&b.engine);
        b.engine.delete_receiver(p.id);
    }
    if let Some(b) = bound.as_ref() {
        ps_release(&b.engine, client);
    }
    if let Some(b) = bound {
        // The socket is gone: end any over now (the lease would, a little later), any rehearsal, and this session's
        // data transmission.
        sweeps.stop(&app, &b.engine, true);
        data.stop(&b.engine);
        let _ = b.engine.tx.cmd.send(TxCmd::Ptt(false));
        let _ = b.engine.tx.cmd.send(TxCmd::Rehearse(false));
        let _ = b.engine.tx.cmd.send(TxCmd::Tune(false));
        let _ = b.engine.tx.cmd.send(TxCmd::CwStop);
        let _ = b.engine.tx.cmd.send(TxCmd::Atu(false));
    }

    app.station.detach(client);
    if here.is_shut() {
        let _ = tokio::time::timeout(Duration::from_secs(1), ws.send(here.closed())).await;
    }
    r
}

fn mode_of(m: i32) -> TxMode {
    match pb::TxModeKind::try_from(m).unwrap_or(pb::TxModeKind::TxUsb) {
        pb::TxModeKind::TxCw => TxMode::Usb, // (CW doesn't use the audio chain)
        pb::TxModeKind::TxLsb => TxMode::Lsb,
        pb::TxModeKind::TxDigu => TxMode::DigU,
        pb::TxModeKind::TxDigl => TxMode::DigL,
        pb::TxModeKind::TxAm => TxMode::Am,
        pb::TxModeKind::TxFm => TxMode::Fm,
        pb::TxModeKind::TxUsb => TxMode::Usb,
    }
}

fn mode_pb(m: TxMode) -> pb::TxModeKind {
    match m {
        TxMode::Usb => pb::TxModeKind::TxUsb,
        TxMode::Lsb => pb::TxModeKind::TxLsb,
        TxMode::DigU => pb::TxModeKind::TxDigu,
        TxMode::DigL => pb::TxModeKind::TxDigl,
        TxMode::Am => pb::TxModeKind::TxAm,
        TxMode::Fm => pb::TxModeKind::TxFm,
    }
}

/// Apply a settings message to the spec: the mode and profile first, then each field given.
fn apply(spec: &mut TxSpec, s: &pb::TxSettings) {
    if let Some(m) = s.mode {
        spec.cw = m == pb::TxModeKind::TxCw as i32;
    }
    if let Some(v) = s.rade {
        spec.rade = v;
    }
    if let Some(v) = s.rade_version {
        spec.rade_version =
            if v == pb::RadeVersion::RadeV2 as i32 { engine::RadeVersion::V2 } else { engine::RadeVersion::V1 };
    }
    if let Some(c) = &s.cw {
        spec.cw_cfg.wpm = c.wpm.clamp(5.0, 60.0);
        spec.cw_cfg.hang_ms = c.hang_ms.clamp(0, 3_000);
        spec.cw_cfg.lead_ms = c.lead_ms.clamp(20, 250);
    }
    if spec.cw {
        // (the audio chain's settings stay as they were, for the next voice over)
        let mut rest = s.clone();
        rest.mode = None;
        rest.profile = None;
        return apply_rest(spec, &rest);
    }
    apply_rest(spec, s);
}

fn apply_rest(spec: &mut TxSpec, s: &pb::TxSettings) {
    let mode = s.mode.map(mode_of).unwrap_or(spec.params.mode);
    let profile = s.profile.and_then(|p| pb::TxProfile::try_from(p).ok()).unwrap_or(pb::TxProfile::ProfileCustom);
    let p = &mut spec.params;
    // The modulation's settings (AM's carrier; FM's deviation, emphasis and tone) aren't the voice profile's:
    // they stay across a profile change, as do the CFC's curve, the noise gate and the voice's correction (the
    // operator's own, the room's, the microphone's; data modes bypass them).
    let keep = (
        p.am_carrier,
        p.fm_deviation_hz,
        p.fm_preemphasis,
        p.fm_ctcss_hz,
        std::mem::take(&mut p.cfc),
        p.gate,
        std::mem::take(&mut p.voice_eq),
    );
    // (a profile the mode doesn't take: the mode's own, `Profile::supports`)
    let built_in = |b: Profile| Profile::params(b.for_mode(mode), mode);
    match profile {
        pb::TxProfile::ProfileFull => *p = built_in(Profile::Full),
        pb::TxProfile::ProfileDx => *p = built_in(Profile::Dx),
        pb::TxProfile::ProfileData => *p = built_in(Profile::Data),
        pb::TxProfile::ProfileEssb => *p = built_in(Profile::Essb),
        pb::TxProfile::ProfileRagchew => *p = built_in(Profile::Ragchew),
        pb::TxProfile::ProfileContest => *p = built_in(Profile::Contest),
        pb::TxProfile::ProfileCustom => {
            // Into or out of a data mode: its flat chain, or a voice profile back.
            if mode.is_data() && !p.mode.is_data() {
                *p = TxParams::data(mode);
            } else if !mode.is_data() && p.mode.is_data() {
                *p = TxParams::full(mode);
            }
            p.mode = mode;
        }
    }
    (p.am_carrier, p.fm_deviation_hz, p.fm_preemphasis, p.fm_ctcss_hz, p.cfc, p.gate, p.voice_eq) = keep;
    if let Some(f) = s.freq_mhz {
        spec.freq_hz = (f as f64 / 1000.0).clamp(0.0, 38.4e6);
    }
    if let Some(x) = &s.transverter {
        spec.xvtr = (!x.is_empty()).then(|| x.chars().take(16).collect());
    }
    if let Some(v) = s.low_hz {
        p.low_hz = v as f32;
    }
    if let Some(v) = s.high_hz {
        p.high_hz = v as f32;
    }
    if let Some(a) = &s.audio {
        if let Some(v) = a.mic_gain_db {
            p.mic_gain_db = v.clamp(-20.0, 40.0);
        }
        a.input_nr_on.map(|v| p.input_nr.on = v);
        a.input_nr_strength_pct.map(|v| p.input_nr.strength_pct = v);
        p.input_nr = p.input_nr.clamped();
        let g = &mut p.gate;
        a.gate_on.map(|v| g.on = v);
        a.gate_threshold_dbfs.map(|v| g.threshold_dbfs = v);
        a.gate_range_db.map(|v| g.range_db = v);
        a.gate_hold_ms.map(|v| g.hold_ms = v);
        a.gate_release_ms.map(|v| g.release_ms = v);
        a.gate_lookahead_ms.map(|v| g.lookahead_ms = v);
        // (NaN from a client: the default's value instead of poisoning the chain)
        let d = dsp::gate::GateParams::default();
        for (v, dv) in [
            (&mut g.threshold_dbfs, d.threshold_dbfs),
            (&mut g.range_db, d.range_db),
            (&mut g.hold_ms, d.hold_ms),
            (&mut g.release_ms, d.release_ms),
            (&mut g.lookahead_ms, d.lookahead_ms),
        ] {
            if !v.is_finite() {
                *v = dv;
            }
        }
        *g = g.clamped();
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        let (dd, ed) = (dsp::enhance::DeEsserParams::default(), dsp::enhance::EnhancerParams::default());
        let d = &mut p.deesser;
        a.deesser_on.map(|v| d.on = v);
        a.deesser_threshold_dbfs.map(|v| d.threshold_dbfs = fin(v, dd.threshold_dbfs));
        a.deesser_range_db.map(|v| d.range_db = fin(v, dd.range_db));
        a.deesser_hz.map(|v| d.hz = fin(v, dd.hz));
        *d = d.clamped();
        let n = &mut p.enhancer;
        a.bass_on.map(|v| n.bass_on = v);
        a.bass_hz.map(|v| n.bass_hz = fin(v, ed.bass_hz));
        a.bass_db.map(|v| n.bass_db = fin(v, ed.bass_db));
        a.exciter_on.map(|v| n.exciter_on = v);
        a.exciter_hz.map(|v| n.exciter_hz = fin(v, ed.exciter_hz));
        a.exciter_pct.map(|v| n.exciter_pct = fin(v, ed.exciter_pct));
        a.post_gain_db.map(|v| p.post_gain_db = fin(v, 0.0).clamp(0.0, 12.0));
        *n = n.clamped();
        let e = &mut p.expander;
        a.expander_on.map(|v| e.on = v);
        a.expander_threshold_dbfs.map(|v| e.threshold_dbfs = v.clamp(-90.0, 0.0));
        a.expander_ratio.map(|v| e.ratio = v.clamp(1.0, 10.0));
        a.expander_range_db.map(|v| e.range_db = v.clamp(-40.0, 0.0));
        a.rotator_sections.map(|v| p.rotator_sections = v.min(16));
        a.rotator_hz.map(|v| p.rotator_hz = v.clamp(50.0, 2_000.0));
        a.prefilter_hp_hz.map(|v| p.prefilter_hp_hz = v.clamp(0.0, 1_000.0));
        a.prefilter_lp_hz.map(|v| p.prefilter_lp_hz = if v <= 0.0 { 0.0 } else { v.clamp(1_000.0, 12_000.0) });
        a.prefilter_hp_order.map(|v| p.prefilter_hp_order = v.clamp(1, 8));
        a.prefilter_lp_order.map(|v| p.prefilter_lp_order = v.clamp(1, 8));
        a.eq_on.map(|v| p.eq_on = v);
        if let Some(g) = a.eq_graphic {
            if g != p.eq_graphic && a.eq.is_empty() {
                p.eq = crate::eq::convert(&p.eq, g);
            }
            p.eq_graphic = g;
        }
        if !a.eq.is_empty() {
            p.eq = crate::eq::from_pb(&a.eq, p.eq_graphic);
        }
        match a.voice_eq_on {
            Some(false) => p.voice_eq.clear(),
            Some(true) if a.voice_eq.len() == dsp::eq::GRAPHIC_HZ.len() => {
                p.voice_eq = a
                    .voice_eq
                    .iter()
                    .map(|&v| fin(v, 0.0).clamp(-dsp::voicematch::MAX_DB, dsp::voicematch::MAX_DB))
                    .collect();
            }
            _ => {}
        }
        let l = &mut p.leveller;
        a.leveller_on.map(|v| l.on = v);
        a.leveller_max_gain_db.map(|v| l.max_gain_db = v.clamp(0.0, 20.0));
        a.leveller_decay_ms.map(|v| l.decay_ms = v.clamp(10.0, 5_000.0));
        let c = &mut p.compressor;
        a.compressor_on.map(|v| c.on = v);
        a.compressor_threshold_dbfs.map(|v| c.threshold_dbfs = v.clamp(-50.0, 0.0));
        a.compressor_ratio.map(|v| c.ratio = v.clamp(1.0, 20.0));
        a.compressor_attack_ms.map(|v| c.attack_ms = v.clamp(0.1, 200.0));
        a.compressor_release_ms.map(|v| c.release_ms = v.clamp(10.0, 2_000.0));
        a.compressor_knee_db.map(|v| c.knee_db = v.clamp(0.0, 24.0));
        match (a.clipper_on, a.clip_db) {
            (Some(false), _) => p.clip_db = None,
            (Some(true), d) => p.clip_db = Some(d.unwrap_or(p.clip_db.unwrap_or(2.0)).clamp(0.0, 15.0)),
            (None, Some(d)) if p.clip_db.is_some() => p.clip_db = Some(d.clamp(0.0, 15.0)),
            _ => {}
        }
        a.cessb.map(|v| p.cessb = v);
        a.alc_release_ms.map(|v| p.alc_release_ms = v.clamp(10.0, 2_000.0));
        a.am_carrier.map(|v| p.am_carrier = v.clamp(0.25, 0.5));
        a.fm_deviation_hz.map(|v| p.fm_deviation_hz = v.clamp(500.0, 5_000.0));
        a.fm_preemphasis.map(|v| p.fm_preemphasis = v);
        if let Some(c) = &a.cfc {
            p.cfc = dsp::cfc::CfcSpec {
                on: c.on,
                precomp_db: c.precomp_db,
                post_eq: c.post_eq,
                post_eq_pre_db: c.post_eq_pre_db,
                points: c
                    .points
                    .iter()
                    .map(|q| dsp::cfc::Point { hz: q.hz, compress_db: q.compress_db, post_eq_db: q.post_eq_db })
                    .collect(),
            }
            .clamped();
        }
        // One of the standard tones (the nearest within 0.5 Hz), else none.
        a.fm_ctcss_hz
            .map(|v| p.fm_ctcss_hz = dsp::ctcss::TONES.iter().copied().find(|t| (t - v).abs() <= 0.5).unwrap_or(0.0));
    }
    if let Some(v) = s.drive_db {
        spec.drive_db = v.clamp(-60.0, 0.0);
    }
    if let Some(v) = s.drive4 {
        spec.drive4 = v.min(15) as u8;
    }
    if let Some(v) = s.pa {
        spec.pa = v;
    }
    if let Some(t) = &s.test {
        spec.test_cfg = engine::TestSignal {
            f1: t.f1_hz.clamp(20.0, 10_000.0),
            f2: (t.f2_hz > 0.0).then(|| t.f2_hz.clamp(20.0, 10_000.0)),
            level_db: t.level_dbfs.clamp(-60.0, 0.0),
            processed: t.processed,
        };
        spec.test = t.on.then(|| spec.test_cfg.clone());
    }
    if let Some(v) = s.ptt_out {
        spec.ptt_out = v;
    }
    if let Some(v) = s.rx_mute {
        spec.rx_mute = v;
    }
    if let Some(v) = s.tune_db {
        spec.tune_db = v.clamp(-30.0, 0.0);
    }
    if let Some(v) = s.loopback {
        spec.loopback = v;
    }
}

/// The complete settings, for the client.
fn settings_pb(spec: &TxSpec) -> pb::TxSettings {
    let p = &spec.params;
    let eq = crate::eq::to_pb(&p.eq);
    // (RADE: the modem's passband, whatever the settings')
    let (lo, hi) = if spec.rade && !spec.cw { (engine::radetx::LO_HZ, engine::radetx::HI_HZ) } else { p.clamped() };
    pb::TxSettings {
        freq_mhz: Some((spec.freq_hz * 1000.0).round() as i64),
        transverter: Some(spec.xvtr.clone().unwrap_or_default()),
        rade: Some(spec.rade),
        rade_version: Some(match spec.rade_version {
            engine::RadeVersion::V1 => pb::RadeVersion::RadeV1,
            engine::RadeVersion::V2 => pb::RadeVersion::RadeV2,
        } as i32),
        mode: Some(if spec.cw { pb::TxModeKind::TxCw } else { mode_pb(p.mode) } as i32),
        low_hz: Some(lo as i32),
        high_hz: Some(hi as i32),
        profile: None,
        audio: Some(pb::TxAudio {
            mic_gain_db: Some(p.mic_gain_db),
            input_nr_on: Some(p.input_nr.on),
            input_nr_strength_pct: Some(p.input_nr.strength_pct),
            gate_on: Some(p.gate.on),
            gate_threshold_dbfs: Some(p.gate.threshold_dbfs),
            gate_range_db: Some(p.gate.range_db),
            gate_hold_ms: Some(p.gate.hold_ms),
            gate_release_ms: Some(p.gate.release_ms),
            gate_lookahead_ms: Some(p.gate.lookahead_ms),
            deesser_on: Some(p.deesser.on),
            deesser_threshold_dbfs: Some(p.deesser.threshold_dbfs),
            deesser_range_db: Some(p.deesser.range_db),
            deesser_hz: Some(p.deesser.hz),
            bass_on: Some(p.enhancer.bass_on),
            bass_hz: Some(p.enhancer.bass_hz),
            bass_db: Some(p.enhancer.bass_db),
            exciter_on: Some(p.enhancer.exciter_on),
            exciter_hz: Some(p.enhancer.exciter_hz),
            exciter_pct: Some(p.enhancer.exciter_pct),
            post_gain_db: Some(p.post_gain_db),
            expander_on: Some(p.expander.on),
            expander_threshold_dbfs: Some(p.expander.threshold_dbfs),
            expander_ratio: Some(p.expander.ratio),
            expander_range_db: Some(p.expander.range_db),
            rotator_sections: Some(p.rotator_sections),
            rotator_hz: Some(p.rotator_hz),
            prefilter_hp_hz: Some(p.prefilter_hp_hz),
            prefilter_lp_hz: Some(p.prefilter_lp_hz),
            prefilter_hp_order: Some(p.prefilter_hp_order),
            prefilter_lp_order: Some(p.prefilter_lp_order),
            eq_on: Some(p.eq_on),
            eq_graphic: Some(p.eq_graphic),
            eq,
            voice_eq_on: Some(!p.voice_eq.is_empty()),
            voice_eq: p.voice_eq.clone(),
            leveller_on: Some(p.leveller.on),
            leveller_max_gain_db: Some(p.leveller.max_gain_db),
            leveller_decay_ms: Some(p.leveller.decay_ms),
            compressor_on: Some(p.compressor.on),
            compressor_threshold_dbfs: Some(p.compressor.threshold_dbfs),
            compressor_ratio: Some(p.compressor.ratio),
            compressor_attack_ms: Some(p.compressor.attack_ms),
            compressor_release_ms: Some(p.compressor.release_ms),
            compressor_knee_db: Some(p.compressor.knee_db),
            clipper_on: Some(p.clip_db.is_some()),
            clip_db: Some(p.clip_db.unwrap_or(0.0)),
            cessb: Some(p.cessb),
            alc_release_ms: Some(p.alc_release_ms),
            am_carrier: Some(p.am_carrier),
            fm_deviation_hz: Some(p.fm_deviation_hz),
            fm_preemphasis: Some(p.fm_preemphasis),
            fm_ctcss_hz: Some(p.fm_ctcss_hz),
            cfc: Some(pb::Cfc {
                on: p.cfc.on,
                precomp_db: p.cfc.precomp_db,
                post_eq: p.cfc.post_eq,
                post_eq_pre_db: p.cfc.post_eq_pre_db,
                points: p
                    .cfc
                    .points
                    .iter()
                    .map(|q| pb::CfcPoint { hz: q.hz, compress_db: q.compress_db, post_eq_db: q.post_eq_db })
                    .collect(),
            }),
        }),
        drive_db: Some(spec.drive_db),
        drive4: Some(spec.drive4 as u32),
        pa: Some(spec.pa),
        loopback: Some(spec.loopback),
        tune_db: Some(spec.tune_db),
        rx_mute: Some(spec.rx_mute),
        ptt_out: Some(spec.ptt_out),
        cw: Some(pb::CwSettings { wpm: spec.cw_cfg.wpm, hang_ms: spec.cw_cfg.hang_ms, lead_ms: spec.cw_cfg.lead_ms }),
        test: Some({
            let t = &spec.test_cfg;
            pb::TestSignal {
                on: spec.test.is_some(),
                f1_hz: t.f1,
                f2_hz: t.f2.unwrap_or(0.0),
                level_dbfs: t.level_db,
                processed: t.processed,
            }
        }),
    }
}

/// Idle, whether `now` says nothing new beside `last`: the levels that move on their own (the mic's, and the
/// amplifier's readings: its voltages, temperatures, power, current, hours) left out, as those go once a second
/// then; its state, band, faults and settings still count. (Its 5 V and 26 V readings move on almost every poll:
/// counted, the status went out about 8 times a second for nothing.)
fn same_when_idle(last: &pb::TxStatus, now: &pb::TxStatus) -> bool {
    let quiet = |st: &pb::TxStatus| {
        let mut q = st.clone();
        q.mic_rx_dbfs = 0.0;
        q.mic_dbfs = 0.0;
        if let Some(a) = q.amp.as_mut() {
            (a.fwd_w, a.rev_w, a.swr, a.swr_atu, a.drive_w) = (0.0, 0.0, 0.0, 0.0, 0.0);
            (a.temp_c, a.temp2_c, a.temp3_c) = (0.0, 0.0, 0.0);
            (a.supply_v, a.hv_v, a.drain_a, a.diss_w, a.dc_in_w, a.vcc5_v, a.vcc26_v) =
                (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
            (a.carrier_khz, a.op_time_s) = (0, 0);
        }
        q
    };
    quiet(last) == quiet(now)
}

/// Before anything this client keys: the transmitter set as this client has it (another window or page on the radio may
/// have set it since, or have been closed).
fn own(b: &Bound, client: u64, spec: &TxSpec) {
    let _ = b.engine.tx.cmd.send(TxCmd::Own { by: client, spec: spec.clone(), keying: true });
}

fn status_msg(client: u64, bound: &Option<Bound>, spec: &TxSpec, mic_rx_dbfs: f32, monitor: bool) -> S {
    let Some(b) = bound else {
        return S::TxStatus(pb::TxStatus {
            refused: "take a radio first".into(),
            settings: Some(settings_pb(spec)),
            lease_ms: engine::tx::LEASE.as_millis() as u32,
            encoders: crate::encoders::infos(),
            ..Default::default()
        });
    };
    let t = {
        let mut s = b.engine.tx.status.lock();
        s.meters_read = true;
        s.clone()
    };
    let refused = match (b.can_transmit, b.marked) {
        // (not for what another client has it set to: this one's own goes in as it keys)
        (true, _) => t.refused.clone().filter(|_| !(t.refused_by_spec && t.spec_by != client)),
        (false, true) => Some("this radio is marked receive only (in its settings, under Radios)".to_string()),
        (false, false) => Some("this radio is receive only".to_string()),
    };
    S::TxStatus(pb::TxStatus {
        can_transmit: b.can_transmit,
        refused: refused.unwrap_or_default(),
        ptt: t.ptt,
        tune: t.tune,
        keyed: t.keyed,
        ext: t.ext.clone(),
        on_air_hz: t.on_air.as_ref().filter(|_| t.keyed).map_or(0.0, |o| o.freq_hz),
        radio_state: t.state.map(|s| format!("{s:?}")).unwrap_or_default(),
        faults: t.faults.iter().map(|f| f.to_string()).collect(),
        reason: t.reason.unwrap_or_default(),
        warning: t.warning.unwrap_or_default(),
        fwd_w: t.fwd_w,
        max_power_w: t.max_power_w,
        swr_backoff: t.swr_backoff,
        swr_trip: t.swr_trip,
        rev_w: t.rev_w,
        swr: t.swr,
        temp_c: t.temp_c,
        current_a: t.current_a,
        backoff_db: t.backoff_db,
        keyed_s: t.keyed_s,
        timeout_s: t.timeout_s,
        cw_pending: t.cw_pending,
        monitor,
        rehearse: t.rehearse,
        voice_match: Some(voice_match_pb(&t.voice_match)),
        settings: Some(settings_pb(spec)),
        filter_oc: t.filter_oc as u32,
        rx_oc: t.rx_oc as u32,
        atu_busy: t.atu_busy,
        transverter: t.transverter.clone(),
        atu: t.atu.clone(),
        atu_failed: t.atu_failed,
        atu_swr: t.atu_swr.unwrap_or(0.0),
        io_board: t.io.map(|io| pb::IoBoard {
            version: io.version as u32,
            firmware: format!("{}.{}", io.fw.0, io.fw.1),
            inputs: io.inputs as u32,
            tuner: io.tuner as u32,
            fault: io.fault as u32,
        }),
        starved: t.starved,
        mic_dbfs: t.meters.mic_dbfs,
        expander_db: t.meters.expander_db,
        gate_dbfs: t.meters.gate_dbfs,
        gate_db: t.meters.gate_db,
        gate_open: t.meters.gate_open,
        input_nr_db: t.meters.nr_db,
        input_nr_voice: t.meters.nr_voice,
        eq_dbfs: t.meters.eq_dbfs,
        deesser_db: t.meters.deesser_db,
        bass_db: t.meters.bass_db,
        exciter_dbfs: t.meters.exciter_dbfs,
        leveller_db: t.meters.leveller_db,
        compressor_db: t.meters.compressor_db,
        expander_dbfs: t.meters.expander_dbfs,
        deesser_dbfs: t.meters.deesser_dbfs,
        compressor_dbfs: t.meters.compressor_dbfs,
        out_avg_dbfs: 10.0 * t.meters.out_pow.max(1e-12).log10(),
        modulation: t.meters.modulation,
        amp: b.engine.amp.status().map(|a| crate::amp::status_pb(&a, t.freq_hz, !t.transverter.is_empty())),
        cfc_gains: t.cfc_gains.iter().map(|g| ((g + 24.0) * 4.0).round().clamp(0.0, 255.0) as u8).collect(),
        cfc_db: t.meters.cfc_db,
        clip_db: t.meters.clip_db,
        alc_db: t.meters.alc_db,
        out_dbfs: t.meters.out_dbfs,
        mic_rx_dbfs,
        lease_ms: engine::tx::LEASE.as_millis() as u32,
        encoders: crate::encoders::infos(),
        data_source: t.data.as_ref().map(|d| d.label.clone()).unwrap_or_default(),
        sent_spectrum: crate::txlog::spectrum_bytes(&t.sent_spectrum),
        sent_spectrum_hz: engine::tx::SPEC_HZ,
        audio_spectrum: engine::audiospec::bytes(&t.audio_spectrum),
        audio_sent_spectrum: engine::audiospec::bytes(&t.audio_sent_spectrum),
        audio_in_spectrum: engine::audiospec::bytes(&t.audio_in_spectrum),
        audio_spectrum_lo_hz: engine::audiospec::LO_HZ,
        audio_spectrum_hi_hz: engine::audiospec::HI_HZ,
        data: t.data.as_ref().map(crate::data::status_pb),
    })
}

fn voice_match_pb(v: &dsp::tx::VoiceMatchState) -> pb::VoiceMatchState {
    pb::VoiceMatchState {
        running: v.running,
        speech_s: v.speech_s,
        need_s: v.need_s,
        gains: v.gains.map_or(vec![], |g| g.to_vec()),
        done: v.done,
    }
}

/// A TX monitor stream's receiving end: 20 ms blocks of 48 kHz audio.
type MonRx = tokio::sync::mpsc::Receiver<Vec<f32>>;

/// A transmitter's two monitors: the chain's output, and the I/Q as sent.
type Monitors<'a> = (&'a engine::tx::Monitor, &'a engine::tx::Monitor);

fn monitors(b: &Bound) -> Monitors<'_> {
    (&b.engine.tx.monitor, &b.engine.tx.monitor_sent)
}

/// One monitor stream of this page's, open or not as wanted.
fn mon_one(m: &engine::tx::Monitor, want: bool, mon: &mut Option<MonRx>) {
    if want == mon.is_some() {
        return;
    }
    *mon = None;
    let mut to = m.lock();
    // (this page's, just closed, and any whose page has gone)
    to.retain(|t| !t.is_closed());
    if want {
        let (tx, rx) = tokio::sync::mpsc::channel(25);
        to.push(tx);
        *mon = Some(rx);
    }
}

/// The TX monitor's streams as the page asked (`m`) on a transmitter's monitors: each opened (a channel of its own)
/// when wanted and not open, closed when open and not wanted. Another page's on the same transmitter are left alone:
/// a computer and a phone both show what's sent.
fn mon_set((chain, sent): Monitors, m: &pb::TxMonitor, mon: &mut Option<MonRx>, mon_s: &mut Option<MonRx>) {
    mon_one(chain, m.audio, mon);
    // (and the I/Q as sent, its own stream)
    mon_one(sent, m.audio && m.as_sent, mon_s);
}

/// The TX monitor across a binding (a hello, or the radio taken, lost or changed on /ws/rx): off on the transmitter
/// it was on (`old`), and on the one bound now (`new`) as the page last asked (`want`). The page asks only when
/// something it shows changes, so without this one asked before the radio was taken (a page's start, or its return
/// after a server restart: /ws/tx says hello before /ws/rx takes the radio), or kept on another radio or on the same
/// one before its restart, never came: no Monitor, and no transmission on a decoder window's waterfall.
fn mon_follow(
    old: Option<Monitors>,
    new: Option<Monitors>,
    want: Option<&pb::TxMonitor>,
    mon: &mut Option<MonRx>,
    mon_s: &mut Option<MonRx>,
) {
    if let Some((chain, sent)) = old {
        mon_one(chain, false, mon);
        mon_one(sent, false, mon_s);
    }
    *mon = None;
    *mon_s = None;
    if let (Some(n), Some(m)) = (new, want) {
        mon_set(n, m, mon, mon_s);
    }
}

/// Everything that may be on the air, off: PTT, the carrier, CW, the tuner, a rehearsal, a data transmission (and
/// a voice measurement: the page that started it is gone).
fn stop_all(engine: &Engine) {
    for c in [
        TxCmd::SweepStop,
        TxCmd::Ptt(false),
        TxCmd::Rehearse(false),
        TxCmd::Tune(false),
        TxCmd::CwStop,
        TxCmd::Atu(false),
        TxCmd::DataCancel { id: 0, now: true },
        TxCmd::VoiceMatch(false),
    ] {
        let _ = engine.tx.cmd.send(c);
    }
}

/// PureSignal as asked (`c`) on the bound radio: started (its kept correction restored), stopped (kept), reset, its
/// correction and automatic feedback level on or off. True when it stopped.
fn ps_apply(app: &App, client: u64, b: &Bound, spec: &TxSpec, ps: &mut Option<Ps>, c: &pb::PsControl) -> bool {
    let mut stopped = false;
    // (one session's at a time: another window of the same user's already running it keeps it)
    let free = {
        let mut o = b.engine.tx.pd.owner.lock();
        if c.monitor && o.is_none_or(|x| x == client) {
            *o = Some(client);
        }
        *o == Some(client)
    };
    if c.monitor && ps.is_none() && b.can_transmit && free {
        let store = Store::new(
            app.station.db().clone(),
            station::mac_string(&b.engine.radio.mac),
            app.station.radio_file(&b.engine.radio.mac, "ps"),
        );
        let p = Ps::start(&b.engine, spec.freq_hz, spec.drive4, Some(store));
        tracing::info!(
            "PureSignal on: {}@{}{}",
            p.band,
            p.drive4,
            if p.kept.is_empty() { " (nothing kept: learning)" } else { "" }
        );
        *ps = Some(p);
    } else if !c.monitor
        && let Some(mut p) = ps.take()
    {
        p.stop(&b.engine);
        b.engine.delete_receiver(p.id);
        stopped = true;
    }
    if ps.is_none() {
        ps_release(&b.engine, client);
    }
    if let Some(p) = ps.as_mut() {
        if c.reset {
            p.reset(&b.engine);
            p.forget();
        }
        p.auto = c.auto_feedback;
        if c.correct != p.correct {
            p.set_correct(&b.engine, c.correct);
        }
    }
    stopped
}

/// This session's hold on the radio's PureSignal let go (if it has it).
fn ps_release(e: &Engine, client: u64) {
    let mut o = e.tx.pd.owner.lock();
    if *o == Some(client) {
        *o = None;
    }
}

/// The bound radio's overs as they end (for the TX log).
fn listen_overs(engine: &Engine) -> tokio::sync::mpsc::UnboundedReceiver<Arc<engine::tx::OverRecord>> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    engine.tx.overs.lock().push(tx);
    rx
}

fn bind(app: &App, user: &str, client: u64) -> Option<Bound> {
    let (id, engine) = app.station.attach(user, client)?;
    let r = app.station.radios().into_iter().find(|r| r.id == id);
    let receive_only = r.as_ref().is_none_or(|r| r.receive_only);
    let marked = r.as_ref().is_some_and(|r| r.marked_receive_only);
    let can_transmit = !receive_only && engine.radio.can_transmit();
    let radio = crate::txlog::Radio {
        mac: station::mac_string(&engine.radio.mac),
        address: engine.ip.to_string(),
        name: r.map(|r| r.name).unwrap_or_default(),
    };
    // (its key jack keys through the controllers, from the first binding of this engine on)
    if let Some(rx) = engine.tx.jack.lock().take() {
        crate::ctldev::forward_jack(app.ctldevs.clone(), radio.mac.clone(), rx);
    }
    Some(Bound { engine, can_transmit, marked, radio })
}

/// The server computer's microphone for this connection (`TxHostMic`).
#[derive(Default)]
struct HostMic {
    sub: Option<crate::hostaudio::MicSub>,
    codec: i32,
    /// Opus for the page's copy (low delay: 2.5 ms ahead), made when first needed.
    opus: Option<opus::Encoder>,
    buf: Vec<u8>,
    /// Each frame measured for VOX too (`TxHostMic.vox`).
    vox: bool,
}

impl HostMic {
    fn device(&self) -> &str {
        self.sub.as_ref().map_or("", |s| s.device())
    }

    fn close(&mut self) {
        self.sub = None;
    }

    fn set_codec(&mut self, c: i32) {
        if c != self.codec {
            self.codec = c;
            self.opus = None;
        }
    }

    /// A frame for the page (0x23): the header's tick its number, Opus or PCM as the page asked.
    fn page_frame(&mut self, f: &crate::hostaudio::MicFrame) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(af::HLEN + 2 * f.samples.len());
        if self.codec == pb::Codec::Opus as i32 {
            if self.opus.is_none() {
                let mut e = opus::Encoder::new(48_000, opus::Channels::Mono, opus::Application::LowDelay).ok()?;
                let _ = e.set_bitrate(opus::Bitrate::Bits(64_000));
                self.opus = Some(e);
                self.buf.resize(4_000, 0);
            }
            let n = self.opus.as_mut()?.encode_float(&f.samples, &mut self.buf).ok()?;
            af::header(&mut out, 0, f.seq as u16, af::CODEC_OPUS, 0, f.seq as u64, 48_000, 1);
            out.extend_from_slice(&self.buf[..n]);
        } else {
            af::header(&mut out, 0, f.seq as u16, af::CODEC_PCM, 0, f.seq as u64, 48_000, 1);
            for &x in f.samples.iter() {
                out.extend_from_slice(&((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
            }
        }
        out[0] = af::TYPE_HOST_MIC;
        Some(out)
    }
}

/// A mic frame's (0x21) flags and number (the header's tick).
fn mic_flags(h: &[u8]) -> (u8, u32) {
    (h[7], u32::from_le_bytes([h[8], h[9], h[10], h[11]]))
}

/// VOX's reading of microphone frame `frame`, through the chain's front as `p` sets it: its number moved back by the
/// delays the audio measured has come through (it began that many frames earlier), so VOX's lead counts from there.
fn vox_reading(m: &mut dsp::vox::VoxMeter, x: &[f32], p: &TxParams, frame: u32) -> pb::TxVox {
    let r = m.process(x, p);
    pb::TxVox {
        frame: frame.wrapping_sub(r.lag_frames),
        level_dbfs: r.level_dbfs,
        gate_open: r.gate_open,
        gate_dbfs: r.gate_dbfs,
    }
}

/// Where the server computer's microphone frames go: this connection's radio's transmitter, as the page's own
/// microphone's would (None: no radio bound).
fn to_tx(bound: &Option<Bound>) -> Option<crate::hostaudio::ToTx> {
    let cmd = bound.as_ref()?.engine.tx.cmd.clone();
    Some(Box::new(move |x| {
        let _ = cmd.send(TxCmd::Audio(x));
    }))
}

#[allow(clippy::too_many_arguments)]
async fn run(
    ws: &mut WebSocket,
    app: &Arc<App>,
    here: &crate::visitors::Here,
    client: u64,
    bound: &mut Option<Bound>,
    ps: &mut Option<Ps>,
    data: &mut crate::data::DataSession,
    sweeps: &mut crate::sweep::Sweeps,
) -> Result<(), axum::Error> {
    // A program's own audio (TCI) for this transmitter, while this user's browser serves CAT.
    let (tci_tx, mut tci_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<f32>>();
    // The footswitch and paddle of this user's controllers on the server computer (ctldev).
    let (dev_tx, mut dev_rx) = tokio::sync::mpsc::unbounded_channel::<crate::ctldev::DevKey>();
    let mut routed: Option<String> = None;
    // (blocked or signed out: at once, whatever it was doing, so a transmission ends now)
    let r = tokio::select! {
        biased;
        _ = here.shut() => Ok(()),
        r = run_inner(ws, app, client, bound, ps, data, sweeps, &tci_tx, &mut tci_rx, &mut routed, (&dev_tx, &mut dev_rx)) => r,
    };
    if let Some(u) = routed {
        app.links.tx_audio_unroute(&u, &tci_tx);
        app.links.specs.gone(client);
        app.ctldevs.unroute(&u, &dev_tx);
    }
    r
}

#[allow(clippy::too_many_arguments)]
async fn run_inner(
    ws: &mut WebSocket,
    app: &Arc<App>,
    client: u64,
    bound: &mut Option<Bound>,
    ps: &mut Option<Ps>,
    data: &mut crate::data::DataSession,
    sweeps: &mut crate::sweep::Sweeps,
    tci_tx: &tokio::sync::mpsc::UnboundedSender<Vec<f32>>,
    tci_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<f32>>,
    routed: &mut Option<String>,
    (dev_tx, dev_rx): (
        &tokio::sync::mpsc::UnboundedSender<crate::ctldev::DevKey>,
        &mut tokio::sync::mpsc::UnboundedReceiver<crate::ctldev::DevKey>,
    ),
) -> Result<(), axum::Error> {
    let mut stopping = app.stopping.clone();
    let mut events = app.station.subscribe();
    let mut user: Option<String> = None;
    let mut spec = TxSpec::default();
    // The TX log: each over of the bound radio as it ends (a new channel at each binding), logged as the page's
    // station (its call and locator, as it last said).
    let mut overs: Option<tokio::sync::mpsc::UnboundedReceiver<Arc<engine::tx::OverRecord>>> = None;
    let mut station = pb::TxStation::default();
    let mut opus: Option<opus::Decoder> = None;
    let mut pcm = vec![0f32; 5_760];
    let mut mic_peak = 0f32;
    // When a program's audio (TCI) last came: the microphone stands aside while it flows.
    let mut tci_last: Option<Instant> = None;
    let mut mic_rx_dbfs = -120f32;
    // The TX monitor: processed TX audio from the engine, out as 0x22 frames (Opus).
    let mut mon: Option<tokio::sync::mpsc::Receiver<Vec<f32>>> = None;
    let mut mon_enc = crate::audio::Stream::new(0, pb::Codec::Opus, 64_000);
    let mut mon_tick = 0u64;
    // The as-sent monitor (TxMonitor.as_sent): the same, as receiver 1.
    let mut mon_s: Option<tokio::sync::mpsc::Receiver<Vec<f32>>> = None;
    let mut mon_s_enc = crate::audio::Stream::new(1, pb::Codec::Opus, 64_000);
    let mut mon_s_tick = 0u64;
    // The monitor as the page last asked for it (applied again whenever a radio is bound: mon_follow).
    let mut mon_want: Option<pb::TxMonitor> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(66));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_sent: Option<pb::TxStatus> = None;
    let mut last_send = Instant::now();
    // PureSignal as the page last asked for it (re-applied whenever a radio is bound).
    let mut ps_want: Option<pb::PsControl> = None;
    // The server computer's microphone (TxHostMic): its frames to the page, and to the transmitter as the page says.
    let mut host = HostMic::default();
    // VOX's ear: the microphone through the chain's front (mic gain, Input NR, the noise gate), for the frames the page
    // asks it of (its own, or the server computer's).
    let mut vox = dsp::vox::VoxMeter::new();
    let mut vox_opus: Option<opus::Decoder> = None;
    loop {
        tokio::select! {
            m = ws.recv() => {
                let Some(m) = m else { return Ok(()) };
                let b = match m? {
                    Message::Binary(b) => b,
                    Message::Close(_) => return Ok(()),
                    _ => continue,
                };
                if b.first() == Some(&0x21) {
                    // Mic audio.
                    let Some(h) = b.get(..16) else { continue };
                    let hlen = h[1] as usize;
                    let Some(payload) = b.get(hlen..) else { continue };
                    let (flags, frame) = mic_flags(h);
                    if bound.is_none() && flags & af::FLAG_MIC_VOX == 0 {
                        continue;
                    }
                    let samples: Vec<f32> = if h[6] == wire::meters::audio::CODEC_OPUS {
                        // (frames for VOX only have a decoder of their own: the voice keyer's or a recording's frames,
                        // from another encoder, may be going to the transmitter meanwhile, and one decoder can't follow
                        // two streams)
                        let opus = if flags & af::FLAG_MIC_VOX_ONLY != 0 { &mut vox_opus } else { &mut opus };
                        let d = match opus.as_mut() {
                            Some(d) => d,
                            None => opus.insert(opus::Decoder::new(48_000, opus::Channels::Mono).map_err(axum::Error::new)?),
                        };
                        match d.decode_float(payload, &mut pcm, false) {
                            Ok(n) => pcm[..n].to_vec(),
                            Err(_) => continue,
                        }
                    } else {
                        payload.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32_768.0).collect()
                    };
                    // (VOX's reading: the frame through the chain's front as it's set, so what Input NR and the gate
                    // take out doesn't key; a frame for VOX only goes no further)
                    if flags & af::FLAG_MIC_VOX != 0 {
                        ws.send(msg(0, S::TxVox(vox_reading(&mut vox, &samples, &spec.params, frame)))).await?;
                    }
                    let Some(bd) = bound.as_ref().filter(|_| flags & af::FLAG_MIC_VOX_ONLY == 0) else { continue };
                    if tci_last.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
                        continue;
                    }
                    mic_peak = samples.iter().fold(mic_peak, |a, v| a.max(v.abs()));
                    let _ = bd.engine.tx.cmd.send(TxCmd::Audio(samples));
                    continue;
                }
                let Some(cm) = wire::parse_client(&b) else { continue };
                let req = cm.req_id;
                match cm.msg {
                    Some(C::Hello(h)) => {
                        let Some(u) = user_name(&h.session) else {
                            ws.send(error(req, pb::ErrorCode::InvalidArgument, "/ws/tx needs the session /ws/rx gave")).await?;
                            continue;
                        };
                        let old = bound.take();
                        *bound = bind(app, &u, client);
                        mon_follow(old.as_ref().map(monitors), bound.as_ref().map(monitors), mon_want.as_ref(), &mut mon, &mut mon_s);
                        if let (Some(b), Some(m)) = (bound.as_ref(), mon_want.as_ref()) {
                            let _ = b.engine.tx.cmd.send(TxCmd::Rehearse(m.rehearse && b.can_transmit));
                        }
                        if let Some(s) = host.sub.as_ref() {
                            s.set_to_tx(to_tx(bound));
                        }
                        app.links.tx_audio_route(&u, tci_tx.clone());
                        app.ctldevs.route(&u, dev_tx.clone());
                        *routed = Some(u.clone());
                        overs = None;
                        // (RADE's callsign: the station as this page said; one that hasn't, a saved session's)
                        if station.call.is_empty() {
                            spec.call = crate::sessions::station_of(app, &crate::txlog::key(app, &u)).0;
                        }
                        app.links.specs.set(&u, client, &spec);
                        if let Some(b) = bound.as_ref() {
                            let _ = b.engine.tx.cmd.send(TxCmd::Own { by: client, spec: spec.clone(), keying: false });
                            data.listen(&b.engine);
                            sweeps.listen(&b.engine);
                            overs = Some(listen_overs(&b.engine));
                            if let Some(w) = &ps_want {
                                ps_apply(app, client, b, &spec, ps, w);
                            }
                        }
                        user = Some(u);
                        ws.send(msg(req, status_msg(client, bound, &spec, mic_rx_dbfs, mon.is_some()))).await?;
                    }
                    Some(C::Ping(_)) => {}
                    Some(C::TxHostMic(m)) => {
                        if host.device() != m.device {
                            host.close();
                            if !m.device.is_empty() {
                                let st = match app.host_audio.listen(&m.device).await {
                                    Ok(s) => {
                                        let o = s.opened().clone();
                                        s.set_to_tx(to_tx(bound));
                                        host.sub = Some(s);
                                        pb::TxHostMicState { device: m.device.clone(), name: o.name, instead: o.instead, error: String::new() }
                                    }
                                    Err(e) => pb::TxHostMicState { device: m.device.clone(), error: e, ..Default::default() },
                                };
                                ws.send(msg(req, S::TxHostMicState(st))).await?;
                            } else {
                                ws.send(msg(req, S::TxHostMicState(pb::TxHostMicState::default()))).await?;
                            }
                        }
                        host.set_codec(m.codec);
                        host.vox = m.vox;
                        if let Some(s) = host.sub.as_ref() {
                            if m.sending { s.start(m.from_frame) } else { s.stop() }
                        }
                    }
                    Some(C::TxSettings(s)) => {
                        apply(&mut spec, &s);
                        if let Some(u) = user.as_deref() {
                            app.links.specs.set(u, client, &spec);
                        }
                        if let Some(b) = bound.as_ref() {
                            let _ = b.engine.tx.cmd.send(TxCmd::Own { by: client, spec: spec.clone(), keying: false });
                        }
                        ws.send(msg(req, status_msg(client, bound, &spec, mic_rx_dbfs, mon.is_some()))).await?;
                    }
                    Some(C::Ptt(p)) => {
                        let Some(b) = bound.as_ref() else {
                            ws.send(error(req, pb::ErrorCode::NotBound, "take a radio first")).await?;
                            continue;
                        };
                        if p.on && !b.can_transmit {
                            ws.send(error(req, pb::ErrorCode::PermissionDenied, "this radio is receive only")).await?;
                            continue;
                        }
                        let c = match (p.on, p.tune, p.auto) {
                            (true, true, _) => TxCmd::Tune(true),
                            (true, false, false) => TxCmd::Ptt(true),
                            (true, false, true) => TxCmd::PttAuto(true),
                            (false, _, _) => TxCmd::Ptt(false),
                        };
                        if p.on {
                            own(b, client, &spec);
                        }
                        let _ = b.engine.tx.cmd.send(c);
                        if !p.on {
                            let _ = b.engine.tx.cmd.send(TxCmd::Tune(false));
                        }
                    }
                    Some(C::CwKey(k)) => {
                        if let Some(b) = bound.as_ref().filter(|b| b.can_transmit) {
                            if k.down {
                                own(b, client, &spec);
                            }
                            let _ = b.engine.tx.cmd.send(TxCmd::CwKey { down: k.down, client_ms: k.client_ms });
                        }
                    }
                    Some(C::TxMonitor(m)) => {
                        // (kept: asked before a radio is bound, or for another, it's applied when one is)
                        if let Some(b) = bound.as_ref() {
                            mon_set(monitors(b), &m, &mut mon, &mut mon_s);
                            let _ = b.engine.tx.cmd.send(TxCmd::Rehearse(m.rehearse && b.can_transmit));
                        }
                        mon_want = Some(m);
                    }
                    Some(C::TxStation(s)) => {
                        station = pb::TxStation { call: s.call.chars().take(16).collect(), locator: s.locator.chars().take(8).collect() };
                        // (RADE sends it at the end of each over)
                        if spec.call != station.call && !station.call.is_empty() {
                            spec.call = station.call.clone();
                            if let Some(u) = user.as_deref() {
                                app.links.specs.set(u, client, &spec);
                            }
                            if let Some(b) = bound.as_ref() {
                                let _ = b.engine.tx.cmd.send(TxCmd::Own { by: client, spec: spec.clone(), keying: false });
                            }
                        }
                    }
                    Some(C::TxHistory(q)) => {
                        let Some(u) = user.as_deref() else { continue };
                        let page = crate::txlog::history(app, &crate::txlog::key(app, u), &q);
                        ws.send(msg(req, S::TxHistoryPage(page))).await?;
                    }
                    Some(C::TxOverGet(g)) => {
                        let Some(u) = user.as_deref() else { continue };
                        match crate::txlog::get(app, &crate::txlog::key(app, u), g.id) {
                            Some(o) => ws.send(msg(req, S::TxOver(o))).await?,
                            None => ws.send(error(req, pb::ErrorCode::NotFound, "no such over in this session's log")).await?,
                        }
                    }
                    Some(C::TxHistoryDelete(d)) => {
                        let Some(u) = user.as_deref() else { continue };
                        let n = crate::txlog::delete(app, &crate::txlog::key(app, u), &d);
                        tracing::info!("TX log: {n} over(s) removed from {u}'s");
                        let page = crate::txlog::history(app, &crate::txlog::key(app, u), &pb::TxHistory::default());
                        ws.send(msg(req, S::TxHistoryPage(page))).await?;
                    }
                    Some(C::PsControl(c)) => {
                        // (kept: a page asks as it connects, maybe before its radio is bound; applied when it is)
                        ps_want = Some(pb::PsControl { reset: false, ..c });
                        if let Some(b) = bound.as_ref() {
                            if ps_apply(app, client, b, &spec, ps, &c) {
                                ws.send(msg(req, S::PsState(pb::PsState::default()))).await?;
                            }
                            if let Some(p) = ps.as_ref() {
                                ws.send(msg(req, S::PsState(p.state(&b.engine, &spec)))).await?;
                            }
                            else if c.monitor {
                                let note = "PureSignal is running in another window on this radio".to_string();
                                ws.send(msg(req, S::PsState(pb::PsState { monitor: true, note, ..Default::default() }))).await?;
                            }
                        }
                    }
                    Some(C::CwText(t)) => {
                        if let Some(b) = bound.as_ref().filter(|b| b.can_transmit) {
                            let c = if t.stop { TxCmd::CwStop } else { TxCmd::CwText(t.text.chars().take(1_000).collect(), if t.wpm.is_finite() { t.wpm } else { 0.0 }) };
                            if !t.stop {
                                own(b, client, &spec);
                            }
                            let _ = b.engine.tx.cmd.send(c);
                        }
                    }
                    Some(C::TxRenew(_)) => {
                        if let Some(b) = bound.as_ref() {
                            let _ = b.engine.tx.cmd.send(TxCmd::Renew);
                        }
                    }
                    Some(C::AtuTune(a)) => {
                        let Some(b) = bound.as_ref() else {
                            ws.send(error(req, pb::ErrorCode::NotBound, "take a radio first")).await?;
                            continue;
                        };
                        if a.on && !b.can_transmit {
                            ws.send(error(req, pb::ErrorCode::PermissionDenied, "this radio is receive only")).await?;
                            continue;
                        }
                        if a.on {
                            own(b, client, &spec);
                        }
                        let _ = b.engine.tx.cmd.send(TxCmd::Atu(a.on));
                    }
                    Some(C::SweepPlanGet(g)) => {
                        if let Some(b) = bound.as_ref() {
                            ws.send(msg(req, S::SweepPlan(crate::sweep::plan(&b.engine, b.can_transmit, g.points)))).await?;
                        }
                    }
                    Some(C::SweepStart(m)) => {
                        let st = match bound.as_ref() {
                            Some(b) => {
                                let antenna = app.station.radios().into_iter().find(|r| station::mac_string(&r.mac) == b.radio.mac).map(|r| r.antenna).unwrap_or_default();
                                let info = station::sweeps::Info { mac: b.radio.mac.clone(), radio: b.radio.name.clone(), antenna, ..Default::default() };
                                sweeps.start(&b.engine, b.can_transmit, info, &m)
                            }
                            None => pb::SweepState { id: m.id, state: "refused".into(), reason: "take a radio first".into(), ..Default::default() },
                        };
                        ws.send(msg(req, S::SweepState(st))).await?;
                    }
                    Some(C::SweepStop(_)) => {
                        if let Some(b) = bound.as_ref()
                            && let Some(st) = sweeps.stop(app, &b.engine, false)
                        {
                            ws.send(msg(req, S::SweepState(st))).await?;
                        }
                    }
                    Some(C::AmpCommand(c)) => {
                        let r = match bound.as_ref() {
                            None => Err("take a radio first".to_string()),
                            Some(b) => crate::amp::command(&c).and_then(|c| b.engine.amp.command(c)),
                        };
                        match r {
                            Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                            Err(e) => ws.send(error(req, pb::ErrorCode::Conflict, e)).await?,
                        }
                    }
                    Some(C::TxClear(_)) => {
                        if let Some(b) = bound.as_ref() {
                            let _ = b.engine.tx.cmd.send(TxCmd::Clear);
                        }
                    }
                    Some(C::TxVoiceMatch(m)) => {
                        let Some(b) = bound.as_ref() else {
                            ws.send(error(req, pb::ErrorCode::NotBound, "take a radio first")).await?;
                            continue;
                        };
                        let _ = b.engine.tx.cmd.send(TxCmd::VoiceMatch(m.start));
                        ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                    }
                    Some(C::DataTx(m)) => {
                        let Some(b) = bound.as_ref() else {
                            ws.send(msg(req, S::DataTxState(pb::DataTxState { id: m.id, state: pb::data_tx_state::State::Refused as i32, reason: "take a radio first".into(), ..Default::default() }))).await?;
                            continue;
                        };
                        own(b, client, &spec);
                        if let Some(r) = data.start(&b.engine, b.can_transmit, m) {
                            ws.send(msg(req, S::DataTxState(r))).await?;
                        }
                    }
                    Some(C::DataTxUpdate(u)) => {
                        if let Some(b) = bound.as_ref()
                            && let Some(r) = data.update(&b.engine, u)
                        {
                            crate::ftfiles::on_air(app, user.as_deref(), &r);
                            ws.send(msg(req, S::DataTxState(r))).await?;
                        }
                    }
                    Some(C::DataTxCancel(c)) => {
                        if let Some(b) = bound.as_ref() {
                            data.cancel(&b.engine, &c);
                        }
                    }
                    Some(C::DataTxCheck(c)) => {
                        ws.send(msg(req, S::DataTxChecked(data.check(&c)))).await?;
                    }
                    _ => {}
                }
            }
            a = async { mon.as_mut().unwrap().recv().await }, if mon.is_some() => {
                let Some(a) = a else { mon = None; continue };
                let n = a.len() as u64;
                let f = engine::AudioFrame { tick: mon_tick, utc_ns: None, rate: 48_000, channels: 1, samples: a, discontinuity: false, signal_db: 0.0, nr_load: f32::NAN, snr_db: f32::NAN, carrier_hz: f32::NAN, carrier_db: f32::NAN, open: true, binaural: false, adaptive: None };
                mon_tick += n * 1_600;
                if let Some(mut m) = mon_enc.encode(&f, &|_| None) {
                    m[0] = wire::meters::audio::TYPE_TX_MONITOR;
                    ws.send(Message::Binary(m.into())).await?;
                }
            }
            a = async { mon_s.as_mut().unwrap().recv().await }, if mon_s.is_some() => {
                let Some(a) = a else { mon_s = None; continue };
                let n = a.len() as u64;
                let f = engine::AudioFrame { tick: mon_s_tick, utc_ns: None, rate: 48_000, channels: 1, samples: a, discontinuity: false, signal_db: 0.0, nr_load: f32::NAN, snr_db: f32::NAN, carrier_hz: f32::NAN, carrier_db: f32::NAN, open: true, binaural: false, adaptive: None };
                mon_s_tick += n * 1_600;
                if let Some(mut m) = mon_s_enc.encode(&f, &|_| None) {
                    m[0] = wire::meters::audio::TYPE_TX_MONITOR;
                    ws.send(Message::Binary(m.into())).await?;
                }
            }
            _ = async { ps.as_ref().unwrap().notify.notified().await }, if ps.is_some() => {
                if let (Some(p), Some(b)) = (ps.as_mut(), bound.as_ref()) {
                    p.drain(&b.engine);
                }
            }
            Some(rec) = async { overs.as_mut().unwrap().recv().await }, if overs.is_some() => {
                if let (Some(b), Some(u)) = (bound.as_ref(), user.as_deref()) {
                    // (the station as this page said; one that hasn't: a saved session's as kept)
                    let key = crate::txlog::key(app, u);
                    let (call, locator) = if station.call.is_empty() { crate::sessions::station_of(app, &key) } else { (station.call.clone(), station.locator.clone()) };
                    let o = crate::txlog::over(&rec, &b.radio, &call, &locator, &key);
                    let o = crate::txlog::keep(app, o);
                    ws.send(msg(0, S::TxOver(o))).await?;
                }
            }
            Some(ev) = sweeps.rx.recv() => {
                if let Some(b) = bound.as_ref()
                    && let Some(st) = sweeps.event(app, &b.engine, ev)
                {
                    ws.send(msg(0, S::SweepState(st))).await?;
                }
            }
            Some(ev) = data.rx.recv() => {
                if let Some(st) = data.event(ev) {
                    crate::ftfiles::on_air(app, user.as_deref(), &st);
                    ws.send(msg(0, S::DataTxState(st))).await?;
                }
            }
            // (the server computer's microphone, for the page: the transmitter has its frames from the device already)
            f = async { host.sub.as_mut().unwrap().rx.recv().await }, if host.sub.is_some() => {
                let Some(f) = f else { host.sub = None; continue };
                if let Some(m) = host.page_frame(&f) {
                    ws.send(Message::Binary(m.into())).await?;
                }
                if host.vox {
                    ws.send(msg(0, S::TxVox(vox_reading(&mut vox, &f.samples, &spec.params, f.seq)))).await?;
                }
            }
            Some(a) = tci_rx.recv() => {
                if let Some(b) = bound.as_ref().filter(|b| b.can_transmit) {
                    tci_last = Some(Instant::now());
                    // (the microphone stands aside while a program's audio flows, the server computer's too)
                    if let Some(s) = host.sub.as_ref() {
                        s.hold(Instant::now() + Duration::from_millis(250));
                    }
                    mic_peak = a.iter().fold(mic_peak, |m, v| m.max(v.abs()));
                    let _ = b.engine.tx.cmd.send(TxCmd::Audio(a));
                }
            }
            Some(k) = dev_rx.recv() => {
                // A controller's footswitch or paddle on the server computer: the key as the page's own (the radio's
                // guards in the engine); a voice mode's PTT to the page, whose microphone and PTT rules it is.
                let Some(b) = bound.as_ref() else { continue };
                match k {
                    // (each edge keyed also to this page, for its sidetone: the page's own keying plays one)
                    crate::ctldev::DevKey::Cw { down, at_ms } => {
                        if !down || (spec.cw && b.can_transmit) {
                            if down {
                                own(b, client, &spec);
                            }
                            let _ = b.engine.tx.cmd.send(TxCmd::CwKey { down, client_ms: at_ms });
                            let delay_ms = sidetone_delay(at_ms, app.ctldevs.now_ms());
                            ws.send(msg(0, S::CtlSidetone(pb::CtlSidetone { down, delay_ms }))).await?;
                        }
                    }
                    crate::ctldev::DevKey::Ptt { on, toggle } if spec.cw => {
                        if !toggle && (!on || b.can_transmit) {
                            if on {
                                own(b, client, &spec);
                            }
                            let _ = b.engine.tx.cmd.send(TxCmd::CwKey { down: on, client_ms: app.ctldevs.now_ms() });
                            ws.send(msg(0, S::CtlSidetone(pb::CtlSidetone { down: on, delay_ms: 0.0 }))).await?;
                        }
                        // (a release to the page too: a PTT it keyed in a voice mode the moment before goes)
                        if !on {
                            ws.send(msg(0, S::CtlPtt(pb::CtlPtt { on }))).await?;
                        }
                    }
                    crate::ctldev::DevKey::Ptt { on, .. } => ws.send(msg(0, S::CtlPtt(pb::CtlPtt { on }))).await?,
                }
            }
            _ = tick.tick() => {
                // (the server computer's microphone: to this connection's radio as it is now, and what it sent heard on
                // the meter as the page's microphone's is)
                if let Some(s) = host.sub.as_ref() {
                    s.set_to_tx(to_tx(bound));
                    mic_peak = mic_peak.max(s.take_peak());
                }
                // (the microphone's device stopped, unplugged most likely: the same choice opened again, which is the
                // default now if it's gone; the page told, and it starts sending afresh if it was)
                if let Some(e) = host.sub.as_ref().and_then(|s| s.error()) {
                    let device = host.device().to_string();
                    host.close();
                    tracing::info!("the microphone's device stopped ({e}): opening it again");
                    let st = match app.host_audio.listen(&device).await {
                        Ok(s) => {
                            let o = s.opened().clone();
                            s.set_to_tx(to_tx(bound));
                            host.sub = Some(s);
                            pb::TxHostMicState { device, name: o.name, instead: o.instead, error: String::new() }
                        }
                        Err(e2) => pb::TxHostMicState { device, error: format!("the device stopped ({e}), and can't be opened again: {e2}"), ..Default::default() },
                    };
                    ws.send(msg(0, S::TxHostMicState(st))).await?;
                }
                if let Some(b) = bound.as_ref()
                    && let Some(st) = sweeps.tick(&b.engine)
                {
                    ws.send(msg(0, S::SweepState(st))).await?;
                }
                // (a streamed data transmission's progress: what has gone out)
                if let Some(st) = data.tick() {
                    ws.send(msg(0, S::DataTxState(st))).await?;
                }
                // A program holds PTT through CAT, which this user's browser serves: its connection renews the lease.
                if let (Some(b), Some(u)) = (bound.as_ref(), user.as_deref())
                    && (app.links.renews_for(u) || app.ctldevs.renews_for(u))
                {
                    let _ = b.engine.tx.cmd.send(TxCmd::Renew);
                }
                // The PureSignal panel: following the TX frequency; its state 3 times a second while keyed (and
                // once more after), every 2 s otherwise.
                if let (Some(p), Some(b)) = (ps.as_mut(), bound.as_ref()) {
                    // (what's on the air, while it is: a data transmission's carrier is its own, not this page's)
                    let (f, d) = {
                        let st = b.engine.tx.status.lock();
                        st.on_air.as_ref().filter(|_| st.keyed).map_or((spec.freq_hz, spec.drive4), |o| (o.freq_hz, o.drive4))
                    };
                    p.retune(&b.engine, f, d);
                    p.loopback = spec.loopback;
                    p.drain(&b.engine);
                    let every = if p.keyed { 330 } else { 2_000 };
                    if p.last_sent.elapsed() >= Duration::from_millis(every) {
                        p.last_sent = Instant::now();
                        ws.send(msg(0, S::PsState(p.state(&b.engine, &spec)))).await?;
                    }
                }
                mic_rx_dbfs = if mic_peak > 0.0 { 20.0 * mic_peak.log10() } else { -120.0 };
                mic_peak = 0.0;
                let S::TxStatus(st) = status_msg(client, bound, &spec, mic_rx_dbfs, mon.is_some()) else { unreachable!() };
                // Every tick while anything is happening; once a second when idle and unchanged.
                let busy = st.ptt || st.tune || st.keyed;
                let same = last_sent.as_ref().is_some_and(|l| same_when_idle(l, &st));
                if busy || !same || last_send.elapsed() > Duration::from_secs(1) {
                    ws.send(msg(0, S::TxStatus(st.clone()))).await?;
                    last_sent = Some(st);
                    last_send = Instant::now();
                }
            }
            ev = events.recv() => {
                // (lagged: events were missed, perhaps the take itself, in a burst such as a server's start: checked
                // all the same, as /ws/rx does, or this socket could stay unbound with its user holding the radio)
                if matches!(ev, Err(tokio::sync::broadcast::error::RecvError::Closed)) { continue; }
                // The user may have taken or lost a radio on /ws/rx.
                if let Some(u) = user.as_ref() {
                    let new = bind(app, u, client);
                    let changed = match (bound.as_ref(), new.as_ref()) {
                        (Some(a), Some(b)) => !Arc::ptr_eq(&a.engine, &b.engine),
                        (None, None) => false,
                        _ => true,
                    };
                    // The same radio, marked receive only (or cleared) since: anything on the air stops at once.
                    if !changed && let (Some(b), Some(n)) = (bound.as_mut(), new.as_ref()) && (b.can_transmit, b.marked) != (n.can_transmit, n.marked) {
                        b.can_transmit = n.can_transmit;
                        b.marked = n.marked;
                        if !b.can_transmit {
                            stop_all(&b.engine);
                            if let Some(mut p) = ps.take() {
                                p.stop(&b.engine);
                                b.engine.delete_receiver(p.id);
                            }
                            ps_release(&b.engine, client);
                            tracing::info!("TX: the radio was marked receive only: transmitting stopped");
                        }
                    }
                    if changed {
                        let was = bound.take();
                        if let Some(old) = was.as_ref() {
                            if let Some(st) = sweeps.stop(app, &old.engine, true) {
                                ws.send(msg(0, S::SweepState(st))).await?;
                            }
                            data.stop(&old.engine);
                            stop_all(&old.engine);
                            if let Some(mut p) = ps.take() {
                                p.stop(&old.engine);
                                old.engine.delete_receiver(p.id);
                            }
                            ps_release(&old.engine, client);
                        }
                        *bound = new;
                        overs = None;
                        mon_follow(was.as_ref().map(monitors), bound.as_ref().map(monitors), mon_want.as_ref(), &mut mon, &mut mon_s);
                        if let Some(b) = bound.as_ref() {
                            let _ = b.engine.tx.cmd.send(TxCmd::Own { by: client, spec: spec.clone(), keying: false });
                            data.listen(&b.engine);
                            sweeps.listen(&b.engine);
                            overs = Some(listen_overs(&b.engine));
                            if let Some(w) = &ps_want {
                                ps_apply(app, client, b, &spec, ps, w);
                            }
                            if let Some(m) = &mon_want {
                                let _ = b.engine.tx.cmd.send(TxCmd::Rehearse(m.rehearse && b.can_transmit));
                            }
                        }
                    } else if new.is_none() {
                        app.station.detach(client);
                    }
                }
            }
            _ = stopping.changed() => {
                let _ = ws.send(Message::Close(Some(axum::extract::ws::CloseFrame { code: 1001, reason: "server stopping".into() }))).await;
                return Ok(());
            }
        }
    }
}

/// How far ahead of now a controller's keyed edge is, for the page's sidetone (ms, never behind).
fn sidetone_delay(at_ms: f64, now_ms: f64) -> f32 {
    (at_ms - now_ms).clamp(0.0, 1000.0) as f32
}

#[cfg(test)]
mod tests {
    /// A profile with the mode it's for (Data a data mode's, the others USB's).
    fn with_mode(prof: super::pb::TxProfile) -> super::pb::TxSettings {
        use super::pb;
        let m = if prof == pb::TxProfile::ProfileData { pb::TxModeKind::TxDigu } else { pb::TxModeKind::TxUsb };
        pb::TxSettings { profile: Some(prof as i32), mode: Some(m as i32), ..Default::default() }
    }

    /// RADE from the settings: on with DIGU or DIGL (the sideband), its mic gain and Input NR kept, its passband the
    /// modem's in what the page is told; off again with the next mode that says so, and CW leaves it as it was.
    #[test]
    fn rade_settings() {
        use super::{TxMode, TxSpec, apply, pb, settings_pb};
        let mut spec = TxSpec::default();
        let on = pb::TxSettings {
            mode: Some(pb::TxModeKind::TxDigl as i32),
            rade: Some(true),
            profile: Some(pb::TxProfile::ProfileData as i32),
            audio: Some(pb::TxAudio { input_nr_on: Some(true), mic_gain_db: Some(3.0), ..Default::default() }),
            ..Default::default()
        };
        apply(&mut spec, &on);
        assert!(
            spec.rade && spec.params.mode == TxMode::DigL && spec.params.input_nr.on && spec.params.mic_gain_db == 3.0
        );
        let s = settings_pb(&spec);
        assert_eq!(
            (s.rade, s.low_hz, s.high_hz, s.mode),
            (Some(true), Some(600), Some(2_400), Some(pb::TxModeKind::TxDigl as i32))
        );
        assert!(spec.chain_params().constant_envelope == false && spec.chain_params().low_hz == 600.0);
        apply(&mut spec, &pb::TxSettings { mode: Some(pb::TxModeKind::TxCw as i32), ..Default::default() });
        assert!(spec.rade && spec.cw);
        apply(
            &mut spec,
            &pb::TxSettings { mode: Some(pb::TxModeKind::TxUsb as i32), rade: Some(false), ..Default::default() },
        );
        assert!(!spec.rade && !spec.cw && spec.params.mode == TxMode::Usb);
    }

    /// RADE's version: V1 to begin with, V2 when the settings say, kept by settings that don't, back to V1 when they
    /// say; the page told which.
    #[test]
    fn rade_version_settings() {
        use super::{TxSpec, apply, pb, settings_pb};
        use engine::RadeVersion;
        let mut spec = TxSpec::default();
        assert_eq!(spec.rade_version, RadeVersion::V1);
        assert_eq!(settings_pb(&spec).rade_version, Some(pb::RadeVersion::RadeV1 as i32));
        apply(
            &mut spec,
            &pb::TxSettings {
                rade: Some(true),
                rade_version: Some(pb::RadeVersion::RadeV2 as i32),
                ..Default::default()
            },
        );
        assert_eq!((spec.rade, spec.rade_version), (true, RadeVersion::V2));
        assert_eq!(settings_pb(&spec).rade_version, Some(pb::RadeVersion::RadeV2 as i32));
        apply(&mut spec, &pb::TxSettings { mode: Some(pb::TxModeKind::TxDigu as i32), ..Default::default() });
        assert_eq!(spec.rade_version, RadeVersion::V2);
        apply(&mut spec, &pb::TxSettings { rade_version: Some(pb::RadeVersion::RadeV1 as i32), ..Default::default() });
        assert_eq!(spec.rade_version, RadeVersion::V1);
        apply(
            &mut spec,
            &pb::TxSettings { rade_version: Some(pb::RadeVersion::Unspecified as i32), ..Default::default() },
        );
        assert_eq!(spec.rade_version, RadeVersion::V1);
    }

    /// A mic frame's VOX flags and number, as the page writes them: the header's byte 7 and its tick.
    #[test]
    fn a_mic_frame_says_whether_vox_wants_it_and_its_number() {
        use super::{af, mic_flags};
        let mut h = [0u8; 16];
        h[0] = 0x21;
        h[1] = 16;
        h[7] = af::FLAG_MIC_VOX | af::FLAG_MIC_VOX_ONLY;
        h[8..12].copy_from_slice(&0x0102_0304u32.to_le_bytes());
        assert_eq!(mic_flags(&h), (12, 0x0102_0304));
        // (a page that knows nothing of VOX's flags: zeros, every frame for the transmitter as before)
        assert_eq!(mic_flags(&[0x21, 16, 0, 0, 7, 0, 1, 0, 0, 0, 0, 0, 0, 0, 3, 17]), (0, 0));
    }

    /// VOX's reading: through Input NR and the gate as the settings have them, its frame moved back by their delays.
    #[test]
    fn vox_reads_through_input_nr_and_the_gate() {
        use super::{TxMode, TxParams, vox_reading};
        let mut p = TxParams::full(TxMode::Usb);
        let x: Vec<f32> =
            (0..960).map(|i| 0.1 * (2.0 * std::f32::consts::PI * 1_000.0 * i as f32 / 48_000.0).sin()).collect();
        // Both off: the frame's own level, the frame itself.
        p.input_nr.on = false;
        let mut m = dsp::vox::VoxMeter::new();
        let r = (0..5).map(|n| vox_reading(&mut m, &x, &p, 100 + n)).last().unwrap();
        assert!(r.frame == 104 && r.gate_open && (r.level_dbfs - -20.0).abs() < 0.3, "{r:?}");
        // Input NR and the gate on: 30 ms late, so from two frames back (and at frame 0 the count wraps, as the
        // frames' numbers do).
        p.input_nr.on = true;
        p.gate = dsp::gate::GateParams { on: true, ..Default::default() };
        let mut m = dsp::vox::VoxMeter::new();
        assert_eq!(vox_reading(&mut m, &x, &p, 0).frame, u32::MAX - 1);
        assert_eq!(vox_reading(&mut m, &x, &p, 50).frame, 48);
        // Hum under the gate's threshold: shut, the level held down by its range.
        let quiet: Vec<f32> = x.iter().map(|v| v * 10f32.powf(-35.0 / 20.0)).collect();
        p.input_nr.on = false;
        let r = (0..50).map(|n| vox_reading(&mut m, &quiet, &p, n)).last().unwrap();
        assert!(!r.gate_open && r.level_dbfs < -80.0 && (r.gate_dbfs - -55.0).abs() < 1.0, "{r:?}");
    }

    #[test]
    fn the_monitor_asked_for_follows_every_binding() {
        use super::{MonRx, mon_follow, mon_set, pb};
        type M = engine::tx::Monitor;
        let radio = || (M::default(), M::default());
        // (a block through a transmitter's monitor reaches the page's stream)
        let flows = |m: &M, rx: &mut Option<MonRx>| {
            let to = m.lock().clone();
            !to.is_empty()
                && to.iter().all(|t| t.try_send(vec![0.5; 960]).is_ok())
                && rx.as_mut().is_some_and(|r| r.try_recv().is_ok_and(|b| b.len() == 960))
        };
        let (mut mon, mut mon_s): (Option<MonRx>, Option<MonRx>) = (None, None);
        let want = pb::TxMonitor { audio: true, rehearse: false, as_sent: false };

        // Asked before any radio is bound (a page's start, or after a server restart: /ws/tx's hello came before /ws/rx
        // took the radio): nothing to open yet; bound, it's opened there.
        let a = radio();
        mon_follow(None, Some((&a.0, &a.1)), Some(&want), &mut mon, &mut mon_s);
        assert!(flows(&a.0, &mut mon), "the chain's output, on the radio bound after it was asked for");
        assert!(a.1.lock().is_empty() && mon_s.is_none(), "the I/Q as sent, not asked for");

        // Another radio bound (or the same one after its restart, a new transmitter): off on the old, on the new.
        let b = radio();
        mon_follow(Some((&a.0, &a.1)), Some((&b.0, &b.1)), Some(&want), &mut mon, &mut mon_s);
        assert!(a.0.lock().is_empty(), "left on the radio no longer bound");
        assert!(flows(&b.0, &mut mon), "on the radio bound now");

        // The radio lost: off, and nothing open; taken again: on.
        mon_follow(Some((&b.0, &b.1)), None, Some(&want), &mut mon, &mut mon_s);
        assert!(b.0.lock().is_empty() && mon.is_none());
        mon_follow(None, Some((&b.0, &b.1)), Some(&want), &mut mon, &mut mon_s);
        assert!(flows(&b.0, &mut mon));

        // The I/Q as sent asked for too, then neither.
        mon_set((&b.0, &b.1), &pb::TxMonitor { as_sent: true, ..want }, &mut mon, &mut mon_s);
        assert!(flows(&b.0, &mut mon) && flows(&b.1, &mut mon_s));
        mon_set((&b.0, &b.1), &pb::TxMonitor { audio: false, rehearse: false, as_sent: true }, &mut mon, &mut mon_s);
        assert!(b.0.lock().is_empty() && b.1.lock().is_empty() && mon.is_none() && mon_s.is_none());

        // Never asked for: a binding opens nothing.
        let c = radio();
        mon_follow(Some((&b.0, &b.1)), Some((&c.0, &c.1)), None, &mut mon, &mut mon_s);
        assert!(c.0.lock().is_empty() && c.1.lock().is_empty() && mon.is_none() && mon_s.is_none());
    }

    #[test]
    fn two_pages_on_a_transmitter_both_get_its_monitor() {
        use super::{MonRx, mon_follow, mon_set, pb};
        let r = (engine::tx::Monitor::default(), engine::tx::Monitor::default());
        let send = || r.0.lock().iter().for_each(|t| drop(t.try_send(vec![0.5; 960])));
        let got = |m: &mut Option<MonRx>| m.as_mut().is_some_and(|m| m.try_recv().is_ok());
        let on = pb::TxMonitor { audio: true, rehearse: false, as_sent: false };
        let off = pb::TxMonitor { audio: false, ..on };
        let (mut pc, mut phone, mut none): (Option<MonRx>, Option<MonRx>, Option<MonRx>) = (None, None, None);
        mon_set((&r.0, &r.1), &on, &mut pc, &mut none);
        mon_set((&r.0, &r.1), &on, &mut phone, &mut none);
        send();
        assert!(got(&mut pc) && got(&mut phone), "the second to ask doesn't take it from the first");
        // (asked again, still one stream)
        mon_set((&r.0, &r.1), &on, &mut phone, &mut none);
        assert_eq!(r.0.lock().len(), 2);
        // One turns it off, or lets the radio go: the other's goes on.
        mon_set((&r.0, &r.1), &off, &mut phone, &mut none);
        send();
        assert!(got(&mut pc) && phone.is_none() && r.0.lock().len() == 1);
        mon_set((&r.0, &r.1), &on, &mut phone, &mut none);
        mon_follow(Some((&r.0, &r.1)), None, Some(&on), &mut pc, &mut none);
        send();
        assert!(got(&mut phone) && pc.is_none() && r.0.lock().len() == 1);
        // A page gone without a word: off the list when the next asks.
        drop(phone);
        mon_set((&r.0, &r.1), &on, &mut pc, &mut none);
        assert_eq!(r.0.lock().len(), 1);
    }

    #[test]
    fn a_controllers_edge_sounds_when_it_keys_never_before_now() {
        assert_eq!(super::sidetone_delay(1060.0, 1000.0), 60.0);
        assert_eq!(super::sidetone_delay(990.0, 1000.0), 0.0);
        assert_eq!(super::sidetone_delay(1e9, 0.0), 1000.0);
    }

    #[test]
    fn idle_the_amplifiers_readings_are_no_change_its_state_is() {
        use super::{pb, same_when_idle};
        let amp = |vcc5: f32, op: u32, state: i32, fault: &str| pb::AmpStatus {
            vcc5_v: vcc5,
            vcc26_v: 25.3,
            hv_v: 43.7,
            op_time_s: op,
            temp_c: 31.0,
            state,
            fault: fault.into(),
            model: "ACOM 700S".into(),
            ..Default::default()
        };
        let st = |a: pb::AmpStatus, mic: f32| pb::TxStatus {
            amp: Some(a),
            mic_dbfs: mic,
            temp_c: 40.0,
            ..Default::default()
        };
        let last = st(amp(5.088, 1768261, 1, ""), -60.0);
        // (its readings and the mic's moving: nothing new)
        assert!(same_when_idle(&last, &st(amp(5.091, 1768262, 1, ""), -55.0)));
        assert!(same_when_idle(
            &last,
            &st(pb::AmpStatus { temp_c: 33.0, supply_v: 13.9, drain_a: 0.1, ..amp(5.07, 1768261, 1, "") }, -60.0)
        ));
        // (its state, a fault, the radio's own readings: new)
        assert!(!same_when_idle(&last, &st(amp(5.088, 1768261, 2, ""), -60.0)));
        assert!(!same_when_idle(&last, &st(amp(5.088, 1768261, 1, "SWR"), -60.0)));
        assert!(!same_when_idle(&last, &pb::TxStatus { temp_c: 41.0, ..st(amp(5.088, 1768261, 1, ""), -60.0) }));
        // (the amplifier gone or come)
        assert!(!same_when_idle(&last, &pb::TxStatus { amp: None, ..st(amp(5.088, 1768261, 1, ""), -60.0) }));
    }

    #[test]
    fn the_test_signal_is_set_while_it_is_off() {
        let mut spec = super::TxSpec::default();
        let t = |on, peak| super::pb::TxSettings {
            test: Some(super::pb::TestSignal { on, f1_hz: 700.0, f2_hz: 1_900.0, level_dbfs: peak, processed: false }),
            ..Default::default()
        };
        super::apply(&mut spec, &t(false, -12.0));
        assert!(spec.test.is_none());
        let echo = super::settings_pb(&spec).test.unwrap();
        assert_eq!((echo.on, echo.f1_hz, echo.level_dbfs), (false, 700.0, -12.0));
        // On: the settings it was given; off again: still kept.
        super::apply(&mut spec, &t(true, -12.0));
        assert_eq!(spec.test.as_ref().map(|t| t.level_db), Some(-12.0));
        super::apply(&mut spec, &t(false, -12.0));
        assert_eq!(super::settings_pb(&spec).test.unwrap().level_dbfs, -12.0);
    }

    #[test]
    fn kept_corrections() {
        assert_eq!(chrono_utc(1_796_869_200_000), "2026-12-10 02:20Z");
        assert_eq!(chrono_utc(0), "1970-01-01 00:00Z");
        let dir = std::env::temp_dir().join(format!("hl2trx-ps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let table: Vec<[f32; 2]> = (0..dsp::pd::BINS).map(|i| [1.0 + i as f32 * 0.001, -0.01]).collect();
        let kept = |updates| Kept { table: table.clone(), updates, saved_ms: 1_796_869_200_000, tx_lna_db: 2 };
        // The old file (by band alone) is taken into the database once, then moved aside.
        let path = dir.join("ps-001cc0a23f15.json");
        let mut old = KeptFile::new();
        old.insert("20m".into(), kept(7));
        std::fs::write(&path, serde_json::to_string(&old).unwrap()).unwrap();
        let db = Arc::new(station::db::Db::memory());
        let store = Store::new(db.clone(), "00:1c:c0:a2:3f:15".into(), Some(path.clone()));
        assert!(!path.exists() && path.with_extension("json.imported").exists());
        let back = store.read();
        assert_eq!(back["20m"].updates, 7);
        assert_eq!(kept_text(&back["20m"]), "kept 2026-12-10 02:20Z (7 updates)");
        // By band and drive: its own; else the nearest drive's on the band; else the band's from before.
        store.put("20m@10", Some(&kept(3)));
        store.put("20m@15", Some(&kept(9)));
        let f = store.read();
        assert_eq!(kept_for(&f, "20m", 15).map(|(k, v)| (k, v.updates)), Some(("20m@15", 9)));
        assert_eq!(kept_for(&f, "20m", 11).map(|(k, _)| k), Some("20m@10"));
        assert_eq!(kept_for(&f, "20m", 14).map(|(k, _)| k), Some("20m@15"));
        assert!(kept_for(&f, "40m", 15).is_none());
        // Always the latest: a save replaces what was kept; forgetting removes it; another radio's apart.
        store.put("20m@15", Some(&kept(12)));
        assert_eq!(store.read()["20m@15"].updates, 12);
        store.put("20m@15", None);
        assert!(!store.read().contains_key("20m@15"));
        assert!(Store::new(db, "00:1c:c0:a2:3f:14".into(), None).read().is_empty());
        let pd = dsp::pd::Predistorter::from_table(
            back["20m"].table.iter().map(|&[a, b]| num_complex::Complex32::new(a, b)).collect(),
        );
        assert!(pd.is_some());
        // Damaged or foreign tables aren't used.
        assert!(dsp::pd::Predistorter::from_table(vec![num_complex::Complex32::new(1.0, 0.0); 3]).is_none());
        assert!(
            dsp::pd::Predistorter::from_table(vec![num_complex::Complex32::new(f32::NAN, 0.0); dsp::pd::BINS])
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    /// The passband graph's curve: log-spaced points to the span asked, the band flat, outside it nothing; a
    /// client's nonsense (NaN, out of range) harmless.
    #[test]
    fn the_passband_graphs_curve() {
        let q =
            |s: &str| axum::extract::Query::<ResponseQ>::try_from_uri(&format!("/x?{s}").parse().unwrap()).unwrap().0;
        let (hz, db) = response(&q("mode=usb&lo=300&hi=2700&hp=0&lp=0&fmax=6000&n=100"));
        assert_eq!(hz.len(), 100);
        assert!(
            (hz[0] - 20.0).abs() < 1e-3
                && (hz[99] - 6000.0).abs() < 0.5
                && (hz[50] / hz[49] - hz[1] / hz[0]).abs() < 1e-4
        );
        let at = |f: f32| db[hz.iter().position(|h| *h >= f).unwrap()];
        assert!(at(1_000.0).abs() < 0.2 && at(150.0) < -60.0 && at(4_000.0) < -60.0);
        // a 6 dB/oct high-pass at 600 Hz: about 1 dB down at 1.2 kHz
        let (hz2, db2) = response(&q("mode=usb&lo=300&hi=2700&hp=600&hpo=1&lp=0&fmax=6000&n=200"));
        let i = hz2.iter().position(|h| *h >= 1_200.0).unwrap();
        assert!((db2[i] + 0.97).abs() < 0.2, "{}", db2[i]);
        let (hz3, db3) = response(&q("mode=am&lo=NaN&hi=99999&hp=-5&hpo=99&lp=5&lpo=0&fmax=NaN&n=9999"));
        assert_eq!(hz3.len(), 400);
        assert!(db3.iter().all(|d| d.is_finite()));
    }

    #[test]
    fn a_profile_the_mode_doesnt_take_gives_the_modes_own() {
        // (what makes a profile itself: the modulation's settings, the gate and the CFC stay across a change)
        let shape =
            |p: &TxParams| (p.mode, p.low_hz, p.high_hz, p.clip_db, p.compressor, p.eq.clone(), p.eq_on, p.enhancer);
        let mut spec = TxSpec::default();
        let set = |m: pb::TxModeKind, prof: pb::TxProfile| pb::TxSettings {
            mode: Some(m as i32),
            profile: Some(prof as i32),
            ..Default::default()
        };
        for (m, prof, want) in [
            // (taken: as it is, fitted to the mode)
            (pb::TxModeKind::TxAm, pb::TxProfile::ProfileEssb, TxParams::essb(TxMode::Am)),
            (pb::TxModeKind::TxFm, pb::TxProfile::ProfileDx, TxParams::dx(TxMode::Fm)),
            (pb::TxModeKind::TxFm, pb::TxProfile::ProfileData, TxParams::data(TxMode::Fm)),
            (pb::TxModeKind::TxLsb, pb::TxProfile::ProfileContest, TxParams::contest(TxMode::Lsb)),
            // (not taken: the mode's own)
            (pb::TxModeKind::TxFm, pb::TxProfile::ProfileEssb, TxParams::full(TxMode::Fm)),
            (pb::TxModeKind::TxAm, pb::TxProfile::ProfileContest, TxParams::full(TxMode::Am)),
            (pb::TxModeKind::TxAm, pb::TxProfile::ProfileData, TxParams::full(TxMode::Am)),
            (pb::TxModeKind::TxUsb, pb::TxProfile::ProfileData, TxParams::full(TxMode::Usb)),
            (pb::TxModeKind::TxDigu, pb::TxProfile::ProfileFull, TxParams::data(TxMode::DigU)),
            (pb::TxModeKind::TxDigl, pb::TxProfile::ProfileContest, TxParams::data(TxMode::DigL)),
        ] {
            apply(&mut spec, &set(m, prof));
            assert_eq!(shape(&spec.params), shape(&want), "{m:?} {prof:?}");
        }
        // RADE goes out as a data mode: Data, whatever was asked.
        let mut r = set(pb::TxModeKind::TxDigu, pb::TxProfile::ProfileEssb);
        r.rade = Some(true);
        apply(&mut spec, &r);
        assert!(spec.rade && shape(&spec.params) == shape(&TxParams::data(TxMode::DigU)));
    }

    #[test]
    fn the_new_profiles_and_stages_are_set_and_echoed() {
        let mut spec = TxSpec::default();
        for (prof, want) in [
            (pb::TxProfile::ProfileEssb, TxParams::essb(TxMode::Usb)),
            (pb::TxProfile::ProfileRagchew, TxParams::ragchew(TxMode::Usb)),
            (pb::TxProfile::ProfileContest, TxParams::contest(TxMode::Usb)),
        ] {
            apply(
                &mut spec,
                &pb::TxSettings {
                    mode: Some(pb::TxModeKind::TxUsb as i32),
                    profile: Some(prof as i32),
                    ..Default::default()
                },
            );
            assert_eq!(
                (spec.params.low_hz, spec.params.high_hz, spec.params.deesser, spec.params.enhancer),
                (want.low_hz, want.high_hz, want.deesser, want.enhancer),
                "{prof:?}"
            );
        }
        let a = pb::TxAudio {
            deesser_on: Some(true),
            deesser_hz: Some(99_999.0),
            bass_on: Some(true),
            bass_db: Some(f32::NAN),
            exciter_on: Some(true),
            exciter_pct: Some(40.0),
            ..Default::default()
        };
        apply(&mut spec, &pb::TxSettings { audio: Some(a), ..Default::default() });
        let e = settings_pb(&spec).audio.unwrap();
        assert_eq!(
            (e.deesser_on, e.deesser_hz, e.bass_on, e.bass_db, e.exciter_on, e.exciter_pct),
            (Some(true), Some(5_000.0), Some(true), Some(6.0), Some(true), Some(40.0))
        );
    }

    #[test]
    fn the_noise_gate_is_set_echoed_clamped_and_stays_across_profiles() {
        let mut spec = TxSpec::default();
        let g = pb::TxAudio {
            gate_on: Some(true),
            gate_threshold_dbfs: Some(-52.0),
            gate_range_db: Some(-200.0),
            gate_hold_ms: Some(f32::NAN),
            gate_release_ms: Some(250.0),
            gate_lookahead_ms: Some(20.0),
            ..Default::default()
        };
        apply(&mut spec, &pb::TxSettings { audio: Some(g), ..Default::default() });
        let want = dsp::gate::GateParams {
            on: true,
            threshold_dbfs: -52.0,
            range_db: -80.0,
            hold_ms: 200.0,
            release_ms: 250.0,
            lookahead_ms: 20.0,
        };
        assert_eq!(spec.params.gate, want);
        let a = settings_pb(&spec).audio.unwrap();
        assert_eq!(
            (a.gate_on, a.gate_threshold_dbfs, a.gate_range_db, a.gate_hold_ms, a.gate_release_ms, a.gate_lookahead_ms),
            (Some(true), Some(-52.0), Some(-80.0), Some(200.0), Some(250.0), Some(20.0))
        );
        for prof in [pb::TxProfile::ProfileDx, pb::TxProfile::ProfileFull, pb::TxProfile::ProfileData] {
            apply(&mut spec, &with_mode(prof));
            assert_eq!(spec.params.gate, want, "{prof:?}");
        }
        // Only the fields given change.
        apply(
            &mut spec,
            &pb::TxSettings {
                audio: Some(pb::TxAudio { gate_on: Some(false), ..Default::default() }),
                ..Default::default()
            },
        );
        assert_eq!(spec.params.gate, dsp::gate::GateParams { on: false, ..want });
    }

    #[test]
    fn the_voice_correction_is_set_echoed_clamped_and_stays_across_profiles() {
        let mut spec = TxSpec::default();
        let set = |on: Option<bool>, v: Vec<f32>| pb::TxSettings {
            audio: Some(pb::TxAudio { voice_eq_on: on, voice_eq: v, ..Default::default() }),
            ..Default::default()
        };
        // None to begin with, and echoed as none.
        let a = settings_pb(&spec).audio.unwrap();
        assert_eq!((a.voice_eq_on, a.voice_eq.len()), (Some(false), 0));
        // Ten values: set, each within ±12 dB (NaN: 0).
        let v = vec![-20.0, -3.0, 0.0, 1.0, 2.0, 3.0, 6.0, 20.0, f32::NAN, 0.0];
        apply(&mut spec, &set(Some(true), v));
        let want = vec![-12.0, -3.0, 0.0, 1.0, 2.0, 3.0, 6.0, 12.0, 0.0, 0.0];
        assert_eq!(spec.params.voice_eq, want);
        let a = settings_pb(&spec).audio.unwrap();
        assert_eq!((a.voice_eq_on, a.voice_eq.clone()), (Some(true), want.clone()));
        // Any other count, or nothing said: unchanged.
        apply(&mut spec, &set(Some(true), vec![1.0; 9]));
        apply(&mut spec, &set(None, vec![1.0; 10]));
        apply(
            &mut spec,
            &pb::TxSettings {
                audio: Some(pb::TxAudio { mic_gain_db: Some(3.0), ..Default::default() }),
                ..Default::default()
            },
        );
        assert_eq!(spec.params.voice_eq, want);
        // A profile change, into a data mode and back: kept (it's the microphone's).
        for prof in [
            pb::TxProfile::ProfileDx,
            pb::TxProfile::ProfileEssb,
            pb::TxProfile::ProfileData,
            pb::TxProfile::ProfileFull,
        ] {
            apply(&mut spec, &with_mode(prof));
            assert_eq!(spec.params.voice_eq, want, "{prof:?}");
        }
        apply(&mut spec, &pb::TxSettings { mode: Some(pb::TxModeKind::TxDigu as i32), ..Default::default() });
        apply(&mut spec, &pb::TxSettings { mode: Some(pb::TxModeKind::TxUsb as i32), ..Default::default() });
        assert_eq!(spec.params.voice_eq, want);
        // Cleared.
        apply(&mut spec, &set(Some(false), vec![]));
        assert!(spec.params.voice_eq.is_empty());
        assert_eq!(settings_pb(&spec).audio.unwrap().voice_eq_on, Some(false));
    }

    #[test]
    fn the_voice_match_state_goes_to_the_page_as_it_is() {
        let none = super::voice_match_pb(&dsp::tx::VoiceMatchState {
            running: true,
            speech_s: 7.5,
            need_s: 20.0,
            gains: None,
            done: 2,
        });
        assert_eq!(none, pb::VoiceMatchState { running: true, speech_s: 7.5, need_s: 20.0, gains: vec![], done: 2 });
        let g = [-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 0.0];
        let done = super::voice_match_pb(&dsp::tx::VoiceMatchState {
            running: false,
            speech_s: 0.0,
            need_s: 20.0,
            gains: Some(g),
            done: 3,
        });
        assert_eq!((done.gains, done.done, done.running), (g.to_vec(), 3, false));
    }

    #[test]
    fn the_fm_tone_is_a_standard_one_and_stays_across_profiles() {
        let mut spec = TxSpec::default();
        let fm = pb::TxSettings {
            mode: Some(pb::TxModeKind::TxFm as i32),
            profile: Some(pb::TxProfile::ProfileFull as i32),
            ..Default::default()
        };
        apply(&mut spec, &fm);
        let tone = |hz: f32| pb::TxSettings {
            audio: Some(pb::TxAudio { fm_ctcss_hz: Some(hz), fm_preemphasis: Some(false), ..Default::default() }),
            ..Default::default()
        };
        apply(&mut spec, &tone(88.6));
        assert_eq!((spec.params.fm_ctcss_hz, spec.params.fm_preemphasis), (88.5, false));
        // A profile change keeps them.
        apply(&mut spec, &pb::TxSettings { profile: Some(pb::TxProfile::ProfileDx as i32), ..Default::default() });
        assert_eq!((spec.params.fm_ctcss_hz, spec.params.fm_preemphasis), (88.5, false));
        // Not a standard tone: none.
        apply(&mut spec, &tone(90.0));
        assert_eq!(spec.params.fm_ctcss_hz, 0.0);
    }

    #[test]
    fn the_cfc_is_limited_and_stays_across_profiles() {
        let mut spec = TxSpec::default();
        let cfc = pb::Cfc {
            on: true,
            precomp_db: 30.0,
            post_eq: true,
            post_eq_pre_db: -3.0,
            points: vec![
                pb::CfcPoint { hz: 2500.0, compress_db: 4.0, post_eq_db: 2.0 },
                pb::CfcPoint { hz: 300.0, compress_db: 9.0, post_eq_db: -50.0 },
            ],
        };
        apply(
            &mut spec,
            &pb::TxSettings { audio: Some(pb::TxAudio { cfc: Some(cfc), ..Default::default() }), ..Default::default() },
        );
        let c = spec.params.cfc.clone();
        assert!(c.on && c.post_eq);
        assert_eq!(c.precomp_db, 16.0);
        assert_eq!(
            c.points.iter().map(|p| (p.hz, p.compress_db, p.post_eq_db)).collect::<Vec<_>>(),
            vec![(300.0, 9.0, -24.0), (2500.0, 4.0, 2.0)]
        );
        for prof in [pb::TxProfile::ProfileDx, pb::TxProfile::ProfileFull, pb::TxProfile::ProfileData] {
            apply(&mut spec, &with_mode(prof));
            assert_eq!(spec.params.cfc, c, "{prof:?}");
        }
        // It goes back out as it is.
        let out = settings_pb(&spec).audio.unwrap().cfc.unwrap();
        assert_eq!((out.on, out.precomp_db, out.points.len()), (true, 16.0, 2));
    }
}
