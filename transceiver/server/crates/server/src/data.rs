//! One `/ws/tx` session's data transmissions (`plans/transceiver-decoders.md` 4.2–4.4): `DataTx`, `DataTxUpdate`,
//! `DataTxCancel` and `DataTxCheck` in; `DataTxState` and `DataTxChecked` out. The encoders make the waveform here and
//! the transmitter places it in time (`engine::tx::DataReq`); this keeps the client's ids, the slot and the text.
//!
//! The server's rules, whatever the client does: one transmission per session at a time; a slotted one is a single
//! message (the client asks again for the next); a start later than the encoder allows is refused; the socket going
//! stops it. A streamed one (RTTY, PSK, JTTY) starts at once and takes text as it's typed (`DataTxUpdate.append`) until its
//! `end`; idle too long, it ends itself (the encoder's limit); what has gone out is reported as it goes (`pending`,
//! `sent_chars`), so the page can show the text as it's sent. JTTY's appends are WSJT-X's requests (each encoded at
//! once, `final` ending its message, one refused said in `rejected` without stopping the over), and what's queued
//! (`queued_samples`) and the frames gone are reported too, for its window's live typing and filler.

use crate::encoders::{Encoders, RATE};
use crate::fst4tx;
use engine::Engine;
use engine::tx::{DATA_LEAD, DataReq, DataState, DataStatus, DataStream, Emission, Envelope, Stream, TxCmd};
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use wire::pb;

/// The transmitter's ids for data transmissions: unique across sessions (the client's own are only its own).
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

/// A number for a data transmission, no other's on this server.
pub fn next_id() -> u32 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// UTC now, ns since the epoch.
pub fn utc_now_ns() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as i64).unwrap_or(0)
}

/// The instant a UTC time is (or was), by this machine's clock: the one receive audio's stamps come from.
pub fn instant_of(utc_ns: i64) -> Instant {
    let (now, now_ns) = (Instant::now(), utc_now_ns());
    let d = utc_ns - now_ns;
    if d >= 0 {
        now + Duration::from_nanos(d as u64)
    } else {
        now.checked_sub(Duration::from_nanos(d.unsigned_abs())).unwrap_or(now)
    }
}

/// The UTC time of an instant, ns.
pub fn utc_of(t: Instant) -> i64 {
    let (now, now_ns) = (Instant::now(), utc_now_ns());
    if t >= now { now_ns + (t - now).as_nanos() as i64 } else { now_ns - (now - t).as_nanos() as i64 }
}

/// An encoder fed plain text as it's typed (RTTY's, PSK's): what it takes, and where it is.
pub trait TextEncoder: Send {
    /// More text; what of it will go out.
    fn push(&mut self, text: &str) -> String;
    /// Finish: what's queued goes, then the stream ends.
    fn end(&mut self);
    /// Characters taken, and those on the air already.
    fn accepted(&self) -> u32;
    fn sent(&self) -> u32;
    fn set_lag(&mut self, samples: u64);
    fn fill(&mut self, out: &mut [f32]) -> usize;
}

macro_rules! text_encoder {
    ($t:ty) => {
        impl TextEncoder for $t {
            fn push(&mut self, text: &str) -> String {
                self.push(text)
            }
            fn end(&mut self) {
                self.end();
            }
            fn accepted(&self) -> u32 {
                self.accepted()
            }
            fn sent(&self) -> u32 {
                self.sent()
            }
            fn set_lag(&mut self, samples: u64) {
                self.set_lag(samples);
            }
            fn fill(&mut self, out: &mut [f32]) -> usize {
                self.fill(out)
            }
        }
    };
}
text_encoder!(rtty::Tx);
text_encoder!(psk::Tx);

/// A text transmission's encoder, as the transmitter pulls its waveform, and the text it has taken (as it goes: what
/// the mode can send).
pub struct TextStream(pub Box<dyn TextEncoder>, pub String);

impl DataStream for TextStream {
    fn fill(&mut self, out: &mut [f32]) -> usize {
        self.0.fill(out)
    }
    fn set_lag(&mut self, samples: u64) {
        self.0.set_lag(samples);
    }
    fn text(&self) -> String {
        self.1.chars().take(self.0.sent() as usize).collect()
    }
}

/// What a text transmission needs: its encoder, the passband, how its envelope moves, its mode (the TX log's), and
/// its settings in words.
struct TextPlan {
    tx: Box<dyn TextEncoder>,
    low_hz: f32,
    high_hz: f32,
    envelope: Envelope,
    mode: &'static str,
    said: String,
}

