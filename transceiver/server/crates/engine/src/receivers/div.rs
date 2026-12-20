//! Diversity reception in the engine. A receiver with a `DivSpec` (on radio A) takes a 48 kHz slice of its window
//! around `slice_hz`; radio B's engine has a tap receiver on the same slice (an I/Q receiver whose sink's `iq_tap`
//! is the same `DivLink`), whose blocks reach A's engine through the link. `dsp::diversity` lines B up with A and
//! combines them; what it gives (or A and B apart, for stereo) then goes through the receiver's ordinary chain as a
//! second stage: a 48 kHz front end of its own (20 ms blocks, 25 Hz bins, as the window's), the receiver's channel
//! from it, and everything after the channel as any receiver has it.
//!
//! The link also carries what the session sets as it goes (the coarse K from the two radios' clocks, whether both
//! clocks are locked, Null, Peak and Reset pressed) and the state back to it.

use super::{AudioFrame, AudioSink, Ctx, LNA_REF_DB, Plan, Receiver, ReceiverSpec, compensate, deliver, process, send};
use dsp::diversity::{DivState, Diversity, Settings, Source};
use dsp::fastconv::{Channel, Forward, Passband};
use num_complex::Complex32 as C32;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The only windows diversity runs on: the HL2's at r2 = 1 (two radios on one 76.8 MHz clock, their samples dated in
/// its ticks). Receivers asking for it on any other window receive without it.
pub const WINDOW_RATE: f64 = crate::windows::DDC_RATE;
/// The slice's rate, and its front end's blocks (20 ms, with 20 ms responses: 25 Hz bins, as the window's).
pub const SLICE_RATE: f64 = 48_000.0;
pub const SLICE_N: usize = 1_920;
pub const SLICE_L: usize = 960;
/// The slice's passband, either side of its centre (the channel's edge inside the 24 kHz Nyquist).
pub const SLICE_PB: f64 = 23_000.0;
/// A receiver's passband stays this far either side of the slice's centre; past it the slice moves.
pub const SLICE_USE: f64 = 19_000.0;
/// ADC ticks per slice sample.
pub const TICKS_PER_SAMPLE: f64 = hl2::proto::ADC_HZ / SLICE_RATE;
/// The state to the session every this many blocks (5 a second).
const STATE_EVERY: u32 = 10;
/// Second-stage blocks after its input begins whose noise isn't taken (the step into the signal reaches its front end's
/// spectrum in the two blocks after the first, the filter's ringing in the first).
const WARM_BLOCKS: u32 = 3;
/// B's blocks waiting at most (2 s): more and the oldest go.
const B_QUEUE: usize = 100;

/// Where the slice goes for a receiver spanning `lo`..`hi` (absolute Hz): where it was (`prev`) while the span stays
/// within `SLICE_USE` of it, else the span's centre to the kHz. Both radios' slices come from this, set by the
/// session, so they're always on the same frequency.
pub fn slice_for(lo: f64, hi: f64, prev: Option<f64>) -> f64 {
    if let Some(p) = prev
        && lo >= p - SLICE_USE
        && hi <= p + SLICE_USE
    {
        return p;
    }
    ((lo + hi) / 2.0 / 1000.0).round() * 1000.0
}

/// A block of B's slice: B's tick of its first sample, the slice's frequency, B's channel's generation (a new one
/// after anything that moves its phase), the samples.
#[derive(Clone, Debug)]
pub struct BBlock {
    pub tick: u64,
    pub slice_hz: f64,
    pub generation: u64,
    pub iq: Vec<C32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DivAction {
    Null,
    Peak,
    Reset,
}

/// One diversity receiver's link: B's engine, A's engine and the session.
pub struct DivLink {
    b: Mutex<VecDeque<BBlock>>,
    /// tick_B − tick_A from the two radios' clocks (taken by A's engine when it's next set).
    pub coarse_k: Mutex<Option<f64>>,
    /// Both radios' clocks are locked to what they should be (the session's reading of their supervisors).
    pub clock_ok: AtomicBool,
    actions: Mutex<Vec<DivAction>>,
    state: Mutex<Option<DivState>>,
    log: Mutex<Vec<String>>,
}

impl std::fmt::Debug for DivLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DivLink")
    }
}

impl DivLink {
    pub fn new() -> Arc<DivLink> {
        Arc::new(DivLink {
            b: Mutex::new(VecDeque::new()),
            coarse_k: Mutex::new(None),
            clock_ok: AtomicBool::new(false),
            actions: Mutex::new(Vec::new()),
            state: Mutex::new(None),
            log: Mutex::new(Vec::new()),
        })
    }

