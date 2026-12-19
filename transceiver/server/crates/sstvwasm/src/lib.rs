//! The SSTV receiver ([`sstv::live`]) for the browser's worker (web/src/engine/decoders/sstvworker.ts), behind a plain
//! C ABI (no bindings generator): a receiver is a handle; samples go in through a buffer it owns; what happened comes
//! out as events, each a JSON text (and a kept picture's pixels beside it).
//!
//! Events (`sstv_event`): `{"t":"msg","text":…}` the status line; `{"t":"pic","seq":…,"mode":id,"name":…,"partial":…,
//! "w":…,"h":…,"vis":…,"lines":…,"total":…,"syncs":…,"offset":…,"ppm":…,"snr":…|null,"start":…,"meta":…}` a picture
//! kept (its RGB at `sstv_event_pixels`); `{"t":"call","call":…,"seq":…|null}` an FSK ID (the picture it belongs to).
//! Status (`sstv_status`, twelve f64s): state (0 idle, 1 receiving), the mode's index (-1 none), VIS, offset (Hz),
//! lines, of lines, syncs, clock (ppm), S/N (dB, NaN unknown), the picture's generation, its width, its height.

use sstv::live::{Event, Live, State};
use sstv::modes::{self, MODES};

pub struct Handle {
    live: Live,
    input: Vec<f32>,
    events: Vec<(String, Vec<u8>)>,
    status: [f64; 12],
    rgba: Vec<u8>,
    text: String,
}

/// A JSON string.
fn js(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// A JSON number (NaN, infinite: null).
fn jn(v: f64) -> String {
    if v.is_finite() { format!("{v}") } else { "null".into() }
}

/// An event as its JSON and pixels.
pub fn event_json(e: Event) -> (String, Vec<u8>) {
    match e {
        Event::Message(m) => (format!("{{\"t\":\"msg\",\"text\":{}}}", js(&m)), Vec::new()),
        Event::Call { call, picture } => (
            format!(
                "{{\"t\":\"call\",\"call\":{},\"seq\":{}}}",
                js(&call),
                picture.map_or("null".into(), |s| s.to_string())
            ),
            Vec::new(),
        ),
        Event::Picture(p) => {
            let s = &p.status;
            let j = format!(
                "{{\"t\":\"pic\",\"seq\":{},\"mode\":{},\"name\":{},\"partial\":{},\"w\":{},\"h\":{},\"vis\":{},\"lines\":{},\"total\":{},\"syncs\":{},\"offset\":{},\"ppm\":{},\"snr\":{},\"start\":{},\"meta\":{}}}",
                p.seq,
                js(p.mode.id),
                js(p.mode.name),
                p.partial,
                p.image.w,
                p.image.h,
                s.vis,
                s.lines,
                s.lines_total,
                s.syncs,
                jn(s.offset),
                jn(s.clock_ppm),
                jn(s.snr),
                p.start,
                js(&p.meta)
            );
            (j, p.image.px)
        }
    }
}

/// Every mode: `[{"id","name","w","h","secs","narrow","bw"}, …]`.
pub fn modes_json() -> String {
    let v: Vec<String> = MODES
        .iter()
        .map(|m| {
            format!(
                "{{\"id\":{},\"name\":{},\"w\":{},\"h\":{},\"secs\":{},\"narrow\":{},\"bw\":{}}}",
                js(m.id),
                js(m.name),
                m.width,
                m.height,
                jn((m.duration_s() * 10.0).round() / 10.0),
                m.is_narrow(),
                m.is_bw()
            )
        })
        .collect();
    format!("[{}]", v.join(","))
}

/// A receiver for mono audio at `rate` (Hz).
#[unsafe(no_mangle)]
pub extern "C" fn sstv_new(rate: u32) -> *mut Handle {
    Box::into_raw(Box::new(Handle {
        live: Live::new(rate as f64),
        input: Vec::new(),
        events: Vec::new(),
        status: [0.0; 12],
        rgba: Vec::new(),
        text: String::new(),
    }))
}

/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_free(h: *mut Handle) {
    if !h.is_null() {
        drop(unsafe { Box::from_raw(h) });
    }
}

/// Where to write `n` samples for [`sstv_feed`] (valid until the next call).
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_input(h: *mut Handle, n: usize) -> *mut f32 {
    let h = unsafe { &mut *h };
    h.input.resize(n, 0.0);
    h.input.as_mut_ptr()
}

/// The `n` samples written at [`sstv_input`] decoded; returns how many events there are ([`sstv_event`]).
/// # Safety
/// `h` from [`sstv_new`], not yet freed; `n` no more than asked of [`sstv_input`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_feed(h: *mut Handle, n: usize) -> usize {
    let h = unsafe { &mut *h };
    let n = n.min(h.input.len());
    let x = std::mem::take(&mut h.input);
    h.live.push(&x[..n]);
    h.input = x;
    h.events = h.live.take_events().into_iter().map(event_json).collect();
    h.events.len()
}

