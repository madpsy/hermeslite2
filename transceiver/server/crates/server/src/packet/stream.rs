//! One packet transmission: the modem's audio, raised to the transmitter's 48 kHz, as an engine data stream; and what
//! each modem's signal needs of the transmitter (its band, its envelope, FM's deviation).

use std::time::Instant;

use engine::tx::{DataStream, Emission, Envelope};
use packet::Modem;
use packet::tx::{Settings, Transmitter};

/// The interpolator from the modems' 12 kHz to the transmitter's 48 kHz: 24 input samples either side, cut at 6 kHz,
/// Kaiser β 8. Flat to 4.5 kHz (past every modem's band) with the images from 7.5 kHz up 80 dB down, and a delay of
/// exactly 24 input samples (2 ms), the same at every frequency. (TCI's `Upsampler`, made for speech, already falls
/// off above 3.4 kHz.)
pub(super) const SIDE: usize = 24;
pub(super) const CUT_HZ: f64 = 6_000.0;
pub(super) const BETA: f64 = 8.0;

/// The 12 kHz modems' level on FM. Their samples reach full scale, and between them the wave goes over it, more with some
/// data, and some centres, than others: the modulator would clip that in FM. So each is as far under as its worst needs
/// (of 400 frames): −0.45 to −1.1 dB, and −1.4 for ARDOP packet's wide modes, many carriers cut at full scale (all of
/// its modes, so that they're alike).
fn level(m: Modem) -> f32 {
    match m {
        Modem::Ardop => 0.85,
        Modem::Bpsk2400 => 0.88,
        Modem::Afsk600 => 0.9,
        Modem::Afsk300 | Modem::Afsk2400 | Modem::Qpsk4800 | Modem::V26b2400 => 0.92,
        Modem::Qpsk3600 | Modem::Psk8_4800 => 0.93,
        _ => 0.95,
    }
}

/// The same on a sideband, where it's the envelope's peaks that count, not the wave's own: the worst of each modem's
/// (of 400 frames, through the transmitter's filter) at −0.2 dBFS, just under the ALC, as loud as it can go with nothing
/// cut. Most frames' highest is up to 1 dB less.
fn sideband_level(s: &Settings) -> f32 {
    match s.modem {
        Modem::Ardop => match s.ardop_mode {
            0..=1 | 4 => 1.03,
            2 => 1.01,
            3 => 0.99,
            5 => 0.94,
            // (many carriers, cut at full scale by the modem)
            6 | 7 => 0.82,
            8 | 10 | 12 => 0.84,
            11 => 0.83,
            _ => 0.81,
        },
        Modem::Bpsk300 | Modem::Mpsk400 | Modem::Psk8_900 => 1.02,
        Modem::Bpsk600 | Modem::Qpsk600 => 1.01,
        Modem::Bpsk1200 => 0.99,
        Modem::Afsk1200 => 0.98,
        Modem::Afsk300 => 0.97,
        Modem::V26b2400 => 0.96,
        Modem::Afsk600 | Modem::V26a2400 => 0.95,
        Modem::Qpsk2400 => 0.93,
        Modem::Bpsk2400 | Modem::Qpsk4800 => 0.9,
        Modem::Afsk2400 | Modem::Qpsk3600 => 0.84,
        Modem::Psk8_4800 => 0.82,
        // (FM only)
        Modem::Ruh4800 | Modem::Ruh9600 => 1.0,
    }
}

/// The frames' words kept for the TX log, characters.
const TEXT_MAX: usize = 4_000;

/// Room each side of a modem's own band-pass (its 256-tap filter's slope), so the transmitter's filter, outside it,
/// takes nothing off the signal's edges, Hz.
const EDGE_HZ: f32 = 150.0;

