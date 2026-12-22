//! The receive state (windows, receivers, views, skimmer, signal scan) and the threads its work is shared out to.
//!
//! The DDC windows need nothing of each other: each has its samples, its front end's transforms, and the receivers,
//! views and skimmer bands on it. So each one's work goes, whole, to a worker thread, and comes back: `iq` keeps a
//! window's samples until they end a block, then hands the window out with everything on it, moved, not shared, so
//! nothing is locked. What comes for a window while it's out waits for it. Whatever else is done with the state (a
//! receiver set, a window retuned) is done with it all at home: `home` has everything worked on and back first, so
//! it sees what it would if the work were done as the samples came.
//!
//! A hand-over costs two threads a wake-up, so there are no more than the work needs: one a block a window. And a
//! worker that has just worked has its transforms' tables at hand, where one woken now and then fetches them anew (the
//! same work spread over four threads took a third more processor time than on one): so the first worker has it all,
//! and the next only what would wait behind `QUEUE_S` of work.
//!
//! With one processor, and in tests that say so, the work is done in `iq`.

use crate::receivers::Receivers;
use crate::sigscan::Scanner;
use crate::skim::Skimmer;
use crate::views::Views;
use crate::windows::{COUNT, DDC_RATE, Fed, Front, Kit, RX_L, Tuning, WindowInfo, Windows};
use crossbeam_channel::{Receiver as Rx, Sender as Tx};
use hl2::stream::Epoch;
use num_complex::Complex32;
use std::time::{Duration, Instant};

/// A window's samples are handed out when they end one of its front end's 20 ms blocks: there's little to do before.
/// With no front end (its plain spectra alone) that's as good a time as any; with blankers, whose blocks end a little
/// later, this often, s.
const FINE_S: f64 = 0.005;
/// Samples waiting for a window that's out, s: past this it's waited for (and the datagrams queue behind it).
const WAIT_S: f64 = 0.1;
/// A view's line waits for its window to come back at most this long.
const LINE_WAIT: Duration = Duration::from_millis(10);
/// Work a worker may have before a window more goes to the next one, s.
const QUEUE_S: f64 = 0.003;
/// Workers at most: a radio's windows in use are seldom more.
const WORKERS: usize = 4;

/// All of the receive state.
pub(crate) struct State {
    pub(crate) windows: Windows,
    pub(crate) views: Views,
    pub(crate) rxs: Receivers,
    pub(crate) skim: Skimmer,
    pub(crate) scan: Scanner,
}

impl State {
    /// Every view, receiver and skimmer band on the window it needs.
    pub(crate) fn place(&mut self, ms: i64) {
        self.windows.place(&mut self.views, &mut self.rxs, &mut self.skim, ms);
    }

    /// Every frequency listened to, for the automatic receive filters.
    pub(crate) fn freqs(&self) -> Vec<f64> {
        let mut f = self.rxs.freqs();
        f.extend(self.skim.filter_freqs());
        f
    }

    fn iq(&mut self, epoch: &Epoch, first: u64, data: &[Complex32]) {
        let State { windows, views, rxs, skim, scan } = self;
        windows.iq(epoch, first, data, &mut Fed { views, rxs, skim, scan });
    }
}

/// What came for a window, in order.
enum Item {
    /// Samples: their epoch, the first one's number in it, and how many (their values in `Work::data`).
    Iq(Epoch, u64, usize),
    /// Samples to come that are zeros for lost ones: the first, and how many.
    Missing(u64, u32),
}

/// A window's work: what came for it.
#[derive(Default)]
struct Work {
    items: Vec<Item>,
    data: Vec<Complex32>,
}

/// A window out, with all that's on it.
struct Job {
    t: Tuning,
    work: Work,
    front: Box<Front>,
    views: Views,
    rxs: Receivers,
    skim: (Vec<usize>, Skimmer),
    scan: Scanner,
    /// Which worker has it, how long it was expected to take, and how long it took, s.
    worker: usize,
    expected: f64,
    took: f64,
}

