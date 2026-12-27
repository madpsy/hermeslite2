//! `/ws/rx`: spectrum views (and later audio, receivers and radio status) for one client.

use crate::App;
use crate::audio;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use engine::{AgcSpeed, AudioSink, Engine, Mode, NrModel, NrSpec, ReceiverSpec, ViewSink, ViewSpec};
use station::{Availability, RadioEntry, StationEvent, UnbindReason};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use wire::pb::{self, client_message::Msg as C, server_message::Msg as S};
use wire::spectrum::Encoder;

static NEXT_VIEW: AtomicU32 = AtomicU32::new(1);
pub(crate) static NEXT_RX: AtomicU32 = AtomicU32::new(1);

pub async fn upgrade(
    ws: WebSocketUpgrade,
    State(app): State<Arc<App>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
) -> Response {
    use axum::response::IntoResponse;
    // (before the sign-in is looked at: a password changed after it closes the connection)
    let generation = app.visitors.generation();
    if app.access.level(peer, &headers) < crate::access::Level::Listen {
        return (axum::http::StatusCode::FORBIDDEN, "sign in to use this server").into_response();
    }
    let full = app.access.level(peer, &headers) == crate::access::Level::Full;
    let local = full && crate::access::is_local(peer, &headers);
    let who = crate::visitors::Visitor::of(peer, &headers);
    let by = app.access.sign_ins(&headers);
    // (a page in the log: where from, and its browser)
    let tag = format!("{} {}", who.ip, browser(&who.agent));
    ws.protocols([wire::SUBPROTOCOL_RX]).on_upgrade(move |s| async move {
        let here = app.visitors.open(who, full, local, generation, Some((by, &app.access)));
        if let Err(e) = session(s, app, &here, full, local, tag).await {
            tracing::debug!("rx session ended: {e}");
        }
    })
}

struct View {
    params: pb::ViewParams,
    client_ref: u64,
    sink: Arc<ViewSink>,
    enc: Encoder,
    revision: u64,
    /// The UberSDR or KiwiSDR (Offload) receiver whose source it draws (0: the radio's).
    remote: u32,
}

/// The receiver (UberSDR or KiwiSDR (Offload)) a view asks to draw the source of (0: the radio).
fn view_source(p: &pb::ViewParams) -> u32 {
    [p.ubersdr_receiver_id, p.kiwi_receiver_id, p.radio_receiver_id, p.usb_receiver_id]
        .into_iter()
        .flatten()
        .find(|&r| r != 0)
        .unwrap_or(0)
}

/// A view drawn from a receiver's source (or, None, not any more).
fn source_view(r: &Rx, id: u32, v: Option<(engine::ViewSpec, Arc<ViewSink>)>) {
    if let Some(rm) = r.remote.as_ref() {
        rm.set_view(id, v);
    } else if let Some(k) = r.kiwi.as_ref() {
        k.set_view(id, v);
    } else if let Some(u) = r.usb.as_ref() {
        u.set_view(id, v);
    } else if let Some(h) = r.radio_rx.as_ref() {
        h.set_view(id, v);
    }
}

/// A view on what it draws: the UberSDR receiver it names (a spectrum of that receiver's instance), else the radio
/// (none taken: nothing).
fn route_view(id: u32, views: &mut BTreeMap<u32, View>, bound: Option<&Bound>, rxs: &BTreeMap<u32, Rx>) {
    let Some(v) = views.get(&id) else { return };
    let want = view_source(&v.params);
    let want = if rxs.get(&want).is_some_and(Rx::elsewhere) { want } else { 0 };
    let was = v.remote;
    if was != 0
        && was != want
        && let Some(r) = rxs.get(&was)
    {
        source_view(r, id, None);
    }
    if want != 0 {
        let v = views.get_mut(&id).unwrap();
        if was == 0
            && let Some(b) = bound
        {
            b.engine.delete_view(id);
        }
        source_view(&rxs[&want], id, Some((spec(&v.params), v.sink.clone())));
        v.remote = want;
    } else {
        let v = views.get_mut(&id).unwrap();
        v.remote = 0;
        if let Some(b) = bound {
            b.engine.set_view(id, spec(&v.params), v.sink.clone());
        }
    }
}

fn spec(p: &pb::ViewParams) -> ViewSpec {
    ViewSpec {
        // (NaN or out of range from a client: the band's middle, and within it)
        center_hz: p.center_hz.filter(|f| f.is_finite()).unwrap_or(19.2e6).clamp(0.0, 38.4e6),
        span_hz: p.span_hz.filter(|f| f.is_finite()).unwrap_or(38.4e6).clamp(1e3, 40e6),
        width_px: p.width_px.unwrap_or(1024).clamp(16, 8192),
        line_rate: p.line_rate.unwrap_or(10).clamp(1, 30),
        peak: p.averaging == Some(pb::Averaging::Peak as i32),
        allow_ddc: p.source != Some(pb::SourcePref::SnapshotOnly as i32),
    }
}

fn merge(into: &mut pb::ViewParams, p: pb::ViewParams) {
    macro_rules! m { ($($f:ident),*) => { $( if p.$f.is_some() { into.$f = p.$f.clone(); } )* } }
    m!(
        center_hz,
        span_hz,
        width_px,
        line_rate,
        threshold_cdb,
        averaging,
        source,
        paused,
        keyframe_ms,
        band,
        pinned,
        label,
        ubersdr_receiver_id,
        kiwi_receiver_id,
        radio_receiver_id,
        usb_receiver_id
    );
}

pub(crate) fn msg(req_id: u32, m: S) -> Message {
    Message::Binary(wire::control(&pb::ServerMessage { req_id, msg: Some(m) }).into())
}

fn view_state(id: u32, v: &View) -> S {
    let mut info = v.sink.info.lock().clone();
    if info.hz_per_px == 0.0 {
        // No line yet: the geometry it will have.
        let s = spec(&v.params);
        info.hz_per_px = s.span_hz / s.width_px as f64;
        info.first_px_hz = s.center_hz - s.span_hz / 2.0 + info.hz_per_px / 2.0;
        info.line_rate = s.line_rate;
    }
    S::ViewState(pb::ViewState {
        view_id: id,
        client_ref: v.client_ref,
        revision: v.revision,
        params: Some(v.params.clone()),
        first_px_hz: info.first_px_hz,
        hz_per_px: info.hz_per_px,
        source: info.source,
        windows: info.window.map(|w| vec![w as u32]).unwrap_or_default(),
        effective_line_rate: info.line_rate,
        effective_threshold_cdb: v.params.threshold_cdb.unwrap_or(200),
        rbw_hz: info.rbw_hz,
        unit: pb::DbUnit::Dbfs as i32,
        notes: vec![],
    })
}

fn radio_status(radio_id: u32, engine: &Engine, receive_only: bool) -> S {
    let s = engine.status();
    let host = crate::hostclock::read();
    let (rx_oc, (lo, hi)) = {
        let t = engine.tx.status.lock();
        (t.rx_oc, t.rx_pass)
    };
    S::RadioStatus(pb::RadioStatus {
        radio_id,
        streaming: s.streaming,
        lna_db: s.lna_db,
        adc_peak_dbfs: s.adc_peak_dbfs,
        adc_clips: s.adc_clips,
        datagrams: s.datagrams,
        lost: s.lost,
        corrupt: s.corrupt,
        snapshots_per_s: s.snapshots_per_s,
        stream_mbps: s.stream_mbps,
        clock: s.clock.clone(),
        clock_out: s.clock_out.clone(),
        clock_ppm: s.clock_ppm,
        receive_only,
        temperature_c: f32::NAN,
        rx_oc: rx_oc as u32,
        rx_pass_lo_hz: lo,
        rx_pass_hi_hz: if hi.is_finite() { hi } else { 0.0 },
        time_refs: engine.tick_info().sources.iter().map(|s| s.to_string()).collect(),
        host_synced: host.synced,
        host_error_ms: host.error_ms,
    })
}

/// A radio's RF gain for the page: this session's own (`own`), or one held beside it.
fn rx_gain(engine: &Engine, radio_id: u32, radio_name: &str, own: bool) -> S {
    let s = engine.status();
    use engine::agc::State as A;
    let state = match s.agc_state {
        Some(A::Raising) => pb::AgcState::Raising,
        Some(A::Holding) => pb::AgcState::Holding,
        Some(A::Clipping) => pb::AgcState::Clipping,
        Some(A::Ceiling) => pb::AgcState::Ceiling,
        Some(A::PreEmpt) => pb::AgcState::PreEmpt,
        Some(A::Manual) | None => pb::AgcState::AgcManual,
    };
    let d = engine::agc::Settings::default();
    S::RxGain(pb::RxGainState {
        mode: if s.agc { pb::GainMode::Agc } else { pb::GainMode::Manual } as i32,
        gain_db: s.lna_db,
        agc_state: state as i32,
        ceiling_db: s.agc_ceiling.map(|c| c as f32).unwrap_or(f32::NAN),
        ceiling_remaining_s: 0,
        settings: Some(pb::AgcSettings {
            min_db: d.min_db as f32,
            max_db: d.max_db as f32,
            target_dbfs: d.target as f32,
            low_mark_dbfs: d.low as f32,
            high_mark_dbfs: d.high as f32,
        }),
        changed_tick: 0,
        reason: s.agc_why.clone(),
        radio_id,
        radio_name: radio_name.to_string(),
        own,
    })
}

/// The HL2s this session holds besides its own, each once: receivers' radios and diversity partners (id, name,
/// engine), for their RF gain.
fn held_radios(own: u32, rxs: &BTreeMap<u32, Rx>) -> Vec<(u32, String, Arc<Engine>)> {
    let mut v: Vec<(u32, String, Arc<Engine>)> = Vec::new();
    for r in rxs.values() {
        if let Some(h) = r.radio_rx.as_ref()
            && let Some(e) = h.engine.clone()
            && h.radio != own
            && !v.iter().any(|x| x.0 == h.radio)
        {
            v.push((h.radio, h.name.clone(), e));
        }
        if let Some(d) = r.div.as_ref()
            && let (Some(id), Some(e)) = (d.partner_id, d.b.clone())
            && id != own
            && !v.iter().any(|x| x.0 == id)
        {
            v.push((id, d.partner_name.clone(), e));
        }
    }
    v
}

fn ddc_windows(engine: &Engine) -> S {
    let s = engine.status();
    let windows: Vec<pb::DdcWindow> = s
        .windows
        .iter()
        .map(|w| pb::DdcWindow {
            index: w.index as u32,
            state: if w.active {
                pb::WindowState::Active
            } else if w.tuning {
                pb::WindowState::Tuning
            } else {
                pb::WindowState::Free
            } as i32,
            center_hz: w.center_hz,
            rate: w.rate,
            flat_low_hz: w.center_hz - 0.4 * w.rate,
            flat_high_hz: w.center_hz + 0.4 * w.rate,
            view_ids: w.views.clone(),
            receiver_ids: w.receivers.iter().copied().filter(|id| crate::iqrx::owner(*id).is_none()).collect(),
            tci: w.receivers.iter().any(|id| crate::iqrx::owner(*id) == Some(crate::iqrx::Owner::Tci)),
            hpsdr: w.receivers.iter().any(|id| crate::iqrx::owner(*id) == Some(crate::iqrx::Owner::Hpsdr)),
            skim: w.skim.clone(),
        })
        .collect();
    let free = windows.iter().filter(|w| w.state == pb::WindowState::Free as i32).count() as u32;
    S::DdcWindows(pb::DdcWindows { windows, free, puresignal_reserved: false })
}

/// A receiver played on one of the server computer's own devices too (`HostAudioRoute`), at the page's gain and pan:
/// fed by its sink's tap as the engine delivers each frame (never waiting on this connection). Dropped: the tap goes,
/// and the receiver leaves the device's mix.
struct HostRoute {
    tap: Arc<HostTap>,
    sink: Arc<AudioSink>,
    /// The page's audio's decoder (`page_audio`: its Opus frames), made with the first.
    opus: Option<opus::Decoder>,
}

/// The buffer before the page's audio plays (s): it comes in bursts (RADE's speech, 120 ms at a time, then the
/// trip here).
const PAGE_AUDIO_PRIME_S: f64 = 0.2;

struct HostTap {
    src: crate::hostaudio::OutSource,
    /// The gain and pan, as the page last sent them.
    mix: parking_lot::Mutex<(f32, f32)>,
    /// The page sends this receiver's audio (`HostAudioRoute.page_audio`): the receiver's own isn't played.
    page: std::sync::atomic::AtomicBool,
    /// Why the device stopped (nothing more is pushed then; the session tells the page and drops the route).
    error: parking_lot::Mutex<Option<String>>,
}

impl HostRoute {
    fn new(src: crate::hostaudio::OutSource, gain: f32, pan: f32, sink: &Arc<AudioSink>) -> HostRoute {
        let tap = Arc::new(HostTap {
            src,
            mix: parking_lot::Mutex::new((gain, pan)),
            page: false.into(),
            error: parking_lot::Mutex::new(None),
        });
        let t = tap.clone();
        *sink.tap.lock() = Some(Box::new(move |f: &engine::AudioFrame| {
            if t.error.lock().is_some() || t.page.load(Ordering::Relaxed) {
                return;
            }
            let (gain, pan) = *t.mix.lock();
            if let Err(e) = t.src.push(&f.samples, f.rate, f.channels, gain, pan) {
                *t.error.lock() = Some(e);
            }
        }));
        HostRoute { tap, sink: sink.clone(), opus: None }
    }

    fn device(&self) -> &str {
        self.tap.src.device()
    }

    /// The page's audio in place of the receiver's own, or not.
    fn set_page(&self, on: bool) {
        if self.tap.page.swap(on, Ordering::Relaxed) != on {
            self.tap.src.set_prime(if on { PAGE_AUDIO_PRIME_S } else { crate::hostaudio::PRIME_S });
        }
    }

    /// A frame of the page's audio (48 kHz mono: Opus, or PCM s16le), played while `page_audio` is set.
    fn page_audio(&mut self, codec: u8, payload: &[u8]) {
        if !self.tap.page.load(Ordering::Relaxed) || self.tap.error.lock().is_some() {
            return;
        }
        let pcm: Vec<f32> = if codec == wire::meters::audio::CODEC_OPUS {
            let dec = match self.opus.as_mut() {
                Some(d) => d,
                None => match opus::Decoder::new(48_000, opus::Channels::Mono) {
                    Ok(d) => self.opus.insert(d),
                    Err(_) => return,
                },
            };
            let mut out = vec![0f32; 5_760];
            match dec.decode_float(payload, &mut out, false) {
                Ok(n) => {
                    out.truncate(n);
                    out
                }
                Err(_) => return,
            }
        } else {
            payload.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()
        };
        let (gain, pan) = *self.tap.mix.lock();
        if let Err(e) = self.tap.src.push(&pcm, 48_000, 1, gain, pan) {
            *self.tap.error.lock() = Some(e);
        }
    }
}

impl Drop for HostRoute {
    fn drop(&mut self) {
        self.sink.tap.lock().take();
    }
}

struct Rx {
    /// Played on the server computer's own device as well (dropped with the receiver: it leaves the device's mix).
    host: Option<HostRoute>,
    params: pb::ReceiverParams,
    sub: pb::AudioSubscribe,
    client_ref: u64,
    sink: Arc<AudioSink>,
    stream: audio::Stream,
    revision: u64,
    signal_db: f32,
    nr_load: f32,
    snr_db: f32,
    open: bool,
    carrier_hz: f32,
    carrier_db: f32,
    rate: u32,
    /// The adaptive filter's state last sent to the page.
    adaptive: Option<engine::adaptive::Applied>,
    /// An UberSDR instance's receiver (not the radio's): its session (dropped with it).
    remote: Option<engine::remote::UbersdrRx>,
    /// On a KiwiSDR (Offload) box (its slice, run through this server's receiver chain): no radio needed.
    kiwi: Option<engine::kiwi::KiwiRx>,
    /// On an SDR on this server's USB (SDRplay, Airspy HF+): through this server's receiver chain, no radio needed.
    usb: Option<engine::usbsdr::UsbRx>,
    /// On another of the station's HL2s, beside the session's radio (needs the radio: it goes with it).
    radio_rx: Option<crate::radiorx::RadioRx>,
    /// The page uses its audio (RxHeard; until it says otherwise, it does).
    heard: bool,
    /// Diversity with a second radio, while it's on.
    div: Option<crate::diversity::DivRx>,
    /// The OTH radar canceller's state last sent to the page, and when.
    othr: Option<(pb::OthrState, std::time::Instant)>,
}

impl Rx {
    /// Its antenna isn't the radio's (UberSDR, KiwiSDR (Offload), a USB SDR): it needs no radio, and stays when the
    /// radio goes.
    fn off_radio(&self) -> bool {
        self.remote.is_some() || self.kiwi.is_some() || self.usb.is_some()
    }

    /// Not on the session's radio's engine: off the radio, or on another HL2.
    fn elsewhere(&self) -> bool {
        self.off_radio() || self.radio_rx.is_some()
    }

    /// The radio this receiver's chain runs on, for diversity: the other HL2's, else the session's.
    fn on_radio(&self, own: u32) -> u32 {
        self.radio_rx.as_ref().map_or(own, |h| h.radio)
    }

    /// The audio rate an off-radio receiver sends at: the instance's for UberSDR, this server's chain's for a box.
    fn source_rate(&self, spec: &ReceiverSpec) -> u32 {
        if self.kiwi.is_some() || self.usb.is_some() {
            engine::receivers::effective_rate(spec)
        } else {
            remote_rate(spec)
        }
    }

    /// New settings for an off-radio receiver.
    fn source_set(&self, spec: ReceiverSpec, params: &pb::ReceiverParams) {
        if let Some(rm) = self.remote.as_ref() {
            rm.set(spec, remote_settings(params));
        } else if let Some(k) = self.kiwi.as_ref() {
            k.set(spec, params.keep_during_tx.unwrap_or(false));
        } else if let Some(u) = self.usb.as_ref() {
            u.set(spec, params.keep_during_tx.unwrap_or(false));
        }
    }
}

/// Tells each receiver's sink whether anyone uses its audio, for its NR: the page (it plays, decodes or transcribes
/// it: `page`, when the page has just said which it uses), or a program taking it through TCI (muted in the page or
/// not).
fn mark_heard(rxs: &mut BTreeMap<u32, Rx>, page: Option<&[u32]>, program: impl Fn(u32) -> bool) {
    for (&id, r) in rxs.iter_mut() {
        if let Some(ids) = page {
            r.heard = ids.contains(&id);
        }
        r.sink.set_heard(r.heard || program(id));
    }
}

/// The OTH radar canceller's state for the page, rounded to what it shows.
fn othr_state(id: u32, s: &engine::OthrStatus) -> pb::OthrState {
    let round = |v: f32, step: f32| (v / step).round() * step;
    pb::OthrState {
        receiver_id: id,
        on: s.on,
        delay_s: round(s.delay_s, 0.001),
        slice_hz: s.slice_hz,
        removed_db: round(s.removed_db, 0.1),
        radars: s
            .radars
            .iter()
            .map(|r| pb::OthrRadar {
                rate_hz: round(r.rate_hz, 0.01),
                centre_mhz: (r.centre_hz / 100.0).round() as i64 * 100_000,
                width_hz: round(r.width_hz, 100.0),
                score: round(r.score, 0.01),
                locked_s: r.locked_s.floor(),
            })
            .collect(),
    }
}

/// Whether the page needs the canceller's state again: what it shows changed (on, the radars: rate, place, width),
/// or, while it runs, a second has gone (the power taken out, the scores, how long each has been locked).
fn othr_due(last: Option<&(pb::OthrState, std::time::Instant)>, now: &pb::OthrState, at: std::time::Instant) -> bool {
    let key = |s: &pb::OthrState| {
        let r: Vec<(f32, i64, f32)> = s.radars.iter().map(|r| (r.rate_hz, r.centre_mhz, r.width_hz)).collect();
        (s.on, s.delay_s, s.slice_hz, r)
    };
    match last {
        None => true,
        Some((l, t)) => key(l) != key(now) || (now.on && at.duration_since(*t) >= std::time::Duration::from_secs(1)),
    }
}

fn adaptive_state(id: u32, a: Option<engine::adaptive::Applied>) -> pb::AdaptiveState {
    match a {
        Some(a) => {
            pb::AdaptiveState { receiver_id: id, on: true, active: a.active, low_hz: a.low_hz, high_hz: a.high_hz }
        }
        None => pb::AdaptiveState { receiver_id: id, ..Default::default() },
    }
}

/// The station FreeDV Reporter knows this session as: reporting when its reporting setting allows FreeDV Reporter
/// and it has a callsign the service takes and a locator; only looking otherwise. Not receive only: RADE transmits.
fn freedv_ident(app: &App, saved: Option<&str>) -> crate::report::freedv::Ident {
    use crate::report::freedv;
    let (call, locator) = saved.map(|id| crate::sessions::station_of(app, id)).unwrap_or_default();
    let on =
        saved.is_some_and(|id| freedv::on(app.station.db().session_value(id, crate::report::SETTINGS_KEY).as_deref()));
    let call = call.trim().to_ascii_uppercase();
    let ok = on && freedv::valid_call(&call) && crate::report::psk::valid_locator(&locator);
    freedv::Ident {
        station: ok.then_some((call, locator)),
        version: concat!("HL2Trx ", env!("CARGO_PKG_VERSION")).into(),
        rx_only: false,
    }
}

/// FreeDV Reporter's list for the pages.
fn freedv_stations(s: &crate::report::freedv::Snapshot) -> pb::FreedvStations {
    pb::FreedvStations {
        connected: s.connected,
        reporting: s.reporting,
        error: s.error.clone(),
        stations: s
            .stations
            .iter()
            .map(|x| pb::FreedvStation {
                sid: x.sid.clone(),
                callsign: x.callsign.clone(),
                grid: x.grid.clone(),
                version: x.version.clone(),
                rx_only: x.rx_only,
                connect_time: x.connect_time.clone(),
                last_update: x.last_update.clone(),
                freq_hz: x.freq_hz,
                sideband: x.sideband.clone(),
                mode: x.mode.clone(),
                transmitting: x.transmitting,
                last_tx: x.last_tx.clone(),
                message: x.message.clone(),
                rx_callsign: x.rx_callsign.clone(),
                rx_snr: x.rx_snr.map_or(f32::NAN, |v| v as f32),
                rx_mode: x.rx_mode.clone(),
            })
            .collect(),
    }
}

/// The engine's mode for a receiver's: RADE is USB to the engine (the page decodes it; `normalise` holds off what
/// would change the signal, and makes it LSB when its passband is below the carrier, as FreeDV's below 10 MHz).
fn mode_from(m: i32) -> Mode {
    match pb::Mode::try_from(m).unwrap_or(pb::Mode::Usb) {
        pb::Mode::Rade => Mode::Usb,
        pb::Mode::Lsb => Mode::Lsb,
        pb::Mode::Cwu => Mode::Cwu,
        pb::Mode::Cwl => Mode::Cwl,
        pb::Mode::Am => Mode::Am,
        pb::Mode::Sam => Mode::Sam,
        pb::Mode::Fm => Mode::Fm,
        pb::Mode::Iq => Mode::Iq,
        _ => Mode::Usb,
    }
}

/// A RADE receiver: its audio is the modem's signal, for the page's decoder.
fn rade(p: &pb::ReceiverParams) -> bool {
    p.mode == Some(pb::Mode::Rade as i32)
}

