//! The RTTY receiver ([`rtty::rx`]) for the browser's worker (web/src/engine/decoders/rttyworker.ts), behind a plain C
//! ABI (no bindings generator): a receiver is a handle; samples go in through a buffer it owns; what it read comes out
//! as events in another, three u32s each.
//!
//! Events: `[1, char code point, quality ×1000]` a character; `[2, reverse (0/1), 0]` locked; `[3, 0, 0]` lost.
//! Status (`rtty_status`, six f64s): state (0 nothing, 1 a signal, 2 locked), the higher tone as tuned now (Hz),
//! signal to noise (dB), reverse (0/1), quality (0..1), the AFC's correction (Hz).

use rtty::rx::{Event, Polarity, Rx, RxSettings};

pub struct Handle {
    rx: Rx,
    input: Vec<f32>,
    events: Vec<u32>,
    status: [f64; 6],
}

fn settings(hi_hz: f64, shift: f64, baud: f64, polarity: u32, usos: u32, afc: u32) -> RxSettings {
    RxSettings {
        hi_hz,
        shift,
        baud,
        polarity: match polarity {
            1 => Polarity::Normal,
            2 => Polarity::Reverse,
            _ => Polarity::Auto,
        },
        usos: usos != 0,
        afc: afc != 0,
    }
}

/// A receiver for mono audio at `rate` (Hz); polarity 0 auto, 1 normal (the higher tone mark), 2 reverse.
#[unsafe(no_mangle)]
pub extern "C" fn rtty_new(
    rate: u32,
    hi_hz: f64,
    shift: f64,
    baud: f64,
    polarity: u32,
    usos: u32,
    afc: u32,
) -> *mut Handle {
    let rx = Rx::new(settings(hi_hz, shift, baud, polarity, usos, afc), rate);
    Box::into_raw(Box::new(Handle { rx, input: Vec::new(), events: Vec::new(), status: [0.0; 6] }))
}

/// # Safety
/// `h` from [`rtty_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rtty_free(h: *mut Handle) {
    if !h.is_null() {
        drop(unsafe { Box::from_raw(h) });
    }
}

/// New settings (a new speed or shift starts it afresh; anything else keeps its framing).
/// # Safety
/// `h` from [`rtty_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rtty_set(
    h: *mut Handle,
    hi_hz: f64,
    shift: f64,
    baud: f64,
    polarity: u32,
    usos: u32,
    afc: u32,
) {
    let h = unsafe { &mut *h };
    h.rx.set(settings(hi_hz, shift, baud, polarity, usos, afc));
}

/// Where to write `n` samples for [`rtty_feed`] (valid until the next call).
/// # Safety
/// `h` from [`rtty_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rtty_input(h: *mut Handle, n: usize) -> *mut f32 {
    let h = unsafe { &mut *h };
    h.input.resize(n, 0.0);
    h.input.as_mut_ptr()
}

/// The `n` samples written at [`rtty_input`] read; returns how many events (three u32s each, at [`rtty_events`]).
/// # Safety
/// `h` from [`rtty_new`], not yet freed; `n` no more than asked of [`rtty_input`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rtty_feed(h: *mut Handle, n: usize) -> usize {
    let h = unsafe { &mut *h };
    let n = n.min(h.input.len());
    let x = std::mem::take(&mut h.input);
    h.rx.process(&x[..n]);
    h.input = x;
    h.events.clear();
    for e in h.rx.take_events() {
        h.events.extend_from_slice(&match e {
            Event::Char(c, q) => [1, c as u32, (q.clamp(0.0, 1.0) * 1000.0) as u32],
            Event::Locked(rev) => [2, rev as u32, 0],
            Event::Unlocked => [3, 0, 0],
        });
    }
    h.events.len() / 3
}

/// # Safety
/// `h` from [`rtty_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rtty_events(h: *mut Handle) -> *const u32 {
    unsafe { (*h).events.as_ptr() }
}

/// The receiver's state now: six f64s (see the crate's notes).
/// # Safety
/// `h` from [`rtty_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rtty_status(h: *mut Handle) -> *const f64 {
    let h = unsafe { &mut *h };
    let r = &h.rx;
    h.status = [
        r.state() as f64,
        r.hi_now(),
        r.snr_db(),
        r.reverse() as u8 as f64,
        r.quality(),
        r.hi_now() - r.settings().hi_hz,
    ];
    h.status.as_ptr()
}

/// The higher tone of an RTTY pair (its shift) within `range` Hz of `near`, from the spectrum; NaN: none.
/// # Safety
/// `h` from [`rtty_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rtty_find(h: *mut Handle, near: f64, range: f64) -> f64 {
    unsafe { (*h).rx.find(near, range).unwrap_or(f64::NAN) }
}