fn text_plan(m: &pb::DataTx) -> Result<TextPlan, String> {
    let options = m.options.iter().map(|(k, v)| (k.as_str(), v.as_str()));
    if m.encoder == "psk" {
        let (s, low_hz, high_hz) = crate::encoders::psk_plan(options, m.audio_hz)?;
        return Ok(TextPlan {
            tx: Box::new(psk::Tx::new(s, m.audio_hz as f64, RATE)),
            low_hz,
            high_hz,
            // (its amplitude dips to nothing at each reversal and must go out linearly, or it splatters: its peaks kept
            // clear of the ALC)
            envelope: Envelope::Varying,
            mode: s.mode.name(),
            said: format!("{}{}, {:.0} Hz", s.mode.name(), if s.reverse { ", reversed" } else { "" }, m.audio_hz),
        });
    }
    let (s, low_hz, high_hz) = crate::encoders::rtty_plan(options, m.audio_hz)?;
    Ok(TextPlan {
        tx: Box::new(rtty::Tx::new(s, m.audio_hz as f64, RATE)),
        low_hz,
        high_hz,
        // (RTTY: FSK, continuous phase, its shifts shaped: a constant envelope)
        envelope: Envelope::Constant,
        mode: "RTTY",
        said: format!(
            "{} Bd, {} Hz shift{}, mark {:.0} Hz",
            s.baud,
            s.shift,
            if s.reverse { ", reversed" } else { "" },
            m.audio_hz
        ),
    })
}

/// A JTTY transmission's transmitter, as the transmitter pulls its waveform.
pub struct JttyStream(pub jtty::tx::Tx);

impl DataStream for JttyStream {
    fn fill(&mut self, out: &mut [f32]) -> usize {
        self.0.fill(out)
    }
    fn set_lag(&mut self, samples: u64) {
        self.0.set_lag(samples);
    }
    fn text(&self) -> String {
        self.0.text()
    }
}

/// A streamed transmission's encoder.
#[derive(Clone)]
enum Streamed {
    Text(Arc<Mutex<TextStream>>),
    Jtty(Arc<Mutex<JttyStream>>),
}

/// Where a streamed transmission is: characters taken and gone, samples queued, frames gone and taken.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Progress {
    accepted: u32,
    sent: u32,
    queued: u32,
    frames_sent: u32,
    frames: u32,
}

impl Progress {
    /// The over is done: all it took has been on the air. (`sent` and `frames_sent` count only what's past the
    /// transmitter's lag, the audio still on its way to the radio, so at the end they'd leave out the last frame.)
    fn all_sent(self) -> Progress {
        Progress { sent: self.accepted, queued: 0, frames_sent: self.frames, ..self }
    }
}

impl Streamed {
    fn progress(&self) -> Progress {
        match self {
            Streamed::Text(st) => {
                let t = st.lock();
                Progress { accepted: t.0.accepted(), sent: t.0.sent(), ..Default::default() }
            }
            Streamed::Jtty(st) => {
                let t = st.lock();
                let (frames_sent, frames) = t.0.frames();
                Progress {
                    accepted: t.0.accepted(),
                    sent: t.0.sent(),
                    queued: t.0.queued_samples().min(u32::MAX as u64) as u32,
                    frames_sent,
                    frames,
                }
            }
        }
    }
}

/// The transmission this session has in hand.
struct Held {
    client_id: u32,
    engine_id: u32,
    encoder: String,
    dial_mhz: i64,
    audio_hz: f32,
    receiver_id: u32,
    /// When the signal's sample 0 belongs on the air (the slot's start + the encoder's start).
    at: Instant,
    level_db: f32,
    label: String,
    sent: String,
    late_ms: u32,
    slot_ns: i64,
    /// The last state the transmitter reported.
    state: DataState,
    /// Streamed: its encoder, and the text it has taken (`sent`), and where it was as last told.
    stream: Option<Streamed>,
    told: Progress,
    /// JTTY: why its last append wasn't sent (told once).
    rejected: String,
}

pub struct DataSession {
    enc: Encoders,
    held: Option<Held>,
    tx: UnboundedSender<DataStatus>,
    pub rx: UnboundedReceiver<DataStatus>,
}

impl Default for DataSession {
    fn default() -> Self {
        let (tx, rx) = unbounded_channel();
        DataSession { enc: Encoders::default(), held: None, tx, rx }
    }
}

fn state_pb(s: DataState) -> pb::data_tx_state::State {
    use pb::data_tx_state::State as P;
    match s {
        DataState::Queued => P::Queued,
        DataState::Armed => P::Armed,
        DataState::OnAir => P::OnAir,
        DataState::Done => P::Done,
        DataState::Cancelled => P::Cancelled,
        DataState::Refused => P::Refused,
        DataState::Failed => P::Failed,
    }
}

/// A refusal before the transmitter saw it.
fn refused(id: u32, why: impl Into<String>) -> pb::DataTxState {
    pb::DataTxState { id, state: pb::data_tx_state::State::Refused as i32, reason: why.into(), ..Default::default() }
}

/// Why a transmission of `secs` can't go: longer than the time-out in force (the radio's, inside what its gateware's
/// key-down limit allows).
fn too_long(engine: &Engine, secs: u32) -> Option<String> {
    let set = engine.tx.config.lock().timeout_s;
    let limit = engine::tx::effective_timeout_s(set, engine.radio.long_key());
    if secs <= limit {
        None
    } else if limit < set {
        Some(format!(
            "that takes {secs} s, longer than this radio's gateware stays keyed ({limit} s; newer gateware: an hour)"
        ))
    } else {
        Some(format!("that takes {secs} s, longer than the transmit time-out ({limit} s; Radios → Transmit limits)"))
    }
}

