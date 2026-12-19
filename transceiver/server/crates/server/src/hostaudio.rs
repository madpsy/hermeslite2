//! The server computer's own audio devices (cpal: CoreAudio on macOS, WASAPI on Windows, ALSA on Linux): receivers
//! played on one (each page chooses, receiver by receiver), and a microphone taken from one for the transmitter.
//!
//! Receivers: a page's receiver set to a device here keeps streaming to the page as before (its decoders, recordings
//! and spectrum need it; the page stops playing it), and is also played here, at the level and pan the page's mix
//! gives it. Several on one device are mixed. Each has a small buffer of its own that the device's callback reads:
//! [`PRIME_S`] filled before it plays (again after running dry), its resampling nudged by up to [`DRIFT`] so the
//! buffer stays near that (the radio's clock and the sound card's never quite agree), and cut back if it ever
//! reaches [`MAX_S`].
//!
//! Microphone: the device's audio as 48 kHz mono, in numbered 20 ms frames ([`Framer`]), to each transmit
//! connection taking it. The connection sends every frame to its page, which treats it as its own microphone's (the
//! level, the spectrum, VOX, the noise gate's detector, VOX's lead), and gives the transmitter the frames the page
//! says to ([`MicGate`]): from a frame on (a VOX lead's first) until told to stop. The transmitter gets them as they
//! come, never by way of the page.
//!
//! Each device opened is held by a thread of its own (a stream can't always move between threads), as long as
//! anything uses it.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::{mpsc, oneshot};

/// The microphone's frames: 48 kHz, 20 ms.
pub const RATE: u32 = 48_000;
pub const FRAME: usize = 960;
/// A receiver's buffer: filled this far (s) before it plays, and kept near it.
pub const PRIME_S: f64 = 0.06;
/// A receiver's buffer cut back to [`PRIME_S`] if it reaches this (s).
pub const MAX_S: f64 = 0.25;
/// The most a receiver's resampling is nudged to keep its buffer near [`PRIME_S`] (0.1 %, 1.7 cents).
pub const DRIFT: f64 = 0.001;
/// Microphone frames kept for a start from an earlier frame (VOX's lead, and the time the page took to say): 1 s.
pub const MIC_KEEP: usize = 50;
/// The device's buffer asked for (frames; 10 ms at 48 kHz), where it lets us choose.
const DEVICE_FRAMES: u32 = 480;

// ---------------------------------------------------------------------------------------------------------------
// The devices there are

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Dev {
    /// cpal's id ("coreaudio:...", "wasapi:...", "alsa:..."): kept by the page, found again by it.
    pub id: String,
    pub name: String,
    /// The system's default.
    pub default: bool,
}

#[derive(Serialize, Debug, Default)]
pub struct Listing {
    /// The audio system (CoreAudio, WASAPI, ALSA).
    pub system: String,
    pub inputs: Vec<Dev>,
    pub outputs: Vec<Dev>,
    pub error: Option<String>,
}

/// The devices, as the system has them now (blocking: a moment, on some systems longer).
pub fn list() -> Listing {
    let host = cpal::default_host();
    let mut l = Listing { system: host.id().name().to_string(), ..Default::default() };
    let id_of = |d: Option<cpal::Device>| d.and_then(|d| d.id().ok()).map(|i| i.to_string());
    let def_in = id_of(host.default_input_device());
    let def_out = id_of(host.default_output_device());
    match host.devices() {
        Ok(ds) => {
            for d in ds {
                let Ok(id) = d.id() else { continue };
                let id = id.to_string();
                let name = d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| id.clone());
                if d.supports_input() {
                    l.inputs.push(Dev {
                        id: id.clone(),
                        name: name.clone(),
                        default: def_in.as_deref() == Some(id.as_str()),
                    });
                }
                if d.supports_output() {
                    l.outputs.push(Dev { default: def_out.as_deref() == Some(id.as_str()), id, name });
                }
            }
        }
        Err(e) => l.error = Some(e.to_string()),
    }
    l
}

/// Device `id` (""; the system's default), or the default if it isn't there (unplugged, renamed): the device, its
/// name, and whether it's the default in its place.
fn find(id: &str, input: bool) -> Result<(cpal::Device, String, bool), String> {
    let host = cpal::default_host();
    let named = || -> Option<cpal::Device> { host.device_by_id(&id.parse::<cpal::DeviceId>().ok()?) };
    let (dev, instead) = match (id.is_empty(), named()) {
        (false, Some(d)) => (d, false),
        (empty, _) => {
            let d = if input { host.default_input_device() } else { host.default_output_device() };
            (d.ok_or_else(|| format!("there's no {} device", if input { "input" } else { "output" }))?, !empty)
        }
    };
    let name = dev.description().map(|x| x.name().to_string()).unwrap_or_else(|_| id.to_string());
    Ok((dev, name, instead))
}

/// How well a sample format suits (lower better; None: not one this converts).
fn format_rank(f: SampleFormat) -> Option<u8> {
    match f {
        SampleFormat::F32 => Some(0),
        SampleFormat::I32 => Some(1),
        SampleFormat::I16 => Some(2),
        SampleFormat::F64 => Some(3),
        SampleFormat::U16 => Some(4),
        SampleFormat::I8 | SampleFormat::U8 => Some(5),
        _ => None,
    }
}

