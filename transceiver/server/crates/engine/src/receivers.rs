//! Receivers: a channel from a DDC window, a demodulator and the audio AGC, producing 20 ms audio frames.

use crate::windows::{self, Demand, User};
use dsp::demod::{AgcSpeed, AgcTuning, AudioAgc, Demod, Mode};
use dsp::eq::{EqBand, ParamEq};
use dsp::fastconv::{Channel, Forward, Passband};
use dsp::resample::Resampler;
use parking_lot::Mutex;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use tokio::sync::Notify;

pub mod div;
pub mod othr;
pub use div::{BBlock, DivAction, DivLink, DivSpec};
pub use othr::{OthrRadar, OthrSpec, OthrStatus};

#[derive(Clone, Debug, PartialEq)]
pub struct ReceiverSpec {
    pub freq_hz: f64,
    pub mode: Mode,
    /// Passband relative to the frequency (Hz); for CW, relative to the tone.
    pub low_hz: f64,
    pub high_hz: f64,
    pub cw_pitch_hz: f64,
    pub agc: AgcSpeed,
    /// The AGC's hang, recovery, target and threshold over the speed's presets.
    pub agc_tuning: AgcTuning,
    /// Audio EQ, before the AGC: on, graphic (the bands are the ten faders) or parametric, and the bands.
    pub eq_on: bool,
    pub eq_graphic: bool,
    pub eq: Vec<EqBand>,
    /// The manual gain (dB) when the AGC is off.
    pub gain_db: f32,
    /// Output rate: 12000, 24000 or 48000.
    pub rate: u32,
    /// Noise reduction, after the AGC (mono modes only).
    pub nr: Option<NrSpec>,
    /// A measuring tap (the PureSignal panel's): never muted while transmitting, no AGC.
    pub raw: bool,
    /// The SNR squelch: its threshold (dB; None: off) and hang (s).
    pub squelch: Option<f32>,
    pub squelch_hang_s: f32,
    /// The impulse noise blanker (None: off): it runs on the window's I/Q, ahead of the channel.
    pub nb: Option<NbSpec>,
    /// Manual notches: absolute frequency (Hz) and −3 dB width (Hz).
    pub notches: Vec<(f64, f64)>,
    /// The automatic notch.
    pub anf: bool,
    /// CW's audio peak filter: width (Hz) and how far down the rest goes (dB).
    pub apf: Option<(f32, f32)>,
    /// SAM's sideband: 0 both, −1 the lower, +1 the upper.
    pub sam_sideband: i8,
    /// Binaural (SSB and CW): the audio in one ear, its quadrature in the other.
    pub binaural: bool,
    /// FM: the CTCSS tone that opens the audio (Hz; 0: none).
    pub ctcss_hz: f32,
    /// CW: decode the signal at the pitch to text.
    pub cw_decode: bool,
    /// SSB: the passband fitted to the signal (None: off); `low_hz`/`high_hz` stay the operator's.
    pub adaptive: Option<crate::AdaptiveSpec>,
    /// Diversity with a second radio (None: off): see `div`.
    pub diversity: Option<DivSpec>,
    /// The OTH radar canceller (None: off): see `othr`. Not with diversity, nor on a measuring tap.
    pub othr: Option<OthrSpec>,
}

/// The narrowest passband the channel filter makes well (its 20 ms response: about 110 Hz at best, with loss below
/// this): CW narrower is this wide in the channel, then a band-pass in the audio gives the width asked.
pub const CW_CHANNEL_MIN: f64 = 200.0;

impl ReceiverSpec {
    /// The passband as the channel sees it: CW's centred on the pitch; SAM with one sideband keeps that side and
    /// 150 Hz of the other (the carrier, for the PLL).
    pub fn passband(&self) -> (f64, f64) {
        let (lo, hi) = self.mode.channel_passband(self.low_hz, self.high_hz, self.cw_pitch_hz);
        // (CW narrower than the channel filter makes well: that width round the same centre, the rest after it)
        if self.narrow_cw().is_some() {
            let c = (lo + hi) / 2.0;
            return (c - CW_CHANNEL_MIN / 2.0, c + CW_CHANNEL_MIN / 2.0);
        }
        match (self.mode, self.sam_sideband.signum()) {
            (Mode::Sam, 1) => (lo.max(-150.0), hi),
            (Mode::Sam, -1) => (lo, hi.min(150.0)),
            _ => (lo, hi),
        }
    }

    /// CW narrower than `CW_CHANNEL_MIN`: the width asked, and the tone's centre in the audio (Hz), for the band-pass
    /// after the channel filter.
    pub fn narrow_cw(&self) -> Option<(f32, f32)> {
        let w = self.high_hz - self.low_hz;
        let mid = (self.low_hz + self.high_hz) / 2.0;
        match self.mode {
            _ if self.raw || w >= CW_CHANNEL_MIN || w <= 0.0 => None,
            Mode::Cwu => Some(((self.cw_pitch_hz + mid) as f32, w as f32)),
            Mode::Cwl => Some(((self.cw_pitch_hz - mid) as f32, w as f32)),
            _ => None,
        }
    }

    /// Stereo out: I/Q, or binaural audio.
    pub fn channels(&self) -> u8 {
        if self.mode.stereo() || self.binaural_on() { 2 } else { 1 }
    }

    /// The adaptive filter's settings when it runs (SSB, not a measuring tap).
    pub fn adaptive_on(&self) -> Option<crate::AdaptiveSpec> {
        self.adaptive.filter(|_| !self.raw && matches!(self.mode, Mode::Usb | Mode::Lsb))
    }

    /// The most the passband may span: the adaptive filter's limits too, while it runs.
    pub fn widest(&self) -> (f64, f64) {
        let (lo, hi) = self.passband();
        match (self.adaptive_on(), self.mode) {
            (Some(a), Mode::Lsb) => (lo.min(-a.max_high_hz as f64), hi.max(-a.min_low_hz as f64)),
            (Some(a), _) => (lo.min(a.min_low_hz as f64), hi.max(a.max_high_hz as f64)),
            (None, _) => (lo, hi),
        }
    }

    fn binaural_on(&self) -> bool {
        self.binaural && !self.raw && matches!(self.mode, Mode::Usb | Mode::Lsb | Mode::Cwu | Mode::Cwl)
    }
}