impl Job {
    fn run(&mut self, kit: &mut Kit) {
        let Job { t, work, front, views, rxs, skim, scan, .. } = self;
        let began = Instant::now();
        let mut fed = Fed { views, rxs, skim: &mut skim.1, scan };
        let mut at = 0;
        for i in &work.items {
            match *i {
                Item::Iq(epoch, first, n) => {
                    front.iq(kit, t, &epoch, first, &work.data[at..at + n], &mut fed);
                    at += n;
                }
                Item::Missing(first, samples) => front.missing(first, samples),
            }
        }
        work.items.clear();
        work.data.clear();
        self.took = began.elapsed().as_secs_f64();
    }
}

/// A worker that panics takes the program with it (as in a release build any thread does): its window would never
/// come back.
struct Whole;

impl Drop for Whole {
    fn drop(&mut self) {
        if std::thread::panicking() {
            std::process::abort();
        }
    }
}

/// The worker threads (they end when it goes).
struct Pool {
    workers: Vec<Worker>,
    done: Rx<Job>,
}

struct Worker {
    jobs: Tx<Job>,
    /// How many windows it has, and how long they're expected to take, s.
    has: usize,
    owes: f64,
}

impl Pool {
    fn new(n: usize) -> std::io::Result<Pool> {
        let (back, done) = crossbeam_channel::unbounded();
        let mut workers = Vec::new();
        for i in 0..n {
            let (jobs, work) = crossbeam_channel::unbounded::<Job>();
            let back = back.clone();
            let spawned = std::thread::Builder::new().name(format!("hl2-win{i}")).spawn(move || {
                let _whole = Whole;
                dsp::flush_denormals();
                let mut kit = Kit::new();
                for mut j in work {
                    j.run(&mut kit);
                    if back.send(j).is_err() {
                        break;
                    }
                }
            });
            match spawned {
                Ok(_) => workers.push(Worker { jobs, has: 0, owes: 0.0 }),
                Err(e) if i == 0 => return Err(e),
                Err(e) => {
                    tracing::warn!("receive: {i} worker threads, not {n}: {e}");
                    break;
                }
            }
        }
        Ok(Pool { workers, done })
    }

    /// The first worker with little enough to do, else the one with the least.
    fn pick(&self) -> usize {
        let least = || (0..self.workers.len()).min_by(|&a, &b| self.workers[a].owes.total_cmp(&self.workers[b].owes));
        self.workers.iter().position(|w| w.has == 0 || w.owes <= QUEUE_S).or_else(least).unwrap_or(0)
    }

    fn send(&mut self, job: Job) {
        let w = &mut self.workers[job.worker];
        w.has += 1;
        w.owes += job.expected;
        w.jobs.send(job).expect("the receive workers run as long as their bank");
    }

    fn came_back(&mut self, job: &Job) {
        let w = &mut self.workers[job.worker];
        w.has -= 1;
        w.owes = if w.has == 0 { 0.0 } else { w.owes - job.expected };
    }
}

/// A window's place in the bank.
#[derive(Default)]
struct Place {
    /// What waits for it, and whether that's to be worked on now.
    wait: Work,
    ready: bool,
    out: bool,
    /// (while it's out) views are on it.
    viewed: bool,
    /// Where its blocks count from, and whether blankers run, as last seen.
    start: u64,
    fine: bool,
    /// How long its work has been taking (more or less the last few times' most), s.
    cost: f64,
}

pub(crate) struct Bank {
    state: State,
    pool: Option<Pool>,
    at: [Place; COUNT],
}

impl Bank {
    /// Worked on by threads of its own, one fewer than there are processors (the caller's is the other).
    pub(crate) fn threaded(state: State) -> Bank {
        let n = std::thread::available_parallelism().map_or(1, |n| n.get());
        Bank::with_workers(state, (n - 1).min(WORKERS))
    }

