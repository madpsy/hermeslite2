//! The server's encoders: text in, the transmitter's waveform out (`plans/transceiver-decoders.md` section 4). The
//! browser sends a message and a time; the signal is made here, on the radio's clock, never from the browser's audio.
//!
//! Slotted encoders (FT8, FT4, FT2, WSPR, FST4, FST4W, JS8) make one whole message (JS8: one frame of it) for a UTC slot. Streamed ones (RTTY, PSK, JTTY) are fed text as
//! it's typed and make the waveform as it goes (`data.rs`).
//!
//! Each declares its signal's envelope (`Envelope`): a constant one goes out at the radio's full power, a moving
//! one (PSK, multi-tone, OFDM) 1.5 dB under it, its peaks kept clear of the ALC. A new encoder must say which, and
//! why, beside it.

use engine::tx::Envelope;
use wire::pb;

/// The transmitter's audio rate.
pub const RATE: u32 = 48_000;

/// The encoders this server has, as `TxStatus.encoders` lists them.
pub fn infos() -> Vec<pb::EncoderInfo> {
    let mut v: Vec<pb::EncoderInfo> = [ft::Mode::Ft8, ft::Mode::Ft4].into_iter().map(ft_info).collect();
    v.push(wspr_info());
    v.push(rtty_info());
    v.push(sstv_info());
    v.push(jtty_info());
    v.push(psk_info());
    v.extend(crate::fst4tx::infos());
    v.push(ft2_info());
    v.extend(js8::Speed::ALL.map(js8_info));
    v
}

/// JS8 (JS8Call's keyboard mode), an encoder for each speed ("js8-slow", "js8-normal", "js8-fast", "js8-turbo",
/// "js8-ultra"): slotted, one frame a transmission, `audio_hz` its lowest tone. A line of text is as many frames as it
/// needs: `DataTxCheck` (options: call, grid, to, identify) splits it, and the page asks for each in its own slot, its
/// `text` the frame's 12 characters and its option `kind` the type bits, so that what goes out is what was shown.
pub fn js8_info(s: js8::Speed) -> pb::EncoderInfo {
    pb::EncoderInfo {
        id: format!("js8-{}", s.id()),
        name: format!("JS8 {}", s.id()),
        shape: pb::encoder_info::Shape::Slotted as i32,
        period_ms: s.period_s() * 1000,
        start_ms: s.start_ms(),
        length_ms: (s.duration_s() * 1e3).round() as u32,
        // (begun later, its first Costas array is gone, and most of the time the frame with it)
        late_ms: s.period_s() * 100,
        audio_lo_hz: JS8_LO_HZ,
        audio_hi_hz: JS8_HI_HZ,
        bandwidth_hz: 8.0 * s.tone_spacing() as f32,
        max_chars: JS8_MAX_CHARS as u32,
        options: ["call", "grid", "to", "identify", "kind"].map(String::from).to_vec(),
    }
}

/// Where JS8's lowest tone may be: inside what every speed's receivers search.
pub const JS8_LO_HZ: f32 = 300.0;
pub const JS8_HI_HZ: f32 = 2_800.0;
/// The longest line taken, characters: some ten minutes at Normal.
pub const JS8_MAX_CHARS: usize = 1_000;

fn js8_speed(id: &str) -> Option<js8::Speed> {
    js8::Speed::from_id(id.strip_prefix("js8-")?)
}

/// Whether `id` is one of JS8's encoders.
pub fn is_js8(id: &str) -> bool {
    js8_speed(id).is_some()
}

/// A line of text split into JS8 frames: `sent` a JSON list of them ({frame, kind, text as read}), `kind` how many. Our
/// own call must be one JS8 can carry; what it has no code for goes as "#", and is said.
pub fn js8_check<'a>(
    encoder: &str,
    text: &str,
    options: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> pb::DataTxChecked {
    let bad = |e: String| pb::DataTxChecked { error: e, ..Default::default() };
    let Some(speed) = js8_speed(encoder) else { return bad(format!("no encoder {encoder:?}")) };
    let (mut call, mut grid, mut to, mut identify) = (String::new(), String::new(), String::new(), false);
    for (k, v) in options {
        match k {
            "call" => call = v.trim().to_ascii_uppercase(),
            "grid" => grid = v.trim().chars().take(4).collect::<String>().to_ascii_uppercase(),
            "to" => to = v.trim().to_ascii_uppercase(),
            "identify" => identify = v == "1",
            k => return bad(format!("JS8 takes no option {k:?}")),
        }
    }
    if js8::pack::valid_call(&call).is_none() || call.starts_with('@') {
        return bad(if call.is_empty() {
            "no callsign: set yours in the station's settings".into()
        } else {
            format!("JS8 can't carry the callsign {call}")
        });
    }
    if !to.is_empty() && js8::pack::valid_call(&to).is_none() {
        return bad(format!("JS8 can't carry the callsign {to}"));
    }
    let text = text.trim();
    if text.is_empty() {
        return bad("nothing to send".into());
    }
    let n = text.chars().count();
    if n > JS8_MAX_CHARS {
        return bad(format!("too long: {n} characters (at most {JS8_MAX_CHARS})"));
    }
    let (text, replaced) = js8::pack::sendable(text);
    let me = js8::pack::Me { call: &call, grid: &grid };
    let frames = js8::pack::build(me, &to, &text, identify, speed == js8::Speed::Normal);
    let list: Vec<serde_json::Value> = frames
        .iter()
        .map(|f| serde_json::json!({ "frame": f.text, "kind": f.kind, "text": js8::pack::read(&f.text, f.kind).text }))
        .collect();
    let (n, s) = (frames.len(), if frames.len() == 1 { "" } else { "s" });
    pb::DataTxChecked {
        ok: true,
        sent: serde_json::Value::from(list).to_string(),
        kind: format!("{n} frame{s}{}", if replaced { ", characters replaced" } else { "" }),
        ..Default::default()
    }
}

