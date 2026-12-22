//! The skimmer's channels: slices of I/Q from several bands at once, for decoders that run in the page (FT8, FT4 and
//! WSPR now). It knows no modes: a channel is a centre, a width and a rate, and when its decoder isn't listening (for
//! a slotted mode, from its decode point to the period's end), so a wider one (a CW segment) is the same thing.
//!
//! Each band takes one DDC, as narrow as its channels need, at the lowest priority there is (`windows.rs`): it never
//! takes one from a receiver or a view, gives its own up to them when there's none free (the last band in the list
//! first), and uses theirs where they cover it.

use crate::windows::{DDC_RATE, FLAT, RX_L, RX_N};
use dsp::fastconv::{Channel, Forward, Passband};
use num_complex::Complex32;
use parking_lot::Mutex;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Notify;

/// The decimations a skimmer's own DDC may have (768 kHz over each), narrowest first.
pub const R2S: [u16; 5] = [16, 8, 4, 2, 1];
/// Blocks (20 ms) to a frame.
const FRAME_BLOCKS: usize = 5;
/// Frames waiting for the session at most (about two seconds of every band and mode there is).
const QUEUE: usize = 600;
/// A band moves to another DDC only this long after its channels' decode points and before their next periods, ms (the
/// samples in hand are a little behind the clock; a DDC takes a moment to tune).
const AFTER_MS: i64 = 150;
const BEFORE_MS: i64 = 250;
/// A period this long or longer doesn't notice a few ms missing (a move between two running DDCs).
const LONG_MS: u32 = 60_000;

#[derive(Clone, Debug, PartialEq)]
pub struct ChanSpec {
    /// The session's (frames carry it).
    pub id: u16,
    /// Absolute, Hz: the I/Q's zero.
    pub center_hz: f64,
    /// The filter's −6 dB points, each side of the centre.
    pub half_hz: f64,
    /// Complex samples a second: 768 kHz over a divisor of the blocks' sizes.
    pub rate: u32,
    /// Slotted: the period (from UTC midnight) and how much of it the decoder takes. 0: continuous.
    pub period_ms: u32,
    pub busy_ms: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BandSpec {
    pub key: String,
    pub chans: Vec<ChanSpec>,
}

/// What to skim: the bands in order of priority. None: off.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkimSpec {
    pub bands: Vec<BandSpec>,
    /// Its bands count in the automatic receive filters' choice, as receivers' do.
    pub open_filters: bool,
}

impl ChanSpec {
    fn decimation(&self) -> usize {
        DDC_RATE as usize / self.rate as usize
    }

    /// Whether its decoder has no use for what comes at `ms` (since the epoch) and for a moment after.
    fn quiet(&self, ms: i64) -> bool {
        let p = self.period_ms as i64;
        if p == 0 {
            return true;
        }
        let at = ms.rem_euclid(p);
        at >= self.busy_ms as i64 + AFTER_MS && at + BEFORE_MS <= p
    }
}

impl BandSpec {
    pub fn range(&self) -> (f64, f64) {
        self.chans.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), c| {
            (lo.min(c.center_hz - c.half_hz), hi.max(c.center_hz + c.half_hz))
        })
    }

    /// The narrowest DDC (its R2) that has every channel in its flat part; None: they're too far apart.
    pub fn r2(&self) -> Option<u16> {
        let (lo, hi) = self.range();
        R2S.into_iter().find(|&r| {
            hi - lo <= 2.0 * FLAT / r as f64 && self.chans.iter().all(|c| c.decimation().is_multiple_of(r as usize))
        })
    }
}