    /// From B's tap (B's engine thread).
    pub fn push_b(&self, b: BBlock) {
        let mut q = self.b.lock();
        if q.len() >= B_QUEUE {
            q.pop_front();
        }
        q.push_back(b);
    }

    pub(crate) fn take_b(&self) -> Vec<BBlock> {
        self.b.lock().drain(..).collect()
    }

    /// Null, Peak or Reset pressed (taken at A's next block).
    pub fn act(&self, a: DivAction) {
        self.actions.lock().push(a);
    }

    fn take_actions(&self) -> Vec<DivAction> {
        std::mem::take(&mut *self.actions.lock())
    }

    fn publish(&self, s: DivState, log: Vec<String>) {
        *self.state.lock() = Some(s);
        let mut l = self.log.lock();
        l.extend(log);
        let over = l.len().saturating_sub(50);
        l.drain(..over);
    }

    /// The latest state since the last taken (None: none since), and the log's new lines.
    pub fn take_state(&self) -> Option<(DivState, Vec<String>)> {
        let s = self.state.lock().take()?;
        Some((s, std::mem::take(&mut *self.log.lock())))
    }
}

/// A receiver's diversity: the link, its slice's frequency (the session's, from `slice_for`), what the page set, and
/// the band Null and Peak work over (Hz from the receiver's frequency; None: its passband).
#[derive(Clone, Debug)]
pub struct DivSpec {
    pub link: Arc<DivLink>,
    pub slice_hz: f64,
    pub settings: Settings,
    pub target: Option<(f64, f64)>,
}

impl PartialEq for DivSpec {
    fn eq(&self, o: &DivSpec) -> bool {
        Arc::ptr_eq(&self.link, &o.link)
            && self.slice_hz == o.slice_hz
            && self.settings == o.settings
            && self.target == o.target
    }
}

/// A diversity receiver's own state in the engine.
pub(crate) struct DivRx {
    link: Arc<DivLink>,
    /// A's slice, from the window, and its offset from the window's centre as made.
    pub(super) slice: Option<Channel>,
    slice_off: f64,
    lna_comp: f32,
    a: Vec<C32>,
    dsp: Diversity,
    settings: Option<Settings>,
    band: (f64, f64),
    target: Option<(f64, f64)>,
    b_gen: Option<u64>,
    /// The second stage's front ends: what's heard (or A, for stereo), and B for stereo's right ear.
    fwd: Forward,
    fwd_b: Forward,
    /// Stereo's right ear: a receiver of its own (as this one, without NR, the adaptive filter or the CW decoder).
    shadow: Option<(ReceiverSpec, Box<Receiver>)>,
    stereo: bool,
    blocks: u32,
    /// Second-stage blocks since its input began (after the silence of the filters and the combiner filling): the
    /// first ones hold the step into the signal, whose splatter isn't the noise floor (the noise estimate starts
    /// after them).
    warm: u32,
    /// The inputs written as they come, to be played through the DSP again (HL2TRX_DIV_RECORD names the file).
    rec: Option<Recorder>,
}

/// The diversity DSP's inputs in a file, in the order they came, for playing through it again: records of a kind
/// byte, then little-endian fields: `A` tick u64, n u32, n I/Q f32 pairs (A's slice); `B` the same (B's block);
/// `K` coarse K f64; `P` passband lo, hi f64 (Hz from the slice's centre). Stops at 64 MB.
pub struct Recorder {
    out: std::io::BufWriter<std::fs::File>,
    left: usize,
}

impl Recorder {
    fn from_env() -> Option<Recorder> {
        let path = std::env::var_os("HL2TRX_DIV_RECORD")?;
        let f = std::fs::File::create(&path).ok()?;
        tracing::info!("diversity: recording its inputs to {}", std::path::Path::new(&path).display());
        Some(Recorder { out: std::io::BufWriter::new(f), left: 64 << 20 })
    }

    fn put(&mut self, kind: u8, head: &[u8], iq: &[C32]) -> bool {
        use std::io::Write;
        let n = 1 + head.len() + iq.len() * 8;
        if n > self.left {
            let _ = self.out.flush();
            return false;
        }
        self.left -= n;
        let mut v = Vec::with_capacity(n);
        v.push(kind);
        v.extend_from_slice(head);
        for c in iq {
            v.extend_from_slice(&c.re.to_le_bytes());
            v.extend_from_slice(&c.im.to_le_bytes());
        }
        self.out.write_all(&v).is_ok()
    }

