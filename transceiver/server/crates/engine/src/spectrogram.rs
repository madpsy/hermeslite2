//! The spectrogram: the last hour of the full-band snapshots, one row a UTC second, kept for each radio (by its MAC)
//! while it's held, and binned to whatever a page asks to see.
//!
//! Every snapshot (100 a second, 213 µs of the ADC each) is placed in time by its middle sample's tick and added to
//! the row of the UTC second it falls in. A row keeps three statistics of each of the snapshot's bins from 0 to
//! 30.72 MHz (6,554 of 4,687.5 Hz), in dBm at the antenna (each snapshot's own LNA gain taken off, so a change of
//! gain never mixes two levels):
//! - mean: the average power (linear), what a steady signal and the noise read;
//! - peak: the strongest snapshot, what shows a burst one snapshot caught;
//! - floor: the 20th percentile, the noise and the steady signals with impulses (lightning, a crash of power-line
//!   noise) and anything on for less than about four fifths of the second left out.
//!
//! Each is one byte a bin: [`code`] 1–255 in 0.5 dB steps from [`DB_MIN`], 0 for no data. A row also keeps how many
//! snapshots it holds (0: none, a gap; under the rate: part of the second, as after lost datagrams) and [`FLAG_KEYED`],
//! [`FLAG_CLIPPED`] and [`FLAG_GAIN`].
//!
//! The radio's receive thread does only each snapshot's share (a scale, a sum, a max and a byte per bin); at the end
//! of a second the row goes to a worker thread of its own, which takes the percentile and writes it into the ring, so
//! the receive thread never waits. The ring (3,600 rows) is a radio's, not an engine's: a radio released and taken
//! again keeps its hour, the time between a gap. Only radios with a ring use its memory (about 71 MB, allocated with
//! its first row); one with nothing newer than an hour is let go of ([`sweep`]).

use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Weak};
use tokio::sync::Notify;

/// The snapshot's bins kept: 0 to 30.72 MHz.
pub const BINS: usize = 6554;
pub const BIN_HZ: f64 = dsp::snapshot::BIN_HZ;
/// Rows: an hour of seconds.
pub const ROWS: usize = 3600;
/// Statistics a row keeps.
pub const STATS: usize = 3;
/// The level of code 1, dBm; each code above it 0.5 dB more (code 255: −28 dBm).
pub const DB_MIN: f32 = -155.0;
pub const DB_STEP: f32 = 0.5;
/// Transmitting during the second (the ADC sees our own signal).
pub const FLAG_KEYED: u8 = 1;
/// The ADC clipped during the second.
pub const FLAG_CLIPPED: u8 = 2;
/// The LNA's gain changed during the second.
pub const FLAG_GAIN: u8 = 4;
/// The floor's percentile.
const FLOOR_Q: f32 = 0.2;
/// The most snapshots a second holds (the radio's limit is about 137).
const MAX_PER_S: usize = 160;
/// Where in a snapshot it's placed in time: its middle sample, ticks from its first.
pub const SNAP_MID_TICKS: u64 = (hl2::stream::SNAP_SAMPLES / 2) as u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stat {
    Mean = 0,
    Peak = 1,
    Floor = 2,
}

impl Stat {
    pub fn from_i32(v: i32) -> Stat {
        match v {
            1 => Stat::Peak,
            2 => Stat::Floor,
            _ => Stat::Mean,
        }
    }
}

/// A level (dBm) as its code: 1–255, clamped.
#[inline(always)]
pub fn code(dbm: f32) -> u8 {
    ((dbm - DB_MIN) / DB_STEP + 1.5).clamp(1.0, 255.0) as u8
}

/// A code's level, dBm (None for 0: no data).
pub fn dbm(code: u8) -> Option<f32> {
    (code != 0).then(|| DB_MIN + (code - 1) as f32 * DB_STEP)
}

/// Each code's power, linear (mW; 0 for no data).
static LIN: LazyLock<[f32; 256]> = LazyLock::new(|| {
    let mut t = [0f32; 256];
    for (c, v) in t.iter_mut().enumerate().skip(1) {
        *v = 10f32.powf(dbm(c as u8).unwrap() / 10.0);
    }
    t
});

#[inline(always)]
fn code_of_power(p: f32) -> u8 {
    if p <= 0.0 { 0 } else { code(dsp::db::power_db(p)) }
}

/// What a page asks to see: seconds `t0..t1` (UTC, `t1` not included), `f0_hz..f1_hz`, in at most `width` columns
/// and `height` rows; one statistic; columns of several bins their strongest (`fmax`) or their mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Query {
    pub t0: i64,
    pub t1: i64,
    pub f0_hz: f64,
    pub f1_hz: f64,
    pub width: u32,
    pub height: u32,
    pub stat: Stat,
    pub fmax: bool,
}