impl SkimSpec {
    pub fn check(&self) -> Result<(), String> {
        let mut ids = HashSet::new();
        let mut keys = HashSet::new();
        for b in &self.bands {
            if b.chans.is_empty() || !keys.insert(&b.key) {
                return Err(format!("band {}: no channels, or twice", b.key));
            }
            for c in &b.chans {
                let d = if c.rate == 0 { 0 } else { c.decimation() };
                if d == 0
                    || d * c.rate as usize != DDC_RATE as usize
                    || !RX_N.is_multiple_of(d)
                    || !RX_L.is_multiple_of(d)
                {
                    return Err(format!("band {}: {} samples a second isn't a rate there is", b.key, c.rate));
                }
                if !(c.center_hz.is_finite() && c.center_hz > 0.0 && c.center_hz < 38.4e6)
                    || !(c.half_hz > 0.0 && c.half_hz <= c.rate as f64 / 2.0)
                {
                    return Err(format!("band {}: a channel at {} Hz ±{} Hz", b.key, c.center_hz, c.half_hz));
                }
                if c.period_ms > 0 && c.busy_ms > c.period_ms || !ids.insert(c.id) {
                    return Err(format!("band {}: channel {}'s timing, or its number twice", b.key, c.id));
                }
            }
            if b.r2().is_none() {
                return Err(format!("band {}: its channels don't fit in one DDC", b.key));
            }
        }
        Ok(())
    }
}

/// 100 ms of a channel's I/Q (less before a gap), referred to the antenna as receivers' audio is.
#[derive(Clone, Debug)]
pub struct SkimFrame {
    pub id: u16,
    /// The ADC tick of the first sample.
    pub tick: u64,
    pub rate: u32,
    /// Doesn't follow on from the last.
    pub gap: bool,
    pub iq: Vec<Complex32>,
}

/// Where a band is heard.
#[derive(Clone, Debug, PartialEq)]
pub struct SkimBandInfo {
    pub key: String,
    /// The DDC; None: waiting for one.
    pub window: Option<u8>,
    /// Shared with receivers or views (else its own).
    pub shared: bool,
    pub rate: f64,
}

/// Where the frames and the state go.
pub struct SkimSink {
    pub frames: Mutex<VecDeque<SkimFrame>>,
    pub info: Mutex<Vec<SkimBandInfo>>,
    pub info_changed: AtomicBool,
    /// Another session's (or page's) skimmer took this one's place.
    pub replaced: AtomicBool,
    /// Turned off from another page: this one's page is to be off too.
    pub stopped: AtomicBool,
    pub notify: Arc<Notify>,
}

impl SkimSink {
    pub fn new(notify: Arc<Notify>) -> Arc<SkimSink> {
        Arc::new(SkimSink {
            frames: Default::default(),
            info: Default::default(),
            info_changed: AtomicBool::new(false),
            replaced: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            notify,
        })
    }
}

struct Chan {
    spec: ChanSpec,
    channel: Option<Channel>,
    out: Vec<Complex32>,
    acc: Vec<Complex32>,
    tick: u64,
    blocks: usize,
    gap: bool,
}

impl Chan {
    fn new(spec: ChanSpec) -> Chan {
        Chan { spec, channel: None, out: Vec::new(), acc: Vec::new(), tick: 0, blocks: 0, gap: true }
    }

    /// What's collected, on its way.
    fn flush(&mut self, sink: &SkimSink) {
        if self.acc.is_empty() {
            return;
        }
        let f = SkimFrame {
            id: self.spec.id,
            tick: self.tick,
            rate: self.spec.rate,
            gap: std::mem::take(&mut self.gap),
            iq: std::mem::take(&mut self.acc),
        };
        self.blocks = 0;
        {
            let mut q = sink.frames.lock();
            // (the session a long way behind: the oldest goes; the stamps show the hole)
            if q.len() >= QUEUE {
                q.pop_front();
            }
            q.push_back(f);
        }
        sink.notify.notify_one();
    }

    fn cut(&mut self, sink: &SkimSink) {
        self.flush(sink);
        self.channel = None;
        self.gap = true;
    }
}

pub(crate) struct Band {
    pub spec: BandSpec,
    pub r2: u16,
    pub lo: f64,
    pub hi: f64,
    pub window: Option<u8>,
    chans: Vec<Chan>,
}

impl Band {
    pub fn center(&self) -> f64 {
        (self.lo + self.hi) / 2.0
    }

