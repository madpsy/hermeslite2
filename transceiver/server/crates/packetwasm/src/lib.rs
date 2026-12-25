//! The packet receiver for the browser's worker (web/src/engine/decoders/packetworker.ts), behind a plain C ABI: a handle
//! is one receiver. Samples go in through a buffer it owns; what it read comes out as JSON (UTF-8) in another.
//!
//! Out ([`pkt_out`]): `[{"hex": "<the AX.25 frame, no FCS>", "how": "...", "at": <input samples>, "text": "<in words>"}]`.
//! Status ([`pkt_status`], two f64s): busy (0/1), how many constellation points [`pkt_points`] has (phase, size: f32s).

use packet::rx::{Emphasis, Receiver, Settings};
use packet::{Fx25, Il2p, Modem};

pub struct Handle {
    rx: Receiver,
    input: Vec<f32>,
    out: String,
    status: [f64; 2],
    points: Vec<f32>,
}

#[allow(clippy::too_many_arguments)]
fn settings(
    modem: u32,
    hz: f32,
    pairs: u32,
    pair_hz: u32,
    emphasis: u32,
    bit_recovery: u32,
    fx25: u32,
    il2p: u32,
    il2p_crc: u32,
    dcd_threshold: u32,
) -> Settings {
    Settings {
        hz: if hz.is_finite() { hz } else { 1700.0 },
        pairs: pairs.min(8) as u8,
        pair_hz: pair_hz.min(1000) as u16,
        emphasis: [Emphasis::None, Emphasis::Db6, Emphasis::Db12, Emphasis::All][emphasis.min(3) as usize],
        bit_recovery: bit_recovery != 0,
        fx25: [Fx25::Off, Fx25::Receive, Fx25::Both][fx25.min(2) as usize],
        il2p: [Il2p::Off, Il2p::Receive, Il2p::Both, Il2p::Only][il2p.min(3) as usize],
        il2p_crc: il2p_crc != 0,
        il2p_keep: il2p_crc == 2,
        dcd_threshold: dcd_threshold.min(1000) as u16,
        ..Settings::new(Modem::from_number(modem).unwrap_or(Modem::Afsk300))
    }
}

fn json(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The rate a modem takes its audio at, Hz.
#[unsafe(no_mangle)]
pub extern "C" fn pkt_rate(modem: u32) -> u32 {
    Modem::from_number(modem).map_or(0, |m| m.rate())
}

/// `il2p_crc`: 0 none expected, 1 expected and frames where it's wrong dropped, 2 expected and those kept ("BADCRC" in
/// their `how`).
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub extern "C" fn pkt_new(
    modem: u32,
    hz: f32,
    pairs: u32,
    pair_hz: u32,
    emphasis: u32,
    bit_recovery: u32,
    fx25: u32,
    il2p: u32,
    il2p_crc: u32,
    dcd_threshold: u32,
) -> *mut Handle {
    let s = settings(modem, hz, pairs, pair_hz, emphasis, bit_recovery, fx25, il2p, il2p_crc, dcd_threshold);
    Box::into_raw(Box::new(Handle {
        rx: Receiver::new(s),
        input: Vec::new(),
        out: String::new(),
        status: [0.0; 2],
        points: Vec::new(),
    }))
}

/// # Safety
/// `h` from [`pkt_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pkt_free(h: *mut Handle) {
    if !h.is_null() {
        drop(unsafe { Box::from_raw(h) });
    }
}

/// Where to write `n` samples for [`pkt_feed`] (valid until the next call).
/// # Safety
/// `h` from [`pkt_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pkt_input(h: *mut Handle, n: usize) -> *mut f32 {
    let h = unsafe { &mut *h };
    h.input.resize(n, 0.0);
    h.input.as_mut_ptr()
}

/// Takes the samples; the length of what it read ([`pkt_out`]), 0: nothing.
/// # Safety
/// `h` from [`pkt_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pkt_feed(h: *mut Handle) -> usize {
    let h = unsafe { &mut *h };
    h.rx.feed(&h.input);
    h.out.clear();
    for f in h.rx.take() {
        h.out.push(if h.out.is_empty() { '[' } else { ',' });
        h.out.push_str("{\"hex\":\"");
        for b in &f.data {
            h.out.push_str(&format!("{b:02x}"));
        }
        h.out.push_str(&format!("\",\"at\":{},\"how\":", f.at));
        json(&f.how, &mut h.out);
        h.out.push_str(",\"text\":");
        json(&packet::ax25::describe(&f.data), &mut h.out);
        h.out.push('}');
    }
    if !h.out.is_empty() {
        h.out.push(']');
    }
    h.out.len()
}

