//! DDC windows: the radio's ten DDCs, given out to zoomed views. A view whose span is ~600 kHz or less is moved
//! to a DDC (768 kS/s, flat over ±307 kHz) centred on it, or shares one that already covers it; wider views (with
//! hysteresis to 700 kHz) and views that find no free DDC use the snapshots.
//!
//! The skimmer's bands (`skim.rs`) come after all of them: a free DDC, as narrow as the band needs, given up the
//! moment a receiver or a view has none; or a wide one that's there anyway and covers the band. Receivers and views
//! are only ever on a DDC at the full rate.

use crate::Write;
use crate::receivers::{LNA_REF_DB, NbSpec, Receivers, Stream};
use crate::sigscan::Scanner;
use crate::skim::{SkimBandInfo, Skimmer};
use crate::views::{Src, Views};
use crossbeam_channel::Sender;
use dsp::fastconv::Forward;
use dsp::nb::Blanker;
use hl2::proto::DdcCfg;
use hl2::stream::Epoch;
use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const COUNT: usize = 10;
/// The HL2's DDC rate at r2 = 1 (76.8 MHz / 100): the windows receivers and views are on. Receivers themselves run
/// from a window at any rate (`receivers::plan`); this one is the HL2's.
pub const DDC_RATE: f64 = hl2::proto::ADC_HZ / 100.0;
pub const N: usize = 16_384;
const HOP: usize = N / 2;
/// The flat part of a DDC's band, each side of its centre.
pub const FLAT: f64 = 0.4 * DDC_RATE;
/// A view this wide or narrower takes a DDC; one that grows past `DDC_SPAN_OUT` goes back to the snapshots (both
/// inside the flat 2 × FLAT = 614.4 kHz a DDC can cover).
pub const DDC_SPAN_IN: f64 = 560e3;
pub const DDC_SPAN_OUT: f64 = 610e3;
const _: () = assert!(DDC_SPAN_OUT <= 2.0 * FLAT && DDC_SPAN_IN < DDC_SPAN_OUT);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Free,
    Tuning,
    Active,
}

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub index: u8,
    pub center_hz: f64,
    /// Its rate, Hz (768 kHz; narrower when it's the skimmer's own).
    pub rate: f64,
    pub active: bool,
    pub tuning: bool,
    pub views: Vec<u32>,
    pub receivers: Vec<u32>,
    /// The skimmer's bands on it.
    pub skim: Vec<String>,
}

/// Who uses a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum User {
    View(u32),
    Rx(u32),
}

/// What a view or receiver needs: a DDC covering [lo, hi], or none (`want` false).
pub(crate) struct Demand {
    pub user: User,
    pub lo: f64,
    pub hi: f64,
    pub center: f64,
    pub current: Option<u8>,
    pub want: bool,
}

/// Receivers on the HL2's windows: fast convolution, 20 ms blocks at 768 kS/s with 20 ms impulse responses (50 %
/// overlap), 25 Hz bins. (A window at another rate: `receivers::block_sizes`.)
pub const RX_N: usize = 30_720;
pub const RX_L: usize = 15_360;

/// A window in use that hears nothing this long (no marker after its tuning, or no samples since) while the stream
/// otherwise comes is programmed again: a lost marker, or a desync, leaves a DDC's samples dropped until its next
/// marker, and a marker comes only when the DDC is programmed. Its receivers would stay silent, unstarved, for good.
const QUIET: Duration = Duration::from_secs(2);
/// A desync retunes the window at once, but at most this often (the watchdog covers the rest).
const RESYNC_EVERY: Duration = Duration::from_secs(1);
/// The signal scan isn't given a spectrum with more than this share of its samples missing (zeros): one would pull its
/// noise floor down for seconds, and everything would then stand over it. (A datagram or two in a block doesn't show.)
const SCAN_HOLES: f64 = 0.01;

/// How many of samples `a..b` are missing.
fn missing_in(holes: &[(u64, u64)], a: u64, b: u64) -> u64 {
    holes.iter().map(|&(x, y)| y.min(b).saturating_sub(x.max(a))).sum()
}

struct Win {
    center: f64,
    /// Its decimation from 768 kHz: 1, or more on the skimmer's own.
    r2: u16,
    state: State,
    users: Vec<User>,
    /// When it was last programmed, and when its marker or samples last came (or it was programmed).
    tuned_at: Option<Instant>,
    heard: Option<Instant>,
    front: Box<Front>,
}

/// A window's samples and what's made of them, apart from where it's tuned and who is on it: what goes to the thread
/// that works on it (`bank.rs`).
#[derive(Default)]
pub(crate) struct Front {
    ring: Vec<Complex32>,
    /// Sample index (in the DDC's epoch) of ring[0].
    first: u64,
    epoch: Option<Epoch>,
    /// Samples of the epoch that were lost and are zeros (from, to), those a spectrum to come may still have in it.
    holes: Vec<(u64, u64)>,
    /// The front end, while the window has receivers or views zoomed in on it (narrow.rs: their finer spectra are
    /// channels of the same blocks); and the epoch sample its first block starts at.
    fwd: Option<Forward>,
    fwd_start: u64,
    fwd_next: u64,
    /// The blanked front ends, one per blanker setting the window's receivers use.
    nb: Vec<NbChain>,
}

impl Front {
    /// Tuned (or let go): nothing of what it had belongs with what comes.
    fn clear(&mut self) {
        self.ring.clear();
        self.epoch = None;
        self.fwd = None;
        self.nb.clear();
    }

    /// Where its 20 ms blocks count from (None: no front end running), and whether blankers run (whose blocks end
    /// their delay after the window's).
    pub(crate) fn blocks(&self) -> (Option<u64>, bool) {
        (self.fwd.as_ref().map(|_| self.fwd_start), !self.nb.is_empty())
    }

    /// Samples of its DDC lost, zeros in their place (told before `iq` brings them).
    pub(crate) fn missing(&mut self, first: u64, samples: u32) {
        self.holes.retain(|h| h.1 + RX_N.max(N) as u64 > first);
        self.holes.push((first, first + samples as u64));
    }
}

/// A window as its samples are worked on: which, where the DDC really turns (its word's frequency), its decimation,
/// and whether receivers are on it.
#[derive(Clone, Copy)]
pub(crate) struct Tuning {
    pub(crate) index: u8,
    pub(crate) center: f64,
    pub(crate) r2: u16,
    pub(crate) has_rx: bool,
}

/// The plain views' 16k transform and its scratch: one for each thread that works on windows.
pub(crate) struct Kit {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
    power: Vec<f32>,
    norm: f32,
}

impl Kit {
    pub(crate) fn new() -> Kit {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let window = dsp::window::blackman_harris(N);
        let sum: f64 = window.iter().map(|&x| x as f64).sum();
        Kit {
            scratch: vec![Complex32::new(0.0, 0.0); fft.get_inplace_scratch_len()],
            fft,
            window,
            buf: vec![Complex32::new(0.0, 0.0); N],
            power: vec![0.0; N],
            norm: (1.0 / (sum * sum)) as f32,
        }
    }
}

/// What a window's samples feed: its receivers, the views and the skimmer's bands on it, the scan. All there are, or
/// only the window's own (`bank.rs`).
pub(crate) struct Fed<'a> {
    pub(crate) views: &'a mut Views,
    pub(crate) rxs: &'a mut Receivers,
    pub(crate) skim: &'a mut Skimmer,
    pub(crate) scan: &'a mut Scanner,
}