    pub fn quiet(&self, ms: i64) -> bool {
        self.chans.iter().all(|c| c.spec.quiet(ms))
    }

    /// `quiet` for a break of a few ms only.
    pub fn quiet_briefly(&self, ms: i64) -> bool {
        self.chans.iter().all(|c| c.spec.period_ms >= LONG_MS || c.spec.quiet(ms))
    }
}

#[derive(Default)]
pub struct Skimmer {
    pub(crate) bands: Vec<Band>,
    sink: Option<Arc<SkimSink>>,
    pub(crate) open_filters: bool,
    /// Turned off by hand (in a page): off for the radio until one turns it on by hand (`take`); a page asking by
    /// itself (a reconnect, another page's looking again) is told it was `stopped`.
    off_by_hand: bool,
}

impl Skimmer {
    /// The whole of what to skim (checked). Channels that stay as they were go on without a break.
    /// Another's is replaced only if `take`.
    pub(crate) fn set(&mut self, spec: SkimSpec, sink: Arc<SkimSink>, take: bool) {
        if take {
            self.off_by_hand = false;
        } else if self.off_by_hand && self.sink.is_none() {
            sink.stopped.store(true, Ordering::Release);
            sink.notify.notify_one();
            return;
        }
        if !take && self.sink.as_ref().is_some_and(|s| !Arc::ptr_eq(s, &sink)) {
            sink.replaced.store(true, Ordering::Release);
            sink.notify.notify_one();
            return;
        }
        if let Some(old) = self.sink.replace(sink.clone())
            && !Arc::ptr_eq(&old, &sink)
        {
            old.frames.lock().clear();
            old.replaced.store(true, Ordering::Release);
            old.notify.notify_one();
            // (its channels' numbers were the other's: all new)
            self.bands.clear();
        }
        self.open_filters = spec.open_filters;
        let mut was = std::mem::take(&mut self.bands);
        for b in spec.bands {
            let Some(r2) = b.r2() else { continue };
            let (lo, hi) = b.range();
            let mut old = was.iter().position(|o| o.spec.key == b.key).map(|i| was.swap_remove(i));
            let chans = b
                .chans
                .iter()
                .map(|c| {
                    match old
                        .as_mut()
                        .and_then(|o| o.chans.iter().position(|x| x.spec == *c).map(|i| o.chans.swap_remove(i)))
                    {
                        Some(c) => c,
                        None => Chan::new(c.clone()),
                    }
                })
                .collect();
            self.bands.push(Band { r2, lo, hi, window: old.and_then(|o| o.window), chans, spec: b });
        }
    }

    /// Off, if `sink` is still whose it is.
    pub(crate) fn stop(&mut self, sink: &Arc<SkimSink>) {
        if self.sink.as_ref().is_some_and(|s| Arc::ptr_eq(s, sink)) {
            *self = Skimmer::default();
        }
    }

    /// Off, whichever page runs it (turned off in one page: off for the radio). Another page's is told it was
    /// `stopped`, so it turns itself off too and doesn't ask again.
    pub(crate) fn stop_any(&mut self, by: Option<&Arc<SkimSink>>) {
        if let Some(s) = self.sink.as_ref()
            && by.is_none_or(|b| !Arc::ptr_eq(s, b))
        {
            s.frames.lock().clear();
            s.stopped.store(true, Ordering::Release);
            s.notify.notify_one();
        }
        *self = Skimmer { off_by_hand: true, ..Skimmer::default() };
    }

    /// The channels' frequencies, where they count for the receive filters.
    pub(crate) fn filter_freqs(&self) -> Vec<f64> {
        if !self.open_filters {
            return vec![];
        }
        self.bands.iter().flat_map(|b| b.chans.iter().map(|c| c.spec.center_hz)).collect()
    }

    pub(crate) fn on(&self, w: u8) -> bool {
        self.bands.iter().any(|b| b.window == Some(w))
    }

