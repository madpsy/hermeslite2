//! Diversity reception with two HL2s on one clock: radio B's listening slice lined up with radio A's and combined with
//! it, per frequency bin.
//!
//! # The model
//!
//! Both radios' ADCs run from one clock (one HL2's CL2 into the other's CL1, or one reference into both), so their
//! sample rates are exactly equal and nothing drifts between them. What's left:
//!
//! - **Time.** Each sample carries its own radio's ADC tick (76.8 MHz). B's tick counter differs from A's by a constant
//!   K (plus a constant fraction of a tick between the two ADCs' sampling instants): `tick_B = tick_A + K`. K is found
//!   once (coarse from the two radios' tick → UTC maps, then by correlation, then by the cross-spectrum's delay slope)
//!   and then only checked: on one clock it never moves. A change means the radios aren't on one clock (or a counter
//!   started again), and K is found afresh.
//! - **Phase.** Each radio's mixers start at their own phase: the phase between A and B is unknown but constant for a
//!   tuning. The weights take it up.
//! - **Lock.** On one clock the phase between A and B at a signal both hear holds still. It turning (by any rate) means
//!   they aren't on one clock: combining waits until it holds.
//! - **Combining** (per bin): Y(k) = g·X(k) + W(k)·Z(k), X the reference radio (A, or B′) and Z the other. Null:
//!   W = −S_XZ/S_ZZ (Wiener), each bin its own as far as it holds a signal both share (its coherence), the target
//!   band's one weight for the rest. Peak: the maximum-SNR combination (the largest generalised eigenvector of the
//!   noise and signal covariances), each bin its own as far as it holds a signal (r / (1 + r)). Manual: one weight.
//!   Run as an overlap-save filter whose taps are kept short (no time aliasing), the reference delayed alike; the
//!   weights glide (no clicks). Select: whichever radio has the better SNR in the passband, switched with a
//!   crossfade and rules against flapping.
//!
//! The listening slice is complex baseband at `fs` (48 kS/s): 1600 ticks a sample.

mod acquire;
mod analyser;
mod fdc;
mod interp;
mod lock;
mod ring;
mod select;
mod weights;

#[cfg(test)]
mod original;
#[cfg(test)]
mod rig;
#[cfg(test)]
mod tests;

use acquire::{Acquirer, Reach};
use analyser::Analyser;
use fdc::{Emitted, Fdc, Path};
use interp::{HALF, Interp, TAPS};
use lock::LockWatch;
use num_complex::{Complex32 as C32, Complex64 as C64};
use ring::{Pushed, Ring};
use select::{Rules, Selector};
use std::collections::VecDeque;
use std::f64::consts::TAU;
use weights::{View, floors, max_snr_of, noise_cov, null_of, weights_for};

/// A sample's flags on its way through: B′ missing, A transmitting, the start's padding, what is heard forced to A
/// (its filter reached over one of those); the epoch (a new K, a retune) above.
const MISSING: u32 = 1;
const MUTED: u32 = 2;
const PAD: u32 = 4;
const YA: u32 = 8;
/// Either radio's RF gain changed about here (when the engine set it, and for as long as the radio may take to
/// apply it): the phase between A and B may step, so the clock check leaves these frames out.
const STEP: u32 = 16;
/// How long after the engine sets a gain the step may show in the samples (the command's way to the radio, and the
/// samples already on their way back), s.
const STEP_SPAN_S: f64 = 0.2;
const BAD_AB: u32 = MISSING | MUTED | PAD;
const BAD_Y: u32 = BAD_AB | YA;
const EPOCH_SHIFT: u32 = 8;
const EPOCH_MASK: u32 = (1 << 24) - 1;

/// The analyser's frame (4096 points: 11.7 Hz bins at 48 kS/s).
const AN_N: usize = 4096;
/// Holding: B measured this far (samples) from K, again and again, is found afresh.
const MOVED: f64 = 2.0;

fn db(p: f64) -> f64 {
    10.0 * (p + 1e-30).log10()
}

/// What is heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// A alone.
    A,
    /// B alone (lined up).
    B,
    /// A and B combined (Null, Peak or the manual weight).
    #[default]
    Diversity,
    /// A in the left ear, B in the right.
    Stereo,
    /// Whichever of A and B has the better SNR in the passband (`Settings::select_*` against flapping).
    Select,
}

/// The weight kept adjusted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Auto {
    /// Set once (Null or Peak pressed), or by hand.
    #[default]
    Off,
    Null,
    Peak,
}

/// The radio the other is weighed against: what is heard when not combining (once lined up), and whose own signal a
/// null keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ref {
    #[default]
    A,
    B,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LockState {
    /// Not enough measured yet.
    #[default]
    Checking,
    /// The phase between A and B holds still: one clock.
    Locked,
    /// The phase turns: not one clock (`DivState::turn_hz` says how fast).
    NotLocked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlignState {
    /// No B yet, or no coarse offset yet.
    #[default]
    Waiting,
    /// Searching for K.
    Acquiring,
    /// K found and holding.
    Aligned,
}

/// The target band's figures for the weight circle, from which the page works out what any one weight w lets through
/// (`Pad::level`): aa = E|X|², bb = E|Z|², ab = E[X·conj(Z)], X the reference radio and Z the other (A and B′ with A
/// the reference).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pad {
    pub aa: f64,
    pub bb: f64,
    pub ab: C64,
    /// The band's noise floor (the same units), for the shading's bottom.
    pub floor: f64,
}

impl Pad {
    /// The power a weight w would let through (the band's, one weight for all of it).
    pub fn level(&self, w: C64) -> f64 {
        // E|A + wB|² = aa + |w|² bb + 2 Re(w·E[conj(A)·B]) = aa + |w|² bb + 2 Re(conj(w)·ab)
        self.aa + w.norm_sqr() * self.bb + 2.0 * (w.conj() * self.ab).re
    }

    /// What is heard with the weight w: `level` scaled as the output is (by the other's weighted power against the
    /// reference's, |w|² bb / aa, when that is over 1).
    pub fn heard(&self, w: C64) -> f64 {
        let louder = if self.aa > 0.0 { w.norm_sqr() * self.bb / self.aa } else { w.norm_sqr() };
        self.level(w) / louder.max(1.0)
    }
}

/// The slice's spectra for the display: A, B′ and what is heard, each bin's power in dB (the slice's units, per
/// analyser bin of fs/4096), at `hz` from the centre across ±0.45 fs.
#[derive(Clone, Debug, Default)]
pub struct Spectrum {
    pub hz: Vec<f64>,
    pub a_db: Vec<f32>,
    pub b_db: Vec<f32>,
    pub out_db: Vec<f32>,
}