/// A noise blanker on the window's I/Q, and its own forward FFT: block for block in step with the window's (same
/// samples, same block numbers), so a receiver moves between them without a break.
pub(crate) struct NbChain {
    pub(crate) spec: NbSpec,
    pub(crate) nb: Blanker,
    pub(crate) fwd: Forward,
    /// Blanker output still to discard, to line up with the window's blocks.
    pub(crate) skip: usize,
    /// The first block made wholly of samples the blanker has seen: its receivers stay on the window's own blocks
    /// until then.
    pub(crate) ready: u64,
    pub(crate) out: Vec<Complex32>,
}

impl NbChain {
    /// For the window's front end (`fs`, blocks of `l` in FFTs of `n`) started at sample `fwd_start`, its next input
    /// sample being `next`.
    pub(crate) fn new(spec: NbSpec, fs: f64, n: usize, l: usize, fwd_start: u64, next: u64) -> NbChain {
        let nb = Blanker::new(spec.kind, spec.fill, fs, spec.level);
        let mut fwd = Forward::new(fs, n, l);
        // The blanker's first output is input sample next − delay: put it where that sample falls in the
        // window's blocks (zeros before it, in a block already begun), or drop what comes before the first.
        let pos = next as i64 - nb.delay() as i64 - fwd_start as i64;
        // Block b reads samples b·l − (n − l) .. (b + 1)·l of the window's.
        let ready = (next - fwd_start + (n - l) as u64).div_ceil(l as u64);
        let skip = if pos >= 0 {
            let k = pos / l as i64;
            fwd.block = k as u64;
            let z = (pos - k * l as i64) as usize;
            fwd.push(&vec![Complex32::new(0.0, 0.0); z], |_| {});
            0
        } else {
            (-pos) as usize
        };
        NbChain { spec, nb, fwd, skip, ready, out: Vec::new() }
    }

    /// Follow a change of level or fill in place (the same kind of blanker: no restart).
    fn retarget(&mut self, spec: NbSpec) {
        self.nb.set_level(spec.level);
        self.nb.set_fill(spec.fill);
        self.spec = spec;
    }

    /// The window's chains made to match the blankers its receivers want (`want`): one per setting in use; a changed
    /// setting takes over an unused chain of its kind (no restart), a new one starts in step with the window.
    pub(crate) fn sync(
        chains: &mut Vec<NbChain>,
        want: Vec<NbSpec>,
        fs: f64,
        n: usize,
        l: usize,
        fwd_start: u64,
        next: u64,
    ) {
        let mut spare: Vec<NbChain> = Vec::new();
        for c in std::mem::take(chains) {
            if want.contains(&c.spec) { chains.push(c) } else { spare.push(c) }
        }
        for s in want {
            if chains.iter().any(|c| c.spec == s) {
                continue;
            }
            match spare.iter().position(|c| c.nb.kind() == s.kind) {
                Some(k) => {
                    let mut c = spare.swap_remove(k);
                    c.retarget(s);
                    chains.push(c);
                }
                None => chains.push(NbChain::new(s, fs, n, l, fwd_start, next)),
            }
        }
    }
}

/// The views' 16k power (a carrier's power in its bin) to Parseval's (summed over the bins, the mean power): over
/// the window's noise bandwidth in bins.
pub(crate) fn view_parseval() -> f32 {
    let w = dsp::window::blackman_harris(N);
    let sum: f64 = w.iter().map(|&x| x as f64).sum();
    let sum2: f64 = w.iter().map(|&x| (x as f64).powi(2)).sum();
    (sum * sum / (N as f64 * sum2)) as f32
}

pub struct Windows {
    w: Vec<Win>,
    writes: Sender<Write>,
    ppm: f64,
    kit: Kit,
    /// The windows the skimmer is on, its most important band's first.
    held: Vec<u8>,
    /// Its bands by window, for `info`.
    skims: Vec<(u8, String)>,
}

impl Windows {
    pub fn new(writes: Sender<Write>, ppm: f64) -> Windows {
        Windows {
            w: (0..COUNT)
                .map(|_| Win {
                    center: 0.0,
                    r2: 1,
                    state: State::Free,
                    users: vec![],
                    tuned_at: None,
                    heard: None,
                    front: Box::default(),
                })
                .collect(),
            writes,
            ppm,
            kit: Kit::new(),
            held: Vec::new(),
            skims: Vec::new(),
        }
    }

    pub fn center(&self, w: u8) -> f64 {
        self.w[w as usize].center
    }

    pub fn info(&self) -> Vec<WindowInfo> {
        self.w
            .iter()
            .enumerate()
            .map(|(i, w)| WindowInfo {
                index: i as u8,
                center_hz: w.center,
                rate: DDC_RATE / w.r2 as f64,
                active: w.state == State::Active,
                tuning: w.state == State::Tuning,
                views: w.users.iter().filter_map(|u| if let User::View(v) = u { Some(*v) } else { None }).collect(),
                receivers: w.users.iter().filter_map(|u| if let User::Rx(r) = u { Some(*r) } else { None }).collect(),
                skim: self.skims.iter().filter(|s| s.0 == i as u8).map(|s| s.1.clone()).collect(),
            })
            .collect()
    }

    /// A receiver or view could be on it: at the full rate, and it reaches.
    fn covers(&self, i: usize, lo: f64, hi: f64) -> bool {
        self.w[i].r2 == 1 && self.reaches(i, lo, hi)
    }

    fn reaches(&self, i: usize, lo: f64, hi: f64) -> bool {
        let w = &self.w[i];
        let flat = FLAT / w.r2 as f64;
        w.state != State::Free && lo >= w.center - flat && hi <= w.center + flat
    }

    fn tune(&mut self, i: usize, center: f64) {
        self.tune_at(i, center, 1);
    }

    /// Programmed again as it is.
    fn retune(&mut self, i: usize) {
        self.tune_at(i, self.w[i].center, self.w[i].r2);
    }

    fn tune_at(&mut self, i: usize, center: f64, r2: u16) {
        let cfg = DdcCfg { r2, bits: 16, enable: true };
        for c in cfg.commands(i as u8, center, self.ppm) {
            let _ = self.writes.send(c);
        }
        let w = &mut self.w[i];
        w.center = center;
        w.r2 = r2;
        w.state = State::Tuning;
        w.front.clear();
        let now = Instant::now();
        w.tuned_at = Some(now);
        w.heard = Some(now);
    }

    /// The watchdog (each pass of the receive loop): a window in use that has heard nothing for `QUIET` is
    /// programmed again. `hold`: nothing is expected now (transmitting, or the whole stream is down: its restart
    /// retunes every window), so the quiet starts over.
    pub(crate) fn watch(&mut self, now: Instant, hold: bool) {
        for i in 0..self.w.len() {
            let w = &mut self.w[i];
            if w.state == State::Free {
                continue;
            }
            if hold {
                w.heard = Some(now);
                continue;
            }
            let quiet = w.heard.map_or(Duration::ZERO, |h| now.saturating_duration_since(h));
            if quiet > QUIET {
                tracing::warn!(
                    "DDC {i} ({:.3} MHz): {} for {:.1} s: programming it again",
                    w.center / 1e6,
                    if w.state == State::Tuning { "no marker after tuning" } else { "no samples" },
                    quiet.as_secs_f32()
                );
                self.retune(i);
            }
        }
    }

