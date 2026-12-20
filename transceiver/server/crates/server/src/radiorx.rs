//! Receivers on another of the station's HL2s: a session with radio A puts a receiver on radio B, which the station
//! holds beside A (receive only, never transmitting; `station::take_receiver_radio`). The hold is shared with
//! diversity (B may be A's diversity partner too) and with the user's other sessions; it ends once nothing uses B, or
//! with A. The receiver runs on B's engine as any receiver does on A's, so every control (diversity included) works;
//! its views draw B's full band and zoom as the session radio's draw A's.

use engine::receivers::{AudioSink, ReceiverSpec};
use engine::{Engine, ViewSink, ViewSpec};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use wire::pb;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Live,
    Ended,
}

pub struct RadioRx {
    pub radio: u32,
    pub name: String,
    /// The session's radio it's beside.
    pub beside: u32,
    pub beside_name: String,
    pub phase: Phase,
    pub message: String,
    starting: Option<oneshot::Receiver<Result<Arc<Engine>, String>>>,
    tried: Instant,
    pub engine: Option<Arc<Engine>>,
    /// Its id on B's engine.
    eid: u32,
    spec: ReceiverSpec,
    sink: Arc<AudioSink>,
    /// Views drawing B (by the session's view id), applied once B runs.
    views: parking_lot::Mutex<BTreeMap<u32, (ViewSpec, Arc<ViewSink>)>>,
    /// Heard while the session's radio transmits.
    pub keep: bool,
    /// Muted now: the session's radio transmitting, and not heard through it (its audio silenced as it's sent).
    pub muted: bool,
    pub diversity_partner: bool,
    pub on_clock: bool,
    station: Arc<station::Station>,
    user: String,
    client: u64,
}

impl Drop for RadioRx {
    fn drop(&mut self) {
        if let Some(e) = self.engine.take() {
            e.delete_receiver(self.eid);
            for id in self.views.lock().keys() {
                e.delete_view(*id);
            }
        }
        self.station.release_receiver_radio(&self.user, self.client, self.radio);
    }
}

impl RadioRx {
    /// A receiver on radio `radio` beside the session's radio `beside` (which `user` holds), for session `client`:
    /// B taken in the background (starting a radio takes a moment).
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        station: &Arc<station::Station>,
        user: &str,
        client: u64,
        beside: u32,
        radio: u32,
        spec: ReceiverSpec,
        sink: Arc<AudioSink>,
        keep: bool,
    ) -> RadioRx {
        let radios = station.radios();
        let name_of = |id: u32| radios.iter().find(|r| r.id == id).map(|r| r.name.clone()).unwrap_or_default();
        let mut r = RadioRx {
            radio,
            name: name_of(radio),
            beside,
            beside_name: name_of(beside),
            phase: Phase::Starting,
            message: String::new(),
            starting: None,
            tried: Instant::now(),
            engine: None,
            // (its id on B's engine: from the ids every engine's receivers take, so none there has it)
            eid: crate::rx::NEXT_RX.fetch_add(1, Ordering::Relaxed) % 0xffff + 1,
            spec,
            sink,
            views: Default::default(),
            keep,
            muted: false,
            diversity_partner: false,
            on_clock: false,
            station: station.clone(),
            user: user.to_string(),
            client,
        };
        r.take();
        r
    }

    fn take(&mut self) {
        let (tx, rx) = oneshot::channel();
        let (st, u, c, a, b) = (self.station.clone(), self.user.clone(), self.client, self.beside, self.radio);
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(st.take_receiver_radio(&u, c, a, b).map_err(|e| e.to_string()));
        });
        self.starting = Some(rx);
        self.tried = Instant::now();
        self.phase = Phase::Starting;
        self.message.clear();
    }

    /// New settings (applied at once if B runs).
    pub fn set(&mut self, spec: ReceiverSpec, keep: bool) {
        self.keep = keep;
        self.spec = spec;
        if let Some(e) = self.engine.as_ref() {
            e.set_receiver(self.eid, self.spec.clone(), self.sink.clone());
        }
    }

    /// A view drawing B, or (None) not any more.
    pub fn set_view(&self, id: u32, v: Option<(ViewSpec, Arc<ViewSink>)>) {
        match v {
            Some((spec, sink)) => {
                if let Some(e) = self.engine.as_ref() {
                    e.set_view(id, spec.clone(), sink.clone());
                }
                self.views.lock().insert(id, (spec, sink));
            }
            None => {
                if self.views.lock().remove(&id).is_some()
                    && let Some(e) = self.engine.as_ref()
                {
                    e.delete_view(id);
                }
            }
        }
    }

    /// Five times a second: B started (or not), stopped, its hold's state; whether the page should hear of it.
    /// `keyed`: the session's radio transmitting (B's gain held, and its receivers muted unless kept).
    pub fn tick(&mut self, keyed: bool) -> bool {
        use tokio::sync::oneshot::error::TryRecvError;
        let before = (self.phase, self.message.clone(), self.diversity_partner, self.on_clock);
        let was_muted = self.muted;
        if let Some(rx) = self.starting.as_mut() {
            match rx.try_recv() {
                Ok(Ok(e)) => {
                    self.starting = None;
                    e.set_receiver(self.eid, self.spec.clone(), self.sink.clone());
                    for (id, (spec, sink)) in self.views.lock().iter() {
                        e.set_view(*id, spec.clone(), sink.clone());
                    }
                    self.engine = Some(e);
                    self.phase = Phase::Live;
                    self.message.clear();
                    tracing::info!("receiver on radio {} ({}) beside radio {}", self.radio, self.name, self.beside);
                }
                Ok(Err(why)) => {
                    self.starting = None;
                    self.phase = Phase::Ended;
                    self.message = why;
                }
                Err(TryRecvError::Closed) => {
                    self.starting = None;
                    self.phase = Phase::Ended;
                    self.message = "the radio didn't start".into();
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.engine.as_ref().is_some_and(|e| e.is_stopped()) {
            self.engine = None;
            self.phase = Phase::Ended;
            self.message = "the radio stopped".into();
        }
        // (tried again every 10 s while it can't be had)
        if self.phase == Phase::Ended && self.starting.is_none() && self.tried.elapsed() > Duration::from_secs(10) {
            self.take();
        }
        if let Some(e) = self.engine.as_ref() {
            e.set_nearby_tx(keyed);
        }
        self.muted = keyed && !self.keep;
        let entry = self.station.radios().into_iter().find(|r| r.id == self.radio);
        self.diversity_partner = entry.as_ref().is_some_and(|r| r.for_diversity && r.partner_of == Some(self.beside));
        self.on_clock = self.engine.is_some() && self.station.tuned_by(self.radio) == Some(self.beside);
        before.0 != self.phase
            || before.1 != self.message
            || before.2 != self.diversity_partner
            || before.3 != self.on_clock
            || was_muted != self.muted
    }

    pub fn state(&self) -> pb::RadioRxState {
        use pb::radio_rx_state::Phase as P;
        pb::RadioRxState {
            radio_id: self.radio,
            name: self.name.clone(),
            phase: match self.phase {
                Phase::Starting => P::Starting,
                Phase::Live => P::Live,
                Phase::Ended => P::Ended,
            } as i32,
            message: self.message.clone(),
            diversity_partner: self.diversity_partner,
            on_clock: self.on_clock,
            beside: self.beside_name.clone(),
            nearby_tx_muted: self.muted,
        }
    }
}
