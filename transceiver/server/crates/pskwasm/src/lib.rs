//! The PSK receivers for the browser's worker (web/src/engine/decoders/pskworker.ts), behind a plain C ABI (no
//! bindings generator): a handle is one passband's: the receiver for the signal being worked ([`psk::rx`]), and the
//! watch over all the others ([`psk::band`]). Samples go in through a buffer it owns; what they read comes out as
//! events in another, four u32s each.
//!
//! Events: `[who, 1, char code point, how sure ×1000]` a character; `[who, 2, reverse (0/1), 0]` reading;
//! `[who, 3, 0, 0]` lost; `[who, 4, mode, 0]` a signal found (or read afresh, in another mode); `[who, 5, 0, 0]` one
//! gone. `who`: 0 the receiver, else the signal's number. Modes: 0 PSK31, 1 PSK63, 2 QPSK31.
//! Status (`psk_status`, nine f64s): state (0 nothing, 1 a steady signal, 2 reading), its middle as tuned now (Hz),
//! signal to noise (dB), reverse (0/1), quality (0..1), IMD (dB; NaN: not measured), whether that's only the least it
//! can be (0/1), the mode it's really in (−1: as set), the mode of what [`psk_find`] last
//! found (−1: not known).
//! The signals (`psk_signals`, eight f64s each): number, Hz, signal to noise (dB), state, mode, reverse (0/1), IMD (as
//! above), its limit (0/1).

use psk::Mode;
use psk::band::{Band, Heard};
use psk::rx::{Event, Rx, RxSettings, Sense, Squelch};

/// The passband watched, Hz.
const LO: f64 = 150.0;
const HI: f64 = 3150.0;

pub struct Handle {
    rate: u32,
    rx: Rx,
    band: Band,
    input: Vec<f32>,
    events: Vec<u32>,
    status: [f64; 9],
    signals: Vec<f64>,
}

impl Handle {
    fn heard(&mut self, who: u32, e: Event) {
        self.events.extend_from_slice(&match e {
            Event::Char(c, q) => [who, 1, c as u32, (q.clamp(0.0, 1.0) * 1000.0) as u32],
            Event::Locked(rev) => [who, 2, rev as u32, 0],
            Event::Unlocked => [who, 3, 0, 0],
        });
    }

    fn gather(&mut self) {
        for e in self.rx.take_events() {
            self.heard(0, e);
        }
        for (id, h) in self.band.take() {
            match h {
                Heard::Rx(e) => self.heard(id, e),
                Heard::Found(m) => self.events.extend_from_slice(&[id, 4, number(m), 0]),
                Heard::Gone => self.events.extend_from_slice(&[id, 5, 0, 0]),
            }
        }
    }
}

fn number(m: Mode) -> u32 {
    Mode::ALL.iter().position(|&x| x == m).unwrap_or(0) as u32
}

fn settings(mode: u32, hz: f64, sense: u32, afc: u32, squelch: u32) -> RxSettings {
    RxSettings {
        mode: Mode::ALL[mode.min(2) as usize],
        hz: if hz.is_finite() { hz.clamp(50.0, 5000.0) } else { 1000.0 },
        sense: match sense {
            1 => Sense::Normal,
            2 => Sense::Reverse,
            _ => Sense::Auto,
        },
        afc: afc != 0,
        squelch: match squelch {
            0 => Squelch::Open,
            2 => Squelch::Tight,
            _ => Squelch::Normal,
        },
    }
}

/// For mono audio at `rate` (Hz, 12000); `sense` 0 auto, 1 normal, 2 reverse; `squelch` 0 open, 1 normal, 2 tight.
#[unsafe(no_mangle)]
pub extern "C" fn psk_new(rate: u32, mode: u32, hz: f64, sense: u32, afc: u32, squelch: u32) -> *mut Handle {
    let rx = Rx::new(settings(mode, hz, sense, afc, squelch), rate);
    Box::into_raw(Box::new(Handle {
        rate,
        rx,
        band: Band::new(rate, LO, HI),
        input: Vec::new(),
        events: Vec::new(),
        status: [0.0; 9],
        signals: Vec::new(),
    }))
}

/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_free(h: *mut Handle) {
    if !h.is_null() {
        drop(unsafe { Box::from_raw(h) });
    }
}