    /// Whether `watch` would do more than note that nothing is expected.
    pub(crate) fn any_quiet(&self, now: Instant) -> bool {
        self.w
            .iter()
            .any(|w| w.state != State::Free && w.heard.is_some_and(|h| now.saturating_duration_since(h) > QUIET))
    }

    /// A DDC's samples stopped matching its marker (the decoder drops them until the next one): retune its window,
    /// for a new marker, if it's in use and tuned.
    pub(crate) fn desync(&mut self, ddc: u8) {
        let Some(w) = self.w.get(ddc as usize) else { return };
        if w.state != State::Active || w.tuned_at.is_some_and(|t| t.elapsed() < RESYNC_EVERY) {
            return;
        }
        tracing::warn!("DDC {ddc} ({:.3} MHz): out of step with its marker: programming it again", w.center / 1e6);
        self.retune(ddc as usize);
    }

    /// A new frequency calibration: every window in use retuned with it.
    pub(crate) fn set_ppm(&mut self, ppm: f64) {
        if ppm != self.ppm {
            self.ppm = ppm;
            self.retune_all();
        }
    }

    /// Program every window in use again (the radio's stream was restarted: it may have been power cycled).
    /// Whether any DDC is placed (tuned, or tuning): its samples should be coming.
    pub(crate) fn any_placed(&self) -> bool {
        self.w.iter().any(|w| w.state != State::Free)
    }

    pub(crate) fn retune_all(&mut self) {
        for i in 0..self.w.len() {
            if self.w[i].state != State::Free {
                self.retune(i);
            }
        }
    }

    fn free(&mut self, i: usize) {
        let _ = self.writes.send((0x30, (i as u32) << 28));
        let w = &mut self.w[i];
        w.state = State::Free;
        w.r2 = 1;
        w.front.clear();
        w.tuned_at = None;
        w.heard = None;
    }

    /// Who goes on which window (and which are starved): in passes, so the order of the demands doesn't matter.
    /// 1. A user on a window that still covers it keeps it. 2. A user another window in use covers joins it.
    /// 3. The rest take a window: their own if nobody else is on it, else a free one, else one nobody is on any
    /// more (a user moved off it this time), else one only the skimmer is on (its last band's first), retuned.
    fn assign(&mut self, demands: &[Demand]) -> Vec<(User, Option<u8>, bool)> {
        for w in self.w.iter_mut() {
            w.users.clear();
        }
        let mut decided: Vec<(User, Option<u8>, bool)> = Vec::new();
        let done = |decided: &Vec<(User, Option<u8>, bool)>, u: User| decided.iter().any(|(x, _, _)| *x == u);
        for d in demands {
            if !d.want {
                decided.push((d.user, None, false));
            } else if let Some(i) = d.current
                && self.covers(i as usize, d.lo, d.hi)
            {
                self.w[i as usize].users.push(d.user);
                decided.push((d.user, Some(i), false));
            }
        }
        for d in demands {
            if done(&decided, d.user) {
                continue;
            }
            if let Some(i) = (0..COUNT).find(|&i| self.covers(i, d.lo, d.hi)) {
                self.w[i].users.push(d.user);
                decided.push((d.user, Some(i as u8), false));
            }
        }
        for d in demands {
            if done(&decided, d.user) {
                continue;
            }
            // (Covered now by one retuned for an earlier demand in this pass?)
            let found = if let Some(i) = (0..COUNT).find(|&i| self.covers(i, d.lo, d.hi)) {
                Some(i)
            } else {
                let free = || (0..COUNT).find(|&i| self.w[i].state == State::Free && self.w[i].users.is_empty());
                // (its own, but for one the skimmer is on too while there's another: the band goes on being heard)
                let held = |i: usize| self.held.contains(&(i as u8));
                let own = d
                    .current
                    .map(|i| i as usize)
                    .filter(|&i| self.w[i].users.is_empty() && !(held(i) && free().is_some()));
                // A window in use until now that nobody is on, and that no user still to be placed calls its own.
                let idle = || {
                    (0..COUNT).find(|&i| {
                        self.w[i].users.is_empty()
                            && !held(i)
                            && !demands
                                .iter()
                                .any(|o| o.current == Some(i as u8) && o.user != d.user && !done(&decided, o.user))
                    })
                };
                let skimmed = || self.held.iter().rev().map(|&i| i as usize).find(|&i| self.w[i].users.is_empty());
                // (none left: a receiver takes one that only views are on; they fall back to the snapshots, which
                // show the band too, where a receiver without a DDC would be silent)
                let views_only = || {
                    matches!(d.user, User::Rx(_))
                        .then(|| (0..COUNT).find(|&i| self.w[i].users.iter().all(|u| matches!(u, User::View(_)))))
                        .flatten()
                };
                let pick = own.or_else(free).or_else(idle).or_else(skimmed).or_else(views_only);
                if let Some(i) = pick {
                    for u in std::mem::take(&mut self.w[i].users) {
                        if let Some(e) = decided.iter_mut().find(|e| e.0 == u) {
                            *e = (u, None, true);
                        }
                    }
                    self.tune(i, d.center);
                }
                pick
            };
            if let Some(i) = found {
                self.w[i].users.push(d.user);
            }
            decided.push((d.user, found.map(|i| i as u8), found.is_none()));
        }
        decided
    }

