//! Meters (`0x30` METERS_RX, `0x31` METERS_TX): a 12-byte header and 8-byte entries
//! (plans/transceiver-wire.md section 3.9).

pub const TYPE_RX: u8 = 0x30;
pub const TYPE_TX: u8 = 0x31;

pub const SIGNAL: u8 = 0x01;
/// The passband's SNR, dB (FLAG_GATED: the squelch is closed).
pub const SNR: u8 = 0x02;
pub const RX_AGC_GAIN: u8 = 0x03;
/// The receiver's NR load, 0.01 % (FLAG_OVER_LIMIT: it couldn't keep up and stood aside; 0: resting, nobody uses
/// the receiver's audio).
pub const NR_LOAD: u8 = 0x04;
/// The strongest steady carrier in the receiver's passband: its offset from the dial, Hz (peak: how far it stands
/// over the noise, 0.01 dB); FLAG_STALE: none.
pub const CARRIER: u8 = 0x05;
pub const ADC_PEAK: u8 = 0x10;
pub const ADC_CLIPS: u8 = 0x11;
pub const TEMPERATURE: u8 = 0x12;
pub const LOST: u8 = 0x13;
pub const CLIP_LIGHT: u8 = 0x14;
pub const LNA_GAIN: u8 = 0x15;

pub const FLAG_STALE: u8 = 1;
pub const FLAG_OVER_RANGE: u8 = 2;
pub const FLAG_OVER_LIMIT: u8 = 4;
/// SNR: the receiver's squelch is closed.
pub const FLAG_GATED: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub subject: u16,
    pub kind: u8,
    pub flags: u8,
    pub value: i16,
    pub peak: i16,
}

/// A value in hundredths, saturated to i16.
pub fn centi(v: f32) -> i16 {
    if v.is_nan() { i16::MIN } else { (v * 100.0).round().clamp(-32767.0, 32767.0) as i16 }
}

pub fn encode(ty: u8, seq: u16, tick: u64, entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + 8 * entries.len());
    out.push(ty);
    out.push(12);
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&tick.to_le_bytes()[..6]);
    out.push(entries.len().min(255) as u8);
    out.push(8);
    for e in entries.iter().take(255) {
        out.extend_from_slice(&e.subject.to_le_bytes());
        out.push(e.kind);
        out.push(e.flags);
        out.extend_from_slice(&e.value.to_le_bytes());
        out.extend_from_slice(&e.peak.to_le_bytes());
    }
    out
}

/// The skimmer's I/Q (`0x24`): a 24-byte header, then i16 pairs.
pub mod skim {
    pub const TYPE: u8 = 0x24;
    pub const HLEN: usize = 24;
    /// The samples don't follow on from the channel's last.
    pub const FLAG_GAP: u8 = 1;

    /// `type, hlen, u16 channel, u16 seq, u8 flags, u8 0, u32 rate, f32 scale, i64 utc_ns`, then I and Q, each an i16
    /// to be multiplied by `scale` (the block's own: its largest value fills the 16 bits). `utc_ns`: the first
    /// sample's time at the antenna (0: unknown).
    pub fn frame(
        chan: u16,
        seq: u16,
        gap: bool,
        rate: u32,
        utc_ns: i64,
        iq: impl Iterator<Item = (f32, f32)> + Clone,
    ) -> Vec<u8> {
        let peak = iq.clone().fold(0f32, |m, (i, q)| m.max(i.abs()).max(q.abs()));
        let scale = if peak > 0.0 && peak.is_finite() { peak / 32767.0 } else { 1.0 };
        let mut out = Vec::with_capacity(HLEN + 4 * iq.size_hint().0);
        out.extend_from_slice(&[TYPE, HLEN as u8]);
        out.extend_from_slice(&chan.to_le_bytes());
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&[if gap { FLAG_GAP } else { 0 }, 0]);
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&scale.to_le_bytes());
        out.extend_from_slice(&utc_ns.to_le_bytes());
        for (i, q) in iq {
            for v in [i, q] {
                out.extend_from_slice(&((v / scale).round().clamp(-32767.0, 32767.0) as i16).to_le_bytes());
            }
        }
        out
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_frame_keeps_a_weak_signal() {
            // (far under what 16 bits of full scale would hold)
            let iq = [(1e-6f32, -2e-6f32), (0.0, 5e-7)];
            let f = frame(513, 7, true, 4000, 123_456_789_012, iq.iter().copied());
            assert_eq!(f.len(), 24 + 8);
            assert_eq!(f[..12], [0x24, 24, 1, 2, 7, 0, 1, 0, 0xa0, 0x0f, 0, 0]);
            let scale = f32::from_le_bytes(f[12..16].try_into().unwrap());
            assert_eq!(i64::from_le_bytes(f[16..24].try_into().unwrap()), 123_456_789_012);
            let got: Vec<f32> = f[24..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 * scale).collect();
            for (g, w) in got.iter().zip([1e-6, -2e-6, 0.0, 5e-7]) {
                assert!((g - w).abs() < 1e-10, "{g} {w}");
            }
            let silent = frame(1, 0, false, 750, 0, [(0.0f32, 0.0f32)].into_iter());
            assert_eq!(&silent[24..], [0, 0, 0, 0]);
            assert_eq!(silent[6], 0);
        }
    }
}