/// The widest passband edge RADE allows (Hz): the signal is 750-2250 Hz; under 5.4 kHz the audio stays at 12 kHz.
const RADE_PASSBAND_LIMIT: f64 = 4_000.0;

/// The widest passband edge allowed per mode (Hz): wide SSB up to 6 kHz, AM wider than broadcast stations use.
fn passband_limit(m: Mode) -> f64 {
    match m {
        Mode::Usb | Mode::Lsb | Mode::Cwu | Mode::Cwl => 6_000.0,
        Mode::Am | Mode::Sam => 12_000.0,
        Mode::Fm => 16_000.0,
        Mode::Iq => 24_000.0,
    }
}

fn merge_rx(into: &mut pb::ReceiverParams, p: pb::ReceiverParams) {
    let mode_changed = p.mode.is_some() && p.mode != into.mode;
    // The passband set by hand (not with a retune or a new mode, as a band's memory does): the adaptive filter off,
    // the operator's passband taking over.
    let retune = p.freq_mhz.is_some() && p.freq_mhz != into.freq_mhz;
    let edited = (p.low_hz.is_some() && p.low_hz != into.low_hz) || (p.high_hz.is_some() && p.high_hz != into.high_hz);
    if edited
        && !retune
        && !mode_changed
        && p.adaptive.is_none()
        && let Some(a) = into.adaptive.as_mut()
    {
        a.on = false;
    }
    if p.diversity.is_some() {
        into.diversity = p.diversity;
    }
    if p.othr.is_some() {
        into.othr = p.othr;
    }
    if p.adaptive.is_some() {
        into.adaptive = p.adaptive;
    }
    if p.freq_mhz.is_some() {
        into.freq_mhz = p.freq_mhz;
    }
    if p.mode.is_some() {
        into.mode = p.mode;
    }
    if p.agc.is_some() {
        into.agc = p.agc;
    }
    if p.cw_pitch_hz.is_some() {
        into.cw_pitch_hz = p.cw_pitch_hz;
    }
    if p.name.is_some() {
        into.name = p.name.clone();
    }
    if p.nr.is_some() {
        into.nr = p.nr;
    }
    if p.eq.is_some() {
        into.eq = p.eq;
    }
    if p.squelch.is_some() {
        into.squelch = p.squelch;
    }
    if p.nb.is_some() {
        into.nb = p.nb;
    }
    if p.notches.is_some() {
        into.notches = p.notches.clone();
    }
    if p.rit.is_some() {
        into.rit = p.rit;
    }
    if p.apf.is_some() {
        into.apf = p.apf;
    }
    if p.sam_sideband.is_some() {
        into.sam_sideband = p.sam_sideband;
    }
    if p.binaural.is_some() {
        into.binaural = p.binaural;
    }
    if p.ctcss_hz.is_some() {
        into.ctcss_hz = p.ctcss_hz;
    }
    if p.keep_during_tx.is_some() {
        into.keep_during_tx = p.keep_during_tx;
    }
    if p.ubersdr_opus.is_some() {
        into.ubersdr_opus = p.ubersdr_opus;
    }
    if let Some(m) = p.ubersdr_iq_margin_db {
        into.ubersdr_iq_margin_db = Some(if m == 0 { 0 } else { m.clamp(10, 60) });
    }
    if mode_changed && p.low_hz.is_none() && p.high_hz.is_none() {
        // A new mode without a passband: that mode's default.
        into.low_hz = None;
        into.high_hz = None;
    }
    if p.low_hz.is_some() {
        into.low_hz = p.low_hz;
    }
    if p.high_hz.is_some() {
        into.high_hz = p.high_hz;
    }
}

/// Fill in defaults and limits; the result is what the receiver runs with (and what the client is told).
fn normalise(p: &mut pb::ReceiverParams) -> Result<ReceiverSpec, String> {
    let dial = p.freq_mhz.ok_or("a receiver needs a frequency")? as f64 / 1000.0;
    if !(0.0..=38.4e6).contains(&dial) {
        return Err("frequency is 0..38.4 MHz".into());
    }
    // RIT: the receiver listens off the dial (kept inside the band).
    let rit = p.rit.get_or_insert(pb::Rit { on: false, hz: 0 });
    rit.hz = rit.hz.clamp(-9_999, 9_999);
    let f = if rit.on { (dial + rit.hz as f64).clamp(0.0, 38.4e6) } else { dial };
    let mode = mode_from(p.mode.unwrap_or(pb::Mode::Usb as i32));
    p.mode = Some(p.mode.unwrap_or(pb::Mode::Usb as i32));
    if let Some(d) = p.diversity.as_mut() {
        crate::diversity::normalise(d);
    }
    let (dl, dh) = mode.default_passband();
    let lim = if rade(p) { RADE_PASSBAND_LIMIT } else { passband_limit(mode) };
    let mut lo = p.low_hz.map(|v| v as f64).unwrap_or(dl).clamp(-lim, lim);
    let mut hi = p.high_hz.map(|v| v as f64).unwrap_or(dh).clamp(-lim, lim);
    if hi < lo {
        std::mem::swap(&mut lo, &mut hi);
    }
    if hi - lo < 50.0 {
        hi = lo + 50.0;
    }
    p.low_hz = Some(lo as i32);
    p.high_hz = Some(hi as i32);
    // (RADE on the lower sideband: its passband below the carrier, which the page puts there below 10 MHz but 60 m)
    let mode = if rade(p) && hi <= 0.0 { Mode::Lsb } else { mode };
    let pitch = p.cw_pitch_hz.unwrap_or(600).clamp(200, 1200);
    p.cw_pitch_hz = Some(pitch);
    let (eq_on, eq_graphic, eq) = eq_spec(p);
    let sq = squelch_spec(p);
    let agc = p.agc.get_or_insert(pb::Agc { speed: pb::RxAgc::Medium as i32, ..Default::default() });
    let agc_tuning = engine::AgcTuning {
        hang_s: agc.hang_ms.map(|v| v / 1000.0),
        recovery_db_s: agc.recovery_db_s,
        target_db: agc.target_db,
        max_gain_db: agc.max_gain_db,
    }
    .clamped();
    agc.hang_ms = agc_tuning.hang_s.map(|v| v * 1000.0);
    agc.recovery_db_s = agc_tuning.recovery_db_s;
    agc.target_db = agc_tuning.target_db;
    agc.max_gain_db = agc_tuning.max_gain_db;
    let speed = match pb::RxAgc::try_from(agc.speed).unwrap_or(pb::RxAgc::Medium) {
        pb::RxAgc::Off => AgcSpeed::Off,
        pb::RxAgc::Fast => AgcSpeed::Fast,
        pb::RxAgc::Slow => AgcSpeed::Slow,
        _ => AgcSpeed::Medium,
    };
    let mut spec = ReceiverSpec {
        raw: false,
        freq_hz: f,
        mode,
        low_hz: lo,
        high_hz: hi,
        cw_pitch_hz: pitch as f64,
        agc: speed,
        gain_db: agc.gain_db.filter(|g| g.is_finite()).unwrap_or(40.0).clamp(-20.0, 100.0),
        agc_tuning,
        eq_on,
        eq_graphic,
        eq,
        rate: 48_000,
        nr: nr_spec(p),
        squelch: sq.0,
        squelch_hang_s: sq.1,
        nb: nb_spec(p),
        othr: othr_spec(p),
        notches: notch_spec(p),
        anf: p.notches.as_ref().is_some_and(|n| n.anf),
        apf: {
            let a = p.apf.get_or_insert(pb::Apf { on: false, width_hz: 100.0, gain_db: 12.0 });
            a.width_hz =
                if a.width_hz.is_finite() && a.width_hz > 0.0 { a.width_hz.clamp(10.0, 1000.0) } else { 100.0 };
            a.gain_db = if a.gain_db.is_finite() { a.gain_db.clamp(0.0, 30.0) } else { 12.0 };
            a.on.then_some((a.width_hz, a.gain_db))
        },
        sam_sideband: {
            let s = pb::SamSideband::try_from(*p.sam_sideband.get_or_insert(0)).unwrap_or(pb::SamSideband::SamBoth);
            p.sam_sideband = Some(s as i32);
            match s {
                pb::SamSideband::SamLower => -1,
                pb::SamSideband::SamUpper => 1,
                pb::SamSideband::SamBoth => 0,
            }
        },
        binaural: *p.binaural.get_or_insert(false),
        adaptive: adaptive_spec(p),
        // (the session adds it: see div_update)
        diversity: None,
        ctcss_hz: {
            // One of the standard tones (the nearest within 0.5 Hz), else off.
            let want = p.ctcss_hz.unwrap_or(0.0);
            let t = dsp::ctcss::TONES.iter().copied().find(|t| (t - want).abs() <= 0.5).unwrap_or(0.0);
            p.ctcss_hz = Some(t);
            t
        },
    };
    if rade(p) {
        // The modem's signal as it came, for the decoder: none of the processing that would change it, whatever the
        // receiver's settings say (they're kept, for when it leaves RADE). The AGC stays: it keeps the level steady,
        // as a radio's does for FreeDV. Manual notches stay: the operator's.
        spec.eq_on = false;
        spec.nr = None;
        spec.anf = false;
        spec.adaptive = None;
        spec.binaural = false;
        spec.squelch = None;
    }
    Ok(spec)
}

/// The adaptive filter's settings, each one of its choices (the nearest), written back; Some while it is on.
fn adaptive_spec(p: &mut pb::ReceiverParams) -> Option<engine::AdaptiveSpec> {
    let a = p.adaptive.get_or_insert(pb::AdaptiveFilter {
        on: false,
        min_low_hz: 0,
        max_high_hz: 3000,
        min_snr: 1,
        response: 1,
        splatter: 1,
        het_reject: false,
    });
    let near = |v: i32, of: &[i32]| *of.iter().min_by_key(|&&c| (c - v).unsigned_abs()).unwrap();
    a.min_low_hz = near(a.min_low_hz, &[0, 50, 100, 200]);
    a.max_high_hz = near(a.max_high_hz, &[3000, 3500, 4000, 6000]);
    for l in [&mut a.min_snr, &mut a.response, &mut a.splatter] {
        if *l > 2 {
            *l = 1;
        }
    }
    a.on.then_some(engine::AdaptiveSpec {
        min_low_hz: a.min_low_hz,
        max_high_hz: a.max_high_hz,
        min_snr: a.min_snr as u8,
        response: a.response as u8,
        splatter: a.splatter as u8,
        het_reject: a.het_reject,
    })
}

/// The manual notches that run (absolute Hz, width Hz): none while the master switch is off. Widths limited and the
/// list cut to 16, written back.
fn notch_spec(p: &mut pb::ReceiverParams) -> Vec<(f64, f64)> {
    let n = p.notches.get_or_insert_with(Default::default);
    n.list.truncate(16);
    for x in &mut n.list {
        x.width_hz = if x.width_hz == 0 { 100 } else { x.width_hz.clamp(10, 3_000) };
        x.freq_mhz = x.freq_mhz.clamp(0, 38_400_000_000);
    }
    if !n.on {
        return Vec::new();
    }
    n.list.iter().filter(|x| x.on).map(|x| (x.freq_mhz as f64 / 1000.0, x.width_hz as f64)).collect()
}

/// The noise blanker as it will run (off on create, at level 50), its level limited and written back.
fn nb_spec(p: &mut pb::ReceiverParams) -> Option<engine::NbSpec> {
    use dsp::nb::{Fill, Kind};
    let n = p.nb.get_or_insert(pb::NoiseBlanker {
        kind: pb::NbKind::NbOff as i32,
        level: 50.0,
        fill: pb::NbFill::Zero as i32,
    });
    n.level = if n.level.is_finite() { n.level.clamp(0.0, 100.0).round() } else { 50.0 };
    let fill = pb::NbFill::try_from(n.fill).unwrap_or(pb::NbFill::Zero);
    n.fill = fill as i32;
    let kind = match pb::NbKind::try_from(n.kind).unwrap_or(pb::NbKind::NbOff) {
        pb::NbKind::NbOff => {
            n.kind = pb::NbKind::NbOff as i32;
            return None;
        }
        pb::NbKind::NbGate => Kind::Nb,
        pb::NbKind::NbFill => Kind::Nb2,
    };
    Some(engine::NbSpec { kind, fill: Fill::from_index(fill as u32), level: n.level })
}

/// The OTH radar canceller as it will run (off on create).
fn othr_spec(p: &mut pb::ReceiverParams) -> Option<engine::OthrSpec> {
    let o = p.othr.get_or_insert(pb::OthrCanceller { on: false, fast: false });
    let quality = if o.fast { dsp::othr::Quality::Fast } else { dsp::othr::Quality::Best };
    o.on.then_some(engine::OthrSpec { quality })
}

/// The squelch as it will run (off on create), its values limited and written back for the client.
fn squelch_spec(p: &mut pb::ReceiverParams) -> (Option<f32>, f32) {
    let s = p.squelch.get_or_insert(pb::Squelch { on: false, snr_db: 10.0, hang_ms: 500 });
    s.snr_db = if s.snr_db.is_finite() { s.snr_db.clamp(-10.0, 60.0) } else { 10.0 };
    s.hang_ms = if s.hang_ms == 0 { 500 } else { s.hang_ms.clamp(50, 5_000) };
    (s.on.then_some(s.snr_db), s.hang_ms as f32 / 1000.0)
}

/// The EQ as it will run (off and flat on create), written back for the client.
fn eq_spec(p: &mut pb::ReceiverParams) -> (bool, bool, Vec<engine::EqBand>) {
    let e = p.eq.get_or_insert_with(Default::default);
    let bands = if e.bands.is_empty() {
        if e.graphic { crate::eq::faders(&[]) } else { dsp::eq::parametric_flat() }
    } else {
        crate::eq::from_pb(&e.bands, e.graphic)
    };
    e.bands = crate::eq::to_pb(&bands);
    (e.on, e.graphic, bands)
}

fn nr_spec(p: &mut pb::ReceiverParams) -> Option<NrSpec> {
    let n = p.nr.get_or_insert(pb::Nr { enabled: false, strength: 1.0, model: pb::NrModel::NrAuto as i32 });
    n.strength = if n.strength.is_finite() { n.strength.clamp(0.0, 1.0) } else { 1.0 };
    if !n.enabled {
        return None;
    }
    let model = match pb::NrModel::try_from(n.model).unwrap_or(pb::NrModel::NrAuto) {
        pb::NrModel::NrVoice => Some(NrModel::Voice),
        pb::NrModel::NrCw => Some(NrModel::Cw),
        pb::NrModel::NrAuto => None,
    };
    Some(NrSpec { model, strength: n.strength })
}

fn audio_width(spec: &ReceiverSpec) -> f64 {
    match spec.mode {
        Mode::Am | Mode::Sam | Mode::Fm | Mode::Iq => spec.low_hz.abs().max(spec.high_hz.abs()),
        _ => spec.high_hz - spec.low_hz,
    }
}

/// The codec a receiver's frames go in: the one asked for, but I/Q never as Opus (the samples themselves, not a
/// lossy codec's idea of them; at 48 kHz when Opus was asked), and RADE always PCM (the modem's signal, for the
/// page's decoder, as the decoders' lossless audio is).
fn codec_for(sub: &pb::AudioSubscribe, spec: &ReceiverSpec, p: &pb::ReceiverParams) -> pb::Codec {
    match pb::Codec::try_from(sub.codec).unwrap_or(pb::Codec::PcmS16le) {
        _ if rade(p) => pb::Codec::PcmS16le,
        pb::Codec::Opus if spec.mode == Mode::Iq => pb::Codec::PcmS16le,
        c => c,
    }
}

/// The rate a receiver's audio goes at: the one asked for (Opus: 48 kHz); RADE 12 kHz, its decoder's (it takes 8).
fn subscribe_spec(spec: &mut ReceiverSpec, sub: &pb::AudioSubscribe, p: &pb::ReceiverParams) {
    spec.rate = if rade(p) {
        12_000
    } else if sub.codec == pb::Codec::Opus as i32 {
        48_000
    } else {
        match sub.sample_rate {
            12_000 | 24_000 | 48_000 => sub.sample_rate,
            _ => 48_000,
        }
    };
}

fn receiver_state(id: u32, r: &Rx, cause: u32) -> S {
    let info = r.sink.info.lock().clone();
    S::ReceiverState(pb::ReceiverState {
        receiver_id: id,
        revision: r.revision,
        cause_req_id: cause,
        params: Some(r.params.clone()),
        window: info.window.map(|w| w as u32 + 1).unwrap_or(0),
        status: if info.starved { pb::ReceiverStatus::RxNoFreeDdc } else { pb::ReceiverStatus::RxOk } as i32,
        owner: String::new(),
        client_ref: r.client_ref,
        ubersdr: r.remote.as_ref().map(crate::remotes::rx_state),
        kiwi: r.kiwi.as_ref().map(kiwi_rx_state),
        radio_rx: r.radio_rx.as_ref().map(|h| h.state()),
        usb_rx: r.usb.as_ref().map(usb_rx_state),
    })
}

/// A USB SDR receiver's device, for its page.
fn usb_rx_state(u: &engine::usbsdr::UsbRx) -> pb::UsbRxState {
    use engine::kiwi::Phase as P;
    use pb::usb_rx_state::Phase as Q;
    let s = u.status.lock().clone();
    pb::UsbRxState {
        key: u.target.key.clone(),
        label: u.target.label.clone(),
        phase: match s.phase {
            P::Connecting => Q::Connecting,
            P::Live => Q::Live,
            P::Retrying | P::Busy => Q::Retrying,
            P::Ended => Q::Ended,
        } as i32,
        message: s.message,
        retry_ms: s.retry_ms,
        center_hz: s.center_hz,
        rate: s.rate,
        lo_hz: s.lo_hz,
        hi_hz: s.hi_hz,
        gain_db: s.gain_db,
        overload: s.overload,
        dropped: s.dropped,
        outside: s.outside,
        receivers: s.receivers,
    }
}

/// The rate an UberSDR receiver's audio comes at: the subscribed one, when it's a whole multiple of the instance's
/// (12 kHz; AM and FM 24 kHz), else the instance's; I/Q as it comes (12 kHz, or 48 where it's allowed: the frames say).
/// A KiwiSDR (Offload) receiver's connection, for its page.
fn kiwi_rx_state(k: &engine::kiwi::KiwiRx) -> pb::KiwiRxState {
    use engine::kiwi::Phase as P;
    use pb::kiwi_rx_state::Phase as Q;
    let s = k.status.lock().clone();
    let t = &k.target;
    pb::KiwiRxState {
        box_id: t.box_id,
        label: t.label.clone(),
        phase: match s.phase {
            P::Connecting => Q::Connecting,
            P::Live => Q::Live,
            P::Retrying => Q::Retrying,
            P::Ended => Q::Ended,
            P::Busy => Q::Busy,
        } as i32,
        message: s.message,
        retry_ms: s.retry_ms,
        slice_center_hz: s.slice_center_hz,
        slice_rate: s.slice_rate,
        slice_bits: s.slice_bits,
        link_bps: s.link_bps,
        link_max_bps: s.link_max_bps,
        time_source: s.time_source,
        gps_state: s.gps_state,
        overload: s.overload,
        receivers: s.receivers,
        address: crate::kiwis::box_key(&t.host, t.port),
        web_port: t.web_port as u32,
        demod: match k.demod() {
            engine::kiwi::Demod::Server => pb::KiwiDemod::Server,
            engine::kiwi::Demod::Box => pb::KiwiDemod::Box,
        } as i32,
        box_source: s.box_source,
        box_codec: s.box_codec,
    }
}

fn kiwi_demod(d: i32) -> engine::kiwi::Demod {
    if d == pb::KiwiDemod::Box as i32 { engine::kiwi::Demod::Box } else { engine::kiwi::Demod::Server }
}

/// Which box a new KiwiSDR (Offload) receiver is on: a saved one, or one by its address.
fn kiwi_target(app: &App, k: &pb::KiwiSource) -> Result<engine::kiwi::BoxTarget, String> {
    if k.box_id != 0 {
        let t = app.kiwis.target(k.box_id).ok_or("that KiwiSDR (Offload) isn't saved")?;
        return Ok(engine::kiwi::BoxTarget {
            box_id: t.box_id,
            label: t.label,
            host: t.host,
            port: t.port,
            web_port: t.web_port,
            cal_db: t.cal_db,
        });
    }
    let a = kiwioffload::Address::parse(k.address.trim()).map_err(|e| e.to_string())?;
    let label = k.label.trim().chars().take(60).collect::<String>();
    Ok(engine::kiwi::BoxTarget {
        box_id: 0,
        label: if label.is_empty() { a.host.clone() } else { label },
        host: a.host,
        port: a.port,
        web_port: a.web_port,
        cal_db: 0.0,
    })
}

fn remote_rate(spec: &ReceiverSpec) -> u32 {
    let theirs = match spec.mode {
        Mode::Am | Mode::Sam | Mode::Fm => 24_000,
        _ => 12_000,
    };
    if spec.mode != Mode::Iq && spec.rate % theirs == 0 { spec.rate } else { theirs }
}

fn remote_settings(p: &pb::ReceiverParams) -> engine::remote::RemoteSettings {
    let d = engine::remote::RemoteSettings::default();
    engine::remote::RemoteSettings {
        keep_during_tx: p.keep_during_tx.unwrap_or(d.keep_during_tx),
        // (RADE: the modem's signal lossless, for the page's decoder)
        opus: !rade(p) && p.ubersdr_opus.unwrap_or(d.opus),
        iq_margin_db: p.ubersdr_iq_margin_db.unwrap_or(d.iq_margin_db),
    }
}

/// The instance an UberSDR receiver asks for: a saved one, or one by its address.
fn remote_target(app: &App, src: &pb::UbersdrSource) -> Result<engine::remote::UbersdrTarget, String> {
    if src.instance_id != 0 {
        return app
            .remotes
            .target(src.instance_id)
            .ok_or_else(|| "that UberSDR instance isn't saved any more".to_string());
    }
    let url = src.url.trim().trim_end_matches('/').to_string();
    if !(url.starts_with("http://") || url.starts_with("https://"))
        || url.len() > 300
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("an UberSDR receiver needs its address (http:// or https://)".into());
    }
    let label: String = src.label.trim().chars().filter(|c| !c.is_control()).take(60).collect();
    Ok(engine::remote::UbersdrTarget {
        instance_id: 0,
        label: if label.is_empty() { url.clone() } else { label },
        url,
        password: None,
    })
}

fn stream_state(id: u32, r: &Rx, channels: u32) -> S {
    S::AudioStream(pb::AudioStreamState {
        receiver_id: id,
        codec: r.stream.codec as i32,
        sample_rate: r.rate,
        opus_bps: if r.stream.codec == pb::Codec::Opus { r.stream.opus_bps } else { 0 },
        interval_ms: 20,
        jitter_ms: 60,
        channels,
    })
}