    /// The skimmer's bands, each on a DDC nobody else needs or one that's there anyway; `ms`: now, since the epoch.
    /// A band that has a DDC is moved only between its channels' cycles: onto one of the operator's that covers it
    /// (its own let go), or, once the operator has left the one it's on, onto one as narrow as it needs. One that has
    /// none, or whose DDC was taken or tuned away, gets one at once if there is one: a later band's, if need be.
    fn place_skims(&mut self, skim: &mut Skimmer, ms: i64) {
        // (one's DDC a moment ago, taken by the operator or tuned away from it)
        for b in 0..skim.bands.len() {
            let (lo, hi) = (skim.bands[b].lo, skim.bands[b].hi);
            if let Some(i) = skim.bands[b].window
                && !self.reaches(i as usize, lo, hi)
            {
                skim.set_window(b, None);
            }
        }
        for b in 0..skim.bands.len() {
            let (lo, hi, center, r2, now) = {
                let s = &skim.bands[b];
                (s.lo, s.hi, s.center(), s.r2, s.window.map(|i| i as usize))
            };
            let theirs = (0..COUNT).find(|&i| !self.w[i].users.is_empty() && self.covers(i, lo, hi));
            if let Some(i) = now {
                if !self.w[i].users.is_empty() {
                    continue;
                }
                if let Some(t) = theirs {
                    // (running already: a few ms' break; one still tuning is waited for)
                    if skim.bands[b].quiet_briefly(ms) && self.w[t].state == State::Active {
                        skim.set_window(b, Some(t as u8));
                    }
                } else if skim.bands[b].quiet(ms)
                    && self.w[i].r2 < r2
                    && !skim.bands.iter().enumerate().any(|(o, s)| o != b && s.window == Some(i as u8))
                {
                    self.tune_at(i, center, r2);
                }
                continue;
            }
            let taken = |w: &Windows, i: usize| !w.w[i].users.is_empty() || skim.on(i as u8);
            let pick =
                theirs.or_else(|| (0..COUNT).find(|&i| skim.on(i as u8) && self.reaches(i, lo, hi))).or_else(|| {
                    let i = (0..COUNT)
                        .find(|&i| self.w[i].state == State::Free)
                        .or_else(|| (0..COUNT).find(|&i| !taken(self, i)))
                        // (the least important band's, if it's after this one and alone on it)
                        .or_else(|| {
                            (b + 1..skim.bands.len())
                                .rev()
                                .filter_map(|o| skim.bands[o].window.map(|i| i as usize))
                                .find(|&i| {
                                    self.w[i].users.is_empty()
                                        && !skim.bands[..b].iter().any(|s| s.window == Some(i as u8))
                                })
                        })?;
                    self.tune_at(i, center, r2);
                    Some(i)
                });
            if let Some(i) = pick {
                for o in b + 1..skim.bands.len() {
                    let (lo, hi) = (skim.bands[o].lo, skim.bands[o].hi);
                    if skim.bands[o].window == Some(i as u8) && !self.reaches(i, lo, hi) {
                        skim.set_window(o, None);
                    }
                }
                skim.set_window(b, Some(i as u8));
            }
        }
        self.held = skim.held();
        self.skims = skim.bands.iter().filter_map(|b| b.window.map(|i| (i, b.spec.key.clone()))).collect();
        for i in 0..COUNT {
            if self.w[i].state != State::Free && self.w[i].users.is_empty() && !self.held.contains(&(i as u8)) {
                self.free(i);
            }
        }
        let info = skim
            .bands
            .iter()
            .map(|b| {
                let w = b.window.map(|i| &self.w[i as usize]);
                SkimBandInfo {
                    key: b.spec.key.clone(),
                    window: b.window,
                    shared: w.is_some_and(|w| !w.users.is_empty()),
                    rate: w.map_or(0.0, |w| DDC_RATE / w.r2 as f64),
                }
            })
            .collect();
        skim.publish(info);
    }

    /// Now and then (every 100 ms): a band whose moment to move has come, or waiting for a DDC.
    pub(crate) fn skim_tick(&mut self, skim: &mut Skimmer, ms: i64) {
        if !skim.bands.is_empty() || !self.held.is_empty() {
            self.place_skims(skim, ms);
        }
    }

    /// Decide every view's source and every receiver's window, then the skimmer's, and keep the DDCs to what they need.
    pub(crate) fn place(&mut self, views: &mut Views, rxs: &mut Receivers, skim: &mut Skimmer, ms: i64) {
        // (receivers first: without a DDC they are silent, a view still has the snapshots)
        let mut demands: Vec<Demand> = rxs.demands();
        demands.extend(views.demands());
        let decided = self.assign(&demands);
        for (u, w, starved) in decided {
            match u {
                User::View(id) => views.set_source(
                    id,
                    match (w, starved) {
                        (Some(i), _) => Src::Ddc(i),
                        (None, true) => Src::Fallback,
                        (None, false) => Src::Snapshot,
                    },
                ),
                User::Rx(id) => rxs.set_window(id, w),
            }
        }
        self.place_skims(skim, ms);
        for i in 0..COUNT {
            let has_rx = self.w[i].users.iter().any(|u| matches!(u, User::Rx(_)));
            if !has_rx {
                self.w[i].front.nb.clear();
                // (kept for the finer spectra zoomed in on it, which read the same blocks)
                if !views.narrow_on(i as u8) && !skim.on(i as u8) {
                    self.w[i].front.fwd = None;
                }
            }
        }
    }

    pub(crate) fn marker(&mut self, ddc: u8, views: &mut Views) {
        let Some(w) = self.w.get_mut(ddc as usize) else { return };
        // (samples are counted from it)
        w.front.holes.clear();
        if w.state == State::Tuning {
            w.state = State::Active;
            w.heard = Some(Instant::now());
            w.front.ring.clear();
            // (the front end starts again on the new tuning's samples, the receivers' and finer spectra's with it)
            w.front.fwd = None;
            views.reset_window(ddc);
        }
    }

    /// Samples of DDC `ddc` lost, zeros in their place (told before `iq` brings them).
    pub(crate) fn missing(&mut self, ddc: u8, first: u64, samples: u32) {
        if let Some(w) = self.w.get_mut(ddc as usize) {
            w.front.missing(first, samples);
        }
    }

    /// Whether window `i`'s samples are being taken.
    pub(crate) fn active(&self, i: u8) -> bool {
        self.w.get(i as usize).is_some_and(|w| w.state == State::Active)
    }

    /// The window `epoch`'s samples are for, if they're to be taken (tuned, and not what was on its way at another
    /// rate): it has heard something now.
    pub(crate) fn takes(&mut self, epoch: &Epoch) -> Option<Tuning> {
        let w = self.w.get_mut(epoch.ddc as usize)?;
        if w.state != State::Active || w.r2 != epoch.cfg.r2 {
            return None;
        }
        w.heard = Some(Instant::now());
        Some(self.tuning(epoch.ddc))
    }

    pub(crate) fn tuning(&self, i: u8) -> Tuning {
        let w = &self.w[i as usize];
        let has_rx = w.users.iter().any(|u| matches!(u, User::Rx(_)));
        Tuning { index: i, center: hl2::proto::tuned_hz(w.center, self.ppm), r2: w.r2, has_rx }
    }

    /// Window `i`'s samples and front end, out to be worked on elsewhere, and back.
    pub(crate) fn take_front(&mut self, i: u8) -> Box<Front> {
        std::mem::take(&mut self.w[i as usize].front)
    }

    pub(crate) fn put_front(&mut self, i: u8, f: Box<Front>) {
        self.w[i as usize].front = f;
    }

    /// A DDC's samples, worked on here and now.
    pub(crate) fn iq(&mut self, epoch: &Epoch, first: u64, data: &[Complex32], fed: &mut Fed) {
        if let Some(t) = self.takes(epoch) {
            self.w[t.index as usize].front.iq(&mut self.kit, &t, epoch, first, data, fed);
        }
    }
}