/// The answer: `rows` rows of `cols` codes, oldest first. Row r is seconds `t0 + r·secs_per_row` up to the next
/// row's (the last may run past what's held: none there); column c is bins `first_bin + c·bins_per_col` up to the
/// next column's (bin k centred on k·[`BIN_HZ`]). Never finer than a second or a bin: a page stretches it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    pub t0: i64,
    pub secs_per_row: u32,
    pub rows: u32,
    pub first_bin: u32,
    pub bins_per_col: u32,
    pub cols: u32,
    pub data: Vec<u8>,
    /// Each row's snapshots a second (the mean over its seconds held; 0: none held) and its seconds' flags.
    pub counts: Vec<u8>,
    pub flags: Vec<u8>,
}

/// The seconds held: the oldest and newest (None: none since the start or the last clear).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub oldest: i64,
    pub newest: i64,
}

struct Inner {
    /// `ROWS × STATS × BINS`: slot, statistic, bin (empty until the first row).
    data: Vec<u8>,
    /// Each slot's second (`i64::MIN`: never written).
    sec: Vec<i64>,
    count: Vec<u8>,
    flags: Vec<u8>,
    newest: Option<i64>,
    /// Rows before this second are gone (cleared).
    cleared: i64,
    /// Counted up at each clear.
    generation: u64,
}

impl Inner {
    fn slot(sec: i64) -> usize {
        sec.rem_euclid(ROWS as i64) as usize
    }

    /// Whether second `s` is held: written, not cleared, within the hour.
    fn has(&self, s: i64) -> bool {
        let Some(n) = self.newest else { return false };
        s <= n && s > n - ROWS as i64 && s >= self.cleared && self.sec[Self::slot(s)] == s
    }
}

/// A radio's hour.
pub struct Ring {
    inner: Mutex<Inner>,
    /// Pages to wake when a row is written or the ring cleared.
    subs: Mutex<Vec<Weak<Notify>>>,
}

impl Default for Ring {
    fn default() -> Self {
        Ring::new()
    }
}

impl Ring {
    pub fn new() -> Ring {
        Ring {
            inner: Mutex::new(Inner {
                data: Vec::new(),
                sec: vec![i64::MIN; ROWS],
                count: vec![0; ROWS],
                flags: vec![0; ROWS],
                newest: None,
                cleared: i64::MIN,
                generation: 0,
            }),
            subs: Mutex::new(Vec::new()),
        }
    }

    /// Wake `n` at each row written and at a clear (until it's dropped).
    pub fn subscribe(&self, n: &Arc<Notify>) {
        let mut s = self.subs.lock();
        s.retain(|w| w.strong_count() > 0);
        if !s.iter().any(|w| w.as_ptr() == Arc::as_ptr(n)) {
            s.push(Arc::downgrade(n));
        }
    }

    pub fn unsubscribe(&self, n: &Arc<Notify>) {
        self.subs.lock().retain(|w| w.strong_count() > 0 && w.as_ptr() != Arc::as_ptr(n));
    }

    fn wake(&self) {
        let mut s = self.subs.lock();
        s.retain(|w| match w.upgrade() {
            Some(n) => {
                n.notify_one();
                true
            }
            None => false,
        });
    }

    /// Write second `sec`'s row (each statistic `BINS` codes). A second older than the newest by an hour or more, or
    /// cleared, is dropped.
    pub fn put(&self, sec: i64, stats: [&[u8]; STATS], count: u8, flags: u8) {
        {
            let mut g = self.inner.lock();
            if sec < g.cleared || g.newest.is_some_and(|n| sec <= n - ROWS as i64) {
                return;
            }
            if g.data.is_empty() {
                g.data = vec![0; ROWS * STATS * BINS];
            }
            let slot = Inner::slot(sec);
            let base = slot * STATS * BINS;
            for (k, s) in stats.iter().enumerate() {
                g.data[base + k * BINS..base + (k + 1) * BINS].copy_from_slice(&s[..BINS]);
            }
            g.sec[slot] = sec;
            g.count[slot] = count;
            g.flags[slot] = flags;
            g.newest = Some(g.newest.map_or(sec, |n| n.max(sec)));
        }
        self.wake();
    }

    /// Everything before `now` (UTC s) gone: the hour starts again from there.
    pub fn clear(&self, now: i64) {
        {
            let mut g = self.inner.lock();
            g.cleared = now.max(g.newest.map_or(i64::MIN, |n| n + 1));
            g.generation += 1;
        }
        self.wake();
    }