    /// `n`: how many worker threads (0: the work is done in `iq`).
    pub(crate) fn with_workers(state: State, n: usize) -> Bank {
        let pool = (n > 0).then(|| Pool::new(n)).and_then(|p| {
            p.map_err(|e| tracing::warn!("receive: no worker threads ({e}): the receivers run on the radio's own")).ok()
        });
        Bank { state, pool, at: Default::default() }
    }

    /// The state, whole: everything that came is worked on, and every window back.
    pub(crate) fn home(&mut self) -> &mut State {
        loop {
            for i in 0..COUNT {
                if self.at[i].out || self.at[i].wait.items.is_empty() {
                } else if self.at[i].ready {
                    self.hand_out(i);
                } else {
                    self.here(i);
                }
            }
            if !self.at.iter().any(|p| p.out) {
                return &mut self.state;
            }
            // (then what waited for a window that was out)
            self.bring_back();
        }
    }

    /// A DDC's samples, for its window (if they're to be taken).
    pub(crate) fn iq(&mut self, epoch: &Epoch, first: u64, data: &[Complex32]) {
        if self.pool.is_none() {
            return self.state.iq(epoch, first, data);
        }
        // (who tunes the windows and who is on them is never out: only `home` changes it)
        let Some(t) = self.state.windows.takes(epoch) else { return };
        let i = t.index as usize;
        let p = &mut self.at[i];
        p.wait.items.push(Item::Iq(*epoch, first, data.len()));
        p.wait.data.extend_from_slice(data);
        let l = (RX_L / t.r2 as usize) as u64;
        let block = |n: u64| n.saturating_sub(p.start) / l;
        let s = p.wait.data.len() as f64 * t.r2 as f64 / DDC_RATE;
        p.ready |= block(first + data.len() as u64) > block(first) || (p.fine && s >= FINE_S);
        if !p.ready {
            return;
        }
        self.collect();
        if self.at[i].out && s > WAIT_S {
            self.bring_back();
        }
        if !self.at[i].out {
            self.hand_out(i);
        }
    }

    /// Samples of DDC `ddc` that are to come were lost: zeros.
    pub(crate) fn missing(&mut self, ddc: u8, first: u64, samples: u32) {
        // (told of samples that aren't taken: nothing to mark, and the next marker starts the count again)
        if !self.state.windows.active(ddc) {
        } else if self.pool.is_some() {
            self.at[ddc as usize].wait.items.push(Item::Missing(first, samples));
        } else {
            self.state.windows.missing(ddc, first, samples);
        }
    }

    pub(crate) fn marker(&mut self, ddc: u8) {
        let s = self.home();
        s.windows.marker(ddc, &mut s.views);
    }

    pub(crate) fn desync(&mut self, ddc: u8) {
        self.home().windows.desync(ddc);
    }

    /// A full-band spectrum, for the views on them (never out: only those on a DDC are).
    pub(crate) fn snapshot(&mut self, power: &[f32], tick: u64) {
        self.state.views.add_snapshot(power, tick);
    }

    /// The LNA's gain and the level's trim, as the views have them.
    pub(crate) fn view_gain(&self) -> (i8, f32) {
        (self.state.views.lna_db, self.state.views.level_trim_db)
    }

    /// The views' lines that are due, once the windows that views are on are back.
    pub(crate) fn emit_due(&mut self, now: Instant, snap_tick: u64) {
        if !self.state.views.due(now) {
            return;
        }
        self.collect();
        if self.at.iter().any(|p| p.out && p.viewed) {
            if !self.state.views.due(now.checked_sub(LINE_WAIT).unwrap_or(now)) {
                return;
            }
            self.bring_back();
        }
        self.state.views.emit_due(now, snap_tick, &self.state.windows);
    }

    /// `Windows::watch`.
    pub(crate) fn watch(&mut self, now: Instant, hold: bool) {
        // (it only touches a window's samples when it programs it again)
        if !hold && self.state.windows.any_quiet(now) {
            self.home();
        }
        self.state.windows.watch(now, hold);
    }

    pub(crate) fn any_placed(&self) -> bool {
        self.state.windows.any_placed()
    }