impl Front {
    /// Receivers, and views zoomed in on the window: one forward FFT per 20 ms block for the window, then each
    /// receiver's channel and each finer spectrum's. Then the plain views' spectra.
    pub(crate) fn iq(
        &mut self,
        kit: &mut Kit,
        t: &Tuning,
        epoch: &Epoch,
        first: u64,
        data: &[Complex32],
        fed: &mut Fed,
    ) {
        let Fed { views, rxs, skim, scan } = fed;
        let (i, center, has_rx, w) = (t.index, t.center, t.has_rx, self);
        let narrow = views.narrow_on(i);
        let skims = skim.on(i);
        // The signal scan reads whichever spectrum the window makes anyway: antenna mW from DDC power (the LNA's gain
        // off, the S-meter's reference on), as the views and the S-meter have it.
        let scanning = scan.on();
        let (scan_gain, now) =
            if scanning { (10f32.powf((rxs.level_db - rxs.lna_db) / 10.0), crate::utc_ms()) } else { (0.0, 0) };
        if has_rx || narrow || skims {
            // (`center`: where the DDC really turns, so channels from two radios' windows agree)
            // (the same 20 ms blocks at any rate)
            let (n, l) = (RX_N / t.r2 as usize, RX_L / t.r2 as usize);
            if w.fwd.is_none() || w.fwd_next != first {
                // New, or samples went missing (the decoder zero-fills losses, so this is a new epoch): restart.
                w.fwd = Some(Forward::new(DDC_RATE / t.r2 as f64, n, l));
                w.fwd_start = first;
                w.nb.clear();
                rxs.restart_window(i);
                skim.restart_window(i);
                views.narrow_restart(i);
            }
            // The blankers: one per setting in use; a changed setting takes over an unused chain of its kind.
            let want = rxs.blankers(i);
            NbChain::sync(&mut w.nb, want, DDC_RATE, RX_N, RX_L, w.fwd_start, first);
            w.fwd_next = first + data.len() as u64;
            let start = w.fwd_start;
            // (R = 50·r2: 2R ADC ticks a sample, TICKS_PER_SAMPLE at r2 = 1)
            let r = 50 * epoch.cfg.r2 as u64;
            let tick0 = epoch.tick;
            let fwd = w.fwd.as_mut().unwrap();
            // Output sample 0 of a block is input sample start + block·l, less the filter's delay.
            let tick = |f: &Forward| tick0 + 2 * r * (start + f.block * l as u64).saturating_sub(((n - l) / 2) as u64);
            let pending: Vec<(NbSpec, u64)> = w.nb.iter().map(|c| (c.spec, c.ready)).collect();
            let lna = 10f32.powf((LNA_REF_DB - rxs.lna_db) / 20.0);
            let mute = rxs.mute;
            let holes = &w.holes;
            // (a block's spectrum is of its l new samples and the n − l before them: zeros too before the front end's
            // first)
            let whole = |f: &Forward| {
                let end = start + (f.block + 1) * l as u64;
                let from = end.saturating_sub(n as u64).max(start);
                let gone = n as u64 - (end - from) + missing_in(holes, from, end);
                gone as f64 <= SCAN_HOLES * n as f64
            };
            fwd.push(data, |f| {
                if scanning && whole(f) {
                    scan.forward(i, center, f, scan_gain, mute, now);
                }
                if has_rx {
                    rxs.block(i, Stream::Raw(&pending), center, f, tick(f));
                }
                if skims {
                    skim.block(i, center, f, tick(f), lna, rxs.mute);
                }
                if narrow {
                    views.narrow_block(i, f, center, tick0 + 2 * r * (start + f.block * RX_L as u64));
                }
            });
            // (While transmitting the blankers hold: their mean stays at the receive level.)
            let hold = rxs.mute;
            for c in &mut w.nb {
                c.nb.process(data, &mut c.out, hold);
                let k = c.skip.min(c.out.len());
                c.skip -= k;
                let (spec, ready) = (c.spec, c.ready);
                c.fwd.push(&c.out[k..], |f| {
                    if f.block >= ready {
                        rxs.block(i, Stream::Blanked(spec), center, f, tick(f))
                    }
                });
            }
        } else {
            w.fwd = None;
            w.nb.clear();
        }
        // Views: overlapping 16k FFTs, only while a view takes them (not one zoomed in: it has its finer spectrum).
        if !views.plain_on(i) {
            w.ring.clear();
            return;
        }
        if w.epoch.map(|e| e.epoch) != Some(epoch.epoch) || w.first + w.ring.len() as u64 != first {
            w.ring.clear();
            w.first = first;
            w.epoch = Some(*epoch);
        }
        w.ring.extend_from_slice(data);
        while w.ring.len() >= N {
            // Sample n of an epoch: tick = marker + 2R·n (R = 50·r2); the FFT's centre sample.
            let r = 50 * epoch.cfg.r2 as u64;
            let tick = epoch.tick + 2 * r * (w.first + N as u64 / 2);
            for ((b, &x), &k) in kit.buf.iter_mut().zip(&w.ring[..N]).zip(&kit.window) {
                *b = x * k;
            }
            kit.fft.process_with_scratch(&mut kit.buf, &mut kit.scratch);
            // fftshift: power[0] is −fs/2.
            let h = N / 2;
            for j in 0..N {
                kit.power[j] = kit.buf[(j + h) % N].norm_sqr() * kit.norm;
            }
            views.add_ddc(i, &kit.power, tick);
            let gone = missing_in(&w.holes, w.first, w.first + N as u64);
            if scanning && gone as f64 <= SCAN_HOLES * N as f64 {
                let fs = DDC_RATE / t.r2 as f64;
                scan.view(i, center, fs, &kit.power, HOP, scan_gain, rxs.mute, now);
            }
            w.ring.drain(..HOP);
            w.first += HOP as u64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsp::nb::{Fill, Kind};

    /// A window whose marker never comes, or whose samples stop, is programmed again; one that hears, or is held
    /// (transmitting, the stream down), isn't. A desync retunes an active window, not more than once a second.
    #[test]
    fn a_window_gone_quiet_is_programmed_again() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut w = Windows::new(tx, 0.0);
        let mut views = Views::default();
        let sent = |rx: &crossbeam_channel::Receiver<Write>| rx.try_iter().count();
        w.tune(3, 14.1e6);
        assert!(sent(&rx) > 0);
        let t0 = Instant::now();
        // No marker: held, nothing; then quiet past QUIET, programmed again (still tuning, the quiet starts over).
        w.watch(t0 + Duration::from_secs(5), true);
        assert_eq!(sent(&rx), 0);
        w.watch(t0 + Duration::from_secs(5) + QUIET + Duration::from_millis(100), false);
        assert!(sent(&rx) > 0, "a window with no marker should be programmed again");
        assert!(w.w[3].state == State::Tuning);
        // The marker comes: active; quiet only after QUIET more.
        w.marker(3, &mut views);
        assert!(w.w[3].state == State::Active);
        let t1 = Instant::now();
        w.watch(t1 + QUIET / 2, false);
        assert_eq!(sent(&rx), 0);
        w.watch(t1 + QUIET + Duration::from_millis(100), false);
        assert!(sent(&rx) > 0, "an active window with no samples should be programmed again");
        // Free windows are left alone.
        w.watch(Instant::now() + Duration::from_secs(60), true);
        sent(&rx);
        w.free(3);
        sent(&rx);
        w.watch(Instant::now() + Duration::from_secs(60), false);
        assert_eq!(sent(&rx), 0);
        // A desync: an active window retunes, but not again within RESYNC_EVERY of its tuning; a tuning one doesn't.
        w.tune(5, 7.1e6);
        sent(&rx);
        w.desync(5);
        assert_eq!(sent(&rx), 0, "tuning: its marker is coming anyway");
        w.marker(5, &mut views);
        w.desync(5);
        assert_eq!(sent(&rx), 0, "just tuned");
        w.w[5].tuned_at = Some(Instant::now() - RESYNC_EVERY - Duration::from_millis(10));
        w.desync(5);
        assert!(sent(&rx) > 0);
        assert!(w.w[5].state == State::Tuning);
    }

    /// A blanker started part way through, on clean input: its blocks are the window's, number for number.
    #[test]
    fn a_blanked_front_end_keeps_step_with_the_window() {
        let mut seed = 1u64;
        let mut u = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        };
        let x: Vec<Complex32> = (0..RX_L * 12).map(|_| Complex32::new(u(), u())).collect();
        for kind in [Kind::Nb, Kind::Nb2] {
            let spec = NbSpec { kind, fill: Fill::Interpolate, level: 50.0 };
            let start = 1_000u64;
            let mut raw = Forward::new(DDC_RATE, RX_N, RX_L);
            let mut want = std::collections::HashMap::new();
            let mut chain: Option<NbChain> = None;
            let mut got = Vec::new();
            // In uneven pieces, the chain joining at the fifth.
            let mut at = 0;
            for (piece, len) in [5_000, 20_000, 7_000, 33_333, 12_345, 40_000, 9_999].iter().cycle().enumerate() {
                if at >= x.len() {
                    break;
                }
                let d = &x[at..(at + len).min(x.len())];
                raw.push(d, |f| {
                    want.insert(f.block, f.spectrum.clone());
                });
                if piece == 4 {
                    chain = Some(NbChain::new(spec, DDC_RATE, RX_N, RX_L, start, start + at as u64));
                }
                if let Some(c) = chain.as_mut() {
                    c.nb.process(d, &mut c.out, false);
                    let k = c.skip.min(c.out.len());
                    c.skip -= k;
                    c.fwd.push(&c.out[k..], |f| got.push((f.block, f.spectrum.clone())));
                }
                at += d.len();
            }
            // From the first block it calls ready, the same.
            let ready = chain.as_ref().unwrap().ready;
            let got: Vec<_> = got.into_iter().filter(|(b, _)| *b >= ready).collect();
            assert!(got.len() >= 3, "{kind:?}: {} blocks", got.len());
            for (b, s) in &got {
                let w = want.get(b).unwrap_or_else(|| panic!("{kind:?}: block {b} not in the window's"));
                let err: f32 = s.iter().zip(w).map(|(a, b)| (a - b).norm_sqr()).sum::<f32>()
                    / w.iter().map(|z| z.norm_sqr()).sum::<f32>();
                assert!(err < 1e-10, "{kind:?}: block {b} differs ({err})");
            }
        }
    }

