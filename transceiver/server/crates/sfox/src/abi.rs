//! The decoder for the browser's worker (web/src/engine/decoders/sfoxworker.ts), behind a plain C ABI (no bindings
//! generator): a decoder is a handle; a period's samples and calls go in through a buffer it owns; what it read comes out
//! as text and numbers.
//!
//! `sfox_text`: a line a message, its kind's letter (C a CQ, H to a hound, T text), a tab and the message; the Fox's call
//! on the first line. `sfox_numbers`, five f64s: signal to noise (dB), frequency (Hz, 750 the nominal), DT (s), the
//! digital signature (0: none), and the text's length in bytes.

use crate::msg::Kind;
use crate::rx::Rx;

pub struct Handle {
    rx: Rx,
    input: Vec<f32>,
    text: Vec<u8>,
    numbers: [f64; 5],
}

#[unsafe(no_mangle)]
pub extern "C" fn sfox_new() -> *mut Handle {
    Box::into_raw(Box::new(Handle { rx: Rx::new(), input: Vec::new(), text: Vec::new(), numbers: [0.0; 5] }))
}

/// # Safety
/// `h` from [`sfox_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sfox_free(h: *mut Handle) {
    if !h.is_null() {
        drop(unsafe { Box::from_raw(h) });
    }
}

/// Where to write `n` samples for [`sfox_decode`] (valid until the next call).
/// # Safety
/// `h` from [`sfox_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sfox_input(h: *mut Handle, n: usize) -> *mut f32 {
    let h = unsafe { &mut *h };
    h.input.resize(n, 0.0);
    h.input.as_mut_ptr()
}

/// Where to write a call's `n` bytes for [`sfox_learn`].
/// # Safety
/// `h` from [`sfox_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sfox_call(h: *mut Handle, n: usize) -> *mut u8 {
    let h = unsafe { &mut *h };
    h.text.clear();
    h.text.resize(n, b' ');
    h.text.as_mut_ptr()
}

/// The call written at [`sfox_call`] remembered, for a hash that stands for it.
/// # Safety
/// `h` from [`sfox_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sfox_learn(h: *mut Handle) {
    let h = unsafe { &mut *h };
    let call = std::mem::take(&mut h.text);
    h.rx.learn(&String::from_utf8_lossy(&call));
}

/// The period written at [`sfox_input`] (12 kHz) read, the Fox within `tolerance` Hz of 750: 1 when there was one.
/// # Safety
/// `h` from [`sfox_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sfox_decode(h: *mut Handle, tolerance: f32) -> u32 {
    let h = unsafe { &mut *h };
    let Some(d) = h.rx.decode(&h.input, tolerance) else { return 0 };
    let mut t = d.frame.fox;
    for (kind, m) in &d.frame.messages {
        let k = match kind {
            Kind::Cq => 'C',
            Kind::Hound => 'H',
            Kind::Text => 'T',
        };
        t += &format!("\n{k}\t{m}");
    }
    h.text = t.into_bytes();
    h.numbers = [d.snr as f64, d.hz as f64, d.dt as f64, d.frame.signature as f64, h.text.len() as f64];
    1
}

/// # Safety
/// `h` from [`sfox_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sfox_text(h: *mut Handle) -> *const u8 {
    unsafe { (*h).text.as_ptr() }
}

/// # Safety
/// `h` from [`sfox_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sfox_numbers(h: *mut Handle) -> *const f64 {
    unsafe { (*h).numbers.as_ptr() }
}
