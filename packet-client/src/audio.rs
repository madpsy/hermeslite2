//! The receiver's audio: from the server's frames to the modem's rate, through the modem, and the frames heard; and
//! whether the channel is in use.

use std::time::{Duration, Instant};

use wire::meters::audio as af;

/// An audio frame of the server's, uncompressed.
#[derive(Debug, PartialEq)]
pub struct Frame {
    pub receiver: u32,
    pub rate: u32,
    /// Some was lost, or the receiver began afresh, ahead of it.
    pub gap: bool,
    /// The first sample's time, ns since 1970 (0: not known).
    pub utc_ns: i64,
    /// One channel (two: their mean).
    pub x: Vec<f32>,
}

/// None: not audio, or not PCM.
pub fn parse(frame: &[u8]) -> Option<Frame> {
    let (t, h, body) = wire::split(frame)?;
    if t != af::TYPE || h.len() < af::HLEN || h[6] != af::CODEC_PCM {
        return None;
    }
    let ch = (h[15] & 15).max(1) as usize;
    let s: Vec<f32> = body.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32 / 32_768.0).collect();
    Some(Frame {
        receiver: u16::from_le_bytes([h[2], h[3]]) as u32,
        rate: match h[14] {
            1 => 12_000,
            2 => 24_000,
            _ => 48_000,
        },
        gap: h[7] & af::FLAG_DISCONTINUITY != 0,
        utc_ns: h.get(16..24).map_or(0, |b| i64::from_le_bytes(b.try_into().unwrap())),
        x: if ch == 1 { s } else { s.chunks_exact(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect() },
    })
}

/// To a whole fraction of the rate: a windowed-sinc low-pass (Blackman, 4.8 kHz) and every `by`th sample, blocks of any
/// length joined without a seam. (As the page's.)
pub struct Decimate {
    by: usize,
    taps: Vec<f32>,
    x: Vec<f32>,
    /// Where in the next block the next output sample falls.
    at: usize,
}

impl Decimate {
    pub fn new(rate: u32, to: u32) -> Decimate {
        let by = (rate / to) as usize;
        let n = 24 * by - 1;
        let (fc, m) = (4_800.0 / rate as f64, (n - 1) as f64);
        let tau = std::f64::consts::TAU;
        let h: Vec<f64> = (0..n)
            .map(|i| {
                let x = i as f64 - m / 2.0;
                let sinc = if x == 0.0 { 2.0 * fc } else { (tau * fc * x).sin() / (std::f64::consts::PI * x) };
                sinc * (0.42 - 0.5 * (tau * i as f64 / m).cos() + 0.08 * (2.0 * tau * i as f64 / m).cos())
            })
            .collect();
        let sum: f64 = h.iter().sum();
        Decimate { by, taps: h.iter().map(|v| (v / sum) as f32).collect(), x: vec![0.0; n - 1], at: 0 }
    }

    pub fn process(&mut self, x: &[f32]) -> Vec<f32> {
        self.x.extend_from_slice(x);
        let mut out = Vec::with_capacity(x.len() / self.by + 1);
        while self.at < x.len() {
            // (the filter is the same from either end)
            out.push(self.x[self.at..self.at + self.taps.len()].iter().zip(&self.taps).map(|(a, b)| a * b).sum());
            self.at += self.by;
        }
        self.at -= x.len();
        self.x.drain(..x.len());
        out
    }

    pub fn reset(&mut self) {
        self.x.fill(0.0);
        self.at = 0;
    }
}

/// A frame of packet heard, without its FCS.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    pub data: Vec<u8>,
    pub how: String,
    pub utc_ns: i64,
}

pub struct Decoder {
    rx: packet::rx::Receiver,
    rate: u32,
    down: Option<(u32, Decimate)>,
    /// Samples given to the receiver.
    fed: u64,
}

impl Decoder {
    pub fn new(s: packet::rx::Settings) -> Decoder {
        Decoder { rx: packet::rx::Receiver::new(s), rate: s.modem.rate(), down: None, fed: 0 }
    }

    /// Whether audio at this rate will do.
    pub fn takes(&self, rate: u32) -> bool {
        rate >= self.rate && rate.is_multiple_of(self.rate)
    }

