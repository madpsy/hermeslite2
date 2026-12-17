use crate::Error;
use std::io::Read;

/// One packet of audio from the stream.
#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    /// When the first sample was taken: Unix time in nanoseconds, on the server's (GPS-disciplined where it has
    /// one) clock.
    pub utc_ns: u64,
    pub rate: u32,
    /// 1 for demodulated audio, 2 for IQ (I then Q).
    pub channels: u8,
    /// Interleaved, −1..1.
    pub samples: Vec<f32>,
    /// The baseband power in dBFS, when the packet carries it (full headers from version 2 on).
    pub power_dbfs: Option<f32>,
    /// The noise in dBFS: the power in the demodulator's passband from version 3 (so power − noise is the SNR),
    /// the density N0 in dBFS/Hz on version 2.
    pub noise_dbfs: Option<f32>,
}

const MAGIC_FULL: u16 = 0x5043;
const MAGIC_MINIMAL: u16 = 0x504D;
const FULL_V1: usize = 29;
const FULL_V2: usize = 37;
const MINIMAL: usize = 13;
/// The server's "no reading": anything at or below this.
const UNAVAILABLE: f32 = -998.0;
/// A packet is 20 ms; the widest IQ mode (384 kHz stereo) makes about 31 kB of one. Anything far past that is
/// not audio.
const MAX_PACKET: u64 = 1 << 20;

/// One pcm-zstd binary frame (a whole zstd frame; a full or minimal header inside; header fields little-endian,
/// the PCM big-endian i16), versions 1 to 3. The minimal header carries no rate or channels: pass the last full
/// header's (`last`).
pub fn decode_pcm_zstd(frame: &[u8], last: Option<(u32, u8)>) -> Result<Packet, Error> {
    let mut src = frame;
    let mut dec = ruzstd::decoding::StreamingDecoder::new(&mut src)
        .map_err(|e| Error::Protocol(format!("audio frame is not zstd ({e})")))?;
    let mut p = Vec::with_capacity(frame.len() * 4);
    (&mut dec)
        .take(MAX_PACKET + 1)
        .read_to_end(&mut p)
        .map_err(|e| Error::Protocol(format!("audio frame did not decompress ({e})")))?;
    if p.len() as u64 > MAX_PACKET {
        return Err(Error::Protocol("audio frame too large".into()));
    }
    decode_packet(&p, last)
}

/// The decompressed packet.
fn decode_packet(p: &[u8], last: Option<(u32, u8)>) -> Result<Packet, Error> {
    if p.len() < 3 {
        return Err(Error::Protocol("audio packet too short".into()));
    }
    let version = p[2];
    let (utc_ns, rate, channels, power, noise, data) = match u16::from_le_bytes([p[0], p[1]]) {
        MAGIC_FULL => {
            let size = match version {
                1 => FULL_V1,
                2 | 3 => FULL_V2,
                v => {
                    return Err(Error::Protocol(format!(
                        "audio protocol version {v} is not one this reads"
                    )));
                }
            };
            if p.len() < size {
                return Err(Error::Protocol("audio header cut short".into()));
            }
            // [3] is the format (2, pcm-zstd); [12..20] the same time in milliseconds, kept for old clients
            let rate = u32_le(&p[20..]);
            let channels = p[24];
            let (power, noise) = if size == FULL_V2 {
                (reading(&p[25..]), reading(&p[29..]))
            } else {
                (None, None)
            };
            (u64_le(&p[4..]), rate, channels, power, noise, &p[size..])
        }
        MAGIC_MINIMAL => {
            if p.len() < MINIMAL {
                return Err(Error::Protocol("audio header cut short".into()));
            }
            let (rate, channels) =
                last.ok_or_else(|| Error::Protocol("audio without its format (no full header yet)".into()))?;
            (u64_le(&p[3..]), rate, channels, None, None, &p[MINIMAL..])
        }
        m => return Err(Error::Protocol(format!("not an audio packet (magic {m:#06x})"))),
    };
    if rate == 0 || channels == 0 {
        return Err(Error::Protocol(format!("audio format {rate} Hz, {channels} channels")));
    }
    if data.len() % (2 * channels as usize) != 0 {
        return Err(Error::Protocol(format!(
            "{} bytes of audio is not whole {channels}-channel samples",
            data.len()
        )));
    }
    let samples = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_be_bytes(*b) as f32 / 32768.0)
        .collect();
    Ok(Packet {
        utc_ns,
        rate,
        channels,
        samples,
        power_dbfs: power,
        noise_dbfs: noise,
    })
}