/// One JS8 frame's waveform: `text` its 12 characters, option `kind` its type bits, `audio_hz` its lowest tone.
pub fn render_js8<'a>(
    encoder: &str,
    text: &str,
    options: impl IntoIterator<Item = (&'a str, &'a str)>,
    audio_hz: f32,
) -> Result<Rendered, String> {
    let speed = js8_speed(encoder).ok_or_else(|| format!("no encoder {encoder:?}"))?;
    let mut kind = 0;
    for (k, v) in options {
        match k {
            "kind" => kind = v.parse::<u8>().ok().filter(|k| *k < 8).ok_or("a frame's kind is 0 to 7")?,
            k => return Err(format!("a JS8 frame takes no option {k:?}")),
        }
    }
    let info = js8_info(speed);
    if !(JS8_LO_HZ..=JS8_HI_HZ).contains(&audio_hz) {
        return Err(format!("{audio_hz:.0} Hz is outside {JS8_LO_HZ:.0}–{JS8_HI_HZ:.0} Hz"));
    }
    let tones = js8::code::tones(text, kind, speed).ok_or("not a JS8 frame (12 characters)")?;
    Ok(Rendered {
        audio: js8::wave(&tones, speed, audio_hz, RATE),
        sent: js8::pack::read(text, kind).text.trim_end().to_string(),
        period_ms: info.period_ms,
        start_ms: info.start_ms,
        late_ms: info.late_ms,
        whole: false,
        low_hz: (audio_hz - EDGE_HZ).max(50.0),
        high_hz: audio_hz + info.bandwidth_hz + EDGE_HZ,
        // (GFSK, continuous phase: a constant envelope, its ramps only at the ends)
        envelope: Envelope::Constant,
    })
}

/// JTTY (WSJT-X 3.3.0-beta13's keyboard mode): streamed, `audio_hz` its lowest tone (WSJT-X's Tx frequency), its
/// four 31.25 Hz apart. Each `append` is a request as WSJT-X's window makes one (a slice of live typing, a whole
/// message, the filler), `final` ending its message. Option: profile ("" / "none", "fd" Field Day, "rtty" RTTY
/// Roundup: WSJT-X's special activity, how exchanges are packed).
pub fn jtty_info() -> pb::EncoderInfo {
    pb::EncoderInfo {
        id: "jtty".into(),
        name: "JTTY".into(),
        shape: pb::encoder_info::Shape::Streamed as i32,
        audio_lo_hz: JTTY_LO_HZ,
        audio_hi_hz: JTTY_HI_HZ,
        bandwidth_hz: 4.0 * jtty::BAUD as f32,
        max_chars: jtty::tx::MAX_REQUEST_TEXT as u32,
        options: vec!["profile".into()],
        ..Default::default()
    }
}

/// Where JTTY's lowest tone may be: WSJT-X's 200 Hz up, and up to where its highest is still in the transmitter's
/// passband (WSJT-X goes to 5000 Hz, past an SSB transmitter's).
pub const JTTY_LO_HZ: f32 = 200.0;
pub const JTTY_HI_HZ: f32 = 2_900.0;

/// The exchange profile an option names.
pub fn jtty_profile(name: &str) -> Result<jtty::Profile, String> {
    match name {
        "" | "none" => Ok(jtty::Profile::Unknown),
        "fd" => Ok(jtty::Profile::FieldDay),
        "rtty" => Ok(jtty::Profile::RttyRoundup),
        p => Err(format!("no JTTY profile {p:?} (none, fd or rtty)")),
    }
}

/// A JTTY transmission's profile and passband (`audio_hz` its lowest tone), or why not. The passband is the whole of
/// JTTY's range, not the signal's: WSJT-X moves the Tx frequency during an over (Shift+F11/F12, 150 Hz a time), and a
/// stream keeps the passband it started with.
pub fn jtty_plan<'a>(
    options: impl IntoIterator<Item = (&'a str, &'a str)>,
    audio_hz: f32,
) -> Result<(jtty::Profile, f32, f32), String> {
    let mut profile = jtty::Profile::Unknown;
    for (k, v) in options {
        match k {
            "profile" => profile = jtty_profile(v)?,
            k => return Err(format!("JTTY takes no option {k:?}")),
        }
    }
    if !(JTTY_LO_HZ..=JTTY_HI_HZ).contains(&audio_hz) {
        return Err(format!("{audio_hz:.0} Hz is outside {JTTY_LO_HZ:.0}–{JTTY_HI_HZ:.0} Hz"));
    }
    Ok((profile, (JTTY_LO_HZ - EDGE_HZ).max(50.0), JTTY_HI_HZ + 4.0 * jtty::BAUD as f32 + EDGE_HZ))
}

/// What JTTY text would go out as under `profile`: each message's text as its frames carry it (a line each), and how
/// many frames (countJttyTransmitFrames' dry run).
pub fn jtty_check(text: &str, profile: jtty::Profile, is_final: bool) -> pb::DataTxChecked {
    match jtty::encode(text, profile, is_final) {
        jtty::Encoded::Empty => pb::DataTxChecked { error: "nothing to send".into(), ..Default::default() },
        jtty::Encoded::Failed => pb::DataTxChecked { error: jtty::tx::ENCODING_FAILED.into(), ..Default::default() },
        jtty::Encoded::Encoded { segments, substituted } => {
            let frames: usize = segments.iter().map(|s| s.frames.len()).sum();
            let mut sent = String::new();
            for s in &segments {
                sent.push_str(&s.text);
                sent.push(if s.last { '\n' } else { ' ' });
            }
            let kind = format!(
                "{frames} frame{}{}",
                if frames == 1 { "" } else { "s" },
                if substituted { ", characters replaced" } else { "" }
            );
            pb::DataTxChecked { ok: true, sent: sent.trim_end().to_string(), kind, ..Default::default() }
        }
    }
}

/// SSTV (analog modes, `sstv`): one whole picture at once, then the station's callsign in FSK (MMSSTV's FSK ID).
/// Options: mode (an `sstv::modes` id: "m1", "s1", "r36", "pd120" ...), call (the callsign to send after it; none:
/// no ID), lsb ("1": on the lower sideband, as SSTV goes below 10 MHz). The picture comes in `DataTx.image`; its tones are the mode's own (`audio_hz` unused).
pub fn sstv_info() -> pb::EncoderInfo {
    pb::EncoderInfo {
        id: "sstv".into(),
        name: "SSTV".into(),
        shape: pb::encoder_info::Shape::Whole as i32,
        audio_lo_hz: SSTV_LO_HZ,
        audio_hi_hz: SSTV_HI_HZ,
        bandwidth_hz: SSTV_HI_HZ - SSTV_LO_HZ,
        options: vec!["mode".into(), "call".into(), "lsb".into()],
        ..Default::default()
    }
}