/// Event `i`'s JSON (UTF-8, its length at [`sstv_event_len`]).
/// # Safety
/// `h` from [`sstv_new`], not yet freed; `i` under what [`sstv_feed`] returned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_event(h: *mut Handle, i: usize) -> *const u8 {
    let h = unsafe { &*h };
    h.events[i].0.as_ptr()
}

/// # Safety
/// As [`sstv_event`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_event_len(h: *mut Handle, i: usize) -> usize {
    let h = unsafe { &*h };
    h.events[i].0.len()
}

/// A kept picture's RGB (w × h × 3 bytes; nothing for other events).
/// # Safety
/// As [`sstv_event`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_event_pixels(h: *mut Handle, i: usize) -> *const u8 {
    let h = unsafe { &*h };
    h.events[i].1.as_ptr()
}

/// The receiver's state now: twelve f64s (see the crate's notes).
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_status(h: *mut Handle) -> *const f64 {
    let h = unsafe { &mut *h };
    let s = h.live.status();
    let (gen_, img) = h.live.picture();
    h.status = [
        if s.state == State::Rx { 1.0 } else { 0.0 },
        s.mode.map_or(-1.0, |m| modes::index(m) as f64),
        s.vis as f64,
        s.offset,
        s.lines as f64,
        s.lines_total as f64,
        s.syncs as f64,
        s.clock_ppm,
        s.snr,
        gen_ as f64,
        img.map_or(0.0, |i| i.w as f64),
        img.map_or(0.0, |i| i.h as f64),
    ];
    h.status.as_ptr()
}

/// The picture shown (coming in, or the last) as RGBA, its size in the status; null if none yet.
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_picture(h: *mut Handle) -> *const u8 {
    let h = unsafe { &mut *h };
    let Some(img) = h.live.picture().1 else { return std::ptr::null() };
    h.rgba.clear();
    h.rgba.reserve(img.w * img.h * 4);
    for p in img.px.chunks(3) {
        h.rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
    }
    h.rgba.as_ptr()
}

/// The status line's text (UTF-8, its length at [`sstv_text_len`]).
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_message(h: *mut Handle) -> *const u8 {
    let h = unsafe { &mut *h };
    h.text = h.live.message().to_string();
    h.text.as_ptr()
}

/// The length of the text [`sstv_message`] or [`sstv_modes`] gave last.
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_text_len(h: *mut Handle) -> usize {
    let h = unsafe { &*h };
    h.text.len()
}

/// Every mode, as JSON (see [`modes_json`]); its length at [`sstv_text_len`].
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_modes(h: *mut Handle) -> *const u8 {
    let h = unsafe { &mut *h };
    h.text = modes_json();
    h.text.as_ptr()
}

/// A mode to receive without a VIS, by its index (-1: the VIS, or recognised from the syncs).
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_set_force(h: *mut Handle, mode: i32) {
    let h = unsafe { &mut *h };
    h.live.set_force(if mode < 0 { None } else { modes::at(mode as usize) });
}

/// QRM speck removal on (1) or off (0).
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_set_nr(h: *mut Handle, on: u32) {
    unsafe { (*h).live.set_nr(on != 0) }
}

/// The picture coming in finished and kept now (at the next feed).
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_stop(h: *mut Handle) {
    unsafe { (*h).live.stop() }
}

