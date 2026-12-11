//! DDC windows: the radio's ten DDCs, given out to zoomed views. A view whose span is ~600 kHz or less is moved
//! to a DDC (768 kS/s, flat over ±307 kHz) centred on it, or shares one that already covers it; wider views (with
//! hysteresis to 700 kHz) and views that find no free DDC use the snapshots.

use crate::Write;
use crate::receivers::{NbSpec, Receivers, Stream};
use crate::views::{Src, Views};
use dsp::fastconv::Forward;
use dsp::nb::Blanker;
use crossbeam_channel::Sender;
use hl2::proto::DdcCfg;
use hl2::stream::Epoch;
use num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const COUNT: usize = 10;
pub const RATE: f64 = 768e3;
pub const N: usize = 16_384;
const HOP: usize = N / 2;
/// The flat part of a DDC's band, each side of its centre.
pub const FLAT: f64 = 0.4 * RATE;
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
    pub active: bool,
    pub tuning: bool,
    pub views: Vec<u32>,
    pub receivers: Vec<u32>,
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

/// Receivers: fast convolution, 20 ms blocks at 768 kS/s with 20 ms impulse responses (50 % overlap), 25 Hz bins.
pub const RX_N: usize = 30_720;
pub const RX_L: usize = 15_360;

/// A window in use that hears nothing this long (no marker after its tuning, or no samples since) while the stream
/// otherwise comes is programmed again: a lost marker, or a desync, leaves a DDC's samples dropped until its next
/// marker, and a marker comes only when the DDC is programmed. Its receivers would stay silent, unstarved, for good.
const QUIET: Duration = Duration::from_secs(2);
/// A desync retunes the window at once, but at most this often (the watchdog covers the rest).
const RESYNC_EVERY: Duration = Duration::from_secs(1);

struct Win {
    center: f64,
    state: State,
    ring: Vec<Complex32>,
    /// Sample index (in the DDC's epoch) of ring[0].
    first: u64,
    epoch: Option<Epoch>,
    users: Vec<User>,
    /// The front end, while the window has receivers or views zoomed in on it (narrow.rs: their finer spectra are
    /// channels of the same blocks); and the epoch sample its first block starts at.
    fwd: Option<Forward>,
    fwd_start: u64,
    fwd_next: u64,
    /// The blanked front ends, one per blanker setting the window's receivers use.
    nb: Vec<NbChain>,
    /// When it was last programmed, and when its marker or samples last came (or it was programmed).
    tuned_at: Option<Instant>,
    heard: Option<Instant>,
}

/// A noise blanker on the window's I/Q, and its own forward FFT: block for block in step with the window's (same
/// samples, same block numbers), so a receiver moves between them without a break.
struct NbChain {
    spec: NbSpec,
    nb: Blanker,
    fwd: Forward,
    /// Blanker output still to discard, to line up with the window's blocks.
    skip: usize,
    /// The first block made wholly of samples the blanker has seen: its receivers stay on the window's own blocks
    /// until then.
    ready: u64,
    out: Vec<Complex32>,
}