    /// Counted up at each clear (a page's copy of an older generation is dropped).
    pub fn generation(&self) -> u64 {
        self.inner.lock().generation
    }

    /// The seconds held, oldest and newest.
    pub fn held(&self) -> Option<Held> {
        let g = self.inner.lock();
        let n = g.newest?;
        if n < g.cleared {
            return None;
        }
        let lo = (n - ROWS as i64 + 1).max(g.cleared);
        let oldest = (lo..=n).find(|&s| g.sec[Inner::slot(s)] == s)?;
        Some(Held { oldest, newest: n })
    }

    /// The newest second written (None before the first; it may be older than a clear).
    pub fn newest(&self) -> Option<i64> {
        self.inner.lock().newest
    }

    /// The rows `q` asks for, binned. Never more than `width × height` codes; at least one row and column when its
    /// span has any seconds and bins.
    pub fn query(&self, q: &Query) -> Image {
        let secs = (q.t1 - q.t0).clamp(0, ROWS as i64) as u32;
        let b0 = ((q.f0_hz / BIN_HZ + 0.5).floor().max(0.0) as usize).min(BINS);
        let b1 = (((q.f1_hz / BIN_HZ + 0.5).floor() + 1.0).max(0.0) as usize).min(BINS);
        let nbins = b1.saturating_sub(b0) as u32;
        if secs == 0 || nbins == 0 || q.width == 0 || q.height == 0 {
            return Image { t0: q.t0, secs_per_row: 1, first_bin: b0 as u32, bins_per_col: 1, ..Default::default() };
        }
        let spr = secs.div_ceil(q.height.max(1));
        let rows = secs.div_ceil(spr);
        let bpc = nbins.div_ceil(q.width.max(1));
        let cols = nbins.div_ceil(bpc);
        let mut img = Image {
            t0: q.t0,
            secs_per_row: spr,
            rows,
            first_bin: b0 as u32,
            bins_per_col: bpc,
            cols,
            data: vec![0; (rows * cols) as usize],
            counts: vec![0; rows as usize],
            flags: vec![0; rows as usize],
        };
        let g = self.inner.lock();
        if g.data.is_empty() {
            return img;
        }
        let lin = &*LIN;
        let st = q.stat as usize;
        let n = nbins as usize;
        // Per bin over a row's seconds: the mean's and the floor's power summed (then over those held), the peak's
        // strongest code.
        let mut acc = vec![0f32; n];
        let mut top = vec![0u8; n];
        for r in 0..rows {
            let s0 = q.t0 + (r * spr) as i64;
            let s1 = (s0 + spr as i64).min(q.t1);
            let mut held = 0u32;
            let mut snaps = 0u32;
            let mut flags = 0u8;
            acc.iter_mut().for_each(|x| *x = 0.0);
            top.iter_mut().for_each(|x| *x = 0);
            for s in s0..s1 {
                if !g.has(s) {
                    continue;
                }
                let slot = Inner::slot(s);
                held += 1;
                snaps += g.count[slot] as u32;
                flags |= g.flags[slot];
                let row = &g.data[(slot * STATS + st) * BINS + b0..(slot * STATS + st) * BINS + b0 + n];
                if q.stat == Stat::Peak {
                    for (t, &c) in top.iter_mut().zip(row) {
                        *t = (*t).max(c);
                    }
                } else {
                    for (a, &c) in acc.iter_mut().zip(row) {
                        *a += lin[c as usize];
                    }
                }
            }
            if held == 0 {
                continue;
            }
            img.counts[r as usize] = (snaps / held).min(255) as u8;
            img.flags[r as usize] = flags;
            let out = &mut img.data[(r * cols) as usize..((r + 1) * cols) as usize];
            for (c, o) in out.iter_mut().enumerate() {
                let a = c * bpc as usize;
                let b = (a + bpc as usize).min(n);
                *o = if q.stat == Stat::Peak {
                    if q.fmax {
                        top[a..b].iter().copied().max().unwrap_or(0)
                    } else {
                        code_of_power(top[a..b].iter().map(|&c| lin[c as usize]).sum::<f32>() / (b - a) as f32)
                    }
                } else {
                    let v = if q.fmax {
                        acc[a..b].iter().copied().fold(0f32, f32::max)
                    } else {
                        acc[a..b].iter().sum::<f32>() / (b - a) as f32
                    };
                    code_of_power(v / held as f32)
                };
            }
        }
        img
    }
}