/// A new stream (a retune): the next feed starts afresh (a picture coming in is kept).
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_reset(h: *mut Handle) {
    unsafe { (*h).live.reset() }
}

/// Transmitting (1): the audio isn't decoded.
/// # Safety
/// `h` from [`sstv_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sstv_mute(h: *mut Handle, on: u32) {
    unsafe { (*h).live.mute(on != 0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sstv::tx::{self, TxOpts};

    #[test]
    fn a_picture_comes_out_through_the_abi() {
        let fs = 12000u32;
        let m = modes::by_id("r36").unwrap();
        let mut x = vec![0f32; 6000];
        x.extend(tx::encode(m, &sstv::Image::new(m.width, m.height), &TxOpts { fs: fs as f64, ..TxOpts::default() }));
        x.extend(sstv::fskid::tx("G4ABC", fs as f64, 1500.0));
        x.extend(vec![0f32; 24000]);
        let h = sstv_new(fs);
        let mut events = Vec::new();
        let mut rx = false;
        unsafe {
            for c in x.chunks(1200) {
                let p = sstv_input(h, c.len());
                std::slice::from_raw_parts_mut(p, c.len()).copy_from_slice(c);
                let n = sstv_feed(h, c.len());
                for i in 0..n {
                    let j = std::str::from_utf8(std::slice::from_raw_parts(sstv_event(h, i), sstv_event_len(h, i)))
                        .unwrap()
                        .to_string();
                    if j.contains("\"t\":\"pic\"") {
                        let px = std::slice::from_raw_parts(sstv_event_pixels(h, i), 320 * 240 * 3);
                        let mean = px.iter().map(|&v| v as f64).sum::<f64>() / px.len() as f64;
                        assert!(mean < 8.0, "a black picture: {mean}");
                    }
                    events.push(j);
                }
                let s = std::slice::from_raw_parts(sstv_status(h), 12);
                rx |= s[0] == 1.0 && s[1] == modes::index(m) as f64 && s[10] == 320.0;
            }
            assert!(!sstv_picture(h).is_null());
            let msg =
                std::str::from_utf8(std::slice::from_raw_parts(sstv_message(h), sstv_text_len(h))).unwrap().to_string();
            assert_eq!(msg, "FSK ID: G4ABC");
            sstv_free(h);
        }
        assert!(rx);
        assert!(events.iter().any(|e| e.starts_with("{\"t\":\"pic\",\"seq\":1,\"mode\":\"r36\",\"name\":\"Robot 36\",\"partial\":false,\"w\":320,\"h\":240,\"vis\":8,\"lines\":120,\"total\":120,")), "{events:?}");
        assert!(events.contains(&"{\"t\":\"call\",\"call\":\"G4ABC\",\"seq\":1}".to_string()), "{events:?}");
        assert!(
            events.contains(&"{\"t\":\"msg\",\"text\":\"VIS 8: Robot 36, tuning offset +0 Hz\"}".to_string())
                || events.iter().any(|e| e.contains("VIS 8: Robot 36"))
        );
    }

    #[test]
    fn the_modes_list_is_json() {
        let j = modes_json();
        assert!(j.starts_with(
            "[{\"id\":\"r36\",\"name\":\"Robot 36\",\"w\":320,\"h\":240,\"secs\":36,\"narrow\":false,\"bw\":false},"
        ));
        assert_eq!(j.matches("\"id\"").count(), MODES.len());
        assert_eq!(js("a\"b\\c\n\u{1}"), "\"a\\\"b\\\\c\\n\\u0001\"");
        assert_eq!(jn(f64::NAN), "null");
    }

    #[test]
    fn the_pages_list_of_modes_is_this() {
        // (web/src/engine/decoders/spec.ts: SSTV_MODES, the modes a page offers to send or force)
        let spec =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../web/src/engine/decoders/spec.ts"))
                .unwrap();
        let list = spec.split("export const SSTV_MODES = [").nth(1).unwrap().split("];").next().unwrap();
        let ids: Vec<&str> = list.split(',').map(|s| s.trim().trim_matches('\'')).filter(|s| !s.is_empty()).collect();
        assert_eq!(ids, MODES.iter().map(|m| m.id).collect::<Vec<_>>());
    }
}