/// Where SSTV's tones are: the header's 1100 Hz to white's 2300 Hz.
pub const SSTV_LO_HZ: f32 = 1_100.0;
pub const SSTV_HI_HZ: f32 = 2_300.0;
/// The largest picture file taken, and the largest picture (either side) decoded from one.
pub const SSTV_MAX_BYTES: usize = 12 << 20;
const SSTV_MAX_SIDE: u32 = 12_000;
/// A lower-sideband SSTV transmission goes out on the upper, its carrier this far under the dial and each tone `f` at
/// this less `f`: 1100–2300 Hz stays 1100–2300 Hz, every tone where the lower sideband puts it.
pub const SSTV_MIRROR_HZ: f64 = 3_400.0;
/// The fade at either end of a picture, samples (5 ms: no click, the leader's first few cycles softened).
const SSTV_RAMP: usize = 240;

/// A picture file decoded (its orientation as the camera recorded it, transparency over black), as `sstv`'s RGB.
pub fn sstv_picture(bytes: &[u8]) -> Result<sstv::Image, String> {
    use image::ImageDecoder;
    if bytes.is_empty() {
        return Err("no picture".into());
    }
    if bytes.len() > SSTV_MAX_BYTES {
        return Err(format!("the picture is too big ({} MB; at most {} MB)", bytes.len() >> 20, SSTV_MAX_BYTES >> 20));
    }
    let mut r =
        image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(SSTV_MAX_SIDE);
    limits.max_image_height = Some(SSTV_MAX_SIDE);
    limits.max_alloc = Some(512 << 20);
    r.limits(limits);
    let bad = |e: image::ImageError| match e {
        image::ImageError::Unsupported(_) => "not a picture this can read (JPEG, PNG, GIF, WebP or BMP)".to_string(),
        image::ImageError::Limits(_) => format!("the picture is too large (at most {SSTV_MAX_SIDE} pixels a side)"),
        e => format!("the picture can't be read: {e}"),
    };
    let mut d = r.into_decoder().map_err(bad)?;
    let orientation = d.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(d).map_err(bad)?;
    img.apply_orientation(orientation);
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    let mut px = Vec::with_capacity(w * h * 3);
    for p in rgba.pixels() {
        let a = p[3] as u32;
        px.extend(p.0[..3].iter().map(|&v| ((v as u32 * a + 127) / 255) as u8));
    }
    Ok(sstv::Image { w, h, px })
}

/// An SSTV transmission's mode, its picture cropped to the mode's shape and the callsign's ID after it: the waveform
/// (48 kHz, peak 1), what the TX log says it sent, and the picture as it goes (the mode's size).
/// `lsb`: for a lower-sideband transmission, made on the upper: its tones turned over within the same band
/// ([`SSTV_MIRROR_HZ`]), to go out on a carrier that much under the dial.
pub fn render_sstv(bytes: &[u8], mode: &str, call: &str, lsb: bool) -> Result<(Rendered, sstv::Image), String> {
    let m = sstv::modes::by_id(mode).ok_or_else(|| format!("no SSTV mode {mode:?}"))?;
    let call = call.trim().to_ascii_uppercase();
    if !call.is_empty() && !sstv::fskid::valid_call(&call) {
        return Err(format!("{call:?} can't go as an FSK ID (3–10 letters and digits, with / or -)"));
    }
    let pic = sstv_picture(bytes)?.fit(m.width, m.height);
    let mirror_hz = if lsb { SSTV_MIRROR_HZ } else { 0.0 };
    let o = sstv::tx::TxOpts { fs: RATE as f64, lead_ms: 0.0, tail_ms: 0.0, amp: 1.0, mirror_hz, ..Default::default() };
    let (mut audio, ph) = sstv::tx::encode_with_phase(m, &pic, &o);
    if !call.is_empty() {
        // (MMSSTV's: from 1500 Hz, or after a narrow mode's picture 1900 Hz; at the picture's level, its phase carried on)
        let lead = if m.is_narrow() { 1_900.0 } else { 1_500.0 };
        audio.extend(sstv::fskid::tx_from(&call, RATE as f64, lead, ph, mirror_hz).into_iter().map(|v| v / 0.7));
    }
    let n = audio.len();
    for i in 0..SSTV_RAMP.min(n / 2) {
        let g = (0.5 - 0.5 * (std::f64::consts::PI * i as f64 / SSTV_RAMP as f64).cos()) as f32;
        audio[i] *= g;
        audio[n - 1 - i] *= g;
    }
    let sent = format!(
        "{} {}×{}{}",
        m.name,
        m.width,
        m.height,
        if call.is_empty() { String::new() } else { format!(", ID {call}") }
    );
    let r = Rendered {
        audio,
        sent,
        period_ms: 0,
        start_ms: 0,
        late_ms: 0,
        whole: false,
        low_hz: SSTV_LO_HZ - EDGE_HZ,
        high_hz: SSTV_HI_HZ + EDGE_HZ,
        // (FM, continuous phase: a constant envelope, its ramps only at the ends)
        envelope: Envelope::Constant,
    };
    Ok((r, pic))
}

/// RTTY: streamed; `audio_hz` is the mark (the higher tone, as amateurs send on USB; `reverse`: the lower). Options:
/// baud (45.45, 50, 75), shift (170, 200, 425, 450, 850 Hz), reverse (1).
pub fn rtty_info() -> pb::EncoderInfo {
    pb::EncoderInfo {
        id: "rtty".into(),
        name: "RTTY".into(),
        shape: pb::encoder_info::Shape::Streamed as i32,
        audio_lo_hz: RTTY_LO_HZ,
        audio_hi_hz: RTTY_HI_HZ,
        bandwidth_hz: 170.0,
        options: vec!["baud".into(), "shift".into(), "reverse".into()],
        ..Default::default()
    }
}

/// Where RTTY's two tones may be, Hz in the passband.
pub const RTTY_LO_HZ: f32 = 300.0;
pub const RTTY_HI_HZ: f32 = 2_900.0;

