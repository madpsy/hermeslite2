//! FST4's and FST4W's encoders (WSJT-X's slotted modes for the low bands and weak paths; the `fst4` crate): FST4 a
//! contact's message in periods of 15 s to 5 minutes, made whole as FT8's are, so a change or a late start goes in
//! part way; FST4W a beacon's in periods of 2 to 30 minutes, made as it goes (half an hour whole would be 340 MB).

use crate::encoders::{EDGE_HZ, RATE, Rendered};
use engine::tx::{DataStream, Envelope};
use fst4::{Packer, Period, Wave};
use wire::pb;

/// The periods FST4 is offered in: WSJT-X's 15 and 30 minutes would make a contact take half a day.
pub const FST4: [Period; 5] = [Period::S15, Period::S30, Period::S60, Period::S120, Period::S300];
/// FST4W's, as WSJT-X's.
pub const FST4W: [Period; 4] = [Period::S120, Period::S300, Period::S900, Period::S1800];

/// An encoder's id ("fst4-60", "fst4w-120") as its mode: FST4W or not, and its period.
pub fn mode(id: &str) -> Option<(bool, Period)> {
    let (wspr, secs) = match id.strip_prefix("fst4w-") {
        Some(s) => (true, s),
        None => (false, id.strip_prefix("fst4-")?),
    };
    let list: &[Period] = if wspr { &FST4W } else { &FST4 };
    list.iter().copied().find(|p| p.seconds().to_string() == secs).map(|p| (wspr, p))
}

/// The mode's name, as a log and a spot have it.
pub fn name(wspr: bool) -> &'static str {
    if wspr { "FST4W" } else { "FST4" }
}

pub fn infos() -> impl Iterator<Item = pb::EncoderInfo> {
    FST4.iter().map(|&p| info(false, p)).chain(FST4W.iter().map(|&p| info(true, p)))
}

fn info(wspr: bool, p: Period) -> pb::EncoderInfo {
    let period_ms = p.seconds() * 1_000;
    pb::EncoderInfo {
        id: format!("{}-{}", name(wspr).to_lowercase(), p.seconds()),
        name: format!("{}-{}", name(wspr), p.seconds()),
        shape: pb::encoder_info::Shape::Slotted as i32,
        period_ms,
        start_ms: p.start_ms(),
        length_ms: (p.duration() * 1e3).round() as u32,
        // (FST4 as FT8; a beacon goes out whole, its receivers finding it to 2 s late)
        late_ms: if wspr { 1_000 } else { period_ms * 3 / 4 },
        audio_lo_hz: if wspr { 1_400.0 } else { 100.0 },
        audio_hi_hz: if wspr { 1_600.0 } else { 3_000.0 },
        bandwidth_hz: (4.0 * p.baud()) as f32,
        max_chars: if wspr { 22 } else { 37 },
        options: vec![],
    }
}

/// What `text` would go out as.
pub fn check(packer: &Packer, wspr: bool, text: &str) -> pb::DataTxChecked {
    let mut p = packer.clone();
    match if wspr { p.pack_wspr(text) } else { p.pack(text) } {
        Ok(p) => pb::DataTxChecked { ok: true, kind: p.kind().into(), sent: p.sent, ..Default::default() },
        Err(e) => pb::DataTxChecked { error: e.to_string(), ..Default::default() },
    }
}

/// A message's waveform, its lowest tone at `audio_hz` (WSJT-X's Tx frequency, FST4W's too): whole for FST4; for
/// FST4W none, but the wave to make it from.
pub fn render(
    packer: &mut Packer,
    (wspr, period): (bool, Period),
    text: &str,
    audio_hz: f32,
) -> Result<(Rendered, Option<Wave>), String> {
    let info = info(wspr, period);
    if !(info.audio_lo_hz..=info.audio_hi_hz).contains(&audio_hz) {
        return Err(format!("{audio_hz:.0} Hz is outside {}–{} Hz", info.audio_lo_hz, info.audio_hi_hz));
    }
    if text.trim().is_empty() {
        return Err("no message".into());
    }
    let p = if wspr { packer.pack_wspr(text) } else { packer.pack(text) }.map_err(|e| e.to_string())?;
    let tones = if wspr { fst4::tones_wspr(&p.bits) } else { fst4::tones(&p.bits) };
    let wave = Wave::new(tones, period, audio_hz as f64, RATE);
    let (audio, wave) = if wspr { (Vec::new(), Some(wave)) } else { (wave.collect(), None) };
    let r = Rendered {
        audio,
        sent: p.sent,
        period_ms: info.period_ms,
        start_ms: info.start_ms,
        late_ms: info.late_ms,
        whole: false,
        low_hz: (audio_hz - EDGE_HZ).max(50.0),
        high_hz: audio_hz + info.bandwidth_hz + EDGE_HZ,
        // (GFSK, continuous phase: a constant envelope, its ramps only at the ends)
        envelope: Envelope::Constant,
    };
    Ok((r, wave))
}

