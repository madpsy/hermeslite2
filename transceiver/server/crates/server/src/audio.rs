//! Receive audio for one session's receiver: PCM or Opus frames (`0x20`, plans/transceiver-wire.md section 5.1).
//!
//! Opus is encoded the way the receiver project does it (`opus_support.go`): `OPUS_APPLICATION_AUDIO` (CELT), not VoIP (SILK),
//! complexity 5, 20 ms frames; here always at 48 kHz with the full band allowed, and a bitrate that follows the
//! passband so the codec never narrows the audio (48 kbit/s up to 3 kHz, 64 up to 6 kHz, 96 beyond, 128 at most).

use engine::AudioFrame;
use wire::meters::audio as af;
use wire::pb;

pub struct Stream {
    pub receiver: u16,
    pub codec: pb::Codec,
    /// Asked-for Opus bitrate (0: by passband).
    pub opus_bps_req: u32,
    pub opus_bps: u32,
    seq: u16,
    encoder: Option<opus::Encoder>,
    enc_channels: u8,
    lookahead: u32,
    last_rate: u32,
    last_channels: u8,
    next_tick: Option<u64>,
    buf: Vec<u8>,
    pcm: Vec<i16>,
}

pub fn opus_bps_for(width_hz: f64, req: u32) -> u32 {
    if req > 0 {
        return req.clamp(16_000, 128_000);
    }
    if width_hz <= 3_000.0 {
        48_000
    } else if width_hz <= 6_000.0 {
        64_000
    } else {
        96_000
    }
}

impl Stream {
    pub fn new(receiver: u16, codec: pb::Codec, opus_bps_req: u32) -> Stream {
        Stream {
            receiver,
            codec,
            opus_bps_req,
            opus_bps: 0,
            seq: 0,
            encoder: None,
            enc_channels: 0,
            lookahead: 0,
            last_rate: 0,
            last_channels: 0,
            next_tick: None,
            buf: vec![0u8; 4000],
            pcm: Vec::new(),
        }
    }

    /// Change the codec or bitrate (the next frame carries CONFIG_CHANGED).
    pub fn set(&mut self, codec: pb::Codec, opus_bps_req: u32, width_hz: f64) {
        if codec != self.codec {
            self.codec = codec;
            self.encoder = None;
            self.last_rate = 0;
        }
        self.opus_bps_req = opus_bps_req;
        let bps = opus_bps_for(width_hz, opus_bps_req);
        if bps != self.opus_bps {
            self.opus_bps = bps;
            if let Some(e) = self.encoder.as_mut() {
                let _ = e.set_bitrate(opus::Bitrate::Bits(bps as i32));
            }
        }
    }

    fn opus(&mut self, channels: u8) -> Option<&mut opus::Encoder> {
        if self.encoder.is_none() || self.enc_channels != channels {
            let ch = if channels == 2 { opus::Channels::Stereo } else { opus::Channels::Mono };
            match opus::Encoder::new(48_000, ch, opus::Application::Audio) {
                Ok(mut e) => {
                    let _ = e.set_complexity(5);
                    let _ = e.set_bitrate(opus::Bitrate::Bits(self.opus_bps.max(16_000) as i32));
                    let _ = e.set_max_bandwidth(opus::Bandwidth::Fullband);
                    self.lookahead = e.get_lookahead().unwrap_or(0).max(0) as u32;
                    self.encoder = Some(e);
                    self.enc_channels = channels;
                }
                Err(e) => {
                    tracing::error!("Opus encoder: {e}");
                    return None;
                }
            }
        }
        self.encoder.as_mut()
    }

    /// The wire message for a frame; `utc` gives a tick's time (ns since the Unix epoch), for the header's stamp.
    pub fn encode(&mut self, f: &AudioFrame, utc: &dyn Fn(u64) -> Option<i64>) -> Option<Vec<u8>> {
        // (a frame stamped at its source, an UberSDR instance's: a tick before it is that much earlier)
        let stamped = |t: u64| -> Option<i64> {
            match f.utc_ns {
                Some(u) => Some(u as i64 - (f.tick.saturating_sub(t) as i64 * 1_000_000_000 / engine::TICK_HZ as i64)),
                None => utc(t),
            }
        };
        let utc = &stamped;
        let mut flags = 0;
        if f.discontinuity || self.next_tick.is_some_and(|t| t != f.tick) {
            flags |= af::FLAG_DISCONTINUITY;
        }
        if f.rate != self.last_rate || f.channels != self.last_channels {
            flags |= af::FLAG_CONFIG_CHANGED;
            self.last_rate = f.rate;
            self.last_channels = f.channels;
        }
        let per_ch = f.samples.len() / f.channels.max(1) as usize;
        self.next_tick = Some(f.tick + per_ch as u64 * (engine::TICK_HZ / f.rate as u64));
        self.seq = self.seq.wrapping_add(1);
        let mut out = Vec::with_capacity(af::HLEN_UTC + 2 * f.samples.len());
        match self.codec {
            pb::Codec::Opus if f.rate == 48_000 => {
                let channels = f.channels;
                let lookahead = self.lookahead;
                let n = {
                    let buf = std::mem::take(&mut self.buf);
                    let mut buf = buf;
                    let r = self.opus(channels).map(|e| e.encode_float(&f.samples, &mut buf));
                    self.buf = buf;
                    match r {
                        Some(Ok(n)) => n,
                        Some(Err(e)) => {
                            tracing::warn!("Opus encode: {e}");
                            return None;
                        }
                        None => return None,
                    }
                };
                // The tick of the first sample the decoded packet represents.
                let tick = f.tick.saturating_sub(lookahead as u64 * (engine::TICK_HZ / 48_000));
                af::header_utc(
                    &mut out,
                    self.receiver,
                    self.seq,
                    af::CODEC_OPUS,
                    flags,
                    tick,
                    48_000,
                    channels,
                    utc(tick).unwrap_or(0),
                );
                out.extend_from_slice(&self.buf[..n]);
            }
            _ => {
                af::header_utc(
                    &mut out,
                    self.receiver,
                    self.seq,
                    af::CODEC_PCM,
                    flags,
                    f.tick,
                    f.rate,
                    f.channels,
                    utc(f.tick).unwrap_or(0),
                );
                self.pcm.clear();
                self.pcm.extend(f.samples.iter().map(|&x| (x.clamp(-1.0, 1.0) * 32767.0).round() as i16));
                for s in &self.pcm {
                    out.extend_from_slice(&s.to_le_bytes());
                }
            }
        }
        Some(out)
    }
}