/// An RTTY transmission's settings and tones (`audio_hz` the mark): its settings and the passband it needs; or why not.
pub fn rtty_plan<'a>(
    options: impl IntoIterator<Item = (&'a str, &'a str)>,
    audio_hz: f32,
) -> Result<(rtty::Settings, f32, f32), String> {
    let s = rtty::Settings::from_options(options)?;
    let space = s.space_hz(audio_hz as f64) as f32;
    let (lo, hi) = (audio_hz.min(space), audio_hz.max(space));
    if lo < RTTY_LO_HZ || hi > RTTY_HI_HZ {
        return Err(format!("its tones ({lo:.0} and {hi:.0} Hz) must be within {RTTY_LO_HZ:.0}–{RTTY_HI_HZ:.0} Hz"));
    }
    Ok((s, (lo - EDGE_HZ).max(50.0), hi + EDGE_HZ))
}

/// PSK31, PSK63 and QPSK31: streamed; `audio_hz` is the signal's middle. Options: mode (psk31, psk63, qpsk31), reverse
/// (1: QPSK's phases the other way round, for a station on the other sideband).
pub fn psk_info() -> pb::EncoderInfo {
    pb::EncoderInfo {
        id: "psk".into(),
        name: "PSK".into(),
        shape: pb::encoder_info::Shape::Streamed as i32,
        audio_lo_hz: PSK_LO_HZ,
        audio_hi_hz: PSK_HI_HZ,
        bandwidth_hz: 62.5,
        options: vec!["mode".into(), "reverse".into()],
        ..Default::default()
    }
}

/// Where a PSK signal's middle may be, Hz in the passband.
pub const PSK_LO_HZ: f32 = 200.0;
pub const PSK_HI_HZ: f32 = 3_000.0;

/// A PSK transmission's settings and the passband it needs, or why not.
pub fn psk_plan<'a>(
    options: impl IntoIterator<Item = (&'a str, &'a str)>,
    audio_hz: f32,
) -> Result<(psk::Settings, f32, f32), String> {
    let s = psk::Settings::from_options(options)?;
    if !(PSK_LO_HZ..=PSK_HI_HZ).contains(&audio_hz) {
        return Err(format!("{audio_hz:.0} Hz is outside {PSK_LO_HZ:.0}–{PSK_HI_HZ:.0} Hz"));
    }
    let half = s.mode.baud() as f32;
    Ok((s, (audio_hz - half - EDGE_HZ).max(50.0), audio_hz + half + EDGE_HZ))
}

/// WSPR (WSJT-X's): two-minute periods in even minutes, the signal 1 s in; the Tx frequency is the middle of its
/// four tones, 1400–1600 Hz as WSJT-X allows.
fn wspr_info() -> pb::EncoderInfo {
    pb::EncoderInfo {
        id: "wspr".into(),
        name: "WSPR".into(),
        shape: pb::encoder_info::Shape::Slotted as i32,
        period_ms: wspr::PERIOD_S * 1000,
        start_ms: wspr::START_MS,
        length_ms: (wspr::DURATION * 1e3).round() as u32,
        // (WSJT-X starts one at the period's start; a little late still decodes, losing a symbol or two)
        late_ms: 2_000,
        audio_lo_hz: 1_400.0,
        audio_hi_hz: 1_600.0,
        bandwidth_hz: (4.0 * wspr::TONE_SPACING) as f32,
        max_chars: 22,
        options: vec![],
    }
}

fn ft_id(m: ft::Mode) -> &'static str {
    match m {
        ft::Mode::Ft8 => "ft8",
        ft::Mode::Ft4 => "ft4",
    }
}

fn ft_mode(id: &str) -> Option<ft::Mode> {
    match id {
        "ft8" => Some(ft::Mode::Ft8),
        "ft4" => Some(ft::Mode::Ft4),
        _ => None,
    }
}

/// Where the signal starts in its slot (WSJT-X's modulator: FT8 0.5 s, FT4 0.3 s).
fn ft_start_ms(m: ft::Mode) -> u32 {
    match m {
        ft::Mode::Ft8 => 500,
        ft::Mode::Ft4 => 300,
    }
}

fn ft_info(m: ft::Mode) -> pb::EncoderInfo {
    let period_ms = (m.period() * 1e3).round() as u32;
    pb::EncoderInfo {
        id: ft_id(m).into(),
        name: ft_id(m).to_uppercase(),
        shape: pb::encoder_info::Shape::Slotted as i32,
        period_ms,
        start_ms: ft_start_ms(m),
        length_ms: (m.duration() * 1e3).round() as u32,
        // (WSJT-X starts late up to 75% of the way into the slot, part way into the message)
        late_ms: period_ms * 3 / 4,
        audio_lo_hz: 100.0,
        audio_hi_hz: 3_000.0,
        bandwidth_hz: m.tones() as f32 * m.tone_spacing(),
        max_chars: 37,
        options: vec![],
    }
}

/// FT2 (Decodium's): a 2.52 s signal 0.3 s into a 3.75 s slot. One asked for late goes out whole, a little later than
/// that (`Rendered::whole`): there is no time to lose any of it, and the other end hears it wherever it starts.
fn ft2_info() -> pb::EncoderInfo {
    pb::EncoderInfo {
        id: "ft2".into(),
        name: "FT2".into(),
        shape: pb::encoder_info::Shape::Slotted as i32,
        period_ms: (ft2::PERIOD * 1e3).round() as u32,
        start_ms: (ft2::START * 1e3).round() as u32,
        length_ms: (ft2::DURATION * 1e3).round() as u32,
        late_ms: FT2_LATE_MS,
        audio_lo_hz: 100.0,
        audio_hi_hz: 3_000.0,
        bandwidth_hz: 4.0 * ft2::TONE_SPACING,
        max_chars: 37,
        options: vec![],
    }
}

/// The latest an FT2 message can be asked for, or changed, ms into its slot. With the 250 ms the transmitter keys
/// ahead, its signal starts by 0.67 s, the latest Decodium starts one (0.68 s), and has ended by 3.19 s: over half a
/// second for the other end to decode and answer in its own slot. And a change then comes in the first sync tones of one that
/// started on time, which are the same in every message.
const FT2_LATE_MS: u32 = 420;

/// The data passband either side of the signal's tones.
pub(crate) const EDGE_HZ: f32 = 250.0;

/// A rendered message: its waveform (48 kHz, peak 1) and where it goes.
pub struct Rendered {
    pub audio: Vec<f32>,
    /// The message as it goes out (what the other end decodes).
    pub sent: String,
    /// The slot's length and where in it the signal starts.
    pub period_ms: u32,
    pub start_ms: u32,
    pub late_ms: u32,
    /// Asked for too late to start on time: sent whole all the same, from when it can (else from part way in).
    pub whole: bool,
    /// The audio passband it needs, Hz above the carrier.
    pub low_hz: f32,
    pub high_hz: f32,
    /// Its envelope (constant: full power; see `Envelope`).
    pub envelope: Envelope,
}