    pub(crate) fn info(&self) -> Vec<WindowInfo> {
        self.state.windows.info()
    }

    /// Window `i` (home) to a worker, with what waits for it.
    fn hand_out(&mut self, i: usize) {
        let Some(pool) = &mut self.pool else { return };
        let (w, s, p) = (i as u8, &mut self.state, &mut self.at[i]);
        let job = Job {
            t: s.windows.tuning(w),
            work: std::mem::take(&mut p.wait),
            front: s.windows.take_front(w),
            views: s.views.take_window(w),
            rxs: s.rxs.take_window(w),
            skim: s.skim.take_window(w),
            scan: s.scan.take_window(w),
            worker: pool.pick(),
            expected: p.cost,
            took: 0.0,
        };
        p.out = true;
        p.ready = false;
        p.viewed = !job.views.is_empty();
        pool.send(job);
    }

    /// What waits for window `i` (home) worked on here: less than a block, not worth waking a worker for.
    fn here(&mut self, i: usize) {
        let mut work = std::mem::take(&mut self.at[i].wait);
        let mut at = 0;
        for item in work.items.drain(..) {
            match item {
                Item::Iq(epoch, first, n) => {
                    self.state.iq(&epoch, first, &work.data[at..at + n]);
                    at += n;
                }
                Item::Missing(first, samples) => self.state.windows.missing(i as u8, first, samples),
            }
        }
        work.data.clear();
        self.at[i].wait = work;
    }

    fn back(&mut self, j: Job) {
        if let Some(p) = &mut self.pool {
            p.came_back(&j);
        }
        let (i, s) = (j.t.index, &mut self.state);
        let p = &mut self.at[i as usize];
        p.out = false;
        let (start, fine) = j.front.blocks();
        p.start = start.unwrap_or(p.start);
        p.fine = fine;
        p.cost = j.took.max(p.cost * 0.9);
        // (its buffers again, if nothing came meanwhile)
        if p.wait.items.is_empty() {
            p.wait = j.work;
        }
        s.windows.put_front(i, j.front);
        s.views.put_window(j.views);
        s.rxs.put_window(j.rxs);
        s.skim.put_window(j.skim.0, j.skim.1);
        s.scan.put_window(j.scan);
    }

    /// Those done with, back.
    fn collect(&mut self) {
        while let Some(j) = self.pool.as_ref().and_then(|p| p.done.try_recv().ok()) {
            self.back(j);
        }
    }