    /// `now_ns`: the time, for audio that has none on it.
    pub fn feed(&mut self, f: &Frame, now_ns: i64) -> Vec<Heard> {
        let low;
        let x = if f.rate == self.rate {
            &f.x
        } else {
            if self.down.as_ref().is_none_or(|d| d.0 != f.rate) {
                self.down = Some((f.rate, Decimate::new(f.rate, self.rate)));
            }
            let d = &mut self.down.as_mut().unwrap().1;
            if f.gap {
                d.reset();
            }
            low = d.process(&f.x);
            &low
        };
        let ns = |samples: i64| samples * 1_000_000_000 / self.rate as i64;
        let first = if f.utc_ns != 0 { f.utc_ns } else { now_ns - ns(x.len() as i64) };
        self.rx.feed(x);
        let from = self.fed as i64;
        self.fed += x.len() as u64;
        self.rx
            .take()
            .into_iter()
            .map(|h| Heard { data: h.data, how: h.how, utc_ns: first + ns(h.at as i64 - from) })
            .collect()
    }

    pub fn busy(&self) -> bool {
        self.rx.busy()
    }
}

/// Listened to this long before the channel can be taken as clear.
const LISTEN: Duration = Duration::from_millis(500);
/// No audio for this long: nothing is known of the channel.
const SILENT: Duration = Duration::from_secs(1);

/// What's known of the channel.
#[derive(Default)]
pub struct Channel {
    listened: Duration,
    pub last: Option<Instant>,
    dcd: bool,
    /// The radio transmits, by the transmitter's word.
    pub keyed: bool,
}

impl Channel {
    pub fn heard(&mut self, f: &Frame, dcd: bool, now: Instant) {
        self.last = Some(now);
        self.dcd = dcd;
        // (nothing at all: the receiver is muted, the radio transmitting; an antenna always gives noise)
        if self.keyed || f.x.iter().all(|&v| v == 0.0) {
            self.listened = Duration::ZERO;
        } else {
            self.listened += Duration::from_secs_f64(f.x.len() as f64 / f.rate as f64);
        }
    }

    /// Whether a frame has to wait: someone sends, or it isn't known that nobody does.
    pub fn busy(&self, now: Instant) -> bool {
        self.keyed || self.dcd || self.listened < LISTEN || self.last.is_none_or(|t| now.duration_since(t) > SILENT)
    }