fn u32_le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn u64_le(b: &[u8]) -> u64 {
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

fn reading(b: &[u8]) -> Option<f32> {
    let v = f32::from_bits(u32_le(b));
    (v > UNAVAILABLE && v.is_finite()).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The values tests/data's frames were made from.
    const T0: u64 = 1765965600123456789;
    const MONO: [i16; 8] = [0, 1, -1, 32767, -32768, 1000, -1000, 12345];

    fn data(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn f(s: &[i16]) -> Vec<f32> {
        s.iter().map(|&x| x as f32 / 32768.0).collect()
    }

    #[test]
    fn v1_full_then_minimal() {
        let p = decode_pcm_zstd(&data("v1_full_mono12k.zst"), None).unwrap();
        assert_eq!(
            p,
            Packet {
                utc_ns: T0,
                rate: 12000,
                channels: 1,
                samples: f(&MONO),
                power_dbfs: None,
                noise_dbfs: None
            }
        );
        assert_eq!(p.samples[3], 32767.0 / 32768.0);
        assert_eq!(p.samples[4], -1.0);
        let m = decode_pcm_zstd(&data("v1_minimal_mono12k.zst"), Some((12000, 1))).unwrap();
        assert_eq!(
            m,
            Packet {
                utc_ns: T0 + 20_000_000,
                rate: 12000,
                channels: 1,
                samples: f(&[7, -7, 300, -300]),
                power_dbfs: None,
                noise_dbfs: None
            }
        );
    }

    #[test]
    fn v2_full() {
        let p = decode_pcm_zstd(&data("v2_full_mono12k.zst"), None).unwrap();
        assert_eq!(
            p,
            Packet {
                utc_ns: T0,
                rate: 12000,
                channels: 1,
                samples: f(&MONO),
                power_dbfs: Some(-42.5),
                noise_dbfs: Some(-130.25)
            }
        );
    }

    #[test]
    fn v3_full_mono_and_iq() {
        let p = decode_pcm_zstd(&data("v3_full_mono12k.zst"), None).unwrap();
        assert_eq!((p.power_dbfs, p.noise_dbfs), (Some(-55.0), Some(-91.5)));
        assert_eq!(p.samples, f(&MONO));
        let iq = decode_pcm_zstd(&data("v3_full_iq48k.zst"), Some((12000, 1))).unwrap();
        assert_eq!(
            iq,
            Packet {
                utc_ns: T0 + 1_000_000,
                rate: 48000,
                channels: 2,
                samples: f(&[100, -100, 200, -200, 32767, -32768, 0, 5]),
                // -999: no reading
                power_dbfs: None,
                noise_dbfs: None,
            }
        );
    }

    #[test]
    fn v3_minimal_takes_the_last_format() {
        let frame = data("v3_minimal_iq48k.zst");
        let m = decode_pcm_zstd(&frame, Some((48000, 2))).unwrap();
        assert_eq!(
            m,
            Packet {
                utc_ns: T0 + 2_000_000,
                rate: 48000,
                channels: 2,
                samples: f(&[1, 2, 3, 4]),
                power_dbfs: None,
                noise_dbfs: None
            }
        );
        assert!(matches!(decode_pcm_zstd(&frame, None), Err(Error::Protocol(_))));
        // 4 samples are not whole 3-channel frames
        assert!(matches!(
            decode_pcm_zstd(&frame, Some((48000, 3))),
            Err(Error::Protocol(_))
        ));
    }

    #[test]
    fn compressed_blocks() {
        let p = decode_pcm_zstd(&data("v3_full_long12k.zst"), None).unwrap();
        let want: Vec<i16> = (0..960)
            .map(|i: i32| ((i % 48) * 40 - 960 + (i / 96) * 3) as i16)
            .collect();
        assert_eq!(p.samples, f(&want));
        assert_eq!(
            (p.rate, p.channels, p.power_dbfs, p.noise_dbfs),
            (12000, 1, Some(-20.0), Some(-80.0))
        );
    }

    #[test]
    fn bad_frames() {
        assert!(matches!(
            decode_pcm_zstd(b"not zstd at all", None),
            Err(Error::Protocol(_))
        ));
        let mut cut = data("v3_full_long12k.zst");
        cut.truncate(cut.len() / 2);
        assert!(decode_pcm_zstd(&cut, None).is_err());
    }

    #[test]
    fn bad_packets() {
        let full = |version: u8, rate: u32, channels: u8, pcm: &[u8]| {
            let mut p = vec![0x43, 0x50, version, 2];
            p.extend(T0.to_le_bytes());
            p.extend((T0 / 1_000_000).to_le_bytes());
            p.extend(rate.to_le_bytes());
            p.push(channels);
            p.extend(if version == 1 {
                vec![0; 4]
            } else {
                [(-3.0f32).to_le_bytes(), (-9.0f32).to_le_bytes(), [0; 4]].concat()
            });
            p.extend(pcm);
            p
        };
        let ok = decode_packet(&full(3, 24000, 1, &[0x80, 0x00, 0x7f, 0xff]), None).unwrap();
        assert_eq!(ok.samples, [-1.0, 32767.0 / 32768.0]);
        assert_eq!((ok.power_dbfs, ok.noise_dbfs), (Some(-3.0), Some(-9.0)));
        assert!(matches!(
            decode_packet(&full(4, 24000, 1, &[]), None),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            decode_packet(&full(3, 0, 1, &[]), None),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            decode_packet(&full(3, 12000, 0, &[]), None),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            decode_packet(&full(3, 12000, 1, &[1]), None),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            decode_packet(&full(2, 12000, 1, &[])[..30], None),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            decode_packet(&[0x4d, 0x50, 1, 0, 0], Some((12000, 1))),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            decode_packet(&[0x00, 0x00, 1, 0, 0], None),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(decode_packet(&[0x43], None), Err(Error::Protocol(_))));
        // empty audio is still a packet (silence while muted)
        assert!(decode_packet(&full(1, 12000, 1, &[]), None).unwrap().samples.is_empty());
    }
}