fn radio_list(app: &App, user: &str) -> S {
    let radios = app
        .station
        .radios()
        .into_iter()
        .map(|r: RadioEntry| {
            let (availability, reason) = match &r.availability {
                Availability::Available => (pb::Availability::Available, String::new()),
                Availability::InUse => (pb::Availability::InUse, String::new()),
                Availability::BusyElsewhere => (pb::Availability::BusyElsewhere, "streaming to another program".into()),
                Availability::Offline => (pb::Availability::Offline, String::new()),
                Availability::Unsuitable(w) => (pb::Availability::Unsuitable, w.clone()),
                Availability::Starting => (pb::Availability::InUse, "starting".into()),
            };
            pb::RadioInfo {
                radio_id: r.id,
                name: r.name.clone(),
                mac: r.mac.to_vec(),
                address: r.address.map(|a| a.to_string()).unwrap_or_default(),
                gateware: r.gateware.map(|(a, b)| format!("{a}.{b}")).unwrap_or_default(),
                ddc_count: r.ddcs as u32,
                capabilities: r.can_transmit as u32 | (r.gateware_transmits as u32) << 1,
                receive_only: r.marked_receive_only,
                availability: availability as i32,
                holder: r.holder.as_ref().map(|h| pb::Holder {
                    user: h.user.clone(),
                    since_utc_ns: h
                        .since
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos() as i64)
                        .unwrap_or(0),
                    from: vec![],
                    you: h.user == user,
                }),
                engine_reason: reason,
                last_seen_utc_ns: r
                    .last_seen
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i64)
                    .unwrap_or(0),
                saved: r.saved,
                clock_in: hl2::clock::key_in(r.clock_in).into(),
                clock_out: hl2::clock::key_out(r.clock_out).into(),
                region: r.region as u32,
                country: r.country.clone(),
                tx_bands: r.tx_bands.iter().map(|&(low_hz, high_hz)| pb::FreqRange { low_hz, high_hz }).collect(),
                freq_ppb: r.freq_ppb,
                level_trim_db: r.level_trim_db,
                amp_on: r.amp_on,
                amp_gain_db: r.amp_gain_db,
                amp_rated_w: r.amp_rated_w,
                amp_kind: r.amp_link.as_ref().map_or(String::new(), |c| c.kind.id().into()),
                amp_port: r.amp_link.as_ref().map_or(String::new(), |c| c.port.clone()),
                amp_baud: r.amp_link.as_ref().map_or(0, |c| c.baud),
                amp_follow: r.amp_link.as_ref().is_none_or(|c| c.follow),
                amp_auto_power: r.amp_link.as_ref().is_some_and(|c| c.auto_power),
                amp_guard: r.amp_link.as_ref().is_none_or(|c| c.guard),
                antenna: r.antenna.clone(),
                diversity_with: r.partner_of.unwrap_or(0),
                has_settings: r.has_settings,
                mac_twin: r.twin.map(|a| a.to_string()).unwrap_or_default(),
                filter_board: board_key(r.filter_board).into(),
                oc_rx_filter: rx_filter_key(r.oc.rx_filter).into(),
                oc_rx_hpf: r.oc.rx_hpf,
                oc_rx_lpf: r.oc.rx_lpf as u32,
                oc_bands: r
                    .oc
                    .bands
                    .iter()
                    .map(|(band, b)| pb::BandOc {
                        band: band.clone(),
                        rx: b.rx.map_or(-1, i32::from),
                        tx: b.tx.map_or(-1, i32::from),
                        ant_rx: b.ant_rx.unwrap_or(0) as u32,
                        ant_tx: b.ant_tx.unwrap_or(0) as u32,
                    })
                    .collect(),
                power_cal: r
                    .power_cal
                    .iter()
                    .map(|(band, c)| pb::BandPowerCal {
                        band: band.clone(),
                        meter_db: c.meter_db,
                        drive_db: c.drive_db,
                    })
                    .collect(),
                transverters: r
                    .transverters
                    .iter()
                    .map(|x| pb::Transverter {
                        name: x.name.clone(),
                        rf_hz: x.rf_hz,
                        if_hz: x.if_hz,
                        width_hz: x.width_hz,
                        rx_oc: x.rx_oc as u32,
                        tx_oc: x.tx_oc as u32,
                        max_drive: x.max_drive as u32,
                        pa: x.pa,
                    })
                    .collect(),
                limits: Some(pb::TxLimits {
                    max_power_w: r.tx.max_power_w,
                    max_reflected_w: r.tx.max_reflected_w,
                    swr_backoff: r.tx.swr_backoff,
                    swr_trip: r.tx.swr_trip,
                    swr_grace_s: r.tx.swr_grace_s,
                    timeout_s: r.tx.timeout_s,
                    tune_timeout_s: r.tx.tune_timeout_s,
                    temp_warn_c: r.tx.temp_warn_c,
                    temp_backoff_c: r.tx.temp_backoff_c,
                    temp_trip_c: r.tx.temp_trip_c,
                    temp_resume_c: r.tx.temp_resume_c,
                    atu: r.tx.atu.key().into(),
                    atu_max_s: r.tx.atu_max_s,
                    atu_max_swr: r.tx.atu_max_swr,
                    atu_auto: r.tx.atu_auto.key().into(),
                    amp_tune: r.tx.amp_tune.key().into(),
                }),
                removed: r.removed,
            }
        })
        .collect();
    let div_pairs = app
        .station
        .div_pairs()
        .into_iter()
        .map(|(radio_a, radio_b, wiring)| pb::DivPair { radio_a, radio_b, wiring })
        .collect();
    S::RadioList(pb::RadioList { radios, scanning: app.station.scanning(), div_pairs })
}

fn board_key(b: engine::FilterBoard) -> &'static str {
    match b {
        engine::FilterBoard::None => "none",
        engine::FilterBoard::N2adr => "n2adr",
    }
}

fn rx_filter_key(f: engine::oc::RxFilter) -> &'static str {
    match f {
        engine::oc::RxFilter::Auto => "auto",
        engine::oc::RxFilter::Band => "band",
        engine::oc::RxFilter::Off => "off",
        engine::oc::RxFilter::Manual => "manual",
    }
}

/// The receive filters as the wire names them.
fn rx_filter_from(f: &str, hpf: bool, lpf: u32) -> Result<(engine::oc::RxFilter, bool, u8), String> {
    let mode = match f {
        "auto" => engine::oc::RxFilter::Auto,
        "band" => engine::oc::RxFilter::Band,
        "off" => engine::oc::RxFilter::Off,
        "manual" | "" => engine::oc::RxFilter::Manual,
        f => return Err(format!("receive filters: auto, band, off or manual, not \"{f}\"")),
    };
    if lpf > 0x7f {
        return Err("receive low-pass: one filter's pin".into());
    }
    Ok((mode, hpf, lpf as u8))
}

/// A RadioOcSet as the engine's settings.
fn oc_from_wire(
    c: &pb::RadioOcSet,
) -> Result<(engine::FilterBoard, engine::oc::OcConfig, Vec<engine::oc::Transverter>), String> {
    let board = match c.filter_board.as_str() {
        "none" | "" => engine::FilterBoard::None,
        "n2adr" => engine::FilterBoard::N2adr,
        b => return Err(format!("filter board: none or n2adr, not \"{b}\"")),
    };
    let (rx_filter, rx_hpf, rx_lpf) = rx_filter_from(&c.rx_filter, c.rx_hpf, c.rx_lpf)?;
    let pins = |v: i32| -> Result<Option<u8>, String> {
        match v {
            -1 => Ok(None),
            0..=0x7f => Ok(Some(v as u8)),
            _ => Err("OC pins: 0–0x7f, or -1 for as worked out".into()),
        }
    };
    let mut bands = std::collections::BTreeMap::new();
    for b in &c.bands {
        let ant = |a: u32| -> Result<Option<u8>, String> {
            match a {
                0 => Ok(None),
                1..=3 => Ok(Some(a as u8)),
                _ => Err("I/O board antennas: 1–3".into()),
            }
        };
        let o = engine::oc::BandOc { rx: pins(b.rx)?, tx: pins(b.tx)?, ant_rx: ant(b.ant_rx)?, ant_tx: ant(b.ant_tx)? };
        if o != engine::oc::BandOc::default() {
            bands.insert(b.band.clone(), o);
        }
    }
    let oc = engine::oc::OcConfig { rx_filter, rx_hpf, rx_lpf, bands };
    engine::oc::check(&oc)?;
    let xv: Vec<engine::oc::Transverter> = c
        .transverters
        .iter()
        .map(|x| engine::oc::Transverter {
            name: x.name.trim().to_string(),
            rf_hz: x.rf_hz,
            if_hz: x.if_hz,
            width_hz: x.width_hz,
            rx_oc: x.rx_oc.min(0xff) as u8,
            tx_oc: x.tx_oc.min(0xff) as u8,
            max_drive: x.max_drive.min(0xff) as u8,
            pa: x.pa,
        })
        .collect();
    engine::oc::check_transverters(&xv)?;
    Ok((board, oc, xv))
}

pub(crate) fn error(req: u32, code: pb::ErrorCode, message: impl Into<String>) -> Message {
    msg(req, S::Error(pb::Error { code: code as i32, message: message.into(), object_id: 0, detail: vec![] }))
}

/// Now, whole seconds since the Unix epoch.
fn now_utc_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub(crate) static NEXT_CLIENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Each page open: where from, and its browser (for the log).
static PAGES: parking_lot::Mutex<BTreeMap<u64, String>> = parking_lot::Mutex::new(BTreeMap::new());

/// Until accounts exist, a browser is a user: the session ids this server issued, each with its own name (random, not
/// taken from the id: the name is shown to everyone, the id is the browser's secret). Only an id issued here is
/// accepted again, so no client can pick another's.
static SESSIONS: std::sync::LazyLock<
    parking_lot::Mutex<std::collections::HashMap<Vec<u8>, (String, std::time::Instant)>>,
> = std::sync::LazyLock::new(Default::default);

/// The user a session id stands for, if this server issued it.
pub(crate) fn user_name(session: &[u8]) -> Option<String> {
    let mut m = SESSIONS.lock();
    let e = m.get_mut(session)?;
    e.1 = std::time::Instant::now();
    Some(e.0.clone())
}

/// The session presented if it was issued here for this user, else a new one for it: (id, user, resumed).
fn session_named(asked: &[u8], name: &str) -> (Vec<u8>, String, bool) {
    if user_name(asked).is_some_and(|u| u == name) {
        return (asked.to_vec(), name.to_string(), true);
    }
    let mut m = SESSIONS.lock();
    let now = std::time::Instant::now();
    loop {
        let mut id = vec![0u8; 16];
        let _ = getrandom::fill(&mut id);
        if !m.contains_key(&id) {
            m.insert(id.clone(), (name.to_string(), now));
            return (id, name.to_string(), false);
        }
    }
}

/// The session presented if it was issued here, else a new one: (id, user, resumed).
fn session_for(asked: &[u8]) -> (Vec<u8>, String, bool) {
    if let Some(u) = user_name(asked) {
        return (asked.to_vec(), u, true);
    }
    let mut m = SESSIONS.lock();
    // (unused for 30 days: forgotten; the map stays small)
    let now = std::time::Instant::now();
    m.retain(|_, (_, at)| now.duration_since(*at) < std::time::Duration::from_secs(30 * 24 * 3600));
    loop {
        let mut id = vec![0u8; 16];
        let mut n = [0u8; 4];
        let _ = getrandom::fill(&mut id);
        let _ = getrandom::fill(&mut n);
        let name = format!("local-{}", n.iter().map(|b| format!("{b:02x}")).collect::<String>());
        if !m.contains_key(&id) && !m.values().any(|(u, _)| *u == name) {
            m.insert(id.clone(), (name.clone(), now));
            return (id, name, false);
        }
    }
}

struct Bound {
    radio: u32,
    engine: Arc<Engine>,
    receive_only: bool,
    /// The radio's skimmer, while this page runs it.
    skim: Option<Skim>,
    /// The radio's signal scan, while this page has it on, and the last report sent (its sequence number).
    scan: Option<(Arc<engine::ScanSink>, u64)>,
    /// The spectrogram's new rows, while this page has them on, and what the ring wakes for them.
    spec: Option<(crate::spectrogram::Live, Arc<Notify>)>,
}

/// The skimmer's frames and state on their way to the page, and each channel's frame count.
struct Skim {
    sink: Arc<engine::SkimSink>,
    seq: BTreeMap<u16, u16>,
}

impl Skim {
    fn state(&self) -> pb::SkimState {
        pb::SkimState {
            replaced: self.sink.replaced.load(Ordering::Acquire),
            stopped: self.sink.stopped.load(Ordering::Acquire),
            bands: (self.sink.info.lock().iter())
                .map(|b| pb::SkimBandState {
                    key: b.key.clone(),
                    ddc: b.window.map_or(0, |w| w as u32 + 1),
                    shared: b.shared,
                    rate: b.rate,
                })
                .collect(),
        }
    }
}

fn skim_spec(s: pb::SkimSet, full: bool) -> Result<engine::SkimSpec, String> {
    let mut bands = Vec::new();
    for b in s.bands {
        let mut chans = Vec::new();
        for c in b.chans {
            let id = u16::try_from(c.id).map_err(|_| format!("channel {}: 1 to 65535", c.id))?;
            chans.push(engine::ChanSpec {
                id,
                center_hz: c.center_hz,
                half_hz: c.half_hz,
                rate: c.rate,
                period_ms: c.period_ms,
                busy_ms: c.busy_ms,
            });
        }
        bands.push(engine::BandSpec { key: b.key, chans });
    }
    if bands.iter().map(|b| b.chans.len()).sum::<usize>() > SKIM_CHANS {
        return Err(format!("{SKIM_CHANS} channels at most"));
    }
    let spec = engine::SkimSpec { bands, open_filters: s.open_filters && full };
    spec.check()?;
    Ok(spec)
}

/// The skimmer's channels at most.
const SKIM_CHANS: usize = 64;
/// A page's link backed up this long over its own audio and spectra: the skimmer's frames are let go, not added to it.
const SKIM_LATE: Duration = Duration::from_millis(150);

impl Bound {
    fn receive_only(app: &App, radio: u32) -> bool {
        app.station.radios().iter().find(|r| r.id == radio).is_none_or(|r| r.receive_only)
    }
}

/// A receiver's diversity as its params say: off (its tap dropped), or on: the partner chosen and taken (started in
/// the background: `div_tick` picks it up), the slice and settings in A's spec, B's tap on the slice.
/// `on`: the radio the receiver runs on (the session's, or another HL2 beside it), whose partner is paired.
#[allow(clippy::too_many_arguments)]
fn div_update(
    app: &App,
    user: &str,
    b: &Bound,
    on: u32,
    div: &mut Option<crate::diversity::DivRx>,
    params: &pb::ReceiverParams,
    spec: &mut ReceiverSpec,
) {
    use crate::diversity::{DivRx, Partner};
    let Some(d) = params.diversity.as_ref().filter(|d| d.on) else {
        if let Some(mut dv) = div.take() {
            dv.drop_tap();
        }
        return;
    };
    let dv = div.get_or_insert_with(DivRx::new);
    let pairs = app.station.div_pairs();
    let pid = crate::diversity::partner_for(&pairs, on, d.partner_radio_id);
    if pid != dv.partner_id {
        dv.drop_tap();
        dv.b = None;
        dv.starting = None;
        dv.partner_id = pid;
        dv.partner = Partner::None;
        dv.tried = None;
    }
    dv.partner_name =
        pid.and_then(|p| app.station.radios().into_iter().find(|r| r.id == p)).map(|r| r.name).unwrap_or_default();
    if pid.is_none() {
        dv.problem = "no second radio is paired with this one: pair one (Diversity: wiring)".into();
    } else if dv.b.is_none() && dv.starting.is_none() && dv.partner != Partner::Unavailable {
        // (a receiver on another HL2: its partner once that radio runs, the next tick)
        let held = on == b.radio || app.station.radios().iter().any(|r| r.id == on && r.partner_of == Some(b.radio));
        if held {
            div_start(app, user, b, on, dv);
        } else {
            dv.partner = Partner::Unavailable;
            dv.problem = "waiting for this receiver's radio to start".into();
            dv.tried = None;
        }
    }
    crate::diversity::apply(spec, d, dv);
    div_set_tap(dv);
}

/// Take B as the partner of `on` (the receiver's radio: the session's, or another HL2 beside it), in the background
/// (starting a radio takes a moment). The session's own radio (the partner of a receiver on another HL2) runs
/// already: its engine at once, the other HL2's receive filters following it.
fn div_start(app: &App, user: &str, own: &Bound, on: u32, dv: &mut crate::diversity::DivRx) {
    let Some(pid) = dv.partner_id else { return };
    if pid == own.radio {
        if on != own.radio
            && let Err(e) = app.station.take_partner(user, own.radio, on)
        {
            tracing::info!("radio {on}: as radio {}'s partner: {e}", own.radio);
        }
        dv.b = Some(own.engine.clone());
        dv.starting = None;
        dv.partner = crate::diversity::Partner::Running;
        dv.problem.clear();
        dv.tried = Some(Instant::now());
        div_set_tap(dv);
        return;
    }
    let a = own.radio;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (st, u) = (app.station.clone(), user.to_string());
    tokio::task::spawn_blocking(move || {
        let r = if on == a { st.take_partner(&u, a, pid) } else { st.take_partner_led(&u, a, on, pid) };
        let _ = tx.send(r.map_err(|e| e.to_string()));
    });
    dv.starting = Some(rx);
    dv.partner = crate::diversity::Partner::Starting;
    dv.problem.clear();
    dv.tried = Some(Instant::now());
}

/// B's tap on the slice now (made once B runs).
fn div_set_tap(dv: &mut crate::diversity::DivRx) {
    let (Some(b), Some(spec)) = (dv.b.clone(), dv.tap_spec()) else { return };
    match dv.tap.as_ref() {
        Some((id, sink)) => b.set_receiver(*id, spec, sink.clone()),
        None => {
            let id = b.new_id(&NEXT_RX);
            let sink = AudioSink::new(Arc::new(Notify::new()));
            *sink.iq_tap.lock() = Some(dv.link.clone());
            b.set_receiver(id, spec, sink.clone());
            dv.tap = Some((id, sink));
        }
    }
}

/// A receiver on a USB SDR (`key`): its diversity as the page set it. B is the same RSPduo's other tuner, a tap
/// receiver on it (started at once, set to the slice each time); none for a device without a second tuner (the
/// receiver then runs without diversity, saying why). `spec` gets its `DivSpec`.
fn usb_div_update(
    app: &App,
    key: &str,
    div: &mut Option<crate::diversity::DivRx>,
    params: &pb::ReceiverParams,
    spec: &mut ReceiverSpec,
    ctl: &Arc<engine::remote::UbersdrCtl>,
) {
    use crate::diversity::{DivRx, Partner};
    let Some(d) = params.diversity.as_ref().filter(|d| d.on) else {
        *div = None;
        return;
    };
    let dv = div.get_or_insert_with(DivRx::new);
    let Some(pk) = crate::diversity::usb_partner(key) else {
        dv.usb_tap = None;
        dv.usb_partner = None;
        dv.partner = Partner::Unavailable;
        dv.problem = "diversity on a USB SDR takes an RSPduo's two tuners: this device has one".into();
        return;
    };
    if dv.usb_partner.as_deref() != Some(pk.as_str()) {
        dv.usb_tap = None;
        dv.usb_partner = Some(pk.clone());
    }
    // (one device, one clock: nothing to check)
    dv.link.clock_ok.store(true, Ordering::Relaxed);
    dv.clock_problem.clear();
    crate::diversity::apply(spec, d, dv);
    let Some(tap) = dv.tap_spec() else { return };
    match dv.usb_tap.as_ref() {
        Some(t) => t.set(tap, true),
        None => match app.usb_sdrs.target(&pk) {
            Ok(target) => {
                dv.partner_name = target.label.clone();
                let sink = AudioSink::new(Arc::new(Notify::new()));
                *sink.iq_tap.lock() = Some(dv.link.clone());
                tracing::info!("diversity: {} as B, beside {key}", target.label);
                dv.usb_tap =
                    Some(engine::usbsdr::UsbRx::start(&app.usb_sdrs.devices, target, tap, true, sink, ctl.clone()));
                dv.partner = Partner::Starting;
                dv.problem.clear();
            }
            Err(e) => {
                dv.partner = Partner::Unavailable;
                dv.problem = e;
            }
        },
    }
}

/// Five times a second, each diversity receiver on a USB SDR: where its partner tuner stands, the state to the page.
fn usb_div_tick(rxs: &mut BTreeMap<u32, Rx>) -> Vec<S> {
    let mut out = Vec::new();
    for (&id, r) in rxs.iter_mut() {
        let (Some(_), Some(dv)) = (r.usb.as_ref(), r.div.as_mut()) else { continue };
        if let Some(t) = dv.usb_tap.as_ref() {
            (dv.partner, dv.problem) = crate::diversity::usb_partner_state(&t.status.lock());
        }
        let st = dv.link.take_state();
        if st.is_some() || dv.partner != crate::diversity::Partner::Running {
            out.push(S::DiversityState(crate::diversity::state_pb(id, dv, st)));
        }
    }
    out
}

/// Partners of radio `a` none of the session's receivers uses any more: let go.
fn release_unused_partners<'a>(app: &App, user: &str, a: u32, mut rxs: impl Iterator<Item = &'a Rx>) {
    if !rxs.any(|r| r.div.is_some()) {
        app.station.release_partner(user, a);
    }
}