/// One session's encoders and what they keep between messages (FT8/FT4: the hash tables of calls sent in full, so a
/// later `<...>` names them, as a WSJT-X session does).
#[derive(Default)]
pub struct Encoders {
    packer: ft::Packer,
    /// FST4's and FST4W's own.
    pub(crate) fst4: fst4::Packer,
}

impl Encoders {
    /// What `text` would go out as, without sending it or learning anything.
    pub fn check(&self, encoder: &str, text: &str) -> pb::DataTxChecked {
        if encoder == "rtty" {
            return pb::DataTxChecked {
                ok: true,
                sent: rtty::sendable(text),
                kind: "Baudot".into(),
                ..Default::default()
            };
        }
        if encoder == "psk" {
            return pb::DataTxChecked {
                ok: true,
                sent: psk::text::sendable(text),
                kind: "Varicode".into(),
                ..Default::default()
            };
        }
        if let Some((wspr, _)) = crate::fst4tx::mode(encoder) {
            return crate::fst4tx::check(&self.fst4, wspr, text);
        }
        if encoder == "wspr" {
            return match wspr::pack(text) {
                Ok(p) => {
                    pb::DataTxChecked { ok: true, sent: p.sent, kind: format!("type {}", p.kind), ..Default::default() }
                }
                Err(e) => pb::DataTxChecked { error: e.to_string(), ..Default::default() },
            };
        }
        if encoder == "ft2" {
            return match ft2::pack(&mut self.packer.clone(), text) {
                Ok(p) => pb::DataTxChecked { ok: true, kind: p.kind().into(), sent: p.sent, ..Default::default() },
                Err(e) => pb::DataTxChecked { error: e.to_string(), ..Default::default() },
            };
        }
        let Some(m) = ft_mode(encoder) else {
            return pb::DataTxChecked { error: format!("no encoder {encoder:?}"), ..Default::default() };
        };
        match self.packer.check(m, text) {
            Ok(p) => pb::DataTxChecked { ok: true, sent: p.sent.clone(), kind: p.kind().into(), ..Default::default() },
            Err(e) => pb::DataTxChecked { error: e.to_string(), ..Default::default() },
        }
    }

    /// Make the waveform for `text` with its lowest tone at `audio_hz`; the calls it sends in full are learnt.
    pub fn render(&mut self, encoder: &str, text: &str, audio_hz: f32) -> Result<Rendered, String> {
        if encoder == "wspr" {
            return render_wspr(text, audio_hz);
        }
        if encoder == "ft2" {
            return self.render_ft2(text, audio_hz);
        }
        let m = ft_mode(encoder).ok_or_else(|| format!("no encoder {encoder:?}"))?;
        let info = ft_info(m);
        if !(info.audio_lo_hz..=info.audio_hi_hz).contains(&audio_hz) {
            return Err(format!("{audio_hz:.0} Hz is outside {}–{} Hz", info.audio_lo_hz, info.audio_hi_hz));
        }
        if text.trim().is_empty() {
            return Err("no message".into());
        }
        let p = self.packer.pack_for(m, text).map_err(|e| e.to_string())?;
        let audio = m.wave(&p.bits, audio_hz, RATE);
        Ok(Rendered {
            audio,
            sent: p.sent,
            period_ms: info.period_ms,
            start_ms: info.start_ms,
            late_ms: info.late_ms,
            whole: false,
            // (the chain's filter flat over the signal: its skirts are some 200 Hz wide, and a tone on one would come
            // out weaker than the rest, the GFSK's envelope rippling; 250 Hz either side keeps it within 0.01 dB)
            low_hz: (audio_hz - EDGE_HZ).max(50.0),
            high_hz: audio_hz + info.bandwidth_hz + EDGE_HZ,
            // (GFSK, continuous phase: a constant envelope, its ramps only at the ends)
            envelope: Envelope::Constant,
        })
    }

    fn render_ft2(&mut self, text: &str, audio_hz: f32) -> Result<Rendered, String> {
        let info = ft2_info();
        if !(info.audio_lo_hz..=info.audio_hi_hz).contains(&audio_hz) {
            return Err(format!("{audio_hz:.0} Hz is outside {}–{} Hz", info.audio_lo_hz, info.audio_hi_hz));
        }
        if text.trim().is_empty() {
            return Err("no message".into());
        }
        let p = ft2::pack(&mut self.packer, text).map_err(|e| e.to_string())?;
        Ok(Rendered {
            audio: ft2::wave(&ft2::tones(&p.bits), audio_hz, RATE),
            sent: p.sent,
            period_ms: info.period_ms,
            start_ms: info.start_ms,
            late_ms: info.late_ms,
            whole: true,
            low_hz: (audio_hz - EDGE_HZ).max(50.0),
            high_hz: audio_hz + info.bandwidth_hz + EDGE_HZ,
            // (GFSK, as FT4)
            envelope: Envelope::Constant,
        })
    }
}