/// The width of a modem's band, Hz: its own transmit band-pass (the original's figures).
fn width(s: &Settings) -> f32 {
    match s.modem {
        Modem::Afsk300 => 500.0,
        Modem::Afsk600 => 900.0,
        Modem::Afsk1200 => 1_600.0,
        Modem::Afsk2400 | Modem::Bpsk2400 | Modem::Qpsk3600 | Modem::Qpsk4800 | Modem::Psk8_4800 => 2_800.0,
        Modem::Bpsk1200 | Modem::Qpsk2400 | Modem::V26a2400 | Modem::V26b2400 => 2_500.0,
        Modem::Bpsk600 => 1_250.0,
        Modem::Bpsk300 | Modem::Qpsk600 | Modem::Psk8_900 => 625.0,
        Modem::Mpsk400 => 850.0,
        // (its 4FSK leader takes 500 Hz whatever carries the data)
        Modem::Ardop if s.ardop_mode <= 4 => 500.0,
        Modem::Ardop => 2_500.0,
        // (from nearly nothing up, FM only)
        Modem::Ruh4800 => 4_800.0,
        Modem::Ruh9600 => 8_000.0,
    }
}

/// What a modem's signal needs of the transmitter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub low_hz: f32,
    pub high_hz: f32,
    pub envelope: Envelope,
}

/// An FM receiver's audio is only as good as the sidebands it's given: the transmitter's last filter is the deviation
/// and the audio's top either side of the carrier, so a tone modem's top is put here, over its own (its own band-pass
/// has already cut its audio).
const FM_TOP_HZ: f32 = 5_000.0;

/// FM's deviation at the waveform's peak: ±3 kHz for tones (1200 baud's usual), ±2.4 kHz for G3RUH.
pub fn deviation(m: Modem) -> f32 {
    if m.fm_only() { 2_400.0 } else { 3_000.0 }
}

pub fn plan(s: &Settings, emission: Emission) -> Plan {
    let w = width(s);
    // (measured through the chain, in the tests: every one's envelope moves, the tone modems' too. Those are of constant
    // amplitude as they're made, but the original's band-pass, a little wider than the shift, leaves ripple on them)
    let envelope = Envelope::Peaked;
    if matches!(emission, Emission::Fm { .. }) {
        let top = if s.modem.fm_only() { w } else { (s.hz + w / 2.0 + EDGE_HZ).max(FM_TOP_HZ) };
        return Plan { low_hz: 0.0, high_hz: top, envelope };
    }
    let low_hz = (s.hz - w / 2.0 - EDGE_HZ).max(30.0);
    Plan { low_hz, high_hz: (s.hz + w / 2.0 + EDGE_HZ).max(low_hz + 50.0), envelope }
}

/// How long `frame` takes to send alone, s (its delay and tail with it), found by sending it nowhere; why it can't be.
pub fn seconds(s: &Settings, frame: &[u8]) -> Result<f64, String> {
    // (longer than any transmitter's time-out)
    const LIMIT_S: usize = 900;
    let mut t = Transmitter::new(*s);
    t.push(frame)?;
    let rate = s.modem.rate() as usize;
    let (mut n, mut b) = (0, [0f32; 4_096]);
    while n < LIMIT_S * rate {
        let k = t.fill(&mut b);
        n += k;
        if k < b.len() {
            break;
        }
    }
    Ok(n as f64 / rate as f64)
}

/// What of a frame's time alone is not its own: the delay before it and the tail after, shared by all of a
/// transmission. (ARDOP makes each frame whole, its own leader with it.)
pub fn shared_s(s: &Settings) -> f64 {
    if s.modem == Modem::Ardop { 0.0 } else { (s.txdelay_ms as f64 + s.txtail_ms as f64) / 1e3 }
}

/// A transmission as the transmitter pulls it.
pub struct Outgoing {
    set: Settings,
    /// The 12 kHz modems' level.
    level: f32,
    tx: Transmitter,
    up: Option<nr::Resampler>,
    /// 48 kHz samples made and not taken yet.
    out: Vec<f32>,
    /// Samples taken, and how far that is ahead of the air (`DataStream::set_lag`).
    taken: u64,
    lag: u64,
    /// The frames in it: how long each takes, and its words; and where each that's wholly made ended (48 kHz samples).
    frames: Vec<(f64, String)>,
    ends: Vec<u64>,
    /// Samples made, 48 kHz.
    made: u64,
    over: bool,
}

