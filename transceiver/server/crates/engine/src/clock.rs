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

/// Snapshot ticks against the host's clock (one every 100 ms or so, the last 15 s).
#[derive(Default)]
pub struct Ticks {
    v: VecDeque<(Instant, u64)>,
}

impl Ticks {
    pub fn add(&mut self, t: Instant, tick: u64) {
        if self.v.back().is_some_and(|&(b, _)| t.duration_since(b) < Duration::from_millis(100)) {
            return;
        }
        self.v.push_back((t, tick));
        while self.v.front().is_some_and(|&(f, _)| t.duration_since(f) > Duration::from_secs(15)) {
            self.v.pop_front();
        }
    }

    /// When a tick was at the antenna, by the host's clock: each snapshot of the last 5 s bounds it from above (it
    /// can't have arrived before it was taken), so the tightest bound wins, at the nominal 76.8 MHz (a reference's
    /// few hundred ppm are under 2 ms over 5 s). None with no snapshot for 2 s (the stream stopped: ticks may start
    /// again from 0), or for a tick more than a minute from them.
    pub fn instant_of(&self, tick: u64) -> Option<Instant> {
        const F: f64 = 76.8e6;
        let &(last_t, last_k) = self.v.back()?;
        if last_t.elapsed() > Duration::from_secs(2) {
            return None;
        }
        // (seconds after last_t when tick last_k was taken)
        let at_last = self
            .v
            .iter()
            .filter(|&&(t, _)| last_t.duration_since(t) <= Duration::from_secs(5))
            .map(|&(t, k)| -last_t.duration_since(t).as_secs_f64() + (last_k as f64 - k as f64) / F)
            .fold(f64::INFINITY, f64::min);
        let dt = at_last + (tick as f64 - last_k as f64) / F;
        if !dt.is_finite() || dt.abs() > 60.0 {
            return None;
        }
        Some(if dt >= 0.0 { last_t + Duration::from_secs_f64(dt) } else { last_t - Duration::from_secs_f64(-dt) })
    }

    fn clear(&mut self) {
        self.v.clear();
    }

    fn age(&self) -> Option<Duration> {
        self.v.back().map(|&(t, _)| t.elapsed())
    }

    /// Ticks a second over the last `span`, robustly: the median of 2 s pieces' fits, so one step (a brief glitch
    /// of the clock, a stall) doesn't read as a wrong frequency.
    fn rate_robust(&self, span: Duration) -> Option<f64> {
        let (last_t, _) = *self.v.back()?;
        let pieces = (span.as_secs_f64() / 2.0).floor().max(1.0) as u32;
        let mut r: Vec<f64> = (0..pieces)
            .filter_map(|k| {
                let end = last_t.checked_sub(Duration::from_secs(2 * k as u64))?;
                self.rate_between(end, Duration::from_secs(2))
            })
            .collect();
        if r.len() < pieces.div_ceil(2) as usize {
            return None;
        }
        r.sort_by(|a, b| a.partial_cmp(b).unwrap());
        Some(r[r.len() / 2])
    }

    fn rate_between(&self, end: Instant, span: Duration) -> Option<f64> {
        let pts: Vec<(f64, f64)> = self
            .v
            .iter()
            .filter(|&&(t, _)| t <= end && end.duration_since(t) <= span)
            .map(|&(t, k)| (-(end.duration_since(t).as_secs_f64()), k as f64))
            .collect();
        if pts.len() < 8 || pts.first().is_none_or(|p| -p.0 < span.as_secs_f64() * 0.8) {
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
    pub fn start(ctl: &Control, who: String, opts: &Options, ticks: Arc<Mutex<Ticks>>, status: Arc<Mutex<Status>>) -> Supervisor {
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
        let what = if self.state == State::Verify { format!("{}: checking", self.want_in.name()) } else { "crystal".into() };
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
        self.publish(format!("crystal ({} {why}; retrying in {} s)", self.want_in.name(), self.backoff.as_secs()), None);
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
                Ok(Some(why)) => return self.fail(ctl, &why),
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
    fn too_little_data_gives_no_rate() {
        let mut t = Ticks::default();
        let t0 = Instant::now();
        t.add(t0, 0);
        t.add(t0 + Duration::from_millis(200), 15_360_000);
        assert!(t.rate_robust(Duration::from_secs(6)).is_none());
    }
}
