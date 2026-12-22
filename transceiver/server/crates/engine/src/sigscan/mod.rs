//! Signal scan: voice, AM, carriers and wideband noise found in what the radio's DDCs already cover, for the page's
//! voice spots and QRM markers.
//!
//! It takes no DDC and runs no transform of its own: it reads the spectra the DDC windows already make (`windows.rs`)
//! — the receivers' forward transform (30,720 points every 20 ms, 25 Hz bins at any rate) where a window has
//! receivers, the skimmer or a zoomed view, else the plain views' 16k transform (46.9 Hz bins) — and only over each
//! window's flat part. The forward transform is unwindowed: a Hann window is applied to its bins (three a bin), and
//! only every other block is read (they overlap by half, so those cover every sample once). Each window's cells
//! (50 Hz, or the 16k's bins) are summed into frames of 80 ms, antenna-referred (the LNA's gain taken off, the
//! S-meter's reference added); each cell's floor is followed by minimum statistics and then taken across ±10 kHz;
//! once a second the last 4 s of frames are searched (`detect`) and the results kept (`track`), then given to every
//! page that asked. The radio's receive thread only sums the spectra into frames; the rest is done on a thread of its
//! own (`Scanner::threaded`), so a search never holds up the radio's datagrams. The page decides what to show: its band plan's phone segments, the least SNR, the QRM gate and
//! the lifetime.

pub mod detect;
pub mod synth;
pub mod track;

pub use detect::{Detection, Kind};
pub use track::Signal;

use detect::{WINDOW_MS, quantile};
use dsp::fastconv::Forward;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Notify;

/// A frame's length, s.
const FRAME_S: f64 = 0.08;
/// The floor: each cell's power smoothed so (per frame), its minimum over sub-windows of this many frames, the last
/// `SUBS` of them.
const SMOOTH: f32 = 0.6;
const SUB_FRAMES: usize = 31;
const SUBS: usize = 4;
/// ...then across frequency (`across`).
const BLOCK_HZ: f64 = 500.0;
const ACROSS_HZ: f64 = 10_000.0;
const ACROSS_Q: f32 = 0.4;
const FIT_DB: f64 = 1.5;
/// After our own transmission (receivers muted), frames from this long after are used again.
const AFTER_TX_MS: i64 = 400;
/// A window whose spectra stopped this long ago is no longer covered.
const STALE_MS: i64 = 1500;
/// A range is searched once it has this much of a window.
const MIN_SPAN_MS: i64 = 2500;
/// The search's frames waiting at most (three windows' for 5 s or so).
const BACKLOG: usize = 200;
/// The flat part of a window: this share of its rate either side of its centre.
const FLAT: f64 = 0.4;

/// The last report, for every page that asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub signals: Vec<Signal>,
    /// The ranges searched (Hz on the air).
    pub covered: Vec<(f64, f64)>,
    pub now_ms: i64,
}

pub struct ScanSink {
    pub report: Mutex<Option<Arc<Report>>>,
    pub seq: AtomicU64,
    pub notify: Arc<Notify>,
    /// Where its page wants voice looked for (Hz on the air: the amateur bands); empty: everywhere. Read at each
    /// search: the scan looks for voice within every page's.
    pub bands: Mutex<Vec<(f64, f64)>>,
}

impl ScanSink {
    pub fn new(notify: Arc<Notify>) -> Arc<ScanSink> {
        Arc::new(ScanSink { report: Mutex::new(None), seq: AtomicU64::new(0), notify, bands: Mutex::new(Vec::new()) })
    }
}