    /// The bands on window `w`, out to be worked on elsewhere (`bank.rs`): their places in the list, and a skimmer of
    /// them alone. A band that's out leaves an empty one in its place.
    pub(crate) fn take_window(&mut self, w: u8) -> (Vec<usize>, Skimmer) {
        let at: Vec<usize> = (0..self.bands.len()).filter(|&i| self.bands[i].window == Some(w)).collect();
        let empty = || Band {
            spec: BandSpec { key: String::new(), chans: Vec::new() },
            r2: 1,
            lo: 0.0,
            hi: 0.0,
            window: Some(w),
            chans: Vec::new(),
        };
        let bands = at.iter().map(|&i| std::mem::replace(&mut self.bands[i], empty())).collect();
        (at, Skimmer { bands, sink: self.sink.clone(), ..Skimmer::default() })
    }

    pub(crate) fn put_window(&mut self, at: Vec<usize>, s: Skimmer) {
        for (i, b) in at.into_iter().zip(s.bands) {
            self.bands[i] = b;
        }
    }

    /// The windows in use, the most important band's first.
    pub(crate) fn held(&self) -> Vec<u8> {
        self.bands.iter().filter_map(|b| b.window).collect()
    }

    /// A band moved (or lost its DDC).
    pub(crate) fn set_window(&mut self, band: usize, w: Option<u8>) {
        if self.bands[band].window != w {
            self.bands[band].window = w;
            self.cut(band);
        }
    }

    fn cut(&mut self, band: usize) {
        let Some(sink) = self.sink.clone() else { return };
        for c in &mut self.bands[band].chans {
            c.cut(&sink);
        }
    }

    /// The window's front end restarted.
    pub(crate) fn restart_window(&mut self, w: u8) {
        for i in 0..self.bands.len() {
            if self.bands[i].window == Some(w) {
                self.cut(i);
            }
        }
    }

    pub(crate) fn publish(&mut self, info: Vec<SkimBandInfo>) {
        let Some(sink) = &self.sink else { return };
        let mut i = sink.info.lock();
        if *i != info {
            *i = info;
            sink.info_changed.store(true, Ordering::Release);
            sink.notify.notify_one();
        }
    }