    fn demand(user: User, at: f64, current: Option<u8>) -> Demand {
        Demand { user, lo: at - 3e3, hi: at + 3e3, center: at, current, want: true }
    }

    fn windows() -> Windows {
        let (tx, _rx) = crossbeam_channel::unbounded();
        Windows::new(tx, 0.0)
    }

    /// A view zoomed in on a window: its finer spectrum the same, bit for bit, whether receivers on the window share
    /// its front end or there are none; the 16k FFTs not run for it (it doesn't take them), and the front end kept for
    /// it when the receivers leave.
    #[test]
    fn a_finer_spectrum_is_the_same_with_receivers_sharing_its_front_end() {
        use crate::{AudioSink, ReceiverSpec, ViewSink, ViewSpec};
        use dsp::demod::{AgcSpeed, Mode};
        let run = |with_rx: bool| -> Vec<f32> {
            let mut w = windows();
            let mut views = Views::default();
            let mut rxs = Receivers::default();
            let notify = Arc::new(tokio::sync::Notify::new());
            let sink = ViewSink::new(notify.clone());
            views.set(
                1,
                ViewSpec {
                    center_hz: 7.1e6,
                    span_hz: 24e3,
                    width_px: 800,
                    line_rate: 10,
                    peak: false,
                    allow_ddc: true,
                },
                sink.clone(),
            );
            w.place(&mut views, &mut rxs, &mut Default::default(), 0);
            if with_rx {
                for (id, hz) in [(2, 7.1e6), (3, 7.105e6)] {
                    let (low_hz, high_hz) = Mode::Lsb.default_passband();
                    let s = ReceiverSpec {
                        freq_hz: hz,
                        mode: Mode::Lsb,
                        low_hz,
                        high_hz,
                        cw_pitch_hz: 600.0,
                        agc: AgcSpeed::Medium,
                        agc_tuning: Default::default(),
                        eq_on: false,
                        eq_graphic: false,
                        eq: vec![],
                        gain_db: 0.0,
                        rate: 48_000,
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
                        othr: None,
                    };
                    rxs.set(id, s, AudioSink::new(notify.clone()));
                    w.place(&mut views, &mut rxs, &mut Default::default(), 0);
                }
            }
            let i = w.info().iter().find(|x| x.tuning).expect("a window").index;
            assert_eq!(w.info().iter().filter(|x| x.tuning).count(), 1, "one window for all");
            w.marker(i, &mut views);
            let e = Epoch { ddc: i, epoch: 1, cfg: DdcCfg { r2: 1, bits: 16, enable: true }, tick: 0 };
            let data: Vec<Complex32> = (0..400_000)
                .map(|n| {
                    Complex32::from_polar(0.01, n as f32 * 0.0123)
                        + Complex32::new(
                            ((n as u64 * 7919) % 211) as f32 * 1e-5,
                            ((n as u64 * 104_729) % 197) as f32 * 1e-5,
                        )
                })
                .collect();
            for (k, c) in data.chunks(630).enumerate() {
                let (skim, scan) = (&mut Default::default(), &mut Default::default());
                w.iq(&e, (k * 630) as u64, c, &mut Fed { views: &mut views, rxs: &mut rxs, skim, scan });
            }
            assert!(views.narrow_on(i) && !views.plain_on(i));
            assert!(w.w[i as usize].front.ring.is_empty(), "no 16k FFTs for a view that doesn't take them");
            if with_rx {
                rxs.remove(2);
                rxs.remove(3);
                w.place(&mut views, &mut rxs, &mut Default::default(), 0);
                assert!(w.w[i as usize].front.fwd.is_some(), "kept for the finer spectrum");
            }
            views.emit_due(Instant::now() + Duration::from_secs(5), 0, &w);
            let l = sink.line.lock().take().expect("a line");
            assert!(l.frames > 0);
            l.db.clone()
        };
        assert_eq!(run(false), run(true));
    }

    /// Every DDC in use; one receiver moves under another's window, and a receiver that had none gets the DDC it
    /// left, whichever order the demands come in.
    #[test]
    fn a_window_given_up_goes_to_a_receiver_waiting_for_one() {
        for flip in [false, true] {
            let mut w = windows();
            let bands: Vec<f64> = (0..COUNT).map(|i| 2e6 + i as f64 * 2e6).collect();
            let mut ds: Vec<Demand> =
                bands.iter().enumerate().map(|(i, &f)| demand(User::Rx(i as u32), f, None)).collect();
            let got = w.assign(&ds);
            assert!(got.iter().all(|(_, win, starved)| win.is_some() && !starved));
            for i in 0..COUNT {
                w.w[i].state = State::Active;
            }
            // An eleventh: none left.
            ds.push(demand(User::Rx(99), 30e6, None));
            let got = w.assign(
                &ds.iter()
                    .map(|d| Demand { current: got.iter().find(|g| g.0 == d.user).and_then(|g| g.1), ..*d })
                    .collect::<Vec<_>>(),
            );
            let late = got.iter().find(|g| g.0 == User::Rx(99)).unwrap();
            assert!(late.1.is_none() && late.2, "no DDC left: starved");
            // Receiver 9 moves next to receiver 0 (its window covers it); 99 should get 9's old window.
            let cur = |u: User| got.iter().find(|g| g.0 == u).and_then(|g| g.1);
            let mut next: Vec<Demand> = ds
                .iter()
                .map(|d| {
                    let at = if d.user == User::Rx(9) { bands[0] + 50e3 } else { d.center };
                    demand(d.user, at, cur(d.user))
                })
                .collect();
            if flip {
                next.reverse();
            }
            let old9 = cur(User::Rx(9)).unwrap();
            let got = w.assign(&next);
            let find = |u: User| got.iter().find(|g| g.0 == u).unwrap().clone();
            assert_eq!(find(User::Rx(9)).1, cur(User::Rx(0)), "9 joins 0's window");
            assert_eq!(find(User::Rx(99)).1, Some(old9), "99 gets the window 9 left (flip {flip})");
            assert!(!find(User::Rx(99)).2);
            assert!((w.w[old9 as usize].center - 30e6).abs() < 1.0, "retuned to it");
            // Nobody else moved.
            for i in 0..9u32 {
                assert_eq!(find(User::Rx(i)).1, cur(User::Rx(i)));
            }
        }
    }