/// A frame of ours in words: the frame's `n` bytes written where [`pkt_input`] said (room for `n` floats), its text's
/// length back, the text (plain) at [`pkt_out`].
/// # Safety
/// `h` from [`pkt_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pkt_describe(h: *mut Handle, n: usize) -> usize {
    let h = unsafe { &mut *h };
    let n = n.min(h.input.len() * 4);
    let bytes = unsafe { std::slice::from_raw_parts(h.input.as_ptr() as *const u8, n) };
    h.out = packet::ax25::describe(bytes);
    h.out.len()
}

/// # Safety
/// `h` from [`pkt_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pkt_out(h: *mut Handle) -> *const u8 {
    unsafe { &*h }.out.as_ptr()
}

/// # Safety
/// `h` from [`pkt_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pkt_status(h: *mut Handle) -> *const f64 {
    let h = unsafe { &mut *h };
    h.status = [h.rx.busy() as u8 as f64, h.rx.points().len() as f64];
    h.status.as_ptr()
}

/// # Safety
/// `h` from [`pkt_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pkt_points(h: *mut Handle) -> *const f32 {
    let h = unsafe { &mut *h };
    h.points.clear();
    h.points.extend(h.rx.points().iter().flat_map(|p| [p.phase, p.mag]));
    h.points.as_ptr()
}

/// The `n` bytes written where [`pkt_input`] said.
fn given(h: &Handle, n: usize) -> &[u8] {
    let n = n.min(h.input.len() * 4);
    unsafe { std::slice::from_raw_parts(h.input.as_ptr() as *const u8, n) }
}

/// A frame's header in parts, for the list: the frame given as to [`pkt_describe`];
/// `{"from","to","via":[],"type","pid":n|null,"info"}` at [`pkt_out`], its length back (0: no valid header). The text:
/// UTF-8, or Latin-1 when it isn't.
/// # Safety
/// `h` from [`pkt_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pkt_parts(h: *mut Handle, n: usize) -> usize {
    let h = unsafe { &mut *h };
    let p = packet::ax25::parts(given(h, n));
    h.out.clear();
    if let Some(p) = p {
        h.out.push_str("{\"from\":");
        json(&p.from, &mut h.out);
        h.out.push_str(",\"to\":");
        json(&p.to, &mut h.out);
        h.out.push_str(",\"via\":[");
        for (i, v) in p.via.iter().enumerate() {
            if i > 0 {
                h.out.push(',');
            }
            json(v, &mut h.out);
        }
        h.out.push_str("],\"type\":");
        json(&p.kind, &mut h.out);
        match p.pid {
            Some(x) => h.out.push_str(&format!(",\"pid\":{x},\"info\":")),
            None => h.out.push_str(",\"pid\":null,\"info\":"),
        }
        match std::str::from_utf8(&p.info) {
            Ok(s) => json(s, &mut h.out),
            Err(_) => json(&p.info.iter().map(|&b| b as char).collect::<String>(), &mut h.out),
        }
        h.out.push('}');
    }
    h.out.len()
}

/// A UI frame of ours: "from\nto\nvia,via\ntext" (UTF-8) given as to [`pkt_describe`]; `{"hex":"…"}`, or why not
/// (`{"error":"…"}`), at [`pkt_out`], its length back.
/// # Safety
/// `h` from [`pkt_new`], not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pkt_ui(h: *mut Handle, n: usize) -> usize {
    let h = unsafe { &mut *h };
    let all = String::from_utf8_lossy(given(h, n)).into_owned();
    let mut it = all.splitn(4, '\n');
    let mut next = || it.next().unwrap_or("");
    let (from, to, via, text) = (next(), next(), next(), next());
    let via: Vec<&str> = via.split([',', ' ']).filter(|v| !v.is_empty()).collect();
    h.out.clear();
    match packet::ax25::ui(from, to, &via, text.as_bytes()) {
        Ok(f) => {
            h.out.push_str("{\"hex\":\"");
            for b in &f {
                h.out.push_str(&format!("{b:02x}"));
            }
            h.out.push_str("\"}");
        }
        Err(e) => {
            h.out.push_str("{\"error\":");
            json(&e, &mut h.out);
            h.out.push('}');
        }
    }
    h.out.len()
}