/// What every session sees of the data transmission in hand (`TxStatus.data`): the transmitter's ids, not a client's.
pub fn status_pb(s: &DataStatus) -> pb::DataTxState {
    pb::DataTxState {
        id: s.id,
        state: state_pb(s.state) as i32,
        reason: s.reason.clone(),
        start_utc_ns: s.start.map(utc_of).unwrap_or(0),
        end_utc_ns: s.end.map(utc_of).unwrap_or(0),
        ..Default::default()
    }
}

impl DataSession {
    /// Hear of the transmitter's data transmissions (on binding a radio).
    pub fn listen(&self, engine: &Engine) {
        engine.tx.data_events.lock().push(self.tx.clone());
    }

    fn held_pb(&self, s: Option<&DataStatus>) -> Option<pb::DataTxState> {
        let h = self.held.as_ref()?;
        let p = h.stream.as_ref().map(Streamed::progress).unwrap_or_default();
        let p = if s.is_some_and(|s| s.state == DataState::Done) { p.all_sent() } else { p };
        Some(pb::DataTxState {
            pending: p.accepted - p.sent,
            sent_chars: p.sent,
            queued_samples: p.queued,
            frames_sent: p.frames_sent,
            frames: p.frames,
            rejected: h.rejected.clone(),
            id: h.client_id,
            state: state_pb(s.map_or(h.state, |s| s.state)) as i32,
            reason: s.map(|s| s.reason.clone()).unwrap_or_default(),
            sent: h.sent.clone(),
            start_utc_ns: s.and_then(|s| s.start).map(utc_of).unwrap_or(0),
            end_utc_ns: s.and_then(|s| s.end).map(utc_of).unwrap_or(0),
            encoder: h.encoder.clone(),
            dial_mhz: h.dial_mhz,
            audio_hz: h.audio_hz,
            receiver_id: h.receiver_id,
        })
    }

    /// The transmitter reported a change: ours, the client hears of it (the client's id).
    pub fn event(&mut self, s: DataStatus) -> Option<pb::DataTxState> {
        let h = self.held.as_mut().filter(|h| h.engine_id == s.id)?;
        h.state = s.state;
        let out = self.held_pb(Some(&s));
        if s.state.finished() {
            self.held = None;
        }
        out
    }

    /// JTTY's `DataTxUpdate`: a new Tx frequency for what follows, a request (refused: said, the over going on), or
    /// the end. A refusal is said once, in this reply: the page has one request in flight, so a refusal it hears is
    /// that one's (said again with a later state, after the page's next request, it would be taken for that one's).
    fn update_jtty(&mut self, u: &pb::DataTxUpdate) -> Option<pb::DataTxState> {
        let h = self.held.as_mut()?;
        let Some(Streamed::Jtty(st)) = &h.stream else { return None };
        let mut t = st.lock();
        h.rejected.clear();
        if u.audio_hz != 0.0 && u.audio_hz != t.0.f0() {
            if (crate::encoders::JTTY_LO_HZ..=crate::encoders::JTTY_HI_HZ).contains(&u.audio_hz) {
                t.0.set_f0(u.audio_hz);
                h.audio_hz = u.audio_hz;
            } else {
                h.rejected = format!(
                    "{:.0} Hz is outside {:.0}–{:.0} Hz",
                    u.audio_hz,
                    crate::encoders::JTTY_LO_HZ,
                    crate::encoders::JTTY_HI_HZ
                );
            }
        }
        if h.rejected.is_empty() {
            let text = if u.append.is_empty() { &u.text } else { &u.append };
            if !text.is_empty() {
                match t.0.push(text, u.r#final) {
                    Ok(_) => h.sent.push_str(text),
                    Err(e) => h.rejected = e,
                }
            }
            if u.end {
                t.0.end();
            }
        }
        drop(t);
        let out = self.held_pb(None);
        if let Some(h) = self.held.as_mut() {
            h.rejected.clear();
        }
        out
    }

    /// A slotted message's waveform, or (FST4W) the stream that makes it as it goes.
    fn render(
        &mut self,
        encoder: &str,
        text: &str,
        audio_hz: f32,
    ) -> Result<(crate::encoders::Rendered, Option<Stream>), String> {
        let Some(m) = fst4tx::mode(encoder) else {
            return Ok((self.enc.render(encoder, text, audio_hz)?, None));
        };
        let (r, wave) = fst4tx::render(&mut self.enc.fst4, m, text, audio_hz)?;
        let stream = wave.map(|wave| {
            let s: Arc<Mutex<dyn DataStream>> = Arc::new(Mutex::new(fst4tx::Beacon { wave, sent: r.sent.clone() }));
            Stream(s)
        });
        Ok((r, stream))
    }

    /// A streamed transmission's progress, when it has moved (the session's tick asks).
    pub fn tick(&mut self) -> Option<pb::DataTxState> {
        let h = self.held.as_mut()?;
        let now = h.stream.as_ref()?.progress();
        if now == h.told {
            return None;
        }
        h.told = now;
        let out = self.held_pb(None);
        if let Some(h) = self.held.as_mut() {
            h.rejected.clear();
        }
        out
    }