impl NbChain {
    /// For the window's front end started at sample `fwd_start`, its next input sample being `next`.
    fn new(spec: NbSpec, fwd_start: u64, next: u64) -> NbChain {
        let nb = Blanker::new(spec.kind, spec.fill, RATE, spec.level);
        let mut fwd = Forward::new(RATE, RX_N, RX_L);
        // The blanker's first output is input sample next − delay: put it where that sample falls in the
        // window's blocks (zeros before it, in a block already begun), or drop what comes before the first.
        let pos = next as i64 - nb.delay() as i64 - fwd_start as i64;
        // Block b reads samples b·l − (n − l) .. (b + 1)·l of the window's.
        let ready = (next - fwd_start + (RX_N - RX_L) as u64).div_ceil(RX_L as u64);
        let skip = if pos >= 0 {
            let k = pos / RX_L as i64;
            fwd.block = k as u64;
            let z = (pos - k * RX_L as i64) as usize;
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
}

pub struct Windows {
    w: Vec<Win>,
    writes: Sender<Write>,
    ppm: f64,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
    power: Vec<f32>,
    norm: f32,
}

impl Windows {
    pub fn new(writes: Sender<Write>, ppm: f64) -> Windows {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let window = dsp::window::blackman_harris(N);
        let sum: f64 = window.iter().map(|&x| x as f64).sum();
        Windows {
            w: (0..COUNT)
                .map(|_| Win {
                    center: 0.0,
                    state: State::Free,
                    ring: Vec::new(),
                    first: 0,
                    epoch: None,
                    users: vec![],
                    fwd: None,
                    fwd_start: 0,
                    fwd_next: 0,
                    nb: Vec::new(),
                    tuned_at: None,
                    heard: None,
                })
                .collect(),
            writes,
            ppm,
            scratch: vec![Complex32::new(0.0, 0.0); fft.get_inplace_scratch_len()],
            fft,
            window,
            buf: vec![Complex32::new(0.0, 0.0); N],
            power: vec![0.0; N],
            norm: (1.0 / (sum * sum)) as f32,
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
                active: w.state == State::Active,
                tuning: w.state == State::Tuning,
                views: w.users.iter().filter_map(|u| if let User::View(v) = u { Some(*v) } else { None }).collect(),
                receivers: w.users.iter().filter_map(|u| if let User::Rx(r) = u { Some(*r) } else { None }).collect(),
            })
            .collect()
    }

    fn covers(&self, i: usize, lo: f64, hi: f64) -> bool {
        let w = &self.w[i];
        w.state != State::Free && lo >= w.center - FLAT && hi <= w.center + FLAT
    }

    fn tune(&mut self, i: usize, center: f64) {
        let cfg = DdcCfg { r2: 1, bits: 16, enable: true };
        for c in cfg.commands(i as u8, center, self.ppm) {
            let _ = self.writes.send(c);
        }
        let w = &mut self.w[i];
        w.center = center;
        w.state = State::Tuning;
        w.ring.clear();
        w.epoch = None;
        w.fwd = None;
        w.nb.clear();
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
                let c = w.center;
                self.tune(i, c);
            }
        }
    }

    /// A DDC's samples stopped matching its marker (the decoder drops them until the next one): retune its window,
    /// for a new marker, if it's in use and tuned.
    pub(crate) fn desync(&mut self, ddc: u8) {
        let Some(w) = self.w.get(ddc as usize) else { return };
        if w.state != State::Active || w.tuned_at.is_some_and(|t| t.elapsed() < RESYNC_EVERY) {
            return;
        }
        tracing::warn!("DDC {ddc} ({:.3} MHz): out of step with its marker: programming it again", w.center / 1e6);
        let c = w.center;
        self.tune(ddc as usize, c);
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
                let c = self.w[i].center;
                self.tune(i, c);
            }
        }
    }

    fn free(&mut self, i: usize) {
        let _ = self.writes.send((0x30, (i as u32) << 28));
        let w = &mut self.w[i];
        w.state = State::Free;
        w.ring.clear();
        w.epoch = None;
        w.fwd = None;
        w.nb.clear();
        w.tuned_at = None;
        w.heard = None;
    }

    /// Who goes on which window (and which are starved): in passes, so the order of the demands doesn't matter.
    /// 1. A user on a window that still covers it keeps it. 2. A user another window in use covers joins it.
    /// 3. The rest take a window: their own if nobody else is on it, else a free one, else one nobody is on any
    /// more (a user moved off it this time), retuned.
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
                let own = d.current.map(|i| i as usize).filter(|&i| self.w[i].users.is_empty());
                let free = || (0..COUNT).find(|&i| self.w[i].state == State::Free && self.w[i].users.is_empty());
                // A window in use until now that nobody is on, and that no user still to be placed calls its own.
                let idle = || {
                    (0..COUNT).find(|&i| {
                        self.w[i].users.is_empty()
                            && !demands.iter().any(|o| o.current == Some(i as u8) && o.user != d.user && !done(&decided, o.user))
                    })
                };
                // (none left: a receiver takes one that only views are on; they fall back to the snapshots, which
                // show the band too, where a receiver without a DDC would be silent)
                let views_only = || {
                    matches!(d.user, User::Rx(_)).then(|| (0..COUNT).find(|&i| self.w[i].users.iter().all(|u| matches!(u, User::View(_))))).flatten()
                };
                let pick = own.or_else(free).or_else(idle).or_else(views_only);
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

    /// Decide every view's source and every receiver's window, and keep the DDCs to what they need.
    pub(crate) fn place(&mut self, views: &mut Views, rxs: &mut Receivers) {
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
        for i in 0..COUNT {
            if self.w[i].state != State::Free && self.w[i].users.is_empty() {
                self.free(i);
            }
            let has_rx = self.w[i].users.iter().any(|u| matches!(u, User::Rx(_)));
            if !has_rx {
                self.w[i].nb.clear();
                // (kept for the finer spectra zoomed in on it, which read the same blocks)
                if !views.narrow_on(i as u8) {
                    self.w[i].fwd = None;
                }
            }
        }
    }

    pub(crate) fn marker(&mut self, ddc: u8, views: &mut Views) {
        let Some(w) = self.w.get_mut(ddc as usize) else { return };
        if w.state == State::Tuning {
            w.state = State::Active;
            w.heard = Some(Instant::now());
            w.ring.clear();
            // (the front end starts again on the new tuning's samples, the receivers' and finer spectra's with it)
            w.fwd = None;
            views.reset_window(ddc);
        }
    }

    pub(crate) fn iq(&mut self, epoch: &Epoch, first: u64, data: &[Complex32], views: &mut Views, rxs: &mut Receivers) {
        let i = epoch.ddc as usize;
        if i >= COUNT || self.w[i].state != State::Active {
            return;
        }
        self.w[i].heard = Some(Instant::now());
        // Receivers, and views zoomed in on the window: one forward FFT per 20 ms block for the window, then each
        // receiver's channel and each finer spectrum's.
        let has_rx = self.w[i].users.iter().any(|u| matches!(u, User::Rx(_)));
        let narrow = views.narrow_on(i as u8);
        if has_rx || narrow {
            let center = self.w[i].center;
            let w = &mut self.w[i];
            if w.fwd.is_none() || w.fwd_next != first {
                // New, or samples went missing (the decoder zero-fills losses, so this is a new epoch): restart.
                w.fwd = Some(Forward::new(RATE, RX_N, RX_L));
                w.fwd_start = first;
                w.nb.clear();
                rxs.restart_window(i as u8);
                views.narrow_restart(i as u8);
            }
            // The blankers: one per setting in use; a changed setting takes over an unused chain of its kind.
            let want = rxs.blankers(i as u8);
            let mut spare: Vec<NbChain> = Vec::new();
            for c in std::mem::take(&mut w.nb) {
                if want.contains(&c.spec) { w.nb.push(c) } else { spare.push(c) }
            }
            for s in want {
                if w.nb.iter().any(|c| c.spec == s) {
                    continue;
                }
                match spare.iter().position(|c| c.nb.kind() == s.kind) {
                    Some(k) => {
                        let mut c = spare.swap_remove(k);
                        c.retarget(s);
                        w.nb.push(c);
                    }
                    None => w.nb.push(NbChain::new(s, w.fwd_start, first)),
                }
            }
            w.fwd_next = first + data.len() as u64;
            let start = w.fwd_start;
            let r = 50 * epoch.cfg.r2 as u64;
            let tick0 = epoch.tick;
            let fwd = w.fwd.as_mut().unwrap();
            // Output sample 0 of a block is input sample start + block·l, less the filter's delay.
            let tick = |f: &Forward| tick0 + 2 * r * (start + f.block * RX_L as u64).saturating_sub(((RX_N - RX_L) / 2) as u64);
            let pending: Vec<(NbSpec, u64)> = w.nb.iter().map(|c| (c.spec, c.ready)).collect();
            fwd.push(data, |f| {
                if has_rx {
                    rxs.block(i as u8, Stream::Raw(&pending), center, f, tick(f));
                }
                if narrow {
                    views.narrow_block(i as u8, f, center, tick0 + 2 * r * (start + f.block * RX_L as u64));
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
                        rxs.block(i as u8, Stream::Blanked(spec), center, f, tick(f))
                    }
                });
            }
        } else {
            self.w[i].fwd = None;
            self.w[i].nb.clear();
        }
        // Views: overlapping 16k FFTs, only while a view takes them (not one zoomed in: it has its finer spectrum).
        if !views.plain_on(i as u8) {
            self.w[i].ring.clear();
            return;
        }
        {
            let w = &mut self.w[i];
            if w.epoch.map(|e| e.epoch) != Some(epoch.epoch) || w.first + w.ring.len() as u64 != first {
                w.ring.clear();
                w.first = first;
                w.epoch = Some(*epoch);
            }
            w.ring.extend_from_slice(data);
        }
        while self.w[i].ring.len() >= N {
            let (tick, ring) = {
                let w = &self.w[i];
                // Sample n of an epoch: tick = marker + 2R·n (R = 50·r2); the FFT's centre sample.
                let r = 50 * epoch.cfg.r2 as u64;
                (epoch.tick + 2 * r * (w.first + N as u64 / 2), &w.ring[..N])
            };
            for ((b, &x), &k) in self.buf.iter_mut().zip(ring).zip(&self.window) {
                *b = x * k;
            }
            self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
            // fftshift: power[0] is −fs/2.
            let h = N / 2;
            for j in 0..N {
                self.power[j] = self.buf[(j + h) % N].norm_sqr() * self.norm;
            }
            views.add_ddc(i as u8, &self.power, tick);
            let w = &mut self.w[i];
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
            let mut raw = Forward::new(RATE, RX_N, RX_L);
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
                    chain = Some(NbChain::new(spec, start, start + at as u64));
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
                let err: f32 = s.iter().zip(w).map(|(a, b)| (a - b).norm_sqr()).sum::<f32>() / w.iter().map(|z| z.norm_sqr()).sum::<f32>();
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
            views.set(1, ViewSpec { center_hz: 7.1e6, span_hz: 24e3, width_px: 800, line_rate: 10, peak: false, allow_ddc: true }, sink.clone());
            w.place(&mut views, &mut rxs);
            if with_rx {
                for (id, hz) in [(2, 7.1e6), (3, 7.105e6)] {
                    let (low_hz, high_hz) = Mode::Lsb.default_passband();
                    let s = ReceiverSpec {
                        freq_hz: hz, mode: Mode::Lsb, low_hz, high_hz, cw_pitch_hz: 600.0, agc: AgcSpeed::Medium,
                        agc_tuning: Default::default(), eq_on: false, eq_graphic: false, eq: vec![], gain_db: 0.0,
                        rate: 48_000, nr: None, raw: false, squelch: None, squelch_hang_s: 0.5, nb: None, notches: vec![],
                        anf: false, apf: None, sam_sideband: 0, binaural: false, ctcss_hz: 0.0, cw_decode: false,
                    };
                    rxs.set(id, s, AudioSink::new(notify.clone()));
                    w.place(&mut views, &mut rxs);
                }
            }
            let i = w.info().iter().find(|x| x.tuning).expect("a window").index;
            assert_eq!(w.info().iter().filter(|x| x.tuning).count(), 1, "one window for all");
            w.marker(i, &mut views);
            let e = Epoch { ddc: i, epoch: 1, cfg: DdcCfg { r2: 1, bits: 16, enable: true }, tick: 0 };
            let data: Vec<Complex32> = (0..400_000)
                .map(|n| Complex32::from_polar(0.01, n as f32 * 0.0123) + Complex32::new(((n as u64 * 7919) % 211) as f32 * 1e-5, ((n as u64 * 104_729) % 197) as f32 * 1e-5))
                .collect();
            for (k, c) in data.chunks(630).enumerate() {
                w.iq(&e, (k * 630) as u64, c, &mut views, &mut rxs);
            }
            assert!(views.narrow_on(i) && !views.plain_on(i));
            assert!(w.w[i as usize].ring.is_empty(), "no 16k FFTs for a view that doesn't take them");
            if with_rx {
                rxs.remove(2);
                rxs.remove(3);
                w.place(&mut views, &mut rxs);
                assert!(w.w[i as usize].fwd.is_some(), "kept for the finer spectrum");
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
            let mut ds: Vec<Demand> = bands.iter().enumerate().map(|(i, &f)| demand(User::Rx(i as u32), f, None)).collect();
            let got = w.assign(&ds);
            assert!(got.iter().all(|(_, win, starved)| win.is_some() && !starved));
            for i in 0..COUNT {
                w.w[i].state = State::Active;
            }
            // An eleventh: none left.
            ds.push(demand(User::Rx(99), 30e6, None));
            let got = w.assign(&ds.iter().map(|d| Demand { current: got.iter().find(|g| g.0 == d.user).and_then(|g| g.1), ..*d }).collect::<Vec<_>>());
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
}