/// Everything the page shows, as of now.
#[derive(Clone, Debug, Default)]
pub struct DivState {
    pub lock: LockState,
    /// The phase of B against A at their shared signals: how fast it turns (Hz) and its scatter (degrees, rms).
    pub turn_hz: f64,
    pub scatter_deg: f64,
    pub align: AlignState,
    /// tick_B − tick_A in use (ticks, with its fraction), and the last measurement's residual and standard error (µs).
    pub k_ticks: f64,
    pub residual_us: f64,
    pub sd_us: f64,
    /// Passband powers of A, B′ and what is heard, in dB (the slice's units: a full-scale tone is 0 dB).
    pub level_a_db: f64,
    pub level_b_db: f64,
    pub level_out_db: f64,
    /// How alike A and B′ are in the passband (|S_AB|² / S_AA S_BB, 0..1).
    pub coherence: f64,
    /// SNRs (dB) in the passband against the slice's noise floor.
    pub snr_a_db: f64,
    pub snr_b_db: f64,
    pub snr_out_db: f64,
    /// The one weight in use (the other radio against the reference), and where Null and Peak would put it now over
    /// the target band (None: can't tell yet).
    pub weight: C64,
    pub null_point: Option<C64>,
    pub peak_point: Option<C64>,
    /// Null's point over the last ten seconds (oldest first).
    pub trail: Vec<C64>,
    pub pad: Pad,
    /// Across the passband: (Hz from the slice's centre, what is heard against A (dB), coherence 0..1).
    pub profile: Vec<(f64, f64, f64)>,
    /// A weight set once (not kept adjusted) was worked out before a retune or a move: press Null or Peak again.
    pub stale: bool,
    /// Combining runs now (lined up, locked, not frozen): otherwise A alone is heard in place of A + B.
    pub combining: bool,
    /// Blocks heard as A alone because B's samples weren't there in time; gaps in B's stream.
    pub b_late: u64,
    pub b_gaps: u64,
    /// Things that happened, newest last: the lines not yet taken (`take_log`).
    pub log: Vec<String>,
    /// The reference radio, and the band (Hz from the slice's centre) the weights are worked out over.
    pub reference: Ref,
    pub target: (f64, f64),
    /// The slice's spectra for the display.
    pub spectrum: Spectrum,
    /// Select: B is heard (else A), the switches so far, and how long ago the last was (s).
    pub selected_b: bool,
    pub switches: u64,
    pub last_switch_s: Option<f64>,
}

/// One block out: the same number of samples as went in, `delay` samples later. `a` and `b` are A and B′ lined up
/// (B′ zero where it was missing), delayed alike: for the stereo source and the meters.
#[derive(Clone, Debug, Default)]
pub struct Out {
    /// A's tick of `y[0]`.
    pub tick: u64,
    pub y: Vec<C32>,
    pub a: Vec<C32>,
    pub b: Vec<C32>,
}

/// The settings the page sends.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub source: Source,
    pub auto: Auto,
    /// The weight set by hand (the other radio against the reference), applied when it changes while `auto` is Off;
    /// Null, Peak or Reset pressed after it replace it.
    pub manual: Option<C64>,
    /// The spectra's averaging (s).
    pub averaging_s: f64,
    pub reference: Ref,
    /// The band (Hz from the slice's centre) Null and Peak work over; None: the passband.
    pub target: Option<(f64, f64)>,
    /// The weights frozen as they are (the automatic one paused, its mode kept).
    pub hold: bool,
    /// Select: the other radio must lead by this much (dB, 0.5..10), for this long without a break (s, 0.1..5), and
    /// not within this long of the last switch (s, 0..10).
    pub select_margin_db: f64,
    pub select_hold_s: f64,
    pub select_dwell_s: f64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            source: Source::Diversity,
            auto: Auto::Peak,
            manual: None,
            averaging_s: 0.2,
            reference: Ref::A,
            target: None,
            hold: false,
            select_margin_db: 3.0,
            select_hold_s: 0.5,
            select_dwell_s: 2.0,
        }
    }
}

enum Phase {
    Waiting,
    /// The whole-sample search.
    Search(Box<Acquirer>),
    /// The fraction, by the delay fit.
    Fine,
    Hold,
}

/// One diversity receiver's DSP: lines B up with A, checks the lock, combines.
pub struct Diversity {
    pub fs: f64,
    /// ADC ticks per slice sample (76.8 MHz / fs).
    pub ticks_per_sample: f64,
    settings: Settings,
    auto: Auto,
    band: (f64, f64),
    clock_ok: bool,
    /// The two radios' clocks shown to be one by the radios themselves (each locked to the clock as wired): combining
    /// starts once lined up, without waiting for the phase to be seen holding (seen turning, it still stops).
    clocks_verified: bool,
    /// The other against the reference in the passband, as amplitude (sqrt of their powers' ratio): what `out_scale`
    /// weighs the weight by.
    bal: f64,
    /// `bal` as the combiner's weights were last set with it.
    bal_used: f64,
    /// Null (false) or Peak (true) pressed before A and B were lined up: done once they are.
    pending_set: Option<bool>,
    muted_now: bool,
    ring: Ring,
    /// A held back for B (sample, tick, flags), and the ticks and outputs on their way.
    hold: VecDeque<(C32, u64, u32)>,
    hold_len: usize,
    tick_q: VecDeque<u64>,
    out_q: VecDeque<(C32, C32, C32)>,
    started: bool,
    next_a_tick: Option<u64>,
    epoch: u32,
    an_epoch: u32,
    /// RF gain steps to mark (A's ticks, from and to), and what each was, for the log.
    steps: VecDeque<(u64, u64)>,
    step_notes: Vec<(char, String)>,
    /// Gain steps seen, and the phase jumps measured across them (degrees, the last ten).
    pub gain_steps: u32,
    pub step_jumps: VecDeque<f64>,
    interp: Interp,
    coarse: Option<f64>,
    /// The K B′ is taken by now (the coarse one while searching).
    k_use: Option<f64>,
    phase: Phase,
    fine_tries: u32,
    /// The last delay measurement: (residual, standard error) in samples.
    measured: Option<(f64, f64)>,
    moved: VecDeque<f64>,
    refine: VecDeque<f64>,
    hold_fails: u32,
    /// A search run while holding, when the measurements stopped coming: for a K that moved further than they reach.
    bg: Option<Box<Acquirer>>,
    bg_hit: Option<f64>,
    far_warned: bool,
    /// K is known to the sample (`set_exact`: a count both radios share): held there, never searched for.
    exact: bool,
    fdc: Fdc,
    target_key: Option<(u8, u64, bool)>,
    an: Analyser,
    lock: LockWatch,
    /// The one weight (the passband's figure, or the one set by hand), and the per-bin ones Null and Peak set (the
    /// combiner's bins; None: the one weight across the band); `wk_eff` as the filter applies them.
    w_target: C64,
    wk: Option<Vec<C64>>,
    wk_eff: Option<Vec<C64>>,
    wgen: u64,
    touched: bool,
    stale: bool,
    y_restart: Option<u64>,
    trail: VecDeque<(f64, C64)>,
    sel: Selector,
    sel_r: f32,
    sel_c: C64,
    sel_c_target: C64,
    b_late: u64,
    b_gaps: u64,
    log: Vec<String>,
    blk_a: Vec<C32>,
    blk_b: Vec<C32>,
    blk_m: Vec<u32>,
    em: Emitted,
}