    fn samples(&mut self, kind: u8, tick: u64, iq: &[C32]) -> bool {
        let mut h = tick.to_le_bytes().to_vec();
        h.extend_from_slice(&(iq.len() as u32).to_le_bytes());
        self.put(kind, &h, iq)
    }

    fn pair(&mut self, kind: u8, a: f64, b: f64) -> bool {
        let mut h = a.to_le_bytes().to_vec();
        h.extend_from_slice(&b.to_le_bytes());
        self.put(kind, &h, &[])
    }
}

impl DivRx {
    fn new(link: Arc<DivLink>) -> DivRx {
        DivRx {
            link,
            slice: None,
            slice_off: f64::NAN,
            lna_comp: f32::NAN,
            a: Vec::new(),
            dsp: Diversity::new(SLICE_RATE, TICKS_PER_SAMPLE),
            settings: None,
            band: (f64::NAN, f64::NAN),
            target: None,
            b_gen: None,
            fwd: Forward::new(SLICE_RATE, SLICE_N, SLICE_L),
            fwd_b: Forward::new(SLICE_RATE, SLICE_N, SLICE_L),
            shadow: None,
            stereo: false,
            blocks: 0,
            warm: 0,
            rec: Recorder::from_env(),
        }
    }
}

/// The right ear's receiver for stereo: the receiver's own settings without what only one ear should do.
fn shadow_spec(s: &ReceiverSpec) -> ReceiverSpec {
    ReceiverSpec {
        nr: None,
        adaptive: None,
        cw_decode: false,
        binaural: false,
        diversity: None,
        squelch: None,
        ..s.clone()
    }
}

/// The two ears into one frame: A's left, B's right (each mono; the same length).
pub(crate) fn stereo(mut a: AudioFrame, b: &AudioFrame) -> AudioFrame {
    let n = a.samples.len().min(b.samples.len());
    let mut v = Vec::with_capacity(2 * n);
    for i in 0..n {
        v.push(a.samples[i]);
        v.push(b.samples[i]);
    }
    a.samples = v;
    a.channels = 2;
    a.binaural = false;
    a.discontinuity |= b.discontinuity;
    a
}