/// Whether voice at `hz` is looked for: within one of the bands, or anywhere when a page asks for everywhere.
fn voice_wanted(bands: &Option<Vec<(f64, f64)>>, hz: f64) -> bool {
    bands.as_ref().is_none_or(|b| b.iter().any(|&(lo, hi)| (lo..=hi).contains(&hz)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Src {
    /// The receivers' forward transform: unscaled, natural order.
    Forward,
    /// The plain views' 16k transform: power, fftshifted, normalised to a carrier's power.
    View,
}

/// The floor's bias: minimum statistics read low by this much (linear), by source (the frames' degrees of freedom
/// differ). Measured on noise (`tests::the_floor_is_the_noise`).
fn floor_bias(src: Src) -> f32 {
    match src {
        Src::Forward => 2.1,
        Src::View => 2.0,
    }
}

/// A window's cells, as one tuning of it has them. `id`: a new one each time they start again.
struct Cells {
    id: u64,
    w: u8,
    center: f64,
    fs: f64,
    src: Src,
    cell_hz: f64,
    /// Cell 0's middle, Hz on the air.
    f0: f64,
    ncell: usize,
    started_ms: i64,
}

/// The receive thread's share of a window: its spectra summed into frames.
struct Sum {
    cells: Arc<Cells>,
    /// Forward: the signed bin cell 0 starts at (two bins a cell); View: the index into the power (one).
    first: i64,
    /// Power to antenna-referred mW: the transform's own scale (Parseval: summed over the bins, the mean power).
    scale: f32,
    acc: Vec<f32>,
    acc_obs: u32,
    acc_samples: usize,
    frame_samples: usize,
    last_ms: i64,
    skip_until: i64,
}

impl Sum {
    #[allow(clippy::too_many_arguments)]
    fn new(id: u64, w: u8, center: f64, fs: f64, src: Src, n: usize, now: i64, view_norm: f32) -> Sum {
        let bin = fs / n as f64;
        let (cell_hz, first, ncell, scale) = match src {
            Src::Forward => {
                // (Hann: Σw² = 3n/8; Parseval: |X|² summed over the bins is n·Σ|x·w|²)
                let b = ((FLAT * fs / bin).floor() as i64) & !1;
                (2.0 * bin, -b, b as usize, 8.0 / (3.0 * (n as f32) * (n as f32)))
            }
            Src::View => {
                let b = (FLAT * fs / bin).floor() as i64;
                (bin, n as i64 / 2 - b, 2 * b as usize, view_norm)
            }
        };
        let off0 = match src {
            Src::Forward => (first as f64 + 0.5) * bin,
            Src::View => (first - n as i64 / 2) as f64 * bin,
        };
        Sum {
            cells: Arc::new(Cells { id, w, center, fs, src, cell_hz, f0: center + off0, ncell, started_ms: now }),
            first,
            scale,
            acc: vec![0.0; ncell],
            acc_obs: 0,
            acc_samples: 0,
            frame_samples: (FRAME_S * fs).round() as usize,
            last_ms: now,
            skip_until: now,
        }
    }

    fn same(&self, center: f64, fs: f64, src: Src) -> bool {
        self.cells.center == center && self.cells.fs == fs && self.cells.src == src
    }

    /// One block's power added: a frame, when that fills one. `gain`: to antenna-referred mW. `samples`: the input it
    /// covers.
    fn add(&mut self, now: i64, gain: f32, samples: usize, mut power_of: impl FnMut(usize) -> f32) -> Option<Msg> {
        self.last_ms = now;
        if now < self.skip_until {
            return Some(Msg::Alive { id: self.cells.id, now });
        }
        let g = gain * self.scale;
        for (c, a) in self.acc.iter_mut().enumerate() {
            *a += power_of(c) * g;
        }
        self.acc_obs += 1;
        self.acc_samples += samples;
        if self.acc_samples < self.frame_samples {
            return None;
        }
        let inv = 1.0 / self.acc_obs as f32;
        let power = self.acc.iter().map(|a| a * inv).collect();
        self.clear();
        Some(Msg::Frame { cells: self.cells.clone(), now, power })
    }

    /// Our transmission: what's half added is dropped, and nothing taken until a while after.
    fn mute(&mut self, now: i64) -> Msg {
        self.clear();
        self.skip_until = now + AFTER_TX_MS;
        self.last_ms = now;
        Msg::Alive { id: self.cells.id, now }
    }

    fn clear(&mut self) {
        self.acc.iter_mut().for_each(|a| *a = 0.0);
        self.acc_obs = 0;
        self.acc_samples = 0;
    }
}

/// From the receive thread to the search.
enum Msg {
    /// A window's frame: each cell's mean power, antenna-referred mW.
    Frame { cells: Arc<Cells>, now: i64, power: Vec<f32> },
    /// A window still covered, though nothing is taken from it now (transmitting).
    Alive { id: u64, now: i64 },
    /// The pages that ask now.
    Sinks(Vec<Arc<ScanSink>>),
    /// A search, if one is due.
    Tick(i64),
}

/// The search's share of a window: its last frames, and its floor.
struct Range {
    cells: Arc<Cells>,
    frames: VecDeque<(i64, Vec<f32>)>,
    ps: Vec<f32>,
    cur_min: Vec<f32>,
    mins: VecDeque<Vec<f32>>,
    sub_frames: usize,
    last_ms: i64,
}

impl Range {
    fn new(cells: Arc<Cells>, now: i64) -> Range {
        let n = cells.ncell;
        Range {
            cells,
            frames: VecDeque::new(),
            ps: vec![0.0; n],
            cur_min: vec![f32::INFINITY; n],
            mins: VecDeque::new(),
            sub_frames: 0,
            last_ms: now,
        }
    }

    fn covered(&self) -> (f64, f64) {
        let c = &self.cells;
        (c.f0 - c.cell_hz / 2.0, c.f0 + (c.ncell as f64 - 0.5) * c.cell_hz)
    }

    fn frame(&mut self, now: i64, f: Vec<f32>) {
        self.last_ms = now;
        let new = self.sub_frames == 0 && self.mins.is_empty() && self.frames.is_empty();
        for ((ps, min), &p) in self.ps.iter_mut().zip(&mut self.cur_min).zip(&f) {
            // (minimum statistics on the smoothed power)
            *ps = if new { p } else { SMOOTH * *ps + (1.0 - SMOOTH) * p };
            *min = min.min(*ps);
        }
        self.sub_frames += 1;
        if self.sub_frames >= SUB_FRAMES {
            self.mins.push_back(std::mem::replace(&mut self.cur_min, self.ps.clone()));
            if self.mins.len() > SUBS {
                self.mins.pop_front();
            }
            self.sub_frames = 0;
        }
        self.frames.push_back((now, f));
        while self.frames.front().is_some_and(|(t, _)| now - t > WINDOW_MS) {
            self.frames.pop_front();
        }
    }

    /// The floor per cell, dBm: each cell's minimum statistic, then across frequency.
    fn floor(&self) -> Vec<f32> {
        let bias = floor_bias(self.cells.src);
        let raw: Vec<f32> = (0..self.cells.ncell)
            .map(|c| {
                let m = self.mins.iter().map(|v| v[c]).fold(self.cur_min[c], f32::min);
                detect::db(m * bias)
            })
            .collect();
        across(&raw, self.cells.cell_hz)
    }

    fn search(&self, now: i64) -> Option<Vec<Detection>> {
        let c = &self.cells;
        let first = self.frames.front()?.0;
        if now - c.started_ms < MIN_SPAN_MS || self.frames.len() < 12 || now - first < MIN_SPAN_MS - 500 {
            return None;
        }
        let floor = self.floor();
        let frames: Vec<&[f32]> = self.frames.iter().map(|(_, f)| f.as_slice()).collect();
        Some(detect::detect(&detect::Input { frames: &frames, floor: &floor, f0: c.f0, cell_hz: c.cell_hz }))
    }
}

/// The floor across frequency: each `BLOCK_HZ` block's median (a carrier in it doesn't count), then for each block a
/// line fitted to the blocks within ±`ACROSS_HZ` that are noise — first the lower `ACROSS_Q` of them, then those
/// within `FIT_DB` over the line, twice — so a slope (a filter's skirt) is followed and busy channels or a wideband
/// signal don't lift it; between blocks' middles by interpolation.
pub(crate) fn across(raw: &[f32], cell_hz: f64) -> Vec<f32> {
    let n = raw.len();
    let per = ((BLOCK_HZ / cell_hz).round() as usize).max(1);
    let nb = n.div_ceil(per);
    let med: Vec<f32> = (0..nb)
        .map(|b| {
            let mut v = raw[b * per..((b + 1) * per).min(n)].to_vec();
            quantile(&mut v, 0.5)
        })
        .collect();
    let k = (ACROSS_HZ / (per as f64 * cell_hz)).round() as usize;
    let q: Vec<f32> = (0..nb)
        .map(|b| {
            let (a, z) = (b.saturating_sub(k), (b + k + 1).min(nb));
            let win = &med[a..z];
            let mut s = win.to_vec();
            let cut = quantile(&mut s, ACROSS_Q);
            let mut keep: Vec<bool> = win.iter().map(|&v| v <= cut).collect();
            let mut line = fit(win, &keep).unwrap_or((cut as f64, 0.0));
            for _ in 0..2 {
                keep =
                    win.iter().enumerate().map(|(i, &v)| (v as f64) <= line.0 + line.1 * i as f64 + FIT_DB).collect();
                if let Some(l) = fit(win, &keep) {
                    line = l;
                }
            }
            (line.0 + line.1 * (b - a) as f64) as f32
        })
        .collect();
    (0..n)
        .map(|c| {
            let x = (c as f64 + 0.5) / per as f64 - 0.5;
            let b0 = x.floor().max(0.0) as usize;
            let b1 = (b0 + 1).min(nb - 1);
            let t = (x - b0 as f64).clamp(0.0, 1.0) as f32;
            q[b0.min(nb - 1)] * (1.0 - t) + q[b1] * t
        })
        .collect()
}

/// A least-squares line (intercept at index 0, slope a block) through the points kept; None with fewer than two.
fn fit(v: &[f32], keep: &[bool]) -> Option<(f64, f64)> {
    let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (i, (&y, &k)) in v.iter().zip(keep).enumerate() {
        if k {
            let (x, y) = (i as f64, y as f64);
            n += 1.0;
            sx += x;
            sy += y;
            sxx += x * x;
            sxy += x * y;
        }
    }
    if n < 2.0 {
        return None;
    }
    let d = n * sxx - sx * sx;
    if d.abs() < 1e-9 {
        return Some((sy / n, 0.0));
    }
    let b = (n * sxy - sx * sy) / d;
    Some(((sy - b * sx) / n, b))
}

/// The frames searched, on a thread of its own (`Scanner::threaded`): the floors, the detections, the signals kept and
/// the reports.
#[derive(Default)]
struct Search {
    sinks: Vec<Arc<ScanSink>>,
    ranges: Vec<Range>,
    tracker: track::Tracker,
    next_search: i64,
    last: Option<Arc<Report>>,
}

/// Where the search runs.
enum Back {
    /// Within each call (tests, the examples: a report is there as soon as its tick returns).
    Here(Box<Search>),
    Thread(crossbeam_channel::Sender<Msg>),
}

/// The receive thread's end of the scan. It only adds the spectra up: a search takes as long as what's on the air
/// makes it, and the radio's datagrams, read by that thread, wait for nothing.
pub struct Scanner {
    sinks: Vec<Arc<ScanSink>>,
    sums: Vec<Sum>,
    /// The next cells' id (its parts' too).
    next_id: Arc<AtomicU64>,
    /// The views' 16k transform: its power to Parseval's (a carrier's power over its window's noise bandwidth).
    view_norm: f32,
    back: Back,
}

impl Default for Scanner {
    fn default() -> Scanner {
        Scanner::new(0.0)
    }
}

impl Scanner {
    /// One that searches within `tick`.
    pub fn new(view_norm: f32) -> Scanner {
        Scanner {
            sinks: Vec::new(),
            sums: Vec::new(),
            next_id: Arc::default(),
            view_norm,
            back: Back::Here(Box::default()),
        }
    }

    /// One that searches on a thread of its own (it ends with the scanner).
    pub fn threaded(view_norm: f32) -> Scanner {
        let (tx, rx) = crossbeam_channel::unbounded();
        let worker = std::thread::Builder::new().name("sigscan".into()).spawn(move || {
            dsp::flush_denormals();
            Search::default().run(rx)
        });
        if let Err(e) = worker {
            // (its messages go nowhere: no signals are found, the radio is received as ever)
            tracing::warn!("signal scan: no thread for it ({e}): off");
        }
        Scanner { back: Back::Thread(tx), ..Scanner::new(view_norm) }
    }

    /// Window `w`'s sums, out to be added to elsewhere (`bank.rs`), and back: only with a search on its own thread,
    /// which every part tells directly (else a scanner that's off).
    pub(crate) fn take_window(&mut self, w: u8) -> Scanner {
        let mut part = Scanner { next_id: self.next_id.clone(), ..Scanner::new(self.view_norm) };
        if let Back::Thread(tx) = &self.back {
            part.back = Back::Thread(tx.clone());
            part.sinks = self.sinks.clone();
            part.sums = self.sums.extract_if(.., |s| s.cells.w == w).collect();
        }
        part
    }

    pub(crate) fn put_window(&mut self, mut part: Scanner) {
        self.sums.append(&mut part.sums);
    }

    pub fn on(&self) -> bool {
        !self.sinks.is_empty()
    }

    pub fn add(&mut self, sink: Arc<ScanSink>) {
        if !self.sinks.iter().any(|s| Arc::ptr_eq(s, &sink)) {
            self.sinks.push(sink);
            self.send(Msg::Sinks(self.sinks.clone()));
        }
    }

    pub fn remove(&mut self, sink: &Arc<ScanSink>) {
        self.sinks.retain(|s| !Arc::ptr_eq(s, sink));
        if self.sinks.is_empty() {
            self.sums.clear();
        }
        self.send(Msg::Sinks(self.sinks.clone()));
    }

    fn send(&mut self, m: Msg) {
        match &mut self.back {
            Back::Here(s) => s.take(m),
            // (frames left out if the search can't keep up at all, so they never pile up)
            Back::Thread(tx) if matches!(m, Msg::Frame { .. }) && tx.len() >= BACKLOG => {}
            Back::Thread(tx) => {
                let _ = tx.send(m);
            }
        }
    }

    /// Which of `sums` is window `w`'s, started again if it's tuned elsewhere.
    fn sum(&mut self, w: u8, center: f64, fs: f64, src: Src, n: usize, now: i64) -> &mut Sum {
        let i = self.sums.iter().position(|s| s.cells.w == w);
        if let Some(i) = i.filter(|&i| self.sums[i].same(center, fs, src)) {
            return &mut self.sums[i];
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let new = Sum::new(id, w, center, fs, src, n, now, self.view_norm);
        self.sums.retain(|s| s.cells.w != w);
        self.sums.push(new);
        self.sums.last_mut().unwrap()
    }

    /// A window's forward block (its spectrum, `center` where the window really turns). `gain`: DDC power to
    /// antenna mW (the LNA's gain off, the S-meter's reference on). Every other block is read.
    pub fn forward(&mut self, w: u8, center: f64, f: &Forward, gain: f32, mute: bool, now: i64) {
        if !self.on() || f.block % 2 == 1 {
            return;
        }
        let r = self.sum(w, center, f.fs, Src::Forward, f.n, now);
        if mute {
            let m = r.mute(now);
            return self.send(m);
        }
        let n = f.n as i64;
        let x = &f.spectrum;
        let at = |b: i64| x[b.rem_euclid(n) as usize];
        let first = r.first;
        let m = r.add(now, gain, f.n, |c| {
            let b = first + 2 * c as i64;
            let mut p = 0.0;
            for k in b..b + 2 {
                let h = at(k) * 0.5 - (at(k - 1) + at(k + 1)) * 0.25;
                p += h.norm_sqr();
            }
            p
        });
        if let Some(m) = m {
            self.send(m);
        }
    }

    /// A window's plain 16k transform (power, fftshifted), when it has no forward transform running: `hop` samples
    /// of input since the last.
    pub fn view(&mut self, w: u8, center: f64, fs: f64, power: &[f32], hop: usize, gain: f32, mute: bool, now: i64) {
        if !self.on() {
            return;
        }
        // (a forward transform on the window, lately: that's the one read)
        let forward = |s: &Sum| s.cells.w == w && s.cells.src == Src::Forward && s.cells.center == center;
        if self.sums.iter().any(|s| forward(s) && now - s.last_ms < 300) {
            return;
        }
        let r = self.sum(w, center, fs, Src::View, power.len(), now);
        if mute {
            let m = r.mute(now);
            return self.send(m);
        }
        let first = r.first as usize;
        if let Some(m) = r.add(now, gain, hop, |c| power[first + c]) {
            self.send(m);
        }
    }

    /// Every 100 ms or so: once a second, a search over every range that has enough, the results kept and told.
    pub fn tick(&mut self, now: i64) {
        if !self.on() {
            return;
        }
        self.sums.retain(|s| now - s.last_ms <= STALE_MS);
        self.send(Msg::Tick(now));
    }

    /// The search, when it's done here.
    #[cfg(test)]
    fn here(&self) -> &Search {
        match &self.back {
            Back::Here(s) => s,
            Back::Thread(_) => panic!("searched on its own thread"),
        }
    }
}

impl Search {
    /// Everything waiting is taken before a search, so one that took long is followed by one on what's now.
    fn run(mut self, rx: crossbeam_channel::Receiver<Msg>) {
        while let Ok(m) = rx.recv() {
            let mut tick = None;
            for m in std::iter::once(m).chain(rx.try_iter()) {
                match m {
                    Msg::Tick(now) => tick = Some(now),
                    m => self.take(m),
                }
            }
            if let Some(now) = tick {
                self.tick(now);
            }
        }
    }

    fn take(&mut self, m: Msg) {
        match m {
            Msg::Tick(now) => self.tick(now),
            Msg::Sinks(sinks) => self.set_sinks(sinks),
            Msg::Alive { id, now } => {
                if let Some(r) = self.ranges.iter_mut().find(|r| r.cells.id == id) {
                    r.last_ms = now;
                }
            }
            Msg::Frame { cells, now, power } => {
                let i = self.ranges.iter().position(|r| r.cells.id == cells.id).unwrap_or_else(|| {
                    self.ranges.retain(|r| r.cells.w != cells.w);
                    self.ranges.push(Range::new(cells, now));
                    self.ranges.len() - 1
                });
                self.ranges[i].frame(now, power);
            }
        }
    }

    /// The pages that ask now: a new one is given the last report at once; with none, all is forgotten.
    fn set_sinks(&mut self, sinks: Vec<Arc<ScanSink>>) {
        if let Some(r) = &self.last {
            for s in sinks.iter().filter(|s| !self.sinks.iter().any(|t| Arc::ptr_eq(s, t))) {
                *s.report.lock() = Some(r.clone());
                s.seq.fetch_add(1, Ordering::AcqRel);
                s.notify.notify_one();
            }
        }
        self.sinks = sinks;
        if self.sinks.is_empty() {
            self.ranges.clear();
            self.tracker.clear();
            self.last = None;
        }
    }

    fn tick(&mut self, now: i64) {
        self.ranges.retain(|r| now - r.last_ms <= STALE_MS);
        if now < self.next_search {
            return;
        }
        self.next_search = now + 1000;
        let mut dets = Vec::new();
        let mut covered = Vec::new();
        // (in window order: two windows over the same signal agree, and the tracker takes the nearer)
        self.ranges.sort_by_key(|r| r.cells.w);
        // (voice only where some page wants it: their bands together; a page with none, everywhere)
        let mut bands = Some(Vec::new());
        for sink in &self.sinks {
            let b = sink.bands.lock();
            match (&mut bands, b.is_empty()) {
                (_, true) => bands = None,
                (Some(v), false) => v.extend(b.iter().copied()),
                (None, false) => {}
            }
        }
        for r in &self.ranges {
            if let Some(d) = r.search(now) {
                dets.extend(d.into_iter().filter(|d| !d.kind.is_voice() || voice_wanted(&bands, d.hz)));
                covered.push(r.covered());
            }
        }
        self.tracker.update(now, dets, &covered);
        let report = Report { signals: self.tracker.signals(), covered: merge(covered), now_ms: now };
        if self.last.as_deref().is_some_and(|l| l.signals == report.signals && l.covered == report.covered) {
            return;
        }
        let report = Arc::new(report);
        self.last = Some(report.clone());
        for s in &self.sinks {
            *s.report.lock() = Some(report.clone());
            s.seq.fetch_add(1, Ordering::AcqRel);
            s.notify.notify_one();
        }
    }
}

/// Ranges joined where they overlap, in order.
fn merge(mut v: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

#[cfg(test)]
mod tests;