/// A WSPR message's waveform, `audio_hz` the middle of its tones (WSJT-X's Tx frequency).
fn render_wspr(text: &str, audio_hz: f32) -> Result<Rendered, String> {
    let info = wspr_info();
    if !(info.audio_lo_hz..=info.audio_hi_hz).contains(&audio_hz) {
        return Err(format!("{audio_hz:.0} Hz is outside {}–{} Hz", info.audio_lo_hz, info.audio_hi_hz));
    }
    let p = wspr::pack(text).map_err(|e| e.to_string())?;
    let audio = wspr::wave(&wspr::symbols(&p.data), audio_hz as f64, RATE);
    let half = info.bandwidth_hz / 2.0;
    Ok(Rendered {
        audio,
        sent: p.sent,
        period_ms: info.period_ms,
        start_ms: info.start_ms,
        late_ms: info.late_ms,
        whole: false,
        low_hz: audio_hz - half - EDGE_HZ,
        high_hz: audio_hz + half + EDGE_HZ,
        // (4-FSK, continuous phase: a constant envelope)
        envelope: Envelope::Constant,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ft8_and_ft4_are_offered_with_wsjtx_timing() {
        let i = infos();
        assert_eq!(
            i[..7].iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["ft8", "ft4", "wspr", "rtty", "sstv", "jtty", "psk"]
        );
        assert_eq!(i[6].shape, pb::encoder_info::Shape::Streamed as i32);
        assert!(i[7..i.len() - 6].iter().all(|e| crate::fst4tx::mode(&e.id).is_some()));
        assert_eq!(
            i[i.len() - 6..].iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["ft2", "js8-slow", "js8-normal", "js8-fast", "js8-turbo", "js8-ultra"]
        );
        assert_eq!(i[5].shape, pb::encoder_info::Shape::Streamed as i32);
        assert_eq!(i[4].shape, pb::encoder_info::Shape::Whole as i32);
        assert_eq!(i[3].shape, pb::encoder_info::Shape::Streamed as i32);
        assert_eq!((i[2].period_ms, i[2].start_ms, i[2].length_ms), (120_000, 1_000, 110_592));
        assert_eq!((i[0].period_ms, i[0].start_ms, i[0].length_ms, i[0].late_ms), (15_000, 500, 12_640, 11_250));
        assert_eq!((i[1].period_ms, i[1].start_ms, i[1].length_ms, i[1].late_ms), (7_500, 300, 5_040, 5_625));
    }

    #[test]
    fn ft2_goes_out_whole_in_its_short_slot() {
        let i = infos().into_iter().find(|e| e.id == "ft2").unwrap();
        assert_eq!((i.period_ms, i.start_ms, i.length_ms, i.late_ms), (3_750, 300, 2_520, 420));
        assert_eq!((i.shape, i.max_chars), (pb::encoder_info::Shape::Slotted as i32, 37));
        // (asked for at the last moment, it has ended half a second before the slot does)
        assert!(i.late_ms + 250 <= 680 && i.late_ms + 250 + i.length_ms + 500 < i.period_ms);
        let mut e = Encoders::default();
        let r = e.render("ft2", " cq  k1abc fn42 ", 1_500.0).unwrap();
        assert_eq!((r.sent.as_str(), r.audio.len(), r.whole), ("CQ K1ABC FN42", 105 * 1_152, true));
        assert_eq!((r.low_hz, r.high_hz.round()), (1_250.0, 1_917.0));
        assert!(!e.render("ft4", "CQ K1ABC FN42", 1_500.0).unwrap().whole);
        assert!(e.render("ft2", "CQ K1ABC FN42", 3_001.0).is_err() && e.render("ft2", "  ", 1_500.0).is_err());
        assert!(e.render("ft2", "HELLO@WORLD", 1_500.0).is_err());
        // Checked without learning the calls in it; sent, they're learnt.
        assert_eq!(e.check("ft2", "<PJ4/K1ABC> W9XYZ").kind, e.check("ft4", "<PJ4/K1ABC> W9XYZ").kind);
        let c = e.check("ft2", "TNX BOB 73 GL");
        assert!(c.ok && c.kind == "free text" && !e.check("ft2", "A@B").ok, "{c:?}");
    }

    #[test]
    fn jtty_plans_and_checks() {
        let (p, lo, hi) = jtty_plan([("profile", "rtty")], 1_500.0).unwrap();
        assert_eq!((p, lo, hi), (jtty::Profile::RttyRoundup, 50.0, 3_275.0));
        assert!(jtty_plan([], 150.0).is_err() && jtty_plan([], 2_950.0).is_err());
        assert!(jtty_plan([("profile", "x")], 1_500.0).is_err() && jtty_plan([("baud", "50")], 1_500.0).is_err());
        let c = jtty_check("cq k1abc cq\nhello", jtty::Profile::Unknown, true);
        assert_eq!((c.ok, c.sent.as_str(), c.kind.as_str()), (true, "CQ K1ABC CQ\nHELLO", "2 frames"));
        let c = jtty_check("599 5 é", jtty::Profile::RttyRoundup, true);
        assert_eq!((c.sent.as_str(), c.kind.as_str()), ("599 005 #", "2 frames, characters replaced"));
        assert!(!jtty_check("  ", jtty::Profile::Unknown, true).ok);
    }

    #[test]
    fn js8s_speeds_have_their_own_timing_and_end_before_their_periods_do() {
        let i: Vec<_> = js8::Speed::ALL.map(js8_info).into();
        let t: Vec<_> = i.iter().map(|e| (e.period_ms, e.start_ms, e.length_ms)).collect();
        let want = [
            (30_000, 500, 25_280),
            (15_000, 500, 12_640),
            (10_000, 200, 7_900),
            (6_000, 100, 3_950),
            (4_000, 100, 2_528),
        ];
        assert_eq!(t, want);
        // (time for the page to ask for the next frame once one is done)
        assert!(i.iter().all(|e| e.start_ms + e.length_ms + 1_200 < e.period_ms));
    }

    #[test]
    fn js8_text_is_split_and_each_frame_renders_as_shown() {
        let o = [("call", "m0abc"), ("grid", "IO91wm"), ("to", "K1ABC")];
        let c = js8_check("js8-normal", "name is john, nice to meet you", o);
        assert!(c.ok, "{c:?}");
        let list: Vec<serde_json::Value> = serde_json::from_str(&c.sent).unwrap();
        assert_eq!(c.kind, format!("{} frames", list.len()));
        let text: String = list.iter().map(|f| f["text"].as_str().unwrap()).collect();
        assert_eq!(text, "M0ABC: K1ABC  NAME IS JOHN, NICE TO MEET YOU");
        assert_eq!((list[0]["kind"].as_u64(), list.last().unwrap()["kind"].as_u64()), (Some(1), Some(2)));
        let f = |i: usize| (list[i]["frame"].as_str().unwrap(), list[i]["kind"].to_string());
        let (frame, kind) = f(0);
        let r = render_js8("js8-normal", frame, [("kind", kind.as_str())], 1_500.0).unwrap();
        assert_eq!((r.sent.as_str(), r.audio.len(), r.period_ms), ("M0ABC: K1ABC", 79 * 7_680, 15_000));
        let r = render_js8("js8-turbo", frame, [("kind", kind.as_str())], 1_500.0).unwrap();
        assert_eq!((r.audio.len(), r.period_ms, r.start_ms), (79 * 2_400, 6_000, 100));
        // what can't go is said, not dropped
        let c = js8_check("js8-fast", "\u{65e5} ok", o);
        // (and not as "?", which would ask K1ABC for an SNR)
        assert!(c.ok && c.kind == "2 frames, characters replaced" && c.sent.contains("# OK"), "{c:?}");
        assert!(!c.sent.contains("SNR"), "{c:?}");
    }

    #[test]
    fn js8_refuses_for_good_reasons() {
        let e = |t: &str, o: &[(&'static str, &'static str)]| js8_check("js8-normal", t, o.iter().copied()).error;
        assert!(e("HI", &[]).contains("no callsign"));
        assert!(e("HI", &[("call", "@ALLCALL")]).contains("can't carry"));
        assert!(e("HI", &[("call", "NOT A CALL")]).contains("can't carry"));
        assert!(e("HI", &[("call", "M0ABC"), ("to", "!!")]).contains("can't carry"));
        assert!(e("  ", &[("call", "M0ABC")]).contains("nothing to send"));
        assert!(e(&"A".repeat(1_001), &[("call", "M0ABC")]).contains("too long"));
        assert!(e("HI", &[("baud", "50")]).contains("no option"));
        assert!(js8_check("js8-warp", "HI", [("call", "M0ABC")]).error.contains("no encoder"));
        let r = |t: &str, k: &str, hz: f32| render_js8("js8-normal", t, [("kind", k)], hz).err().unwrap();
        assert!(r("HELLO", "0", 1_500.0).contains("not a JS8 frame"));
        assert!(r("0123456789AB", "8", 1_500.0).contains("kind"));
        assert!(
            r("0123456789AB", "0", 100.0).contains("outside") && r("0123456789AB", "0", 3_000.0).contains("outside")
        );
        assert!(render_js8("js8-normal", "0123456789AB", [("call", "X")], 1_500.0).is_err());
    }

    #[test]
    fn a_message_renders_at_48_khz_and_says_what_went() {
        let mut e = Encoders::default();
        let r = e.render("ft8", "cq  k1abc fn42", 1_500.0).unwrap();
        assert_eq!(r.sent, "CQ K1ABC FN42");
        assert_eq!(r.audio.len(), 79 * 7_680);
        let r = e.render("ft4", "K1ABC W9XYZ -05", 1_000.0).unwrap();
        assert_eq!(r.audio.len(), 105 * 2_304);
        assert!(e.render("ft8", "CQ K1ABC FN42", 3_500.0).is_err());
        assert!(e.render("ft8", "", 1_500.0).is_err());
        assert!(e.render("psk31", "CQ", 1_500.0).is_err());
        let r = e.render("wspr", "k1abc fn42 35", 1_500.0).unwrap();
        assert_eq!(
            (r.sent.as_str(), r.audio.len(), r.period_ms, r.start_ms),
            ("K1ABC FN42 37", 162 * 32_768, 120_000, 1_000)
        );
        assert!(e.render("wspr", "K1ABC FN42 37", 1_300.0).is_err());
        let w = e.check("wspr", "PJ4/K1ABC 37");
        assert!(w.ok && w.kind == "type 2", "{w:?}");
        let r = e.check("rtty", "cq de k1abc+");
        assert!(r.ok && r.sent == "CQ DE K1ABC", "{r:?}");
        assert_eq!(rtty_plan([], 1_585.0).unwrap().1..rtty_plan([], 1_585.0).unwrap().2, 1_165.0..1_835.0);
        assert!(rtty_plan([("shift", "850")], 1_000.0).is_err());
        assert!(rtty_plan([("reverse", "1")], 1_585.0).is_ok());
        assert!(rtty_plan([("baud", "110")], 1_585.0).is_err());
        let r = e.check("psk", "Grüße “de” M0ABC 😀");
        assert!(r.ok && r.sent == "Grüße \"de\" M0ABC ", "{r:?}");
        let (s, lo, hi) = psk_plan([("mode", "psk63")], 1_000.0).unwrap();
        assert_eq!((s.mode, s.reverse, lo, hi), (psk::Mode::Psk63, false, 687.5, 1_312.5));
        assert!(psk_plan([("reverse", "1"), ("mode", "qpsk31")], 1_000.0).unwrap().0.reverse);
        for hz in [0.0, 199.0, 3_001.0, -5.0, f32::NAN, f32::INFINITY] {
            assert!(psk_plan([], hz).is_err(), "{hz}");
        }
        assert!(psk_plan([("mode", "bpsk")], 1_000.0).is_err() && psk_plan([("shift", "170")], 1_000.0).is_err());
        let c = e.check("ft8", "CQ K1ABC FN42");
        assert!(c.ok && c.sent == "CQ K1ABC FN42" && c.kind == "standard", "{c:?}");
    }

    /// A test picture as a PNG file: a gradient, `w` × `h`.
    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x * 255 / (w - 1)) as u8, (y * 255 / (h - 1)) as u8, 128])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn an_sstv_picture_goes_out_and_decodes_with_its_callsign() {
        let (r, pic) = render_sstv(&png(640, 480), "r36", "m0abc", false).unwrap();
        assert_eq!((pic.w, pic.h), (320, 240));
        assert_eq!(r.sent, "Robot 36 320×240, ID M0ABC");
        assert_eq!(r.envelope, Envelope::Constant);
        assert!(r.audio.iter().all(|v| v.abs() <= 1.0) && r.audio.iter().any(|v| v.abs() > 0.999));
        assert!(r.audio[0].abs() < 1e-3 && r.audio.last().unwrap().abs() < 1e-3);
        // (the header, 36 s of picture, the ID)
        let s = r.audio.len() as f64 / RATE as f64;
        assert!((37.5..40.0).contains(&s), "{s}");
        // Heard back at 12 kHz, as the page's receiver hears it: the picture, then the callsign attached to it.
        let x: Vec<f32> = r.audio.chunks(4).map(|c| c.iter().sum::<f32>() / 4.0 * 0.5).collect();
        let mut x2 = vec![0f32; 6_000];
        x2.extend(x);
        x2.extend(vec![0f32; 24_000]);
        let mut l = sstv::live::Live::new(12_000.0);
        let mut ev = Vec::new();
        for c in x2.chunks(960) {
            l.push(c);
            ev.extend(l.take_events());
        }
        let p = ev
            .iter()
            .find_map(|e| if let sstv::live::Event::Picture(p) = e { Some(p) } else { None })
            .expect("a picture");
        assert_eq!((p.mode.id, p.partial), ("r36", false));
        let err = p.image.px.iter().zip(&pic.px).map(|(&a, &b)| (a as f64 - b as f64).abs()).sum::<f64>()
            / pic.px.len() as f64;
        assert!(err < 6.0, "mean error {err}");
        assert!(ev.iter().any(|e| matches!(e, sstv::live::Event::Call { call, picture: Some(1) } if call == "M0ABC")));
    }

    #[test]
    fn a_lower_sideband_picture_is_the_upper_turned_over() {
        let (u, _) = render_sstv(&png(64, 64), "r36", "M0ABC", false).unwrap();
        let (l, _) = render_sstv(&png(64, 64), "r36", "M0ABC", true).unwrap();
        assert_eq!(u.audio.len(), l.audio.len());
        assert_eq!((l.low_hz, l.high_hz), (u.low_hz, u.high_hz));
        // (the leader: 1900 Hz as 1500, by its zero crossings)
        let f = |x: &[f32]| {
            let ups: Vec<usize> = (1..x.len()).filter(|&i| x[i - 1] < 0.0 && x[i] >= 0.0).collect();
            (ups.len() - 1) as f64 * RATE as f64 / (ups[ups.len() - 1] - ups[0]) as f64
        };
        assert!((f(&u.audio[1_000..13_000]) - 1_900.0).abs() < 2.0);
        assert!((f(&l.audio[1_000..13_000]) - 1_500.0).abs() < 2.0);
    }

    #[test]
    fn a_lower_sideband_picture_is_heard_on_the_lower_sideband_with_its_callsign() {
        // On the air its tones are at the carrier + (3400 - f), the carrier 3400 Hz under the dial: an LSB receiver at the
        // dial hears 3400 less that, f. Here: mixed with 3400 Hz, the sum filtered off (a windowed sinc, 2.9 kHz), to
        // 12 kHz, as the page's receiver hears it.
        let (r, pic) = render_sstv(&png(640, 480), "r36", "M0ABC", true).unwrap();
        let k = 2.0 * std::f64::consts::PI * SSTV_MIRROR_HZ / RATE as f64;
        let mixed: Vec<f32> = r.audio.iter().enumerate().map(|(i, &v)| v * (k * i as f64).cos() as f32).collect();
        let taps: Vec<f32> = (0..255)
            .map(|i| {
                let n = i as f64 - 127.0;
                let fc = 2_900.0 / RATE as f64;
                let sinc = if n == 0.0 {
                    2.0 * fc
                } else {
                    (2.0 * std::f64::consts::PI * fc * n).sin() / (std::f64::consts::PI * n)
                };
                (sinc * (0.54 - 0.46 * (2.0 * std::f64::consts::PI * i as f64 / 254.0).cos())) as f32
            })
            .collect();
        let mut x = vec![0f32; 6_000];
        for j in (0..mixed.len().saturating_sub(255)).step_by(4) {
            x.push(taps.iter().zip(&mixed[j..j + 255]).map(|(a, b)| a * b).sum::<f32>());
        }
        x.extend(vec![0f32; 24_000]);
        let mut l = sstv::live::Live::new(12_000.0);
        let mut ev = Vec::new();
        for c in x.chunks(960) {
            l.push(c);
            ev.extend(l.take_events());
        }
        let p = ev
            .iter()
            .find_map(|e| if let sstv::live::Event::Picture(p) = e { Some(p) } else { None })
            .expect("a picture");
        assert_eq!((p.mode.id, p.partial), ("r36", false));
        assert!(p.status.offset.abs() < 3.0, "{}", p.status.offset);
        let err = p.image.px.iter().zip(&pic.px).map(|(&a, &b)| (a as f64 - b as f64).abs()).sum::<f64>()
            / pic.px.len() as f64;
        assert!(err < 8.0, "mean error {err}");
        assert!(
            ev.iter().any(|e| matches!(e, sstv::live::Event::Call { call, picture: Some(1) } if call == "M0ABC")),
            "no ID"
        );
    }

    #[test]
    fn an_sstv_picture_is_refused_for_good_reasons() {
        let render_sstv = |b: &[u8], m: &str, c: &str| render_sstv(b, m, c, false).map(|(_, p)| p);
        assert!(render_sstv(&png(64, 64), "xx", "").unwrap_err().contains("no SSTV mode"));
        assert!(render_sstv(&png(64, 64), "m1", "not a call").unwrap_err().contains("FSK ID"));
        assert_eq!(render_sstv(&[], "m1", "").unwrap_err(), "no picture");
        assert!(render_sstv(b"hello, world", "m1", "").unwrap_err().contains("not a picture"));
        assert!(render_sstv(&vec![0u8; SSTV_MAX_BYTES + 1], "m1", "").unwrap_err().contains("too big"));
        // (without a callsign: the picture alone, a narrow mode at its own size)
        let pic = render_sstv(&png(100, 300), "mp73n", "").unwrap();
        assert_eq!((pic.w, pic.h), (320, 256));
    }

    #[test]
    fn a_pictures_orientation_and_transparency_are_kept() {
        // (a transparent PNG: over black)
        let img = image::RgbaImage::from_fn(4, 2, |x, _| image::Rgba([255, 255, 255, if x < 2 { 0 } else { 255 }]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        let p = sstv_picture(&out.into_inner()).unwrap();
        assert_eq!((p.w, p.h), (4, 2));
        assert_eq!(&p.px[..12], &[0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255]);
    }

    #[test]
    fn a_picture_prepared_at_the_modes_size_goes_as_it_is() {
        // (the page sends a PNG cropped and sized to the mode: no crop or resize here, every pixel as sent; a busy
        // pattern, which any resampling would change)
        for (mode, w, h) in [("m1", 320u32, 256u32), ("r36", 320, 240), ("pd120", 640, 496)] {
            let img = image::RgbImage::from_fn(w, h, |x, y| {
                image::Rgb([(x * 7 + y) as u8, (y * 13) as u8, ((x ^ y) * 3) as u8])
            });
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            let (_, pic) = render_sstv(&out.into_inner(), mode, "", false).map_err(|e| e.to_string()).unwrap();
            assert_eq!((pic.w, pic.h), (w as usize, h as usize), "{mode}");
            assert!(pic.px == img.into_raw(), "{mode}: the picture changed");
        }
    }
}
