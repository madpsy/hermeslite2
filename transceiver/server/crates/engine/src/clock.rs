//! The clock reference's supervision, on the command thread: an external reference must give 76.8 MHz (±300 ppm,
//! against the host's clock) a few seconds after the switch and keep it (±500 ppm), and the chip must keep its
//! settings; otherwise back to the crystal, and a retry later (60 s, doubling to 30 min).

use crate::{Options, Status};
use hl2::clock::{Clock, RefIn, RefOut};
use hl2::io::Control;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

const ADC_HZ: f64 = 76.8e6;

/// Where a pairing of a tick with an arrival came from. Each is a bound: the datagram can't have arrived before its
/// tick was, so the least-delayed pairing places the ticks best.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// A stream frame showing a new ADC status window: the radio latches window w at tick w * 2^16, exactly, and the
    /// first frame after that carries it. Thousands of frames a second, in every build of the gateware.
    Window,
    /// The TX status (HLS1): its tick is read as the datagram is made, then sent at once (every 100 ms while TX is
    /// allowed; on a change otherwise).
    Status,
    /// A full-band snapshot, once its last chunk is in: paced at most one group every 1,024 ticks, that chunk can't
    /// leave before [`SNAP_LAST`] ticks after the snapshot's first sample.
    Snapshot,
}

/// The earliest a snapshot's last chunk can leave the radio, in ticks after its first sample: chunk 0 holds samples
/// 0-29, and each of the 546 chunks after it waits at least 1,024 ticks for the one before.
pub const SNAP_LAST: u64 = 546 * 1024 + 29;

/// The radio's ticks against the host's clock: the least-delayed pairing in each 100 ms, the last 15 s.
pub struct Ticks {
    v: VecDeque<(Instant, u64)>,
    /// The radio's ticks a second, as measured (the nominal 76.8 MHz until a measurement is had).
    hz: f64,
    measured: Option<Instant>,
    /// When each source last gave a pairing.
    seen: [Option<Instant>; 3],
}

impl Default for Ticks {
    fn default() -> Ticks {
        Ticks { v: VecDeque::new(), hz: ADC_HZ, measured: None, seen: [None; 3] }
    }
}

/// What the tick clock has to go on: its sources lately, and the radio's clock as measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TickInfo {
    /// Sources seen in the last 2 s: "window", "status", "snapshot".
    pub sources: Vec<&'static str>,
    /// The radio's clock against this machine's, ppm (None: not measured yet).
    pub ppm: Option<f64>,
}

impl Ticks {
    #[cfg(test)]
    pub fn add(&mut self, t: Instant, tick: u64) {
        self.add_from(t, tick, Source::Snapshot);
    }

    /// A pairing: `tick` happened at `t` or before. Within 100 ms of the last one kept, it replaces it if it's the
    /// tighter bound (arrived the less late for its tick).
    pub fn add_from(&mut self, t: Instant, tick: u64, src: Source) {
        self.seen[src as usize] = Some(t);
        if let Some(&(b, k)) = self.v.back() {
            if t >= b && t.duration_since(b) < Duration::from_millis(100) {
                // (later by the clock than the ticks say: a looser bound)
                if t.duration_since(b).as_secs_f64() < tick.wrapping_sub(k) as i64 as f64 / self.hz {
                    *self.v.back_mut().unwrap() = (t, tick);
                }
                return;
            }
            if t < b {
                // (a datagram read out of order: it can still be the tighter bound for the last slot)
                if b.duration_since(t) < Duration::from_millis(100)
                    && (k as i64 - tick as i64) as f64 / self.hz > b.duration_since(t).as_secs_f64()
                {
                    *self.v.back_mut().unwrap() = (t, tick);
                }
                return;
            }
        }
        self.v.push_back((t, tick));
        while self.v.front().is_some_and(|&(f, _)| t.duration_since(f) > Duration::from_secs(15)) {
            self.v.pop_front();
        }
        // (the radio's clock measured again every few seconds: a reference a few hundred ppm off moves a tick
        // placed 5 s from the last pairing by a millisecond or more at the nominal rate)
        if self.measured.is_none_or(|m| t.duration_since(m) >= Duration::from_secs(5)) {
            self.measured = Some(t);
            self.hz =
                self.rate_robust(Duration::from_secs(10)).filter(|r| (r / ADC_HZ - 1.0).abs() < 2e-3).unwrap_or(ADC_HZ);
        }
    }