    /// Every window that's out, waited for.
    fn bring_back(&mut self) {
        while self.at.iter().any(|p| p.out) {
            let Some(p) = &self.pool else { return };
            let j = p.done.recv().expect("the receive workers run as long as their bank");
            self.back(j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::golden::{hash_frame, spec};
    use crate::receivers::{AudioSink, NbSpec};
    use crate::skim::{BandSpec, ChanSpec, SkimSink, SkimSpec};
    use crate::{ViewSink, ViewSpec};
    use dsp::demod::Mode;
    use hl2::proto::DdcCfg;
    use std::sync::Arc;
    use tokio::sync::Notify;

    fn state() -> State {
        let (tx, _rx) = crossbeam_channel::unbounded();
        State {
            windows: Windows::new(tx, 0.0),
            views: Default::default(),
            rxs: Default::default(),
            skim: Default::default(),
            scan: Default::default(),
        }
    }

    fn view(center_hz: f64, span_hz: f64) -> ViewSpec {
        ViewSpec { center_hz, span_hz, width_px: 800, line_rate: 30, peak: false, allow_ddc: true }
    }

    /// Markers for the windows being tuned, each a new epoch counted from its own first sample.
    fn mark(bank: &mut Bank, now: &mut [Option<(Epoch, u64)>; COUNT], n: &mut u8) {
        for w in bank.info() {
            if w.tuning {
                *n += 1;
                bank.marker(w.index);
                let r2 = (DDC_RATE / w.rate).round() as u16;
                let cfg = DdcCfg { r2, bits: 16, enable: true };
                let tick = 1_000_000 * *n as u64;
                now[w.index as usize] = Some((Epoch { ddc: w.index, epoch: *n, cfg, tick }, 0));
            } else if !w.active {
                now[w.index as usize] = None;
            }
        }
    }

    /// Four windows, receivers (blankers too), views and a skimmed band on them, with receivers coming, going and
    /// moving, the gain and the mute changing and samples lost on the way: what every receiver and the skimmer put
    /// out, hashed; and the views' lines counted.
    fn run(workers: usize) -> (Vec<(u64, usize)>, (u64, usize), Vec<usize>) {
        dsp::flush_denormals();
        let mut bank = Bank::with_workers(state(), workers);
        let notify = Arc::new(Notify::new());
        let nb = Some(NbSpec { kind: dsp::nb::Kind::Nb, fill: dsp::nb::Fill::Zero, level: 0.5 });
        let list = [
            spec(3.72e6, Mode::Lsb, 48_000),
            spec(7.103e6, Mode::Lsb, 12_000),
            crate::ReceiverSpec { nb, ..spec(7.15e6, Mode::Am, 48_000) },
            spec(14.2e6, Mode::Usb, 24_000),
        ];
        let sinks: Vec<_> = list.iter().map(|_| AudioSink::new(notify.clone())).collect();
        let vs: Vec<_> = (0..3).map(|_| ViewSink::new(notify.clone())).collect();
        let sk = SkimSink::new(notify.clone());
        let s = bank.home();
        s.rxs.lna_db = 20.0;
        for (i, (x, k)) in list.iter().zip(&sinks).enumerate() {
            s.rxs.set(i as u32, x.clone(), k.clone());
        }
        s.views.set(1, view(3.7e6, 45e3), vs[0].clone());
        s.views.set(2, view(7.1e6, 500e3), vs[1].clone());
        s.views.set(3, view(28.2e6, 500e3), vs[2].clone());
        let chan = ChanSpec { id: 1, center_hz: 10.1375e6, half_hz: 1700.0, rate: 4000, period_ms: 0, busy_ms: 0 };
        let bands = vec![BandSpec { key: "30".into(), chans: vec![chan] }];
        s.skim.set(SkimSpec { bands, open_filters: false }, sk.clone(), true);
        s.place(0);
        let (mut now, mut n) = ([None; COUNT], 0);
        mark(&mut bank, &mut now, &mut n);
        assert_eq!(now.iter().flatten().count(), 5, "{:?}", bank.info());
        let mut seed = 5u32;
        let noise: Vec<Complex32> = (0..100_000)
            .map(|_| {
                let mut u = || {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    seed as f32 / u32::MAX as f32 - 0.5
                };
                Complex32::new(u(), u()) * 1e-2
            })
            .collect();
        let mut hashes = vec![(0xcbf2_9ce4_8422_2325u64, 0); list.len()];
        let mut skimmed = (0xcbf2_9ce4_8422_2325u64, 0);
        let mut lines = vec![0; vs.len()];
        let t0 = Instant::now();
        const STEPS: usize = 1200;
        for step in 0..=STEPS {
            // A millisecond or so of every window (640 samples at the full rate).
            for (e, first) in now.iter_mut().flatten() {
                let len = 640 / e.cfg.r2 as usize;
                let from = (*first as usize * 7 + e.ddc as usize * 1000) % (noise.len() - len);
                if step % 100 == 57 {
                    bank.missing(e.ddc, *first, 40);
                }
                bank.iq(e, *first, &noise[from..from + len]);
                *first += len as u64;
            }
            match step {
                200 => bank.home().rxs.lna_db = 26.0,
                300 => {
                    let mut x = list[0].clone();
                    x.freq_hz += 1500.0;
                    bank.home().rxs.set(0, x, sinks[0].clone());
                }
                // (to another band: a window tuned anew)
                400 => bank.home().rxs.set(3, spec(21.2e6, Mode::Usb, 24_000), sinks[3].clone()),
                500 => bank.home().rxs.mute = true,
                600 => bank.home().rxs.mute = false,
                700 => bank.home().rxs.remove(1),
                800 => bank.home().rxs.set(1, list[1].clone(), sinks[1].clone()),
                STEPS => {
                    bank.home();
                }
                _ => {}
            }
            if step % 100 == 0 && step < STEPS {
                bank.home().place(0);
                mark(&mut bank, &mut now, &mut n);
            }
            bank.emit_due(t0 + Duration::from_micros(833 * step as u64), 0);
            for (v, l) in vs.iter().zip(&mut lines) {
                *l += v.line.lock().take().is_some() as usize;
            }
            for (k, h) in sinks.iter().zip(&mut hashes) {
                for f in k.frames.lock().drain(..) {
                    hash_frame(&mut h.0, &f);
                    h.1 += 1;
                }
            }
            for f in sk.frames.lock().drain(..) {
                skimmed.1 += 1;
                for b in f.iq.iter().flat_map(|z| [z.re.to_bits(), z.im.to_bits()]).chain([f.tick as u32, f.gap as u32])
                {
                    skimmed.0 = (skimmed.0 ^ b as u64).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
        (hashes, skimmed, lines)
    }

    #[test]
    fn worked_on_by_threads_it_is_bit_for_bit_the_same() {
        let (rx, skim, lines) = run(0);
        assert!(rx.iter().all(|h| h.1 > 30) && skim.1 >= 8, "{rx:?} {skim:?}");
        assert!(lines.iter().all(|&l| l >= 20), "{lines:?}");
        for n in [1, 3] {
            let (r, s, l) = run(n);
            assert_eq!((&r, s), (&rx, skim), "{n} workers");
            assert!(l.iter().all(|&l| l >= 20), "{n} workers: lines {l:?}");
        }
    }

    /// A window's samples go to a worker as they end a block, no sooner and no later, and the caller doesn't wait.
    #[test]
    fn handed_out_once_a_block() {
        let mut bank = Bank::with_workers(state(), 1);
        let sink = AudioSink::new(Arc::new(Notify::new()));
        bank.home().rxs.set(1, spec(7.1e6, Mode::Lsb, 48_000), sink.clone());
        bank.home().place(0);
        let (mut now, mut n) = ([None; COUNT], 0);
        mark(&mut bank, &mut now, &mut n);
        let (e, _) = now.iter().flatten().next().copied().unwrap();
        let x = vec![Complex32::new(1e-3, 0.0); 512];
        for k in 0..300u64 {
            bank.iq(&e, k * 512, &x);
            let p = &bank.at[e.ddc as usize];
            let done = (k + 1) * 512;
            let waits = p.wait.data.len() as u64;
            assert!(p.out || waits == done % RX_L as u64 || waits == done, "{waits} wait of {done}");
            while bank.at[e.ddc as usize].out {
                std::thread::sleep(Duration::from_micros(100));
                bank.collect();
            }
        }
        assert_eq!(sink.frames.lock().len(), 10, "20 ms each, all there without `home`");
    }

    /// The first worker gets the work until it has enough; then the next.
    #[test]
    fn work_stays_together_until_it_would_wait() {
        let (_back, done) = crossbeam_channel::unbounded();
        let worker = |has, owes| Worker { jobs: crossbeam_channel::unbounded().0, has, owes };
        let pool = |w: [(usize, f64); 3]| Pool { workers: w.map(|(h, o)| worker(h, o)).into(), done: done.clone() };
        assert_eq!(pool([(0, 0.0), (0, 0.0), (0, 0.0)]).pick(), 0);
        assert_eq!(pool([(2, QUEUE_S * 0.9), (0, 0.0), (0, 0.0)]).pick(), 0, "a short wait: the same one");
        assert_eq!(pool([(1, QUEUE_S * 1.1), (0, 0.0), (0, 0.0)]).pick(), 1);
        assert_eq!(pool([(1, 0.02), (1, 0.005), (1, 0.006)]).pick(), 1, "all busy: the least so");
    }
}