/// The configuration to open: 48 kHz if the device has it (no resampling then), the channels nearest those wanted
/// (1 for a microphone, 2 for a speaker), the best sample format; else the device's default.
fn pick(dev: &cpal::Device, input: bool) -> Result<cpal::SupportedStreamConfig, String> {
    let ranges: Vec<cpal::SupportedStreamConfigRange> = if input {
        dev.supported_input_configs().map_err(|e| e.to_string())?.collect()
    } else {
        dev.supported_output_configs().map_err(|e| e.to_string())?.collect()
    };
    let want = if input { 1i32 } else { 2 };
    let best = ranges
        .iter()
        .filter(|r| {
            format_rank(r.sample_format()).is_some() && r.min_sample_rate() <= RATE && RATE <= r.max_sample_rate()
        })
        .min_by_key(|r| {
            let c = r.channels() as i32;
            (if c >= want { c - want } else { 100 + want - c }, format_rank(r.sample_format()))
        });
    if let Some(r) = best {
        return Ok(r.with_sample_rate(RATE));
    }
    let d = if input { dev.default_input_config() } else { dev.default_output_config() }.map_err(|e| e.to_string())?;
    if format_rank(d.sample_format()).is_none() {
        return Err(format!("its sample format ({:?}) isn't one this can use", d.sample_format()));
    }
    Ok(d)
}

/// The stream's configuration, with a 10 ms device buffer where the device lets us choose.
fn stream_config(c: &cpal::SupportedStreamConfig, small: bool) -> cpal::StreamConfig {
    let mut s = c.config();
    if small && let cpal::SupportedBufferSize::Range { min, max } = c.buffer_size() {
        s.buffer_size = cpal::BufferSize::Fixed(DEVICE_FRAMES.clamp(*min, *max));
    }
    s
}

/// What a stream's error means: None if it plays on (an overrun, a default device changed), else why it stopped.
fn fatal(e: &cpal::Error) -> Option<String> {
    match e.kind() {
        cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied | cpal::ErrorKind::DeviceChanged => None,
        _ => Some(e.to_string()),
    }
}

/// The device a request opened: its name, and whether it's the default in place of one that isn't there.
#[derive(Clone, Debug)]
pub struct Opened {
    pub name: String,
    pub instead: bool,
}