    pub fn silent(&self, now: Instant) -> bool {
        self.last.is_none_or(|t| now.duration_since(t) > SILENT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use packet::Modem;

    fn wire_frame(x: &[f32], rate: u32, ch: u8, utc: i64) -> Vec<u8> {
        let mut b = Vec::new();
        af::header_utc(&mut b, 7, 1, af::CODEC_PCM, af::FLAG_DISCONTINUITY, 99, rate, ch, utc);
        x.iter().for_each(|v| b.extend_from_slice(&((v * 32_768.0) as i16).to_le_bytes()));
        b
    }

    #[test]
    fn a_frame_of_the_servers() {
        let f = parse(&wire_frame(&[0.5, -0.25], 12_000, 1, 5)).unwrap();
        assert_eq!(f, Frame { receiver: 7, rate: 12_000, gap: true, utc_ns: 5, x: vec![0.5, -0.25] });
        assert_eq!(parse(&wire_frame(&[0.5, -0.25, 1.0 / 2.0, 0.0], 48_000, 2, 0)).unwrap().x, [0.125, 0.25]);
        let mut opus = wire_frame(&[0.0], 48_000, 1, 0);
        opus[6] = af::CODEC_OPUS;
        assert_eq!(parse(&opus), None);
        assert!(parse(&[]).is_none() && parse(&[0x20, 40, 1]).is_none() && parse(&[1, 2, 3]).is_none());
    }

    #[test]
    fn decimated_the_audio_band_stays_and_what_would_fold_into_it_goes() {
        for rate in [24_000u32, 48_000] {
            let tone = |hz: f64| -> Vec<f32> {
                (0..rate).map(|i| (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin() as f32).collect()
            };
            let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
            for hz in [300.0, 1_700.0, 3_300.0] {
                let out = Decimate::new(rate, 12_000).process(&tone(hz));
                assert_eq!(out.len(), 12_000);
                assert!(
                    (rms(&out[100..]) - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01,
                    "{rate} {hz}: {}",
                    rms(&out[100..])
                );
            }
            assert!(rms(&Decimate::new(rate, 12_000).process(&tone(9_500.0))[100..]) < 0.0005);
            // In blocks of any length, the same.
            let (x, mut d, mut parts, mut at) = (tone(1_000.0), Decimate::new(rate, 12_000), Vec::new(), 0);
            for n in [7, 960, 13, 1_001, 3].into_iter().cycle() {
                let to = (at + n).min(x.len());
                parts.extend(d.process(&x[at..to]));
                at = to;
                if at == x.len() {
                    break;
                }
            }
            assert_eq!(parts, Decimate::new(rate, 12_000).process(&x));
        }
    }

    /// A signal of the server's own encoder, heard at each rate the audio may come at; each frame's time is its end's.
    #[test]
    fn frames_are_read_and_timed() {
        for (modem, il2p) in [
            (Modem::Afsk300, packet::Il2p::Off),
            (Modem::Afsk300, packet::Il2p::Both),
            (Modem::Bpsk300, packet::Il2p::Both),
            (Modem::Ruh9600, packet::Il2p::Off),
        ] {
            let frame = packet::ax25::ui("M0ABC-7", "CQ", &[], b"a headless TNC").unwrap();
            let hz = if modem.fm_only() { 1_700.0 } else { 850.0 };
            let set = packet::tx::Settings { hz, il2p, il2p_crc: true, ..packet::tx::Settings::new(modem) };
            let mut tx = packet::tx::Transmitter::new(set);
            tx.push(&frame).unwrap();
            let (mut x, mut b) = (vec![0f32; modem.rate() as usize / 2], [0f32; 960]);
            loop {
                let n = tx.fill(&mut b);
                x.extend(b[..n].iter().map(|v| v * 0.3));
                if n < b.len() {
                    break;
                }
            }
            let end = x.len() as f64 / modem.rate() as f64;
            x.resize(x.len() + 2 * modem.rate() as usize, 0.0);
            // (a little noise, as there always is: in none at all nothing says that the signal ended)
            let mut r = 1u32;
            x.iter_mut().for_each(|v| {
                r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *v += (r as f32 / u32::MAX as f32 - 0.5) * 0.004;
            });
            let s = packet::rx::Settings { hz, il2p, il2p_crc: true, ..packet::rx::Settings::new(modem) };
            let mut d = Decoder::new(s);
            assert!(d.takes(48_000) && d.takes(12_000) == (modem.rate() == 12_000));
            let (mut got, mut busy, mut at) = (Vec::new(), false, 0);
            for c in x.chunks(240) {
                let f = Frame {
                    receiver: 1,
                    rate: modem.rate(),
                    gap: false,
                    utc_ns: 1_000_000_000_000 + at * 1_000_000_000 / modem.rate() as i64,
                    x: c.to_vec(),
                };
                at += c.len() as i64;
                got.extend(d.feed(&f, 0));
                busy |= d.busy();
            }
            assert_eq!(got.len(), 1, "{modem:?} {il2p:?}");
            assert_eq!(got[0].data, frame);
            let t = (got[0].utc_ns - 1_000_000_000_000) as f64 / 1e9;
            assert!(busy && (t - end).abs() < 0.3, "{modem:?}: at {t:.2} s, sent till {end:.2}");
            assert!(!d.busy(), "{modem:?}: clear again");
        }
    }

    #[test]
    fn the_channel_is_in_use_till_its_known_to_be_clear() {
        let t = Instant::now();
        let f = |v: f32| Frame { receiver: 1, rate: 12_000, gap: false, utc_ns: 0, x: vec![v; 1_200] };
        let mut c = Channel::default();
        assert!(c.busy(t) && c.silent(t));
        for _ in 0..4 {
            c.heard(&f(0.1), false, t);
            assert!(c.busy(t), "not listened to for long");
        }
        c.heard(&f(0.1), false, t);
        assert!(!c.busy(t));
        c.heard(&f(0.1), true, t);
        assert!(c.busy(t), "someone sends");
        c.heard(&f(0.1), false, t);
        assert!(!c.busy(t));
        assert!(c.busy(t + Duration::from_millis(1_100)), "no audio");
        c.heard(&f(0.0), false, t);
        c.heard(&f(0.1), false, t);
        assert!(c.busy(t), "muted till just now");
    }
}
