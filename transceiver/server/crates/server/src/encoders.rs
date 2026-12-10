//! The server's encoders: text in, the transmitter's waveform out (`plans/transceiver-decoders.md` section 4). The
//! browser sends a message and a time; the signal is made here, on the radio's clock, never from the browser's audio.
//!
//! Slotted encoders (FT8, FT4, WSPR) make one whole message for a UTC slot. Streamed ones (CW, RTTY) are for later; the
//! protocol already has their shape.

use wire::pb;

/// The transmitter's audio rate.
pub const RATE: u32 = 48_000;

/// The encoders this server has, as `TxStatus.encoders` lists them.
pub fn infos() -> Vec<pb::EncoderInfo> {
    let mut v: Vec<pb::EncoderInfo> = [ft::Mode::Ft8, ft::Mode::Ft4].into_iter().map(ft_info).collect();
    v.push(wspr_info());
    v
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

/// The data passband either side of the signal's tones.
const EDGE_HZ: f32 = 250.0;

/// A rendered message: its waveform (48 kHz, peak 1) and where it goes.
pub struct Rendered {
    pub audio: Vec<f32>,
    /// The message as it goes out (what the other end decodes).
    pub sent: String,
    /// The slot's length and where in it the signal starts.
    pub period_ms: u32,
    pub start_ms: u32,
    pub late_ms: u32,
    /// The audio passband it needs, Hz above the carrier.
    pub low_hz: f32,
    pub high_hz: f32,
}

/// One session's encoders and what they keep between messages (FT8/FT4: the hash tables of calls sent in full, so a
/// later `<...>` names them, as a WSJT-X session does).
#[derive(Default)]
pub struct Encoders {
    packer: ft::Packer,
}

impl Encoders {
    /// What `text` would go out as, without sending it or learning anything.
    pub fn check(&self, encoder: &str, text: &str) -> pb::DataTxChecked {
        if encoder == "wspr" {
            return match wspr::pack(text) {
                Ok(p) => pb::DataTxChecked { ok: true, sent: p.sent, kind: format!("type {}", p.kind), ..Default::default() },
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
            // (the chain's filter flat over the signal: its skirts are some 200 Hz wide, and a tone on one would come
            // out weaker than the rest, the GFSK's envelope rippling; 250 Hz either side keeps it within 0.01 dB)
            low_hz: (audio_hz - EDGE_HZ).max(50.0),
            high_hz: audio_hz + info.bandwidth_hz + EDGE_HZ,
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
        low_hz: audio_hz - half - EDGE_HZ,
        high_hz: audio_hz + half + EDGE_HZ,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ft8_and_ft4_are_offered_with_wsjtx_timing() {
        let i = infos();
        assert_eq!(i.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["ft8", "ft4", "wspr"]);
        assert_eq!((i[2].period_ms, i[2].start_ms, i[2].length_ms), (120_000, 1_000, 110_592));
        assert_eq!((i[0].period_ms, i[0].start_ms, i[0].length_ms, i[0].late_ms), (15_000, 500, 12_640, 11_250));
        assert_eq!((i[1].period_ms, i[1].start_ms, i[1].length_ms, i[1].late_ms), (7_500, 300, 5_040, 5_625));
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
        assert_eq!((r.sent.as_str(), r.audio.len(), r.period_ms, r.start_ms), ("K1ABC FN42 37", 162 * 32_768, 120_000, 1_000));
        assert!(e.render("wspr", "K1ABC FN42 37", 1_300.0).is_err());
        let w = e.check("wspr", "PJ4/K1ABC 37");
        assert!(w.ok && w.kind == "type 2", "{w:?}");
        let c = e.check("ft8", "CQ K1ABC FN42");
        assert!(c.ok && c.sent == "CQ K1ABC FN42" && c.kind == "standard", "{c:?}");
    }
}
