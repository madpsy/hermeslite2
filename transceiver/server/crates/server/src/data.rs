//! One `/ws/tx` session's data transmissions (`plans/transceiver-decoders.md` 4.2–4.4): `DataTx`, `DataTxUpdate`,
//! `DataTxCancel` and `DataTxCheck` in; `DataTxState` and `DataTxChecked` out. The encoders make the waveform here and
//! the transmitter places it in time (`engine::tx::DataReq`); this keeps the client's ids, the slot and the text.
//!
//! The server's rules, whatever the client does: one transmission per session at a time; a slotted one is a single
//! message (the client asks again for the next); a start later than the encoder allows is refused; the socket going
//! stops it.

use crate::encoders::{Encoders, RATE};
use engine::Engine;
use engine::tx::{DataReq, DataState, DataStatus, TxCmd};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use wire::pb;

/// The transmitter's ids for data transmissions: unique across sessions (the client's own are only its own).
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

/// UTC now, ns since the epoch.
pub fn utc_now_ns() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as i64).unwrap_or(0)
}

/// The instant a UTC time is (or was), by this machine's clock: the one receive audio's stamps come from.
pub fn instant_of(utc_ns: i64) -> Instant {
    let (now, now_ns) = (Instant::now(), utc_now_ns());
    let d = utc_ns - now_ns;
    if d >= 0 { now + Duration::from_nanos(d as u64) } else { now.checked_sub(Duration::from_nanos(d.unsigned_abs())).unwrap_or(now) }
}

/// The UTC time of an instant, ns.
pub fn utc_of(t: Instant) -> i64 {
    let (now, now_ns) = (Instant::now(), utc_now_ns());
    if t >= now { now_ns + (t - now).as_nanos() as i64 } else { now_ns - (now - t).as_nanos() as i64 }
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
        Some(pb::DataTxState {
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
            ..Default::default()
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

    fn render(&mut self, encoder: &str, text: &str, audio_hz: f32) -> Result<crate::encoders::Rendered, String> {
        self.enc.render(encoder, text, audio_hz)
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
        if let Some(o) = m.options.keys().next() {
            return Some(refused(id, format!("{} takes no option {o:?}", m.encoder)));
        }
        if let Some(h) = &self.held
            && h.client_id != id
            && !(m.replace == h.client_id && h.state == DataState::Queued)
        {
            return Some(refused(id, "this session already has a data transmission (cancel it, or replace a queued one)"));
        }
        if m.dial_mhz <= 0 {
            return Some(refused(id, "no dial frequency"));
        }
        let r = match self.render(&m.encoder, &m.text, m.audio_hz) {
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
            return Some(refused(id, format!("too late for that slot (more than {:.1} s into it)", r.late_ms as f64 / 1e3)));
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
        let at = instant_of(slot_ns + r.start_ms as i64 * 1_000_000);
        let engine_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let label = if m.source.is_empty() { m.encoder.to_uppercase() } else { m.source.chars().take(40).collect() };
        tracing::info!("{label}: {:?} at {:.3} kHz + {:.0} Hz", r.sent, m.dial_mhz as f64 / 1e6, m.audio_hz);
        let level_db = m.level_db.clamp(-40.0, 0.0);
        let _ = engine.tx.cmd.send(TxCmd::Data(DataReq {
            id: engine_id,
            audio: Arc::new(r.audio),
            at,
            freq_hz: m.dial_mhz as f64 / 1e3,
            low_hz: r.low_hz,
            high_hz: r.high_hz,
            level_db,
            label: label.clone(),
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
        });
        None
    }

    /// `DataTxUpdate`: a new message (or frequency) for the one in hand, at the same time: queued, swapped; on the
    /// air, carried on from where it is.
    pub fn update(&mut self, engine: &Engine, u: pb::DataTxUpdate) -> Option<pb::DataTxState> {
        let Some(h) = self.held.as_ref().filter(|h| h.client_id == u.id) else {
            return Some(refused(u.id, "no such data transmission"));
        };
        if !u.append.is_empty() || u.end {
            return Some(refused(u.id, format!("{} is slotted: send a new message instead", h.encoder)));
        }
        if u.text.is_empty() && u.audio_hz == 0.0 {
            return None;
        }
        if utc_now_ns() - h.slot_ns > h.late_ms as i64 * 1_000_000 {
            return Some(refused(u.id, "too late to change it in this slot"));
        }
        let (encoder, audio_hz) = (h.encoder.clone(), if u.audio_hz > 0.0 { u.audio_hz } else { h.audio_hz });
        let text = if u.text.is_empty() { None } else { Some(u.text) };
        // (no new text: the same message at a new frequency; its text as sent last)
        let text = text.unwrap_or_else(|| h.sent.clone());
        let r = match self.render(&encoder, &text, audio_hz) {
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
            low_hz: r.low_hz,
            high_hz: r.high_hz,
            level_db: h.level_db,
            label: h.label.clone(),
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
        let mut r = if c.options.is_empty() {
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

/// The encoders' rate is the transmitter's.
const _: () = assert!(RATE == 48_000);