/// Which of a window's streams a block is from: as received (with the blankers' settings still starting up, and
/// the first block each will take), or through the blanker with these settings.
#[derive(Clone, Copy)]
pub(crate) enum Stream<'a> {
    Raw(&'a [(NbSpec, u64)]),
    Blanked(NbSpec),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NbSpec {
    pub kind: dsp::nb::Kind,
    pub fill: dsp::nb::Fill,
    /// 0..100: more is more aggressive.
    pub level: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NrSpec {
    /// None: the model the mode suits.
    pub model: Option<nr::NrModel>,
    pub strength: f32,
}

/// NR for one receiver on its own thread (the network costs a good part of a core): frames in, cleaned frames
/// on to the sink, in order. Dropping it lets the thread finish what it holds first. While nobody uses the receiver's
/// audio (its sink not heard) the network rests: the frames pass as they are (see `NrStage`).
pub(crate) struct NrWorker {
    tx: Option<crossbeam_channel::Sender<AudioFrame>>,
    pub(crate) strength: Arc<AtomicU32>,
    pub(crate) model: nr::NrModel,
    pub(crate) rate: u32,
    sink: Arc<AudioSink>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// False once the worker is dropped: held while the thread delivers a frame, so none of its frames is delivered
    /// after that (the receiver's own, delivered straight from then on, would come before it).
    alive: Arc<Mutex<bool>>,
}

impl NrWorker {
    pub(crate) fn start(model: nr::NrModel, rate: u32, strength: f32, sink: Arc<AudioSink>) -> NrWorker {
        let (tx, rx) = crossbeam_channel::bounded::<AudioFrame>(QUEUE);
        let st = Arc::new(AtomicU32::new(strength.to_bits()));
        let (st2, sink2) = (st.clone(), sink.clone());
        let alive = Arc::new(Mutex::new(true));
        let alive2 = alive.clone();
        let thread = std::thread::Builder::new()
            .name("nr".into())
            .spawn(move || {
                dsp::flush_denormals();
                let mut stage = NrStage::new(model, rate);
                for mut f in rx.iter() {
                    // (the receiver went or was rebuilt: what's queued is nobody's now)
                    if !*alive2.lock() {
                        break;
                    }
                    stage.frame(&mut f, f32::from_bits(st2.load(Ordering::Relaxed)), sink2.heard(), rx.len());
                    let alive = alive2.lock();
                    if !*alive {
                        break;
                    }
                    deliver(&sink2, f);
                    drop(alive);
                }
            })
            .ok();
        NrWorker { tx: Some(tx), strength: st, model, rate, sink, thread, alive }
    }

    pub(crate) fn push(&self, f: AudioFrame) -> bool {
        self.tx.as_ref().is_some_and(|t| t.try_send(f).is_ok())
    }
}

/// How long a receiver nobody uses keeps its NR running (s): switching away and straight back (the selected
/// receiver, a mute) doesn't start the network again.
const NR_HOLD_S: f32 = 2.0;
/// The crossfade between NR's audio and the audio as it is, when the network starts or rests (s).
const NR_FADE_S: f32 = 0.02;

/// What the NR stage is doing.
enum NrState {
    /// Nobody uses the audio: no network (its state and helper thread let go), the frames as they are.
    Resting,
    /// The network running: `since`, samples out since it started.
    Running { nr: Box<nr::Nr>, since: usize },
    /// It couldn't keep up and stood aside (the frames as they are) until the audio is next unused, or NR is
    /// turned on again.
    Stood,
}

/// NR on one receiver's frames, as its thread runs it: while the audio is used (and for `NR_HOLD_S` after), the
/// network; else nothing. The network starts afresh each time (no audio from before), and the switch is seamless:
/// starting, the audio as it is until the network's output arrives (its latency), then a crossfade into it; resting,
/// a crossfade from it back to the audio as it is. Either way the frames' samples stay as many as came (the audio
/// moves by NR's latency, as turning NR on or off moves it), so nothing after it need start again.
pub(crate) struct NrStage {
    model: nr::NrModel,
    rate: u32,
    state: NrState,
    load: Load,
    /// Unused for this long (s).
    idle_s: f32,
    dry: Vec<f32>,
}

impl NrStage {
    pub(crate) fn new(model: nr::NrModel, rate: u32) -> NrStage {
        // (unused from the start: it doesn't start till it's used)
        NrStage { model, rate, state: NrState::Resting, load: Load::default(), idle_s: NR_HOLD_S, dry: Vec::new() }
    }

    /// Whether the network is running.
    #[cfg(test)]
    fn running(&self) -> bool {
        matches!(self.state, NrState::Running { .. })
    }

    /// One frame, in place: `heard`, whether anyone uses the audio; `queued`, frames waiting behind it.
    pub(crate) fn frame(&mut self, f: &mut AudioFrame, strength: f32, heard: bool, queued: usize) {
        let ch = f.channels.max(1) as usize;
        let dur = f.samples.len() as f32 / (ch as f32 * f.rate.max(1) as f32);
        self.idle_s = if heard { 0.0 } else { self.idle_s + dur };
        let want = self.idle_s <= NR_HOLD_S;
        match (&self.state, want) {
            (NrState::Resting, true) => {
                self.state = NrState::Running { nr: Box::new(nr::Nr::new(self.model, self.rate)), since: 0 };
                self.load = Load::default();
            }
            (NrState::Stood, false) => self.state = NrState::Resting,
            _ => {}
        }
        let fade = ((self.rate as f32 * NR_FADE_S) as usize).max(1);
        if let NrState::Running { nr, since } = &mut self.state {
            self.dry.clear();
            self.dry.extend_from_slice(&f.samples);
            nr.strength = strength;
            let t0 = std::time::Instant::now();
            nr.process(&mut f.samples);
            let used = t0.elapsed().as_secs_f32();
            // Starting: the audio as it is while the network's output is still its silence, then into it.
            let lat = nr.latency();
            if *since < lat + fade {
                for (i, (o, &d)) in f.samples.iter_mut().zip(&self.dry).enumerate() {
                    let n = *since + i / ch;
                    let g = if n < lat { 0.0 } else { ((n - lat) as f32 / fade as f32).min(1.0) };
                    *o = d + (*o - d) * g;
                }
            }
            *since += f.samples.len() / ch;
            if !want {
                // Resting: from the network's audio back to the audio as it is.
                for (i, (o, &d)) in f.samples.iter_mut().zip(&self.dry).enumerate() {
                    let g = (1.0 - (i / ch) as f32 / fade as f32).max(0.0);
                    *o = d + (*o - d) * g;
                }
                self.state = NrState::Resting;
            } else if self.load.update(used, dur, queued) {
                tracing::warn!(
                    "NR can't keep up on this computer (load {:.0} %): standing aside",
                    self.load.value * 100.0
                );
                f.samples.copy_from_slice(&self.dry);
                f.discontinuity = true;
                self.state = NrState::Stood;
            }
        }
        f.nr_load = match self.state {
            NrState::Running { .. } => self.load.value,
            NrState::Stood => -1.0,
            NrState::Resting => 0.0,
        };
    }
}

/// The NR thread's load: its processing time over the audio's, smoothed over about a second. Over 90 % (or a backlog
/// building) for two seconds and it stands aside: late audio is worse than noisy audio.
#[derive(Default)]
struct Load {
    value: f32,
    over_s: f32,
    bypass: bool,
}

impl Load {
    const LIMIT: f32 = 0.9;
    const GRACE_S: f32 = 2.0;

    /// One frame: `used` seconds to process `dur` seconds of audio, `queued` frames waiting. True when it has just
    /// stood aside.
    fn update(&mut self, used: f32, dur: f32, queued: usize) -> bool {
        if dur <= 0.0 {
            return false;
        }
        let a = (dur / 1.0).min(1.0);
        self.value += a * (used / dur - self.value);
        if self.value > Self::LIMIT || queued > QUEUE / 2 {
            self.over_s += dur
        } else {
            self.over_s = 0.0
        }
        if self.over_s > Self::GRACE_S && !self.bypass {
            self.bypass = true;
            return true;
        }
        false
    }
}

impl Drop for NrWorker {
    /// Never waits for the thread (this runs on the receive thread): it is told to stop and ends on its own, after
    /// the frame it is on.
    fn drop(&mut self) {
        // (waits only for a frame being delivered, never for the network)
        *self.alive.lock() = false;
        self.tx = None;
        self.thread.take();
    }
}

pub(crate) fn nr_model(spec: &ReceiverSpec) -> Option<(nr::NrModel, f32)> {
    let n = spec.nr?;
    if spec.mode.stereo() {
        return None;
    }
    let model = n.model.unwrap_or(match spec.mode {
        Mode::Cwu | Mode::Cwl => nr::NrModel::Cw,
        _ => nr::NrModel::Voice,
    });
    Some((model, n.strength.clamp(0.0, 1.0)))
}

/// Queue a frame for the session (the oldest dropped when it falls a second behind).
pub(crate) fn deliver(sink: &AudioSink, mut frame: AudioFrame) {
    // Binaural: mono to the in-phase and quadrature pair (the state kept across frames; afresh after a gap).
    {
        let mut q = sink.quadrature.lock();
        if frame.binaural && frame.channels == 1 {
            if frame.discontinuity || q.is_none() {
                *q = Some(dsp::hilbert::Quadrature::default());
            }
            let mut st = Vec::new();
            q.as_mut().unwrap().binaural(&frame.samples, &mut st);
            frame.samples = st;
            frame.channels = 2;
        } else if !frame.binaural {
            *q = None;
        }
    }
    // The squelch: silence in place of the audio, faded in (2 ms) and out (10 ms) so it doesn't click.
    {
        let mut level = sink.gate.lock();
        let target = if frame.open { 1.0 } else { 0.0 };
        // After a gap (a new receiver's first frame among them) there is nothing to fade from: a squelch that
        // starts closed lets nothing out.
        if frame.discontinuity && target == 0.0 {
            *level = 0.0;
        }
        if *level != target || target == 0.0 {
            let ch = frame.channels.max(1) as usize;
            let ramp = ((frame.rate as f32 * if frame.open { 0.002 } else { 0.010 }) as usize).max(1);
            let from = *level;
            for (i, s) in frame.samples.iter_mut().enumerate() {
                let k = (i / ch) as f32;
                let g = if k >= ramp as f32 { target } else { from + (target - from) * (k + 1.0) / ramp as f32 };
                *s *= g;
            }
            *level = target;
        }
    }
    if let Some(t) = sink.tap.lock().as_ref() {
        t(&frame);
    }
    let mut q = sink.frames.lock();
    if q.len() >= QUEUE {
        q.pop_front();
        if let Some(f) = q.front_mut() {
            f.discontinuity = true;
        }
    }
    q.push_back(frame);
    drop(q);
    sink.notify.notify_one();
}

#[derive(Clone, Debug)]
pub struct AudioFrame {
    /// Mono audio to be made binaural on its way out (after NR).
    pub binaural: bool,
    /// CW decoded since the last frame, and the speed (wpm; NaN: the decoder is off).
    pub cw_text: String,
    pub cw_wpm: f32,
    /// The first sample's time in `TICK_HZ` ticks: the HL2's ADC ticks; for audio from elsewhere, a count at that
    /// rate, continuous while the audio is (`utc_ns` then places it).
    pub tick: u64,
    /// When it was received at the antenna (ns since 1970), for audio that doesn't come from this radio's ADC (an
    /// UberSDR receiver's, stamped by the instance; a feed's, from its source's `TimeBase`); None: from `tick`.
    pub utc_ns: Option<u64>,
    pub rate: u32,
    pub channels: u8,
    /// Interleaved when stereo; −1..1.
    pub samples: Vec<f32>,
    pub discontinuity: bool,
    /// Signal in the passband, dB referred to the LNA input (dBFS − LNA gain), before the AGC.
    pub signal_db: f32,
    /// The NR's load (its time over the audio's, smoothed); NAN without NR, 0 while it rests (nobody uses the
    /// audio), −1 once it couldn't keep up and stood aside (the audio then passes untouched until NR is turned on
    /// again, or the audio has gone unused for a while).
    pub nr_load: f32,
    /// The passband's SNR, dB (NAN until the noise is known).
    pub snr_db: f32,
    /// The strongest steady carrier in the passband: its offset from the dial (Hz) and how far it stands over the
    /// noise (dB); NaN: none. (What a "notch it" button aims at.)
    pub carrier_hz: f32,
    pub carrier_db: f32,
    /// The squelch passes this frame's audio (always, with the squelch off).
    pub open: bool,
    /// The adaptive filter's passband applied now and whether a fit is in force (None: off).
    pub adaptive: Option<crate::adaptive::Applied>,
}

/// Where a receiver's audio and state go.
pub struct AudioSink {
    pub frames: Mutex<VecDeque<AudioFrame>>,
    pub info: Mutex<ReceiverInfo>,
    pub info_changed: AtomicBool,
    pub notify: Arc<Notify>,
    /// The squelch's gain as last delivered (1 open, 0 closed).
    gate: Mutex<f32>,
    quadrature: Mutex<Option<dsp::hilbert::Quadrature>>,
    /// Each frame as it's delivered, also given to this (the server computer's own audio device: played there as
    /// it comes, whatever the session's connection is doing).
    pub tap: Mutex<Option<FrameTap>>,
    /// Someone uses the audio: a page plays it (or decodes or transcribes it), a program takes it. NR runs only
    /// while it does (true until the session says otherwise).
    heard: AtomicBool,
    /// A diversity partner's tap: the receiver's channel, referred to the antenna, goes to this link (nothing after
    /// the channel runs, and no frames come).
    pub iq_tap: Mutex<Option<Arc<DivLink>>>,
    /// The OTH radar canceller's state (`on` false while it doesn't run).
    pub othr: Mutex<OthrStatus>,
}

/// What a sink's frames are also given to, as they're delivered (on the engine's thread: quick, never blocking).
pub type FrameTap = Box<dyn Fn(&AudioFrame) + Send + Sync>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReceiverInfo {
    pub window: Option<u8>,
    /// Wanted a DDC and none was free: silent until one is.
    pub starved: bool,
}

/// At most this many frames wait for the session (1 s); older ones are dropped.
const QUEUE: usize = 50;

impl AudioSink {
    pub fn new(notify: Arc<Notify>) -> Arc<AudioSink> {
        Arc::new(AudioSink {
            frames: Mutex::new(VecDeque::new()),
            info: Mutex::new(ReceiverInfo::default()),
            info_changed: AtomicBool::new(true),
            notify,
            gate: Mutex::new(1.0),
            quadrature: Mutex::new(None),
            tap: Mutex::new(None),
            heard: AtomicBool::new(true),
            iq_tap: Mutex::new(None),
            othr: Mutex::new(OthrStatus::default()),
        })
    }

    /// Whether anyone uses the audio (see `heard`).
    pub fn heard(&self) -> bool {
        self.heard.load(Ordering::Relaxed)
    }

    pub fn set_heard(&self, on: bool) {
        self.heard.store(on, Ordering::Relaxed);
    }
}

pub(crate) struct Receiver {
    spec: ReceiverSpec,
    sink: Arc<AudioSink>,
    window: Option<u8>,
    starved: bool,
    channel: Option<Channel>,
    demod: Demod,
    agc: AudioAgc,
    eq: ParamEq,
    iq: Vec<num_complex::Complex32>,
    audio: Vec<f32>,
    discontinuity: bool,
    nr: Option<NrWorker>,
    /// The mute's fade: 1 heard, 0 muted.
    level: f32,
    /// The LNA compensation now (linear), ramped to a new value across a block.
    lna_comp: f32,
    /// The noise per FFT bin around the channel (smoothed; NAN: start again), the squelch, where the channel was
    /// (a retune restarts both), and scratch for the bins.
    n0: f32,
    gate: dsp::squelch::Gate,
    tuned: f64,
    bins: Vec<f32>,
    /// The manual notches (on the channel's I/Q) and those in reach this block; the automatic notch (on the audio,
    /// before the AGC; voice and AM modes).
    notches: dsp::notch::Bank,
    nspecs: Vec<dsp::notch::Spec>,
    anf: Option<dsp::anf::Anf>,
    /// The carrier being watched (absolute Hz), for how many blocks it has held, and its level over the noise.
    carrier: (f64, u32, f32),
    apf: Option<dsp::apf::Apf>,
    /// CW's narrow band-pass (see `CW_CHANNEL_MIN`), at its rate.
    narrow: Option<(dsp::apf::Apf, u32)>,
    ctcss: Option<dsp::ctcss::Ctcss>,
    ctcss_rate: u32,
    /// (with the rate it was made for)
    cwdec: Option<(dsp::cwdecode::CwDecoder, u32)>,
    /// The adaptive filter, its clock (ns, the blocks' time) and spectrum scratch.
    adapt: Option<crate::adaptive::Adaptive>,
    adapt_ns: i64,
    adapt_bins: Vec<f32>,
    /// Its channel's generation: one more each time it's made (a diversity tap's blocks carry it).
    tap_gen: u64,
    /// Diversity's state (with a `DivSpec`).
    div: Option<Box<div::DivRx>>,
    /// Diversity asked for on a window it can't run on (said once).
    div_refused: bool,
    /// From a window whose rate isn't a whole multiple of the output's: the channel's I/Q resampled to it, and
    /// scratch.
    resampler: Option<Resampler>,
    rs_out: Vec<num_complex::Complex32>,
    /// Where this block's audio starts, in window samples from the block's first channel sample (the resampler's
    /// output isn't on the channel's samples).
    t0: f64,
    /// A feed's frames, made 20 ms each whatever its blocks are.
    framer: Option<crate::feed::Framer>,
    /// The OTH radar canceller's slice, while it runs.
    othr: Option<Box<othr::OthrStage>>,
}

/// What a receiver spans (absolute Hz): its widest passband.
pub fn spec_range(spec: &ReceiverSpec) -> (f64, f64) {
    let off = spec.mode.channel_offset(spec.cw_pitch_hz);
    let (lo, hi) = spec.widest();
    (spec.freq_hz + off + lo, spec.freq_hz + off + hi)
}

impl Receiver {
    fn new(spec: ReceiverSpec, sink: Arc<AudioSink>) -> Receiver {
        let mut r = Receiver {
            demod: Demod::new(spec.mode, spec.rate as f64),
            agc: AudioAgc::new(spec.rate as f64),
            eq: ParamEq::new(spec.rate as f64, if spec.mode.stereo() { 2 } else { 1 }),
            spec,
            sink,
            window: None,
            starved: false,
            channel: None,
            iq: Vec::new(),
            audio: Vec::new(),
            discontinuity: true,
            nr: None,
            level: 1.0,
            lna_comp: f32::NAN,
            n0: f32::NAN,
            gate: Default::default(),
            tuned: f64::NAN,
            bins: Vec::new(),
            notches: dsp::notch::Bank::new(48_000.0),
            nspecs: Vec::new(),
            anf: None,
            apf: None,
            narrow: None,
            ctcss: None,
            ctcss_rate: 0,
            cwdec: None,
            carrier: (f64::NAN, 0, f32::NAN),
            adapt: None,
            adapt_ns: 0,
            adapt_bins: Vec::new(),
            tap_gen: 0,
            div: None,
            div_refused: false,
            resampler: None,
            rs_out: Vec::new(),
            t0: 0.0,
            framer: None,
            othr: None,
        };
        r.configure();
        r
    }

    /// What it needs of a window: its span, and a diversity receiver's whole slice.
    fn range(&self) -> (f64, f64) {
        let (lo, hi) = spec_range(&self.spec);
        match &self.spec.diversity {
            Some(d) => (lo.min(d.slice_hz - div::SLICE_RATE / 2.0), hi.max(d.slice_hz + div::SLICE_RATE / 2.0)),
            None => (lo, hi),
        }
    }

    fn set_window(&mut self, w: Option<u8>, starved: bool) {
        if w != self.window || starved != self.starved {
            self.window = w;
            self.starved = starved;
            self.channel = None;
            self.othr = None;
            if let Some(d) = self.div.as_mut() {
                d.slice = None;
            }
            self.discontinuity = true;
            *self.sink.info.lock() = ReceiverInfo { window: w, starved };
            self.sink.info_changed.store(true, Ordering::Release);
            self.sink.notify.notify_one();
        }
    }

    fn configure(&mut self) {
        self.demod.set_mode(self.spec.mode);
        // (A carrier's beat note is what the ANF takes out: in CW that would be the signal, in FM it is no use.)
        let anf = self.spec.anf && matches!(self.spec.mode, Mode::Usb | Mode::Lsb | Mode::Am | Mode::Sam);
        match (anf, self.anf.is_some()) {
            (true, false) => self.anf = Some(dsp::anf::Anf::default()),
            (false, true) => self.anf = None,
            _ => {}
        }
        // CW's peak filter; FM's tone squelch (a new detector for a new tone or rate).
        let cw = matches!(self.spec.mode, Mode::Cwu | Mode::Cwl);
        match (cw && self.spec.apf.is_some(), self.apf.is_some()) {
            (true, false) => self.apf = Some(dsp::apf::Apf::new(self.spec.rate as f32)),
            (false, true) => self.apf = None,
            _ => {}
        }
        let tone = if self.spec.mode == Mode::Fm { self.spec.ctcss_hz } else { 0.0 };
        if tone <= 0.0 {
            self.ctcss = None;
        } else if self.ctcss.as_ref().is_none_or(|c| c.tone() != tone || self.ctcss_rate != self.spec.rate) {
            self.ctcss = Some(dsp::ctcss::Ctcss::new(self.spec.rate as f32, tone));
            self.ctcss_rate = self.spec.rate;
        }
        self.agc.configure(self.spec.agc, self.spec.agc_tuning);
        let bands = if self.spec.eq_graphic {
            dsp::eq::graphic(&self.spec.eq.iter().map(|b| b.gain_db).collect::<Vec<_>>())
        } else {
            self.spec.eq.clone()
        };
        self.eq.set(self.spec.eq_on, &bands);
        self.agc.manual_gain = 10f32.powf(self.spec.gain_db / 20.0);
        // NR: a new worker when the model, rate or sink changes; the strength just updates.
        match (nr_model(&self.spec), self.nr.as_ref()) {
            (None, Some(_)) => {
                self.nr = None;
                self.discontinuity = true;
            }
            (Some((m, s)), Some(w)) if w.model == m && w.rate == self.spec.rate && Arc::ptr_eq(&w.sink, &self.sink) => {
                w.strength.store(s.to_bits(), Ordering::Relaxed);
            }
            (Some((m, s)), _) => {
                self.nr = None;
                self.nr = Some(NrWorker::start(m, self.spec.rate, s, self.sink.clone()));
                self.discontinuity = true;
            }
            (None, None) => {}
        }
    }
}

/// The AD9866's full scale at the antenna with the LNA at 0 dB, dBm: about +3 (its datasheet's 2 V p-p into the
/// transformer, less the front end's loss). Unmeasured: each radio's trim (a signal generator's level) corrects it.
pub const ADC_FS_DBM: f32 = 3.0;
/// An ADC full-scale sine in DDC units (a carrier's power), dB: measured in loopback, where the DAC's samples replace
/// the ADC's one for one (a tune carrier 12 dB under full scale read −14.6 dB, linear to 0.1 dB over 10 dB).
pub const DDC_FS_DB: f32 = -2.6;
/// dBm at the antenna for 0 dB of power in DDC units with the LNA at 0 dB.
pub const LEVEL_DBM_REF: f32 = ADC_FS_DBM - DDC_FS_DB;
/// The receivers' audio is referred to the antenna: the channel is scaled as if the LNA were at this gain, so an
/// RF gain change (the LNA AGC's, or the operator's) moves neither the audio nor what the audio AGC works from.
pub const LNA_REF_DB: f32 = 20.0;

#[derive(Default)]
pub struct Receivers {
    map: BTreeMap<u32, Receiver>,
    pub(crate) lna_db: f32,
    /// Added to the passband power (DDC units, less the LNA's gain) to make dBm: LEVEL_DBM_REF plus the radio's trim.
    pub(crate) level_db: f32,
    /// While transmitting: audio faded out (and the audio AGC held, so it doesn't pump on the leakage).
    pub(crate) mute: bool,
}

/// I/Q's rates (TCI's four): the channel's I/Q at that rate (from the HL2's 768 kHz windows, decimated by 16, 8, 4 or
/// 2; from a window at another rate, resampled, and from one slower than the rate asked, only the window's own band).
pub const IQ_RATES: [u32; 4] = [48_000, 96_000, 192_000, 384_000];

/// The output rate: the one asked for, raised if the passband needs more (audio quality is never cut to fit). I/Q
/// at one of its rates keeps it (its passband is the rate's own).
pub fn effective_rate(spec: &ReceiverSpec) -> u32 {
    if spec.mode == Mode::Iq && IQ_RATES.contains(&spec.rate) {
        return spec.rate;
    }
    let (lo, hi) = spec.widest();
    let need = 2.0 * lo.abs().max(hi.abs()) * 1.1;
    [12_000u32, 24_000, 48_000].into_iter().find(|&r| r >= spec.rate && r as f64 >= need).unwrap_or(48_000)
}

/// How a receiver's channel comes from a window: decimated by `d` (which divides the window's blocks), then, unless
/// that is the output rate exactly, resampled to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub d: usize,
    pub resample: bool,
}

/// The plan for output at `rate` from a window at `fs` (nominal; `fs_true` measured) in blocks of `l`, FFTs of `n`:
/// the whole decimation that makes the rate exactly when there is one (the HL2's windows: every rate, 768 kHz over
/// 64 to 2); else the most decimation that leaves at least the rate (the channel's FFT smallest, the resampler only
/// taking off the rest), and a resampler; a rate above the window's, no decimation and the resampler up.
pub fn plan(fs: f64, n: usize, l: usize, rate: u32, fs_true: f64) -> Plan {
    let divides = |d: usize| n.is_multiple_of(d) && l.is_multiple_of(d);
    let r = rate.max(1) as f64;
    if fs_true == fs {
        let d = (fs / r).round();
        if d >= 1.0 && fs / d == r && divides(d as usize) {
            return Plan { d: d as usize, resample: false };
        }
    }
    let most = ((fs / r).floor() as usize).max(1);
    Plan { d: (1..=most).rev().find(|&d| divides(d)).unwrap_or(1), resample: true }
}

/// A window's blocks for receivers: (FFT size `n`, block `l`). The HL2's 768 kHz: 30720 and 15360, 20 ms blocks
/// with 20 ms responses, 25 Hz bins. Any other rate: the same shape (`n` = 2`l`, so bins stay about 25 Hz and blocks
/// about 20 ms): `l` within 16..25 ms, of 2s, 3s and 5s only (the FFTs' sizes fast, at every decimation), chosen so
/// each output rate's decimation comes closest to leaving just that rate (least left to the resampler, smallest
/// channel FFTs), then nearest 20 ms; from 1 MS/s, the fewest 3s and 5s first (a power of two's FFT is several times
/// faster than one of many 3s and 5s, and at those rates it is most of the CPU). A rate that makes 20 ms exactly in such a size (96 kHz: 1920) gets it, and
/// with it whole decimations and no resampler.
pub fn block_sizes(fs: f64) -> (usize, usize) {
    if fs == windows::DDC_RATE {
        return (windows::RX_N, windows::RX_L);
    }
    let smooth = |mut x: usize| {
        for p in [2, 3, 5] {
            while x.is_multiple_of(p) {
                x /= p;
            }
        }
        x == 1
    };
    let (lo, hi) = (((0.016 * fs) as usize).max(16), ((0.025 * fs).ceil() as usize).max(32));
    let mut best = (f64::INFINITY, 0usize);
    for l in (lo..=hi).filter(|&l| smooth(l)) {
        let mut cost = 0.0;
        for rate in [12_000u32, 24_000, 48_000, 96_000, 192_000, 384_000] {
            let p = plan(fs, 2 * l, l, rate, fs);
            if !p.resample {
                continue;
            }
            // (what the channel leaves over the rate: the resampler's and the channel's extra work; and a little
            // for needing the resampler at all)
            cost += fs / p.d as f64 / rate as f64 - 1.0 + 0.01;
        }
        cost += 0.1 * (l as f64 / (0.02 * fs)).ln().abs();
        // From 1 MS/s, the front end's FFT first: it runs 2·fs points a second, and each factor of 3 or 5 in its size
        // costs a power of two's time a point again (rustfft, measured: 327680 points 2×, 324000 5×, 262144 1×; 8 MS/s
        // at 324000 is 22% of a core, at 262144 under 5%). Below, nothing: the decimations and 20 ms decide.
        if fs >= 1e6 {
            let (mut x, mut odd) = (2 * l, 0);
            for p in [3, 5] {
                while x.is_multiple_of(p) {
                    x /= p;
                    odd += 1;
                }
            }
            cost += 100.0 * odd as f64;
        }
        if cost < best.0 {
            best = (cost, l);
        }
    }
    let l = if best.1 > 0 { best.1 } else { ((0.02 * fs) as usize).max(16) };
    (2 * l, l)
}

impl Receivers {
    /// Every receiver's frequency.
    /// The receivers on window `w`, out to be worked on elsewhere (`bank.rs`), and back.
    pub(crate) fn take_window(&mut self, w: u8) -> Receivers {
        let map = self.map.extract_if(.., |_, r| r.window == Some(w)).collect();
        Receivers { map, lna_db: self.lna_db, level_db: self.level_db, mute: self.mute }
    }

    pub(crate) fn put_window(&mut self, mut r: Receivers) {
        self.map.append(&mut r.map);
    }

    pub(crate) fn freqs(&self) -> Vec<f64> {
        self.map.values().map(|r| r.spec.freq_hz).collect()
    }

    pub(crate) fn set(&mut self, id: u32, mut spec: ReceiverSpec, sink: Arc<AudioSink>) {
        spec.rate = effective_rate(&spec);
        match self.map.get_mut(&id) {
            Some(r) => {
                if r.spec.rate != spec.rate {
                    r.channel = None;
                    r.demod = Demod::new(spec.mode, spec.rate as f64);
                    r.agc = AudioAgc::new(spec.rate as f64);
                    r.discontinuity = true;
                    r.apf = None; // (built again for the new rate in configure)
                }
                if r.spec.rate != spec.rate || r.spec.mode.stereo() != spec.mode.stereo() {
                    r.eq = ParamEq::new(spec.rate as f64, if spec.mode.stereo() { 2 } else { 1 });
                }
                // (diversity on or off: the channel comes from another stream)
                if r.spec.diversity.is_some() != spec.diversity.is_some() {
                    r.channel = None;
                    r.div = None;
                    r.othr = None;
                    r.discontinuity = true;
                }
                // (the canceller off: the chain back on the stream itself; on, it starts with its first block)
                if r.spec.othr.is_some() && spec.othr.is_none() && r.othr.is_some() {
                    r.othr = None;
                    othr::fresh_chain(r);
                }
                if spec.othr.is_none() || spec.diversity.is_some() || spec.raw {
                    *sink.othr.lock() = OthrStatus::default();
                }
                r.spec = spec;
                r.sink = sink;
                r.configure();
            }
            None => {
                self.map.insert(id, Receiver::new(spec, sink));
            }
        }
    }

    pub(crate) fn remove(&mut self, id: u32) {
        self.map.remove(&id);
    }

    pub(crate) fn demands(&self) -> Vec<Demand> {
        self.map
            .iter()
            .map(|(&id, r)| {
                let (lo, hi) = r.range();
                Demand { user: User::Rx(id), lo, hi, center: r.spec.freq_hz, current: r.window, want: true }
            })
            .collect()
    }

    pub(crate) fn set_window(&mut self, id: u32, w: Option<u8>) {
        if let Some(r) = self.map.get_mut(&id) {
            r.set_window(w, w.is_none());
        }
    }

    /// The window's front end restarted: channels start again from its first block.
    pub(crate) fn restart_window(&mut self, w: u8) {
        for r in self.map.values_mut().filter(|r| r.window == Some(w)) {
            r.channel = None;
            r.othr = None;
            r.discontinuity = true;
            if let Some(d) = r.div.as_mut() {
                d.slice = None;
            }
        }
    }

    /// The blankers the window's receivers want (each different setting once).
    pub(crate) fn blankers(&self, w: u8) -> Vec<NbSpec> {
        let mut v: Vec<NbSpec> = Vec::new();
        for r in self.map.values().filter(|r| r.window == Some(w)) {
            if let Some(nb) = r.spec.nb {
                if !v.contains(&nb) {
                    v.push(nb);
                }
            }
        }
        v
    }

    /// One block of one of the window's streams, for the receivers listening to it: each makes 20 ms of audio.
    /// `tick`: the ADC tick of the block's first output sample.
    pub(crate) fn block(&mut self, w: u8, stream: Stream, center: f64, f: &Forward, tick: u64) {
        self.block_from(w, stream, center, f, tick, None);
    }

    /// As `block`, from a window of a source other than the HL2's DDCs (`src`: its time, rate and clock; None: the
    /// HL2's, `tick` its ADC's): its frames resampled as its rate needs and made 20 ms each, stamped from its clock.
    pub(crate) fn block_from(
        &mut self,
        w: u8,
        stream: Stream,
        center: f64,
        f: &Forward,
        tick: u64,
        src: Option<&crate::feed::SrcClock>,
    ) {
        let ctx = Ctx { lna: self.lna_db, mute: self.mute, level_db: self.level_db, src: src.copied() };
        let listens = |r: &Receiver| match stream {
            // (A blanker's receivers too, until its blocks are whole.)
            Stream::Raw(pending) => {
                r.spec.nb.is_none_or(|s| pending.iter().any(|&(p, ready)| p == s && f.block < ready))
            }
            Stream::Blanked(s) => r.spec.nb == Some(s),
        };
        for r in self.map.values_mut().filter(|r| r.window == Some(w) && listens(r)) {
            if r.spec.diversity.is_some() {
                // (two HL2s on one ADC clock, their windows at its rate, or the two tuners of one RSPduo, their
                // samples numbered in one count: nothing else lines up)
                if div::lines_up(f, src) {
                    div::block(r, f, center, tick, &ctx);
                    continue;
                }
                if !r.div_refused {
                    tracing::warn!(
                        "diversity needs two HL2s' {} kHz windows or an RSPduo's two tuners: receiving without it",
                        div::WINDOW_RATE / 1e3
                    );
                    r.div_refused = true;
                }
            }
            // A diversity partner's tap: the slice at the rate the window's decimation gives it (the receiver it
            // partners takes its own the same way), mixed at the nominal rate as that receiver's is (the two on one
            // clock: their frequencies the same in samples).
            if r.sink.iq_tap.lock().is_some() {
                let off = r.spec.freq_hz - center;
                let p = Plan { d: div::slice_decimation(f.fs, f.n, f.l), resample: false };
                process(r, f, center, off, tick, p, &ctx, false);
                continue;
            }
            // The OTH radar canceller: the receiver's chain on its cleaned slice (it delivers).
            if r.spec.othr.is_some() && !r.spec.raw {
                othr::block(r, f, center, tick, &ctx);
                continue;
            }
            if r.othr.take().is_some() {
                othr::fresh_chain(r);
            }
            let mut off = r.spec.freq_hz + r.spec.mode.channel_offset(r.spec.cw_pitch_hz) - center;
            let fs_true = src.map_or(f.fs, |s| s.fs);
            // (a source whose true rate isn't its nominal one: the offset as its samples have it)
            if fs_true != f.fs {
                off *= f.fs / fs_true;
            }
            let p = plan(f.fs, f.n, f.l, r.spec.rate, fs_true);
            let Some(frame) = process(r, f, center, off, tick, p, &ctx, false) else { continue };
            deliver_block(r, frame, src);
        }
    }
}

/// A block's frame out: as it is from an HL2's window; from another source, made into 20 ms frames dated by its
/// clock.
pub(crate) fn deliver_block(r: &mut Receiver, frame: AudioFrame, src: Option<&crate::feed::SrcClock>) {
    match src {
        None => send(r, frame),
        Some(s) => {
            // (the block's audio: where it starts in the source's ticks, and its samples' spacing)
            let at = s.tick + r.t0 * s.per_sample;
            let per_out = s.per_sample * s.fs / frame.rate.max(1) as f64;
            let frames = r.framer.get_or_insert_with(Default::default).push(frame, at, per_out, s);
            for fr in frames {
                send(r, fr);
            }
        }
    }
}

/// What every receiver's block shares: the LNA's gain, transmitting (the audio muted), the level's reference, and a
/// source's clock (None: the HL2's).
pub(crate) struct Ctx {
    pub lna: f32,
    pub mute: bool,
    pub level_db: f32,
    pub src: Option<crate::feed::SrcClock>,
}

/// A frame made: to the NR thread, or out (a measuring tap's always straight out).
pub(crate) fn send(r: &mut Receiver, frame: AudioFrame) {
    if r.spec.raw {
        return deliver(&r.sink, frame);
    }
    match r.nr.as_ref() {
        Some(w) => {
            if !w.push(frame) {
                // The NR thread fell a second behind: the next frame through says so.
                r.discontinuity = true;
            }
        }
        None => deliver(&r.sink, frame),
    }
}

/// I/Q referred to the antenna: scaled by `target`, ramped across the block from the last block's gain when it
/// changed (`state`: that gain; NAN: none yet).
pub(crate) fn compensate(state: &mut f32, iq: &mut [num_complex::Complex32], target: f32) {
    if state.is_nan() || (*state - target).abs() < 1e-6 {
        *state = target;
        if target != 1.0 {
            for z in iq.iter_mut() {
                *z *= target;
            }
        }
    } else {
        let (from, n) = (*state, iq.len().max(1) as f32);
        for (i, z) in iq.iter_mut().enumerate() {
            *z *= from + (target - from) * (i as f32 + 1.0) / n;
        }
        *state = target;
    }
}

/// One receiver's block from a stream (`f`, centred at `center`): its channel `off` from the centre at `f.fs`/`d`
/// (resampled to the receiver's rate when the plan says), then the whole chain to a frame (None: a diversity
/// partner's tap, whose slice went to its link). `stage2`: diversity's second stage, whose stream is already referred
/// to the antenna.
#[allow(clippy::too_many_arguments)]
pub(crate) fn process(
    r: &mut Receiver,
    f: &Forward,
    center: f64,
    off: f64,
    tick: u64,
    plan: Plan,
    ctx: &Ctx,
    stage2: bool,
) -> Option<AudioFrame> {
    let d = plan.d;
    let (lna, mute) = (ctx.lna, ctx.mute);
    let (mut lo, mut hi) = adapt(r, center, f, mute);
    if plan.resample {
        // (inside what the resampler keeps flat; I/Q faster than the window: only the window's own band)
        let edge = 0.46 * (f.fs / d as f64).min(r.spec.rate as f64);
        (lo, hi) = (lo.clamp(-edge, edge), hi.clamp(-edge, edge));
    }
    let pb = Passband { low: lo, high: hi };
    match r.channel.as_mut() {
        Some(c) if c.d == d => {
            c.set_offset(off);
            c.set_passband(pb);
        }
        _ => {
            r.channel = Some(Channel::new(f, d, off, pb));
            r.tap_gen += 1;
            r.resampler = None;
        }
    }
    let ch = r.channel.as_mut().unwrap();
    ch.process(f, &mut r.iq);
    // To the receiver's rate when the window's isn't a whole multiple of it, by the source's true rate (a change of
    // it carries straight on).
    r.t0 = 0.0;
    let out_rate = if plan.resample {
        let fs_true = ctx.src.map_or(f.fs, |s| s.fs);
        let (fi, fo) = (fs_true / d as f64, r.spec.rate as f64);
        let rs = r.resampler.get_or_insert_with(|| Resampler::new(fi, fo));
        rs.set_rates(fi, fo);
        let p = rs.process(&r.iq, &mut r.rs_out);
        std::mem::swap(&mut r.iq, &mut r.rs_out);
        r.t0 = p * d as f64;
        fo
    } else {
        r.resampler = None;
        ch.rate()
    };
    // Referred to the antenna (not for a raw receiver: PureSignal's feedback sets its own level; not diversity's
    // second stage, whose input already is).
    if r.spec.raw {
        r.lna_comp = f32::NAN;
    } else if !stage2 {
        compensate(&mut r.lna_comp, &mut r.iq, 10f32.powf((LNA_REF_DB - lna) / 20.0));
    }
    // A diversity partner's tap: the slice, as it is, to the receiver it partners: dated in an HL2's ADC ticks, or in
    // the count an RSPduo's tuners share; with the device's gain and level (its samples not referred to the antenna
    // as the HL2's are).
    if let Some(link) = r.sink.iq_tap.lock().as_ref() {
        let (tick, lna_db, level_db) = match ctx.src {
            None => (tick, lna, None),
            Some(s) => {
                let o = s.shared_off?;
                ((tick as i64 + o).max(0) as u64, s.gain_db.unwrap_or(0.0), Some(ctx.level_db))
            }
        };
        link.push_b(BBlock {
            tick,
            slice_hz: r.spec.freq_hz,
            generation: r.tap_gen,
            lna_db,
            level_db,
            rate: out_rate,
            iq: r.iq.clone(),
        });
        return None;
    }
    // Manual notches: at their absolute frequencies, as baseband offsets; those within a width of the passband.
    let base = r.spec.freq_hz + r.spec.mode.channel_offset(r.spec.cw_pitch_hz);
    r.nspecs.clear();
    for &(hz, width) in &r.spec.notches {
        let b = hz - base;
        if b > lo - width && b < hi + width {
            r.nspecs.push(dsp::notch::Spec { hz: b, width });
        }
    }
    r.notches.set(&r.nspecs, out_rate);
    if !r.notches.is_empty() {
        r.notches.process(&mut r.iq);
    }
    // Signal: the mean power in the passband, referred to the LNA input.
    // (as the radio has it: the window's noise below is too)
    // (diversity's second stage: its spectrum is referred to the antenna as its I/Q is, so nothing to undo)
    let undo = if r.spec.raw || stage2 { 1.0 } else { 10f32.powf((lna - LNA_REF_DB) / 10.0) };
    let p: f32 = r.iq.iter().map(|z| z.norm_sqr()).sum::<f32>() / r.iq.len().max(1) as f32 * undo;
    let at_lna = if stage2 { LNA_REF_DB } else { lna };
    let signal_db = 10.0 * p.max(1e-20).log10() - at_lna + ctx.level_db;
    // Noise: from the window's bins over the channel's span (its output rate, at least 64 bins); then the
    // passband's share of it, for the SNR.
    if (off - r.tuned).abs() > (hi - lo).max(500.0) {
        r.n0 = f32::NAN;
        r.gate.reset();
        if let Some(a) = r.anf.as_mut() {
            a.flush();
        }
    }
    r.tuned = off;
    let bin = f.bin_hz();
    let span = (f.n / d).max(64).min(f.n);
    let c = (off / bin).round() as i64;
    r.bins.clear();
    r.bins.extend(
        (0..span as i64).map(|j| f.spectrum[(c - span as i64 / 2 + j).rem_euclid(f.n as i64) as usize].norm_sqr()),
    );
    let est = dsp::squelch::noise_bin_energy(&mut r.bins);
    if est.is_finite() {
        // (About 0.5 s of smoothing; the first block starts it.)
        r.n0 = if r.n0.is_finite() { r.n0 + 0.04 * (est - r.n0) } else { est };
    }
    // A bin's energy is n·σ² of the input's noise; the passband holds (hi − lo)/fs of σ².
    let noise = r.n0 / f.n as f32 * ((hi - lo) / f.fs) as f32;
    let snr_db = dsp::squelch::snr_db(p, noise);
    // The strongest carrier in the passband, 15 dB over the noise per bin, steady (within 30 Hz) for 100 ms:
    // not a speech peak. Notches already placed are passed over, so the next one is found.
    let mut skip: Vec<(f64, f64)> =
        r.spec.notches.iter().map(|&(hz, w)| ((hz - center - w) / bin, (hz - center + w) / bin)).collect();
    // In AM, SAM and FM the carrier at the dial is the station's own: never the one to notch.
    if matches!(r.spec.mode, Mode::Am | Mode::Sam | Mode::Fm) {
        let k = (r.spec.freq_hz - center) / bin;
        skip.push((k - 3.0, k + 3.0));
    }
    let found = dsp::notch::carrier(
        &f.spectrum,
        ((off + lo) / bin).ceil() as i64,
        ((off + hi) / bin).floor() as i64,
        r.n0,
        15.0,
        &skip,
    )
    .map(|(k, db)| (center + k * bin, db));
    r.carrier = match found {
        Some((hz, db)) if (hz - r.carrier.0).abs() < 30.0 => (hz, r.carrier.1 + 1, db),
        Some((hz, db)) => (hz, 1, db),
        None => (f64::NAN, 0, f32::NAN),
    };
    let (carrier_hz, carrier_db) =
        if r.carrier.1 >= 5 { ((r.carrier.0 - r.spec.freq_hz) as f32, r.carrier.2) } else { (f32::NAN, f32::NAN) };
    let dt = r.iq.len() as f32 / r.spec.rate.max(1) as f32;
    let open = r.gate.update(snr_db, r.spec.squelch, r.spec.squelch_hang_s, dt);
    r.demod.process(&r.iq, &mut r.audio);
    // (a sample that isn't a number would stay in every filter after this)
    for v in r.audio.iter_mut() {
        if !v.is_finite() {
            *v = 0.0;
        }
    }
    match r.spec.narrow_cw() {
        Some((f0, w)) => {
            let rate = r.spec.rate;
            if r.narrow.as_ref().is_none_or(|(_, fs)| *fs != rate) {
                r.narrow = Some((dsp::apf::Apf::new(rate as f32), rate));
            }
            let (a, _) = r.narrow.as_mut().unwrap();
            a.bandpass(f0, w);
            a.process(&mut r.audio);
        }
        None => r.narrow = None,
    }
    // The CW decoder: on the demodulated audio, before the AGC (its own thresholds follow the level).
    let (cw_text, cw_wpm) = if r.spec.cw_decode && matches!(r.spec.mode, Mode::Cwu | Mode::Cwl) && !r.spec.raw {
        let rate = r.spec.rate;
        if r.cwdec.as_ref().is_none_or(|(_, fs)| *fs != rate) {
            r.cwdec = Some((dsp::cwdecode::CwDecoder::new(rate as f32, r.spec.cw_pitch_hz as f32), rate));
        }
        let (d, _) = r.cwdec.as_mut().unwrap();
        d.set_pitch(r.spec.cw_pitch_hz as f32);
        d.process(&r.audio);
        (d.take(), d.wpm())
    } else {
        r.cwdec = None;
        (String::new(), f32::NAN)
    };
    if let Some(a) = r.anf.as_mut() {
        a.process(&mut r.audio);
    }
    // FM's tone squelch: the gate opens only with the tone (and the tone is filtered out of the audio).
    let open = match r.ctcss.as_mut() {
        Some(c) if !r.spec.raw => {
            c.process(&mut r.audio);
            open && c.present
        }
        _ => open,
    };
    if r.spec.raw {
        return Some(AudioFrame {
            tick,
            utc_ns: None,
            rate: r.spec.rate,
            channels: if r.spec.mode.stereo() { 2 } else { 1 },
            samples: r.audio.clone(),
            discontinuity: std::mem::take(&mut r.discontinuity),
            signal_db,
            nr_load: f32::NAN,
            snr_db,
            carrier_hz,
            carrier_db,
            open: true,
            binaural: false,
            cw_text,
            cw_wpm,
            adaptive: None,
        });
    }
    r.eq.process(&mut r.audio);
    if !mute {
        // (stereo: the AGC takes the pair together, the louder channel setting the gain)
        r.agc.process(&mut r.audio);
    }
    if let (Some(a), Some((width, cut))) = (r.apf.as_mut(), r.spec.apf) {
        a.configure(r.spec.cw_pitch_hz as f32, width, cut);
        a.process(&mut r.audio);
    }
    // Mute: a fade over one frame (no click), then silence; back the same way.
    let target = if mute { 0.0 } else { 1.0 };
    if r.level != target || target == 0.0 {
        let n = r.audio.len().max(1) as f32;
        let from = r.level;
        for (i, s) in r.audio.iter_mut().enumerate() {
            *s *= from + (target - from) * (i as f32 + 1.0) / n;
        }
        r.level = target;
    }
    Some(AudioFrame {
        tick,
        utc_ns: None,
        rate: r.spec.rate,
        channels: if r.spec.mode.stereo() { 2 } else { 1 },
        samples: r.audio.clone(),
        discontinuity: std::mem::take(&mut r.discontinuity),
        signal_db,
        nr_load: f32::NAN,
        snr_db,
        carrier_hz,
        carrier_db,
        open,
        binaural: r.spec.binaural_on(),
        cw_text,
        cw_wpm,
        adaptive: r.adapt.as_ref().and_then(|a| a.applied()),
    })
}

/// How far either side of the carrier the adaptive filter measures (Hz: its scan and the floor's window beyond it):
/// 384 of the HL2's 25 Hz bins.
const ADAPT_SPAN_HZ: f64 = 9_600.0;

/// The passband this block: the adaptive filter's (one frame of it on the window's spectrum; held while
/// transmitting), else the operator's.
fn adapt(r: &mut Receiver, center: f64, f: &Forward, mute: bool) -> (f64, f64) {
    r.adapt_ns += (f.l as f64 / f.fs * 1e9) as i64;
    let Some(spec) = r.spec.adaptive_on() else {
        r.adapt = None;
        return r.spec.passband();
    };
    let base = (r.spec.low_hz.round() as i32, r.spec.high_hz.round() as i32);
    let a = r.adapt.get_or_insert_with(crate::adaptive::Adaptive::new);
    if !mute || a.applied().is_none() {
        let bin = f.bin_hz();
        let half = (ADAPT_SPAN_HZ / bin).round() as i64;
        let k = ((r.spec.freq_hz - center) / bin).round() as i64;
        r.adapt_bins.clear();
        r.adapt_bins.extend(
            (-half..half)
                .map(|j| 10.0 * f.spectrum[(k + j).rem_euclid(f.n as i64) as usize].norm_sqr().max(1e-30).log10()),
        );
        let floor = if r.n0.is_finite() && r.n0 > 0.0 { 10.0 * r.n0.log10() } else { -1000.0 };
        let usb = r.spec.mode == Mode::Usb;
        let width = 2.0 * half as f64 * bin;
        a.frame(r.adapt_ns, r.spec.freq_hz, usb, base, &spec, &r.adapt_bins, center + k as f64 * bin, width, floor);
    }
    let x = a.applied().unwrap();
    (x.low_hz as f64, x.high_hz as f64)
}

/// The flat part of a window, for the client to draw.
pub fn flat_range(center: f64) -> (f64, f64) {
    (center - windows::FLAT, center + windows::FLAT)
}

#[cfg(test)]
mod tests {
    use super::{
        AudioFrame, AudioSink, Load, NR_HOLD_S, NrStage, NrState, NrWorker, ReceiverSpec, Receivers, Stream, deliver,
    };
    use dsp::demod::{AgcSpeed, Mode};
    use dsp::fastconv::Forward;
    use num_complex::Complex32;

    fn spec(freq_hz: f64, mode: Mode, notches: Vec<(f64, f64)>) -> ReceiverSpec {
        let (low_hz, high_hz) = mode.default_passband();
        ReceiverSpec {
            freq_hz,
            mode,
            low_hz,
            high_hz,
            cw_pitch_hz: 600.0,
            agc: AgcSpeed::Off,
            agc_tuning: Default::default(),
            eq_on: false,
            eq_graphic: false,
            eq: vec![],
            gain_db: 0.0,
            rate: 48_000,
            nr: None,
            raw: true,
            squelch: None,
            squelch_hang_s: 0.5,
            nb: None,
            notches,
            anf: false,
            apf: None,
            sam_sideband: 0,
            binaural: false,
            ctcss_hz: 0.0,
            cw_decode: false,
            adaptive: None,
            diversity: None,
            othr: None,
        }
    }

    /// I/Q at TCI's rates: the rate kept, the tone where it is (its offset from the centre, the right sign: I and
    /// Q in order), at the same level at every rate, and a tone outside the rate's passband gone.
    #[test]
    fn iq_at_every_rate() {
        for rate in super::IQ_RATES {
            let mut s = spec(14.2e6 + 25_000.0, Mode::Iq, vec![]);
            s.rate = rate;
            let edge = 0.46 * rate as f64;
            (s.low_hz, s.high_hz) = (-edge, edge);
            assert_eq!(super::effective_rate(&s), rate);
            let tone = 14.2e6 + 25_000.0 + 0.3 * edge;
            let sink = AudioSink::new(std::sync::Arc::new(tokio::sync::Notify::new()));
            let mut rxs = Receivers::default();
            rxs.set(1, s.clone(), sink.clone());
            rxs.set_window(1, Some(0));
            let fs = 768_000.0;
            let mut fwd = Forward::new(fs, 30_720, 15_360);
            let center = 14.2e6;
            let x: Vec<Complex32> = (0..15_360 * 30)
                .map(|i| {
                    Complex32::from_polar(
                        0.01,
                        (std::f64::consts::TAU * ((tone - center) * i as f64 / fs).fract()) as f32,
                    )
                })
                .collect();
            fwd.push(&x, |f| rxs.block(0, Stream::Raw(&[]), center, f, 0));
            let q: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
            let last = q.last().unwrap();
            assert_eq!((last.rate, last.channels), (rate, 2));
            assert_eq!(last.samples.len(), 2 * rate as usize / 50, "20 ms of I/Q pairs");
            let z: Vec<Complex32> = q[q.len() - 10..]
                .iter()
                .flat_map(|f| f.samples.chunks_exact(2).map(|p| Complex32::new(p[0], p[1])))
                .collect();
            let level = z.iter().map(|v| v.norm()).sum::<f32>() / z.len() as f32;
            assert!((level - 0.01).abs() < 0.0005, "{rate}: level {level}");
            // (the frequency from the phase's turn per sample)
            let turn: f64 = z.windows(2).map(|w| (w[1] * w[0].conj()).arg() as f64).sum::<f64>() / (z.len() - 1) as f64;
            let hz = turn * rate as f64 / std::f64::consts::TAU;
            assert!((hz - 0.3 * edge).abs() < 1.0, "{rate}: {hz:.1} Hz, wanted {:.1}", 0.3 * edge);
        }
    }

    /// The receiver's audio power (dB) over its last 0.5 s, with a tone at `tone` (absolute Hz) in a window centred
    /// on 14.2 MHz.
    fn heard(s: ReceiverSpec, tone: f64) -> f64 {
        run(s, tone).0
    }

    /// As `heard`, and the carrier the receiver last reported (offset from the dial, Hz).
    fn run(s: ReceiverSpec, tone: f64) -> (f64, f32) {
        let (db, c, _) = run_lna(s, tone, 0.0);
        (db, c)
    }

    /// As `run`, through an LNA of `lna` dB (the input that much over its 0 dB level), and the signal reported.
    fn run_lna(s: ReceiverSpec, tone: f64, lna: f32) -> (f64, f32, f32) {
        let center = 14.2e6;
        let fs = 768_000.0;
        let (am, dial) = (matches!(s.mode, Mode::Am | Mode::Sam), s.freq_hz - center);
        let mut rxs = Receivers::default();
        rxs.lna_db = lna;
        let g = 10f32.powf(lna / 20.0);
        let sink = AudioSink::new(std::sync::Arc::new(tokio::sync::Notify::new()));
        rxs.set(1, s, sink.clone());
        rxs.set_window(1, Some(0));
        let mut fwd = Forward::new(fs, 30_720, 15_360);
        // The tone over a noise floor (as the radio always has: the noise estimate needs one), 55 dB down per bin.
        let mut seed = 3u64;
        let mut u = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        // In AM the station's carrier at the dial too: a heterodyne is heard as its beat against it.
        let x: Vec<Complex32> = (0..15_360 * 75)
            .map(|i| {
                let t = i as f64 / fs;
                let mut z = Complex32::from_polar(0.01, (std::f64::consts::TAU * ((tone - center) * t).fract()) as f32)
                    + Complex32::new(u(), u()) * 3.5e-4;
                if am {
                    z += Complex32::from_polar(0.05, (std::f64::consts::TAU * (dial * t).fract()) as f32);
                }
                z * g
            })
            .collect();
        fwd.push(&x, |f| rxs.block(0, Stream::Raw(&[]), center, f, 0));
        let q: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        let tail: Vec<f32> = q[q.len() - 25..].iter().flat_map(|f| f.samples.iter().copied()).collect();
        let last = q.last().unwrap();
        (
            10.0 * (tail.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / tail.len() as f64).log10(),
            last.carrier_hz,
            last.signal_db,
        )
    }

    /// The adaptive filter on a wide SSB signal (tones every 50 Hz from 150 Hz to 3.6 kHz over the noise): in force
    /// within a few seconds, the passband fitted out past the operator's 2.9 kHz and within the limit; in either
    /// sideband. Off in AM and on a measuring tap; its limits widen the rate when they need to.
    #[test]
    fn adaptive_filter_fits_a_wide_signal() {
        for mode in [Mode::Usb, Mode::Lsb] {
            let center = 14.2e6;
            let dial = 14.21e6;
            let fs = 768_000.0;
            let mut s = spec(dial, mode, vec![]);
            s.raw = false;
            (s.low_hz, s.high_hz) = if mode == Mode::Usb { (100.0, 2900.0) } else { (-2900.0, -100.0) };
            s.adaptive = Some(crate::AdaptiveSpec { max_high_hz: 4000, ..Default::default() });
            assert_eq!(super::effective_rate(&s), 48_000);
            let sink = AudioSink::new(std::sync::Arc::new(tokio::sync::Notify::new()));
            let mut rxs = Receivers::default();
            rxs.set(1, s.clone(), sink.clone());
            rxs.set_window(1, Some(0));
            let mut fwd = Forward::new(fs, 30_720, 15_360);
            let mut seed = 7u64;
            let mut u = move || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
            };
            let side = if mode == Mode::Usb { 1.0 } else { -1.0 };
            let tones: Vec<(f64, f64)> =
                (3..=72).map(|k| (dial - center + side * 50.0 * k as f64, k as f64 * 2.4)).collect();
            let x: Vec<Complex32> = (0..15_360 * 200)
                .map(|i| {
                    let t = i as f64 / fs;
                    let mut z = Complex32::new(u(), u()) * 3.5e-4;
                    for &(f, ph) in &tones {
                        z += Complex32::from_polar(0.002, (std::f64::consts::TAU * (f * t).fract() + ph) as f32);
                    }
                    z
                })
                .collect();
            fwd.push(&x, |f| rxs.block(0, Stream::Raw(&[]), center, f, 0));
            let q: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
            let a = q.last().unwrap().adaptive.expect("adaptive state");
            let (lo, hi) = if mode == Mode::Usb { (a.low_hz, a.high_hz) } else { (-a.high_hz, -a.low_hz) };
            assert!(a.active && (0..=300).contains(&lo) && (3500..=4000).contains(&hi), "{mode:?} {a:?}");
        }
        let mut s = spec(14.21e6, Mode::Usb, vec![]);
        s.adaptive = Some(crate::AdaptiveSpec { max_high_hz: 6000, ..Default::default() });
        s.rate = 12_000;
        assert_eq!(s.adaptive_on(), None, "a measuring tap: off");
        s.raw = false;
        assert_eq!(super::effective_rate(&s), 24_000);
        assert_eq!(s.widest(), (0.0, 6000.0));
        s.mode = Mode::Am;
        assert_eq!(s.adaptive_on(), None);
        s.mode = Mode::Lsb;
        (s.low_hz, s.high_hz) = (-2900.0, -100.0);
        assert_eq!(s.widest(), (-6000.0, 0.0));
    }

    #[test]
    fn narrow_cw_filters_are_as_narrow_as_asked_without_loss() {
        for mode in [Mode::Cwu, Mode::Cwl] {
            let mut wide = spec(14.205e6, mode, vec![]);
            wide.raw = false;
            (wide.low_hz, wide.high_hz) = (-250.0, 250.0);
            let mut narrow = wide.clone();
            (narrow.low_hz, narrow.high_hz) = (-25.0, 25.0);
            // The tone at the pitch (the signal's own frequency on the dial).
            let on = 14.205e6;
            let ref_db = heard(wide.clone(), on);
            let centre = heard(narrow.clone(), on) - ref_db;
            assert!(centre.abs() < 1.0, "{mode:?}: 50 Hz, {centre:.1} dB at the centre");
            // 100 Hz off: well down (the old channel-only 50 Hz filter let it through at about −10 dB).
            let off = if mode == Mode::Cwu { on + 100.0 } else { on - 100.0 };
            let skirt = heard(narrow, off) - ref_db;
            assert!(skirt < -20.0, "{mode:?}: 100 Hz off, {skirt:.1} dB");
        }
    }

    #[test]
    fn audio_and_signal_stay_put_when_the_lna_moves() {
        let mut s = spec(14.205e6, Mode::Usb, vec![]);
        s.raw = false;
        s.gain_db = 20.0;
        let tone = 14.2062e6;
        // The same antenna signal through the LNA at 20 dB and at 48 dB (28 dB more at the ADC).
        let (a20, _, s20) = run_lna(s.clone(), tone, 20.0);
        let (a48, _, s48) = run_lna(s.clone(), tone, 48.0);
        assert!((a20 - a48).abs() < 0.3, "audio moved {:.2} dB", a48 - a20);
        assert!((s20 - s48).abs() < 0.3, "signal moved {:.2} dB", s48 - s20);
        // A raw receiver (PureSignal's) gets what the ADC has.
        let mut r = s.clone();
        r.raw = true;
        let (r20, _, _) = run_lna(r.clone(), tone, 20.0);
        let (r48, _, _) = run_lna(r, tone, 48.0);
        assert!((r48 - r20 - 28.0).abs() < 0.5, "raw moved {:.2} dB", r48 - r20);
    }

    #[test]
    fn cw_is_decoded_through_the_receiver() {
        let center = 14.2e6;
        let fs = 768_000.0;
        let dial = 14.2031e6;
        let mut s = spec(dial, Mode::Cwu, vec![]);
        s.raw = false;
        s.cw_decode = true;
        let mut rxs = Receivers::default();
        let sink = AudioSink::new(std::sync::Arc::new(tokio::sync::Notify::new()));
        rxs.set(1, s.clone(), sink.clone());
        rxs.set_window(1, Some(0));
        let mut fwd = Forward::new(fs, 30_720, 15_360);
        // "CQ PARIS" at 30 wpm, a carrier at the dial (on frequency) keyed with 5 ms edges centred on the key times.
        let dit = 1.2 / 30.0;
        let mut runs: Vec<(bool, f64)> = vec![(false, 0.3)];
        for w in ["CQ", "PARIS"] {
            for (ci, c) in w.chars().enumerate() {
                if ci > 0 {
                    runs.push((false, 3.0 * dit));
                }
                for (i, e) in dsp::cwdecode::code_of(c).unwrap().chars().enumerate() {
                    if i > 0 {
                        runs.push((false, dit));
                    }
                    runs.push((true, if e == '.' { dit } else { 3.0 * dit }));
                }
            }
            runs.push((false, 7.0 * dit));
        }
        runs.push((false, 0.4));
        let mut edges = Vec::new();
        let mut t = 0.0;
        for (down, d) in runs {
            if down {
                edges.push((t, t + d));
            }
            t += d;
        }
        let env = |t: f64| {
            edges
                .iter()
                .map(|&(a, b)| {
                    let rise = ((t - a) / 0.005 + 0.5).clamp(0.0, 1.0);
                    let fall = ((b - t) / 0.005 + 0.5).clamp(0.0, 1.0);
                    let r = 0.5 - 0.5 * (std::f64::consts::PI * rise).cos();
                    let f = 0.5 - 0.5 * (std::f64::consts::PI * fall).cos();
                    r.min(f)
                })
                .fold(0.0, f64::max)
        };
        let n = ((t * fs) as usize / 15_360 + 1) * 15_360;
        let mut seed = 5u64;
        let mut u = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        let x: Vec<Complex32> = (0..n)
            .map(|i| {
                let t = i as f64 / fs;
                Complex32::from_polar(
                    0.01 * env(t) as f32,
                    (std::f64::consts::TAU * ((dial - center) * t).fract()) as f32,
                ) + Complex32::new(u(), u()) * 3.5e-4
            })
            .collect();
        // (in pieces, the frames taken as they come: the sink holds a second)
        let mut q: Vec<AudioFrame> = Vec::new();
        for c in x.chunks(15_360 * 10) {
            fwd.push(c, |f| rxs.block(0, Stream::Raw(&[]), center, f, 0));
            q.extend(sink.frames.lock().drain(..));
        }
        let text: String = q.iter().map(|f| f.cw_text.as_str()).collect();
        let wpm = q.last().unwrap().cw_wpm;
        assert_eq!(text.trim(), "CQ PARIS", "decoded {text:?} at {wpm:.1} wpm");
        assert!((wpm - 30.0).abs() < 2.0, "{wpm}");
        // Off: no text, no speed.
        s.cw_decode = false;
        rxs.set(1, s, sink.clone());
        fwd.push(&x[..15_360 * 20], |f| rxs.block(0, Stream::Raw(&[]), center, f, 0));
        let q: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        assert!(q.iter().all(|f| f.cw_text.is_empty() && f.cw_wpm.is_nan()));
    }

    #[test]
    fn the_automatic_notch_takes_a_heterodyne_but_not_a_cw_signal() {
        let with = |mode, anf| {
            let mut s = spec(14.205e6, mode, vec![]);
            s.anf = anf;
            s
        };
        let tone = 14.2062e6;
        let drop = heard(with(Mode::Usb, false), tone) - heard(with(Mode::Usb, true), tone);
        assert!(drop > 20.0, "USB: the ANF took only {drop:.1} dB");
        let cw = 14.20505e6;
        let drop = heard(with(Mode::Cwu, false), cw) - heard(with(Mode::Cwu, true), cw);
        assert!(drop.abs() < 0.1, "CW: the ANF changed the signal by {drop:.2} dB");
    }

    #[test]
    fn the_carrier_to_notch_is_reported_where_it_is() {
        for (f, mode, tone) in [
            (14.205e6, Mode::Usb, 14.2062e6 + 7.3),
            (14.205e6, Mode::Lsb, 14.2038e6 - 11.0),
            (14.205e6, Mode::Cwu, 14.20505e6),
            (14.205e6, Mode::Am, 14.2063e6),
        ] {
            let (_, c) = run(spec(f, mode, vec![]), tone);
            assert!((c as f64 - (tone - f)).abs() < 3.0, "{mode:?}: reported {c}, is {}", tone - f);
            // Notched: it is passed over (nothing else to report).
            let (_, c) = run(spec(f, mode, vec![(tone, 50.0)]), tone);
            assert!(c.is_nan(), "{mode:?}: still reported {c} under its notch");
        }
        // Outside the passband: not reported.
        let (_, c) = run(spec(14.205e6, Mode::Usb, vec![]), 14.2085e6);
        assert!(c.is_nan(), "reported {c} outside the passband");
    }

    #[test]
    fn a_notch_takes_out_the_carrier_it_sits_on_in_every_mode() {
        // (receiver frequency, mode, the tone): a beat note inside each mode's passband.
        for (f, mode, tone) in [
            (14.205e6, Mode::Usb, 14.2062e6),
            (14.205e6, Mode::Lsb, 14.2038e6),
            (14.205e6, Mode::Cwu, 14.20505e6),
            (14.205e6, Mode::Cwl, 14.20495e6),
            (14.205e6, Mode::Am, 14.2063e6),
        ] {
            let clear = heard(spec(f, mode, vec![]), tone);
            let notched = heard(spec(f, mode, vec![(tone, 50.0)]), tone);
            let beside = heard(spec(f, mode, vec![(tone + 400.0, 50.0)]), tone);
            assert!(clear - notched > 30.0, "{mode:?}: only {:.1} dB", clear - notched);
            assert!((clear - beside).abs() < 0.5, "{mode:?}: a notch 400 Hz away took {:.2} dB", clear - beside);
        }
    }

    #[test]
    fn sam_keeps_the_chosen_sideband() {
        let with = |side| {
            let mut s = spec(14.205e6, Mode::Sam, vec![]);
            s.sam_sideband = side;
            s
        };
        // A tone 1.5 kHz under the carrier (the lower sideband) and one over it.
        let (lower, upper) = (14.2035e6, 14.2065e6);
        let both_l = heard(with(0), lower);
        assert!((heard(with(-1), lower) - both_l).abs() < 1.0, "LSB lost its own sideband");
        assert!(both_l - heard(with(1), lower) > 30.0, "USB kept the lower sideband");
        let both_u = heard(with(0), upper);
        assert!((heard(with(1), upper) - both_u).abs() < 1.0, "USB lost its own sideband");
        assert!(both_u - heard(with(-1), upper) > 30.0, "LSB kept the upper sideband");
        // The PLL still has the carrier: the tone is heard at its pitch, not as a beat (both sidebands' level).
        assert!((both_l - both_u).abs() < 1.0);
    }

    #[test]
    fn binaural_audio_is_a_quadrature_pair_and_says_so() {
        let mut s = spec(14.205e6, Mode::Cwu, vec![]);
        s.raw = false;
        s.binaural = true;
        assert_eq!(s.channels(), 2);
        s.mode = Mode::Am;
        assert_eq!(s.channels(), 1, "binaural is for SSB and CW only");
        let sink = AudioSink::new(std::sync::Arc::new(tokio::sync::Notify::new()));
        let tone: Vec<f32> =
            (0..960).map(|i| (std::f32::consts::TAU * 600.0 * i as f32 / 48_000.0).sin() * 0.5).collect();
        for k in 0..10 {
            deliver(
                &sink,
                AudioFrame {
                    tick: k,
                    utc_ns: None,
                    rate: 48_000,
                    channels: 1,
                    samples: tone.clone(),
                    discontinuity: k == 0,
                    signal_db: 0.0,
                    nr_load: f32::NAN,
                    snr_db: 0.0,
                    carrier_hz: f32::NAN,
                    carrier_db: f32::NAN,
                    open: true,
                    binaural: true,
                    cw_text: String::new(),
                    cw_wpm: f32::NAN,
                    adaptive: None,
                },
            );
        }
        let q: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        let f = &q[9];
        assert_eq!((f.channels, f.samples.len()), (2, 1920));
        let (l, r): (Vec<f32>, Vec<f32>) = f.samples.chunks(2).map(|c| (c[0], c[1])).unzip();
        let p = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>();
        let lr = l.iter().zip(&r).map(|(a, b)| a * b).sum::<f32>() / (p(&l) * p(&r)).sqrt();
        assert!((10.0 * (p(&l) / p(&r)).log10()).abs() < 0.2 && lr.abs() < 0.05, "corr {lr}");
        // Back to mono: one channel again.
        deliver(
            &sink,
            AudioFrame {
                tick: 11,
                utc_ns: None,
                rate: 48_000,
                channels: 1,
                samples: tone.clone(),
                discontinuity: false,
                signal_db: 0.0,
                nr_load: f32::NAN,
                snr_db: 0.0,
                carrier_hz: f32::NAN,
                carrier_db: f32::NAN,
                open: true,
                binaural: false,
                cw_text: String::new(),
                cw_wpm: f32::NAN,
                adaptive: None,
            },
        );
        assert_eq!(sink.frames.lock().back().unwrap().channels, 1);
    }

    #[test]
    fn squelch_fades_to_silence_and_back() {
        let sink = AudioSink::new(std::sync::Arc::new(tokio::sync::Notify::new()));
        let frame = |open| AudioFrame {
            tick: 0,
            utc_ns: None,
            rate: 48_000,
            channels: 1,
            samples: vec![1.0; 960],
            discontinuity: false,
            signal_db: 0.0,
            nr_load: f32::NAN,
            snr_db: 0.0,
            carrier_hz: f32::NAN,
            carrier_db: f32::NAN,
            open,
            binaural: false,
            cw_text: String::new(),
            cw_wpm: f32::NAN,
            adaptive: None,
        };
        deliver(&sink, frame(true));
        deliver(&sink, frame(false));
        deliver(&sink, frame(false));
        deliver(&sink, frame(true));
        let q: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        assert!(q[0].samples.iter().all(|&v| v == 1.0), "open: untouched");
        // Closing: a 10 ms fade (480 samples), falling all the way, then silence.
        let c = &q[1].samples;
        assert!(
            c[0] > 0.99 && c[240] > 0.45 && c[240] < 0.55 && c[479] == 0.0 && c[959] == 0.0,
            "{} {} {}",
            c[0],
            c[240],
            c[479]
        );
        assert!(q[2].samples.iter().all(|&v| v == 0.0));
        // Opening: 2 ms (96 samples) up, then whole.
        let o = &q[3].samples;
        assert!(o[0] < 0.05 && o[95] == 1.0 && o[500] == 1.0);
        // A new receiver whose squelch starts closed: silence from the first sample.
        let sink = AudioSink::new(std::sync::Arc::new(tokio::sync::Notify::new()));
        deliver(&sink, AudioFrame { discontinuity: true, ..frame(false) });
        assert!(sink.frames.lock()[0].samples.iter().all(|&v| v == 0.0));
    }

    fn mono(samples: Vec<f32>, rate: u32) -> AudioFrame {
        AudioFrame {
            tick: 0,
            utc_ns: None,
            rate,
            channels: 1,
            samples,
            discontinuity: false,
            signal_db: 0.0,
            nr_load: f32::NAN,
            snr_db: 0.0,
            carrier_hz: f32::NAN,
            carrier_db: f32::NAN,
            open: true,
            binaural: false,
            cw_text: String::new(),
            cw_wpm: f32::NAN,
            adaptive: None,
        }
    }

    /// A 500 Hz sine at 12 kHz, `n` samples from sample `at`.
    fn sine(at: usize, n: usize) -> Vec<f32> {
        (at..at + n).map(|i| 0.5 * (std::f32::consts::TAU * 500.0 * i as f32 / 12_000.0).sin()).collect()
    }

    /// NR runs only while the audio is used (and for a hold after: back straight away it carries on), and starts
    /// and rests without a click: at strength 0 NR is a pure delay, so what comes out can be checked sample for
    /// sample. Starting, the audio as it is until the network's output arrives, then a crossfade into it (the audio
    /// then NR's latency late); resting, a crossfade back. The frames keep their length, and say nothing has broken.
    #[test]
    fn nr_runs_only_while_heard_and_switches_without_a_click() {
        let lat = nr::Nr::new(nr::NrModel::Voice, 12_000).latency();
        let fade = (12_000.0 * super::NR_FADE_S) as usize;
        let mut st = NrStage::new(nr::NrModel::Voice, 12_000);
        let (mut at, mut out, mut input) = (0usize, Vec::new(), Vec::new());
        let mut run =
            |st: &mut NrStage, heard: bool, frames: usize, out: &mut Vec<f32>, input: &mut Vec<f32>| -> Vec<f32> {
                let mut loads = Vec::new();
                for _ in 0..frames {
                    let x = sine(at, 240);
                    let mut f = mono(x.clone(), 12_000);
                    st.frame(&mut f, 0.0, heard, 0);
                    assert_eq!(f.samples.len(), 240);
                    assert!(!f.discontinuity);
                    loads.push(f.nr_load);
                    out.extend(f.samples);
                    input.extend(x);
                    at += 240;
                }
                loads
            };
        // Not heard from the start: never starts.
        let loads = run(&mut st, false, 50, &mut out, &mut input);
        assert!(!st.running() && loads.iter().all(|&l| l == 0.0));
        assert_eq!(out, input);
        // Heard: it starts, the audio as it was through its latency, then into the delayed audio.
        let s0 = out.len();
        run(&mut st, true, 50, &mut out, &mut input);
        assert!(st.running());
        assert_eq!(out[s0..s0 + lat], input[s0..s0 + lat], "the audio as it is while the network fills");
        for n in s0 + lat + fade..out.len() {
            assert!((out[n] - input[n - lat]).abs() < 1e-5, "{n}: NR's audio, its latency late");
        }
        // Unheard for less than the hold: it carries on.
        run(&mut st, false, (NR_HOLD_S * 50.0) as usize - 5, &mut out, &mut input);
        run(&mut st, true, 10, &mut out, &mut input);
        assert!(st.running());
        // Unheard past the hold: it rests, back to the audio as it is.
        let loads = run(&mut st, false, (NR_HOLD_S * 50.0) as usize + 10, &mut out, &mut input);
        assert!(!st.running() && *loads.last().unwrap() == 0.0);
        let tail = out.len() - 240 * 5;
        assert_eq!(out[tail..], input[tail..]);
        // And starts again when heard (afresh: the audio as it is first).
        let s1 = out.len();
        run(&mut st, true, 20, &mut out, &mut input);
        assert!(st.running());
        assert_eq!(out[s1..s1 + lat], input[s1..s1 + lat]);
        // Never a step: the sine's own slope (0.13 a sample) and the crossfade's share, far under a click's.
        let step = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
        assert!(step < 0.16, "a step of {step}");
    }

    /// Stood aside (it couldn't keep up): the audio as it is while heard; once unheard it rests, and when it's
    /// heard again it tries afresh (fewer receivers' NR may be running by then).
    #[test]
    fn nr_that_stood_aside_tries_again_after_resting() {
        let mut st = NrStage::new(nr::NrModel::Cw, 12_000);
        st.state = NrState::Stood;
        let mut f = mono(sine(0, 240), 12_000);
        st.frame(&mut f, 1.0, true, 0);
        assert_eq!((f.samples, f.nr_load), (sine(0, 240), -1.0));
        for _ in 0..(NR_HOLD_S * 50.0) as usize + 2 {
            st.frame(&mut mono(sine(0, 240), 12_000), 1.0, false, 0);
        }
        assert!(matches!(st.state, NrState::Resting));
        let mut f = mono(sine(0, 240), 12_000);
        st.frame(&mut f, 1.0, true, 0);
        assert!(st.running() && f.nr_load >= 0.0);
    }

    /// The worker: frames of a receiver nobody hears pass as they are, in order; heard, they go through the network.
    #[test]
    fn nr_worker_rests_while_its_sink_is_not_heard() {
        let sink = AudioSink::new(std::sync::Arc::new(tokio::sync::Notify::new()));
        sink.set_heard(false);
        let w = NrWorker::start(nr::NrModel::Voice, 12_000, 1.0, sink.clone());
        let take = |n: usize| {
            let t = std::time::Instant::now();
            while sink.frames.lock().len() < n {
                assert!(t.elapsed().as_secs() < 20, "frames didn't come");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            sink.frames.lock().drain(..).collect::<Vec<_>>()
        };
        for i in 0..20 {
            assert!(w.push(mono(sine(i * 240, 240), 12_000)));
        }
        let q = take(20);
        for (i, f) in q.iter().enumerate() {
            assert_eq!(f.samples, sine(i * 240, 240), "frame {i} as it was");
            assert_eq!(f.nr_load, 0.0);
        }
        sink.set_heard(true);
        for i in 20..40 {
            assert!(w.push(mono(sine(i * 240, 240), 12_000)));
        }
        let q = take(20);
        assert!(q.iter().all(|f| f.nr_load >= 0.0));
        assert_ne!(q.last().unwrap().samples, sine(39 * 240, 240), "through the network");
    }

    #[test]
    fn nr_load_stands_aside_only_when_it_stays_behind() {
        let mut l = Load::default();
        // 20 ms frames processed in 4 ms: 20 % load, for ten seconds.
        for _ in 0..500 {
            assert!(!l.update(0.004, 0.02, 0));
        }
        assert!((l.value - 0.2).abs() < 0.01);
        // A slow second (a busy machine) passes.
        for _ in 0..50 {
            assert!(!l.update(0.025, 0.02, 0));
        }
        for _ in 0..200 {
            l.update(0.004, 0.02, 0);
        }
        assert!(!l.bypass);
        // Staying over the limit: it stands aside once, after the grace.
        let mut stood = 0;
        for _ in 0..300 {
            stood += l.update(0.03, 0.02, 0) as u32;
        }
        assert_eq!(stood, 1);
        assert!(l.bypass);
        // A backlog alone counts too.
        let mut b = Load::default();
        let n = (0..200).take_while(|_| !b.update(0.001, 0.02, super::QUEUE)).count();
        assert!((90..=110).contains(&n), "{n}");
    }
}
