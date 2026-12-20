//! Receivers for programs' I/Q (TCI's, HPSDR's slices): each owned by one, so the DDC cells can say whose.

use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Whose I/Q a receiver is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Tci,
    Hpsdr,
}

/// The receivers programs' I/Q uses, and whose.
static OWNERS: Mutex<BTreeMap<u32, Owner>> = Mutex::new(BTreeMap::new());

/// Whose I/Q receiver `id` is (None: a browser's).
pub fn owner(id: u32) -> Option<Owner> {
    OWNERS.lock().get(&id).copied()
}

/// I/Q's receiver: centred on `center`, its passband 90 % of the rate (the rest is the channel filter's skirt).
pub fn iq_spec(center: f64, rate: u32) -> engine::ReceiverSpec {
    let edge = 0.45 * rate as f64;
    engine::ReceiverSpec {
        freq_hz: center,
        mode: engine::Mode::Iq,
        low_hz: -edge,
        high_hz: edge,
        cw_pitch_hz: 0.0,
        agc: engine::AgcSpeed::Off,
        agc_tuning: Default::default(),
        eq_on: false,
        eq_graphic: false,
        eq: vec![],
        gain_db: 0.0,
        rate,
        nr: None,
        raw: false,
        squelch: None,
        squelch_hang_s: 0.5,
        nb: None,
        notches: Vec::new(),
        anf: false,
        apf: None,
        sam_sideband: 0,
        binaural: false,
        ctcss_hz: 0.0,
        cw_decode: false,
        adaptive: None,
        diversity: None,
        othr: None,
    }
}

/// A receiver on a radio for a program's I/Q; gone from the radio when dropped.
pub struct IqRx {
    pub engine: Arc<engine::Engine>,
    pub id: u32,
    pub sink: Arc<engine::AudioSink>,
    pub notify: Arc<tokio::sync::Notify>,
    pub center: f64,
    pub rate: u32,
}

impl IqRx {
    pub fn new(engine: Arc<engine::Engine>, owner: Owner, center: f64, rate: u32) -> IqRx {
        let id = engine.new_id(&crate::rx::NEXT_RX);
        let notify = Arc::new(tokio::sync::Notify::new());
        let sink = engine::AudioSink::new(notify.clone());
        OWNERS.lock().insert(id, owner);
        engine.set_receiver(id, iq_spec(center, rate), sink.clone());
        IqRx { engine, id, sink, notify, center, rate }
    }

    /// Moved (or a new rate), if it differs.
    pub fn retune(&mut self, center: f64, rate: u32) {
        if self.center != center || self.rate != rate {
            self.engine.set_receiver(self.id, iq_spec(center, rate), self.sink.clone());
            (self.center, self.rate) = (center, rate);
        }
    }
}

impl Drop for IqRx {
    fn drop(&mut self) {
        self.engine.delete_receiver(self.id);
        OWNERS.lock().remove(&self.id);
    }
}