/// Five times a second, each diversity receiver: its partner started (or not), its clock checked, the coarse K, the
/// state to the page.
fn div_tick(app: &App, user: &str, b: &Bound, rxs: &mut BTreeMap<u32, Rx>) -> Vec<S> {
    use crate::diversity::{ClockOf, Partner};
    use tokio::sync::oneshot::error::TryRecvError;
    let now = Instant::now();
    let radios = app.station.radios();
    let mut out = Vec::new();
    for (&id, r) in rxs.iter_mut() {
        // (on a USB SDR: usb_div_tick's)
        if r.usb.is_some() {
            continue;
        }
        let Some(dv) = r.div.as_mut() else { continue };
        if let Some(rx) = dv.starting.as_mut() {
            match rx.try_recv() {
                Ok(Ok(e)) => {
                    dv.starting = None;
                    dv.b = Some(e);
                    dv.partner = Partner::Running;
                    dv.problem.clear();
                    div_set_tap(dv);
                }
                Ok(Err(why)) => {
                    dv.starting = None;
                    dv.partner = Partner::Unavailable;
                    dv.problem = why;
                }
                Err(TryRecvError::Closed) => {
                    dv.starting = None;
                    dv.partner = Partner::Unavailable;
                    dv.problem = "the partner radio didn't start".into();
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if dv.b.as_ref().is_some_and(|e| e.is_stopped()) {
            dv.b = None;
            dv.tap = None;
            dv.partner = Partner::Unavailable;
            dv.problem = "the partner radio stopped".into();
        }
        // (tried again every 10 s while it can't be had)
        // (the radio the receiver runs on: the session's, or another HL2 once it runs)
        let (on, ea) = match r.radio_rx.as_ref() {
            Some(h) => match h.engine.clone() {
                Some(e) => (h.radio, e),
                None => continue,
            },
            None => (b.radio, b.engine.clone()),
        };
        if dv.partner == Partner::Unavailable
            && dv.tried.is_none_or(|t| now.duration_since(t) > Duration::from_secs(10))
        {
            div_start(app, user, b, on, dv);
        }
        dv.coarse(&ea, now);
        let ra = radios.iter().find(|x| x.id == on);
        let rb = dv.partner_id.and_then(|p| radios.iter().find(|x| x.id == p));
        let clock = match (ra, rb, dv.b.as_ref()) {
            (Some(ra), Some(rb), Some(eb)) => {
                let (sa, sb) = (ea.status().clock, eb.status().clock);
                let wiring = app
                    .station
                    .div_pairs()
                    .into_iter()
                    .find(|(x, y, _)| (*x == ra.id && *y == rb.id) || (*x == rb.id && *y == ra.id))
                    .map(|p| p.2)
                    .unwrap_or_default();
                let fed = crate::diversity::fed_by(&wiring, ra.mac, rb.mac);
                let (fa, fb) = fed.unwrap_or_default();
                crate::diversity::clock_problem(
                    &ClockOf { name: &ra.name, ref_in: ra.clock_in, status: &sa, fed: fa },
                    &ClockOf { name: &rb.name, ref_in: rb.clock_in, status: &sb, fed: fb },
                    fed.is_some(),
                )
            }
            _ => Some(String::new()),
        };
        dv.link.clock_ok.store(clock.is_none(), Ordering::Relaxed);
        dv.clock_problem = clock.unwrap_or_default();
        if let (Some(ra), Some(rb), Some(eb)) = (ra, rb, dv.b.as_ref()) {
            let (ca, cb) = (ea.tx.status.lock().rx_oc, eb.tx.status.lock().rx_oc);
            dv.rx_oc = (ca as u32, cb as u32);
            dv.filter_problem =
                crate::diversity::filter_problem((&ra.name, ra.filter_board, ca), (&rb.name, rb.filter_board, cb))
                    .unwrap_or_default();
        }
        let st = dv.link.take_state();
        if st.is_some() || dv.partner != Partner::Running {
            out.push(S::DiversityState(crate::diversity::state_pb(id, dv, st)));
        }
    }
    out
}

/// Drop this session's views and receivers from the engine it was bound to.
fn unbind(bound: &mut Option<Bound>, views: &mut BTreeMap<u32, View>, rxs: &mut BTreeMap<u32, Rx>) {
    if let Some(b) = bound.take() {
        for id in views.keys() {
            b.engine.delete_view(*id);
        }
        for (id, r) in rxs.iter_mut() {
            if !r.elsewhere() {
                b.engine.delete_receiver(*id);
            }
            // (a USB SDR's receiver stays, its partner tuner with it)
            if let Some(dv) = r.div.as_mut().filter(|_| r.usb.is_none()) {
                dv.drop_tap();
            }
        }
        if let Some(s) = b.skim {
            b.engine.stop_skim(s.sink);
        }
        if let Some((s, _)) = b.scan {
            b.engine.scan_remove(s);
        }
        if let (Some((_, n)), Some(ring)) = (b.spec, b.engine.spectrogram.as_ref()) {
            ring.unsubscribe(&n);
        }
    }
    for (id, v) in views.iter() {
        if let Some(r) = rxs.get(&v.remote) {
            source_view(r, *id, None);
        }
    }
    views.clear();
    // (UberSDR and KiwiSDR (Offload) receivers need no radio: they stay; those on another HL2 go with it)
    rxs.retain(|_, r| r.off_radio());
}

/// A page's radio gone: why, and (a steal) who took it.
fn unbound(reason: &UnbindReason, bind_epoch: u32) -> S {
    let (r, by) = match reason {
        UnbindReason::Released => (pb::UnbindReason::Released, ""),
        UnbindReason::Switched => (pb::UnbindReason::Switched, ""),
        UnbindReason::RadioLost => (pb::UnbindReason::RadioLost, ""),
        UnbindReason::ServerStopping => (pb::UnbindReason::ServerStopping, ""),
        UnbindReason::Stolen(by) => (pb::UnbindReason::Stolen, by.as_str()),
    };
    let message = if by.is_empty() { String::new() } else { format!("taken by {by}") };
    S::RadioUnbound(pb::RadioUnbound { reason: r as i32, by: by.to_string(), message, bind_epoch })
}

async fn send_radio_state(ws: &mut WebSocket, b: &Bound) -> Result<(), axum::Error> {
    ws.send(msg(0, radio_status(b.radio, &b.engine, b.receive_only))).await?;
    ws.send(msg(0, ddc_windows(&b.engine))).await?;
    ws.send(msg(0, rx_gain(&b.engine, b.radio, "", true))).await
}

/// The browser a user agent names, for the log ("" not known). Edge and Opera say Chrome too, and Chrome says Safari:
/// the most particular first.
fn browser(agent: &str) -> &'static str {
    [("Edg/", "Edge"), ("OPR/", "Opera"), ("Firefox/", "Firefox"), ("Chrome/", "Chrome"), ("Safari/", "Safari")]
        .into_iter()
        .find(|(k, _)| agent.contains(k))
        .map_or("", |(_, n)| n)
}

/// `full`: may change radios' settings; `local`: on this machine (may set the remote-access password).
async fn session(
    mut ws: WebSocket,
    app: Arc<App>,
    here: &crate::visitors::Here,
    full: bool,
    local: bool,
    tag: String,
) -> Result<(), axum::Error> {
    let client = NEXT_CLIENT.fetch_add(1, Ordering::Relaxed);
    tracing::info!("page {client}: receive link from {tag}");
    PAGES.lock().insert(client, tag);
    let mut views: BTreeMap<u32, View> = BTreeMap::new();
    let mut bound: Option<Bound> = None;
    let mut rxs: BTreeMap<u32, Rx> = BTreeMap::new();
    // However the session ends (an error included), its views go and the station hears the client has gone.
    let r = tokio::select! {
        r = run(&mut ws, &app, here, client, full, local, &mut views, &mut bound, &mut rxs) => r,
        // (blocked or signed out, and still here: held up by a page that takes nothing. A radio it was taking
        // meanwhile is let go)
        _ = here.shut_for(Duration::from_secs(3)) => {
            let app = app.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(30)).await;
                app.station.detach(client);
            });
            Ok(())
        }
    };
    PAGES.lock().remove(&client);
    unbind(&mut bound, &mut views, &mut rxs);
    app.station.detach(client);
    app.links.gone(client);
    app.ctldevs.gone(client);
    app.notifier.detach(client);
    app.reporting.udp.detach(client);
    r
}

/// The session's radio for CAT, TCI and KISS (None: it holds none): the browser joins that radio's (leaving the one it
/// had), its CAT state as last said passed on (a browser with CAT on serves its new radio's), and what the page is
/// to be told (the radio's ports, TCI and KISS).
#[allow(clippy::too_many_arguments)]
fn cat_bind(
    app: &App,
    client: u64,
    user: &str,
    engine: Option<&Arc<Engine>>,
    last: &Option<pb::CatState>,
    cat_tx: &tokio::sync::mpsc::UnboundedSender<pb::CatCommand>,
    link: &mut Option<Arc<crate::links::Link>>,
    tci_w: &mut Option<tokio::sync::watch::Receiver<pb::TciStatus>>,
    info_w: &mut Option<tokio::sync::watch::Receiver<crate::cat::CatInfo>>,
    kiss_w: &mut Option<tokio::sync::watch::Receiver<pb::KissStatus>>,
) -> Vec<S> {
    let mac = engine.map(|e| station::mac_string(&e.radio.mac));
    *link = app.links.bind(client, mac.as_deref().map(|m| (m, engine.cloned())));
    let Some(l) = link.as_ref() else {
        *tci_w = None;
        *info_w = None;
        *kiss_w = None;
        return vec![
            S::TciStatus(pb::TciStatus::default()),
            S::CatStatus(pb::CatStatus::default()),
            S::KissStatus(pb::KissStatus::default()),
            S::HpsdrStatus(app.hpsdr.status(None)),
        ];
    };
    if let Some(s) = last {
        app.links.update(client, user, s.clone(), cat_tx);
    }
    let mut t = l.tci.watch();
    let mut i = l.hub.info();
    // (another user's programs go: they connected to that one's)
    l.packet.kiss.held_by(user);
    let mut k = l.packet.kiss.watch();
    // (let go of before `status` takes packet's lock)
    let kiss = k.borrow_and_update().clone();
    let out = vec![
        S::TciStatus(t.borrow_and_update().clone()),
        S::CatStatus(crate::links::Links::status(l, *i.borrow_and_update(), client)),
        S::KissStatus(l.packet.status(client, kiss)),
        S::HpsdrStatus(app.hpsdr.status(Some(&l.mac))),
    ];
    *tci_w = Some(t);
    *info_w = Some(i);
    *kiss_w = Some(k);
    out
}