/// Receive audio (`0x20`): the 16-byte header (section 5.1).
pub mod audio {
    pub const TYPE: u8 = 0x20;
    /// The same layout on /ws/tx: the TX monitor's processed audio.
    pub const TYPE_TX_MONITOR: u8 = 0x22;
    /// The same layout on /ws/tx: the server computer's microphone (`TxHostMic`), 20 ms frames, the tick field the
    /// frame's number.
    pub const TYPE_HOST_MIC: u8 = 0x23;
    /// The same layout on /ws/rx, page to server: audio the page made for a receiver (RADE's decoded speech), for
    /// the server computer's device it plays on (`HostAudioRoute.page_audio`). 48 kHz mono, 20 ms frames; the tick
    /// field unused.
    pub const TYPE_PAGE_AUDIO: u8 = 0x25;
    pub const HLEN: usize = 16;
    pub const HLEN_UTC: usize = 24;
    pub const CODEC_PCM: u8 = 0;
    pub const CODEC_OPUS: u8 = 1;
    pub const FLAG_DISCONTINUITY: u8 = 1;
    pub const FLAG_CONFIG_CHANGED: u8 = 2;
    /// Mic audio (`0x21`): VOX wants this frame measured (answered by `TxVox`, the tick the frame's number).
    pub const FLAG_MIC_VOX: u8 = 4;
    /// Mic audio (`0x21`): for VOX only, not for the transmitter (VOX listening between overs).
    pub const FLAG_MIC_VOX_ONLY: u8 = 8;

    /// A page-audio frame (`0x25`): (receiver, codec, payload); None if it isn't one or is short.
    pub fn parse_page_audio(frame: &[u8]) -> Option<(u16, u8, &[u8])> {
        let (t, h, payload) = crate::split(frame)?;
        if t != TYPE_PAGE_AUDIO || h.len() < HLEN {
            return None;
        }
        Some((u16::from_le_bytes([h[2], h[3]]), h[6], payload))
    }

    pub fn rate_code(rate: u32) -> u8 {
        match rate {
            12_000 => 1,
            24_000 => 2,
            _ => 3,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn header(
        out: &mut Vec<u8>,
        receiver: u16,
        seq: u16,
        codec: u8,
        flags: u8,
        tick: u64,
        rate: u32,
        channels: u8,
    ) {
        out.push(TYPE);
        out.push(HLEN as u8);
        out.extend_from_slice(&receiver.to_le_bytes());
        out.extend_from_slice(&seq.to_le_bytes());
        out.push(codec);
        out.push(flags);
        out.extend_from_slice(&tick.to_le_bytes()[..6]);
        out.push(rate_code(rate));
        out.push((channels & 15) | if codec == CODEC_OPUS { 1 << 4 } else { 0 });
    }

    /// The header with its UTC stamp (receive audio, server to client): `hlen` 24, bytes 16–23 the time of the first
    /// sample the payload represents at the antenna, ns since the Unix epoch (i64; 0: unknown). A reader goes by
    /// `hlen`, so one that knows only the 16 bytes skips the stamp.
    #[allow(clippy::too_many_arguments)]
    pub fn header_utc(
        out: &mut Vec<u8>,
        receiver: u16,
        seq: u16,
        codec: u8,
        flags: u8,
        tick: u64,
        rate: u32,
        channels: u8,
        utc_ns: i64,
    ) {
        header(out, receiver, seq, codec, flags, tick, rate, channels);
        out[1] = HLEN_UTC as u8;
        out.extend_from_slice(&utc_ns.to_le_bytes());
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn page_audio_parses() {
            // (as the page builds it: the audio header, its type 0x25)
            let mut f = Vec::new();
            header(&mut f, 0x1234, 7, CODEC_OPUS, 0, 0, 48_000, 1);
            f[0] = TYPE_PAGE_AUDIO;
            f.extend_from_slice(&[9, 8, 7]);
            assert_eq!(parse_page_audio(&f), Some((0x1234, CODEC_OPUS, &[9u8, 8, 7][..])));
            // another type, or a short header: not one
            let mut g = f.clone();
            g[0] = TYPE;
            assert_eq!(parse_page_audio(&g), None);
            assert_eq!(parse_page_audio(&[TYPE_PAGE_AUDIO, 4, 1, 0]), None);
        }
    }
}