    /// A receiver that moves off its window keeps it (retuned) when nobody else is on it: no needless swap.
    #[test]
    fn a_receiver_takes_a_window_only_views_are_on() {
        let mut w = windows();
        let ds: Vec<Demand> = (0..COUNT).map(|i| demand(User::View(i as u32), 2e6 + i as f64 * 2e6, None)).collect();
        let got = w.assign(&ds);
        assert!(got.iter().all(|g| g.1.is_some()), "ten views, ten DDCs");
        for i in 0..COUNT {
            w.w[i].state = State::Active;
        }
        let mut ds2: Vec<Demand> = vec![demand(User::Rx(7), 30e6, None)];
        ds2.extend(ds.iter().map(|d| Demand { current: got.iter().find(|g| g.0 == d.user).and_then(|g| g.1), ..*d }));
        let got = w.assign(&ds2);
        let rx = got.iter().find(|g| g.0 == User::Rx(7)).unwrap();
        assert!(rx.1.is_some() && !rx.2, "the receiver has a DDC: {rx:?}");
        let fell: Vec<_> = got.iter().filter(|g| matches!(g.0, User::View(_)) && g.1.is_none()).collect();
        assert_eq!(fell.len(), 1, "one view back on the snapshots: {got:?}");
        assert!(fell[0].2, "shown as the fallback");
    }

    #[test]
    fn a_receiver_moving_alone_keeps_its_window() {
        let mut w = windows();
        let got = w.assign(&[demand(User::Rx(1), 7.1e6, None), demand(User::Rx(2), 14.2e6, None)]);
        let at = |u: User| got.iter().find(|g| g.0 == u).unwrap().1.unwrap();
        let (w1, w2) = (at(User::Rx(1)), at(User::Rx(2)));
        for i in 0..COUNT {
            if w.w[i].state == State::Tuning {
                w.w[i].state = State::Active;
            }
        }
        let got = w.assign(&[demand(User::Rx(1), 21.2e6, Some(w1)), demand(User::Rx(2), 14.2e6, Some(w2))]);
        // (Results come in the order decided, not the order asked.)
        let find = |u: User| got.iter().find(|g| g.0 == u).unwrap().1;
        assert_eq!(find(User::Rx(1)), Some(w1));
        assert_eq!(find(User::Rx(2)), Some(w2));
        assert!((w.w[w1 as usize].center - 21.2e6).abs() < 1.0);
    }

    // ---- the skimmer's bands

    use crate::skim::{BandSpec, ChanSpec, SkimSink, SkimSpec};

    /// 2026-12-12 12:00:00 UTC: every cycle's start; and a moment between FT8's cycles.
    const BUSY: i64 = 1_797_076_800_000;
    const QUIET_MS: i64 = BUSY + 14_600;

    fn skimmer(bands: &[f64]) -> (Skimmer, Arc<SkimSink>) {
        let sink = SkimSink::new(Arc::new(tokio::sync::Notify::new()));
        let mut s = Skimmer::default();
        s.set(skims(bands), sink.clone(), true);
        (s, sink)
    }
    fn skims(bands: &[f64]) -> SkimSpec {
        let band = |(i, &f): (usize, &f64)| BandSpec {
            key: format!("{:.0}", f / 1e6),
            chans: vec![ChanSpec {
                id: i as u16,
                center_hz: f,
                half_hz: 1700.0,
                rate: 4000,
                period_ms: 15_000,
                busy_ms: 14_400,
            }],
        };
        SkimSpec { bands: bands.iter().enumerate().map(band).collect(), open_filters: false }
    }
    /// The operator's part of `place`, then the skimmer's (every DDC tuned at once).
    fn go(w: &mut Windows, ds: &mut [Demand], skim: &mut Skimmer, ms: i64) -> Vec<(User, Option<u8>, bool)> {
        let got = w.assign(ds);
        for d in ds.iter_mut() {
            d.current = got.iter().find(|g| g.0 == d.user).and_then(|g| g.1);
        }
        w.place_skims(skim, ms);
        for x in &mut w.w {
            if x.state == State::Tuning {
                x.state = State::Active;
            }
        }
        got
    }
    fn at(s: &Skimmer, b: usize) -> Option<u8> {
        s.bands[b].window
    }

    /// Free DDCs only, each as narrow as it needs; never one of the operator's; the last bands wait.
    #[test]
    fn the_skimmer_takes_only_free_ddcs() {
        let mut w = windows();
        let mut ds: Vec<Demand> = (0..7)
            .map(|i| demand(if i < 4 { User::Rx(i) } else { User::View(i) }, 1e6 + i as f64 * 1e6, None))
            .collect();
        let (mut s, sink) = skimmer(&[14.07e6, 18.1e6, 21.07e6, 24.9e6, 28.07e6]);
        let got = go(&mut w, &mut ds, &mut s, BUSY);
        assert!(got.iter().all(|g| g.1.is_some() && !g.2));
        assert!(
            (0..3).all(|b| at(&s, b).is_some()) && (3..5).all(|b| at(&s, b).is_none()),
            "three free: the first three bands"
        );
        assert!((0..3).all(|b| w.w[at(&s, b).unwrap() as usize].r2 == 16));
        let info = sink.info.lock().clone();
        assert_eq!(
            info.iter().map(|i| (i.key.as_str(), i.window.is_some(), i.shared, i.rate)).collect::<Vec<_>>()[2..4],
            [("21", true, false, 48e3), ("25", false, false, 0.0)]
        );
        // The operator lets one go: the next band has it, without waiting for a moment.
        ds.pop();
        go(&mut w, &mut ds, &mut s, BUSY);
        assert!(at(&s, 3).is_some() && at(&s, 4).is_none());
    }

    /// The operator needs one with none free: the skimmer's last band gives its own up, then the one before it;
    /// receivers and views alike, and before a view loses one to a receiver.
    #[test]
    fn the_skimmer_gives_its_ddcs_up_last_band_first() {
        let mut w = windows();
        let bands: Vec<f64> = (0..9).map(|i| 5e6 + i as f64 * 2e6).collect();
        let (mut s, _k) = skimmer(&bands);
        let mut ds = vec![demand(User::View(100), 1e6, None)];
        go(&mut w, &mut ds, &mut s, BUSY);
        assert!((0..9).all(|b| at(&s, b).is_some()), "all ten in use");
        let was: Vec<_> = (0..9).map(|b| at(&s, b)).collect();
        for (k, u) in [User::View(101), User::Rx(1), User::View(102)].into_iter().enumerate() {
            ds.push(demand(u, 30e6 + k as f64 * 1e6, None));
            let got = go(&mut w, &mut ds, &mut s, BUSY);
            assert!(got.iter().all(|g| g.1.is_some() && !g.2), "the operator's all have one: {got:?}");
            let i = got.iter().find(|g| g.0 == u).unwrap().1.unwrap();
            assert_eq!(Some(i), was[8 - k], "the last band's");
            assert_eq!(w.w[i as usize].r2, 1, "at the full rate");
            for b in 0..9 {
                assert_eq!(at(&s, b), if b >= 8 - k { None } else { was[b] }, "the rest where they were");
            }
        }
    }