/// Opens device `id` on a thread of its own (`build` makes its stream): what `build` gives, and the stream's
/// keeper (dropped: the stream stops and the thread ends).
async fn open<R: Send + 'static>(
    id: String,
    input: bool,
    build: impl FnOnce(&cpal::Device, &cpal::SupportedStreamConfig, bool) -> Result<(cpal::Stream, R), String>
    + Send
    + Clone
    + 'static,
) -> Result<(R, Opened, std::sync::mpsc::Sender<()>), String> {
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name(format!("audio {}", if input { "in" } else { "out" }))
        .spawn(move || {
            let made = (|| {
                let (dev, name, instead) = find(&id, input)?;
                let cfg = pick(&dev, input)?;
                // (a small device buffer asked for first; some systems refuse one: then their default)
                let (s, r) = build.clone()(&dev, &cfg, true).or_else(|_| build(&dev, &cfg, false))?;
                s.play().map_err(|e| e.to_string())?;
                Ok::<_, String>((s, r, Opened { name, instead }))
            })();
            match made {
                Ok((stream, r, o)) => {
                    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
                    if tx.send(Ok((r, o, stop_tx))).is_ok() {
                        // (until the keeper is dropped)
                        let _ = stop_rx.recv();
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    rx.await.map_err(|_| "the audio device's thread ended".to_string())?
}

// ---------------------------------------------------------------------------------------------------------------
// Resampling (linear: what a receiver's or a microphone's audio needs, and nothing else here changes its rate)

/// Linear interpolation, `step` input samples per output sample, carried across calls.
struct Lerp<const N: usize> {
    pos: f64,
    prev: [f32; N],
}

impl<const N: usize> Default for Lerp<N> {
    fn default() -> Self {
        Lerp { pos: 0.0, prev: [0.0; N] }
    }
}

impl<const N: usize> Lerp<N> {
    fn feed(&mut self, x: [f32; N], step: f64, mut out: impl FnMut([f32; N])) {
        while self.pos < 1.0 {
            let p = self.pos as f32;
            out(std::array::from_fn(|c| self.prev[c] + (x[c] - self.prev[c]) * p));
            self.pos += step;
        }
        self.pos -= 1.0;
        self.prev = x;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The receivers' mix on a device

struct Src {
    /// Stereo frames at the device's rate.
    buf: VecDeque<[f32; 2]>,
    /// Buffered before it plays (device frames): [`PRIME_S`], or more for a source that comes in bursts.
    prime: usize,
    playing: bool,
    lerp: Lerp<2>,
    /// The left and right gains last applied (a change is ramped across the next frame: no clicks).
    g: Option<[f32; 2]>,
}

/// Receivers mixed for a device: each pushed as it comes (at its rate, mono or stereo, at its gain and pan), the
/// device's callback filling its buffer from them.
pub struct Mixer {
    rate: u32,
    channels: usize,
    srcs: HashMap<u64, Src>,
}

/// A gain and a pan (−1 left .. 1 right) as left and right gains: the page's mix's balance, as it plays them.
pub fn gains(gain: f32, pan: f32) -> [f32; 2] {
    let pan = pan.clamp(-1.0, 1.0);
    let gain = gain.max(0.0);
    [gain * (1.0 - pan).min(1.0), gain * (1.0 + pan).min(1.0)]
}

impl Mixer {
    pub fn new(rate: u32, channels: usize) -> Mixer {
        Mixer { rate, channels: channels.max(1), srcs: HashMap::new() }
    }

    fn frames(&self, s: f64) -> usize {
        (s * self.rate as f64).round() as usize
    }

    pub fn add(&mut self, key: u64) {
        let prime = self.frames(PRIME_S);
        self.srcs.insert(key, Src { buf: VecDeque::new(), prime, playing: false, lerp: Lerp::default(), g: None });
    }

    /// A source's buffer before it plays (s): [`PRIME_S`] for a receiver's audio, more for audio that comes in
    /// bursts (RADE's speech from the page: 120 ms at a time). It's cut back to this at 4× it (and [`MAX_S`]).
    pub fn set_prime(&mut self, key: u64, secs: f64) {
        let prime = self.frames(secs.max(PRIME_S));
        if let Some(s) = self.srcs.get_mut(&key) {
            s.prime = prime;
        }
    }

    pub fn remove(&mut self, key: u64) {
        self.srcs.remove(&key);
    }

    /// Frames buffered for a source (device frames).
    #[cfg(test)]
    pub fn buffered(&self, key: u64) -> usize {
        self.srcs.get(&key).map_or(0, |s| s.buf.len())
    }

    /// A source's audio: `samples` interleaved (`channels` 1 or 2) at `rate`, played at `gain` and `pan`.
    pub fn push(&mut self, key: u64, samples: &[f32], rate: u32, channels: u8, gain: f32, pan: f32) {
        let (max, out_rate) = (self.frames(MAX_S), self.rate);
        let Some(s) = self.srcs.get_mut(&key) else { return };
        let (prime, max) = (s.prime, max.max(s.prime * 4));
        let ch = channels.max(1) as usize;
        let n = samples.len() / ch;
        if n == 0 || rate == 0 {
            return;
        }
        let to = gains(gain, pan);
        let from = s.g.unwrap_or(to);
        // (while playing: faster through the input when the buffer is over its mark, slower when under)
        let fill = s.buf.len() as f64;
        let corr = if s.playing { ((fill - prime as f64) / prime as f64 * DRIFT).clamp(-DRIFT, DRIFT) } else { 0.0 };
        let step = rate as f64 / out_rate as f64 * (1.0 + corr);
        for i in 0..n {
            let t = (i + 1) as f32 / n as f32;
            let g = [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t];
            let (l, r) = if ch == 1 { (samples[i], samples[i]) } else { (samples[i * ch], samples[i * ch + 1]) };
            let buf = &mut s.buf;
            s.lerp.feed([l * g[0], r * g[1]], step, |x| buf.push_back(x));
        }
        s.g = Some(to);
        if s.buf.len() > max {
            let cut = s.buf.len() - prime;
            s.buf.drain(..cut);
        }
    }

    /// The device's buffer (interleaved, its channels): every playing source added in, clipped. A source starts
    /// once [`PRIME_S`] is buffered, and stops (until primed again) when it runs dry.
    pub fn fill(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let ch = self.channels;
        let frames = out.len() / ch;
        for s in self.srcs.values_mut() {
            if !s.playing {
                if s.buf.len() < s.prime {
                    continue;
                }
                s.playing = true;
            }
            for f in 0..frames {
                let Some([l, r]) = s.buf.pop_front() else {
                    s.playing = false;
                    break;
                };
                if ch == 1 {
                    out[f] += (l + r) * 0.5;
                } else {
                    out[f * ch] += l;
                    out[f * ch + 1] += r;
                }
            }
        }
        for v in out.iter_mut() {
            *v = v.clamp(-1.0, 1.0);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The microphone's frames, and which of them the transmitter gets

/// A device's audio (mono, at its rate) as numbered 48 kHz frames of [`FRAME`] samples.
pub struct Framer {
    step: f64,
    lerp: Lerp<1>,
    cur: Vec<f32>,
    seq: u32,
}

impl Framer {
    pub fn new(rate: u32) -> Framer {
        Framer { step: rate as f64 / RATE as f64, lerp: Lerp::default(), cur: Vec::with_capacity(2 * FRAME), seq: 0 }
    }

    pub fn push(&mut self, mono: &[f32], mut emit: impl FnMut(u32, Vec<f32>)) {
        if self.step == 1.0 {
            self.cur.extend_from_slice(mono);
        } else {
            let cur = &mut self.cur;
            for &v in mono {
                self.lerp.feed([v], self.step, |[x]| cur.push(x));
            }
        }
        while self.cur.len() >= FRAME {
            let f: Vec<f32> = self.cur.drain(..FRAME).collect();
            emit(self.seq, f);
            self.seq = self.seq.wrapping_add(1);
        }
    }
}

/// `a` is `b` or after it (frame numbers, which wrap).
fn at_or_after(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) >= 0
}

/// Which microphone frames the transmitter gets: the last [`MIC_KEEP`] kept; from `start(n)` the frames from `n`
/// on (those already kept at once, then each as it comes) until `stop`.
#[derive(Default)]
pub struct MicGate {
    kept: VecDeque<(u32, Arc<Vec<f32>>)>,
    next: Option<u32>,
}

impl MicGate {
    /// A frame captured: what goes to the transmitter now (nothing, or it).
    pub fn frame(&mut self, seq: u32, x: Arc<Vec<f32>>) -> Vec<Arc<Vec<f32>>> {
        self.kept.push_back((seq, x));
        while self.kept.len() > MIC_KEEP {
            self.kept.pop_front();
        }
        self.take()
    }

    /// Sending from frame `from` on: what goes to the transmitter now (the frames kept from it on). Already sending:
    /// nothing changes.
    pub fn start(&mut self, from: u32) -> Vec<Arc<Vec<f32>>> {
        if self.next.is_none() {
            // (a start from a frame not yet captured: from the next one; from one no longer kept: the oldest kept)
            let newest = self.kept.back().map(|k| k.0);
            self.next = Some(match newest {
                Some(n) if !at_or_after(n, from) => n.wrapping_add(1),
                _ => from,
            });
        }
        self.take()
    }

    pub fn stop(&mut self) {
        self.next = None;
    }

    #[cfg(test)]
    pub fn sending(&self) -> bool {
        self.next.is_some()
    }

    fn take(&mut self) -> Vec<Arc<Vec<f32>>> {
        let Some(n) = self.next else { return Vec::new() };
        let out: Vec<_> = self.kept.iter().filter(|(s, _)| at_or_after(*s, n)).cloned().collect();
        if let Some((last, _)) = out.last() {
            self.next = Some(last.wrapping_add(1));
        }
        out.into_iter().map(|(_, x)| x).collect()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The devices in use

/// A microphone frame: its number and its samples (48 kHz mono, [`FRAME`] of them).
#[derive(Clone)]
pub struct MicFrame {
    pub seq: u32,
    pub samples: Arc<Vec<f32>>,
}

/// Where a subscriber's gated frames go: the transmitter (`TxCmd::Audio`, by the connection's radio).
pub type ToTx = Box<dyn Fn(Vec<f32>) + Send + Sync>;

/// A subscriber's side of the device's callback: its gate, where the frames it lets through go, and their peak.
#[derive(Default)]
struct SubGate {
    gate: MicGate,
    to_tx: Option<ToTx>,
    /// Held (nothing to the transmitter) until then: a program's own audio (TCI) is flowing.
    hold_until: Option<std::time::Instant>,
    peak: f32,
}

impl SubGate {
    fn forward(&mut self, frames: Vec<Arc<Vec<f32>>>) {
        if frames.is_empty() || self.hold_until.is_some_and(|t| std::time::Instant::now() < t) {
            return;
        }
        let Some(to) = self.to_tx.as_ref() else { return };
        for x in frames {
            self.peak = x.iter().fold(self.peak, |a, v| a.max(v.abs()));
            to(x.to_vec());
        }
    }
}

struct Sub {
    key: u64,
    /// Every frame, to the connection (for its page).
    page: mpsc::UnboundedSender<MicFrame>,
    gate: Arc<Mutex<SubGate>>,
}

type Subs = Arc<Mutex<Vec<Sub>>>;

/// An output device open, with its receivers' mix.
pub struct Output {
    id: String,
    opened: Opened,
    mixer: Arc<Mutex<Mixer>>,
    error: Arc<Mutex<Option<String>>>,
    _keep: std::sync::mpsc::Sender<()>,
}

/// An input device open, with the connections taking its frames.
pub struct Input {
    id: String,
    opened: Opened,
    subs: Subs,
    error: Arc<Mutex<Option<String>>>,
    _keep: std::sync::mpsc::Sender<()>,
}

/// The devices open (each while anything uses it).
#[derive(Default)]
pub struct HostAudio {
    outs: Mutex<HashMap<String, Weak<Output>>>,
    ins: Mutex<HashMap<String, Weak<Input>>>,
    /// (one device opened at a time: two pages choosing the same one at once share it)
    opening: tokio::sync::Mutex<()>,
    next: AtomicU64,
}

/// A receiver's place in an output device's mix (dropped: it leaves it; the last one out closes the device).
pub struct OutSource {
    out: Arc<Output>,
    key: u64,
}

impl OutSource {
    pub fn device(&self) -> &str {
        &self.out.id
    }

    /// The device playing: its name, and whether it's the default in place of the one asked for.
    pub fn opened(&self) -> &Opened {
        &self.out.opened
    }

    /// The receiver's audio, at its gain and pan; Err (why) if the device has stopped.
    pub fn push(&self, samples: &[f32], rate: u32, channels: u8, gain: f32, pan: f32) -> Result<(), String> {
        if let Some(e) = self.out.error.lock().clone() {
            return Err(e);
        }
        self.out.mixer.lock().push(self.key, samples, rate, channels, gain, pan);
        Ok(())
    }

    /// Its buffer before it plays (s): `Mixer::set_prime`.
    pub fn set_prime(&self, secs: f64) {
        self.out.mixer.lock().set_prime(self.key, secs);
    }
}

impl Drop for OutSource {
    fn drop(&mut self) {
        self.out.mixer.lock().remove(self.key);
    }
}

/// A connection taking an input device's frames (dropped: it stops; the last one closes the device): every frame to
/// it (`rx`, for its page), and from the device's own thread to the transmitter those its gate lets through, so the
/// transmitted audio never waits on the connection.
pub struct MicSub {
    input: Arc<Input>,
    key: u64,
    gate: Arc<Mutex<SubGate>>,
    pub rx: mpsc::UnboundedReceiver<MicFrame>,
}

impl MicSub {
    pub fn device(&self) -> &str {
        &self.input.id
    }

    /// The device taken: its name, and whether it's the default in place of the one asked for.
    pub fn opened(&self) -> &Opened {
        &self.input.opened
    }

    /// Why the device stopped, if it has.
    pub fn error(&self) -> Option<String> {
        self.input.error.lock().clone()
    }

    /// Where the frames let through go (None: nowhere, no radio bound).
    pub fn set_to_tx(&self, to: Option<ToTx>) {
        self.gate.lock().to_tx = to;
    }

    /// To the transmitter from frame `from` on (those kept at once); already sending: as it was.
    pub fn start(&self, from: u32) {
        let mut g = self.gate.lock();
        let now = g.gate.start(from);
        g.forward(now);
    }

    pub fn stop(&self) {
        self.gate.lock().gate.stop();
    }

    /// Nothing to the transmitter until `until` (a program's own audio is flowing).
    pub fn hold(&self, until: std::time::Instant) {
        self.gate.lock().hold_until = Some(until);
    }

    /// The peak of what went to the transmitter since last asked (0..1).
    pub fn take_peak(&self) -> f32 {
        std::mem::take(&mut self.gate.lock().peak)
    }
}

impl Drop for MicSub {
    fn drop(&mut self) {
        self.input.subs.lock().retain(|s| s.key != self.key);
    }
}

macro_rules! by_format {
    ($fmt:expr, $f:ident($($a:expr),*)) => {
        match $fmt {
            SampleFormat::F32 => $f::<f32>($($a),*),
            SampleFormat::F64 => $f::<f64>($($a),*),
            SampleFormat::I32 => $f::<i32>($($a),*),
            SampleFormat::I16 => $f::<i16>($($a),*),
            SampleFormat::U16 => $f::<u16>($($a),*),
            SampleFormat::I8 => $f::<i8>($($a),*),
            SampleFormat::U8 => $f::<u8>($($a),*),
            f => Err(format!("its sample format ({f:?}) isn't one this can use")),
        }
    };
}

fn build_out<T: SizedSample + FromSample<f32>>(
    dev: &cpal::Device,
    cfg: cpal::StreamConfig,
    mixer: Arc<Mutex<Mixer>>,
    error: Arc<Mutex<Option<String>>>,
) -> Result<cpal::Stream, String> {
    let mut tmp: Vec<f32> = Vec::new();
    dev.build_output_stream::<T, _, _>(
        cfg,
        move |data: &mut [T], _| {
            tmp.clear();
            tmp.resize(data.len(), 0.0);
            mixer.lock().fill(&mut tmp);
            for (o, &v) in data.iter_mut().zip(&tmp) {
                *o = T::from_sample(v);
            }
        },
        move |e| {
            if let Some(why) = fatal(&e) {
                tracing::warn!("audio output: {why}");
                *error.lock() = Some(why);
            }
        },
        None,
    )
    .map_err(|e| e.to_string())
}

fn build_in<T: SizedSample>(
    dev: &cpal::Device,
    cfg: cpal::StreamConfig,
    subs: Subs,
    error: Arc<Mutex<Option<String>>>,
) -> Result<cpal::Stream, String>
where
    f32: FromSample<T>,
{
    let ch = cfg.channels.max(1) as usize;
    let mut framer = Framer::new(cfg.sample_rate);
    let mut mono: Vec<f32> = Vec::new();
    dev.build_input_stream::<T, _, _>(
        cfg,
        move |data: &[T], _| {
            // (the channels mixed to one, as the browser's microphone is)
            mono.clear();
            mono.extend(
                data.chunks_exact(ch).map(|f| f.iter().map(|&s| s.to_sample::<f32>()).sum::<f32>() / ch as f32),
            );
            framer.push(&mono, |seq, x| {
                let f = MicFrame { seq, samples: Arc::new(x) };
                for s in subs.lock().iter() {
                    let _ = s.page.send(f.clone());
                    let mut g = s.gate.lock();
                    let now = g.gate.frame(seq, f.samples.clone());
                    g.forward(now);
                }
            });
        },
        move |e| {
            if let Some(why) = fatal(&e) {
                tracing::warn!("audio input: {why}");
                *error.lock() = Some(why);
            }
        },
        None,
    )
    .map_err(|e| e.to_string())
}

impl HostAudio {
    /// A receiver's place in output device `id`'s mix (the device opened if it isn't).
    pub async fn play(&self, id: &str) -> Result<OutSource, String> {
        let _one = self.opening.lock().await;
        // (one open as asked is shared; one opened as the default in its place is tried again: it may be back)
        let open_now =
            self.outs.lock().get(id).and_then(Weak::upgrade).filter(|o| o.error.lock().is_none() && !o.opened.instead);
        let out = match open_now {
            Some(o) => o,
            None => {
                let error: Arc<Mutex<Option<String>>> = Arc::default();
                let err = error.clone();
                let ((mixer, rate, channels), opened, keep) = open(id.to_string(), false, move |dev, cfg, small| {
                    let mixer = Arc::new(Mutex::new(Mixer::new(cfg.sample_rate(), cfg.channels() as usize)));
                    let s = by_format!(
                        cfg.sample_format(),
                        build_out(dev, stream_config(cfg, small), mixer.clone(), err.clone())
                    )?;
                    Ok((s, (mixer, cfg.sample_rate(), cfg.channels())))
                })
                .await?;
                tracing::info!(
                    "audio output {} ({id}{}): {rate} Hz, {channels} channel(s)",
                    opened.name,
                    if opened.instead { ": not there, the default instead" } else { "" }
                );
                let o = Arc::new(Output { id: id.to_string(), opened, mixer, error, _keep: keep });
                self.outs.lock().insert(id.to_string(), Arc::downgrade(&o));
                o
            }
        };
        let key = self.next.fetch_add(1, Ordering::Relaxed);
        out.mixer.lock().add(key);
        Ok(OutSource { out, key })
    }

    /// Input device `id`'s frames (the device opened if it isn't).
    pub async fn listen(&self, id: &str) -> Result<MicSub, String> {
        let _one = self.opening.lock().await;
        let open_now =
            self.ins.lock().get(id).and_then(Weak::upgrade).filter(|i| i.error.lock().is_none() && !i.opened.instead);
        let input = match open_now {
            Some(i) => i,
            None => {
                let error: Arc<Mutex<Option<String>>> = Arc::default();
                let subs: Subs = Arc::default();
                let (err, s2) = (error.clone(), subs.clone());
                let ((rate, channels), opened, keep) = open(id.to_string(), true, move |dev, cfg, small| {
                    let s = by_format!(
                        cfg.sample_format(),
                        build_in(dev, stream_config(cfg, small), s2.clone(), err.clone())
                    )?;
                    Ok((s, (cfg.sample_rate(), cfg.channels())))
                })
                .await?;
                tracing::info!(
                    "audio input {} ({id}{}): {rate} Hz, {channels} channel(s)",
                    opened.name,
                    if opened.instead { ": not there, the default instead" } else { "" }
                );
                let i = Arc::new(Input { id: id.to_string(), opened, subs, error, _keep: keep });
                self.ins.lock().insert(id.to_string(), Arc::downgrade(&i));
                i
            }
        };
        let key = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        let gate: Arc<Mutex<SubGate>> = Arc::default();
        input.subs.lock().push(Sub { key, page: tx, gate: gate.clone() });
        Ok(MicSub { input, key, gate, rx })
    }

    /// The devices in use now (output, input ids).
    pub fn in_use(&self) -> (Vec<String>, Vec<String>) {
        fn live<T>(m: &HashMap<String, Weak<T>>) -> Vec<String> {
            m.iter().filter(|(_, w)| w.strong_count() > 0).map(|(k, _)| k.clone()).collect()
        }
        (live(&self.outs.lock()), live(&self.ins.lock()))
    }
}

/// GET /api/audio/host: the devices, and those in use (signed in, or on this computer: they're its own).
pub mod api {
    use crate::App;
    use crate::access::Level;
    use axum::Json;
    use axum::extract::{ConnectInfo, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use std::net::SocketAddr;
    use std::sync::Arc;

    pub async fn list(
        State(app): State<Arc<App>>,
        ConnectInfo(peer): ConnectInfo<SocketAddr>,
        h: HeaderMap,
    ) -> Response {
        if app.access.level(peer, &h) < Level::Full {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "sign in to use the server computer's audio devices" })),
            )
                .into_response();
        }
        let l = tokio::task::spawn_blocking(super::list).await.unwrap_or_default();
        let (outs, ins) = app.host_audio.in_use();
        Json(serde_json::json!({ "system": l.system, "inputs": l.inputs, "outputs": l.outputs, "error": l.error, "in_use": { "outputs": outs, "inputs": ins } })).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On real hardware (run by hand: `cargo test -p server --bin hl2trx hostaudio::tests::plays_on_the_default -- --ignored`):
    /// the default output opened, silence played through it (the device's callback drains the mix), shared by a
    /// second receiver, and closed when the last lets go. A device that isn't there: the default instead.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn plays_on_the_default_output() {
        let l = list();
        let def = l.outputs.iter().find(|d| d.default).expect("a default output").id.clone();
        let h = HostAudio::default();
        let a = h.play(&def).await.expect("opens");
        assert!(!a.opened().instead);
        let b = h.play(&def).await.expect("shares");
        assert!(Arc::ptr_eq(&a.out, &b.out), "one stream for both");
        // 200 ms of silence at once, then 100 ms later about 100 ms of it played (the device's callback at its rate)
        let rate = a.out.mixer.lock().rate as f64;
        a.push(&vec![0f32; 9_600], 48_000, 1, 1.0, 0.0).expect("plays");
        b.push(&vec![0f32; 2 * 9_600], 48_000, 2, 0.5, -1.0).expect("plays");
        let before = a.out.mixer.lock().buffered(a.key) as f64;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let played = (before - a.out.mixer.lock().buffered(a.key) as f64) / rate;
        eprintln!("{:.0} ms played in 100 ms at {rate} Hz", played * 1000.0);
        assert!((0.05..0.16).contains(&played), "{played}");
        assert_eq!(h.in_use().0, vec![def.clone()]);
        drop(a);
        drop(b);
        assert!(h.in_use().0.is_empty(), "closed with the last");
        let c = h.play("coreaudio:no-such-device").await.expect("the default instead");
        assert!(c.opened().instead);
        eprintln!("played on {} (and the default for a missing one: {})", def, c.opened().name);
    }

    #[test]
    fn gains_are_the_pages_balance() {
        assert_eq!(gains(1.0, 0.0), [1.0, 1.0]);
        assert_eq!(gains(0.5, -1.0), [0.5, 0.0]);
        assert_eq!(gains(0.5, 1.0), [0.0, 0.5]);
        assert_eq!(gains(1.0, 0.5), [0.5, 1.0]);
        assert_eq!(gains(-1.0, 3.0), [0.0, 0.0]);
    }

    #[test]
    fn a_source_plays_once_primed_and_stops_when_dry() {
        let mut m = Mixer::new(48_000, 2);
        m.add(1);
        let prime = (PRIME_S * 48_000.0) as usize;
        // under the mark: silence, nothing taken
        m.push(1, &vec![0.5; prime - 960], 48_000, 1, 1.0, 0.0);
        let mut out = vec![0f32; 2 * 480];
        m.fill(&mut out);
        assert!(out.iter().all(|&v| v == 0.0));
        // primed: plays (one sample late: the interpolator's), at the gain and pan given
        m.push(1, &vec![0.5; 960], 48_000, 1, 1.0, 1.0);
        m.fill(&mut out);
        assert_eq!(out[0], 0.0); // left: panned right
        assert!((out[3] - 0.5).abs() < 1e-6); // right
        // run dry: what's left plays, then silence until primed again
        let mut big = vec![0f32; 2 * 48_000];
        m.fill(&mut big);
        assert!(big[2 * 48_000 - 1] == 0.0);
        m.push(1, &vec![0.5; 960], 48_000, 1, 1.0, 0.0);
        m.fill(&mut out);
        assert!(out.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn sources_are_mixed_and_clipped_and_mono_devices_get_both_sides() {
        let mut m = Mixer::new(48_000, 1);
        m.add(1);
        m.add(2);
        let n = (PRIME_S * 48_000.0) as usize + 10;
        m.push(1, &vec![0.4; n], 48_000, 1, 1.0, -1.0); // left only
        m.push(2, &vec![0.4; 2 * n], 48_000, 2, 1.0, 0.0); // stereo, both sides
        let mut out = vec![0f32; 4];
        m.fill(&mut out);
        assert!((out[2] - (0.2 + 0.4)).abs() < 1e-6);
        let mut m = Mixer::new(48_000, 2);
        m.add(1);
        m.add(2);
        m.push(1, &vec![0.9; n], 48_000, 1, 1.0, 0.0);
        m.push(2, &vec![0.9; n], 48_000, 1, 1.0, 0.0);
        let mut out = vec![0f32; 8];
        m.fill(&mut out);
        assert_eq!(out[4], 1.0);
        // a source removed: gone from the mix
        m.remove(2);
        m.fill(&mut out);
        assert!((out[0] - 0.9).abs() < 1e-6);
    }

    #[test]
    fn a_gain_change_is_ramped_across_the_frame() {
        let mut m = Mixer::new(48_000, 2);
        m.add(1);
        let n = (PRIME_S * 48_000.0) as usize;
        m.push(1, &vec![1.0; n], 48_000, 1, 1.0, 0.0);
        m.push(1, &vec![1.0; 100], 48_000, 1, 0.0, 0.0);
        let mut out = vec![0f32; 2 * (n + 100)];
        m.fill(&mut out);
        let tail: Vec<f32> = out.chunks(2).map(|c| c[0]).skip(n).take(99).collect();
        assert!(tail.windows(2).all(|w| w[1] <= w[0]), "falls steadily");
        assert!(tail[0] > 0.9 && tail[98] < 0.05);
    }

    #[test]
    fn other_rates_are_resampled() {
        let mut m = Mixer::new(48_000, 2);
        m.add(1);
        m.push(1, &vec![0.3; 12_000], 12_000, 1, 1.0, 0.0);
        // a second at 12 kHz: a second at 48 kHz (to the sample, near enough)
        assert!(
            (m.buffered(1) as i64 - (MAX_S * 48_000.0) as i64).abs() <= (MAX_S * 48_000.0) as i64,
            "cut back past the most"
        );
        let mut m = Mixer::new(44_100, 2);
        m.add(1);
        m.push(1, &vec![0.3; 4_800], 48_000, 1, 1.0, 0.0);
        assert!((m.buffered(1) as i64 - 4_410).abs() <= 1, "{}", m.buffered(1));
    }

    /// A source that comes in bursts (RADE's speech, 120 ms at a time) waits for its own deeper mark, and is cut back
    /// only at four times it.
    #[test]
    fn a_bursty_source_primes_deeper() {
        let mut m = Mixer::new(48_000, 2);
        m.add(1);
        m.set_prime(1, 0.2);
        m.push(1, &vec![0.5; 5_760], 48_000, 1, 1.0, 0.0); // one burst: 120 ms
        let mut out = vec![0f32; 2 * 480];
        m.fill(&mut out);
        assert!(out.iter().all(|&v| v == 0.0));
        m.push(1, &vec![0.5; 5_760], 48_000, 1, 1.0, 0.0); // two: past 200 ms
        m.fill(&mut out);
        assert!(out[3] > 0.4);
        // 0.73 s in hand (over MAX_S, under four times the mark): kept
        m.push(1, &vec![0.5; 24_000], 48_000, 1, 1.0, 0.0);
        assert!(m.buffered(1) > 48_000 * 7 / 10);
        // never under a receiver's mark
        m.set_prime(1, 0.0);
        assert_eq!(m.srcs[&1].prime, (PRIME_S * 48_000.0) as usize);
    }

    #[test]
    fn the_buffer_is_held_near_its_mark_and_cut_back_past_the_most() {
        let mut m = Mixer::new(48_000, 2);
        m.add(1);
        let prime = (PRIME_S * 48_000.0) as usize;
        let max = (MAX_S * 48_000.0) as usize;
        m.push(1, &vec![0.1; prime], 48_000, 1, 1.0, 0.0);
        let mut out = vec![0f32; 2];
        m.fill(&mut out); // playing now, a frame under the mark
        // under the mark (the radio a little slow): the resampler goes slower through the input, never past DRIFT
        let before = m.buffered(1);
        m.push(1, &vec![0.1; 2_400], 48_000, 1, 1.0, 0.0);
        let grew = m.buffered(1) - before;
        assert!(grew > 2_400 && grew as f64 <= 2_400.0 * (1.0 + DRIFT) + 2.0, "{grew}");
        // over it (the radio a little fast, input piling up): faster through it
        let before = m.buffered(1);
        m.push(1, &vec![0.1; 2_400], 48_000, 1, 1.0, 0.0);
        let grew = m.buffered(1) - before;
        assert!(grew < 2_400 && grew as f64 >= 2_400.0 * (1.0 - DRIFT) - 2.0, "{grew}");
        // far too much: cut back to the mark
        m.push(1, &vec![0.1; max], 48_000, 1, 1.0, 0.0);
        assert_eq!(m.buffered(1), prime);
    }

    #[test]
    fn the_microphone_comes_in_numbered_frames_at_48k() {
        let mut f = Framer::new(48_000);
        let mut got = Vec::new();
        f.push(&vec![0.25; 2_500], |s, x| got.push((s, x.len())));
        assert_eq!(got, vec![(0, 960), (1, 960)]);
        f.push(&vec![0.25; 500], |s, x| got.push((s, x.len())));
        assert_eq!(got.last(), Some(&(2, 960)));
        // 44.1 kHz: a second of it, a second's 50 frames
        let mut f = Framer::new(44_100);
        let mut n = 0;
        f.push(&vec![0.5; 44_100], |_, x| {
            // (the first frame's first two samples rise from silence: the interpolator's start)
            assert!(x.iter().skip(if n == 0 { 2 } else { 0 }).all(|&v| (v - 0.5).abs() < 1e-6));
            n += 1;
        });
        assert_eq!(n, 50);
    }

    fn fr(n: u32) -> Arc<Vec<f32>> {
        Arc::new(vec![n as f32; 2])
    }
    fn ids(v: Vec<Arc<Vec<f32>>>) -> Vec<u32> {
        v.iter().map(|x| x[0] as u32).collect()
    }

    #[test]
    fn the_transmitter_gets_the_frames_the_page_says_from_then_each_as_it_comes() {
        let mut g = MicGate::default();
        for n in 0..10 {
            assert!(g.frame(n, fr(n)).is_empty(), "not sending: nothing");
        }
        // VOX keyed on frame 9 with a 100 ms lead: from 4, the kept ones at once
        assert_eq!(ids(g.start(4)), vec![4, 5, 6, 7, 8, 9]);
        assert_eq!(ids(g.frame(10, fr(10))), vec![10]);
        assert_eq!(ids(g.frame(11, fr(11))), vec![11]);
        // said again while sending: nothing changes, nothing twice
        assert!(g.start(3).is_empty());
        g.stop();
        assert!(g.frame(12, fr(12)).is_empty());
        assert!(!g.sending());
    }

    #[test]
    fn a_start_from_a_frame_not_kept_or_not_yet_come() {
        let mut g = MicGate::default();
        for n in 100..200 {
            g.frame(n, fr(n));
        }
        // older than kept: from the oldest kept
        assert_eq!(ids(g.start(20)).first(), Some(&(200 - MIC_KEEP as u32)));
        g.stop();
        // ahead of the newest (it can't be: the page has only what came): from the next one
        assert!(g.start(500).is_empty());
        assert_eq!(ids(g.frame(200, fr(200))), vec![200]);
        // nothing captured yet at all: from the first that comes
        let mut g = MicGate::default();
        assert!(g.start(7).is_empty());
        assert_eq!(ids(g.frame(7, fr(7))), vec![7]);
    }

    #[test]
    fn a_subscriber_forwards_what_its_gate_lets_through_unless_held() {
        let got: Arc<Mutex<Vec<f32>>> = Arc::default();
        let g2 = got.clone();
        let mut s = SubGate { to_tx: Some(Box::new(move |x: Vec<f32>| g2.lock().push(x[0]))), ..Default::default() };
        s.forward(vec![fr(1), fr(2)]);
        assert_eq!(*got.lock(), vec![1.0, 2.0]);
        assert_eq!(std::mem::take(&mut s.peak), 2.0);
        // a program's audio flowing: held
        s.hold_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
        s.forward(vec![fr(3)]);
        assert_eq!(got.lock().len(), 2);
        // no radio: nowhere
        s.hold_until = None;
        s.to_tx = None;
        s.forward(vec![fr(4)]);
        assert_eq!(got.lock().len(), 2);
    }

    #[test]
    fn frame_numbers_wrap() {
        let mut g = MicGate::default();
        for n in [u32::MAX - 1, u32::MAX, 0, 1] {
            g.frame(n, fr(n.wrapping_add(10)));
        }
        assert_eq!(ids(g.start(u32::MAX)), vec![9, 10, 11]);
        assert_eq!(ids(g.frame(2, fr(12))), vec![12]);
    }
}