/// Every radio's ring, by MAC.
static RINGS: LazyLock<Mutex<HashMap<[u8; 6], Arc<Ring>>>> = LazyLock::new(Default::default);

/// The radio's ring (made if it has none).
pub fn ring(mac: [u8; 6]) -> Arc<Ring> {
    RINGS.lock().entry(mac).or_default().clone()
}

/// The radio's ring, if it has one.
pub fn ring_of(mac: [u8; 6]) -> Option<Arc<Ring>> {
    RINGS.lock().get(&mac).cloned()
}

/// Let go of the rings nobody holds (no engine, no page) whose newest row is an hour old or more, or that have none:
/// their memory freed.
pub fn sweep(now: i64) {
    RINGS.lock().retain(|_, r| Arc::strong_count(r) > 1 || r.newest().is_some_and(|n| n > now - ROWS as i64));
}

/// One second being filled.
struct Second {
    sec: i64,
    n: usize,
    /// Each bin's power summed (mW).
    sum: Vec<f32>,
    peak: Vec<u8>,
    /// Each snapshot's codes, `MAX_PER_S × BINS` (snapshot, bin).
    vals: Vec<u8>,
    flags: u8,
    gain: Option<i8>,
}

impl Second {
    fn new() -> Box<Second> {
        Box::new(Second {
            sec: 0,
            n: 0,
            sum: vec![0.0; BINS],
            peak: vec![0; BINS],
            vals: vec![0; MAX_PER_S * BINS],
            flags: 0,
            gain: None,
        })
    }

    fn reset(&mut self, sec: i64) {
        self.sec = sec;
        self.n = 0;
        self.sum.iter_mut().for_each(|x| *x = 0.0);
        self.peak.iter_mut().for_each(|x| *x = 0);
        self.flags = 0;
        self.gain = None;
    }
}