    /// A DDC of the operator's that covers a band: the band moves onto it between cycles, its own let go; the
    /// operator gone, it stays until the next moment, then takes a narrow one again (the same DDC, retuned).
    #[test]
    fn the_skimmer_shares_the_operators_ddc() {
        let mut w = windows();
        let (mut s, sink) = skimmer(&[14.075e6]);
        let mut ds = vec![];
        go(&mut w, &mut ds, &mut s, BUSY);
        let own = at(&s, 0).unwrap();
        ds.push(demand(User::Rx(1), 14.2e6, None));
        let rx = go(&mut w, &mut ds, &mut s, BUSY)[0].1.unwrap();
        assert_ne!(rx, own, "a receiver is never put on a narrow one");
        assert_eq!(at(&s, 0), Some(own), "mid-cycle: not moved");
        w.skim_tick(&mut s, QUIET_MS);
        assert_eq!(at(&s, 0), Some(rx));
        assert!(w.w[own as usize].state == State::Free, "its own let go");
        assert!(sink.info.lock()[0].shared && sink.info.lock()[0].rate == DDC_RATE);
        // A receiver is heard on it just the same; it goes: the band is heard on.
        ds.clear();
        go(&mut w, &mut ds, &mut s, BUSY);
        assert_eq!((at(&s, 0), w.w[rx as usize].r2), (Some(rx), 1));
        assert!(!sink.info.lock()[0].shared);
        // (and the operator back on the band meanwhile has that one)
        ds.push(demand(User::View(5), 14.1e6, None));
        assert_eq!(go(&mut w, &mut ds, &mut s, BUSY)[0].1, Some(rx));
        ds.clear();
        go(&mut w, &mut ds, &mut s, BUSY);
        w.skim_tick(&mut s, QUIET_MS);
        assert_eq!((at(&s, 0), w.w[rx as usize].r2), (Some(rx), 16));
        assert_eq!(w.info().iter().filter(|i| i.active || i.tuning).count(), 1);
    }

    /// The operator tunes away from a band the skimmer shares: with a DDC free, the operator takes that, and the band
    /// goes on where it is; with none, it's retuned under the band, which waits (or takes a later band's).
    #[test]
    fn the_operator_tuning_away_leaves_the_band_heard() {
        let mut w = windows();
        let (mut s, _k) = skimmer(&[14.075e6, 7.075e6]);
        let mut ds = vec![demand(User::Rx(1), 14.2e6, None)];
        go(&mut w, &mut ds, &mut s, BUSY);
        let shared = at(&s, 0).unwrap();
        assert_eq!(ds[0].current, Some(shared));
        ds[0] = demand(User::Rx(1), 21.2e6, Some(shared));
        go(&mut w, &mut ds, &mut s, BUSY);
        assert_ne!(ds[0].current, Some(shared));
        assert_eq!(at(&s, 0), Some(shared));
        // Every DDC in use, back on 20 m, then away.
        ds[0] = demand(User::Rx(1), 14.2e6, ds[0].current);
        ds.extend((0..8).map(|i| demand(User::Rx(10 + i), 1e6 + 0.7e6 * i as f64, None)));
        go(&mut w, &mut ds, &mut s, BUSY);
        assert_eq!(ds[0].current, Some(shared));
        let last = at(&s, 1);
        assert!(last.is_some());
        ds[0] = demand(User::Rx(1), 21.2e6, Some(shared));
        let got = go(&mut w, &mut ds, &mut s, BUSY);
        assert!(got.iter().all(|g| g.1.is_some()));
        assert_eq!(at(&s, 0).is_some() as u32 + at(&s, 1).is_some() as u32, 1);
        assert!(at(&s, 0).is_some(), "the first band is the one heard");
    }

    /// Whatever the operator does, no two bands that don't fit together are on one DDC, and every one that has a DDC is
    /// covered by it; the operator is never without one the skimmer has.
    #[test]
    fn nothing_the_operator_does_confuses_it() {
        let mut seed = 7u64;
        let mut r = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let all: Vec<f64> = (0..10).map(|i| 2e6 + i as f64 * 2.9e6).collect();
        let mut w = windows();
        let (mut s, sink) = skimmer(&all);
        let mut ds: Vec<Demand> = vec![];
        for step in 0..20_000 {
            match r(6) {
                0 if ds.len() < 14 => {
                    let id = 100 + step as u32;
                    ds.push(demand(
                        if r(2) == 0 { User::Rx(id) } else { User::View(id) },
                        1e6 + r(300) as f64 * 1e5,
                        None,
                    ))
                }
                1 if !ds.is_empty() => drop(ds.remove(r(ds.len() as u64) as usize)),
                2 | 3 if !ds.is_empty() => {
                    let k = r(ds.len() as u64) as usize;
                    ds[k] = demand(ds[k].user, 1e6 + r(300) as f64 * 1e5, ds[k].current);
                }
                4 if r(10) == 0 => {
                    let n = r(11) as usize;
                    let from = r(10) as usize;
                    let some: Vec<f64> = (0..n).map(|i| all[(from + i) % 10]).collect();
                    s.set(skims(&some), sink.clone(), true);
                }
                _ => {}
            }
            let ms = BUSY + r(120_000) as i64;
            ds.sort_by_key(|d| matches!(d.user, User::View(_)));
            let got = go(&mut w, &mut ds, &mut s, ms);
            let starved = got.iter().any(|g| g.2);
            for (b, x) in s.bands.iter().enumerate() {
                let Some(i) = x.window else {
                    assert!(w.w.iter().all(|x| x.state != State::Free), "step {step}: band {b} waits with a DDC free");
                    continue;
                };
                assert!(w.reaches(i as usize, x.lo, x.hi), "step {step}: band {b} isn't on its DDC");
                assert!(
                    !starved || !w.w[i as usize].users.is_empty(),
                    "step {step}: the operator has none, the skimmer its own"
                );
            }
            for d in &ds {
                if let Some(i) = d.current {
                    assert!(w.covers(i as usize, d.lo, d.hi), "step {step}: the operator's, not covered");
                }
            }
            // A band waits only while no later band has one of its own.
            let first = s.bands.iter().position(|b| b.window.is_none()).unwrap_or(99);
            assert!(
                s.bands.iter().skip(first).all(|b| b.window.is_none_or(|i| !w.w[i as usize].users.is_empty())),
                "step {step}: a later band before an earlier one"
            );
            assert!(
                w.w.iter().enumerate().all(|(i, x)| x.state == State::Free || !x.users.is_empty() || s.on(i as u8)),
                "step {step}: a DDC nobody is on"
            );
        }
    }
}