/// A beacon on its way out, as the transmitter pulls it.
pub struct Beacon {
    pub wave: Wave,
    pub sent: String,
}

impl DataStream for Beacon {
    fn fill(&mut self, out: &mut [f32]) -> usize {
        self.wave.fill(out)
    }
    fn set_lag(&mut self, _: u64) {}
    fn text(&self) -> String {
        self.sent.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_modes_are_wsjtxs_periods() {
        let i: Vec<_> = infos().collect();
        assert_eq!(
            i.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            [
                "fst4-15",
                "fst4-30",
                "fst4-60",
                "fst4-120",
                "fst4-300",
                "fst4w-120",
                "fst4w-300",
                "fst4w-900",
                "fst4w-1800"
            ]
        );
        for e in &i {
            let (w, p) = mode(&e.id).unwrap();
            assert_eq!(e.name, format!("{}-{}", name(w), p.seconds()));
            assert!(e.start_ms + e.length_ms < e.period_ms, "{}", e.id);
        }
        assert_eq!((i[0].start_ms, i[0].length_ms, i[0].late_ms), (500, 9_600, 11_250));
        assert_eq!((i[2].period_ms, i[2].start_ms, i[2].length_ms), (60_000, 1_000, 51_840));
        assert_eq!((i[8].period_ms, i[8].start_ms, i[8].length_ms), (1_800_000, 1_000, 1_792_000));
        for id in ["fst4-900", "fst4-1800", "fst4w-60", "fst4", "fst4w-", "fst4-060", "ft4", ""] {
            assert!(mode(id).is_none(), "{id}");
        }
    }

    #[test]
    fn a_contacts_message_is_whole_and_a_beacons_made_as_it_goes() {
        let mut k = Packer::new();
        let (r, w) = render(&mut k, (false, Period::S60), "cq k1abc fn42", 1_500.0).unwrap();
        assert!(w.is_none());
        assert_eq!((r.sent.as_str(), r.audio.len(), r.period_ms), ("CQ K1ABC FN42", 160 * 3_888 * 4, 60_000));
        assert_eq!(r.envelope, Envelope::Constant);
        let (r, w) = render(&mut k, (true, Period::S1800), "K1ABC FN42 37", 1_500.0).unwrap();
        assert!(r.audio.is_empty());
        let mut b = Beacon { wave: w.unwrap(), sent: r.sent };
        assert_eq!((b.text().as_str(), b.wave.len()), ("K1ABC FN42 37", 160 * 134_400 * 4));
        let mut buf = vec![0f32; 48_000];
        for _ in 0..4 {
            assert_eq!(b.fill(&mut buf), 48_000);
        }
        assert!(buf.iter().any(|v| v.abs() > 0.99));
    }

    #[test]
    fn what_wont_go_is_said() {
        let mut k = Packer::new();
        let no = |k: &mut Packer, w, t: &str, hz| render(k, (w, Period::S120), t, hz).map(|_| ()).unwrap_err();
        assert!(no(&mut k, false, "CQ K1ABC FN42", 3_100.0).contains("outside"));
        assert!(no(&mut k, true, "K1ABC FN42 37", 1_300.0).contains("outside"));
        assert_eq!(no(&mut k, false, " ", 1_500.0), "no message");
        for (w, t) in [(true, "CQ K1ABC FN42"), (false, "K1ABC FN42 37")] {
            assert!(!no(&mut k, w, t, 1_500.0).is_empty(), "{t}");
            assert!(!check(&k, w, t).ok, "{t}");
        }
        let c = check(&k, true, "PJ4/K1ABC 37");
        assert!(c.ok && c.sent == "PJ4/K1ABC 37", "{c:?}");
        let c = check(&k, false, "K1ABC W9XYZ RR73");
        assert!(c.ok && c.kind == "standard", "{c:?}");
    }
}