/// One block of A's window for a diversity receiver.
pub(crate) fn block(r: &mut Receiver, f: &Forward, center: f64, tick: u64, ctx: &Ctx) {
    let Some(ds) = r.spec.diversity.clone() else { return };
    if r.div.as_ref().is_none_or(|d| !Arc::ptr_eq(&d.link, &ds.link)) {
        r.div = Some(Box::new(DivRx::new(ds.link.clone())));
        r.channel = None;
        r.discontinuity = true;
    }
    let mut boxed = r.div.take().unwrap();
    let dv = &mut *boxed;
    // A's slice: a new channel, or one moved (the window, or the slice), moves the phase between A and B.
    let soff = ds.slice_hz - center;
    debug_assert!(f.fs == WINDOW_RATE, "diversity on a {} Hz window", f.fs);
    let dec = ((f.fs / SLICE_RATE).round() as usize).max(1);
    match dv.slice.as_mut() {
        Some(_) if (soff - dv.slice_off).abs() < 1e-9 => {}
        Some(c) => {
            c.set_offset(soff);
            dv.slice_off = soff;
            dv.dsp.retuned();
        }
        None => {
            dv.slice = Some(Channel::new(f, dec, soff, Passband { low: -SLICE_PB, high: SLICE_PB }));
            dv.slice_off = soff;
            dv.dsp.retuned();
            dv.warm = 0;
        }
    }
    dv.slice.as_mut().unwrap().process(f, &mut dv.a);
    compensate(&mut dv.lna_comp, &mut dv.a, 10f32.powf((LNA_REF_DB - ctx.lna) / 20.0));
    // B's blocks: those of another slice are from before a retune (one side moved first); a new generation of B's
    // channel moved its phase.
    for b in ds.link.take_b() {
        if (b.slice_hz - ds.slice_hz).abs() > 1e-6 {
            continue;
        }
        if dv.b_gen != Some(b.generation) {
            if dv.b_gen.is_some() {
                dv.dsp.retuned();
            }
            dv.b_gen = Some(b.generation);
        }
        if let Some(r) = dv.rec.as_mut()
            && !r.samples(b'B', b.tick, &b.iq)
        {
            dv.rec = None;
        }
        dv.dsp.push_b(b.tick, &b.iq);
    }
    // What the page set, the passband (from the slice's centre), the band to work over.
    if dv.settings.as_ref() != Some(&ds.settings) {
        dv.dsp.set(&ds.settings);
        dv.settings = Some(ds.settings.clone());
    }
    let choff = r.spec.freq_hz + r.spec.mode.channel_offset(r.spec.cw_pitch_hz) - ds.slice_hz;
    let (plo, phi) = r.spec.passband();
    let band = (choff + plo, choff + phi);
    if let Some(r) = dv.rec.as_mut()
        && band != dv.band
        && !r.pair(b'P', band.0, band.1)
    {
        dv.rec = None;
    }
    if band != dv.band {
        dv.dsp.set_band(band.0, band.1);
        dv.band = band;
    }
    let target = ds.target.map(|(l, h)| (l + r.spec.freq_hz - ds.slice_hz, h + r.spec.freq_hz - ds.slice_hz));
    if target != dv.target {
        dv.dsp.set_target(target);
        dv.target = target;
    }
    // (the link's clock_ok: each radio locked to the clock as wired, as its own supervisor says: shown one)
    let clocks = ds.link.clock_ok.load(Ordering::Relaxed);
    dv.dsp.set_clock_ok(clocks);
    dv.dsp.set_clocks_verified(clocks);
    if let Some(k) = ds.link.coarse_k.lock().take() {
        if let Some(r) = dv.rec.as_mut()
            && !r.pair(b'K', k, 0.0)
        {
            dv.rec = None;
        }
        dv.dsp.set_coarse(k);
    }
    for a in ds.link.take_actions() {
        match a {
            DivAction::Null => dv.dsp.null_now(),
            DivAction::Peak => dv.dsp.peak_now(),
            DivAction::Reset => dv.dsp.reset_weight(),
        }
    }
    if let Some(r) = dv.rec.as_mut()
        && !r.samples(b'A', tick, &dv.a)
    {
        dv.rec = None;
    }
    let out = dv.dsp.process_a(tick, &dv.a, ctx.mute);
    dv.blocks = dv.blocks.wrapping_add(1);
    if dv.blocks.is_multiple_of(STATE_EVERY) {
        let mut st = dv.dsp.state();
        // (the DSP's levels are its input's power, referred to the antenna as at LNA_REF_DB: to dBm as the S-meter's)
        let to_dbm = (ctx.level_db - LNA_REF_DB) as f64;
        for l in [&mut st.level_a_db, &mut st.level_b_db, &mut st.level_out_db] {
            *l += to_dbm;
        }
        let sp = &mut st.spectrum;
        for v in sp.a_db.iter_mut().chain(sp.b_db.iter_mut()).chain(sp.out_db.iter_mut()) {
            *v += to_dbm as f32;
        }
        ds.link.publish(st, dv.dsp.take_log());
    }
    // The second stage: the slice's front end, then the receiver's chain (its channel at the receiver's rate). Its
    // first output sample is the block's first new one less the filter's delay, as the window's are.
    let tick2 = out.tick.saturating_sub(((SLICE_N - SLICE_L) / 2) as u64 * TICKS_PER_SAMPLE as u64);
    let d2 = ((SLICE_RATE as u32 / r.spec.rate.max(1)) as usize).max(1);
    let stereo_on = ds.settings.source == Source::Stereo && !r.spec.mode.stereo();
    if stereo_on != dv.stereo {
        dv.stereo = stereo_on;
        r.discontinuity = true;
    }
    let silent = out.y.iter().chain(&out.b).all(|z| z.norm_sqr() == 0.0);
    dv.warm = if silent { 0 } else { dv.warm.saturating_add(1) };
    let warming = dv.warm <= WARM_BLOCKS;
    let mut fa = None;
    dv.fwd.push(if stereo_on { &out.a } else { &out.y }, |f2| {
        fa = process(r, f2, ds.slice_hz, choff, tick2, Plan { d: d2, resample: false }, ctx, true);
    });
    if warming {
        r.n0 = f32::NAN;
    }
    if stereo_on {
        let sspec = shadow_spec(&r.spec);
        if dv.shadow.as_ref().is_none_or(|(s, _)| *s != sspec) {
            let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
            dv.shadow = Some((sspec.clone(), Box::new(Receiver::new(sspec, sink))));
        }
        let (_, sh) = dv.shadow.as_mut().unwrap();
        let mut fb = None;
        dv.fwd_b.push(&out.b, |f2| {
            fb = process(sh, f2, ds.slice_hz, choff, tick2, Plan { d: d2, resample: false }, ctx, true);
        });
        if warming {
            sh.n0 = f32::NAN;
        }
        r.div = Some(boxed);
        // (no NR on the pair: each ear is its own)
        if let (Some(a), Some(b)) = (fa, fb) {
            deliver(&r.sink, stereo(a, &b));
        }
    } else {
        dv.shadow = None;
        r.div = Some(boxed);
        if let Some(frame) = fa {
            send(r, frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slice stays put while the receiver's span is well inside it, and moves (to the kHz) once it isn't.
    #[test]
    fn the_slice_moves_only_when_it_must() {
        assert_eq!(slice_for(909e3 - 5e3, 909e3 + 5e3, None), 909e3);
        assert_eq!(slice_for(7_074_000.0 + 200.0, 7_074_000.0 + 2_900.0, None), 7_076_000.0);
        let p = Some(909e3);
        assert_eq!(slice_for(915e3 - 5e3, 915e3 + 5e3, p), 909e3, "within reach: kept");
        assert_eq!(slice_for(909e3 - 19e3, 909e3 + 19e3, p), 909e3, "to the edge of its use");
        assert_eq!(slice_for(925e3 - 5e3, 925e3 + 5e3, p), 925e3, "out of reach: moved");
        assert_eq!(slice_for(810e3 - 5e3, 810e3 + 5e3, p), 810e3);
    }

    /// The link: B's blocks in order, the oldest dropped past two seconds; presses taken once; the state taken with
    /// the log since the last, the log capped.
    #[test]
    fn the_link_carries_blocks_presses_and_state() {
        let l = DivLink::new();
        for i in 0..(B_QUEUE as u64 + 5) {
            l.push_b(BBlock { tick: i, slice_hz: 909e3, generation: 1, iq: vec![] });
        }
        let b = l.take_b();
        assert_eq!(b.len(), B_QUEUE);
        assert_eq!(b[0].tick, 5);
        assert!(l.take_b().is_empty());
        l.act(DivAction::Null);
        l.act(DivAction::Reset);
        assert_eq!(l.take_actions(), [DivAction::Null, DivAction::Reset]);
        assert!(l.take_actions().is_empty());
        assert!(l.take_state().is_none());
        l.publish(DivState::default(), vec!["a".into()]);
        l.publish(DivState::default(), (0..60).map(|i| i.to_string()).collect());
        let (_, log) = l.take_state().unwrap();
        assert_eq!(log.len(), 50);
        assert_eq!(log.last().unwrap(), "59");
        assert!(l.take_state().is_none());
    }

    use super::super::{Receivers, Stream};
    use dsp::demod::{AgcSpeed, Mode};

    /// A receiver's spec for these tests: AGC off at 0 dB, nothing else on.
    fn rx(freq_hz: f64, mode: Mode, low_hz: f64, high_hz: f64, rate: u32) -> ReceiverSpec {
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
            rate,
            nr: None,
            raw: false,
            squelch: None,
            squelch_hang_s: 0.5,
            nb: None,
            notches: vec![],
            anf: false,
            apf: None,
            sam_sideband: 0,
            binaural: false,
            ctcss_hz: 0.0,
            cw_decode: false,
            adaptive: None,
            diversity: None,
        }
    }

    const CENTER: f64 = 900e3;
    const FS: f64 = WINDOW_RATE;

    /// A tone (absolute Hz, amplitude) over a noise floor, `blocks` window blocks of it, noise from `seed`.
    fn input(tone: f64, amp: f32, noise: f32, blocks: usize, seed: u64) -> Vec<C32> {
        let mut seed = seed;
        let mut u = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        (0..15_360 * blocks)
            .map(|i| {
                let t = i as f64 / FS;
                C32::from_polar(amp, (std::f64::consts::TAU * ((tone - CENTER) * t).fract()) as f32)
                    + C32::new(u(), u()) * noise
            })
            .collect()
    }

    /// The window's blocks through `rxs` (each dated as the window's are: 20 ms of ticks apart).
    fn feed(rxs: &mut Receivers, x: &[C32]) {
        let mut fwd = Forward::new(FS, 30_720, 15_360);
        fwd.push(x, |f| rxs.block(0, Stream::Raw(&[]), CENTER, f, 1_000_000 + f.block * 1_536_000));
    }

    /// B's tap: its slice whole, every block of it, at the slice's rate, dated as the window's blocks, referred to
    /// the antenna (the LNA's gain taken back out), its tone where it is; a restarted window a new generation.
    #[test]
    fn the_tap_sends_its_slice_to_the_link() {
        let slice = 909e3;
        let link = DivLink::new();
        let mut rxs = Receivers::default();
        rxs.lna_db = 10.0;
        let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        *sink.iq_tap.lock() = Some(link.clone());
        let mut tap = rx(slice, Mode::Iq, -SLICE_PB, SLICE_PB, 48_000);
        tap.raw = false;
        rxs.set(1, tap, sink.clone());
        rxs.set_window(1, Some(0));
        // 1 kHz up, at the LNA's 10 dB: 0.01 at the antenna's reference (LNA_REF_DB) is 0.01·10^((10−20)/20).
        let x = input(slice + 1000.0, 0.01 * 10f32.powf(-0.5), 0.0, 20, 1);
        feed(&mut rxs, &x);
        assert!(sink.frames.lock().is_empty(), "no audio from a tap");
        let b = link.take_b();
        assert!(b.len() >= 18, "{} blocks", b.len());
        for (i, w) in b.windows(2).enumerate() {
            assert_eq!(w[1].tick - w[0].tick, 960 * 1600, "block {i}");
            assert_eq!(w[0].iq.len(), SLICE_L);
            assert_eq!((w[0].slice_hz, w[0].generation), (slice, b[0].generation));
        }
        let last = &b[b.len() - 1].iq;
        let amp = last.iter().map(|z| z.norm()).sum::<f32>() / last.len() as f32;
        assert!((20.0 * (amp / 0.01).log10()).abs() < 0.2, "referred to the antenna: {amp}");
        let turn: f32 = last.windows(2).map(|w| (w[1] * w[0].conj()).arg()).sum::<f32>() / (last.len() - 1) as f32;
        let hz = turn as f64 / std::f64::consts::TAU * SLICE_RATE;
        assert!((hz - 1000.0).abs() < 0.5, "{hz}");
        rxs.restart_window(0);
        feed(&mut rxs, &x[..15_360 * 4]);
        let again = link.take_b();
        assert!(again.iter().all(|k| k.generation == b[0].generation + 1), "a new channel: a new generation");
    }

    /// Diversity with A alone heard is the receiver as it is without: the same audio level, signal and SNR through
    /// the second stage as through the window's own channel (here AM and USB, at 12 and 48 kHz).
    #[test]
    fn a_alone_is_the_receiver_without_diversity() {
        for (mode, lo, hi, rate, tone) in
            [(Mode::Usb, 200.0, 2900.0, 12_000, 909e3 + 1000.0), (Mode::Am, -4500.0, 4500.0, 48_000, 909e3)]
        {
            let x = input(tone, 0.01, 4e-4, 60, 7);
            let run = |div: Option<DivSpec>| {
                let mut rxs = Receivers::default();
                rxs.lna_db = 20.0;
                rxs.level_db = super::super::LEVEL_DBM_REF;
                let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
                let mut s = rx(909e3, mode, lo, hi, rate);
                s.diversity = div;
                rxs.set(1, s, sink.clone());
                rxs.set_window(1, Some(0));
                feed(&mut rxs, &x);
                let q: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
                let tail: Vec<f32> = q[q.len() - 20..].iter().flat_map(|f| f.samples.iter().copied()).collect();
                let p = tail.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / tail.len() as f64;
                let last = q.last().unwrap();
                (10.0 * p.log10(), last.signal_db, last.snr_db, q.len(), last.rate)
            };
            let plain = run(None);
            let settings = Settings { source: Source::A, ..Default::default() };
            let div = run(Some(DivSpec { link: DivLink::new(), slice_hz: 909e3, settings, target: None }));
            assert_eq!(div.4, plain.4, "{mode:?}: the same rate");
            assert!(div.3 + 3 >= plain.3, "{mode:?}: a frame a block ({} vs {})", div.3, plain.3);
            assert!((div.0 - plain.0).abs() < 0.3, "{mode:?}: audio {:.2} vs {:.2} dB", div.0, plain.0);
            assert!((div.1 - plain.1).abs() < 0.3, "{mode:?}: signal {:.2} vs {:.2} dBm", div.1, plain.1);
            assert!((div.2 - plain.2).abs() < 1.0, "{mode:?}: SNR {:.2} vs {:.2} dB", div.2, plain.2);
        }
    }

    /// Two radios on one clock, through their engines' receivers and the link as they run: A's window centred at
    /// 900 kHz, B's at 905 kHz; B's ticks `K` on from A's; a signal both hear (band-limited noise round 909 kHz, as a
    /// station's sidebands), B `D` samples later at gain `h` (its own phase), and each radio's own noise. Returns A's
    /// diversity receiver's frames and the last state.
    struct TwoRadios {
        h: C32,
        own_noise: f32,
        seconds: f64,
        amp: f32,
    }

    const K: u64 = 98_765_432_100;
    const D: usize = 2;

    impl TwoRadios {
        fn run(&self, spec: ReceiverSpec, settings: Settings) -> (Vec<AudioFrame>, DivState) {
            let link = DivLink::new();
            *link.coarse_k.lock() = Some(K as f64 + 38_400.0); // (0.5 ms off, as the clocks place it)
            link.clock_ok.store(true, Ordering::Relaxed);
            let (center_b, slice) = (905e3, 909e3);
            let mut a = Receivers::default();
            let mut b = Receivers::default();
            for r in [&mut a, &mut b] {
                r.lna_db = 20.0;
                r.level_db = super::super::LEVEL_DBM_REF;
            }
            let sink_a = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
            let mut s = spec;
            s.diversity = Some(DivSpec { link: link.clone(), slice_hz: slice, settings, target: None });
            a.set(1, s, sink_a.clone());
            a.set_window(1, Some(0));
            let sink_b = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
            *sink_b.iq_tap.lock() = Some(link.clone());
            b.set(7, rx(slice, Mode::Iq, -SLICE_PB, SLICE_PB, 48_000), sink_b);
            b.set_window(7, Some(0));
            let (mut fa, mut fb) = (Forward::new(FS, 30_720, 15_360), Forward::new(FS, 30_720, 15_360));
            // (the shared signal: white noise through four one-pole 3 kHz low-passes, then up to 909 kHz: a station's
            // sidebands, nothing of it left in the slice's floor)
            let mut seed = 11u64;
            let mut u = move || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
            };
            let pole = (-std::f64::consts::TAU * 3000.0 / FS).exp() as f32;
            let mut lps = [C32::new(0.0, 0.0); 4];
            let (mut lp, mut hist) =
                (C32::new(0.0, 0.0), std::collections::VecDeque::from(vec![C32::new(0.0, 0.0); D]));
            let blocks = (self.seconds * FS / 15_360.0) as usize;
            let mut n = 0u64;
            let (mut xa, mut xb) = (vec![C32::new(0.0, 0.0); 15_360], vec![C32::new(0.0, 0.0); 15_360]);
            let mut state = None;
            for _ in 0..blocks {
                for i in 0..15_360 {
                    let mut x = C32::new(u(), u()) * self.amp;
                    for p in lps.iter_mut() {
                        *p = *p * pole + x * (1.0 - pole);
                        x = *p;
                    }
                    lp = x;
                    let t = n as f64 / FS;
                    let sh = lp * C32::from_polar(1.0, (std::f64::consts::TAU * (slice * t).fract()) as f32);
                    hist.push_back(sh);
                    let late = hist.pop_front().unwrap();
                    let at = |c: f64| C32::from_polar(1.0, (-std::f64::consts::TAU * (c * t).fract()) as f32);
                    xa[i] = sh * at(CENTER) + C32::new(u(), u()) * self.own_noise;
                    xb[i] = late * self.h * at(center_b) + C32::new(u(), u()) * self.own_noise;
                    n += 1;
                }
                fb.push(&xb, |f| b.block(0, Stream::Raw(&[]), center_b, f, K + 1_000_000 + f.block * 1_536_000));
                fa.push(&xa, |f| a.block(0, Stream::Raw(&[]), CENTER, f, 1_000_000 + f.block * 1_536_000));
                if let Some((s, _)) = link.take_state() {
                    state = Some(s);
                }
            }
            let frames: Vec<AudioFrame> = sink_a.frames.lock().drain(..).collect();
            (frames, state.expect("a state"))
        }
    }

    /// The power of the last second of frames' samples (channel `ch` of `chs`), dB.
    fn last_second(frames: &[AudioFrame], ch: usize, chs: usize) -> f64 {
        let v: Vec<f32> = frames[frames.len() - 50..]
            .iter()
            .flat_map(|f| f.samples.iter().copied().skip(ch).step_by(chs).collect::<Vec<_>>())
            .collect();
        10.0 * (v.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / v.len() as f64).log10()
    }

    /// The whole path, two radios on one clock: B's slice through its tap and the link, lined up by ticks (B's window
    /// elsewhere, its ticks a long way on, the signal 2 samples later at B), the lock found, and Peak: about 3 dB of
    /// SNR over either alone when both hear the station equally through their own noise.
    #[test]
    fn two_radios_peak_gains_three_db() {
        let rig = TwoRadios { h: C32::from_polar(1.0, 0.9), own_noise: 4e-4, seconds: 14.0, amp: 0.06 };
        let (frames, s) = rig.run(rx(909e3, Mode::Am, -4500.0, 4500.0, 12_000), Settings::default());
        assert_eq!(s.lock, dsp::diversity::LockState::Locked, "{s:?}");
        assert_eq!(s.align, dsp::diversity::AlignState::Aligned);
        assert!(s.combining);
        let k_true = K as f64 + (D * 100) as f64;
        assert!((s.k_ticks - k_true).abs() < 20.0, "K {} vs {k_true}", s.k_ticks);
        let gain = s.snr_out_db - s.snr_a_db.max(s.snr_b_db);
        assert!(
            (2.0..3.6).contains(&gain),
            "Peak's gain {gain:.2} dB (A {:.1}, B {:.1}, out {:.1})",
            s.snr_a_db,
            s.snr_b_db,
            s.snr_out_db
        );
        assert!((s.snr_a_db - s.snr_b_db).abs() < 1.5);
        assert!(frames.iter().rev().take(50).all(|f| f.rate == 12_000 && f.channels == 1));
    }

    /// Null through the whole path: what both radios hear (B at its own gain and phase) cut far below A, to near
    /// their own noise.
    #[test]
    fn two_radios_null_what_both_hear() {
        let rig = TwoRadios { h: C32::from_polar(0.7, -2.1), own_noise: 4e-5, seconds: 14.0, amp: 0.06 };
        let settings = Settings { auto: dsp::diversity::Auto::Null, ..Default::default() };
        let (_, s) = rig.run(rx(909e3, Mode::Am, -4500.0, 4500.0, 12_000), settings);
        assert_eq!(s.lock, dsp::diversity::LockState::Locked);
        let depth = s.level_out_db - s.level_a_db;
        assert!(depth < -35.0, "null {depth:.1} dB (coherence {:.5})", s.coherence);
        // (the weight: B's gain and phase undone, 1/h with the sign turned; its phase has the carrier's turn over the
        // D samples B hears it later too: lining up by K takes the envelope's delay out, not the carrier's phase)
        let w = s.weight;
        let path = -std::f64::consts::TAU * 909e3 * D as f64 / FS;
        let want = -1.0 / num_complex::Complex64::from_polar(0.7, -2.1 + path);
        assert!((w - want).norm() / want.norm() < 0.1, "weight {w} vs {want}");
    }

    /// Stereo through the whole path: A in the left ear, B (6 dB weaker) in the right, each demodulated on its own.
    #[test]
    fn two_radios_stereo_a_left_b_right() {
        let rig = TwoRadios { h: C32::from_polar(0.5, 0.4), own_noise: 4e-5, seconds: 12.0, amp: 0.06 };
        let settings = Settings { source: Source::Stereo, ..Default::default() };
        let (frames, s) = rig.run(rx(909e3, Mode::Usb, 200.0, 2900.0, 12_000), settings);
        assert!(s.combining || s.lock == dsp::diversity::LockState::Locked);
        assert!(frames.iter().rev().take(50).all(|f| f.channels == 2));
        let (l, r) = (last_second(&frames, 0, 2), last_second(&frames, 1, 2));
        assert!((r - l - -6.02).abs() < 1.0, "left {l:.2} right {r:.2} dB");
    }

    /// Stereo: A's samples left, B's right.
    #[test]
    fn stereo_puts_a_left_and_b_right() {
        let f = |v: Vec<f32>| AudioFrame {
            binaural: true,
            cw_text: String::new(),
            cw_wpm: f32::NAN,
            tick: 0,
            utc_ns: None,
            rate: 12_000,
            channels: 1,
            samples: v,
            discontinuity: false,
            signal_db: 0.0,
            nr_load: f32::NAN,
            snr_db: f32::NAN,
            carrier_hz: f32::NAN,
            carrier_db: f32::NAN,
            open: true,
            adaptive: None,
        };
        let mut b = f(vec![4.0, 5.0, 6.0]);
        b.discontinuity = true;
        let s = stereo(f(vec![1.0, 2.0, 3.0]), &b);
        assert_eq!(s.samples, [1.0, 4.0, 2.0, 5.0, 3.0, 6.0]);
        assert_eq!((s.channels, s.binaural, s.discontinuity), (2, false, true));
    }
}