impl Diversity {
    pub fn new(fs: f64, ticks_per_sample: f64) -> Diversity {
        let settings = Settings::default();
        Diversity {
            fs,
            ticks_per_sample,
            auto: settings.auto,
            settings,
            band: (0.0, 0.0),
            clock_ok: true,
            clocks_verified: false,
            bal: 1.0,
            bal_used: 1.0,
            pending_set: None,
            muted_now: false,
            ring: Ring::new(ticks_per_sample, (1.5 * fs) as usize),
            hold: VecDeque::new(),
            // (B's frames come from another thread: 60 ms for them to get here)
            hold_len: (0.060 * fs).round() as usize,
            tick_q: VecDeque::new(),
            out_q: VecDeque::new(),
            started: false,
            next_a_tick: None,
            epoch: 0,
            an_epoch: 0,
            interp: Interp::new(),
            coarse: None,
            k_use: None,
            steps: VecDeque::new(),
            step_notes: Vec::new(),
            gain_steps: 0,
            step_jumps: VecDeque::new(),
            phase: Phase::Waiting,
            fine_tries: 0,
            measured: None,
            moved: VecDeque::new(),
            refine: VecDeque::new(),
            hold_fails: 0,
            bg: None,
            bg_hit: None,
            far_warned: false,
            exact: false,
            fdc: Fdc::new(Fdc::size_for(fs)),
            target_key: None,
            an: Analyser::new(AN_N),
            lock: LockWatch::new(),
            w_target: C64::new(1.0, 0.0),
            wk: None,
            wk_eff: None,
            wgen: 0,
            touched: false,
            stale: false,
            y_restart: None,
            trail: VecDeque::new(),
            sel: Selector::default(),
            sel_r: 0.0,
            sel_c: C64::new(1.0, 0.0),
            sel_c_target: C64::new(1.0, 0.0),
            b_late: 0,
            b_gaps: 0,
            log: Vec::new(),
            blk_a: Vec::new(),
            blk_b: Vec::new(),
            blk_m: Vec::new(),
            em: Emitted::default(),
        }
    }

    /// Samples from in to out (the hold-back for B's frames plus the combiner's own).
    pub fn delay(&self) -> usize {
        self.hold_len + 3 * self.fdc.n / 4
    }

    fn say(&mut self, s: String) {
        self.log.push(s);
        if self.log.len() > 200 {
            self.log.remove(0);
        }
    }

    fn aligned(&self) -> bool {
        matches!(self.phase, Phase::Hold)
    }

    /// Lined up, the clocks good, and on one clock: seen so (the phase holding), or shown so by the radios themselves
    /// and not seen otherwise. The weights may be used (A transmitting aside).
    fn may_combine(&self) -> bool {
        let one_clock = match self.lock.state {
            LockState::Locked => true,
            LockState::Checking => self.clocks_verified,
            LockState::NotLocked => false,
        };
        self.aligned() && self.clock_ok && one_clock
    }