    /// When a tick was at the antenna, by the host's clock: each pairing of the last 5 s bounds it from above (it
    /// can't have arrived before it was taken), so the tightest bound wins, counted at the radio's measured rate.
    /// None with no pairing for 2 s (the stream stopped: ticks may start again from 0), or for a tick more than a
    /// minute from them.
    pub fn instant_of(&self, tick: u64) -> Option<Instant> {
        let f = self.hz;
        let &(last_t, last_k) = self.v.back()?;
        if last_t.elapsed() > Duration::from_secs(2) {
            return None;
        }
        // (seconds after last_t when tick last_k was taken)
        let at_last = self
            .v
            .iter()
            .filter(|&&(t, _)| last_t.duration_since(t) <= Duration::from_secs(5))
            .map(|&(t, k)| -last_t.duration_since(t).as_secs_f64() + (last_k as f64 - k as f64) / f)
            .fold(f64::INFINITY, f64::min);
        let dt = at_last + (tick as f64 - last_k as f64) / f;
        if !dt.is_finite() || dt.abs() > 60.0 {
            return None;
        }
        Some(if dt >= 0.0 { last_t + Duration::from_secs_f64(dt) } else { last_t - Duration::from_secs_f64(-dt) })
    }

    /// The radio's tick at a moment by the host's clock (fractional): `instant_of` turned round, on the same tightest
    /// bound. None as `instant_of` is.
    pub fn tick_at(&self, at: Instant) -> Option<f64> {
        let f = self.hz;
        let &(last_t, last_k) = self.v.back()?;
        if last_t.elapsed() > Duration::from_secs(2) {
            return None;
        }
        let at_last = self
            .v
            .iter()
            .filter(|&&(t, _)| last_t.duration_since(t) <= Duration::from_secs(5))
            .map(|&(t, k)| -last_t.duration_since(t).as_secs_f64() + (last_k as f64 - k as f64) / f)
            .fold(f64::INFINITY, f64::min);
        let since = if at >= last_t {
            at.duration_since(last_t).as_secs_f64()
        } else {
            -last_t.duration_since(at).as_secs_f64()
        };
        let dt = since - at_last;
        if !dt.is_finite() || dt.abs() > 60.0 {
            return None;
        }
        Some(last_k as f64 + dt * f)
    }

    /// The sources lately, and the radio's clock as measured.
    pub fn info(&self) -> TickInfo {
        const NAMES: [&str; 3] = ["window", "status", "snapshot"];
        let sources = (0..3)
            .filter(|&i| self.seen[i].is_some_and(|t| t.elapsed() < Duration::from_secs(2)))
            .map(|i| NAMES[i])
            .collect();
        TickInfo { sources, ppm: self.measured.filter(|_| self.hz != ADC_HZ).map(|_| (self.hz / ADC_HZ - 1.0) * 1e6) }
    }

    fn clear(&mut self) {
        self.v.clear();
        self.hz = ADC_HZ;
        self.measured = None;
    }

    fn age(&self) -> Option<Duration> {
        self.v.back().map(|&(t, _)| t.elapsed())
    }