impl Outgoing {
    pub fn new(set: Settings) -> Outgoing {
        let up = 48_000 / set.modem.rate() as usize;
        Outgoing {
            set,
            level: level(set.modem),
            tx: Transmitter::new(set),
            up: (up > 1).then(|| nr::Resampler::new(up, 1, SIDE, 48_000.0 / up as f64, CUT_HZ, BETA)),
            out: Vec::new(),
            taken: 0,
            lag: 0,
            frames: Vec::new(),
            ends: Vec::new(),
            made: 0,
            over: false,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.set
    }

    /// As loud as it can be sent this way (before any of it is made): made for FM, a sideband takes more.
    pub fn sent_on(&mut self, emission: Emission) {
        self.level = match emission {
            Emission::Fm { .. } => level(self.set.modem),
            Emission::Usb | Emission::Lsb => sideband_level(&self.set),
        };
    }

    /// A frame to go in it, `secs` long alone.
    pub fn push(&mut self, frame: &[u8], secs: f64) -> Result<(), String> {
        self.tx.push(frame)?;
        let said = packet::ax25::describe(frame).trim().replace(['\r', '\n'], " ");
        let said = if said.is_empty() { format!("{} bytes", frame.len()) } else { said };
        self.frames.push((secs, said));
        Ok(())
    }

    /// How long it will be, s: what's been made of it, and what its frames still to go take.
    pub fn length_s(&self) -> f64 {
        let shared = shared_s(&self.set);
        let left: f64 = self.frames[self.ends.len()..].iter().map(|f| (f.0 - shared).max(0.0)).sum();
        self.made as f64 / 48_000.0 + left + shared
    }

    /// Whether a frame pushed now still goes in it (its tail has not begun).
    pub fn open(&self) -> bool {
        !self.over && self.tx.open()
    }

    /// The frames whose last sample has been made, and those of them that are off the air.
    pub fn made(&self) -> usize {
        self.ends.len()
    }
    pub fn gone(&self) -> usize {
        let on_air = self.taken.saturating_sub(self.lag);
        self.ends.iter().filter(|&&e| e <= on_air).count()
    }

    /// Make more: false once there's no more.
    fn make(&mut self) -> bool {
        if self.over {
            return false;
        }
        let mut b = [0f32; 480];
        let n = self.tx.fill(&mut b);
        let was = self.out.len();
        match &mut self.up {
            Some(u) => {
                b[..n].iter_mut().for_each(|v| *v *= self.level);
                u.process(&b[..n], &mut self.out);
                if n < b.len() {
                    // (what's in the interpolator)
                    u.process(&[0.0; SIDE], &mut self.out);
                }
            }
            None => self.out.extend_from_slice(&b[..n]),
        }
        self.made += (self.out.len() - was) as u64;
        self.over = n < b.len();
        // (the frames it says it has given out end somewhere in these samples: at their end, to be sure)
        while self.ends.len() < self.tx.sent().min(self.frames.len()) {
            self.ends.push(self.made);
        }
        !self.over
    }
}

impl DataStream for Outgoing {
    fn fill(&mut self, out: &mut [f32]) -> usize {
        while self.out.len() < out.len() && self.make() {}
        let n = self.out.len().min(out.len());
        out[..n].copy_from_slice(&self.out[..n]);
        self.out.drain(..n);
        self.taken += n as u64;
        n
    }

    fn set_lag(&mut self, samples: u64) {
        self.lag = samples;
    }

    /// The frames sent, in words.
    fn text(&self) -> String {
        // (at its end the last is still going through the chain: it has all gone if it was all taken)
        let n = if self.over && self.out.is_empty() { self.ends.len() } else { self.gone() };
        let mut s = String::new();
        for (_, w) in &self.frames[..n] {
            if s.len() + w.len() > TEXT_MAX {
                s.push_str(" …");
                break;
            }
            if !s.is_empty() {
                s.push_str(" | ");
            }
            s.push_str(w);
        }
        s
    }
}

/// When a data transmission that starts now would be on the air: keyed ahead of it.
pub fn soon(now: Instant) -> Instant {
    now + engine::tx::DATA_LEAD + std::time::Duration::from_millis(50)
}