    /// One block of a window: each of its channels' next 20 ms. `gain`: the LNA's compensation; `mute`: transmitting
    /// (what's heard is ourselves: nothing is passed on).
    pub(crate) fn block(&mut self, w: u8, center: f64, f: &Forward, tick: u64, gain: f32, mute: bool) {
        let Some(sink) = self.sink.clone() else { return };
        let d0 = (DDC_RATE / f.fs).round() as usize;
        for c in self.bands.iter_mut().filter(|b| b.window == Some(w)).flat_map(|b| b.chans.iter_mut()) {
            if mute {
                c.cut(&sink);
                continue;
            }
            let off = c.spec.center_hz - center;
            let pb = Passband { low: -c.spec.half_hz, high: c.spec.half_hz };
            let ch = c.channel.get_or_insert_with(|| Channel::new(f, c.spec.decimation() / d0, off, pb));
            ch.set_offset(off);
            ch.process(f, &mut c.out);
            if c.acc.is_empty() {
                c.tick = tick;
            }
            c.acc.extend(c.out.iter().map(|z| z * gain));
            c.blocks += 1;
            if c.blocks >= FRAME_BLOCKS {
                c.flush(&sink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ft(id: u16, dial: f64, period_ms: u32, busy_ms: u32) -> ChanSpec {
        ChanSpec { id, center_hz: dial + 1650.0, half_hz: 1700.0, rate: 4000, period_ms, busy_ms }
    }
    fn wspr(id: u16, dial: f64) -> ChanSpec {
        ChanSpec { id, center_hz: dial + 1500.0, half_hz: 250.0, rate: 750, period_ms: 120_000, busy_ms: 114_050 }
    }
    pub(crate) fn band(key: &str, ft8: f64, ft4: f64, w: f64, id: u16) -> BandSpec {
        let mut chans = vec![ft(id, ft8, 15_000, 14_400), wspr(id + 2, w)];
        if ft4 > 0.0 {
            chans.push(ft(id + 1, ft4, 7_500, 6_050));
        }
        BandSpec { key: key.into(), chans }
    }

    /// Each band's DDC is the narrowest that has all its channels in the flat part.
    #[test]
    fn a_band_takes_the_narrowest_ddc_it_fits() {
        assert_eq!(band("20", 14.074e6, 14.08e6, 14.0956e6, 1).r2(), Some(16));
        assert_eq!(band("60", 5.357e6, 0.0, 5.2872e6, 1).r2(), Some(8));
        assert_eq!(band("15", 21.074e6, 21.14e6, 21.0946e6, 1).r2(), Some(8));
        assert_eq!(band("10", 28.074e6, 28.18e6, 28.1246e6, 1).r2(), Some(4));
        assert_eq!(BandSpec { key: "10".into(), chans: vec![ft(1, 28.074e6, 15_000, 14_400)] }.r2(), Some(16));
        // A CW segment: 48 kS/s needs a DDC wider than 48 kHz (its flat part is 80%).
        let cw = ChanSpec { id: 9, center_hz: 7.02e6, half_hz: 20e3, rate: 48_000, period_ms: 0, busy_ms: 0 };
        assert_eq!(BandSpec { key: "cw".into(), chans: vec![cw] }.r2(), Some(8));
    }

    #[test]
    fn a_spec_that_cannot_be_is_refused() {
        let ok = SkimSpec {
            bands: vec![band("20", 14.074e6, 14.08e6, 14.0956e6, 1), band("40", 7.074e6, 7.0475e6, 7.0386e6, 4)],
            open_filters: true,
        };
        assert_eq!(ok.check(), Ok(()));
        let with = |f: &dyn Fn(&mut SkimSpec)| {
            let mut s = ok.clone();
            f(&mut s);
            s.check().is_err()
        };
        assert!(with(&|s| s.bands[1].chans[0].id = 1), "a number twice");
        assert!(with(&|s| s.bands[1].key = "20".into()), "a band twice");
        assert!(with(&|s| s.bands[0].chans[0].rate = 0));
        assert!(with(&|s| s.bands[0].chans[0].rate = 11_025));
        assert!(with(&|s| s.bands[0].chans[0].half_hz = 2_100.0), "wider than its rate");
        assert!(with(&|s| s.bands[0].chans[0].center_hz = f64::NAN));
        assert!(with(&|s| s.bands[0].chans[0].center_hz = 7e6), "too far apart for one DDC");
        assert!(with(&|s| s.bands[0].chans.clear()));
    }

    /// FT8, FT4 and WSPR together: between the last one's decode point and the next periods; alone, oftener.
    #[test]
    fn a_band_is_quiet_only_between_every_cycle() {
        let mut s = Skimmer::default();
        let only = BandSpec { key: "x".into(), chans: vec![ft(1, 14.074e6, 15_000, 14_400)] };
        s.set(
            SkimSpec { bands: vec![band("20", 14.074e6, 14.08e6, 14.0956e6, 4), only], open_filters: false },
            SkimSink::new(Arc::new(Notify::new())),
            true,
        );
        let t0 = 1_797_000_000_000i64 / 120_000 * 120_000;
        let quiet = |b: usize| (0..120_000).step_by(50).filter(|&ms| s.bands[b].quiet(t0 + ms)).collect::<Vec<_>>();
        assert_eq!(quiet(0), [119_550, 119_600, 119_650, 119_700, 119_750]);
        assert_eq!(quiet(1).len(), 8 * 5);
        // (and for a few ms: WSPR doesn't mind, so every 15 s)
        assert_eq!((0..120_000).step_by(50).filter(|&ms| s.bands[0].quiet_briefly(t0 + ms)).count(), 8 * 5);
        assert!(quiet(1).contains(&14_600));
    }

    /// A tone in a channel comes out at its offset, at its level, whatever the DDC's rate (a 768 kHz one shared with
    /// the operator, or the band's own): the same samples at the same times.
    #[test]
    fn the_same_iq_from_a_narrow_ddc_as_from_a_wide_one() {
        let dial = 14.074e6;
        let run = |r2: usize, center: f64| -> Vec<SkimFrame> {
            let sink = SkimSink::new(Arc::new(Notify::new()));
            let mut s = Skimmer::default();
            s.set(
                SkimSpec {
                    bands: vec![BandSpec {
                        key: "20".into(),
                        chans: vec![ft(1, dial, 15_000, 14_400), wspr(2, 14.0956e6)],
                    }],
                    open_filters: false,
                },
                sink.clone(),
                true,
            );
            s.set_window(0, Some(3));
            let fs = DDC_RATE / r2 as f64;
            let (n, l) = (RX_N / r2, RX_L / r2);
            let mut f = Forward::new(fs, n, l);
            let x: Vec<Complex32> = (0..(fs * 2.0) as usize)
                .map(|i| {
                    let t = i as f64 / fs;
                    let tone = |hz: f64, a: f64| {
                        Complex32::from_polar(a as f32, (std::f64::consts::TAU * ((hz - center) * t).fract()) as f32)
                    };
                    tone(dial + 1000.0, 0.01) + tone(14.0956e6 + 1520.0, 0.003)
                })
                .collect();
            // (as windows.rs times a block's first output sample)
            f.push(&x, |f| {
                s.block(
                    3,
                    center,
                    f,
                    ((f.block * l as u64).saturating_sub(((n - l) / 2) as u64)) * 100 * r2 as u64,
                    1.0,
                    false,
                )
            });
            sink.frames.lock().drain(..).collect()
        };
        let wide = run(1, 14.1e6);
        let narrow = run(16, 14.085e6);
        assert_eq!(wide.len(), narrow.len());
        assert_eq!(wide.len(), 40, "two channels, ten frames a second, two seconds");
        for (a, b) in wide.iter().zip(&narrow).skip(4) {
            assert_eq!((a.id, a.tick, a.rate, a.iq.len()), (b.id, b.tick, b.rate, b.iq.len()));
            assert_eq!(a.iq.len(), a.rate as usize / 10);
            let level = if a.id == 1 { 0.01 } else { 0.003 };
            for (x, y) in a.iq.iter().zip(&b.iq) {
                assert!((x.norm() / level - 1.0).abs() < 0.02, "channel {}: level {}", a.id, x.norm());
                assert!((y.norm() / level - 1.0).abs() < 0.02, "channel {}: level {}", a.id, y.norm());
            }
            // 1000 Hz above the dial is 650 Hz below the centre; 1520 is 20 above it.
            let hz = if a.id == 1 { -650.0 } else { 20.0 };
            for f in [a, b] {
                let turn: Complex32 = f.iq.windows(2).map(|w| w[1] * w[0].conj()).sum();
                let got = turn.arg() as f64 / std::f64::consts::TAU * f.rate as f64;
                assert!((got - hz).abs() < 0.5, "channel {}: {got} Hz", f.id);
            }
        }
        // Frame follows frame.
        for id in [1, 2] {
            let t: Vec<_> = narrow.iter().filter(|f| f.id == id).collect();
            assert!(t[0].gap && t[1..].iter().all(|f| !f.gap));
            assert!(t[1..].windows(2).all(|w| w[1].tick - w[0].tick == 7_680_000));
        }
    }

    /// Transmitting: nothing comes, and what follows says it doesn't follow on.
    #[test]
    fn nothing_while_transmitting_then_a_gap() {
        let sink = SkimSink::new(Arc::new(Notify::new()));
        let mut s = Skimmer::default();
        s.set(
            SkimSpec {
                bands: vec![BandSpec { key: "20".into(), chans: vec![ft(1, 14.074e6, 15_000, 14_400)] }],
                open_filters: false,
            },
            sink.clone(),
            true,
        );
        s.set_window(0, Some(0));
        let mut f = Forward::new(DDC_RATE, RX_N, RX_L);
        let x = vec![Complex32::new(0.1, 0.0); RX_L * 20];
        f.push(&x, |f| s.block(0, 14.1e6, f, f.block * 1000, 1.0, (7..12).contains(&f.block)));
        let got: Vec<(u64, bool, usize)> =
            sink.frames.lock().iter().map(|f| (f.tick / 1000, f.gap, f.iq.len())).collect();
        assert_eq!(got, [(0, true, 400), (5, false, 160), (12, true, 400)]);
    }

    /// A change leaves the channels that stay as they were; another session's takes the place of the first's.
    #[test]
    fn a_change_keeps_what_stays_and_a_new_owner_replaces() {
        let a = SkimSink::new(Arc::new(Notify::new()));
        let mut s = Skimmer::default();
        let b20 = band("20", 14.074e6, 14.08e6, 14.0956e6, 1);
        let b20x = b20.clone();
        let b40 = band("40", 7.074e6, 7.0475e6, 7.0386e6, 4);
        s.set(SkimSpec { bands: vec![b20.clone(), b40.clone()], open_filters: true }, a.clone(), true);
        assert_eq!(s.filter_freqs().len(), 6);
        s.set_window(0, Some(4));
        s.set_window(1, Some(5));
        for b in &mut s.bands {
            for c in &mut b.chans {
                c.gap = false;
            }
        }
        // 40 m first now, and 20 m without FT4.
        let mut less = b20.clone();
        less.chans.retain(|c| c.id != 2);
        s.set(SkimSpec { bands: vec![b40.clone(), less], open_filters: false }, a.clone(), true);
        assert_eq!(s.held(), [5, 4]);
        assert!(s.bands.iter().all(|b| b.chans.iter().all(|c| !c.gap)), "no break in what stayed");
        assert!(s.filter_freqs().is_empty());
        // Another's.
        let b = SkimSink::new(Arc::new(Notify::new()));
        s.set(SkimSpec { bands: vec![b20.clone()], open_filters: false }, b.clone(), false);
        assert!(
            b.replaced.swap(false, Ordering::AcqRel) && !a.replaced.load(Ordering::Acquire),
            "left as it is unless taken"
        );
        assert_eq!(s.held(), [5, 4]);
        s.set(SkimSpec { bands: vec![b20], open_filters: false }, b.clone(), true);
        assert!(a.replaced.load(Ordering::Acquire) && !b.replaced.load(Ordering::Acquire));
        assert!(s.held().is_empty());
        // The first's going doesn't stop the second's.
        s.stop(&a);
        assert_eq!(s.bands.len(), 1);
        s.stop(&b);
        assert!(s.bands.is_empty());
        // Turned off in a page that isn't running it: off for the radio, and the page running it told so.
        let c = SkimSink::new(Arc::new(Notify::new()));
        s.set(SkimSpec { bands: vec![b40.clone()], open_filters: false }, b.clone(), true);
        assert_eq!(s.bands.len(), 1);
        s.stop(&c);
        assert_eq!(s.bands.len(), 1, "only its own, without take");
        s.stop_any(Some(&c));
        assert!(s.bands.is_empty() && s.sink.is_none());
        assert!(b.stopped.load(Ordering::Acquire) && !c.stopped.load(Ordering::Acquire));
        // (by the page running it: nobody else to tell)
        let d = SkimSink::new(Arc::new(Notify::new()));
        s.set(SkimSpec { bands: vec![b40], open_filters: false }, d.clone(), true);
        s.stop_any(Some(&d));
        assert!(s.bands.is_empty() && !d.stopped.load(Ordering::Acquire));
        // Off by hand: a page asking by itself (a reconnect, one that was taken from looking again) is told so...
        let e = SkimSink::new(Arc::new(Notify::new()));
        s.set(SkimSpec { bands: vec![b20x.clone()], open_filters: false }, e.clone(), false);
        assert!(s.bands.is_empty() && e.stopped.load(Ordering::Acquire));
        // ...until one turns it on by hand.
        let f = SkimSink::new(Arc::new(Notify::new()));
        s.set(SkimSpec { bands: vec![b20x], open_filters: false }, f.clone(), true);
        assert!(s.bands.len() == 1 && !f.stopped.load(Ordering::Acquire));
        s.stop_any(None);
    }
}