/// The receiver's settings. Somewhere else, or another mode, reads the last `seconds` there first; returns how many
/// events that gave.
/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_set(
    h: *mut Handle,
    mode: u32,
    hz: f64,
    sense: u32,
    afc: u32,
    squelch: u32,
    seconds: u32,
) -> usize {
    let h = unsafe { &mut *h };
    let set = settings(mode, hz, sense, afc, squelch);
    let was = *h.rx.settings();
    h.events.clear();
    if set.mode != was.mode || (set.hz - was.hz).abs() > 1.0 {
        h.rx = Rx::new(set, h.rate);
        h.band.replay(&mut h.rx, seconds as usize);
    } else {
        h.rx.set(set);
    }
    h.gather();
    h.events.len() / 4
}

/// The receiver goes on from signal `id`, exactly as that's being read (`hz`: where that was said to be); 0: there's none such now.
/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_pick(h: *mut Handle, id: u32, hz: f64, sense: u32, afc: u32, squelch: u32) -> u32 {
    let h = unsafe { &mut *h };
    let Some(s) = h.band.signals().iter().find(|s| s.id == id && s.read) else { return 0 };
    let mut rx = s.rx.clone();
    rx.settle(settings(number(rx.settings().mode), hz, sense, afc, squelch));
    h.rx = rx;
    1
}

/// Where to write `n` samples for [`psk_feed`] (valid until the next call).
/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_input(h: *mut Handle, n: usize) -> *mut f32 {
    let h = unsafe { &mut *h };
    h.input.resize(n, 0.0);
    h.input.as_mut_ptr()
}

/// The `n` samples written at [`psk_input`] read; returns how many events (four u32s
/// each, at [`psk_events`]).
/// # Safety
/// `h` from [`psk_new`], not yet freed; `n` no more than asked of [`psk_input`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_feed(h: *mut Handle, n: usize) -> usize {
    let h = unsafe { &mut *h };
    let n = n.min(h.input.len());
    let x = std::mem::take(&mut h.input);
    h.rx.process(&x[..n]);
    h.band.process(&x[..n]);
    h.input = x;
    h.events.clear();
    h.gather();
    h.events.len() / 4
}

/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_events(h: *mut Handle) -> *const u32 {
    unsafe { (*h).events.as_ptr() }
}

/// The receiver's state now: nine f64s (see the crate's notes).
/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_status(h: *mut Handle) -> *const f64 {
    let h = unsafe { &mut *h };
    let r = &h.rx;
    let imd = r.imd();
    h.status = [
        r.state() as f64,
        r.hz(),
        r.snr_db(),
        r.reverse() as u8 as f64,
        r.quality(),
        imd.map_or(f64::NAN, |i| i.db),
        imd.is_some_and(|i| i.at_best) as u8 as f64,
        r.really().map_or(-1.0, |m| number(m) as f64),
        h.status[8],
    ];
    h.status.as_ptr()
}

/// The signals that have been read: how many (eight f64s each, at [`psk_signals`]; see the crate's notes).
/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_count(h: *mut Handle) -> usize {
    let h = unsafe { &mut *h };
    h.signals.clear();
    for s in h.band.signals().iter().filter(|s| s.read) {
        let r = &s.rx;
        let imd = r.imd();
        h.signals.extend_from_slice(&[
            s.id as f64,
            r.hz(),
            r.snr_db(),
            r.state() as f64,
            number(r.settings().mode) as f64,
            r.reverse() as u8 as f64,
            imd.map_or(f64::NAN, |i| i.db),
            imd.is_some_and(|i| i.at_best) as u8 as f64,
        ]);
    }
    h.signals.len() / 8
}

/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_signals(h: *mut Handle) -> *const f64 {
    unsafe { (*h).signals.as_ptr() }
}

/// The PSK signal nearest `near`, within `range` Hz: its middle, Hz (NaN: none); its mode is in the status's last
/// place.
/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_find(h: *mut Handle, near: f64, range: f64) -> f64 {
    let h = unsafe { &mut *h };
    let found = h.band.find(near, range);
    h.status[8] = found.and_then(|f| f.1).map_or(-1.0, |m| number(m) as f64);
    found.map_or(f64::NAN, |f| f.0)
}

/// Another frequency on the dial: every signal forgotten, and the audio kept.
/// # Safety
/// `h` from [`psk_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn psk_reset(h: *mut Handle) {
    let h = unsafe { &mut *h };
    h.rx = Rx::new(*h.rx.settings(), h.rate);
    h.band = Band::new(h.rate, LO, HI);
    h.events.clear();
}