    /// `DataTx` for RTTY or PSK: its encoder made, fed the first of the text, on the air as soon as the transmitter keys.
    fn start_streamed(&mut self, engine: &Engine, m: pb::DataTx) -> Option<pb::DataTxState> {
        let id = m.id;
        let TextPlan { mut tx, low_hz, high_hz, envelope, mode, said } = match text_plan(&m) {
            Ok(p) => p,
            Err(e) => return Some(refused(id, e)),
        };
        if let Some(h) = &self.held
            && h.client_id != id
        {
            return Some(refused(id, "this session already has a data transmission (cancel it first)"));
        }
        let sent = tx.push(&m.text);
        let stream = Arc::new(Mutex::new(TextStream(tx, sent.clone())));
        let at = Instant::now() + DATA_LEAD + Duration::from_millis(50);
        let engine_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let label = if m.source.is_empty() { mode.to_string() } else { m.source.chars().take(40).collect() };
        tracing::info!("{label}: {said} at {:.3} kHz", m.dial_mhz as f64 / 1e6);
        let level_db = m.level_db.clamp(-40.0, 0.0);
        let dyn_stream: Arc<Mutex<dyn DataStream>> = stream.clone();
        let _ = engine.tx.cmd.send(TxCmd::Data(DataReq {
            id: engine_id,
            audio: Arc::new(Vec::new()),
            at,
            freq_hz: m.dial_mhz as f64 / 1e3,
            emission: Emission::Usb,
            low_hz,
            high_hz,
            level_db,
            label: label.clone(),
            mode: mode.into(),
            text: String::new(),
            stream: Some(Stream(dyn_stream)),
            envelope,
            drive: None,
        }));
        self.held = Some(Held {
            client_id: id,
            engine_id,
            encoder: m.encoder,
            dial_mhz: m.dial_mhz,
            audio_hz: m.audio_hz,
            receiver_id: m.receiver_id,
            at,
            level_db,
            label,
            sent,
            late_ms: 0,
            slot_ns: 0,
            state: DataState::Queued,
            stream: Some(Streamed::Text(stream)),
            told: Progress::default(),
            rejected: String::new(),
        });
        self.held_pb(None)
    }

