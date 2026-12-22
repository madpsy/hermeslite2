//! Spectrum views: each averages every frame of its source between two lines, then bins to its width.

use crate::ViewSink;
use crate::narrow::{self, Narrow};
use crate::windows::{self, Windows};
use dsp::bin::peak_bin;
use dsp::db::power_db;
use dsp::snapshot::{Averager, BIN_HZ, BINS};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use wire::pb::SpectrumSource;
use wire::spectrum::Line;

#[derive(Clone, Debug, PartialEq)]
pub struct ViewSpec {
    pub center_hz: f64,
    pub span_hz: f64,
    pub width_px: u32,
    pub line_rate: u32,
    pub peak: bool,
    /// Zoomed views may switch to a DDC (the default).
    pub allow_ddc: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewInfo {
    pub source: i32,
    pub window: Option<u8>,
    pub first_px_hz: f64,
    pub hz_per_px: f64,
    pub rbw_hz: f64,
    pub line_rate: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Src {
    Snapshot,
    Ddc(u8),
    /// Wanted a DDC, none free.
    Fallback,
}

pub(crate) struct View {
    pub spec: ViewSpec,
    pub sink: Arc<ViewSink>,
    pub src: Src,
    avg: Averager,
    due: Instant,
    bins: Vec<f32>,
    last_tick: u64,
    /// Zoomed well inside its DDC: a finer spectrum of its own (narrow.rs).
    narrow: Option<Narrow>,
}

impl View {
    pub fn lo_hi(&self) -> (f64, f64) {
        (self.spec.center_hz - self.spec.span_hz / 2.0, self.spec.center_hz + self.spec.span_hz / 2.0)
    }

    /// The finer spectrum, as the view's zoom and source now want it: on a DDC and narrow enough, a channel around
    /// the view at the level its span takes (kept while the view stays inside it); otherwise none.
    fn update_narrow(&mut self) {
        let Src::Ddc(w) = self.src else {
            self.narrow = None;
            return;
        };
        let now = self.narrow.as_ref().filter(|n| n.window == w).map(|n| n.d);
        let Some(d) = narrow::decimation_for(self.spec.span_hz, now).filter(|_| self.spec.allow_ddc) else {
            self.narrow = None;
            return;
        };
        let (lo, hi) = self.lo_hi();
        if !matches!(&self.narrow, Some(n) if n.window == w && n.d == d && n.holds(lo, hi)) {
            self.narrow = Some(Narrow::new(w, d, self.spec.center_hz, self.spec.peak));
        }
    }
}

#[derive(Default)]
pub struct Views {
    pub(crate) map: BTreeMap<u32, View>,
    /// The LNA gain: lines are referred to the LNA's input (dBFS − gain), so a gain change doesn't move them.
    pub(crate) lna_db: i8,
    /// The radio's S-meter trim (dB): the spectrum reads dBm as the S-meter does.
    pub(crate) level_trim_db: f32,
    /// Set when the gain changed: the next line of each view carries FLAG_GAIN_CHANGED.
    pub(crate) gain_changed: bool,
    /// No view has a line due before this (None: look).
    next_due: Option<Instant>,
}

fn bins_for(src: Src) -> usize {
    match src {
        Src::Ddc(_) => windows::N,
        _ => BINS,
    }
}

impl Views {
    /// The views on DDC `w`, out to be worked on elsewhere (`bank.rs`), and back.
    pub(crate) fn take_window(&mut self, w: u8) -> Views {
        let map = self.map.extract_if(.., |_, v| v.src == Src::Ddc(w)).collect();
        Views { map, lna_db: self.lna_db, level_trim_db: self.level_trim_db, gain_changed: false, next_due: None }
    }

    pub(crate) fn put_window(&mut self, mut v: Views) {
        self.map.append(&mut v.map);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Whether `emit_due` may have a line to make (it knows without the views at hand).
    pub(crate) fn due(&self, now: Instant) -> bool {
        self.next_due.is_none_or(|d| now >= d)
    }

    pub(crate) fn set(&mut self, id: u32, spec: ViewSpec, sink: Arc<ViewSink>) {
        let period = Duration::from_secs_f64(1.0 / spec.line_rate.clamp(1, 30) as f64);
        self.next_due = None;
        match self.map.get_mut(&id) {
            Some(v) => {
                if v.spec.peak != spec.peak {
                    v.avg.set_peak(spec.peak);
                    if let Some(n) = &mut v.narrow {
                        n.set_peak(spec.peak);
                    }
                }
                if v.spec.center_hz != spec.center_hz || v.spec.span_hz != spec.span_hz {
                    // Frames already averaged still apply: they are binned to the new range at the next line.
                }
                v.spec = spec;
                v.sink = sink;
                v.due = v.due.min(Instant::now() + period);
                v.update_narrow();
            }
            None => {
                let avg = Averager::new(BINS, spec.peak);
                self.map.insert(
                    id,
                    View {
                        spec,
                        sink,
                        src: Src::Snapshot,
                        avg,
                        due: Instant::now(),
                        bins: vec![0.0; BINS],
                        last_tick: 0,
                        narrow: None,
                    },
                );
            }
        }
    }

    pub(crate) fn remove(&mut self, id: u32) {
        self.map.remove(&id);
    }

    /// What each view needs from the DDC windows: a zoomed view wants one (with hysteresis: in below 600 kHz, out
    /// above 700).
    pub(crate) fn demands(&self) -> Vec<windows::Demand> {
        self.map
            .iter()
            .map(|(&id, v)| {
                let (lo, hi) = v.lo_hi();
                let on = matches!(v.src, Src::Ddc(_));
                let limit = if on { windows::DDC_SPAN_OUT } else { windows::DDC_SPAN_IN };
                windows::Demand {
                    user: windows::User::View(id),
                    lo,
                    hi,
                    center: v.spec.center_hz,
                    current: if let Src::Ddc(i) = v.src { Some(i) } else { None },
                    want: v.spec.allow_ddc && v.spec.span_hz <= limit,
                }
            })
            .collect()
    }

    pub(crate) fn set_source(&mut self, id: u32, src: Src) {
        if let Some(v) = self.map.get_mut(&id)
            && v.src != src
        {
            v.src = src;
            v.avg = Averager::new(bins_for(src), v.spec.peak);
            v.bins = vec![0.0; bins_for(src)];
            v.update_narrow();
        }
    }

    /// Whether any view on DDC `w` has a finer spectrum of its own (the DDC's front end runs for them).
    pub(crate) fn narrow_on(&self, w: u8) -> bool {
        self.map.values().any(|v| v.narrow.as_ref().is_some_and(|n| n.window == w))
    }

    /// Whether any view on DDC `w` takes its own spectrum (the 16k FFTs; not one zoomed in, with a finer one).
    pub(crate) fn plain_on(&self, w: u8) -> bool {
        self.map.values().any(|v| v.src == Src::Ddc(w) && v.narrow.is_none())
    }

    /// The DDC's front end started again: the finer spectra on it too.
    pub(crate) fn narrow_restart(&mut self, w: u8) {
        for n in self.map.values_mut().filter_map(|v| v.narrow.as_mut()).filter(|n| n.window == w) {
            n.restart();
        }
    }

    /// One block of DDC `w`'s front end (the DDC centred `ddc_center`) for the finer spectra on it.
    pub(crate) fn narrow_block(&mut self, w: u8, fwd: &dsp::fastconv::Forward, ddc_center: f64, tick: u64) {
        for n in self.map.values_mut().filter_map(|v| v.narrow.as_mut()).filter(|n| n.window == w) {
            n.block(fwd, ddc_center, tick);
        }
    }

    /// A window was retuned: frames from before it no longer belong to these views.
    pub(crate) fn reset_window(&mut self, w: u8) {
        for v in self.map.values_mut().filter(|v| v.src == Src::Ddc(w)) {
            v.avg = Averager::new(windows::N, v.spec.peak);
            if let Some(n) = &mut v.narrow {
                n.restart();
            }
        }
    }

    pub(crate) fn add_snapshot(&mut self, p: &[f32], tick: u64) {
        for v in self.map.values_mut().filter(|v| matches!(v.src, Src::Snapshot | Src::Fallback)) {
            v.avg.add(p);
            v.last_tick = tick;
        }
    }

    pub(crate) fn add_ddc(&mut self, w: u8, p: &[f32], tick: u64) {
        for v in self.map.values_mut().filter(|v| v.src == Src::Ddc(w) && v.narrow.is_none()) {
            v.avg.add(p);
            v.last_tick = tick;
        }
    }

    pub(crate) fn set_gain(&mut self, db: i8) {
        if db != self.lna_db {
            self.lna_db = db;
            self.gain_changed = true;
            // Frames averaged at the old gain would mix two levels.
            for v in self.map.values_mut() {
                v.avg = Averager::new(bins_for(v.src), v.spec.peak);
                if let Some(n) = &mut v.narrow {
                    n.restart();
                }
            }
        }
    }

    pub(crate) fn emit_due(&mut self, now: Instant, _snap_tick: u64, windows: &Windows) {
        let gain = self.lna_db as f32;
        let mut any = false;
        for v in self.map.values_mut() {
            if now < v.due {
                continue;
            }
            let period = Duration::from_secs_f64(1.0 / v.spec.line_rate.clamp(1, 30) as f64);
            v.due += period;
            if v.due < now {
                v.due = now + period;
            }
            let width = v.spec.width_px.clamp(16, 8192) as usize;
            let (lo, hi) = v.lo_hi();
            let hzpp = (hi - lo) / width as f64;
            let mut px = vec![0.0f32; width];
            let frames;
            let (source, window, rbw);
            if let Some(n) = &mut v.narrow {
                // (the finer spectrum: its own bins around its channel)
                if n.avg.frames() == 0 {
                    continue;
                }
                frames = n.avg.take(&mut n.out);
                v.last_tick = n.last_tick;
                peak_bin(&n.out, n.first_hz(), n.bin_hz(), lo, hi, &mut px);
                (source, window, rbw) = (SpectrumSource::DdcNarrow, Some(n.window), n.bin_hz() * 2.0);
            } else {
                if v.avg.frames() == 0 {
                    continue;
                }
                frames = v.avg.take(&mut v.bins);
                let (f0, bin_hz, src_, window_, rbw_) = match v.src {
                    Src::Snapshot => (0.0, BIN_HZ, SpectrumSource::Snapshot, None, BIN_HZ * 2.0),
                    Src::Fallback => (0.0, BIN_HZ, SpectrumSource::SnapshotFallback, None, BIN_HZ * 2.0),
                    Src::Ddc(w) => {
                        let c = windows.center(w);
                        let bh = windows::DDC_RATE / windows::N as f64;
                        (c - windows::DDC_RATE / 2.0, bh, SpectrumSource::Ddc, Some(w), bh * 2.0)
                    }
                };
                peak_bin(&v.bins, f0, bin_hz, lo, hi, &mut px);
                (source, window, rbw) = (src_, window_, rbw_);
            }
            // To dBm: the DDCs' spectra are in carrier power (as the S-meter), the snapshots' in dB of full scale.
            let to_dbm = self.level_trim_db
                + match v.src {
                    Src::Ddc(_) => crate::receivers::LEVEL_DBM_REF,
                    _ => crate::receivers::ADC_FS_DBM,
                };
            for x in px.iter_mut() {
                *x = power_db(*x) - gain + to_dbm;
            }
            let info = ViewInfo {
                source: source as i32,
                window,
                first_px_hz: lo + hzpp / 2.0,
                hz_per_px: hzpp,
                rbw_hz: rbw,
                line_rate: v.spec.line_rate.clamp(1, 30),
            };
            {
                let mut cur = v.sink.info.lock();
                if *cur != info {
                    *cur = info.clone();
                    v.sink.info_changed.store(true, Ordering::Release);
                }
            }
            let line = Line {
                source: source as u8,
                first_px_hz: info.first_px_hz,
                hz_per_px: hzpp,
                frames,
                tick: v.last_tick,
                window,
                windows_stitched: window.is_some() as u8,
                lna_db: self.lna_db,
                rx_filter: 0,
                flags: if self.gain_changed { wire::spectrum::FLAG_GAIN_CHANGED } else { 0 },
                db: px,
            };
            any = true;
            *v.sink.line.lock() = Some(Arc::new(line));
            v.sink.notify.notify_one();
        }
        if any {
            self.gain_changed = false;
        }
        // (none: looked at again before long, and as soon as one is set)
        let next = self.map.values().map(|v| v.due).min();
        self.next_due = Some(next.unwrap_or(now + Duration::from_secs(1)));
    }
}