/// The receive thread's share: snapshots into seconds, each finished second to the worker.
pub struct Accum {
    cur: Option<Box<Second>>,
    spare: Vec<Box<Second>>,
    to_worker: Option<crossbeam_channel::Sender<Box<Second>>>,
    back: crossbeam_channel::Receiver<Box<Second>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Accum {
    /// Rows into `ring`, from a worker thread of its own.
    pub fn new(ring: Arc<Ring>) -> std::io::Result<Accum> {
        let (tx, rx) = crossbeam_channel::unbounded::<Box<Second>>();
        let (btx, brx) = crossbeam_channel::unbounded::<Box<Second>>();
        let worker = std::thread::Builder::new().name("spectrogram".into()).spawn(move || {
            let mut w = Worker::default();
            for s in rx {
                w.finish(&s, &ring);
                let _ = btx.send(s);
            }
        })?;
        Ok(Accum { cur: None, spare: Vec::new(), to_worker: Some(tx), back: brx, worker: Some(worker) })
    }

    /// One snapshot's power (linear, a full-scale sine 1: [`dsp::snapshot`]'s), at `utc_ns` (its middle sample):
    /// `to_dbm` dB brings it to dBm at the antenna (its gain taken off); `gain` the LNA's (a change within a second
    /// is flagged); `flags` what held as it was taken (keyed, clipped).
    pub fn add(&mut self, power: &[f32], utc_ns: i64, to_dbm: f32, gain: i8, flags: u8) {
        let sec = utc_ns.div_euclid(1_000_000_000);
        match &self.cur {
            // (the host's clock stepped back: dropped until it's past the second being filled)
            Some(c) if sec < c.sec => return,
            Some(c) if sec > c.sec => self.finish(),
            _ => {}
        }
        if self.cur.is_none() {
            while let Ok(s) = self.back.try_recv() {
                self.spare.push(s);
            }
            let mut s = self.spare.pop().unwrap_or_else(Second::new);
            s.reset(sec);
            self.cur = Some(s);
        }
        let s = self.cur.as_mut().unwrap();
        if s.n >= MAX_PER_S {
            return;
        }
        if s.gain.is_some_and(|g| g != gain) {
            s.flags |= FLAG_GAIN;
        }
        s.gain = Some(gain);
        s.flags |= flags;
        let k = 10f32.powf(to_dbm / 10.0);
        let vals = &mut s.vals[s.n * BINS..(s.n + 1) * BINS];
        for (((&p, sum), peak), v) in power[..BINS].iter().zip(s.sum.iter_mut()).zip(s.peak.iter_mut()).zip(vals) {
            let c = code(dsp::db::power_db(p) + to_dbm);
            *sum += p * k;
            *peak = (*peak).max(c);
            *v = c;
        }
        s.n += 1;
    }

    /// The second being filled, finished if `now_ns` is past it by more than a second (the snapshots stopped).
    pub fn tick(&mut self, now_ns: i64) {
        if self.cur.as_ref().is_some_and(|c| now_ns.div_euclid(1_000_000_000) > c.sec + 1) {
            self.finish();
        }
    }

    fn finish(&mut self) {
        if let Some(s) = self.cur.take() {
            if s.n == 0 {
                self.spare.push(s);
            } else if let Some(t) = &self.to_worker {
                let _ = t.send(s);
            }
        }
    }
}

impl Drop for Accum {
    fn drop(&mut self) {
        self.finish();
        self.to_worker = None;
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

/// The worker's share: a finished second's mean and floor, into the ring.
#[derive(Default)]
struct Worker {
    mean: Vec<u8>,
    floor: Vec<u8>,
    col: Vec<u8>,
}

impl Worker {
    fn finish(&mut self, s: &Second, ring: &Ring) {
        let n = s.n;
        if n == 0 {
            return;
        }
        self.mean.resize(BINS, 0);
        self.floor.resize(BINS, 0);
        self.col.resize(n, 0);
        let q = ((n - 1) as f32 * FLOOR_Q).round() as usize;
        for b in 0..BINS {
            self.mean[b] = code_of_power(s.sum[b] / n as f32);
            for (i, v) in self.col.iter_mut().enumerate() {
                *v = s.vals[i * BINS + b];
            }
            let (_, f, _) = self.col.select_nth_unstable(q);
            self.floor[b] = *f;
        }
        ring.put(s.sec, [&self.mean, &s.peak, &self.floor], n.min(255) as u8, s.flags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NS: i64 = 1_000_000_000;
    /// A time in 2026 (UTC s).
    const T: i64 = 1_798_000_000;

    /// A full-band snapshot's power (as dsp::snapshot gives it) at `dbm` in every bin, with `extra` bins elsewhere.
    fn flat(dbfs: f32, extra: &[(usize, f32)]) -> Vec<f32> {
        let mut p = vec![10f32.powf(dbfs / 10.0); dsp::snapshot::BINS];
        for &(b, d) in extra {
            p[b] = 10f32.powf(d / 10.0);
        }
        p
    }

    /// Run `f` with an accumulator into a fresh ring, then wait for the worker: the ring.
    fn run(f: impl FnOnce(&mut Accum)) -> Arc<Ring> {
        let ring = Arc::new(Ring::new());
        let mut a = Accum::new(ring.clone()).unwrap();
        f(&mut a);
        drop(a);
        ring
    }

    fn one(ring: &Ring, sec: i64, stat: Stat, bin: usize) -> (Option<f32>, u8, u8) {
        let f = bin as f64 * BIN_HZ;
        let img =
            ring.query(&Query { t0: sec, t1: sec + 1, f0_hz: f, f1_hz: f, width: 1, height: 1, stat, fmax: true });
        assert_eq!((img.rows, img.cols), (1, 1));
        (dbm(img.data[0]), img.counts[0], img.flags[0])
    }

    #[test]
    fn codes_round_trip_in_half_db_and_clamp() {
        assert_eq!(code(DB_MIN), 1);
        assert_eq!(code(DB_MIN + 0.24), 1);
        assert_eq!(code(DB_MIN + 0.26), 2);
        assert_eq!(code(-300.0), 1);
        assert_eq!(code(10.0), 255);
        assert_eq!(dbm(255), Some(-28.0));
        assert_eq!(dbm(0), None);
        for c in 1..=255u8 {
            assert_eq!(code(dbm(c).unwrap()), c);
        }
    }

    #[test]
    fn snapshots_land_in_the_utc_second_of_their_middle_with_the_gain_taken_off() {
        // −100 dBFS at a gain giving −90 dBm: every second at −90; a second edge to the nanosecond.
        let ring = run(|a| {
            for k in 0..100 {
                a.add(&flat(-100.0, &[]), T * NS + k * 10_000_000, 10.0, 20, 0);
            }
            a.add(&flat(-100.0, &[]), (T + 1) * NS - 1, 10.0, 20, 0);
            for k in 0..50 {
                a.add(&flat(-110.0, &[]), (T + 1) * NS + k * 10_000_000, 20.0, 30, 0);
            }
        });
        for st in [Stat::Mean, Stat::Peak, Stat::Floor] {
            let (d, n, fl) = one(&ring, T, st, 1000);
            assert_eq!((d, n, fl), (Some(-90.0), 101, 0), "{st:?}");
            let (d, n, fl) = one(&ring, T + 1, st, 1000);
            assert_eq!((d, n, fl), (Some(-90.0), 50, 0), "another gain, the same level: {st:?}");
        }
        assert_eq!(ring.held(), Some(Held { oldest: T, newest: T + 1 }));
    }

    #[test]
    fn mean_peak_and_floor_tell_a_burst_a_carrier_and_keying_apart() {
        // Noise at −120; bin 10 a carrier at −80 all second; bin 20 one snapshot at −60 (a burst); bin 30 keyed at
        // −90 for 40 of the 100 snapshots (CW).
        let ring = run(|a| {
            for k in 0..100usize {
                let mut extra = vec![(10, -80.0)];
                if k == 37 {
                    extra.push((20, -60.0));
                }
                if k % 5 < 2 {
                    extra.push((30, -90.0));
                }
                a.add(&flat(-120.0, &extra), T * NS + k as i64 * 10_000_000, 0.0, 0, 0);
            }
        });
        let at = |st, b| one(&ring, T, st, b).0.unwrap();
        // The carrier: −80 in all three.
        for st in [Stat::Mean, Stat::Peak, Stat::Floor] {
            assert_eq!(at(st, 10), -80.0, "{st:?}");
        }
        // The burst: 20 dB down in the mean (1 of 100 at +60 dB), whole in the peak, gone from the floor.
        assert!((at(Stat::Mean, 20) - -80.0).abs() <= 0.5, "{}", at(Stat::Mean, 20));
        assert_eq!(at(Stat::Peak, 20), -60.0);
        assert_eq!(at(Stat::Floor, 20), -120.0);
        // Keying 40%: the mean 4 dB under the key-down level, the peak at it, the floor the noise's.
        assert!((at(Stat::Mean, 30) - -94.0).abs() <= 0.5, "{}", at(Stat::Mean, 30));
        assert_eq!(at(Stat::Peak, 30), -90.0);
        assert_eq!(at(Stat::Floor, 30), -120.0);
    }

    #[test]
    fn flags_follow_the_second_they_happened_in() {
        let ring = run(|a| {
            a.add(&flat(-100.0, &[]), T * NS, 0.0, 20, 0);
            a.add(&flat(-100.0, &[]), T * NS + 5, 0.0, 20, FLAG_KEYED);
            a.add(&flat(-100.0, &[]), (T + 1) * NS, 0.0, 20, 0);
            a.add(&flat(-100.0, &[]), (T + 1) * NS + 5, 0.0, 26, FLAG_CLIPPED);
            a.add(&flat(-100.0, &[]), (T + 2) * NS, 0.0, 26, 0);
        });
        assert_eq!(one(&ring, T, Stat::Mean, 5).2, FLAG_KEYED);
        assert_eq!(one(&ring, T + 1, Stat::Mean, 5).2, FLAG_GAIN | FLAG_CLIPPED);
        assert_eq!(one(&ring, T + 2, Stat::Mean, 5).2, 0);
    }

    #[test]
    fn a_clock_stepping_back_drops_snapshots_until_it_is_past_the_second_again() {
        let ring = run(|a| {
            a.add(&flat(-100.0, &[]), (T + 5) * NS, 0.0, 0, 0);
            a.add(&flat(-50.0, &[]), (T + 3) * NS, 0.0, 0, 0);
            a.add(&flat(-100.0, &[]), (T + 5) * NS + 1, 0.0, 0, 0);
        });
        assert_eq!(one(&ring, T + 5, Stat::Peak, 9), (Some(-100.0), 2, 0));
        assert_eq!(one(&ring, T + 3, Stat::Peak, 9), (None, 0, 0));
    }

    #[test]
    fn a_second_is_finished_once_the_snapshots_stop() {
        let ring = Arc::new(Ring::new());
        let mut a = Accum::new(ring.clone()).unwrap();
        a.add(&flat(-100.0, &[]), T * NS, 0.0, 0, 0);
        a.tick((T + 1) * NS + 500_000_000);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(ring.newest(), None, "a second and a half on: it may yet come");
        a.tick((T + 2) * NS);
        for _ in 0..100 {
            if ring.newest().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(ring.newest(), Some(T));
    }

    /// A ring whose second s, bin b reads `f(s, b)` dBm in every statistic.
    fn filled(secs: std::ops::Range<i64>, f: impl Fn(i64, usize) -> f32) -> Ring {
        let ring = Ring::new();
        let mut row = vec![0u8; BINS];
        for s in secs {
            for (b, c) in row.iter_mut().enumerate() {
                *c = code(f(s, b));
            }
            ring.put(s, [&row, &row, &row], 100, 0);
        }
        ring
    }

    #[test]
    fn a_query_is_never_more_than_its_pixels_and_never_finer_than_a_second_or_a_bin() {
        let ring = filled(T..T + 3600, |_, _| -100.0);
        let all = Query {
            t0: T,
            t1: T + 3600,
            f0_hz: 0.0,
            f1_hz: 30.72e6,
            width: 1500,
            height: 900,
            stat: Stat::Mean,
            fmax: true,
        };
        let img = ring.query(&all);
        assert_eq!((img.secs_per_row, img.rows, img.bins_per_col, img.cols, img.first_bin), (4, 900, 5, 1311, 0));
        assert!(img.data.len() <= 1500 * 900);
        assert!(img.data.iter().all(|&c| dbm(c) == Some(-100.0)));
        // Zoomed past a second and a bin: one row a second, one column a bin.
        let q = Query { t0: T + 100, t1: T + 130, f0_hz: 14.0e6, f1_hz: 14.35e6, width: 1500, height: 900, ..all };
        let img = ring.query(&q);
        assert_eq!((img.secs_per_row, img.rows, img.bins_per_col), (1, 30, 1));
        assert_eq!(img.first_bin, (14.0e6 / BIN_HZ).round() as u32);
        assert_eq!(img.cols, (14.35e6 / BIN_HZ).round() as u32 - img.first_bin + 1);
        // Past the band's top and before the hour: clamped, nothing there.
        let img = ring.query(&Query { t0: T - 10, t1: T - 5, f0_hz: 40e6, f1_hz: 50e6, ..all });
        assert_eq!(img.cols, 0);
    }

    #[test]
    fn rows_and_columns_combine_as_each_statistic_should() {
        // Bins 0..4 of second T: −100, −90, −100, −100; second T+1 all −100.
        let ring = filled(T..T + 2, |s, b| if s == T && b == 1 { -90.0 } else { -100.0 });
        let q = |stat, fmax| {
            let img = ring.query(&Query {
                t0: T,
                t1: T + 2,
                f0_hz: 0.0,
                f1_hz: 3.0 * BIN_HZ,
                width: 1,
                height: 1,
                stat,
                fmax,
            });
            assert_eq!((img.secs_per_row, img.bins_per_col), (2, 4));
            dbm(img.data[0]).unwrap()
        };
        // Peak: the strongest anywhere.
        assert_eq!(q(Stat::Peak, true), -90.0);
        // Mean over time (10 and 1 → 5.5), then the strongest column: 10·log10(5.5) − 100 = −92.6.
        assert!((q(Stat::Mean, true) - -92.6).abs() <= 0.25, "{}", q(Stat::Mean, true));
        // Mean over both: (5.5 + 3) / 4 → −96.7.
        assert!((q(Stat::Mean, false) - -96.7).abs() <= 0.3, "{}", q(Stat::Mean, false));
        assert_eq!(q(Stat::Floor, true), q(Stat::Mean, true));
    }

    #[test]
    fn gaps_stay_gaps_and_partial_rows_count_only_what_is_held() {
        let ring = filled(T..T + 10, |_, _| -100.0);
        let q =
            Query { t0: T, t1: T + 20, f0_hz: 0.0, f1_hz: 1e6, width: 10, height: 20, stat: Stat::Mean, fmax: true };
        let img = ring.query(&q);
        assert_eq!(img.rows, 20);
        assert!(img.counts[..10].iter().all(|&n| n == 100));
        assert!(img.counts[10..].iter().all(|&n| n == 0));
        assert!(img.data[10 * img.cols as usize..].iter().all(|&c| c == 0));
        // Two rows of 10 s: the first held whole, the second not at all.
        let img = ring.query(&Query { height: 2, ..q });
        assert_eq!(img.counts, vec![100, 0]);
    }

    #[test]
    fn the_hour_rolls_and_old_or_cleared_rows_are_gone() {
        let ring = filled(T..T + 3700, |s, _| if s < T + 100 { -60.0 } else { -100.0 });
        assert_eq!(ring.held(), Some(Held { oldest: T + 100, newest: T + 3699 }));
        let img = ring.query(&Query {
            t0: T,
            t1: T + 100,
            f0_hz: 0.0,
            f1_hz: 1e6,
            width: 4,
            height: 100,
            stat: Stat::Peak,
            fmax: true,
        });
        assert!(img.data.iter().all(|&c| c == 0), "the first 100 s were overwritten an hour on");
        // A late second older than the hour: dropped.
        ring.put(T + 50, [&vec![200; BINS], &vec![200; BINS], &vec![200; BINS]], 100, 0);
        assert_eq!(ring.held(), Some(Held { oldest: T + 100, newest: T + 3699 }));
        let g = ring.generation();
        ring.clear(T + 3700);
        assert_eq!(ring.held(), None);
        assert_eq!(ring.generation(), g + 1);
        ring.put(T + 3699, [&vec![200; BINS], &vec![200; BINS], &vec![200; BINS]], 100, 0);
        assert_eq!(ring.held(), None, "a row from before the clear stays out");
        ring.put(T + 3700, [&vec![200; BINS], &vec![200; BINS], &vec![200; BINS]], 100, 0);
        assert_eq!(ring.held(), Some(Held { oldest: T + 3700, newest: T + 3700 }));
    }

    /// Whether `n` has been woken since it was last asked (a permit stored).
    fn woken(n: &Notify) -> bool {
        use std::future::Future;
        let mut f = std::pin::pin!(n.notified());
        f.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())).is_ready()
    }

    #[test]
    fn pages_are_woken_by_rows_and_clears() {
        let ring = Ring::new();
        let n = Arc::new(Notify::new());
        ring.subscribe(&n);
        ring.subscribe(&n);
        assert_eq!(ring.subs.lock().len(), 1);
        assert!(!woken(&n));
        ring.put(T, [&vec![9; BINS], &vec![9; BINS], &vec![9; BINS]], 1, 0);
        assert!(woken(&n), "by a row");
        ring.clear(T + 1);
        assert!(woken(&n), "by a clear");
        ring.unsubscribe(&n);
        assert!(ring.subs.lock().is_empty());
        ring.put(T + 1, [&vec![9; BINS], &vec![9; BINS], &vec![9; BINS]], 1, 0);
        assert!(!woken(&n));
    }

    /// What it costs: a snapshot's share on the receive thread, a second's on the worker, the biggest query.
    /// `cargo test --release -p engine spectrogram::tests::cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn cost() {
        use std::time::Instant;
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32
        };
        let snaps: Vec<Vec<f32>> =
            (0..100).map(|_| (0..dsp::snapshot::BINS).map(|_| 1e-11 * (1.0 + 20.0 * noise())).collect()).collect();
        let ring = Arc::new(Ring::new());
        let mut a = Accum::new(ring.clone()).unwrap();
        let t = Instant::now();
        for s in 0..30i64 {
            for (k, p) in snaps.iter().enumerate() {
                a.add(p, (T + s) * NS + k as i64 * 10_000_000, 0.0, 20, 0);
            }
        }
        let per = t.elapsed().as_secs_f64() / 3000.0;
        drop(a);
        let mut w = Worker::default();
        let mut sec = Second::new();
        sec.n = 100;
        let t = Instant::now();
        for _ in 0..10 {
            w.finish(&sec, &ring);
        }
        let fin = t.elapsed().as_secs_f64() / 10.0;
        let full = filled(T..T + 3600, |s, b| -120.0 + ((s as usize * 7 + b * 13) % 40) as f32);
        let q = Query {
            t0: T,
            t1: T + 3600,
            f0_hz: 0.0,
            f1_hz: 30.72e6,
            width: 1500,
            height: 900,
            stat: Stat::Mean,
            fmax: true,
        };
        let t = Instant::now();
        let img = full.query(&q);
        let qt = t.elapsed().as_secs_f64();
        let t = Instant::now();
        let _ = full.query(&Query { t0: T + 3599, t1: T + 3600, height: 1, ..q });
        let live = t.elapsed().as_secs_f64();
        println!(
            "snapshot {:.0} µs ({:.2}% of a core at 100/s); second's end {:.2} ms; hour query {:.1} ms ({} B); live row {:.0} µs",
            per * 1e6,
            per * 100.0 * 100.0,
            fin * 1e3,
            qt * 1e3,
            img.data.len(),
            live * 1e6
        );
    }

    #[test]
    fn rings_are_kept_by_radio_and_let_go_of_an_hour_after_their_last_row() {
        let mac = [0xfe, 1, 2, 3, 4, 0x5a];
        let r = ring(mac);
        assert!(Arc::ptr_eq(&r, &ring(mac)));
        r.put(T, [&vec![9; BINS], &vec![9; BINS], &vec![9; BINS]], 1, 0);
        sweep(T + 7200);
        assert!(ring_of(mac).is_some(), "held by an engine (here, the test)");
        drop(r);
        sweep(T + 100);
        assert!(ring_of(mac).is_some(), "its row isn't an hour old");
        sweep(T + 3600);
        assert!(ring_of(mac).is_none());
    }
}