    /// `DataTx` for JTTY: its transmitter made, the first request (`text`, `final`) queued, on the air as soon as the
    /// transmitter keys.
    fn start_jtty(&mut self, engine: &Engine, m: pb::DataTx) -> Option<pb::DataTxState> {
        let id = m.id;
        let (profile, low_hz, high_hz) =
            match crate::encoders::jtty_plan(m.options.iter().map(|(k, v)| (k.as_str(), v.as_str())), m.audio_hz) {
                Ok(p) => p,
                Err(e) => return Some(refused(id, e)),
            };
        if let Some(h) = &self.held
            && h.client_id != id
        {
            return Some(refused(id, "this session already has a data transmission (cancel it first)"));
        }
        let mut tx = jtty::tx::Tx::new(m.audio_hz, RATE, profile);
        let mut rejected = String::new();
        if !m.text.is_empty()
            && let Err(e) = tx.push(&m.text, m.r#final)
        {
            if !e.is_empty() {
                return Some(refused(id, e));
            }
            rejected = e;
        }
        let sent = if tx.accepted() > 0 { m.text.clone() } else { String::new() };
        let stream = Arc::new(Mutex::new(JttyStream(tx)));
        let at = Instant::now() + DATA_LEAD + Duration::from_millis(50);
        let engine_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let label = if m.source.is_empty() { "JTTY".to_string() } else { m.source.chars().take(40).collect() };
        tracing::info!(
            "{label}: {:.0} Hz at {:.3} kHz{}",
            m.audio_hz,
            m.dial_mhz as f64 / 1e6,
            match profile {
                jtty::Profile::Unknown => "",
                jtty::Profile::FieldDay => ", Field Day",
                jtty::Profile::RttyRoundup => ", RTTY Roundup",
            }
        );
        let level_db = m.level_db.clamp(-40.0, 0.0);
        let dyn_stream: Arc<Mutex<dyn DataStream>> = stream.clone();
        let _ = engine.tx.cmd.send(TxCmd::Data(DataReq {
            id: engine_id,
            audio: Arc::new(Vec::new()),
            at,
            freq_hz: m.dial_mhz as f64 / 1e3,
            emission: Emission::Usb,
            low_hz,
            high_hz,
            level_db,
            label: label.clone(),
            mode: "JTTY".into(),
            text: String::new(),
            stream: Some(Stream(dyn_stream)),
            // (4-GFSK, continuous phase within each segment, each segment ramped at its ends: a constant envelope but
            // for those ramps, as FT8's)
            envelope: Envelope::Constant,
            drive: None,
        }));
        self.held = Some(Held {
            client_id: id,
            engine_id,
            encoder: m.encoder,
            dial_mhz: m.dial_mhz,
            audio_hz: m.audio_hz,
            receiver_id: m.receiver_id,
            at,
            level_db,
            label,
            sent,
            late_ms: 0,
            slot_ns: 0,
            state: DataState::Queued,
            stream: Some(Streamed::Jtty(stream)),
            told: Progress::default(),
            rejected,
        });
        self.held_pb(None)
    }

    /// `DataTx` for SSTV: the picture made into its mode's waveform (and the callsign's ID after it), on the air as soon
    /// as the transmitter keys. Refused if it would outlast the transmit time-out, or the radio's own key-down limit.
    fn start_whole(&mut self, engine: &Engine, m: pb::DataTx) -> Option<pb::DataTxState> {
        let id = m.id;
        if let Some(k) = m.options.keys().find(|k| !["mode", "call", "lsb"].contains(&k.as_str())) {
            return Some(refused(id, format!("SSTV takes no option {k:?}")));
        }
        if let Some(h) = &self.held
            && h.client_id != id
        {
            return Some(refused(id, "this session already has a data transmission (cancel it first)"));
        }
        let opt = |k: &str| m.options.get(k).map(String::as_str).unwrap_or("");
        let lsb = opt("lsb") == "1";
        let (r, _) = match crate::encoders::render_sstv(&m.image, opt("mode"), opt("call"), lsb) {
            Ok(r) => r,
            Err(e) => return Some(refused(id, e)),
        };
        let secs = (r.audio.len() as f64 / RATE as f64 + DATA_LEAD.as_secs_f64()).ceil() as u32;
        if let Some(why) = too_long(engine, secs) {
            return Some(refused(id, why));
        }
        let at = Instant::now() + DATA_LEAD + Duration::from_millis(50);
        let engine_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let label = if m.source.is_empty() { "SSTV".to_string() } else { m.source.chars().take(40).collect() };
        tracing::info!(
            "{label}: {} ({secs} s) at {:.3} kHz{}",
            r.sent,
            m.dial_mhz as f64 / 1e6,
            if lsb { " LSB" } else { "" }
        );
        // (lower sideband: made on the upper, the carrier under the dial, the tones turned over)
        let carrier_hz = m.dial_mhz as f64 / 1e3 - if lsb { crate::encoders::SSTV_MIRROR_HZ } else { 0.0 };
        let level_db = m.level_db.clamp(-40.0, 0.0);
        let _ = engine.tx.cmd.send(TxCmd::Data(DataReq {
            id: engine_id,
            audio: Arc::new(r.audio),
            at,
            freq_hz: carrier_hz,
            emission: Emission::Usb,
            low_hz: r.low_hz,
            high_hz: r.high_hz,
            level_db,
            label: label.clone(),
            mode: "SSTV".into(),
            text: r.sent.clone(),
            stream: None,
            envelope: r.envelope,
            drive: None,
        }));
        self.held = Some(Held {
            client_id: id,
            engine_id,
            encoder: m.encoder,
            dial_mhz: m.dial_mhz,
            audio_hz: 0.0,
            receiver_id: m.receiver_id,
            at,
            level_db,
            label,
            sent: r.sent,
            late_ms: 0,
            slot_ns: 0,
            state: DataState::Queued,
            stream: None,
            told: Progress::default(),
            rejected: String::new(),
        });
        self.held_pb(None)
    }

    /// `DataTx`: rendered and queued, or refused (the reply then; otherwise the transmitter's events follow).
    pub fn start(&mut self, engine: &Engine, can_transmit: bool, m: pb::DataTx) -> Option<pb::DataTxState> {
        let id = m.id;
        if id == 0 {
            return Some(refused(0, "a data transmission needs an id"));
        }
        if !can_transmit {
            return Some(refused(id, "this radio is receive only"));
        }
        if !m.parts.is_empty() {
            return Some(refused(id, "several messages at once aren't supported yet"));
        }
        if m.dial_mhz <= 0 {
            return Some(refused(id, "no dial frequency"));
        }
        if m.encoder == "rtty" || m.encoder == "psk" {
            return self.start_streamed(engine, m);
        }
        if m.encoder == "sstv" {
            return self.start_whole(engine, m);
        }
        if m.encoder == "jtty" {
            return self.start_jtty(engine, m);
        }
        if !m.image.is_empty() {
            return Some(refused(id, format!("{} takes no picture", m.encoder)));
        }
        let js8 = crate::encoders::is_js8(&m.encoder);
        if let Some(o) = m.options.keys().next().filter(|_| !js8) {
            return Some(refused(id, format!("{} takes no option {o:?}", m.encoder)));
        }
        if let Some(h) = &self.held
            && h.client_id != id
            && !(m.replace == h.client_id && h.state == DataState::Queued)
        {
            return Some(refused(
                id,
                "this session already has a data transmission (cancel it, or replace a queued one)",
            ));
        }
        let fst4 = fst4tx::mode(&m.encoder);
        if let Some((_, p)) = fst4
            && let Some(why) = too_long(engine, (p.duration() + DATA_LEAD.as_secs_f64()).ceil() as u32)
        {
            return Some(refused(id, why));
        }
        let made = if js8 {
            let o = m.options.iter().map(|(k, v)| (k.as_str(), v.as_str()));
            crate::encoders::render_js8(&m.encoder, &m.text, o, m.audio_hz).map(|r| (r, None))
        } else {
            self.render(&m.encoder, &m.text, m.audio_hz)
        };
        let (r, stream) = match made {
            Ok(r) => r,
            Err(e) => return Some(refused(id, e)),
        };
        let now_ns = utc_now_ns();
        let period_ns = r.period_ms as i64 * 1_000_000;
        let slot_ns = match m.when {
            Some(pb::data_tx::When::SlotUtcNs(t)) => t,
            // (now: the slot we're in, part way into the message)
            _ => now_ns - now_ns.rem_euclid(period_ns),
        };
        if now_ns - slot_ns > r.late_ms as i64 * 1_000_000 {
            return Some(refused(
                id,
                format!("too late for that slot (more than {:.1} s into it)", r.late_ms as f64 / 1e3),
            ));
        }
        if slot_ns - now_ns > 60_000_000_000 {
            return Some(refused(id, "that slot is more than a minute away"));
        }
        // A queued one it replaces: dropped (the transmitter does that itself when the new one comes).
        if let Some(h) = self.held.take()
            && h.client_id != id
        {
            let _ = engine.tx.cmd.send(TxCmd::DataCancel { id: h.engine_id, now: false });
        }
        let at = signal_at(instant_of(slot_ns + r.start_ms as i64 * 1_000_000), Instant::now(), r.whole);
        let engine_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let label = if m.source.is_empty() { m.encoder.to_uppercase() } else { m.source.chars().take(40).collect() };
        tracing::info!("{label}: {:?} at {:.3} kHz + {:.0} Hz", r.sent, m.dial_mhz as f64 / 1e6, m.audio_hz);
        let level_db = m.level_db.clamp(-40.0, 0.0);
        let _ = engine.tx.cmd.send(TxCmd::Data(DataReq {
            id: engine_id,
            audio: Arc::new(r.audio),
            at,
            freq_hz: m.dial_mhz as f64 / 1e3,
            emission: Emission::Usb,
            low_hz: r.low_hz,
            high_hz: r.high_hz,
            level_db,
            label: label.clone(),
            mode: mode_name(&m.encoder),
            text: r.sent.clone(),
            stream,
            envelope: r.envelope,
            drive: None,
        }));
        self.held = Some(Held {
            client_id: id,
            engine_id,
            encoder: m.encoder,
            dial_mhz: m.dial_mhz,
            audio_hz: m.audio_hz,
            receiver_id: m.receiver_id,
            at,
            level_db,
            label,
            sent: r.sent,
            late_ms: r.late_ms,
            slot_ns,
            state: DataState::Queued,
            stream: None,
            told: Progress::default(),
            rejected: String::new(),
        });
        None
    }

    /// `DataTxUpdate`: a new message (or frequency) for the one in hand, at the same time: queued, swapped; on the
    /// air, carried on from where it is.
    pub fn update(&mut self, engine: &Engine, u: pb::DataTxUpdate) -> Option<pb::DataTxState> {
        let Some(h) = self.held.as_mut().filter(|h| h.client_id == u.id) else {
            return Some(refused(u.id, "no such data transmission"));
        };
        if matches!(h.stream, Some(Streamed::Jtty(_))) {
            return self.update_jtty(&u);
        }
        if let Some(Streamed::Text(st)) = &h.stream {
            // Streamed: more text (as it will go: what the mode can't send is dropped), or the end.
            let mut t = st.lock();
            if u.audio_hz != 0.0 && u.audio_hz != h.audio_hz {
                drop(t);
                return Some(refused(u.id, "a streamed transmission keeps its frequency"));
            }
            let more = t.0.push(if u.append.is_empty() { &u.text } else { &u.append });
            t.1.push_str(&more);
            if u.end {
                t.0.end();
            }
            drop(t);
            h.sent.push_str(&more);
            return self.held_pb(None);
        }
        let h = self.held.as_ref().unwrap();
        if h.encoder == "sstv" {
            return Some(refused(u.id, "a picture can't be changed once sent (cancel it and send another)"));
        }
        if crate::encoders::is_js8(&h.encoder) {
            return Some(refused(u.id, "a JS8 frame can't be changed once sent (cancel it and send another)"));
        }
        if !u.append.is_empty() || u.end {
            return Some(refused(u.id, format!("{} is slotted: send a new message instead", h.encoder)));
        }
        if u.text.is_empty() && u.audio_hz == 0.0 {
            return None;
        }
        if matches!(fst4tx::mode(&h.encoder), Some((true, _))) {
            return Some(refused(u.id, "a beacon can't be changed once sent (cancel it and send another)"));
        }
        if utc_now_ns() - h.slot_ns > h.late_ms as i64 * 1_000_000 {
            return Some(refused(u.id, "too late to change it in this slot"));
        }
        let (encoder, audio_hz) = (h.encoder.clone(), if u.audio_hz > 0.0 { u.audio_hz } else { h.audio_hz });
        let text = if u.text.is_empty() { None } else { Some(u.text) };
        // (no new text: the same message at a new frequency; its text as sent last)
        let text = text.unwrap_or_else(|| h.sent.clone());
        let (r, _) = match self.render(&encoder, &text, audio_hz) {
            Ok(r) => r,
            Err(e) => return Some(refused(u.id, e)),
        };
        let h = self.held.as_mut().unwrap();
        tracing::info!("{}: now {:?}", h.label, r.sent);
        let _ = engine.tx.cmd.send(TxCmd::Data(DataReq {
            id: h.engine_id,
            audio: Arc::new(r.audio),
            at: h.at,
            freq_hz: h.dial_mhz as f64 / 1e3,
            emission: Emission::Usb,
            low_hz: r.low_hz,
            high_hz: r.high_hz,
            level_db: h.level_db,
            label: h.label.clone(),
            mode: mode_name(&h.encoder),
            text: r.sent.clone(),
            stream: None,
            envelope: r.envelope,
            drive: None,
        }));
        h.sent = r.sent;
        h.audio_hz = audio_hz;
        self.held_pb(None)
    }

    /// `DataTxCancel`: this session's (id 0: whichever it has).
    pub fn cancel(&mut self, engine: &Engine, c: &pb::DataTxCancel) {
        if let Some(h) = self.held.as_ref().filter(|h| c.id == 0 || h.client_id == c.id) {
            let _ = engine.tx.cmd.send(TxCmd::DataCancel { id: h.engine_id, now: c.now });
        }
    }

    /// `DataTxCheck`: what the text would go out as.
    pub fn check(&self, c: &pb::DataTxCheck) -> pb::DataTxChecked {
        let mut r = if c.encoder == "sstv" {
            sstv_check(c)
        } else if c.encoder == "jtty" {
            match crate::encoders::jtty_profile(c.options.get("profile").map(String::as_str).unwrap_or("")) {
                Ok(p) => crate::encoders::jtty_check(&c.text, p, true),
                Err(e) => pb::DataTxChecked { error: e, ..Default::default() },
            }
        } else if crate::encoders::is_js8(&c.encoder) {
            crate::encoders::js8_check(&c.encoder, &c.text, c.options.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        } else if c.options.is_empty() || c.encoder == "rtty" || c.encoder == "psk" {
            self.enc.check(&c.encoder, &c.text)
        } else {
            pb::DataTxChecked { error: format!("{} takes no options", c.encoder), ..Default::default() }
        };
        r.id = c.id;
        r
    }

    /// The socket or the radio is going: anything of this session's stops now.
    pub fn stop(&mut self, engine: &Engine) {
        if let Some(h) = self.held.take() {
            let _ = engine.tx.cmd.send(TxCmd::DataCancel { id: h.engine_id, now: true });
        }
    }
}

/// When a slotted signal starts: at its place in the slot, though that has passed (the transmitter then starts part way
/// in), or, one that must go out whole, as soon as the transmitter can have it on the air if that's later.
fn signal_at(due: Instant, now: Instant, whole: bool) -> Instant {
    if whole { due.max(now + engine::tx::DATA_LEAD) } else { due }
}

/// What an SSTV mode and callsign would go out as (the picture aside): its mode's name and size, and how long.
fn sstv_check(c: &pb::DataTxCheck) -> pb::DataTxChecked {
    let opt = |k: &str| c.options.get(k).map(String::as_str).unwrap_or("");
    let Some(m) = sstv::modes::by_id(opt("mode")) else {
        return pb::DataTxChecked { error: format!("no SSTV mode {:?}", opt("mode")), ..Default::default() };
    };
    let call = opt("call").trim().to_ascii_uppercase();
    if !call.is_empty() && !sstv::fskid::valid_call(&call) {
        return pb::DataTxChecked { error: format!("{call:?} can't go as an FSK ID"), ..Default::default() };
    }
    let sent = format!(
        "{} {}×{}{}",
        m.name,
        m.width,
        m.height,
        if call.is_empty() { String::new() } else { format!(", ID {call}") }
    );
    pb::DataTxChecked { ok: true, sent, kind: format!("{:.0} s", m.duration_s()), ..Default::default() }
}

/// An encoder's mode as the TX log has it: "FT8", "FST4".
fn mode_name(encoder: &str) -> String {
    fst4tx::mode(encoder).map_or_else(|| encoder.to_uppercase(), |(wspr, _)| fst4tx::name(wspr).into())
}

/// The encoders' rate is the transmitter's.
const _: () = assert!(RATE == 48_000);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_signal_starts_part_way_in_or_goes_whole() {
        let (now, ms) = (Instant::now() + Duration::from_secs(5), Duration::from_millis);
        for whole in [false, true] {
            assert_eq!(signal_at(now + ms(300), now, whole), now + ms(300), "on time");
        }
        assert_eq!(signal_at(now - ms(100), now, false), now - ms(100));
        assert_eq!(signal_at(now - ms(100), now, true), now + ms(250));
        assert_eq!(signal_at(now + ms(100), now, true), now + ms(250));
    }

    /// At an over's end its last frame is still within the transmitter's lag: Done counts it sent all the same.
    #[test]
    fn a_finished_over_has_sent_all_it_took() {
        let mut t = JttyStream(jtty::tx::Tx::new(1500.0, 48_000, jtty::Profile::Unknown));
        t.set_lag(9_600);
        assert_eq!(t.0.push("M9PSY ", true), Ok(1));
        // (ended, as Send or PTT off ends it: the audio stops after the last frame)
        t.0.end();
        let mut buf = vec![0.0; 4_800];
        while t.0.fill(&mut buf) == buf.len() {}
        let st = Streamed::Jtty(Arc::new(Mutex::new(t)));
        let p = st.progress();
        assert!(p.sent < p.accepted, "the lag holds the last frame back: {p:?}");
        let p = p.all_sent();
        assert_eq!((p.sent, p.accepted, p.queued, p.frames_sent, p.frames), (6, 6, 0, 1, 1));
    }

    fn text_tx(encoder: &str, options: &[(&str, &str)]) -> pb::DataTx {
        pb::DataTx {
            id: 1,
            encoder: encoder.into(),
            dial_mhz: 14_070_000_000,
            audio_hz: 1_500.0,
            options: options.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_text_transmission_is_planned_by_its_encoder() {
        let r = text_plan(&text_tx("rtty", &[])).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            (r.mode, r.envelope, r.said.as_str()),
            ("RTTY", Envelope::Constant, "45.45 Bd, 170 Hz shift, mark 1500 Hz")
        );
        for (id, name) in [("psk31", "PSK31"), ("psk63", "PSK63"), ("qpsk31", "QPSK31")] {
            let p = text_plan(&text_tx("psk", &[("mode", id)])).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!((p.mode, p.envelope), (name, Envelope::Varying), "its peaks clear of the ALC");
        }
        assert!(text_plan(&text_tx("psk", &[("mode", "psk1000")])).is_err());
        assert!(text_plan(&text_tx("psk", &[("baud", "31")])).is_err());
        assert!(text_plan(&pb::DataTx { audio_hz: 5_000.0, ..text_tx("psk", &[]) }).is_err());
    }

    /// PSK's text as it's typed: what can't go is left out, the count and the TX log's text are what has gone.
    #[test]
    fn a_psk_over_counts_and_ends() {
        let p = text_plan(&text_tx("psk", &[("mode", "psk63")])).unwrap_or_else(|e| panic!("{e}"));
        let mut st = TextStream(p.tx, String::new());
        for (t, went) in [("Köln ", "Köln "), ("日本", ""), ("73", "73")] {
            let more = st.0.push(t);
            assert_eq!(more, went);
            st.1.push_str(&more);
        }
        let mut buf = vec![0.0; 4_800];
        for _ in 0..15 {
            assert_eq!(st.fill(&mut buf), buf.len());
        }
        let part = st.text();
        assert!("Köln 73".starts_with(&part) && !part.is_empty() && part.len() < 8, "{part:?}");
        st.0.end();
        assert_eq!(st.0.push("late"), "");
        let mut n = 0;
        while st.fill(&mut buf) == buf.len() {
            n += 1;
            assert!(n < 100, "it ends");
        }
        assert_eq!(st.text(), "Köln 73");
        let p = Streamed::Text(Arc::new(Mutex::new(st))).progress();
        assert_eq!((p.accepted, p.sent), (7, 7));
    }

    /// A refused request is said once, in the reply to it; the next tick's state and the next request's reply don't
    /// say it again (the page, one request in flight, would take it for that one's and reopen text that went).
    #[test]
    fn a_refusal_is_said_once() {
        let tx = jtty::tx::Tx::new(1500.0, 48_000, jtty::Profile::Unknown);
        let st = Arc::new(Mutex::new(JttyStream(tx)));
        let mut d = DataSession {
            held: Some(Held {
                client_id: 7,
                engine_id: 1,
                encoder: "jtty".into(),
                dial_mhz: 7_090_000,
                audio_hz: 1500.0,
                receiver_id: 0,
                at: Instant::now(),
                level_db: 0.0,
                label: "JTTY".into(),
                sent: String::new(),
                late_ms: 0,
                slot_ns: 0,
                state: DataState::OnAir,
                stream: Some(Streamed::Jtty(st.clone())),
                told: Progress::default(),
                rejected: String::new(),
            }),
            ..Default::default()
        };
        let up = |text: &str| pb::DataTxUpdate { id: 7, append: text.into(), ..Default::default() };
        let r = d.update_jtty(&up("HELLO ")).unwrap();
        assert_eq!((r.rejected.as_str(), r.pending + r.sent_chars), ("", 6));
        let big = "X".repeat(jtty::tx::MAX_REQUEST_TEXT + 1);
        let r = d.update_jtty(&up(&big)).unwrap();
        assert!(!r.rejected.is_empty());
        assert_eq!(r.pending + r.sent_chars, 6, "not taken");
        // the transmitter moves on: the tick's state doesn't say it again
        let mut buf = vec![0.0; 48_000];
        st.lock().0.fill(&mut buf);
        let t = d.tick().unwrap();
        assert_eq!(t.rejected, "");
        // nor does the next request's reply
        let r = d.update_jtty(&up("WORLD ")).unwrap();
        assert_eq!(r.rejected, "");
        // a Tx frequency out of range: refused, said once, nothing else of that update done
        let r = d
            .update_jtty(&pb::DataTxUpdate { id: 7, append: "MORE ".into(), audio_hz: 50.0, ..Default::default() })
            .unwrap();
        assert!(r.rejected.contains("outside"));
        assert_eq!(r.pending + r.sent_chars, 12);
        st.lock().0.fill(&mut buf);
        assert_eq!(d.tick().unwrap().rejected, "");
    }
}