async fn run(
    ws: &mut WebSocket,
    app: &Arc<App>,
    here: &crate::visitors::Here,
    client: u64,
    full: bool,
    local: bool,
    views: &mut BTreeMap<u32, View>,
    bound: &mut Option<Bound>,
    rxs: &mut BTreeMap<u32, Rx>,
) -> Result<(), axum::Error> {
    // The DX cluster and RBN this page follows (their tasks end with the session), and what they hear.
    let mut clusters: HashMap<String, crate::spots::Following> = HashMap::new();
    let (spot_tx, mut spot_rx) = tokio::sync::mpsc::unbounded_channel::<S>();
    let mut meter_tick = tokio::time::interval(Duration::from_millis(66));
    meter_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut meter_seq = 0u16;
    let notify = Arc::new(Notify::new());
    let mut user: Option<String> = None;
    // The saved session the page runs (its station reports the page's decoders' spots), if it runs one.
    let mut saved_id: Option<String> = None;
    let mut bind_epoch = 0u32;
    let mut status_tick = tokio::time::interval(Duration::from_secs(1));
    let mut div_ticker = tokio::time::interval(Duration::from_millis(200));
    div_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut stopping = app.stopping.clone();
    let mut blocked = std::pin::pin!(here.shut());
    let mut events = app.station.subscribe();
    // CAT commands for this browser, while it serves CAT; its radio's CAT and TCI (each radio has its own), their
    // states as they change; its CAT state as it last said (passed to a radio taken after).
    let (cat_tx, mut cat_rx) = tokio::sync::mpsc::unbounded_channel::<pb::CatCommand>();
    // HPSDR's radio and what happens on it.
    let (mut hpsdr_radio, mut hpsdr_live) = app.hpsdr.watch();
    // (the logbooks' version: now, and at each change)
    let mut log_version = app.log.subscribe();
    log_version.mark_changed();
    // (the bookmarks', the same)
    let mut marks_version = app.bookmarks.subscribe();
    marks_version.mark_changed();
    // (this computer's figures, each second: to its operators)
    let mut host_now = app.host.subscribe();
    // (the rotator: now, once signed in or not, and at each change)
    let mut rot = app.rotator.subscribe();
    rot.mark_changed();
    // (MQTT: its connection and the topics shown to every page; its log and buttons to signed-in pages)
    let mut mq = app.mqtt.subscribe();
    mq.mark_changed();
    // (SO2R: now, at each change, and when this page takes or lets go of a radio: its part in the pair)
    let mut so2r_w = app.so2r.subscribe();
    so2r_w.mark_changed();
    let mut so2r_mine: Option<Option<u32>> = None;
    // (notifications for this page's session, once it has said hello)
    let mut notes: Option<tokio::sync::mpsc::UnboundedReceiver<S>> = None;
    let mut cat_link: Option<Arc<crate::links::Link>> = None;
    let mut tci_w: Option<tokio::sync::watch::Receiver<pb::TciStatus>> = None;
    // ...its KISS port, and what becomes of this page's modems' frames.
    let mut kiss_w: Option<tokio::sync::watch::Receiver<pb::KissStatus>> = None;
    let (packet_tx, mut packet_rx) = tokio::sync::mpsc::channel::<pb::PacketTx>(crate::packet::REPORTS);
    // (FreeDV Reporter: this page's place on its session's connection, and the list, while it wants them)
    let mut freedv: Option<crate::report::freedv::Page> = None;
    let mut freedv_w: Option<tokio::sync::watch::Receiver<Arc<crate::report::freedv::Snapshot>>> = None;
    let mut info_w: Option<tokio::sync::watch::Receiver<crate::cat::CatInfo>> = None;
    let mut last_cat: Option<pb::CatState> = None;
    // The server computer's controllers: the list (now, and at each change), and the controls of those this page
    // applies.
    let (ctl_tx, mut ctl_rx) = tokio::sync::mpsc::unbounded_channel::<pb::CtlInput>();
    let mut ctl_list = app.ctldevs.watch();
    ctl_list.mark_changed();
    // UberSDR: what this page's receivers on instances share (transmitting, the operator there), the saved list and
    // what's found (sent while this page looks), and the answers to checks that take a while (req, reply).
    let ubctl = Arc::new(engine::remote::UbersdrCtl::default());
    ubctl.touch();
    let mut ub_saved = app.remotes.subscribe_saved();
    let mut ub_found = app.remotes.subscribe_found();
    let mut ub_browsing = false;
    let (ub_tx, mut ub_rx) = tokio::sync::mpsc::unbounded_channel::<(u32, Result<S, String>)>();
    // KiwiSDR (Offload): the saved boxes and what's found (sent while this page looks); answers come as UberSDR's do.
    let mut kiwi_saved = app.kiwis.subscribe_saved();
    let mut usb_saved = app.usb_sdrs.subscribe_saved();
    let mut kiwi_found = app.kiwis.subscribe_found();
    let mut kiwi_browsing = false;
    let result = loop {
        tokio::select! {
            m = ws.recv() => {
                let Some(m) = m else { break Ok(()) };
                let m = m?;
                let Message::Binary(b) = m else {
                    if let Message::Close(_) = m { break Ok(()); }
                    continue;
                };
                // (a receiver's audio made by the page, for the server computer's device it plays on)
                if let Some((id, codec, payload)) = wire::meters::audio::parse_page_audio(&b) {
                    if let Some(h) = rxs.get_mut(&(id as u32)).and_then(|r| r.host.as_mut()) {
                        h.page_audio(codec, payload);
                    }
                    continue;
                }
                let Some(cm) = wire::parse_client(&b) else { continue };
                let req = cm.req_id;
                match cm.msg {
                    Some(C::Hello(_)) if user.is_some() => {
                        ws.send(error(req, pb::ErrorCode::InvalidArgument, "hello was said already on this connection")).await?;
                    }
                    Some(C::Hello(h)) => {
                        // The saved session the page runs is the user (every page on it shares its radio); a page
                        // without one is a user of its own. The connection's id, presented again on a reconnect,
                        // finds its radio.
                        let saved = Some(h.profile.as_str()).filter(|p| !p.is_empty()).and_then(|p| app.station.db().session(p));
                        saved_id = saved.as_ref().map(|s| s.id.clone());
                        if let Some(s) = &saved_id {
                            ubctl.set_passes(app.remotes.passes(s));
                        }
                        let (session, name, resumed) = match &saved {
                            Some(s) => session_named(&h.session, &s.name),
                            None => session_for(&h.session),
                        };
                        ws.send(msg(req, S::Welcome(pb::Welcome {
                            server: concat!("hl2trx ", env!("CARGO_PKG_VERSION")).into(),
                            protocol_minor: wire::PROTOCOL_MINOR,
                            capabilities: vec![],
                            session,
                            resumed,
                            user: name.clone(),
                            permissions: vec!["admin".into(), "operate".into()],
                            limits: Some(pb::Limits { max_views: 12, max_width_px: 8192, max_line_rate: 30 }),
                            tick_hz: 76_800_000,
                            lease_ms: 600,
                            renew_ms: 100,
                            time_zone: crate::host::time_zone(),
                        }))).await?;
                        ws.send(msg(0, S::ServerStatus(pb::ServerStatus {
                            setup: pb::SetupState::Ready as i32,
                            active_radios: app.station.radios().iter().filter(|r| r.holder.is_some()).count() as u32,
                            max_active_radios: 2,
                            radio_link_mbps: 0.0,
                        }))).await?;
                        ws.send(msg(0, radio_list(app, &name))).await?;
                        if let Some((radio, engine)) = app.station.attach(&name, client) {
                            bind_epoch += 1;
                            let b = Bound { radio, receive_only: Bound::receive_only(app, radio), engine, skim: None, scan: None, spec: None };
                            ws.send(msg(0, S::RadioBound(pb::RadioBound { radio_id: radio, bind_epoch }))).await?;
                            send_radio_state(ws, &b).await?;
                            *bound = Some(b);
                        }
                        for m in cat_bind(app, client, &name, bound.as_ref().map(|b| &b.engine), &last_cat, &cat_tx, &mut cat_link, &mut tci_w, &mut info_w, &mut kiss_w) {
                            ws.send(msg(0, m)).await?;
                        }
                        app.ctldevs.page(client, cat_link.as_ref().map(|l| l.mac.as_str()), &name, full, &ctl_tx);
                        ws.send(msg(0, S::SnapshotEnd(pb::SnapshotEnd {}))).await?;
                        here.runs(saved_id.as_deref().unwrap_or(""), saved.as_ref().map_or("", |s| s.name.as_str()));
                        let (nrx, history) = app.notifier.attach(client, &crate::notify::Notifier::key(saved_id.as_deref(), &name), full);
                        notes = Some(nrx);
                        // (what its session's WSJT-X UDP program asks, to the pages that may transmit; by the same way)
                        if full && let (Some(id), Some(tx)) = (&saved_id, app.notifier.sender(client)) {
                            app.reporting.udp.attach(client, id, tx);
                        }
                        ws.send(msg(0, S::NotifyHistory(history))).await?;
                        ub_saved.mark_unchanged();
                        ws.send(msg(0, S::UbersdrInstances(app.remotes.instances()))).await?;
                        kiwi_saved.mark_unchanged();
                        ws.send(msg(0, S::KiwiBoxes(app.kiwis.boxes()))).await?;
                        usb_saved.mark_unchanged();
                        ws.send(msg(0, S::UsbDevices(app.usb_sdrs.last()))).await?;
                        user = Some(name);
                    }
                    _ if user.is_none() => {}
                    Some(C::Ping(p)) => {
                        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as i64).unwrap_or(0);
                        ws.send(msg(req, S::Pong(pb::Pong { client_ms: p.client_ms, server_utc_ns: ns, tick: 0 }))).await?;
                    }
                    Some(C::RadioClockSet(_) | C::RadioCalibrationSet(_) | C::RadioOcSet(_) | C::RadioPowerCalSet(_) | C::RadioReceiveOnlySet(_) | C::RadioAmpSet(_) | C::RadioAmpLinkSet(_) | C::RadioNameSet(_) | C::RadioAntennaSet(_) | C::RadioAdd(_) | C::RadioRemove(_) | C::RadioLimitsSet(_) | C::DivPairSet(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to change a radio's settings")).await?;
                    }
                    Some(C::RadioOcSet(c)) => match oc_from_wire(&c) {
                        Ok((board, oc, xv)) => match app.station.set_oc(c.radio_id, board, oc, xv) {
                            Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                            Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                        },
                        Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                    },
                    Some(C::RadioPowerCalSet(c)) => {
                        let cal = c
                            .bands
                            .iter()
                            .filter(|b| b.meter_db != 0.0 || b.drive_db != 0.0)
                            .map(|b| (b.band.clone(), engine::tx::BandCal { meter_db: b.meter_db, drive_db: b.drive_db }))
                            .collect();
                        match app.station.set_power_cal(c.radio_id, cal) {
                            Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                            Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                        }
                    }
                    Some(C::RadioClockSet(c)) => {
                        match (hl2::clock::parse_in(&c.clock_in), hl2::clock::parse_out(&c.clock_out)) {
                            (Some(i), Some(o)) => match app.station.set_clock(c.radio_id, i, o) {
                                Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                                Err(e) => ws.send(error(req, pb::ErrorCode::Conflict, e)).await?,
                            },
                            _ => ws.send(error(req, pb::ErrorCode::InvalidArgument, "clock_in: crystal, 10m or 76.8m; clock_out: off, 10m or 76.8m")).await?,
                        }
                    }
                    Some(C::HpsdrSet(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to switch HPSDR")).await?;
                    }
                    Some(C::HpsdrSet(h)) => match cat_link.as_ref() {
                        Some(l) => {
                            let name = app.station.radios().into_iter().find(|r| station::mac_string(&r.mac) == l.mac).map_or_else(|| l.mac.clone(), |r| r.name);
                            match app.hpsdr.set(&crate::hpsdr::Served { mac: l.mac.clone(), name }, h.on) {
                                Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                                Err(e) => ws.send(error(req, pb::ErrorCode::Conflict, e)).await?,
                            }
                        }
                        None => ws.send(error(req, pb::ErrorCode::NotBound, "take a radio first: HPSDR serves the session's radio")).await?,
                    },
                    Some(C::HostAudioRoute(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to play receivers on the server computer's own devices")).await?;
                    }
                    Some(C::HostAudioRoute(h)) => {
                        let Some(r) = rxs.get_mut(&h.receiver_id) else {
                            ws.send(error(req, pb::ErrorCode::NotFound, "no such receiver")).await?;
                            continue;
                        };
                        let gain = if h.gain.is_finite() { h.gain.clamp(0.0, 4.0) } else { 0.0 };
                        let pan = if h.pan.is_finite() { h.pan.clamp(-1.0, 1.0) } else { 0.0 };
                        let state = |device: &str, name: String, instead: bool, error: String| {
                            S::HostAudioState(pb::HostAudioState { receiver_id: h.receiver_id, device: device.to_string(), name, instead, error })
                        };
                        match r.host.as_mut() {
                            // (the mix changed: no answer, it's sent as often as the level moves)
                            Some(x) if x.device() == h.device => {
                                *x.tap.mix.lock() = (gain, pan);
                                x.set_page(h.page_audio);
                            }
                            _ if h.device.is_empty() => {
                                r.host = None;
                                ws.send(msg(req, state("", String::new(), false, String::new()))).await?;
                            }
                            _ => {
                                // (the old device's place given up first: its last one out closes it)
                                r.host = None;
                                match app.host_audio.play(&h.device).await {
                                    Ok(src) => {
                                        let o = src.opened().clone();
                                        let route = HostRoute::new(src, gain, pan, &r.sink);
                                        route.set_page(h.page_audio);
                                        r.host = Some(route);
                                        ws.send(msg(req, state(&h.device, o.name, o.instead, String::new()))).await?;
                                    }
                                    Err(e) => ws.send(msg(req, state(&h.device, String::new(), false, e))).await?,
                                }
                            }
                        }
                    }
                    Some(C::FreedvState(_)) if user.is_none() => {}
                    Some(C::FreedvState(f)) if !f.watch => {
                        freedv = None;
                        freedv_w = None;
                    }
                    Some(C::FreedvState(f)) => {
                        let ident = freedv_ident(app, saved_id.as_deref());
                        if freedv.is_none() {
                            let key = crate::notify::Notifier::key(saved_id.as_deref(), user.as_deref().unwrap_or(""));
                            let (page, mut w) = app.freedv.join(&key, ident.clone(), full);
                            w.mark_changed();
                            freedv = Some(page);
                            freedv_w = Some(w);
                        }
                        // (only a signed-in page says the station is on air)
                        let message: String = f.message.chars().filter(|c| !c.is_control()).take(100).collect();
                        let report = crate::report::freedv::Report {
                            shown: full && f.shown && f.freq_hz > 0,
                            freq_hz: f.freq_hz,
                            transmitting: f.transmitting,
                            message,
                            mode: crate::report::freedv::mode(&f.mode),
                            sideband: crate::report::freedv::sideband(&f.sideband),
                        };
                        freedv.as_ref().unwrap().set(ident, report);
                    }
                    Some(C::FreedvHeard(h)) => {
                        let call = h.callsign.trim().to_ascii_uppercase();
                        if full && h.snr.is_finite() && (call.is_empty() || crate::report::freedv::valid_call(&call)) && let Some(p) = freedv.as_ref() {
                            p.heard(&call, h.snr, &h.mode);
                        }
                    }
                    Some(C::TciSet(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to switch TCI")).await?;
                    }
                    Some(C::TciSet(t)) => match cat_link.as_ref().map(|l| l.tci.set(t.on)) {
                        Some(Ok(())) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Some(Err(e)) => ws.send(error(req, pb::ErrorCode::Conflict, e)).await?,
                        None => ws.send(error(req, pb::ErrorCode::NotBound, "take a radio first: each radio has its own TCI")).await?,
                    },
                    Some(C::KissSet(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to switch KISS")).await?;
                    }
                    Some(C::KissSet(k)) => match cat_link.as_ref().map(|l| l.packet.set_kiss(k.on, k.transmit)) {
                        Some(Ok(())) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Some(Err(e)) => ws.send(error(req, pb::ErrorCode::Conflict, e)).await?,
                        None => ws.send(error(req, pb::ErrorCode::NotBound, "take a radio first: each radio has its own KISS port")).await?,
                    },
                    // (a page that may only listen: its decoders are its own, never what programs or the air get)
                    Some(C::PacketModem(_) | C::PacketSend(_) | C::PacketCancel(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to use packet with programs or to transmit it")).await?;
                    }
                    Some(C::PacketModem(m)) => {
                        let Some((l, b)) = cat_link.as_ref().zip(bound.as_ref()) else {
                            if m.on {
                                ws.send(error(req, pb::ErrorCode::NotBound, "take a radio first")).await?;
                            } else {
                                ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                            }
                            continue;
                        };
                        if !m.on {
                            l.packet.modem_off(client, m.receiver_id);
                            ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                            continue;
                        }
                        let air: Arc<dyn crate::packet::Air> = Arc::new(crate::packet::RadioAir { radio: b.engine.clone(), specs: app.links.specs.clone() });
                        let can = !b.receive_only && b.engine.radio.can_transmit();
                        let name = user.clone().unwrap_or_default();
                        match l.packet.modem(client, &m, &name, &air, can, &packet_tx, std::time::Instant::now()) {
                            Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                            Err(e) => ws.send(error(req, pb::ErrorCode::Conflict, e)).await?,
                        }
                    }
                    Some(C::PacketHeard(h)) => {
                        if let Some(l) = cat_link.as_ref() {
                            l.packet.heard(client, &h);
                        }
                    }
                    Some(C::PacketBusy(b)) => {
                        if let Some(l) = cat_link.as_ref() {
                            l.packet.busy(client, b.receiver_id, b.busy, std::time::Instant::now());
                        }
                    }
                    Some(C::PacketSend(s)) => {
                        let r = match cat_link.as_ref() {
                            Some(l) => l.packet.send(client, s, std::time::Instant::now()),
                            None => Err("take a radio first".to_string()),
                        };
                        match r {
                            Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                            Err(e) => ws.send(error(req, pb::ErrorCode::NotFound, e)).await?,
                        }
                    }
                    Some(C::PacketCancel(c)) => {
                        if let Some(l) = cat_link.as_ref() {
                            l.packet.cancel(client, c.receiver_id);
                        }
                        ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                    }
                    Some(C::AccessTokenSet(_)) if !local => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "the remote-access password is set from the server's own machine")).await?;
                    }
                    Some(C::AccessTokenSet(c)) => {
                        let token = Some(c.token.trim().to_string()).filter(|t| !t.is_empty());
                        if let Some(e) = token.as_deref().and_then(crate::access::password_problem) {
                            ws.send(error(req, pb::ErrorCode::InvalidArgument, format!("the password needs {e}"))).await?;
                        } else {
                            match app.access.set_token(token.clone()) {
                                Ok(()) => {
                                    app.station.set_access_token(token.clone());
                                    // (and every page elsewhere, signed in with the old one, signs in again)
                                    app.visitors.sign_out();
                                    tracing::info!("remote access: {}", if token.is_some() { "password set" } else { "no password (remote clients listen only)" });
                                    // (nobody comes in from the internet without one)
                                    if token.is_none() && app.tunnel.is_on() {
                                        tracing::warn!("tunnel: turned off: there's no password any more");
                                        let t = app.tunnel.clone();
                                        let _ = tokio::task::spawn_blocking(move || t.set(false)).await;
                                    }
                                    ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                                }
                                Err(e) => ws.send(error(req, pb::ErrorCode::Conflict, e)).await?,
                            }
                        }
                    }
                    Some(C::RadioAdd(c)) => match c.address.trim().parse::<std::net::Ipv4Addr>() {
                        Ok(addr) => {
                            let st = app.station.clone();
                            match tokio::task::spawn_blocking(move || st.add(addr)).await {
                                Ok(Ok(_)) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                                Ok(Err(e)) => ws.send(error(req, pb::ErrorCode::NotFound, e)).await?,
                                Err(e) => ws.send(error(req, pb::ErrorCode::Internal, e.to_string())).await?,
                            }
                        }
                        Err(_) => ws.send(error(req, pb::ErrorCode::InvalidArgument, format!("{:?}: an IPv4 address, like 192.168.1.67", c.address.trim()))).await?,
                    },
                    Some(C::RadioRemove(c)) => match app.station.remove(c.radio_id) {
                        Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Err(e) => ws.send(error(req, pb::ErrorCode::Conflict, e)).await?,
                    },
                    Some(C::RadioLimitsSet(c)) => {
                        let l = c.limits.unwrap_or_default();
                        // ("" and 0: kept, from a page that doesn't know them)
                        let atu = match l.atu.as_str() {
                            "" => None,
                            k => match engine::atu::AtuKind::parse(k) {
                                Some(k) => Some(k),
                                None => {
                                    ws.send(error(req, pb::ErrorCode::InvalidArgument, format!("antenna tuner {k:?}: none, ioboard or generic"))).await?;
                                    continue;
                                }
                            },
                        };
                        let auto = match l.atu_auto.as_str() {
                            "" => None,
                            k => match engine::atu::AtuAuto::parse(k) {
                                Some(k) => Some(k),
                                None => {
                                    ws.send(error(req, pb::ErrorCode::InvalidArgument, format!("tuning on a band change {k:?}: none, instant or preptt"))).await?;
                                    continue;
                                }
                            },
                        };
                        let amp_tune = match l.amp_tune.as_str() {
                            "" => None,
                            k => match engine::atu::AmpTune::parse(k) {
                                Some(k) => Some(k),
                                None => {
                                    ws.send(error(req, pb::ErrorCode::InvalidArgument, format!("an amplifier while tuning {k:?}: bypass, bypass_level or through"))).await?;
                                    continue;
                                }
                            },
                        };
                        let r = app.station.set_limits(c.radio_id, c.region.min(255) as u8, &c.country, |t| {
                            t.atu = atu.unwrap_or(t.atu);
                            t.atu_auto = auto.unwrap_or(t.atu_auto);
                            t.amp_tune = amp_tune.unwrap_or(t.amp_tune);
                            if l.atu_max_s != 0.0 {
                                t.atu_max_s = l.atu_max_s;
                            }
                            if l.atu_max_swr != 0.0 {
                                t.atu_max_swr = l.atu_max_swr;
                            }
                            (t.max_power_w, t.max_reflected_w, t.swr_backoff, t.swr_trip) = (l.max_power_w, l.max_reflected_w, l.swr_backoff, l.swr_trip);
                            (t.timeout_s, t.tune_timeout_s) = (l.timeout_s, l.tune_timeout_s);
                            t.swr_grace_s = l.swr_grace_s;
                            (t.temp_warn_c, t.temp_backoff_c, t.temp_trip_c, t.temp_resume_c) = (l.temp_warn_c, l.temp_backoff_c, l.temp_trip_c, l.temp_resume_c);
                        });
                        match r {
                            Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                            Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                        }
                    }
                    Some(C::RadioNameSet(c)) => match app.station.set_name(c.radio_id, &c.name) {
                        Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Err(e) => ws.send(error(req, pb::ErrorCode::NotFound, e)).await?,
                    },
                    Some(C::RadioAntennaSet(c)) => match app.station.set_antenna(c.radio_id, &c.antenna) {
                        Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Err(e) => ws.send(error(req, pb::ErrorCode::NotFound, e)).await?,
                    },
                    Some(C::DigiState(s)) => app.reporting.udp.state(client, s),
                    Some(C::DigiCleared(c)) => app.reporting.udp.cleared(client, c.receiver_id),
                    Some(C::DigiSpots(d)) => {
                        // A decoder's cycle: the server reports it for the session's station, as its settings say
                        // (the radio's antenna with it); a page that may only listen reports nothing as the station.
                        // Taken, whatever comes of it: the page may forget it.
                        if full && let Some(id) = saved_id.clone() {
                            let antenna = bound.as_ref().and_then(|b| app.station.radios().into_iter().find(|r| r.id == b.radio)).map(|r| r.antenna).unwrap_or_default();
                            let app = app.clone();
                            tokio::task::spawn_blocking(move || crate::sessions::report_cycle(&app, &id, antenna, d));
                        }
                        ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                    }
                    Some(C::RadioReceiveOnlySet(c)) => match app.station.set_receive_only(c.radio_id, c.on) {
                        Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Err(e) => ws.send(error(req, pb::ErrorCode::NotFound, e)).await?,
                    },
                    Some(C::RadioAmpSet(c)) => match app.station.set_amp(c.radio_id, c.on, c.gain_db, c.rated_w) {
                        Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                    },
                    Some(C::RadioAmpLinkSet(c)) => {
                        let cfg = crate::amp::kind(&c.kind).map(|k| {
                            k.filter(|_| !c.port.trim().is_empty())
                                .map(|kind| engine::amp::Config { kind, port: c.port.clone(), baud: c.baud, follow: c.follow, auto_power: c.auto_power, guard: c.guard })
                        });
                        match cfg.and_then(|cfg| app.station.set_amp_link(c.radio_id, cfg)) {
                            Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                            Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                        }
                    }
                    Some(C::RadioCalibrationSet(c)) => match app.station.set_calibration(c.radio_id, c.freq_ppb, c.level_trim_db) {
                        Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                    },
                    Some(C::RadioScan(_)) => {
                        let st = app.station.clone();
                        tokio::task::spawn_blocking(move || st.scan());
                        ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                    }
                    Some(C::RadioSteal(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to take a radio another session holds")).await?;
                    }
                    Some(m @ (C::RadioTake(_) | C::RadioSteal(_))) => {
                        let (radio_id, steal) = match m {
                            C::RadioTake(t) => (t.radio_id, false),
                            C::RadioSteal(t) => (t.radio_id, true),
                            _ => unreachable!(),
                        };
                        let name = user.clone().unwrap();
                        if bound.as_ref().is_some_and(|b| b.radio == radio_id) {
                            ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                            continue;
                        }
                        // (a switch: the page told its radio has gone first, its receivers and views with it, so it
                        // starts the new one afresh rather than holding receivers the server no longer has)
                        if bound.is_some() {
                            unbind(bound, views, rxs);
                            ws.send(msg(0, unbound(&UnbindReason::Switched, bind_epoch))).await?;
                        }
                        // (none: the views drawing UberSDR receivers go too, as the page makes its views again)
                        unbind(bound, views, rxs);
                        for m in cat_bind(app, client, &name, None, &last_cat, &cat_tx, &mut cat_link, &mut tci_w, &mut info_w, &mut kiss_w) {
                            ws.send(msg(0, m)).await?;
                        }
                        app.ctldevs.page(client, cat_link.as_ref().map(|l| l.mac.as_str()), &name, full, &ctl_tx);
                        let st = app.station.clone();
                        let n = name.clone();
                        let r = tokio::task::spawn_blocking(move || if steal { st.steal(&n, client, radio_id) } else { st.take(&n, client, radio_id) }).await;
                        match r {
                            Ok(Ok(engine)) => {
                                bind_epoch += 1;
                                let b = Bound { radio: radio_id, receive_only: Bound::receive_only(app, radio_id), engine, skim: None, scan: None, spec: None };
                                ws.send(msg(req, S::RadioBound(pb::RadioBound { radio_id, bind_epoch }))).await?;
                                send_radio_state(ws, &b).await?;
                                for m in cat_bind(app, client, &name, Some(&b.engine), &last_cat, &cat_tx, &mut cat_link, &mut tci_w, &mut info_w, &mut kiss_w) {
                                    ws.send(msg(0, m)).await?;
                                }
                                app.ctldevs.page(client, cat_link.as_ref().map(|l| l.mac.as_str()), &name, full, &ctl_tx);
                                *bound = Some(b);
                            }
                            Ok(Err(e)) => {
                                let code = match e {
                                    station::TakeError::NotFound => pb::ErrorCode::NotFound,
                                    station::TakeError::InUseBy(_) | station::TakeError::BusyElsewhere | station::TakeError::Busy => pb::ErrorCode::Conflict,
                                    station::TakeError::Unsuitable(_) => pb::ErrorCode::Unsupported,
                                    _ => pb::ErrorCode::Internal,
                                };
                                ws.send(error(req, code, e.to_string())).await?;
                            }
                            Err(e) => ws.send(error(req, pb::ErrorCode::Internal, e.to_string())).await?,
                        }
                    }
                    Some(C::DiversityAction(a)) => {
                        let act = match pb::DivActionKind::try_from(a.action).unwrap_or(pb::DivActionKind::DivNullNow) {
                            pb::DivActionKind::DivNullNow => engine::DivAction::Null,
                            pb::DivActionKind::DivPeakNow => engine::DivAction::Peak,
                            pb::DivActionKind::DivReset => engine::DivAction::Reset,
                        };
                        match rxs.get(&a.receiver_id).and_then(|r| r.div.as_ref()) {
                            Some(dv) => {
                                dv.link.act(act);
                                ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                            }
                            None => ws.send(error(req, pb::ErrorCode::NotFound, "no diversity receiver with that id")).await?,
                        }
                    }
                    Some(C::DivPairSet(p)) => {
                        let wiring = (!p.wiring.is_empty()).then_some(p.wiring.as_str());
                        match app.station.set_div_pair(p.radio_a, p.radio_b, wiring) {
                            Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                            Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                        }
                    }
                    Some(C::RadioRelease(r)) => {
                        let name = user.clone().unwrap();
                        if app.station.release(&name, r.radio_id) {
                            ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                        } else {
                            ws.send(error(req, pb::ErrorCode::NotBound, "you don't hold that radio")).await?;
                        }
                    }
                    // (the page's own, not a radio's: any time)
                    Some(C::CatState(s)) => {
                        last_cat = Some(s.clone());
                        app.links.update(client, user.as_deref().unwrap_or_default(), s, &cat_tx);
                    }
                    Some(C::CatResult(r)) => app.links.result(client, r.id, r.code, r.why),
                    Some(C::CtlAssign(a)) => match app.ctldevs.assign(client, &a.device, a.on) {
                        Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Err(e) => ws.send(error(req, pb::ErrorCode::PermissionDenied, e)).await?,
                    },
                    Some(C::CtlFocus(_)) => {
                        app.ctldevs.focus(client);
                        app.notifier.focus(client);
                    }
                    Some(C::NotifyPost(n)) => {
                        app.notifier.post_from(client, n);
                    }
                    Some(C::NotifyRead(r)) => app.notifier.read(client, &r.ids, r.all),
                    Some(C::NotifyClear(_)) => app.notifier.clear(client),
                    Some(C::NotifyAct(a)) => match app.notifier.act(client, &a.id, a.action) {
                        Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                        Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                    },
                    Some(C::CtlLeds(l)) => app.ctldevs.leds(client, &l.device, l.bits),
                    Some(C::CtlOut(o)) => app.ctldevs.out(client, &o.device, &o.data),
                    Some(C::CtlKeyer(k)) => app.ctldevs.keyer(client, k),
                    Some(C::Cluster(c)) => {
                        let source = if c.source.is_empty() { "cluster".to_string() } else { c.source.clone() };
                        let closed = |text: &str| msg(0, S::ClusterStatus(pb::ClusterStatus { state: "closed".into(), text: text.into(), source: source.clone() }));
                        if !crate::spots::SOURCES.contains(&source.as_str()) {
                            ws.send(error(req, pb::ErrorCode::InvalidArgument, "no such spot source")).await?;
                        } else if c.host.trim().is_empty() {
                            clusters.remove(&source);
                            ws.send(msg(0, S::ClusterStatus(pb::ClusterStatus { state: "off".into(), text: String::new(), source }))).await?;
                        } else if !full {
                            clusters.remove(&source);
                            // (the server reaches out on the page's word: signed-in operators only)
                            ws.send(closed(if source == "rbn" { "sign in to follow RBN" } else { "sign in to follow a DX cluster" })).await?;
                        } else {
                            match crate::spots::check(&c) {
                                // (the one it had goes after: the same again keeps its connection)
                                Ok(key) => {
                                    let f = app.clusters.join(key, crate::spots::startup_of(&c), spot_tx.clone());
                                    clusters.insert(source, f);
                                }
                                Err(why) => {
                                    ws.send(closed(why)).await?;
                                    clusters.remove(&source);
                                }
                            }
                        }
                    }
                    Some(C::ClusterCommand(c)) => {
                        if !full {
                            ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to send the cluster commands")).await?;
                        } else if let Some(text) = crate::spots::check_command(&c.text) {
                            match clusters.get(if c.source.is_empty() { "cluster" } else { c.source.as_str() }) {
                                Some(f) => {
                                    f.command(text);
                                    ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                                }
                                None => ws.send(error(req, pb::ErrorCode::NotFound, "not following that cluster")).await?,
                            }
                        } else {
                            ws.send(error(req, pb::ErrorCode::InvalidArgument, "a command is one line of printable characters, at most 240")).await?;
                        }
                    }
                    Some(C::UbersdrActive(_)) => ubctl.touch(),
                    Some(C::RxHeard(h)) => {
                        mark_heard(rxs, Some(&h.receiver_ids), |id| cat_link.as_ref().is_some_and(|l| l.hub.wants_audio(client, id)));
                    }
                    Some(C::UbersdrResume(r)) => match rxs.get(&r.receiver_id).and_then(|x| x.remote.as_ref()) {
                        Some(rm) => {
                            ubctl.touch();
                            rm.resume();
                            ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                        }
                        None => ws.send(error(req, pb::ErrorCode::NotFound, "no such UberSDR receiver")).await?,
                    },
                    Some(C::UbersdrSave(_) | C::UbersdrDelete(_) | C::UbersdrProbe(_) | C::UbersdrBrowse(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to use UberSDR receivers")).await?;
                    }
                    Some(C::UbersdrSave(sv)) => {
                        let (app2, tx) = (app.clone(), ub_tx.clone());
                        tokio::task::spawn_blocking(move || {
                            let r = app2.remotes.save(sv.instance.unwrap_or_default(), sv.password, sv.clear_password).map(|(id, note)| S::UbersdrSaved(pb::UbersdrSaved { id, note }));
                            let _ = tx.send((req, r));
                        });
                    }
                    Some(C::UbersdrDelete(d)) => {
                        if app.remotes.delete(d.id) {
                            ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                        } else {
                            ws.send(error(req, pb::ErrorCode::NotFound, "that instance isn't saved")).await?;
                        }
                    }
                    Some(C::UbersdrProbe(p)) => {
                        let tx = ub_tx.clone();
                        tokio::task::spawn_blocking(move || {
                            let r = crate::remotes::Ubersdr::probe(p.address.trim(), p.password.as_deref());
                            let _ = tx.send((req, Ok(S::UbersdrProbed(r))));
                        });
                    }
                    Some(C::UbersdrBrowse(b)) => {
                        ub_browsing = true;
                        app.remotes.browse(b.local, b.public, b.refresh);
                        ub_found.mark_unchanged();
                        ws.send(msg(req, S::UbersdrFound(app.remotes.found()))).await?;
                    }
                    Some(C::KiwiResume(r)) => match rxs.get(&r.receiver_id).and_then(|x| x.kiwi.as_ref()) {
                        Some(k) => {
                            k.resume();
                            ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                        }
                        None => ws.send(error(req, pb::ErrorCode::NotFound, "no such KiwiSDR (Offload) receiver")).await?,
                    },
                    Some(C::KiwiDemodSet(d)) => {
                        let Some(r) = rxs.get_mut(&d.receiver_id).filter(|x| x.kiwi.is_some()) else {
                            ws.send(error(req, pb::ErrorCode::NotFound, "no such KiwiSDR (Offload) receiver")).await?;
                            continue;
                        };
                        let demod = kiwi_demod(d.demod);
                        if r.kiwi.as_ref().unwrap().demod() != demod {
                            // (the other way, tuned as it was: the old one goes first, so its slice or listener is free)
                            let mut params = r.params.clone();
                            let Ok(mut spec) = normalise(&mut params) else { continue };
                            subscribe_spec(&mut spec, &r.sub, &params);
                            let target = r.kiwi.take().unwrap().target.clone();
                            tracing::info!("receiver {}: KiwiSDR (Offload) demodulated by {:?}", d.receiver_id, demod);
                            r.kiwi = Some(engine::kiwi::KiwiRx::start(&app.kiwi_boxes, target, spec, params.keep_during_tx.unwrap_or(false), r.sink.clone(), ubctl.clone(), demod));
                            r.revision += 1;
                            let drew: Vec<u32> = views.iter().filter(|(_, v)| v.remote == d.receiver_id).map(|(k, _)| *k).collect();
                            for k in drew {
                                route_view(k, views, bound.as_ref(), rxs);
                            }
                        }
                        let r = &rxs[&d.receiver_id];
                        ws.send(msg(req, receiver_state(d.receiver_id, r, req))).await?;
                    }
                    Some(C::KiwiSave(_) | C::KiwiDelete(_) | C::KiwiProbe(_) | C::KiwiBrowse(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to use KiwiSDR (Offload) receivers")).await?;
                    }
                    Some(C::KiwiSave(sv)) => {
                        let (app2, tx) = (app.clone(), ub_tx.clone());
                        tokio::task::spawn_blocking(move || {
                            let r = app2.kiwis.save(sv.r#box.unwrap_or_default()).map(|(id, note)| S::KiwiSaved(pb::KiwiSaved { id, note }));
                            let _ = tx.send((req, r));
                        });
                    }
                    Some(C::KiwiDelete(d)) => {
                        if app.kiwis.delete(d.id) {
                            ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                        } else {
                            ws.send(error(req, pb::ErrorCode::NotFound, "that KiwiSDR (Offload) isn't saved")).await?;
                        }
                    }
                    Some(C::KiwiProbe(p)) => {
                        let (app2, tx) = (app.clone(), ub_tx.clone());
                        tokio::task::spawn_blocking(move || {
                            let r = app2.kiwis.probe_here(p.address.trim());
                            let _ = tx.send((req, Ok(S::KiwiProbed(r))));
                        });
                    }
                    Some(C::KiwiBrowse(b)) => {
                        kiwi_browsing = true;
                        app.kiwis.browse(b.refresh);
                        kiwi_found.mark_unchanged();
                        ws.send(msg(req, S::KiwiFound(app.kiwis.found()))).await?;
                    }
                    Some(C::ReceiverCreate(c)) if c.usb.is_some() => {
                        if !full {
                            ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to use this server's USB SDRs")).await?;
                            continue;
                        }
                        if rxs.len() >= 16 {
                            ws.send(error(req, pb::ErrorCode::LimitExceeded, "16 receivers at most")).await?;
                            continue;
                        }
                        let target = match app.usb_sdrs.target(c.usb.as_ref().unwrap().key.trim()) {
                            Ok(t) => t,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::NotFound, e)).await?; continue; }
                        };
                        let mut params = pb::ReceiverParams::default();
                        merge_rx(&mut params, c.params.unwrap_or_default());
                        let mut spec = match normalise(&mut params) {
                            Ok(s) => s,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?; continue; }
                        };
                        let sub = c.audio.unwrap_or_default();
                        subscribe_spec(&mut spec, &sub, &params);
                        let id = loop {
                            let id = match bound.as_ref() {
                                Some(b) => b.engine.new_id(&NEXT_RX),
                                None => NEXT_RX.fetch_add(1, Ordering::Relaxed) % 0xffff + 1,
                            };
                            if !rxs.contains_key(&id) { break id; }
                        };
                        let codec = codec_for(&sub, &spec, &params);
                        let mut stream = audio::Stream::new(id as u16, codec, sub.opus_bps);
                        stream.set(codec, sub.opus_bps, audio_width(&spec));
                        let rate = engine::receivers::effective_rate(&spec);
                        let channels = spec.channels() as u32;
                        let sink = AudioSink::new(notify.clone());
                        tracing::info!("receiver {id}: USB SDR {}", target.key);
                        let mut div = None;
                        usb_div_update(app, &target.key, &mut div, &params, &mut spec, &ubctl);
                        let usb = engine::usbsdr::UsbRx::start(&app.usb_sdrs.devices, target, spec, params.keep_during_tx.unwrap_or(false), sink.clone(), ubctl.clone());
                        let r = Rx { host: None, params, sub, client_ref: c.client_ref, sink, stream, revision: 1, signal_db: f32::NAN, nr_load: f32::NAN, snr_db: f32::NAN, open: true, carrier_hz: f32::NAN, carrier_db: f32::NAN, rate, adaptive: None, remote: None, kiwi: None, usb: Some(usb), radio_rx: None, heard: true, othr: None, div };
                        ws.send(msg(req, receiver_state(id, &r, req))).await?;
                        ws.send(msg(req, stream_state(id, &r, channels))).await?;
                        rxs.insert(id, r);
                    }
                    Some(C::UsbList(_) | C::UsbSave(_) | C::UsbForget(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to use this server's USB SDRs")).await?;
                    }
                    Some(C::UsbList(l)) => {
                        let (app2, tx) = (app.clone(), ub_tx.clone());
                        tokio::task::spawn_blocking(move || {
                            let _ = tx.send((req, Ok(S::UsbDevices(app2.usb_sdrs.list(l.check)))));
                        });
                    }
                    Some(C::UsbSave(sv)) => {
                        let (app2, tx) = (app.clone(), ub_tx.clone());
                        tokio::task::spawn_blocking(move || {
                            let r = app2.usb_sdrs.save(sv).map(|()| S::Ack(pb::Ack {}));
                            let _ = tx.send((req, r));
                        });
                    }
                    Some(C::UsbForget(f)) => {
                        if app.usb_sdrs.forget(f.key.trim()) {
                            ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                        } else {
                            ws.send(error(req, pb::ErrorCode::NotFound, "that SDR isn't saved")).await?;
                        }
                    }
                    Some(C::ReceiverCreate(c)) if c.kiwi.is_some() => {
                        if !full {
                            ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to use KiwiSDR (Offload) receivers")).await?;
                            continue;
                        }
                        if rxs.len() >= 16 {
                            ws.send(error(req, pb::ErrorCode::LimitExceeded, "16 receivers at most")).await?;
                            continue;
                        }
                        let target = match kiwi_target(app, c.kiwi.as_ref().unwrap()) {
                            Ok(t) => t,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::NotFound, e)).await?; continue; }
                        };
                        let mut params = pb::ReceiverParams::default();
                        merge_rx(&mut params, c.params.unwrap_or_default());
                        let mut spec = match normalise(&mut params) {
                            Ok(s) => s,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?; continue; }
                        };
                        let sub = c.audio.unwrap_or_default();
                        subscribe_spec(&mut spec, &sub, &params);
                        let id = loop {
                            let id = match bound.as_ref() {
                                Some(b) => b.engine.new_id(&NEXT_RX),
                                None => NEXT_RX.fetch_add(1, Ordering::Relaxed) % 0xffff + 1,
                            };
                            if !rxs.contains_key(&id) { break id; }
                        };
                        let codec = codec_for(&sub, &spec, &params);
                        let mut stream = audio::Stream::new(id as u16, codec, sub.opus_bps);
                        stream.set(codec, sub.opus_bps, audio_width(&spec));
                        let rate = engine::receivers::effective_rate(&spec);
                        let channels = spec.channels() as u32;
                        let sink = AudioSink::new(notify.clone());
                        tracing::info!("receiver {id}: KiwiSDR (Offload) at {}", target.key());
                        let demod = kiwi_demod(c.kiwi.as_ref().unwrap().demod);
                        let kiwi = engine::kiwi::KiwiRx::start(&app.kiwi_boxes, target, spec, params.keep_during_tx.unwrap_or(false), sink.clone(), ubctl.clone(), demod);
                        let r = Rx { host: None, params, sub, client_ref: c.client_ref, sink, stream, revision: 1, signal_db: f32::NAN, nr_load: f32::NAN, snr_db: f32::NAN, open: true, carrier_hz: f32::NAN, carrier_db: f32::NAN, rate, adaptive: None, remote: None, kiwi: Some(kiwi), usb: None, radio_rx: None, heard: true, othr: None, div: None };
                        ws.send(msg(req, receiver_state(id, &r, req))).await?;
                        ws.send(msg(req, stream_state(id, &r, channels))).await?;
                        rxs.insert(id, r);
                    }
                    Some(C::ReceiverCreate(c)) if c.ubersdr.is_some() => {
                        if !full {
                            ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to use UberSDR receivers")).await?;
                            continue;
                        }
                        if rxs.len() >= 16 {
                            ws.send(error(req, pb::ErrorCode::LimitExceeded, "16 receivers at most")).await?;
                            continue;
                        }
                        let target = match remote_target(app, c.ubersdr.as_ref().unwrap()) {
                            Ok(t) => t,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::NotFound, e)).await?; continue; }
                        };
                        let mut params = pb::ReceiverParams::default();
                        merge_rx(&mut params, c.params.unwrap_or_default());
                        let mut spec = match normalise(&mut params) {
                            Ok(s) => s,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?; continue; }
                        };
                        let sub = c.audio.unwrap_or_default();
                        subscribe_spec(&mut spec, &sub, &params);
                        let id = loop {
                            let id = match bound.as_ref() {
                                Some(b) => b.engine.new_id(&NEXT_RX),
                                None => NEXT_RX.fetch_add(1, Ordering::Relaxed) % 0xffff + 1,
                            };
                            if !rxs.contains_key(&id) { break id; }
                        };
                        let codec = codec_for(&sub, &spec, &params);
                        let mut stream = audio::Stream::new(id as u16, codec, sub.opus_bps);
                        stream.set(codec, sub.opus_bps, audio_width(&spec));
                        let rate = remote_rate(&spec);
                        let channels = spec.channels() as u32;
                        let sink = AudioSink::new(notify.clone());
                        tracing::info!("receiver {id}: UberSDR at {}", target.url);
                        let remote = engine::remote::UbersdrRx::start(target, spec, remote_settings(&params), sink.clone(), ubctl.clone());
                        let r = Rx { host: None, params, sub, client_ref: c.client_ref, sink, stream, revision: 1, signal_db: f32::NAN, nr_load: f32::NAN, snr_db: f32::NAN, open: true, carrier_hz: f32::NAN, carrier_db: f32::NAN, rate, adaptive: None, remote: Some(remote), kiwi: None, usb: None, radio_rx: None, heard: true, othr: None, div: None };
                        ws.send(msg(req, receiver_state(id, &r, req))).await?;
                        ws.send(msg(req, stream_state(id, &r, channels))).await?;
                        rxs.insert(id, r);
                    }
                    Some(C::ReceiverUpdate(u)) if rxs.get(&u.receiver_id).is_some_and(Rx::off_radio) => {
                        let r = rxs.get_mut(&u.receiver_id).unwrap();
                        ubctl.touch();
                        let mut params = r.params.clone();
                        merge_rx(&mut params, u.params.unwrap_or_default());
                        let mut spec = match normalise(&mut params) {
                            Ok(s) => s,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?; continue; }
                        };
                        subscribe_spec(&mut spec, &r.sub, &params);
                        if let Some(key) = r.usb.as_ref().map(|u| u.target.key.clone()) {
                            usb_div_update(app, &key, &mut r.div, &params, &mut spec, &ubctl);
                        }
                        let was = r.stream.codec;
                        let codec = codec_for(&r.sub, &spec, &params);
                        r.stream.set(codec, r.sub.opus_bps, audio_width(&spec));
                        let rate = r.source_rate(&spec);
                        let channels = spec.channels() as u32;
                        r.source_set(spec, &params);
                        r.params = params;
                        r.revision += 1;
                        ws.send(msg(req, receiver_state(u.receiver_id, r, req))).await?;
                        if rate != r.rate || codec != was {
                            r.rate = rate;
                            ws.send(msg(0, stream_state(u.receiver_id, r, channels))).await?;
                        }
                    }
                    Some(C::AudioSubscribe(a)) if rxs.get(&a.receiver_id).is_some_and(Rx::off_radio) => {
                        let r = rxs.get_mut(&a.receiver_id).unwrap();
                        let mut params = r.params.clone();
                        let Ok(mut spec) = normalise(&mut params) else { continue };
                        subscribe_spec(&mut spec, &a, &params);
                        if let (Some(dv), Some(d), true) = (r.div.as_mut().filter(|dv| dv.usb_partner.is_some()), params.diversity.as_ref(), r.usb.is_some()) {
                            crate::diversity::apply(&mut spec, d, dv);
                        }
                        let codec = codec_for(&a, &spec, &params);
                        r.stream.set(codec, a.opus_bps, audio_width(&spec));
                        r.rate = r.source_rate(&spec);
                        let channels = spec.channels() as u32;
                        r.sub = a.clone();
                        r.source_set(spec, &params);
                        ws.send(msg(req, stream_state(a.receiver_id, r, channels))).await?;
                    }
                    Some(C::ReceiverDelete(d)) if rxs.get(&d.receiver_id).is_some_and(Rx::off_radio) => {
                        rxs.remove(&d.receiver_id);
                        let drew: Vec<u32> = views.iter().filter(|(_, v)| v.remote == d.receiver_id).map(|(k, _)| *k).collect();
                        for k in drew {
                            route_view(k, views, bound.as_ref(), rxs);
                        }
                        ws.send(msg(req, S::ReceiverRemoved(pb::ReceiverRemoved { receiver_id: d.receiver_id }))).await?;
                    }
                    Some(C::ViewCreate(c)) => {
                        // (ten panes, the overview, the RX filters panel's, and some room)
                        if views.len() >= 16 {
                            ws.send(error(req, pb::ErrorCode::LimitExceeded, "too many views")).await?;
                            continue;
                        }
                        let mut params = pb::ViewParams::default();
                        merge(&mut params, c.params.unwrap_or_default());
                        if bound.is_none() && !rxs.get(&view_source(&params)).is_some_and(Rx::off_radio) {
                            ws.send(error(req, pb::ErrorCode::NotBound, "take a radio first")).await?;
                            continue;
                        }
                        let id = loop {
                            let id = match bound.as_ref() {
                                Some(b) => b.engine.new_id(&NEXT_VIEW),
                                None => NEXT_VIEW.fetch_add(1, Ordering::Relaxed) % 0xffff + 1,
                            };
                            if !views.contains_key(&id) { break id; }
                        };
                        let sink = ViewSink::new(notify.clone());
                        let v = View { params, client_ref: c.client_ref, sink, enc: Encoder::new(), revision: 1, remote: 0 };
                        ws.send(msg(req, view_state(id, &v))).await?;
                        views.insert(id, v);
                        route_view(id, views, bound.as_ref(), &rxs);
                    }
                    Some(C::ViewUpdate(u)) => {
                        let Some(v) = views.get_mut(&u.view_id) else {
                            ws.send(error(req, pb::ErrorCode::NotFound, "no such view")).await?;
                            continue;
                        };
                        let old_thr = v.params.threshold_cdb;
                        let old_src = view_source(&v.params);
                        merge(&mut v.params, u.params.unwrap_or_default());
                        if v.params.threshold_cdb != old_thr { v.enc.force_full(); }
                        if view_source(&v.params) != old_src {
                            // (another source: its first line whole)
                            v.enc.force_full();
                        }
                        v.revision += 1;
                        route_view(u.view_id, views, bound.as_ref(), &rxs);
                        ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                    }
                    Some(C::ViewDelete(d)) => {
                        if let Some(v) = views.remove(&d.view_id) {
                            match rxs.get(&v.remote).filter(|r| r.elsewhere()) {
                                Some(r) => source_view(r, d.view_id, None),
                                None => if let Some(b) = bound.as_ref() { b.engine.delete_view(d.view_id) },
                            }
                            ws.send(msg(req, S::ViewRemoved(pb::ViewRemoved { view_id: d.view_id }))).await?;
                        }
                    }
                    Some(C::KeyframeRequest(k)) if bound.is_none() => {
                        if let Some(v) = views.get_mut(&k.view_id) { v.enc.force_full(); }
                    }
                    ref other if bound.is_none() => {
                        tracing::debug!("before a radio was taken: {:?}", other.as_ref().map(|m| format!("{m:?}").chars().take(60).collect::<String>()));
                        ws.send(error(req, pb::ErrorCode::NotBound, "take a radio first")).await?;
                    }
                    Some(C::ScanSet(s)) => {
                        let b = bound.as_mut().unwrap();
                        let bands = crate::sigscan::bands(&s.bands);
                        match (s.on, b.scan.take()) {
                            (true, Some((sink, _))) => {
                                // (other bands: the report as they have it, at once)
                                *sink.bands.lock() = bands;
                                b.scan = Some((sink, u64::MAX));
                            }
                            (true, None) => {
                                let sink = engine::ScanSink::new(notify.clone());
                                *sink.bands.lock() = bands;
                                b.engine.scan_add(sink.clone());
                                b.scan = Some((sink, 0));
                            }
                            (false, Some((sink, _))) => b.engine.scan_remove(sink),
                            (false, None) => {}
                        }
                        ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                    }
                    Some(C::SpectrogramGet(g)) => {
                        let ring = bound.as_ref().unwrap().engine.spectrogram.clone();
                        let Some(ring) = ring else {
                            ws.send(msg(req, S::SpectrogramState(crate::spectrogram::state(None)))).await?;
                            continue;
                        };
                        // (an hour of the full band is tens of milliseconds on a small computer: not on this task)
                        let seq = g.seq;
                        let made = tokio::task::spawn_blocking(move || {
                            let q = crate::spectrogram::query_of(&g, ring.held());
                            crate::spectrogram::to_pb(seq, false, &ring, q.stat, &ring.query(&q))
                        })
                        .await;
                        match made {
                            Ok(p) => ws.send(msg(req, S::SpectrogramImage(p))).await?,
                            Err(e) => ws.send(error(req, pb::ErrorCode::Internal, format!("spectrogram: {e}"))).await?,
                        }
                    }
                    Some(C::SpectrogramLive(l)) => {
                        let b = bound.as_mut().unwrap();
                        if let (Some((_, n)), Some(ring)) = (b.spec.take(), b.engine.spectrogram.as_ref()) {
                            ring.unsubscribe(&n);
                        }
                        let Some(ring) = b.engine.spectrogram.clone().filter(|_| l.on) else {
                            let st = crate::spectrogram::state(b.engine.spectrogram.as_deref());
                            ws.send(msg(req, S::SpectrogramState(st))).await?;
                            continue;
                        };
                        ring.subscribe(&notify);
                        let mut live = crate::spectrogram::Live::new(&l, &ring);
                        ws.send(msg(req, S::SpectrogramState(crate::spectrogram::state(Some(&ring))))).await?;
                        // (a page catching up: what it missed, at once)
                        if let Some(m) = live.due(&ring) {
                            ws.send(msg(0, m)).await?;
                        }
                        b.spec = Some((live, notify.clone()));
                    }
                    Some(C::SpectrogramClear(_)) if !full => {
                        ws.send(error(req, pb::ErrorCode::PermissionDenied, "only an operator can clear the spectrogram")).await?;
                    }
                    Some(C::SpectrogramClear(_)) => {
                        let b = bound.as_ref().unwrap();
                        if let Some(ring) = b.engine.spectrogram.as_ref() {
                            tracing::info!("spectrogram of radio {}: cleared by page {client}", b.radio);
                            ring.clear(now_utc_s());
                        }
                        ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                    }
                    Some(C::SkimSet(s)) => {
                        let b = bound.as_mut().unwrap();
                        tracing::info!(
                            "skimmer: page {client} ({}) asks for {}{}",
                            PAGES.lock().get(&client).map_or("", |t| t.as_str()),
                            if s.bands.is_empty() { "it off".to_string() } else { format!("{} bands", s.bands.len()) },
                            if s.take { ", taking it" } else { "" }
                        );
                        if s.bands.is_empty() {
                            // (off with `take`: the radio's, whichever page runs it; else only this page's)
                            let mine = b.skim.take().map(|s| s.sink);
                            if s.take {
                                b.engine.stop_skim_any(mine);
                            } else if let Some(sink) = mine {
                                b.engine.stop_skim(sink);
                            }
                            ws.send(msg(req, S::SkimState(pb::SkimState::default()))).await?;
                            continue;
                        }
                        let take = s.take;
                        match skim_spec(s, full) {
                            Ok(spec) => {
                                // (one another page took over from is done with: asked for again, it's a new one)
                                if b.skim.as_ref().is_none_or(|s| s.sink.replaced.load(Ordering::Acquire)) {
                                    b.skim = Some(Skim { sink: engine::SkimSink::new(notify.clone()), seq: BTreeMap::new() });
                                }
                                let sink = b.skim.as_ref().unwrap().sink.clone();
                                // (its state follows, from the engine, whether or not it's what it was)
                                sink.info.lock().clear();
                                match b.engine.set_skim(spec, sink, take) {
                                    Ok(()) => ws.send(msg(req, S::Ack(pb::Ack {}))).await?,
                                    Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                                }
                            }
                            Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                        }
                    }
                    Some(C::ReceiverCreate(c)) if c.radio.is_some() => {
                        if !full {
                            ws.send(error(req, pb::ErrorCode::PermissionDenied, "sign in to use another radio as a receiver")).await?;
                            continue;
                        }
                        if rxs.len() >= 16 {
                            ws.send(error(req, pb::ErrorCode::LimitExceeded, "16 receivers at most")).await?;
                            continue;
                        }
                        let b = bound.as_ref().unwrap();
                        let radio = c.radio.as_ref().unwrap().radio_id;
                        if radio == b.radio {
                            ws.send(error(req, pb::ErrorCode::InvalidArgument, "that's this session's radio: add a receiver on it")).await?;
                            continue;
                        }
                        if !app.station.radios().iter().any(|r| r.id == radio) {
                            ws.send(error(req, pb::ErrorCode::NotFound, "no such radio")).await?;
                            continue;
                        }
                        let mut params = pb::ReceiverParams::default();
                        merge_rx(&mut params, c.params.unwrap_or_default());
                        let mut spec = match normalise(&mut params) {
                            Ok(s) => s,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?; continue; }
                        };
                        let sub = c.audio.unwrap_or_default();
                        subscribe_spec(&mut spec, &sub, &params);
                        let u = user.as_deref().unwrap_or_default().to_string();
                        let mut div = None;
                        div_update(app, &u, b, radio, &mut div, &params, &mut spec);
                        let id = loop {
                            let id = b.engine.new_id(&NEXT_RX);
                            if !rxs.contains_key(&id) { break id; }
                        };
                        let codec = codec_for(&sub, &spec, &params);
                        let mut stream = audio::Stream::new(id as u16, codec, sub.opus_bps);
                        stream.set(codec, sub.opus_bps, audio_width(&spec));
                        let rate = engine::receivers::effective_rate(&spec);
                        let channels = spec.channels() as u32;
                        let sink = AudioSink::new(notify.clone());
                        tracing::info!("receiver {id}: on radio {radio}, beside radio {}", b.radio);
                        let keep = params.keep_during_tx.unwrap_or(false);
                        let h = crate::radiorx::RadioRx::start(&app.station, &u, client, b.radio, radio, spec, sink.clone(), keep);
                        let r = Rx { host: None, params, sub, client_ref: c.client_ref, sink, stream, revision: 1, signal_db: f32::NAN, nr_load: f32::NAN, snr_db: f32::NAN, open: true, carrier_hz: f32::NAN, carrier_db: f32::NAN, rate, adaptive: None, remote: None, kiwi: None, usb: None, radio_rx: Some(h), heard: true, othr: None, div };
                        ws.send(msg(req, receiver_state(id, &r, req))).await?;
                        ws.send(msg(req, stream_state(id, &r, channels))).await?;
                        rxs.insert(id, r);
                    }
                    Some(C::ReceiverCreate(c)) => {
                        let engine = bound.as_ref().unwrap().engine.clone();
                        if rxs.len() >= 16 {
                            ws.send(error(req, pb::ErrorCode::LimitExceeded, "16 receivers at most")).await?;
                            continue;
                        }
                        let mut params = pb::ReceiverParams::default();
                        merge_rx(&mut params, c.params.unwrap_or_default());
                        let mut spec = match normalise(&mut params) {
                            Ok(s) => s,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?; continue; }
                        };
                        let sub = c.audio.unwrap_or_default();
                        subscribe_spec(&mut spec, &sub, &params);
                        let mut div = None;
                        let own = bound.as_ref().unwrap().radio;
                        div_update(app, user.as_deref().unwrap_or_default(), bound.as_ref().unwrap(), own, &mut div, &params, &mut spec);
                        let id = loop {
                            let id = bound.as_ref().unwrap().engine.new_id(&NEXT_RX);
                            if !rxs.contains_key(&id) { break id; }
                        };
                        let codec = codec_for(&sub, &spec, &params);
                        let mut stream = audio::Stream::new(id as u16, codec, sub.opus_bps);
                        stream.set(codec, sub.opus_bps, audio_width(&spec));
                        let rate = engine::receivers::effective_rate(&spec);
                        let sink = AudioSink::new(notify.clone());
                        let channels = spec.channels() as u32;
                        engine.set_receiver(id, spec, sink.clone());
                        let r = Rx { host: None, params, sub, client_ref: c.client_ref, sink, stream, revision: 1, signal_db: f32::NAN, nr_load: f32::NAN, snr_db: f32::NAN, open: true, carrier_hz: f32::NAN, carrier_db: f32::NAN, rate, adaptive: None, remote: None, kiwi: None, usb: None, radio_rx: None, heard: true, othr: None, div };
                        ws.send(msg(req, receiver_state(id, &r, req))).await?;
                        ws.send(msg(req, stream_state(id, &r, channels))).await?;
                        rxs.insert(id, r);
                    }
                    Some(C::ReceiverUpdate(u)) => {
                        let engine = bound.as_ref().unwrap().engine.clone();
                        let Some(r) = rxs.get_mut(&u.receiver_id) else {
                            ws.send(error(req, pb::ErrorCode::NotFound, "no such receiver")).await?;
                            continue;
                        };
                        let mut params = r.params.clone();
                        merge_rx(&mut params, u.params.unwrap_or_default());
                        let mut spec = match normalise(&mut params) {
                            Ok(s) => s,
                            Err(e) => { ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?; continue; }
                        };
                        subscribe_spec(&mut spec, &r.sub, &params);
                        let on = r.on_radio(bound.as_ref().unwrap().radio);
                        div_update(app, user.as_deref().unwrap_or_default(), bound.as_ref().unwrap(), on, &mut r.div, &params, &mut spec);
                        let div_off = r.div.is_none();
                        // (a mode to or from I/Q can change the codec)
                        let was = r.stream.codec;
                        let codec = codec_for(&r.sub, &spec, &params);
                        r.stream.set(codec, r.sub.opus_bps, audio_width(&spec));
                        let rate = engine::receivers::effective_rate(&spec);
                        let channels = spec.channels() as u32;
                        match r.radio_rx.as_mut() {
                            Some(h) => h.set(spec, params.keep_during_tx.unwrap_or(false)),
                            None => engine.set_receiver(u.receiver_id, spec, r.sink.clone()),
                        }
                        r.params = params;
                        r.revision += 1;
                        ws.send(msg(req, receiver_state(u.receiver_id, r, req))).await?;
                        if rate != r.rate || codec != was {
                            r.rate = rate;
                            ws.send(msg(0, stream_state(u.receiver_id, r, channels))).await?;
                        }
                        if div_off {
                            release_unused_partners(app, user.as_deref().unwrap_or_default(), bound.as_ref().unwrap().radio, rxs.values());
                        }
                    }
                    Some(C::AudioSubscribe(a)) => {
                        let engine = bound.as_ref().unwrap().engine.clone();
                        let Some(r) = rxs.get_mut(&a.receiver_id) else {
                            ws.send(error(req, pb::ErrorCode::NotFound, "no such receiver")).await?;
                            continue;
                        };
                        let mut params = r.params.clone();
                        let Ok(mut spec) = normalise(&mut params) else { continue };
                        subscribe_spec(&mut spec, &a, &params);
                        if let (Some(dv), Some(d)) = (r.div.as_mut(), params.diversity.as_ref()) {
                            crate::diversity::apply(&mut spec, d, dv);
                        }
                        let codec = codec_for(&a, &spec, &params);
                        r.stream.set(codec, a.opus_bps, audio_width(&spec));
                        r.rate = engine::receivers::effective_rate(&spec);
                        let channels = spec.channels() as u32;
                        r.sub = a.clone();
                        match r.radio_rx.as_mut() {
                            Some(h) => h.set(spec, params.keep_during_tx.unwrap_or(false)),
                            None => engine.set_receiver(a.receiver_id, spec, r.sink.clone()),
                        }
                        ws.send(msg(req, stream_state(a.receiver_id, r, channels))).await?;
                    }
                    Some(C::ReceiverDelete(d)) => {
                        let engine = bound.as_ref().unwrap().engine.clone();
                        if let Some(mut r) = rxs.remove(&d.receiver_id) {
                            // (on another HL2: let go as it drops)
                            if r.radio_rx.is_none() {
                                engine.delete_receiver(d.receiver_id);
                            }
                            if let Some(dv) = r.div.as_mut() {
                                dv.drop_tap();
                                release_unused_partners(app, user.as_deref().unwrap_or_default(), bound.as_ref().unwrap().radio, rxs.values());
                            }
                            let drawn = r.radio_rx.is_some();
                            drop(r);
                            if drawn {
                                let drew: Vec<u32> = views.iter().filter(|(_, v)| v.remote == d.receiver_id).map(|(k, _)| *k).collect();
                                for k in drew {
                                    route_view(k, views, bound.as_ref(), &rxs);
                                }
                            }
                            ws.send(msg(req, S::ReceiverRemoved(pb::ReceiverRemoved { receiver_id: d.receiver_id }))).await?;
                        }
                    }
                    Some(C::KeyframeRequest(k)) => {
                        if let Some(v) = views.get_mut(&k.view_id) { v.enc.force_full(); }
                    }
                    Some(C::RxFilterSet(f)) => {
                        let b = bound.as_ref().unwrap();
                        let r = match rx_filter_from(&f.rx_filter, f.hpf, f.lpf) {
                            Err(e) => Err(e),
                            Ok((mode, hpf, lpf)) => app.station.set_rx_filter(b.radio, mode, hpf, lpf),
                        };
                        match r {
                            Ok(()) => {
                                ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                                // (its effect at once: the pins are written within the engine's next 66 ms)
                                tokio::time::sleep(Duration::from_millis(120)).await;
                                let b = bound.as_ref().unwrap();
                                ws.send(msg(0, radio_status(b.radio, &b.engine, b.receive_only))).await?;
                            }
                            Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                        }
                    }
                    Some(C::RxGainSet(g)) => {
                        // (this session's own radio, or one it holds beside it: a receiver's or diversity's)
                        let own = bound.as_ref().unwrap().radio;
                        let target = if g.radio_id == 0 || g.radio_id == own {
                            Some((own, String::new(), bound.as_ref().unwrap().engine.clone(), true))
                        } else {
                            held_radios(own, rxs).into_iter().find(|x| x.0 == g.radio_id).map(|(id, n, e)| (id, n, e, false))
                        };
                        let Some((radio, name, engine, is_own)) = target else {
                            ws.send(error(req, pb::ErrorCode::NotFound, "this session doesn't hold that radio")).await?;
                            continue;
                        };
                        let agc = g.mode == pb::GainMode::Agc as i32;
                        let db = g.gain_db.filter(|d| d.is_finite()).map(|d| d.round() as i32);
                        if db.is_some_and(|d| !(-12..=48).contains(&d)) {
                            ws.send(error(req, pb::ErrorCode::OutOfRange, "gain is -12..48 dB")).await?;
                            continue;
                        }
                        engine.set_gain(agc, if agc { None } else { db });
                        // (kept with the radio: given to its engine whenever it starts again)
                        let kept_db = db.unwrap_or(engine.status().lna_db.round() as i32);
                        app.station.remember_rx_gain(radio, agc, kept_db);
                        tracing::info!("RF gain on radio {radio}{}: {}", if name.is_empty() { String::new() } else { format!(" ({name})") }, if agc { "AGC".to_string() } else { format!("{kept_db} dB") });
                        ws.send(msg(req, S::Ack(pb::Ack {}))).await?;
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        ws.send(msg(0, rx_gain(&engine, radio, &name, is_own))).await?;
                    }
                    _ => {}
                }
            }
            r = log_version.changed() => {
                if r.is_ok() {
                    let version = *log_version.borrow_and_update();
                    ws.send(msg(0, S::LogVersion(pb::LogVersion { version, cty: app.country.used().version }))).await?;
                }
            }
            r = marks_version.changed() => {
                if r.is_ok() {
                    let version = *marks_version.borrow_and_update();
                    ws.send(msg(0, S::BookmarksVersion(pb::BookmarksVersion { version }))).await?;
                }
            }
            _ = hpsdr_radio.changed() => {
                ws.send(msg(0, S::HpsdrStatus(app.hpsdr.status(cat_link.as_ref().map(|l| l.mac.as_str()))))).await?;
            }
            _ = hpsdr_live.changed() => {
                // (only the served radio's sessions are told what happens on it)
                let served = hpsdr_radio.borrow().as_ref().map(|s| s.mac.clone());
                if served.is_some() && served.as_deref() == cat_link.as_ref().map(|l| l.mac.as_str()) {
                    ws.send(msg(0, S::HpsdrStatus(app.hpsdr.status(cat_link.as_ref().map(|l| l.mac.as_str()))))).await?;
                }
            }
            r = async { freedv_w.as_mut().unwrap().changed().await }, if freedv_w.is_some() => {
                if r.is_ok() {
                    let snap = freedv_w.as_mut().unwrap().borrow_and_update().clone();
                    ws.send(msg(0, S::FreedvStations(freedv_stations(&snap)))).await?;
                } else {
                    freedv_w = None;
                }
            }
            r = async { tci_w.as_mut().unwrap().changed().await }, if tci_w.is_some() => {
                if r.is_ok() {
                    let st = tci_w.as_mut().unwrap().borrow_and_update().clone();
                    ws.send(msg(0, S::TciStatus(st))).await?;
                } else {
                    tci_w = None;
                }
            }
            r = async { kiss_w.as_mut().unwrap().changed().await }, if kiss_w.is_some() => {
                if r.is_ok() {
                    let mut st = kiss_w.as_mut().unwrap().borrow_and_update().clone();
                    if let Some(l) = &cat_link {
                        st = l.packet.status(client, st);
                    }
                    ws.send(msg(0, S::KissStatus(st))).await?;
                } else {
                    kiss_w = None;
                }
            }
            Some(p) = packet_rx.recv() => {
                ws.send(msg(0, S::PacketTx(p))).await?;
            }
            r = async { info_w.as_mut().unwrap().changed().await }, if info_w.is_some() => {
                match (r, cat_link.as_ref()) {
                    (Ok(()), Some(l)) => {
                        let i = *info_w.as_mut().unwrap().borrow_and_update();
                        ws.send(msg(0, S::CatStatus(crate::links::Links::status(l, i, client)))).await?;
                    }
                    _ => info_w = None,
                }
            }
            Some(c) = cat_rx.recv() => {
                ws.send(msg(0, S::CatCommand(c))).await?;
            }
            Some(i) = ctl_rx.recv() => {
                ws.send(msg(0, S::CtlInput(i))).await?;
            }
            r = ctl_list.changed(), if user.is_some() => {
                if r.is_ok() {
                    ctl_list.borrow_and_update();
                    let st = app.station.clone();
                    let v = app.ctldevs.view(client, |mac| st.radios().into_iter().find(|r| station::mac_string(&r.mac) == mac).map_or_else(|| mac.to_string(), |r| r.name));
                    ws.send(msg(0, S::CtlDevices(v))).await?;
                }
            }
            Some(m) = spot_rx.recv() => {
                ws.send(msg(0, m)).await?;
            }
            Some((req, r)) = ub_rx.recv() => {
                match r {
                    Ok(m) => ws.send(msg(req, m)).await?,
                    Err(e) => ws.send(error(req, pb::ErrorCode::InvalidArgument, e)).await?,
                }
            }
            Ok(()) = ub_saved.changed(), if user.is_some() => {
                ub_saved.borrow_and_update();
                ws.send(msg(0, S::UbersdrInstances(app.remotes.instances()))).await?;
            }
            Ok(()) = ub_found.changed(), if ub_browsing => {
                ub_found.borrow_and_update();
                ws.send(msg(0, S::UbersdrFound(app.remotes.found()))).await?;
            }
            Ok(()) = usb_saved.changed(), if user.is_some() => {
                usb_saved.borrow_and_update();
                ws.send(msg(0, S::UsbDevices(app.usb_sdrs.last()))).await?;
            }
            Ok(()) = kiwi_saved.changed(), if user.is_some() => {
                kiwi_saved.borrow_and_update();
                ws.send(msg(0, S::KiwiBoxes(app.kiwis.boxes()))).await?;
            }
            Ok(()) = kiwi_found.changed(), if kiwi_browsing => {
                kiwi_found.borrow_and_update();
                ws.send(msg(0, S::KiwiFound(app.kiwis.found()))).await?;
            }
            _ = notify.notified() => {
                let began = std::time::Instant::now();
                let eng = bound.as_ref().map(|b| b.engine.clone());
                let utc = |tick: u64| eng.as_ref().and_then(|e| e.utc_ns_of(tick));
                // (a program's audio starts and stops by itself: looked at as the frames come)
                mark_heard(rxs, None, |id| cat_link.as_ref().is_some_and(|l| l.hub.wants_audio(client, id)));
                for (&id, r) in rxs.iter_mut() {
                    if r.sink.info_changed.swap(false, Ordering::AcqRel) {
                        ws.send(msg(0, receiver_state(id, r, 0))).await?;
                        // (a saved instance's description as its receiver last read it)
                        if let Some(rm) = r.remote.as_ref().filter(|rm| rm.target.instance_id != 0) {
                            let d = rm.status.lock().description.clone();
                            if let Some(d) = d { app.remotes.described(rm.target.instance_id, &d); }
                        }
                    }
                    let frames: Vec<engine::AudioFrame> = r.sink.frames.lock().drain(..).collect();
                    // (a receiver on another HL2: that radio's ticks; silent while this one transmits, unless heard)
                    let other = r.radio_rx.as_ref().and_then(|h| h.engine.clone());
                    let silent = r.radio_rx.as_ref().is_some_and(|h| h.muted) || r.usb.as_ref().is_some_and(|u| u.muted());
                    let utc = |tick: u64| match other.as_ref() {
                        Some(e) => e.utc_ns_of(tick),
                        None => utc(tick),
                    };
                    let host_err = r.host.as_ref().and_then(|h| h.tap.error.lock().clone());
                    let adaptive = frames.last().map(|f| f.adaptive);
                    for mut f in frames {
                        if silent {
                            f.samples.fill(0.0);
                        }
                        r.signal_db = f.signal_db;
                        r.nr_load = f.nr_load;
                        r.snr_db = f.snr_db;
                        r.open = f.open;
                        r.carrier_hz = f.carrier_hz;
                        r.carrier_db = f.carrier_db;
                        // (a program listening through TCI: the receive VFO's audio, muted or not)
                        if let Some(l) = cat_link.as_ref().filter(|l| l.hub.wants_audio(client, id)) {
                            l.hub.audio(&f.samples, f.rate, f.channels);
                        }
                        if r.sub.muted { continue; }
                        if let Some(m) = r.stream.encode(&f, &utc) {
                            ws.send(Message::Binary(m.into())).await?;
                        }
                    }
                    if let Some(a) = adaptive.filter(|&a| a != r.adaptive) {
                        r.adaptive = a;
                        ws.send(msg(0, S::AdaptiveState(adaptive_state(id, a)))).await?;
                    }
                    let st = othr_state(id, &r.sink.othr.lock());
                    let now = std::time::Instant::now();
                    if othr_due(r.othr.as_ref(), &st, now) {
                        r.othr = Some((st.clone(), now));
                        ws.send(msg(0, S::OthrState(st))).await?;
                    }
                    // (the device stopped, unplugged most likely: the same choice opened again, which is the default now
                    // if it's gone; the page told which)
                    if let Some(e) = host_err
                        && let Some(h) = r.host.take()
                    {
                        let device = h.device().to_string();
                        let (gain, pan) = *h.tap.mix.lock();
                        drop(h);
                        tracing::info!("receiver {id}'s audio device stopped ({e}): opening it again");
                        let st = match app.host_audio.play(&device).await {
                            Ok(src) => {
                                let o = src.opened().clone();
                                r.host = Some(HostRoute::new(src, gain, pan, &r.sink));
                                pb::HostAudioState { receiver_id: id, device, name: o.name, instead: o.instead, error: String::new() }
                            }
                            Err(e2) => pb::HostAudioState { receiver_id: id, device, error: format!("the device stopped ({e}), and can't be opened again: {e2}"), ..Default::default() },
                        };
                        ws.send(msg(0, S::HostAudioState(st))).await?;
                    }
                }
                for (&id, v) in views.iter_mut() {
                    if v.sink.info_changed.swap(false, Ordering::AcqRel) {
                        v.revision += 1;
                        ws.send(msg(0, view_state(id, v))).await?;
                    }
                    let line = v.sink.line.lock().take();
                    let Some(line) = line else { continue };
                    if v.params.paused == Some(true) { continue; }
                    let thr = v.params.threshold_cdb.unwrap_or(200).clamp(50, 1000);
                    let kf = v.params.keyframe_ms.unwrap_or(5000).clamp(1000, 60_000);
                    let p = v.enc.encode(id as u16, &line, thr, kf);
                    let bytes = p.bytes.clone();
                    match ws.send(Message::Binary(bytes.into())).await {
                        Ok(()) => v.enc.commit(p, 1000 / v.params.line_rate.unwrap_or(10).clamp(1, 30)),
                        Err(_) => { v.enc.dropped(); break; }
                    }
                }
                // The signal scan's report, when there's a new one.
                if let Some((sink, sent)) = bound.as_mut().and_then(|b| b.scan.as_mut()) {
                    let seq = sink.seq.load(Ordering::Acquire);
                    if seq != *sent {
                        *sent = seq;
                        let r = sink.report.lock().clone();
                        if let Some(r) = r {
                            let bands = sink.bands.lock().clone();
                            ws.send(msg(0, S::SignalScan(crate::sigscan::to_pb(&r, &bands)))).await?;
                        }
                    }
                }
                // The spectrogram's new rows (or a clear), binned as the page asked.
                if let Some(b) = bound.as_mut()
                    && let (Some((live, _)), Some(ring)) = (b.spec.as_mut(), b.engine.spectrogram.as_ref())
                {
                    while let Some(m) = live.due(ring) {
                        ws.send(msg(0, m)).await?;
                    }
                }
                // The skimmer's last, and not at all while the link is behind with those.
                if let Some(s) = bound.as_mut().and_then(|b| b.skim.as_mut()) {
                    let gone = s.sink.replaced.load(Ordering::Acquire) || s.sink.stopped.load(Ordering::Acquire);
                    if s.sink.info_changed.swap(false, Ordering::AcqRel) | gone {
                        ws.send(msg(0, S::SkimState(s.state()))).await?;
                    }
                    let frames: Vec<engine::SkimFrame> = s.sink.frames.lock().drain(..).collect();
                    for f in frames {
                        let seq = s.seq.entry(f.id).or_default();
                        *seq = seq.wrapping_add(1);
                        if began.elapsed() > SKIM_LATE {
                            continue;
                        }
                        let b = wire::meters::skim::frame(f.id, *seq, f.gap, f.rate, utc(f.tick).unwrap_or(0), f.iq.iter().map(|z| (z.re, z.im)));
                        ws.send(Message::Binary(b.into())).await?;
                    }
                    if gone {
                        bound.as_mut().unwrap().skim = None;
                    }
                }
            }
            ev = events.recv() => {
                let Some(name) = user.clone() else { continue };
                match ev {
                    Ok(StationEvent::Changed) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // (events missed: an unbind among them must not leave this session on a stopped engine)
                        if let Some(b) = bound.as_ref().filter(|b| !app.station.holds(&name, b.radio, &b.engine)) {
                            let why = app.station.why_unbound(&name, b.radio).unwrap_or(UnbindReason::RadioLost);
                            unbind(bound, views, rxs);
                            for m in cat_bind(app, client, &name, None, &last_cat, &cat_tx, &mut cat_link, &mut tci_w, &mut info_w, &mut kiss_w) {
                                ws.send(msg(0, m)).await?;
                            }
                            app.ctldevs.page(client, cat_link.as_ref().map(|l| l.mac.as_str()), &name, full, &ctl_tx);
                            ws.send(msg(0, unbound(&why, bind_epoch))).await?;
                        }
                        // (marked receive only, or cleared: the radio's status says so at once)
                        if let Some(b) = bound.as_mut() {
                            let ro = Bound::receive_only(app, b.radio);
                            if ro != b.receive_only {
                                b.receive_only = ro;
                                if let Some(l) = cat_link.as_ref() {
                                    l.packet.can_transmit(client, !ro && b.engine.radio.can_transmit());
                                }
                                ws.send(msg(0, radio_status(b.radio, &b.engine, ro))).await?;
                            }
                        }
                        ws.send(msg(0, radio_list(app, &name))).await?;
                    }
                    Ok(StationEvent::Unbound { radio, user: u, reason }) => {
                        if u == name && bound.as_ref().is_some_and(|b| b.radio == radio) {
                            unbind(bound, views, rxs);
                            for m in cat_bind(app, client, &name, None, &last_cat, &cat_tx, &mut cat_link, &mut tci_w, &mut info_w, &mut kiss_w) {
                                ws.send(msg(0, m)).await?;
                            }
                            app.ctldevs.page(client, cat_link.as_ref().map(|l| l.mac.as_str()), &name, full, &ctl_tx);
                            ws.send(msg(0, unbound(&reason, bind_epoch))).await?;
                        }
                    }
                    Err(_) => break Ok(()),
                }
            }
            _ = &mut blocked => {
                let _ = ws.send(here.closed()).await;
                break Ok(());
            }
            _ = stopping.changed() => {
                let _ = ws.send(Message::Close(Some(axum::extract::ws::CloseFrame { code: 1001, reason: "server stopping".into() }))).await;
                break Ok(());
            }
            _ = meter_tick.tick(), if !rxs.is_empty() => {
                // (UberSDR receivers mute as the radio's do while it transmits)
                ubctl.keyed.store(bound.as_ref().is_some_and(|b| b.engine.rx_muted()), Ordering::Relaxed);
                let mut entries: Vec<wire::meters::Entry> = rxs.iter().map(|(&id, r)| {
                    let v = wire::meters::centi(r.signal_db);
                    wire::meters::Entry { subject: id as u16, kind: wire::meters::SIGNAL, flags: if r.signal_db.is_nan() { wire::meters::FLAG_STALE } else { 0 }, value: v, peak: v }
                }).collect();
                entries.extend(rxs.iter().filter(|(_, r)| !r.nr_load.is_nan()).map(|(&id, r)| {
                    let stood = r.nr_load < 0.0;
                    let v = if stood { 0 } else { wire::meters::centi(r.nr_load * 100.0) };
                    wire::meters::Entry { subject: id as u16, kind: wire::meters::NR_LOAD, flags: if stood { wire::meters::FLAG_OVER_LIMIT } else { 0 }, value: v, peak: v }
                }));
                entries.extend(rxs.iter().map(|(&id, r)| {
                    let v = wire::meters::centi(r.snr_db);
                    let flags = if r.snr_db.is_nan() { wire::meters::FLAG_STALE } else { 0 } | if r.open { 0 } else { wire::meters::FLAG_GATED };
                    wire::meters::Entry { subject: id as u16, kind: wire::meters::SNR, flags, value: v, peak: v }
                }));
                entries.extend(rxs.iter().map(|(&id, r)| {
                    let none = r.carrier_hz.is_nan();
                    let v = if none { 0 } else { r.carrier_hz.round().clamp(-32767.0, 32767.0) as i16 };
                    wire::meters::Entry { subject: id as u16, kind: wire::meters::CARRIER, flags: if none { wire::meters::FLAG_STALE } else { 0 }, value: v, peak: wire::meters::centi(r.carrier_db) }
                }));
                meter_seq = meter_seq.wrapping_add(1);
                ws.send(Message::Binary(wire::meters::encode(wire::meters::TYPE_RX, meter_seq, 0, &entries).into())).await?;
            }
            Ok(()) = mq.changed(), if user.is_some() => {
                let mut s = mq.borrow_and_update().clone();
                if !full {
                    s.log.clear();
                    s.buttons.clear();
                }
                ws.send(msg(0, S::MqttState(s))).await?;
            }
            Ok(()) = rot.changed(), if user.is_some() => {
                let s = rot.borrow_and_update().clone();
                ws.send(msg(0, S::RotatorState(s))).await?;
            }
            Ok(()) = so2r_w.changed(), if user.is_some() => {
                let mine = bound.as_ref().map(|b| b.radio);
                so2r_mine = Some(mine);
                let s = so2r_w.borrow_and_update().to_pb(mine);
                ws.send(msg(0, S::So2rState(s))).await?;
            }
            Some(m) = async { match notes.as_mut() { Some(r) => r.recv().await, None => std::future::pending().await } } => {
                ws.send(msg(0, m)).await?;
            }
            Ok(()) = host_now.changed(), if full && user.is_some() => {
                let s = host_now.borrow_and_update().clone();
                ws.send(msg(0, S::HostStats(s))).await?;
            }
            _ = div_ticker.tick(), if rxs.values().any(|r| r.div.is_some() || r.radio_rx.is_some()) => {
                if let (Some(b), Some(u)) = (bound.as_ref(), user.as_deref()) {
                    // (receivers on other HL2s: started, stopped, held for diversity too; muted while this one sends)
                    let keyed = b.engine.rx_muted();
                    for (&id, r) in rxs.iter_mut() {
                        if r.radio_rx.as_mut().is_some_and(|h| h.tick(keyed)) {
                            ws.send(msg(0, receiver_state(id, r, 0))).await?;
                        }
                    }
                    for m in div_tick(app, u, b, rxs) {
                        ws.send(msg(0, m)).await?;
                    }
                }
                // (receivers on USB SDRs need no radio)
                for m in usb_div_tick(rxs) {
                    ws.send(msg(0, m)).await?;
                }
            }
            _ = status_tick.tick() => {
                if let Some(b) = bound.as_ref() {
                    send_radio_state(ws, b).await?;
                    // (the RF gain of each HL2 held beside it: receivers' radios, diversity's partner)
                    for (id, name, e) in held_radios(b.radio, rxs) {
                        ws.send(msg(0, rx_gain(&e, id, &name, false))).await?;
                    }
                }
                // (a radio taken or let go since: its part in SO2R told)
                let mine = bound.as_ref().map(|b| b.radio);
                if user.is_some() && so2r_mine.is_some_and(|m| m != mine) {
                    so2r_mine = Some(mine);
                    let s = so2r_w.borrow().to_pb(mine);
                    ws.send(msg(0, S::So2rState(s))).await?;
                }
            }
        }
    };
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_page_s_browser_is_named() {
        let chrome = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
        let firefox = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:133.0) Gecko/20100101 Firefox/133.0";
        let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
        let safari = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";
        assert_eq!(
            [chrome, firefox, edge, safari, "curl/8"].map(super::browser),
            ["Chrome", "Firefox", "Edge", "Safari", ""]
        );
    }

    use super::*;

    fn params() -> pb::ReceiverParams {
        pb::ReceiverParams { freq_mhz: Some(14_225_000_000), ..Default::default() }
    }

    /// A receiver's NR runs while anyone uses its audio: until the page says, every one; then those it names, and
    /// the one a program takes through TCI whether the page names it or not (looked at again without the page
    /// saying anything, as a program starts and stops its audio). A receiver made after the page last said is used
    /// until it says again.
    #[test]
    fn receivers_are_heard_while_the_page_or_a_program_uses_them() {
        let rx = || Rx {
            host: None,
            params: params(),
            sub: Default::default(),
            client_ref: 0,
            sink: AudioSink::new(Arc::new(tokio::sync::Notify::new())),
            stream: audio::Stream::new(1, pb::Codec::PcmS16le, 0),
            revision: 1,
            signal_db: f32::NAN,
            nr_load: f32::NAN,
            snr_db: f32::NAN,
            open: true,
            carrier_hz: f32::NAN,
            carrier_db: f32::NAN,
            rate: 48_000,
            adaptive: None,
            remote: None,
            kiwi: None,
            usb: None,
            radio_rx: None,
            heard: true,
            div: None,
            othr: None,
        };
        let mut rxs: BTreeMap<u32, Rx> = [(1, rx()), (2, rx()), (3, rx())].into_iter().collect();
        let heard =
            |rxs: &BTreeMap<u32, Rx>| rxs.iter().filter(|(_, r)| r.sink.heard()).map(|(&id, _)| id).collect::<Vec<_>>();
        mark_heard(&mut rxs, None, |_| false);
        assert_eq!(heard(&rxs), [1, 2, 3]);
        mark_heard(&mut rxs, Some(&[2]), |_| false);
        assert_eq!(heard(&rxs), [2]);
        // A program takes 3's audio: heard, without the page saying anything; and not once it stops.
        mark_heard(&mut rxs, None, |id| id == 3);
        assert_eq!(heard(&rxs), [2, 3]);
        mark_heard(&mut rxs, None, |_| false);
        assert_eq!(heard(&rxs), [2]);
        // Selecting another: it's heard, the other not.
        mark_heard(&mut rxs, Some(&[1]), |_| false);
        assert_eq!(heard(&rxs), [1]);
        rxs.insert(4, rx());
        mark_heard(&mut rxs, None, |_| false);
        assert_eq!(heard(&rxs), [1, 4]);
        mark_heard(&mut rxs, Some(&[]), |_| false);
        assert!(heard(&rxs).is_empty());
    }

    /// The adaptive filter: off on create with its defaults echoed; its choices snapped to the nearest; on, the
    /// receiver runs it. A manual passband change turns it off; a retune or a new mode with a passband (a band's
    /// memory) doesn't, nor does a change sent with the adaptive settings themselves.
    #[test]
    fn adaptive_filter_settings_and_a_manual_edit() {
        let mut p = params();
        assert_eq!(normalise(&mut p).unwrap().adaptive, None);
        assert_eq!(
            p.adaptive,
            Some(pb::AdaptiveFilter {
                on: false,
                min_low_hz: 0,
                max_high_hz: 3000,
                min_snr: 1,
                response: 1,
                splatter: 1,
                het_reject: false
            })
        );
        p.adaptive = Some(pb::AdaptiveFilter {
            on: true,
            min_low_hz: 120,
            max_high_hz: 5000,
            min_snr: 2,
            response: 7,
            splatter: 0,
            het_reject: true,
        });
        let s = normalise(&mut p).unwrap();
        assert_eq!(
            s.adaptive,
            Some(engine::AdaptiveSpec {
                min_low_hz: 100,
                max_high_hz: 4000,
                min_snr: 2,
                response: 1,
                splatter: 0,
                het_reject: true
            })
        );
        assert_eq!(
            (p.adaptive.unwrap().min_low_hz, p.adaptive.unwrap().max_high_hz, p.adaptive.unwrap().response),
            (100, 4000, 1)
        );
        let on = p.clone();
        // A retune with a passband: still on.
        let mut q = on.clone();
        merge_rx(
            &mut q,
            pb::ReceiverParams {
                freq_mhz: Some(7_150_000_000),
                low_hz: Some(200),
                high_hz: Some(2700),
                ..Default::default()
            },
        );
        assert!(q.adaptive.unwrap().on);
        // The same passband sent again (a page repeating itself): still on.
        let mut q = on.clone();
        merge_rx(&mut q, pb::ReceiverParams { low_hz: on.low_hz, high_hz: on.high_hz, ..Default::default() });
        assert!(q.adaptive.unwrap().on);
        // An edge dragged: off, the new passband the operator's.
        let mut q = on.clone();
        merge_rx(&mut q, pb::ReceiverParams { high_hz: Some(2400), ..Default::default() });
        assert!(!q.adaptive.unwrap().on);
        assert_eq!(q.high_hz, Some(2400));
        assert_eq!(normalise(&mut q).unwrap().adaptive, None);
        // Settings and passband in one message: as sent.
        let mut q = on.clone();
        merge_rx(&mut q, pb::ReceiverParams { high_hz: Some(2400), adaptive: on.adaptive, ..Default::default() });
        assert!(q.adaptive.unwrap().on);
        assert_eq!(adaptive_state(3, None), pb::AdaptiveState { receiver_id: 3, ..Default::default() });
        let a = engine::adaptive::Applied { low_hz: -3700, high_hz: -50, active: true };
        assert_eq!(
            adaptive_state(3, Some(a)),
            pb::AdaptiveState { receiver_id: 3, on: true, active: true, low_hz: -3700, high_hz: -50 }
        );
    }

    /// A page whose radio was stolen is told so, and by whom (its client then doesn't take it back by itself); any
    /// other reason names no one.
    #[test]
    fn i_q_is_never_opus() {
        let sub = |codec: pb::Codec, rate: u32| pb::AudioSubscribe {
            codec: codec as i32,
            sample_rate: rate,
            ..Default::default()
        };
        let spec_of = |mode: pb::Mode, sub: &pb::AudioSubscribe| {
            let mut p = pb::ReceiverParams { mode: Some(mode as i32), ..params() };
            let mut spec = normalise(&mut p).unwrap();
            subscribe_spec(&mut spec, sub, &p);
            (spec, p)
        };
        // Opus asked: I/Q as PCM at 48 kHz, its full ±24 kHz; the rest as asked
        let opus = sub(pb::Codec::Opus, 0);
        let (iq, p) = spec_of(pb::Mode::Iq, &opus);
        assert_eq!(
            (codec_for(&opus, &iq, &p), engine::receivers::effective_rate(&iq), iq.channels()),
            (pb::Codec::PcmS16le, 48_000, 2)
        );
        let (usb, p) = spec_of(pb::Mode::Usb, &opus);
        assert_eq!(codec_for(&opus, &usb, &p), pb::Codec::Opus);
        // PCM asked: as asked (I/Q's rate raised to its passband)
        let pcm = sub(pb::Codec::PcmS16le, 12_000);
        let (iq, p) = spec_of(pb::Mode::Iq, &pcm);
        assert_eq!((codec_for(&pcm, &iq, &p), engine::receivers::effective_rate(&iq)), (pb::Codec::PcmS16le, 48_000));
    }

    /// RADE: the engine demodulates USB, with nothing that would change the modem's signal whatever the settings say
    /// (they're kept), and the audio is PCM at 12 kHz whatever was asked, even with the widest passband.
    #[test]
    fn rade_is_usb_untouched_and_lossless() {
        let mut p = pb::ReceiverParams {
            mode: Some(pb::Mode::Rade as i32),
            low_hz: Some(-6_000),
            high_hz: Some(6_000),
            eq: Some(pb::RxEq { on: true, ..Default::default() }),
            nr: Some(pb::Nr { enabled: true, strength: 1.0, ..Default::default() }),
            notches: Some(pb::Notches { anf: true, ..Default::default() }),
            squelch: Some(pb::Squelch { on: true, snr_db: 10.0, hang_ms: 500 }),
            binaural: Some(true),
            adaptive: Some(pb::AdaptiveFilter { on: true, ..Default::default() }),
            ..params()
        };
        let mut spec = normalise(&mut p).unwrap();
        assert_eq!(spec.mode, Mode::Usb);
        assert!(
            !spec.eq_on
                && spec.nr.is_none()
                && !spec.anf
                && spec.adaptive.is_none()
                && !spec.binaural
                && spec.squelch.is_none()
        );
        assert_eq!(spec.agc, AgcSpeed::Medium);
        // the settings are the operator's still, and the mode RADE
        assert!(p.eq.as_ref().unwrap().on && p.nr.as_ref().unwrap().enabled && p.binaural == Some(true));
        assert_eq!(p.mode, Some(pb::Mode::Rade as i32));
        assert_eq!((p.low_hz, p.high_hz), (Some(-4_000), Some(4_000)));
        for asked in [
            pb::AudioSubscribe { codec: pb::Codec::Opus as i32, opus_bps: 32_000, ..Default::default() },
            pb::AudioSubscribe { codec: pb::Codec::PcmS16le as i32, sample_rate: 48_000, ..Default::default() },
        ] {
            subscribe_spec(&mut spec, &asked, &p);
            assert_eq!(
                (codec_for(&asked, &spec, &p), engine::receivers::effective_rate(&spec)),
                (pb::Codec::PcmS16le, 12_000)
            );
        }
        // the same settings in USB run as set
        let mut u = pb::ReceiverParams { mode: Some(pb::Mode::Usb as i32), ..p.clone() };
        let us = normalise(&mut u).unwrap();
        assert!(us.eq_on && us.nr.is_some() && us.anf && us.binaural && us.squelch.is_some());
        // below the carrier (as the page puts it below 10 MHz but 60 m, as FreeDV): LSB, untouched still
        let mut l = pb::ReceiverParams { low_hz: Some(-3_000), high_hz: Some(-100), ..p.clone() };
        let ls = normalise(&mut l).unwrap();
        assert_eq!((ls.mode, ls.low_hz, ls.high_hz), (Mode::Lsb, -3_000.0, -100.0));
        assert!(!ls.eq_on && ls.nr.is_none() && !ls.anf && ls.squelch.is_none());
        assert_eq!(l.mode, Some(pb::Mode::Rade as i32));
        let mut u2 = pb::ReceiverParams { low_hz: Some(100), high_hz: Some(3_000), ..p.clone() };
        assert_eq!(normalise(&mut u2).unwrap().mode, Mode::Usb);
    }

    #[test]
    fn a_stolen_radio_names_who_took_it() {
        let S::RadioUnbound(u) = unbound(&UnbindReason::Stolen("contest".into()), 3) else { panic!() };
        assert_eq!(
            (u.reason, u.by.as_str(), u.message.as_str(), u.bind_epoch),
            (pb::UnbindReason::Stolen as i32, "contest", "taken by contest", 3)
        );
        let S::RadioUnbound(u) = unbound(&UnbindReason::Released, 4) else { panic!() };
        assert_eq!((u.reason, u.by.as_str(), u.message.as_str()), (pb::UnbindReason::Released as i32, "", ""));
    }

    #[test]
    fn an_update_carries_every_setting_it_names() {
        // Each optional setting, set in an update, reaches the receiver's parameters (a field left out of merge_rx
        // is silently ignored: the client's button would do nothing).
        let up = pb::ReceiverParams {
            freq_mhz: Some(7_030_000_000),
            mode: Some(pb::Mode::Cwu as i32),
            low_hz: Some(-200),
            high_hz: Some(200),
            agc: Some(pb::Agc { speed: pb::RxAgc::Slow as i32, ..Default::default() }),
            cw_pitch_hz: Some(650),
            name: Some("x".into()),
            nr: Some(Default::default()),
            eq: Some(Default::default()),
            squelch: Some(Default::default()),
            nb: Some(Default::default()),
            notches: Some(Default::default()),
            rit: Some(Default::default()),
            apf: Some(Default::default()),
            sam_sideband: Some(pb::SamSideband::SamUpper as i32),
            binaural: Some(true),
            ctcss_hz: Some(88.5),
            adaptive: Some(pb::AdaptiveFilter { on: true, ..Default::default() }),
            keep_during_tx: None,
            ubersdr_opus: None,
            ubersdr_iq_margin_db: None,
            diversity: Some(pb::Diversity {
                on: true,
                partner_radio_id: 4,
                source: pb::DivSource::DivSelect as i32,
                ..Default::default()
            }),
            othr: Some(pb::OthrCanceller { on: true, fast: true }),
        };
        let mut into = params();
        merge_rx(&mut into, up.clone());
        assert_eq!(into, up);
    }

    #[test]
    fn eq_and_agc_tuning_are_clamped_and_echoed() {
        let mut p = params();
        p.eq = Some(pb::RxEq {
            on: true,
            graphic: true,
            bands: vec![pb::EqBandSetting { gain_db: 40.0, ..Default::default() }],
        });
        p.agc = Some(pb::Agc {
            speed: pb::RxAgc::Fast as i32,
            hang_ms: Some(50_000.0),
            max_gain_db: Some(60.0),
            ..Default::default()
        });
        let s = normalise(&mut p).unwrap();
        assert!(s.eq_on && s.eq_graphic);
        assert_eq!(s.eq.len(), 10);
        assert_eq!(s.eq[0].gain_db, 18.0);
        let e = p.eq.unwrap();
        assert_eq!(e.bands.len(), 10, "the client is told all ten faders");
        assert_eq!(e.bands[0].gain_db, 18.0);
        assert_eq!(s.agc, AgcSpeed::Fast);
        assert_eq!(s.agc_tuning.hang_s, Some(10.0));
        assert_eq!(s.agc_tuning.max_gain_db, Some(60.0));
        assert_eq!(s.agc_tuning.recovery_db_s, None);
        let a = p.agc.unwrap();
        assert_eq!((a.hang_ms, a.max_gain_db, a.recovery_db_s), (Some(10_000.0), Some(60.0), None));
    }

    #[test]
    fn a_new_receiver_is_flat_with_preset_agc() {
        let mut p = params();
        let s = normalise(&mut p).unwrap();
        assert!(!s.eq_on);
        assert_eq!(s.eq, dsp::eq::parametric_flat());
        assert_eq!(s.agc_tuning, engine::AgcTuning::default());
        assert!(p.eq.is_some(), "the client is told the EQ");
    }

    #[test]
    fn an_update_keeps_the_eq_unless_it_sends_one() {
        let mut into = params();
        into.eq = Some(pb::RxEq { on: true, ..Default::default() });
        merge_rx(&mut into, pb::ReceiverParams { freq_mhz: Some(7_100_000_000), ..Default::default() });
        assert!(into.eq.as_ref().unwrap().on);
        merge_rx(&mut into, pb::ReceiverParams { eq: Some(pb::RxEq::default()), ..Default::default() });
        assert!(!into.eq.unwrap().on);
    }

    #[test]
    fn a_new_receiver_has_its_dsp_off_and_is_told_so() {
        let mut p = params();
        let s = normalise(&mut p).unwrap();
        assert_eq!((s.squelch, s.nb, s.anf), (None, None, false));
        assert!(s.notches.is_empty());
        assert_eq!(s.freq_hz, 14_225_000.0);
        assert_eq!(p.squelch, Some(pb::Squelch { on: false, snr_db: 10.0, hang_ms: 500 }));
        assert_eq!(p.nb.as_ref().map(|n| n.level), Some(50.0));
        assert_eq!(p.rit, Some(pb::Rit { on: false, hz: 0 }));
        assert!(p.notches.is_some());
    }

    #[test]
    fn rit_moves_the_receiver_but_not_the_dial() {
        let mut p = params();
        p.rit = Some(pb::Rit { on: true, hz: 120 });
        let s = normalise(&mut p).unwrap();
        assert_eq!(s.freq_hz, 14_225_120.0);
        assert_eq!(p.freq_mhz, Some(14_225_000_000), "the dial stays");
        // Off: the dial again, the offset kept for next time.
        p.rit = Some(pb::Rit { on: false, hz: 120 });
        assert_eq!(normalise(&mut p).unwrap().freq_hz, 14_225_000.0);
        assert_eq!(p.rit.unwrap().hz, 120);
        // Limited to ±9,999 Hz, written back.
        p.rit = Some(pb::Rit { on: true, hz: -50_000 });
        assert_eq!(normalise(&mut p).unwrap().freq_hz, 14_215_001.0);
        assert_eq!(p.rit.unwrap().hz, -9_999);
    }

    #[test]
    fn squelch_blanker_and_notches_are_limited_and_echoed() {
        let mut p = params();
        p.squelch = Some(pb::Squelch { on: true, snr_db: 99.0, hang_ms: 0 });
        p.nb = Some(pb::NoiseBlanker {
            kind: pb::NbKind::NbFill as i32,
            level: 140.0,
            fill: pb::NbFill::Interpolate as i32,
        });
        p.notches = Some(pb::Notches {
            on: true,
            anf: true,
            list: (0..20)
                .map(|i| pb::Notch {
                    freq_mhz: 14_226_000_000 + i * 100_000,
                    width_hz: if i == 0 { 1 } else { 0 },
                    on: i != 1,
                })
                .collect(),
        });
        let s = normalise(&mut p).unwrap();
        assert_eq!((s.squelch, s.squelch_hang_s), (Some(60.0), 0.5));
        let nb = s.nb.unwrap();
        assert_eq!((nb.kind, nb.fill, nb.level), (dsp::nb::Kind::Nb2, dsp::nb::Fill::Interpolate, 100.0));
        assert!(s.anf);
        let n = p.notches.as_ref().unwrap();
        assert_eq!(n.list.len(), 16, "cut to sixteen");
        assert_eq!((n.list[0].width_hz, n.list[2].width_hz), (10, 100), "limited, and 0 means 100");
        // The one switched off doesn't run.
        assert_eq!(s.notches.len(), 15);
        assert_eq!(s.notches[0], (14_226_000.0, 10.0));
        // Master off: none run, the list is kept.
        p.notches.as_mut().unwrap().on = false;
        assert!(normalise(&mut p).unwrap().notches.is_empty());
        assert_eq!(p.notches.unwrap().list.len(), 16);
    }

    #[test]
    fn an_update_changes_only_what_it_sends() {
        let mut into = params();
        into.rit = Some(pb::Rit { on: true, hz: 50 });
        into.squelch = Some(pb::Squelch { on: true, snr_db: 12.0, hang_ms: 300 });
        merge_rx(
            &mut into,
            pb::ReceiverParams { notches: Some(pb::Notches { on: true, ..Default::default() }), ..Default::default() },
        );
        assert_eq!(into.rit, Some(pb::Rit { on: true, hz: 50 }));
        assert!(into.squelch.unwrap().on);
        assert!(into.notches.unwrap().on);
    }

    #[test]
    fn oc_settings() {
        let set = |board: &str, rx: &str, bands: Vec<pb::BandOc>| {
            oc_from_wire(&pb::RadioOcSet {
                radio_id: 1,
                filter_board: board.into(),
                rx_filter: rx.into(),
                bands,
                transverters: vec![],
                ..Default::default()
            })
        };
        let (b, oc, _) = set(
            "n2adr",
            "band",
            vec![
                pb::BandOc { band: "20m".into(), rx: 1, tx: -1, ..Default::default() },
                pb::BandOc { band: "40m".into(), rx: -1, tx: -1, ..Default::default() },
            ],
        )
        .unwrap();
        assert_eq!(b, engine::FilterBoard::N2adr);
        assert_eq!(oc.rx_filter, engine::oc::RxFilter::Band);
        // (a band left as worked out isn't kept)
        assert_eq!(oc.bands.len(), 1);
        assert_eq!(oc.bands["20m"], engine::oc::BandOc { rx: Some(1), ..Default::default() });
        let (_, oc, _) =
            set("none", "auto", vec![pb::BandOc { band: "40m".into(), rx: -1, tx: -1, ant_rx: 2, ant_tx: 0 }]).unwrap();
        assert_eq!(oc.bands["40m"].ant_rx, Some(2));
        assert!(
            set("none", "auto", vec![pb::BandOc { band: "40m".into(), rx: -1, tx: -1, ant_rx: 4, ant_tx: 0 }]).is_err()
        );
        assert!(set("", "", vec![]).is_ok());
        assert!(set("hercules", "auto", vec![]).is_err());
        assert!(set("none", "always", vec![]).is_err());
        // Manual: the high-pass and a low-pass; one low-pass, a real one.
        let m = |hpf, lpf| {
            oc_from_wire(&pb::RadioOcSet {
                filter_board: "n2adr".into(),
                rx_filter: "manual".into(),
                rx_hpf: hpf,
                rx_lpf: lpf,
                ..Default::default()
            })
        };
        let (_, oc, _) = m(true, 0x08).unwrap();
        assert_eq!((oc.rx_filter, oc.rx_hpf, oc.rx_lpf), (engine::oc::RxFilter::Manual, true, 0x08));
        assert!(m(false, 0x0c).is_err());
        assert!(m(false, 0x100).is_err());
        assert!(
            set("none", "auto", vec![pb::BandOc { band: "20m".into(), rx: 0x80, tx: -1, ..Default::default() }])
                .is_err()
        );
        assert!(
            set("none", "auto", vec![pb::BandOc { band: "6m".into(), rx: 1, tx: -1, ..Default::default() }]).is_err()
        );
    }
}