    fn view(&self) -> View<'_> {
        View { an: &self.an, swap: self.settings.reference == Ref::B }
    }

    fn target_band(&self) -> (f64, f64) {
        self.settings.target.map_or(self.band, |(a, b)| (a.min(b), a.max(b)))
    }

    fn tps(&self) -> f64 {
        self.ticks_per_sample
    }

    /// tick_B − tick_A from the two radios' tick → UTC maps (good to a millisecond or so): where the search for K
    /// starts. Called now and then; ignored once K is found unless far from it (5 ms).
    pub fn set_coarse(&mut self, k_ticks: f64) {
        let ms = 1e-3 * self.fs * self.tps();
        match &self.phase {
            Phase::Hold | Phase::Fine => {
                let k = self.k_use.unwrap_or(k_ticks);
                if (k_ticks - k).abs() > 5.0 * ms {
                    self.say(format!(
                        "the radios' clocks put B {:+.2} ms from where it was lined up: lining up afresh",
                        (k_ticks - k) / ms
                    ));
                    self.coarse = Some(k_ticks);
                    self.start_search(k_ticks);
                }
            }
            Phase::Search(_) => {
                if self.coarse.is_none_or(|c| (k_ticks - c).abs() > 0.5 * ms) {
                    self.coarse = Some(k_ticks);
                    self.start_search(k_ticks);
                }
            }
            Phase::Waiting => self.coarse = Some(k_ticks),
        }
    }

    /// tick_B − tick_A known to the sample: both radios' samples numbered in one count (an RSPduo's two tuners). Lined
    /// up there as soon as B's samples come, and held: no search, a delay measured only shown (a carrier alone, which
    /// a search can't place, lines up as well as a station), a counter started again not moving it. The lock check
    /// still watches the phase.
    pub fn set_exact(&mut self, k_ticks: f64) {
        self.exact = true;
        self.coarse = Some(k_ticks);
        if !matches!(self.phase, Phase::Waiting) && (self.k_use != Some(k_ticks) || !matches!(self.phase, Phase::Hold))
        {
            self.hold_at(k_ticks);
        }
    }

    fn hold_at(&mut self, k: f64) {
        self.bg = None;
        self.bg_hit = None;
        self.moved.clear();
        self.refine.clear();
        self.hold_fails = 0;
        self.fine_tries = 0;
        self.set_k(k);
        self.phase = Phase::Hold;
        self.say(format!("lined A and B up by the sample count they share: K = {k:.0} ticks"));
        if let Some(peak) = self.pending_set.take() {
            self.set_weights(peak);
        }
    }

    /// B's samples (its tick of the first), in the order they came (from B's thread, through a queue).
    pub fn push_b(&mut self, tick: u64, iq: &[C32]) {
        if iq.is_empty() {
            return;
        }
        match self.ring.push(tick, iq) {
            Pushed::Continued => {}
            Pushed::Gap(n) => {
                self.b_gaps += 1;
                if self.aligned() {
                    self.say(format!("B: {n} samples missing ({:.1} ms)", n as f64 / self.fs * 1e3));
                }
            }
            Pushed::Jumped { by } => {
                self.b_gaps += 1;
                if self.exact {
                    // (its ticks are the shared count's: where they jumped to is still the same instant as A's)
                    self.say(format!(
                        "B's ticks jumped ({by:+.0}): its stream started again; K holds (the count is shared)"
                    ));
                } else if let Some(k) = self.k_use {
                    self.say(format!("B's ticks jumped ({by:+.0}): its counter started again; lining up afresh"));
                    // (the samples ran on as the count jumped: the same instant's tick moved by as much)
                    let k = k + by;
                    self.coarse = self.coarse.map(|c| c + by);
                    self.start_search(k);
                } else {
                    self.bg = None;
                    if let Phase::Search(_) = self.phase {
                        let c = self.coarse.unwrap_or(0.0);
                        self.start_search(c);
                    }
                }
            }
        }
    }

    /// A's samples (its tick of the first): the next block out. `muted`: A is transmitting (B overloaded): the
    /// averages and the weights hold, and A alone comes out.
    pub fn process_a(&mut self, tick: u64, iq: &[C32], muted: bool) -> Out {
        let n = iq.len();
        if n == 0 {
            return Out { tick, ..Out::default() };
        }
        let tps = self.tps();
        if !self.started {
            self.start(tick);
        }
        if let Some(next) = self.next_a_tick {
            let off = tick as i128 - next as i128;
            if off.unsigned_abs() as f64 > tps / 2.0 {
                self.a_jumped(off as f64);
            }
        }
        self.next_a_tick = Some(tick.wrapping_add((n as f64 * tps).round() as u64));
        self.muted_now = muted;
        if matches!(self.phase, Phase::Waiting)
            && !self.ring.is_empty()
            && let Some(k) = self.coarse
        {
            if self.exact { self.hold_at(k) } else { self.start_search(k) }
        }
        self.update_target();
        let flag = if muted { MUTED } else { 0 };
        for (i, &s) in iq.iter().enumerate() {
            let t = tick.wrapping_add((i as f64 * tps).round() as u64);
            self.hold.push_back((s, t, flag));
            self.tick_q.push_back(t);
        }
        self.blk_a.clear();
        self.blk_b.clear();
        self.blk_m.clear();
        let mut missing = false;
        let ep = self.epoch << EPOCH_SHIFT;
        for _ in 0..n {
            let (a, t, f) = self.hold.pop_front().unwrap();
            let mut f = f | ep;
            let b = if f & PAD != 0 {
                None
            } else {
                if let Phase::Search(acq) = &mut self.phase {
                    acq.feed(t, a);
                }
                if let Some(bg) = &mut self.bg {
                    bg.feed(t, a);
                }
                let b = self.b_at(t);
                missing |= b.is_none();
                b
            };
            let b = b.unwrap_or_else(|| {
                f |= MISSING;
                C32::new(0.0, 0.0)
            });
            if self.in_step(t) {
                f |= STEP;
            }
            self.blk_a.push(a);
            self.blk_b.push(b);
            self.blk_m.push(f);
        }
        if missing && self.aligned() {
            self.b_late += 1;
        }
        self.acquire_work();
        self.em.clear();
        self.fdc.push(&self.blk_a, &self.blk_b, &self.blk_m, &mut self.em);
        self.after_fdc();
        for i in 0..self.em.a.len() {
            self.out_q.push_back((self.em.a[i], self.em.b[i], self.em.y[i]));
        }
        let mut out = Out { tick: 0, y: Vec::with_capacity(n), a: Vec::with_capacity(n), b: Vec::with_capacity(n) };
        for _ in 0..n {
            let (a, b, y) = self.out_q.pop_front().unwrap();
            out.a.push(a);
            out.b.push(b);
            out.y.push(y);
        }
        out.tick = self.tick_q.pop_front().unwrap();
        self.tick_q.drain(..n - 1);
        out
    }

    /// The first block: the hold-back, the ticks and the outputs start full of padding, so every block comes out
    /// whole and `delay` later.
    fn start(&mut self, tick: u64) {
        self.started = true;
        let tps = self.tps();
        let back = |k: usize| tick.wrapping_sub((k as f64 * tps).round() as u64);
        for i in 0..self.hold_len {
            self.hold.push_back((C32::new(0.0, 0.0), back(self.hold_len - i), PAD));
        }
        let d = self.delay();
        for i in 0..d {
            self.tick_q.push_back(back(d - i));
        }
        for _ in 0..self.fdc.n / 2 {
            self.out_q.push_back((C32::new(0.0, 0.0), C32::new(0.0, 0.0), C32::new(0.0, 0.0)));
        }
    }

    /// A's ticks didn't follow on: a few samples lost (K holds), or its counter started again (backwards, or further
    /// on than B's ring reaches): K moves by as much.
    fn a_jumped(&mut self, off: f64) {
        if let Phase::Search(a) = &mut self.phase {
            a.break_a();
        }
        if let Some(bg) = &mut self.bg {
            bg.break_a();
        }
        if self.exact {
            // (B's count jumped with it: K holds)
            if off < 0.0 || off > 1.5 * self.fs * self.tps() {
                self.say(format!(
                    "A's ticks jumped ({off:+.0}): the stream started again; K holds (the count is shared)"
                ));
            }
            return;
        }
        if off < 0.0 || off > 1.5 * self.fs * self.tps() {
            self.say(format!("A's ticks jumped ({off:+.0}): its counter started again; lining up afresh"));
            if let Some(k) = self.k_use {
                self.coarse = self.coarse.map(|c| c - off);
                self.start_search(k - off);
            }
        }
    }

    /// B′ at A's tick t: B interpolated at t + K (None: its samples aren't all here).
    fn b_at(&mut self, t: u64) -> Option<C32> {
        let k = self.k_use?;
        let t0 = self.ring.tick0()?;
        let kf = k.floor();
        let pos = ((t as i128 - t0 as i128 + kf as i128) as f64 + (k - kf)) / self.ticks_per_sample;
        let mut i0 = pos.floor();
        // (the fraction to a millionth of a sample: one set of taps while it holds)
        let mut frac = ((pos - i0) * 1048576.0).round() / 1048576.0;
        if frac >= 1.0 {
            i0 += 1.0;
            frac = 0.0;
        }
        let x = self.ring.get(i0 as i64 - (HALF as i64 - 1), TAPS)?;
        self.interp.set(frac);
        Some(self.interp.apply(x))
    }

    fn start_search(&mut self, k: f64) {
        self.phase = Phase::Search(Box::new(Acquirer::new(Reach::Near, k, self.fs, self.tps())));
        self.bg = None;
        self.bg_hit = None;
        self.moved.clear();
        self.refine.clear();
        self.hold_fails = 0;
        self.fine_tries = 0;
        self.set_k(k);
    }

    /// K for B′ from now on. A move of half a sample or more starts the spectra afresh (a new epoch).
    fn set_k(&mut self, k: f64) {
        let tps = self.tps();
        if let Some(old) = self.k_use {
            // (a move that turns the target band's phase by more than a few degrees: a weight set once was worked
            // out for the old alignment; one kept adjusted follows by itself)
            let (lo, hi) = self.target_band();
            let f = (lo + hi) / 2.0;
            if self.auto == Auto::Off && self.touched && (TAU * f * (k - old) / tps / self.fs).abs() > 0.05 {
                self.stale = true;
            }
        }
        let big = self.k_use.is_none_or(|o| ((k - o) / tps).abs() >= 0.5);
        self.k_use = Some(k);
        if big {
            self.epoch = (self.epoch + 1) & EPOCH_MASK;
        } else {
            self.an.clear_delay();
        }
    }

    /// The searches' work on what came.
    fn acquire_work(&mut self) {
        let (fs, tps) = (self.fs, self.tps());
        let got = match &mut self.phase {
            Phase::Search(acq) => Some((acq.work(&self.ring), acq.exhausted(), acq.reach, acq.coarse)),
            _ => None,
        };
        if let Some((found, exhausted, reach, coarse)) = got {
            match found {
                Some(f) => {
                    let k = coarse + f.lag * tps;
                    self.say(format!(
                        "B found {:+.2} samples ({:+.1} µs) from the coarse offset (correlation peak {:.0}× the median): measuring the fraction",
                        f.lag,
                        f.lag / fs * 1e6,
                        f.clarity
                    ));
                    self.set_k(k);
                    self.phase = Phase::Fine;
                    self.fine_tries = 0;
                }
                None if exhausted => {
                    let next = if reach == Reach::Near { Reach::Far } else { Reach::Near };
                    if reach == Reach::Far && !self.far_warned {
                        self.far_warned = true;
                        self.say(
                            "no clear correlation between A and B within ±50 ms yet (do they hear the same signals?)"
                                .into(),
                        );
                    }
                    self.phase = Phase::Search(Box::new(Acquirer::new(next, coarse, fs, tps)));
                }
                None => {}
            }
        }
        let got = self.bg.as_mut().map(|bg| (bg.work(&self.ring), bg.exhausted(), bg.reach, bg.coarse));
        if let Some((found, exhausted, reach, coarse)) = got {
            match found {
                Some(f) if f.lag.abs() >= 2.0 => {
                    if self.bg_hit.is_some_and(|h| (h - f.lag).abs() <= 1.0) {
                        let k = coarse + f.lag * tps;
                        self.say(format!(
                            "B's samples are {:+.1} samples from where K put them: lining up afresh",
                            f.lag
                        ));
                        self.bg = None;
                        self.bg_hit = None;
                        self.set_k(k);
                        self.phase = Phase::Fine;
                        self.fine_tries = 0;
                    } else {
                        self.bg_hit = Some(f.lag);
                        self.bg = Some(Box::new(Acquirer::new(reach, coarse, fs, tps)));
                    }
                }
                // (lined up where it is: nothing moved)
                Some(_) => {
                    self.bg = None;
                    self.bg_hit = None;
                }
                None if exhausted => {
                    let next = if reach == Reach::Near { Reach::Far } else { Reach::Near };
                    self.bg = Some(Box::new(Acquirer::new(next, coarse, fs, tps)));
                }
                None => {}
            }
        }
    }

    /// The combiner's filters for what is chosen now.
    fn update_target(&mut self) {
        let aligned = self.aligned();
        let ref_b = self.settings.reference == Ref::B;
        // (0: A alone, 1: B′ alone, 2: the weights)
        let kind = match self.settings.source {
            Source::A | Source::Stereo | Source::Select => 0,
            Source::B => u8::from(aligned),
            Source::Diversity if self.may_combine() => 2,
            Source::Diversity => u8::from(ref_b && aligned),
        };
        self.an.want_y = kind == 2 && self.wk.is_some();
        let key = (kind, if kind == 2 { self.wgen } else { 0 }, ref_b);
        if self.target_key == Some(key) {
            return;
        }
        self.target_key = Some(key);
        let (pa, pb) = match kind {
            0 => (Path::Gain(1.0), Path::Gain(0.0)),
            1 => (Path::Gain(0.0), Path::Gain(1.0)),
            _ => {
                self.bal_used = self.bal;
                let (g, w) = self.mix_weights();
                if ref_b { (Path::Bins(w), Path::Gain(g)) } else { (Path::Gain(g), Path::Bins(w)) }
            }
        };
        self.fdc.set(&pa, &pb);
    }

    /// The reference's coefficient and the other's per bin: the weights scaled by `out_scale`. (The other, weighted,
    /// louder in the passband than the reference: the sum scaled down by as much, so the stronger part stays at its
    /// own level and nothing runs past full scale: Peak on a noisier reference weights the other by up to ×100.)
    fn mix_weights(&self) -> (f32, Vec<C64>) {
        let n = self.fdc.n;
        let g = self.out_scale();
        match &self.wk {
            Some(v) if v.len() == n => (g as f32, v.iter().map(|w| w * g).collect()),
            _ => (g as f32, vec![self.w_target * g; n]),
        }
    }

    /// What the reference + w·other is scaled by: 1, or less when the other, weighted, is louder in the passband than
    /// the reference (|w|·bal over 1: scaled by its inverse). (Scaling by 1/|w| alone, as the original did for two
    /// receivers of one scale, turned the sum down whenever the other came in weaker and was weighted up: on air, B
    /// 17 dB under A, Peak's +6 dB weight put what's heard 6 dB under A and Null's +17.7 dB read 17.7 dB deeper
    /// than it cancelled.)
    pub fn out_scale(&self) -> f64 {
        1.0 / (self.w_target.norm() * self.bal_used).max(1.0)
    }

    /// The combiner's coefficients as they are set now (reference A): A's, and B′'s per bin.
    #[cfg(test)]
    fn combiner_weights(&self) -> (f32, Vec<C64>) {
        self.mix_weights()
    }

    fn after_fdc(&mut self) {
        let len = self.em.a.len();
        if len == 0 {
            return;
        }
        if self.settings.source == Source::Select && self.aligned() {
            self.select_mix();
        }
        let lambda = (-(self.an.n as f64 / 2.0) / (self.fs * self.settings.averaging_s.max(0.05))).exp();
        let mut i = 0;
        while i < len {
            let e = self.em.m[i] >> EPOCH_SHIFT;
            if e != self.an_epoch {
                self.an_epoch = e;
                self.an.clear();
                self.lock.reset();
                self.sel.reset_smoothing();
            }
            let mut j = i;
            while j < len && self.em.m[j] >> EPOCH_SHIFT == e {
                j += 1;
            }
            while i < j {
                let (used, frame) =
                    self.an.feed(&self.em.a[i..j], &self.em.b[i..j], &self.em.y[i..j], &self.em.m[i..j], lambda);
                i += used;
                if frame {
                    self.frame_done();
                }
            }
        }
    }

    /// Select's output: the reference as it is, the other matched to it in level and phase over the passband (so
    /// the crossfade doesn't cancel), crossfaded over 10 ms when the choice changes. A selected B whose samples go
    /// missing gives way to A at once.
    fn select_mix(&mut self) {
        let xf = (0.010 * self.fs).round().max(1.0);
        let (step, glide) = ((1.0 / xf) as f32, 1.0 / xf);
        let ref_b = self.settings.reference == Ref::B;
        let t0 = self.an.samples as f64 / self.fs;
        for i in 0..self.em.a.len() {
            let f = self.em.m[i];
            if self.sel.selected_b && f & MISSING != 0 && f & PAD == 0 && self.sel.dropout(t0 + i as f64 / self.fs) {
                self.sel_r = 0.0;
            }
            let goal = if self.sel.selected_b { 1.0 } else { 0.0 };
            self.sel_r = if self.sel_r < goal { (self.sel_r + step).min(goal) } else { (self.sel_r - step).max(goal) };
            self.sel_c += (self.sel_c_target - self.sel_c) * glide;
            let (a, b) = (self.em.a[i], self.em.b[i]);
            if f & BAD_AB != 0 {
                self.em.y[i] = a;
                continue;
            }
            let c = C32::new(self.sel_c.re as f32, self.sel_c.im as f32);
            let (xa, xb) = if ref_b { (c * a, b) } else { (a, c * b) };
            self.em.y[i] = xa + (xb - xa) * self.sel_r;
        }
    }

    /// After each analyser frame: the lock, the selection, the automatic weight, and now and then the delay.
    fn frame_done(&mut self) {
        let fs = self.fs;
        let was = self.lock.state;
        self.lock.frame(&self.an, fs);
        if let Some(j) = self.lock.take_jump() {
            let notes = std::mem::take(&mut self.step_notes);
            let deg = j.to_degrees();
            self.step_jumps.push_back(deg);
            if self.step_jumps.len() > 10 {
                self.step_jumps.pop_front();
            }
            // (one radio's steps: its own phase, as it moved; θ is A's against B's, so B's moved by −θ's jump)
            let sides: Vec<char> = notes.iter().map(|n| n.0).collect();
            let what = notes.into_iter().map(|n| n.1).collect::<Vec<_>>().join(", ");
            let said = match sides.first() {
                Some(&s) if sides.iter().all(|&x| x == s) => {
                    format!("{what}: its phase moved {:+.1}°", if s == 'B' { -deg } else { deg })
                }
                _ if what.is_empty() => format!("RF gain changed: the phase between A and B moved {deg:+.1}°"),
                _ => format!("{what}: the phase between A and B moved {deg:+.1}°"),
            };
            self.say(said);
            self.follow_jump(j);
        }
        if self.lock.state != was {
            let s = match self.lock.state {
                LockState::Locked => "A and B are on one clock (their phase holds still)".to_string(),
                LockState::NotLocked => format!(
                    "A and B are not on one clock: their phase turns {:+.4} Hz; combining paused",
                    self.lock.turn_hz
                ),
                LockState::Checking => "checking the clock".to_string(),
            };
            self.say(s);
        }
        if self.y_restart.is_some_and(|at| self.an.frames >= at) {
            self.y_restart = None;
            self.an.restart_y();
        }
        let (lo, hi) = self.band;
        let (tlo, thi) = self.target_band();
        let aligned = self.aligned();
        let t = self.an.frame_end as f64 / fs;
        if hi > lo && self.an.frames >= 2 {
            let (xx, zz, _) = self.view().band(lo, hi, fs);
            if xx > 0.0 && zz > 0.0 {
                self.bal = (zz / xx).sqrt();
                // (the output's scale follows it in steps: anew when it has moved over 1 dB from the one in use)
                if (self.bal / self.bal_used).ln().abs() > 0.115 {
                    self.wgen += 1;
                }
            }
        }
        if self.settings.source == Source::Select && aligned && hi > lo {
            let (pa, pb) = self.an.frame_band(lo, hi, fs);
            let (fa, fb) = floors(&View { an: &self.an, swap: false });
            let width = (self.an.bin_of(hi, fs) - self.an.bin_of(lo, fs)).abs() as f64 + 1.0;
            let s = &self.settings;
            let rules = Rules {
                margin_db: s.select_margin_db.clamp(0.5, 10.0),
                hold_s: s.select_hold_s.clamp(0.1, 5.0),
                dwell_s: s.select_dwell_s.clamp(0.0, 10.0),
            };
            let tau = s.averaging_s.max(0.5);
            let dt = (self.an.n / 2) as f64 / fs;
            self.sel.frame(pa, pb, fa * width, fb * width, dt, tau, &rules, t);
            let (aa, bb, ab) = self.an.band(lo, hi, fs);
            if aa > 0.0 && bb > 0.0 && ab.norm() > 0.0 {
                let u = ab / ab.norm();
                self.sel_c_target =
                    if self.settings.reference == Ref::B { (bb / aa).sqrt() * u.conj() } else { (aa / bb).sqrt() * u };
            }
        }
        if aligned && !self.touched && self.auto == Auto::Off && self.an.frames >= 20 && hi > lo {
            self.level_weight();
            self.touched = true;
        }
        if self.may_combine() && !self.settings.hold && thi > tlo && self.an.frames >= 4 {
            let peak = match self.auto {
                Auto::Off => None,
                Auto::Null => Some(false),
                Auto::Peak => Some(true),
            };
            if let Some((one, wk)) = peak.and_then(|p| weights_for(&self.view(), self.fdc.n, fs, tlo, thi, p)) {
                self.use_weights(one, wk);
            }
        }
        if self.an.frames.is_multiple_of(6) && thi > tlo {
            let (aa, bb, ab) = self.view().band(tlo, thi, fs);
            if aa > 0.0
                && let Some(p) = null_of(aa, bb, ab)
            {
                self.trail.push_back((t, p));
            }
            while self.trail.front().is_some_and(|x| x.0 < t - 10.0) {
                self.trail.pop_front();
            }
        }
        // the delay: every ~2 s of frames, from a fresh sum each time
        let per = ((fs * 2.0) / (self.an.n as f64 / 2.0)) as u32;
        if self.an.g_frames >= per.max(8) {
            let measure = matches!(self.phase, Phase::Fine | Phase::Hold);
            let d = if measure { self.an.delay(0.4) } else { None };
            self.an.clear_delay();
            if let Some(d) = d {
                self.measured_delay(d);
            }
        }
    }

    /// A delay measurement (B behind A, samples: its residual against K in use; the standard error; the band
    /// covered). Lining up: the first sure one (standard error under 0.05 sample) is applied in full. Holding: on one
    /// clock K never moves, so it is only checked. A move of over `MOVED` samples in at least four of the last five
    /// good measurements means the radios aren't on one clock, or a counter started again: found afresh. (Two antennas'
    /// measurements wander by a few tenths of a sample on one clock, as the signals they share come from other
    /// directions and each antenna's phase response is its own: on air, 0.2 found them afresh every half minute.
    /// A residual that small is a phase slope across the passband the per-bin weights take up; a radio off the
    /// clock turns the phase, which the lock check sees, and a counter started again jumps its ticks.) Smaller residuals
    /// are refined only on the median of six or more sure ones standing clear of their own scatter (then half of it),
    /// never on one: two antennas' measurements wander more than each one's own error says.
    fn measured_delay(&mut self, (d, sd, _): (f64, f64, f64)) {
        let (fs, tps) = (self.fs, self.tps());
        self.measured = Some((d, sd));
        let within = d.abs() <= fs * 0.004;
        let Some(k) = self.k_use else { return };
        if self.exact {
            return;
        }
        match self.phase {
            Phase::Fine => {
                if within && sd <= 0.05 {
                    let k = k + d * tps;
                    self.set_k(k);
                    self.phase = Phase::Hold;
                    self.moved.clear();
                    self.refine.clear();
                    self.hold_fails = 0;
                    self.say(format!(
                        "lined A and B up: K = {k:.2} ticks (the fraction {d:+.3} samples, ± {:.3} µs)",
                        sd / fs * 1e6
                    ));
                    if let Some(peak) = self.pending_set.take() {
                        self.set_weights(peak);
                    }
                } else if within && sd <= 0.5 && d.abs() >= 8.0 * sd {
                    // (plain, though not sure enough yet: moved, and measured again)
                    self.set_k(k + d * tps);
                } else {
                    self.fine_tries += 1;
                    if self.fine_tries >= 5 {
                        self.say("the fraction couldn't be measured: searching again".into());
                        self.start_search(k);
                    }
                }
            }
            Phase::Hold => {
                if within && sd <= 0.1 {
                    self.hold_fails = 0;
                    self.bg = None;
                    self.bg_hit = None;
                    self.moved.push_back(d);
                    if self.moved.len() > 5 {
                        self.moved.pop_front();
                    }
                    if self.moved.len() == 5 {
                        let mut v: Vec<f64> = self.moved.iter().copied().collect();
                        v.sort_by(f64::total_cmp);
                        let med = v[2];
                        let same = v.iter().filter(|x| x.abs() > 0.1 && x.signum() == med.signum()).count();
                        if med.abs() > MOVED && same >= 4 {
                            self.say(format!(
                                "B moved {med:+.2} samples ({:+.2} µs) against A: the radios aren't on one clock, or a counter started again; lining up afresh",
                                med / fs * 1e6
                            ));
                            self.start_search(k + med * tps);
                            return;
                        }
                    }
                    if sd <= 0.05 {
                        self.refine.push_back(d);
                        if self.refine.len() >= 6 {
                            let mut v: Vec<f64> = self.refine.iter().copied().collect();
                            v.sort_by(f64::total_cmp);
                            let med = v[v.len() / 2];
                            let mut dev: Vec<f64> = v.iter().map(|x| (x - med).abs()).collect();
                            dev.sort_by(f64::total_cmp);
                            let se = 1.4826 * dev[dev.len() / 2] / (v.len() as f64).sqrt();
                            if med.abs() > (3.0 * se).max(0.01) {
                                self.set_k(k + 0.5 * med * tps);
                                self.refine.clear();
                                self.moved.clear();
                            } else if self.refine.len() > 12 {
                                self.refine.pop_front();
                            }
                        }
                    }
                } else {
                    self.hold_fails += 1;
                    if self.hold_fails >= 3 && self.bg.is_none() {
                        self.bg = Some(Box::new(Acquirer::new(Reach::Near, k, fs, tps)));
                    }
                }
            }
            _ => {}
        }
    }

    /// The passband (Hz from the slice's centre) the meters, Select, and (without a target) the weights look at.
    pub fn set_band(&mut self, lo: f64, hi: f64) {
        self.band = (lo.min(hi), lo.max(hi));
    }

    /// The band (Hz from the slice's centre) Null and Peak work over; None: the passband.
    pub fn set_target(&mut self, target: Option<(f64, f64)>) {
        self.settings.target = target;
    }

    pub fn set(&mut self, s: &Settings) {
        let old = std::mem::replace(&mut self.settings, s.clone());
        if s.auto != old.auto {
            self.auto = s.auto;
            if s.auto != Auto::Off {
                self.stale = false;
            }
        }
        if s.reference != old.reference {
            // (the weights are the other's against the reference: they mean nothing the other way round)
            self.wk = None;
            self.wk_eff = None;
            self.w_target = C64::new(1.0, 0.0);
            self.touched = false;
            self.wgen += 1;
        }
        if s.manual != old.manual
            && s.auto == Auto::Off
            && let Some(m) = s.manual
        {
            self.w_target = m;
            self.wk = None;
            self.wk_eff = None;
            self.touched = true;
            self.stale = false;
            self.wgen += 1;
        }
    }

    /// Null or Peak once, now (with `Settings::auto` Off it then stays).
    pub fn null_now(&mut self) {
        self.set_weights(false);
    }
    pub fn peak_now(&mut self) {
        self.set_weights(true);
    }

    fn set_weights(&mut self, peak: bool) {
        let what = if peak { "Peak" } else { "Null" };
        if !self.aligned() || self.an.frames < 4 {
            self.say(format!("{what}: done once A and B are lined up"));
            self.pending_set = Some(peak);
            return;
        }
        self.pending_set = None;
        let (lo, hi) = self.target_band();
        match weights_for(&self.view(), self.fdc.n, self.fs, lo, hi, peak) {
            Some((one, wk)) => {
                self.use_weights(one, wk);
                self.touched = true;
                // (0.3 s: the combiner's delay and its glide to the new weights)
                self.y_restart = Some(self.an.frames + (0.3 * self.fs / (self.an.n as f64 / 2.0)).ceil() as u64);
            }
            None => self.say(format!("{what}: no band to work over")),
        }
    }

    /// The phase between A and B (θ, A's against B's) jumped by `j` at a gain step: the weight turned with it, so a
    /// null or a peak holds across the step, and the averages the automatic weight works from turned too (what came
    /// before the step as it would read now).
    fn follow_jump(&mut self, j: f64) {
        let r = C64::from_polar(1.0, j);
        self.an.rotate_ab(r);
        // (with A the reference, w on B: w = −a/b for a null turns with θ; with B the reference, w on A turns against)
        let r = if self.settings.reference == Ref::B { r.conj() } else { r };
        self.w_target *= r;
        if let Some(wk) = self.wk.as_mut() {
            wk.iter_mut().for_each(|w| *w *= r);
            self.wk_eff = Some(self.fdc.effective(wk));
        }
        self.wgen += 1;
    }

    fn use_weights(&mut self, one: C64, wk: Vec<C64>) {
        self.w_target = one;
        self.wk_eff = Some(self.fdc.effective(&wk));
        self.wk = Some(wk);
        self.stale = false;
        self.wgen += 1;
    }

    /// B at A's level in the passband, in phase as it stands (no weight worked out). (With B the reference: A at
    /// B′'s.) The automatic weight stops.
    pub fn reset_weight(&mut self) {
        self.pending_set = None;
        self.level_weight();
        self.auto = Auto::Off;
        self.touched = true;
    }

    fn level_weight(&mut self) {
        let (lo, hi) = self.band;
        let (xx, zz, _) = self.view().band(lo, hi, self.fs);
        let g = if self.an.frames >= 2 && xx > 0.0 && zz > 0.0 { (xx / zz).sqrt() } else { 1.0 };
        self.w_target = C64::new(g, 0.0);
        self.wk = None;
        self.wk_eff = None;
        self.stale = false;
        self.wgen += 1;
    }

    /// Either radio's mixer was set again (a retune, a window moved): the phase between them changed. A weight set once
    /// becomes stale; one kept adjusted follows; K stays.
    /// Radio `side` ('A' or 'B') changed its RF gain `from` → `to` dB at its tick `tick` (when its engine set it):
    /// the samples from then until the radio has surely applied it are marked, so the clock check leaves them out
    /// (a gain step can move the phase between A and B) and measures the step's jump.
    pub fn gain_step(&mut self, side: char, tick: u64, from: f32, to: f32) {
        // (B's ticks to A's: tick_B − tick_A is K; not lined up yet, the coarse figure; neither: nothing to mark)
        let a_tick = if side == 'B' {
            match self.k_use.or(self.coarse) {
                Some(k) => (tick as i128 - k.round() as i128).max(0) as u64,
                None => return,
            }
        } else {
            tick
        };
        let span = (STEP_SPAN_S * self.fs * self.tps()).round() as u64;
        self.steps.push_back((a_tick, a_tick.saturating_add(span)));
        self.gain_steps += 1;
        if self.step_notes.len() < 8 {
            self.step_notes.push((side, format!("{side}'s RF gain {from:.0} → {to:.0} dB")));
        }
    }

    /// A's tick `t` is within a gain step's marking (those already passed let go).
    fn in_step(&mut self, t: u64) -> bool {
        while self.steps.front().is_some_and(|&(_, end)| end < t) {
            self.steps.pop_front();
        }
        self.steps.iter().any(|&(s, e)| s <= t && t <= e)
    }

    pub fn retuned(&mut self) {
        self.epoch = (self.epoch + 1) & EPOCH_MASK;
        self.lock.reset();
        if self.auto == Auto::Off {
            self.stale = true;
        }
    }

    /// Either radio's stream started again (its ticks may have jumped): K is found afresh.
    pub fn restart(&mut self) {
        self.say("starting again: lining A and B up afresh".into());
        self.ring.clear();
        self.k_use = None;
        self.phase = Phase::Waiting;
        self.measured = None;
        self.moved.clear();
        self.refine.clear();
        self.bg = None;
        self.bg_hit = None;
        self.hold_fails = 0;
        self.lock.restart();
        self.epoch = (self.epoch + 1) & EPOCH_MASK;
        if self.auto == Auto::Off {
            self.stale = true;
        }
    }

    /// Combining isn't allowed now (either radio's clock isn't locked, as its own supervisor says): A alone.
    pub fn set_clock_ok(&mut self, ok: bool) {
        if ok != self.clock_ok {
            self.say(if ok {
                "the radios' clocks are good again".into()
            } else {
                "a radio's clock isn't locked: A alone".into()
            });
        }
        self.clock_ok = ok;
    }

    /// The radios themselves show their clocks are one (each locked to the clock as wired): combining needn't wait for
    /// the lock check, which on air (a station's phase between two antennas wandering at dusk) took 48 s.
    pub fn set_clocks_verified(&mut self, v: bool) {
        self.clocks_verified = v;
    }

    /// The weight at an analyser bin, as the combiner applies it.
    fn weight_at(&self, i: usize) -> C64 {
        match (&self.wk, &self.wk_eff) {
            (Some(_), Some(v)) if v.len() == self.fdc.n => v[weights::cbin(self.an.n, self.fdc.n, i)],
            _ => self.w_target,
        }
    }

    /// What is heard at analyser bin i, as power. With Null's or Peak's per-bin weights: measured from the combiner's
    /// output (averaged as A's and B's spectra are), so a null reads as deep as it is (worked out from the weights it
    /// would read deeper than what is heard: they were fitted to the very spectra they would be judged on). With one
    /// weight it is worked out: exact, and it follows a weight set by hand at once.
    fn heard(&self, i: usize) -> f64 {
        let an = &self.an;
        let aligned = self.aligned();
        let ref_b = self.settings.reference == Ref::B;
        match self.settings.source {
            Source::A | Source::Stereo => an.saa[i],
            Source::B => {
                if aligned {
                    an.sbb[i]
                } else {
                    an.saa[i]
                }
            }
            Source::Select => {
                if !aligned {
                    return an.saa[i];
                }
                let c2 = self.sel_c.norm_sqr();
                match (ref_b, self.sel.selected_b) {
                    (false, false) => an.saa[i],
                    (false, true) => c2 * an.sbb[i],
                    (true, true) => an.sbb[i],
                    (true, false) => c2 * an.saa[i],
                }
            }
            Source::Diversity => {
                if !self.may_combine() {
                    return if ref_b && aligned { an.sbb[i] } else { an.saa[i] };
                }
                if self.wk.is_some() && an.want_y && an.y_frames > 0 {
                    return an.syy[i];
                }
                let w = self.weight_at(i);
                let v = self.view();
                let g = self.out_scale();
                (g * g * (v.xx(i) + w.norm_sqr() * v.zz(i) + 2.0 * (w.conj() * v.xz(i)).re)).max(0.0)
            }
        }
    }

    pub fn state(&self) -> DivState {
        let an = &self.an;
        let fs = self.fs;
        let n = an.n as i64;
        let (lo, hi) = self.band;
        let (tlo, thi) = self.target_band();
        let mut s = DivState {
            lock: self.lock.state,
            turn_hz: self.lock.turn_hz,
            scatter_deg: self.lock.scatter_deg,
            align: match self.phase {
                Phase::Waiting => AlignState::Waiting,
                Phase::Search(_) | Phase::Fine => AlignState::Acquiring,
                Phase::Hold => AlignState::Aligned,
            },
            k_ticks: self.k_use.or(self.coarse).unwrap_or(0.0),
            weight: self.w_target,
            stale: self.stale,
            combining: self.may_combine() && !self.muted_now,
            b_late: self.b_late,
            b_gaps: self.b_gaps,
            log: self.log.clone(),
            reference: self.settings.reference,
            target: (tlo, thi),
            selected_b: self.sel.selected_b,
            switches: self.sel.switches,
            last_switch_s: self.sel.last_switch_t.map(|t| (an.samples as f64 / fs - t).max(0.0)),
            trail: self.trail.iter().map(|x| x.1).collect(),
            ..DivState::default()
        };
        if let Some((d, sd)) = self.measured {
            s.residual_us = d / fs * 1e6;
            s.sd_us = sd / fs * 1e6;
        }
        if an.frames < 2 {
            return s;
        }
        let kmax = (0.4 * an.n as f64) as i64;
        if hi > lo {
            let (aa, bb, ab) = an.band(lo, hi, fs);
            let (k0, k1) = (an.bin_of(lo, fs), an.bin_of(hi, fs));
            let yy: f64 = (k0..=k1).map(|k| self.heard(an.idx(k))).sum();
            s.level_a_db = db(aa);
            s.level_b_db = db(bb);
            s.level_out_db = db(yy);
            s.coherence = ab.norm_sqr() / (aa * bb).max(1e-30);
            // SNRs, each measured the same way: the passband's power against the slice's noise floor (the 20th
            // percentile of its bins, times the passband's width)
            let snr = |f: &dyn Fn(usize) -> f64| -> f64 {
                let mut all: Vec<f64> = (-kmax..=kmax).map(|k| f(an.idx(k))).collect();
                let q = all.len() / 5;
                let floor = all.select_nth_unstable_by(q, f64::total_cmp).1.max(1e-30);
                let band: f64 = (k0..=k1).map(|k| f(an.idx(k))).sum();
                let noise = floor * (k1 - k0 + 1) as f64;
                db(((band - noise) / noise).max(1e-6))
            };
            s.snr_a_db = snr(&|i| an.saa[i]);
            s.snr_b_db = snr(&|i| an.sbb[i]);
            s.snr_out_db = snr(&|i| self.heard(i));
            // the profile: what is heard against A, and the coherence, in steps across the passband
            let step = ((hi - lo) / 32.0).max(2.0 * fs / an.n as f64);
            let mut f = lo;
            while f < hi - 1.0 {
                let (j0, j1) = (an.bin_of(f, fs), an.bin_of((f + step).min(hi), fs));
                let (mut a, mut b, mut c, mut y) = (0.0, 0.0, C64::new(0.0, 0.0), 0.0);
                for k in j0..j1.max(j0 + 1) {
                    let i = an.idx(k);
                    a += an.saa[i];
                    b += an.sbb[i];
                    c += an.sab[i];
                    y += self.heard(i);
                }
                s.profile.push(((f + (f + step).min(hi)) / 2.0, db(y) - db(a), c.norm_sqr() / (a * b).max(1e-300)));
                f += step;
            }
        }
        if thi > tlo {
            let v = self.view();
            let (aa, bb, ab) = v.band(tlo, thi, fs);
            if aa > 0.0 && bb > 0.0 {
                let width = (an.bin_of(thi, fs) - an.bin_of(tlo, fs)) as f64 + 1.0;
                let (nx, nz, nxz) = noise_cov(&v);
                s.pad = Pad { aa, bb, ab, floor: floors(&v).0 * width };
                s.null_point = null_of(aa, bb, ab);
                s.peak_point = max_snr_of(aa, bb, ab, nx * width, nz * width, nxz * width).map(|x| x.0);
            }
        }
        // the slice's spectra: 256 points across ±0.45 fs, each the mean of its bins
        let km = (0.45 * an.n as f64) as i64;
        let points = 256;
        let per = (2 * km + 1) as f64 / points as f64;
        for p in 0..points {
            let (j0, j1) = (-km + (p as f64 * per) as i64, -km + ((p + 1) as f64 * per) as i64);
            let (mut a, mut b, mut y) = (0.0, 0.0, 0.0);
            for k in j0..j1.max(j0 + 1) {
                let i = (k.rem_euclid(n)) as usize;
                a += an.saa[i];
                b += an.sbb[i];
                y += self.heard(i);
            }
            let m = (j1.max(j0 + 1) - j0) as f64;
            s.spectrum.hz.push((j0 + j1 - 1) as f64 / 2.0 * fs / an.n as f64);
            s.spectrum.a_db.push(db(a / m) as f32);
            s.spectrum.b_db.push(db(b / m) as f32);
            s.spectrum.out_db.push(db(y / m) as f32);
        }
        s
    }

    /// The log's new lines.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }
}