    /// Ticks a second over the last `span`, robustly. A snapshot can arrive late (the network, a busy host: tens of
    /// milliseconds at times) but never early, so each second's least-delayed snapshot gives a point on the lower
    /// envelope of (arrival - tick time), and the rate is the median of the envelope's slopes between points 3 s
    /// apart: a least-squares fit through the arrivals read a few milliseconds of host delay as hundreds of ppm,
    /// while this reads them as nothing. One step (a brief glitch of the clock) spoils at most 3 of the slopes.
    fn rate_robust(&self, span: Duration) -> Option<f64> {
        const GAP: usize = 3;
        let &(last_t, last_k) = self.v.back()?;
        let secs = span.as_secs().max(GAP as u64 + 1) as usize;
        // (seconds before the last snapshot, arrival minus tick time): the least-delayed of each second
        let env: Vec<Option<(f64, f64)>> = (0..secs)
            .map(|k| {
                let end = last_t.checked_sub(Duration::from_secs(k as u64))?;
                self.v
                    .iter()
                    .filter(|&&(t, _)| t <= end && end.duration_since(t) < Duration::from_secs(1))
                    .map(|&(t, tick)| {
                        let x = -last_t.duration_since(t).as_secs_f64();
                        (x, x - (tick as i64 - last_k as i64) as f64 / ADC_HZ)
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
            })
            .collect();
        let mut r: Vec<f64> = (0..secs - GAP)
            .filter_map(|i| {
                let ((xa, da), (xb, db)) = (env[i]?, env[i + GAP]?);
                Some(ADC_HZ * (1.0 - (da - db) / (xa - xb)))
            })
            .collect();
        if r.len() < (secs - GAP).div_ceil(2) {
            return None;
        }
        r.sort_by(|a, b| a.total_cmp(b));
        Some(r[r.len() / 2])
    }

    /// Ticks a second over the last `span` (a least-squares fit, so a datagram's late arrival hardly counts).
    #[allow(dead_code)]
    fn rate(&self, span: Duration) -> Option<f64> {
        let (last_t, _) = *self.v.back()?;
        let pts: Vec<(f64, f64)> = self
            .v
            .iter()
            .filter(|&&(t, _)| last_t.duration_since(t) <= span)
            .map(|&(t, k)| (-(last_t.duration_since(t).as_secs_f64()), k as f64))
            .collect();
        if pts.len() < 10 || pts.first().is_none_or(|p| -p.0 < span.as_secs_f64() * 0.8) {
            return None;
        }
        let n = pts.len() as f64;
        let (mx, my) = (pts.iter().map(|p| p.0).sum::<f64>() / n, pts.iter().map(|p| p.1).sum::<f64>() / n);
        let (mut sxy, mut sxx) = (0.0, 0.0);
        for &(x, y) in &pts {
            sxy += (x - mx) * (y - my);
            sxx += (x - mx) * (x - mx);
        }
        (sxx > 0.0).then(|| sxy / sxx)
    }
}

#[derive(PartialEq)]
enum State {
    Idle,
    Verify,
    Locked,
    Failed,
}

pub struct Supervisor {
    clock: Option<Clock>,
    want_in: RefIn,
    want_out: RefOut,
    state: State,
    applied: Instant,
    checked: Instant,
    retry: Instant,
    backoff: Duration,
    last_tick: Instant,
    ticks: Arc<Mutex<Ticks>>,
    status: Arc<Mutex<Status>>,
    /// The radio, for the log.
    who: String,
    /// Rate checks out of range in a row (two fail it).
    bad_rate: u32,
}

impl Supervisor {
    /// Reads the chip and sets the configured reference (before the stream starts).
    pub fn start(
        ctl: &Control,
        who: String,
        opts: &Options,
        ticks: Arc<Mutex<Ticks>>,
        status: Arc<Mutex<Status>>,
    ) -> Supervisor {
        let now = Instant::now();
        let mut s = Supervisor {
            clock: None,
            want_in: opts.ref_in,
            want_out: opts.ref_out,
            state: State::Idle,
            applied: now,
            checked: now,
            retry: now,
            backoff: Duration::from_secs(60),
            last_tick: now,
            ticks,
            status,
            who,
            bad_rate: 0,
        };
        match Clock::init(ctl, opts.clock_state.as_deref(), opts.ref_in) {
            Ok(c) => s.clock = Some(c),
            Err(e) => {
                tracing::error!("clock {}: can't read the clock chip: {e}", s.who);
                s.publish("crystal (the clock chip can't be read)".into(), None);
                return s;
            }
        }
        s.apply(ctl);
        s
    }

    fn publish(&self, what: String, ppm: Option<f64>) {
        let mut st = self.status.lock();
        st.clock = what;
        st.clock_out = self.clock.as_ref().map(|c| c.cur_out.name()).unwrap_or("off").into();
        st.clock_ppm = ppm;
    }

    fn apply(&mut self, ctl: &Control) {
        let Some(c) = self.clock.as_mut() else { return };
        if !c.differs(self.want_in, self.want_out) && self.state != State::Failed {
            // Already so (a previous run's setting, kept): checked as if just set.
            let n = c.cur_in.name();
            self.applied = Instant::now();
            self.checked = self.applied;
            self.state = if self.want_in == RefIn::Crystal { State::Idle } else { State::Verify };
            self.publish(if self.state == State::Verify { format!("{n}: checking") } else { n.into() }, None);
            return;
        }
        tracing::info!("clock {}: input {}, CL2 output {}", self.who, self.want_in.name(), self.want_out.name());
        let was = c.cur_in;
        if let Err(e) = c.apply(ctl, self.want_in, self.want_out) {
            self.fail(ctl, &format!("({e})"));
            return;
        }
        if self.want_in != was {
            self.ticks.lock().clear();
        }
        self.applied = Instant::now();
        self.checked = self.applied;
        self.state = if self.want_in == RefIn::Crystal { State::Idle } else { State::Verify };
        let what =
            if self.state == State::Verify { format!("{}: checking", self.want_in.name()) } else { "crystal".into() };
        self.publish(what, None);
    }

    fn fail(&mut self, ctl: &Control, why: &str) {
        tracing::warn!("clock {}: {} {why}", self.who, self.want_in.name());
        self.bad_rate = 0;
        if let Some(c) = self.clock.as_mut() {
            if let Err(e) = c.restore(ctl, "the external reference failed") {
                tracing::error!("clock {}: {e}", self.who);
            }
            if self.want_out != RefOut::Off
                && let Err(e) = c.set_out(ctl, self.want_out)
            {
                tracing::error!("clock {}: {e}", self.who);
            }
        }
        self.ticks.lock().clear();
        self.state = State::Failed;
        self.retry = Instant::now() + self.backoff;
        tracing::warn!("clock {}: retrying in {} s", self.who, self.backoff.as_secs());
        self.publish(
            format!("crystal ({} {why}; retrying in {} s)", self.want_in.name(), self.backoff.as_secs()),
            None,
        );
        self.backoff = (self.backoff * 2).min(Duration::from_secs(1_800));
    }

    /// A new reference while running (the user's choice): applied at once, the retry back-off starting again.
    pub fn set(&mut self, ctl: &Control, want_in: RefIn, want_out: RefOut) {
        if want_in == self.want_in && want_out == self.want_out {
            return;
        }
        self.want_in = want_in;
        self.want_out = want_out;
        self.backoff = Duration::from_secs(60);
        self.bad_rate = 0;
        if self.state == State::Failed {
            self.state = State::Idle;
        }
        self.apply(ctl);
    }

    /// Called often from the command thread: does its work once a second.
    pub fn tick(&mut self, ctl: &Control) {
        let now = Instant::now();
        if now.duration_since(self.last_tick) < Duration::from_secs(1) || self.clock.is_none() {
            return;
        }
        self.last_tick = now;
        match self.state {
            State::Idle => return,
            State::Failed => {
                if now >= self.retry {
                    self.state = State::Idle;
                    self.apply(ctl);
                }
                return;
            }
            _ => {}
        }
        let age = self.ticks.lock().age();
        if now.duration_since(self.applied) > Duration::from_secs(5) && age.is_none_or(|a| a > Duration::from_secs(3)) {
            self.fail(ctl, "stopped the radio's data (no ADC clock?)");
            return;
        }
        if now.duration_since(self.checked) >= Duration::from_secs(10) {
            self.checked = now;
            tracing::trace!("clock {}: reading the chip's registers", self.who);
            let r = self.clock.as_ref().unwrap().still_set(ctl);
            tracing::trace!("clock {}: read them", self.who);
            match r {
                // (read again before acting: a single read of 0x13 has come back 0x01 with the chip fine, and acting
                // on it puts the chip on its crystal, taking the reference from any radio clocked from its CL2)
                Ok(Some(why)) => match self.clock.as_ref().unwrap().still_set(ctl) {
                    Ok(Some(_)) => return self.fail(ctl, &why),
                    Ok(None) => {
                        tracing::warn!("clock {}: a misread of the clock chip, read again fine ({why})", self.who)
                    }
                    Err(e) => tracing::warn!("clock {}: can't read the chip: {e}", self.who),
                },
                Ok(None) => {}
                Err(e) => tracing::warn!("clock {}: can't read the chip: {e}", self.who),
            }
        }
        let name = self.want_in.name();
        if self.state == State::Verify {
            if now.duration_since(self.applied) < Duration::from_secs(7) {
                return;
            }
            let r = self.ticks.lock().rate_robust(Duration::from_secs(6));
            let Some(r) = r else {
                if now.duration_since(self.applied) > Duration::from_secs(20) {
                    self.fail(ctl, "could not be checked (no data from the radio)");
                }
                return;
            };
            let ppm = (r / ADC_HZ - 1.0) * 1e6;
            if ppm.abs() > 300.0 {
                self.bad_rate += 1;
                if self.bad_rate >= 2 {
                    return self.fail(ctl, &format!("gives an ADC clock of {:.6} MHz", r / 1e6));
                }
                return;
            }
            self.bad_rate = 0;
            self.state = State::Locked;
            self.backoff = Duration::from_secs(60);
            tracing::info!("clock {}: {name} locked ({ppm:+.1} ppm against the host's clock)", self.who);
            self.publish(format!("{name}: locked"), Some(ppm));
            return;
        }
        let r = self.ticks.lock().rate_robust(Duration::from_secs(10));
        if let Some(r) = r {
            let ppm = (r / ADC_HZ - 1.0) * 1e6;
            if ppm.abs() > 500.0 {
                self.bad_rate += 1;
                if self.bad_rate >= 2 {
                    return self.fail(ctl, &format!("lost? the ADC clock reads {:.6} MHz", r / 1e6));
                }
                return;
            }
            self.bad_rate = 0;
            self.publish(format!("{name}: locked"), Some(ppm));
        }
    }

    /// The engine is stopping: CL2's output stays (another radio may be locked to it); the input is left as is.
    pub fn stop(&mut self, _ctl: &Control) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tick_is_placed_by_its_least_delayed_snapshot() {
        // Snapshots every 100 ms over 4 s, ending now; each arrives 2-9 ms after it was taken, one 1 ms after.
        let now = Instant::now();
        let base = 1_000_000_000u64;
        let mut t = Ticks::default();
        for i in 0..40u64 {
            let taken = now - Duration::from_millis(4000 - 100 * i);
            let delay = if i == 17 { 1 } else { 2 + (i * 7) % 8 };
            t.v.push_back((taken + Duration::from_millis(delay), base + i * 7_680_000));
        }
        // tick of a sample taken 1.5 s before the last snapshot
        let k = base + 39 * 7_680_000 - 15 * 7_680_000;
        let want = now - Duration::from_millis(4000 - 100 * 39) - Duration::from_millis(1500);
        let got = t.instant_of(k).unwrap();
        let err = if got > want { got - want } else { want - got };
        assert!(err <= Duration::from_micros(1100), "{err:?}");
        // far from the snapshots, or with none lately: unknown
        assert!(t.instant_of(base + 39 * 7_680_000 + 76_800_000 * 61).is_none());
        let mut old = Ticks::default();
        old.v.push_back((now - Duration::from_secs(3), base));
        assert!(old.instant_of(base).is_none());
        assert!(old.tick_at(now).is_none());
        // tick_at turns instant_of round, to a tick or two (an Instant's nanoseconds).
        for k in [k, base + 39 * 7_680_000, base] {
            let back = t.tick_at(t.instant_of(k).unwrap()).unwrap();
            assert!((back - k as f64).abs() < 2.0, "{k}: {back}");
        }
        // Two radios' ticks at one moment: the difference stays as their counters' while they're on one clock.
        let mut b = Ticks::default();
        for &(at, k) in &t.v {
            b.v.push_back((at + Duration::from_micros(300), k + 123_456_789));
        }
        let at = now - Duration::from_millis(700);
        let kd = b.tick_at(at).unwrap() - t.tick_at(at).unwrap();
        assert!((kd - (123_456_789.0 - 0.0003 * ADC_HZ)).abs() < 2.0, "{kd}");
    }

    fn ticks(ppm: f64, glitch_at: Option<f64>) -> Ticks {
        let t0 = Instant::now();
        let mut t = Ticks::default();
        let mut tick = 0f64;
        for i in 0..150 {
            let s = i as f64 * 0.1;
            tick += 0.1 * ADC_HZ * (1.0 + ppm * 1e-6);
            if glitch_at.is_some_and(|g| (s - g).abs() < 0.05) {
                tick -= 0.04 * ADC_HZ; // 40 ms of ticks lost: a reference glitch
            }
            // Arrival jitter of a millisecond or so.
            let jitter = ((i * 7919) % 13) as f64 * 1e-4;
            t.add(t0 + Duration::from_secs_f64(s + jitter), tick as u64);
        }
        t
    }

    #[test]
    fn rate_is_measured_to_a_few_ppm() {
        for ppm in [-50.0, 0.0, 120.0] {
            let r = ticks(ppm, None).rate_robust(Duration::from_secs(10)).unwrap();
            let got = (r / ADC_HZ - 1.0) * 1e6;
            assert!((got - ppm).abs() < 30.0, "{ppm} ppm read as {got:.1}");
        }
    }

    #[test]
    fn one_glitch_does_not_read_as_a_wrong_clock() {
        let t = ticks(0.0, Some(9.0));
        let plain = t.rate(Duration::from_secs(10)).unwrap();
        let robust = t.rate_robust(Duration::from_secs(10)).unwrap();
        assert!(((plain / ADC_HZ - 1.0) * 1e6).abs() > 300.0, "the plain fit should be fooled ({plain})");
        assert!(((robust / ADC_HZ - 1.0) * 1e6).abs() < 50.0, "robust: {robust}");
    }

    #[test]
    fn a_busy_host_does_not_read_as_a_wrong_clock() {
        // Snapshots every 100 ms; most arrive 1-8 ms late, some after stalls of up to 40 ms, and for 2 s the host
        // falls behind by up to 20 ms and catches up: the least-squares fit made such delays hundreds of ppm.
        for ppm in [0.0, 150.0, -700.0] {
            let t0 = Instant::now();
            let mut t = Ticks::default();
            let mut tick = 0f64;
            for i in 0..150u64 {
                let s = i as f64 * 0.1;
                tick += 0.1 * ADC_HZ * (1.0 + ppm * 1e-6);
                let mut late = 0.3e-3 + ((i * 7919) % 8) as f64 * 1e-3;
                if i % 7 == 3 {
                    late += ((i * 104_729) % 40) as f64 * 1e-3;
                }
                if (90..110).contains(&i) {
                    late += 20e-3 * (1.0 - ((i as f64 - 100.0) / 10.0).abs());
                }
                if i % 5 == 0 {
                    late = 0.3e-3;
                }
                t.v.push_back((t0 + Duration::from_secs_f64(s + late), tick as u64));
            }
            let r = t.rate_robust(Duration::from_secs(10)).unwrap();
            let got = (r / ADC_HZ - 1.0) * 1e6;
            assert!((got - ppm).abs() < 40.0, "{ppm} ppm read as {got:.1}");
        }
    }

    /// A radio whose tick k is at t0 + k / hz, and a datagram's delay on the way (s).
    fn err_us(t: &Ticks, t0: Instant, hz: f64, k: u64) -> f64 {
        let got = t.instant_of(k).unwrap();
        let want = t0 + Duration::from_secs_f64(k as f64 / hz);
        (if got > want { (got - want).as_secs_f64() } else { -(want - got).as_secs_f64() }) * 1e6
    }

    #[test]
    fn snapshots_are_placed_by_their_last_chunk_not_their_first_sample() {
        // Snapshots 100 a second, each in once its last chunk is (7.3 ms after its first sample at the fastest, more
        // when the stream is busy), then 0.1-1 ms on the way: paired with the first sample's tick, every stamp was
        // 7.3 ms late; with the last chunk's earliest, the error is the way's least delay.
        let t0 = Instant::now() - Duration::from_secs(5);
        let mut t = Ticks::default();
        for i in 0..400u64 {
            let first = i * 768_000;
            let sent = (SNAP_LAST + (i * 7919 % 11) * 60_000) as f64 / ADC_HZ;
            let way = 1e-4 + (i * 104_729 % 9) as f64 * 1e-4;
            t.add_from(
                t0 + Duration::from_secs_f64(first as f64 / ADC_HZ + sent + way),
                first + SNAP_LAST,
                Source::Snapshot,
            );
        }
        let e = err_us(&t, t0, ADC_HZ, 380 * 768_000);
        assert!((0.0..=150.0).contains(&e), "{e:.0} µs");
    }

    #[test]
    fn stream_windows_place_ticks_to_tens_of_microseconds() {
        // Window w ends at tick w * 2^16 (853 µs); the first datagram after it leaves 0-400 µs later (one every
        // 400 µs or so), then 60 µs on the way, one in five held up 2-30 ms by a busy host or network.
        let t0 = Instant::now() - Duration::from_secs(4);
        let mut t = Ticks::default();
        for w in 1..4_500u64 {
            let wait = (w * 7919 % 400) as f64 * 1e-6;
            let held = if w % 5 == 0 { (2 + w * 104_729 % 28) as f64 * 1e-3 } else { 0.0 };
            t.add_from(
                t0 + Duration::from_secs_f64((w << 16) as f64 / ADC_HZ + wait + 60e-6 + held),
                w << 16,
                Source::Window,
            );
        }
        for k in [4_000u64 << 16, (4_400 << 16) + 12_345] {
            let e = err_us(&t, t0, ADC_HZ, k);
            assert!((0.0..=80.0).contains(&e), "{e:.0} µs");
        }
        assert_eq!(t.info().sources, vec!["window"]);
    }

    #[test]
    fn a_radio_clock_far_off_is_measured_and_counted_at_its_rate() {
        // A reference 400 ppm fast: at the nominal rate a tick placed 5 s from its tightest pairing was 2 ms out.
        let hz = ADC_HZ * (1.0 + 400e-6);
        let t0 = Instant::now() - Duration::from_secs(20);
        let mut t = Ticks::default();
        for i in 0..200u64 {
            // (every second, the tightest pairing at its start; the rest of the second's 1-3 ms late)
            let k = (i as f64 * 0.1 * hz) as u64;
            let late = if i % 10 == 0 { 50e-6 } else { 1e-3 + (i % 3) as f64 * 1e-3 };
            t.add_from(t0 + Duration::from_secs_f64(k as f64 / hz + late), k, Source::Window);
        }
        let ppm = t.info().ppm.unwrap();
        assert!((ppm - 400.0).abs() < 20.0, "{ppm:.1} ppm");
        let e = err_us(&t, t0, hz, (19.95 * hz) as u64);
        assert!((0.0..=120.0).contains(&e), "{e:.0} µs");
    }

    #[test]
    fn the_tightest_pairing_in_each_100_ms_is_kept() {
        let t0 = Instant::now();
        let mut t = Ticks::default();
        t.add_from(t0 + Duration::from_millis(5), 0, Source::Window);
        // 1 ms of ticks later, arriving 0.2 ms later: the tick was 0.8 ms closer to its arrival (tighter)
        t.add_from(t0 + Duration::from_micros(5_200), 76_800, Source::Status);
        // a looser one after it changes nothing
        t.add_from(t0 + Duration::from_millis(50), 80_000, Source::Snapshot);
        assert_eq!(t.v.len(), 1);
        assert_eq!(t.v[0], (t0 + Duration::from_micros(5_200), 76_800));
        // 100 ms on: a new slot
        t.add_from(t0 + Duration::from_millis(106), 7_680_000, Source::Window);
        assert_eq!(t.v.len(), 2);
        assert_eq!(t.info().sources, vec!["window", "status", "snapshot"]);
    }

    #[test]
    fn too_little_data_gives_no_rate() {
        let mut t = Ticks::default();
        let t0 = Instant::now();
        t.add(t0, 0);
        t.add(t0 + Duration::from_millis(200), 15_360_000);
        assert!(t.rate_robust(Duration::from_secs(6)).is_none());
    }
}
