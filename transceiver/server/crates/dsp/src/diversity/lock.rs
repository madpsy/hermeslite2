//! The lock check: on one clock the phase between A and B at the signals both hear holds still.

use super::LockState;
use super::analyser::Analyser;
use num_complex::Complex64 as C64;
use std::collections::VecDeque;
use std::f64::consts::TAU;

fn wrap(x: f64) -> f64 {
    x - TAU * (x / TAU).round()
}

/// The bins followed (the strongest both share).
const BINS: usize = 16;
/// The fit's span (s), and the least it decides on.
const SPAN: f64 = 10.0;
const MIN_SPAN: f64 = 5.0;
/// Locked under this turn (Hz), not locked over the other.
const LOCKED_HZ: f64 = 0.002;
const NOT_LOCKED_HZ: f64 = 0.005;

/// Each analyser frame, the phase of A·conj(B′) at the strongest bins both share, against each bin's own phase when
/// it was chosen (so stations from different directions, each with its own phase between the antennas, add up), as
/// one figure: their sum's angle, unwrapped frame to frame (one 42.7 ms hop at 48 kS/s: unambiguous to ±11 Hz).
/// A line fitted to the last ten seconds of it gives the turn and its scatter.
///
/// - A frame whose bins disagree (their sum under half their sizes: no shared signal there) is left out; four in a
///   row, and the bins are chosen afresh.
/// - A sudden step (a retune, a window moved) starts a new stretch: the fit has one slope and an offset per stretch.
/// - Frames that didn't come (B missing, A transmitting) start a new stretch too: the watch holds meanwhile.
/// - Frames over an RF gain step (either radio's: it may move the phase) are left out, and a new stretch starts after
///   them; the phase's jump across the step (against where the turn would have taken it) is measured for the log.
///
/// Locked under 0.002 Hz with five seconds or more of it and the turn measured to better than 0.0007 Hz; not locked
/// over 0.005 Hz (and five times its own error) three looks running; otherwise as it was.
pub struct LockWatch {
    pub state: LockState,
    pub turn_hz: f64,
    pub scatter_deg: f64,
    sel: Vec<usize>,
    refs: Vec<C64>,
    theta: f64,
    last: Option<(f64, f64)>,
    seg: u32,
    points: VecDeque<(f64, f64, u32)>,
    incs: VecDeque<f64>,
    bad_run: u32,
    not_run: u32,
    since_look: u32,
    /// Over a gain step: the last frame before it (time, phase) and the turn then (rad/s); the jump measured after.
    pre_step: Option<(f64, f64, f64)>,
    jump: Option<f64>,
}

impl LockWatch {
    pub fn new() -> LockWatch {
        LockWatch {
            state: LockState::Checking,
            turn_hz: 0.0,
            scatter_deg: 0.0,
            sel: Vec::new(),
            refs: Vec::new(),
            theta: 0.0,
            last: None,
            seg: 0,
            points: VecDeque::new(),
            incs: VecDeque::new(),
            bad_run: 0,
            not_run: 0,
            since_look: 0,
            pre_step: None,
            jump: None,
        }
    }

    /// The history starts afresh (the phase jumped, or the spectra were cleared); the verdict stands.
    pub fn reset(&mut self) {
        self.sel.clear();
        self.refs.clear();
        self.last = None;
        self.points.clear();
        self.incs.clear();
        self.bad_run = 0;
        self.not_run = 0;
        self.since_look = 0;
        self.pre_step = None;
        self.jump = None;
    }

    /// The phase's jump over the last gain step, once measured (radians).
    pub fn take_jump(&mut self) -> Option<f64> {
        self.jump.take()
    }

    fn rate(&self) -> f64 {
        if self.incs.is_empty() {
            return 0.0;
        }
        let mut v: Vec<f64> = self.incs.iter().copied().collect();
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    }

    /// Everything afresh, the verdict too.
    pub fn restart(&mut self) {
        self.reset();
        self.state = LockState::Checking;
        self.turn_hz = 0.0;
        self.scatter_deg = 0.0;
    }

    /// One analyser frame (its spectra and averages).
    pub fn frame(&mut self, an: &Analyser, fs: f64) {
        let t = an.frame_end as f64 / fs;
        let hop = (an.n / 2) as f64 / fs;
        if self.sel.is_empty() {
            if an.frames >= 4 {
                self.choose(an);
            }
            return;
        }
        let (mut z, mut den) = (C64::new(0.0, 0.0), 0.0);
        for (&i, r) in self.sel.iter().zip(&self.refs) {
            let (a, b) = (an.fa[i], an.fb[i]);
            let p = C64::new(a.re as f64, a.im as f64) * C64::new(b.re as f64, -b.im as f64);
            let v = p * r.conj();
            z += v;
            den += v.norm();
        }
        if den <= 0.0 || z.norm() < 0.5 * den {
            self.bad_run += 1;
            if self.bad_run >= 4 {
                self.sel.clear();
                self.last = None;
            }
            return;
        }
        self.bad_run = 0;
        let raw = z.arg();
        // (over a gain step: left out, a new stretch after it, the jump measured from the frame before)
        if an.stepped {
            if self.pre_step.is_none()
                && let Some((lt, lr)) = self.last
            {
                self.pre_step = Some((lt, lr, self.rate()));
            }
            self.last = None;
            return;
        }
        if let Some((pt, pr, rate)) = self.pre_step.take()
            && t - pt < 3.0
        {
            self.jump = Some(wrap(raw - pr - rate * (t - pt)));
        }
        match self.last {
            Some((lt, lr)) if t - lt < 1.5 * hop => {
                let d = wrap(raw - lr);
                let dt = t - lt;
                let step = if self.incs.len() >= 4 {
                    let mut v: Vec<f64> = self.incs.iter().copied().collect();
                    v.sort_by(f64::total_cmp);
                    let expected = v[v.len() / 2] * dt;
                    wrap(d - expected).abs() > 0.6
                } else {
                    false
                };
                if step {
                    self.seg += 1;
                    self.incs.clear();
                } else {
                    self.incs.push_back(d / dt);
                    if self.incs.len() > 8 {
                        self.incs.pop_front();
                    }
                }
                self.theta += d;
            }
            _ => {
                // (the first frame, or after frames that didn't come)
                self.seg += 1;
                self.incs.clear();
                self.theta = raw;
            }
        }
        self.last = Some((t, raw));
        self.points.push_back((t, self.theta, self.seg));
        while self.points.front().is_some_and(|p| p.0 < t - SPAN) {
            self.points.pop_front();
        }
        self.since_look += 1;
        if self.since_look >= 6 {
            self.since_look = 0;
            self.look();
        }
    }

    fn choose(&mut self, an: &Analyser) {
        let n = an.n as i64;
        let kmax = (0.4 * an.n as f64) as i64;
        let mut all: Vec<(f64, usize)> = (-kmax..=kmax)
            .filter(|k| k.abs() > 2)
            .map(|k| (an.sab[an.idx(k)].norm(), (k.rem_euclid(n)) as usize))
            .collect();
        let m = BINS.min(all.len());
        all.select_nth_unstable_by(m - 1, |a, b| b.0.total_cmp(&a.0));
        all.truncate(m);
        all.retain(|x| x.0 > 0.0);
        self.sel = all.iter().map(|x| x.1).collect();
        self.refs = self.sel.iter().map(|&i| an.sab[i]).collect();
        self.last = None;
        self.incs.clear();
    }

    fn look(&mut self) {
        let pts = &self.points;
        if pts.len() < 30 {
            return;
        }
        let span = pts.back().unwrap().0 - pts.front().unwrap().0;
        if span < MIN_SPAN {
            return;
        }
        // one slope, an offset per stretch
        let mut segs: Vec<(u32, f64, f64, usize)> = Vec::new(); // (stretch, Σt, Σθ, count)
        for &(t, th, s) in pts {
            match segs.iter_mut().find(|x| x.0 == s) {
                Some(x) => {
                    x.1 += t;
                    x.2 += th;
                    x.3 += 1;
                }
                None => segs.push((s, t, th, 1)),
            }
        }
        let mean = |s: u32| {
            let x = segs.iter().find(|x| x.0 == s).unwrap();
            (x.1 / x.3 as f64, x.2 / x.3 as f64)
        };
        let (mut sxx, mut sxy) = (0.0, 0.0);
        for &(t, th, s) in pts {
            let (mt, mth) = mean(s);
            sxx += (t - mt).powi(2);
            sxy += (t - mt) * (th - mth);
        }
        if sxx <= 0.0 {
            return;
        }
        let slope = sxy / sxx;
        let mut chi2 = 0.0;
        for &(t, th, s) in pts {
            let (mt, mth) = mean(s);
            chi2 += (th - mth - slope * (t - mt)).powi(2);
        }
        let dof = pts.len().saturating_sub(segs.len() + 1).max(1);
        let rms = (chi2 / dof as f64).sqrt();
        // (twice the variance: the frames overlap by half)
        let se = (2.0f64).sqrt() * rms / sxx.sqrt() / TAU;
        // B's phase against A's: θ is the phase of A·conj(B′)
        let turn = -slope / TAU;
        self.turn_hz = turn;
        self.scatter_deg = rms.to_degrees();
        let clean = self.scatter_deg < 40.0;
        if clean && turn.abs() > NOT_LOCKED_HZ && turn.abs() > 5.0 * se {
            self.not_run += 1;
        } else {
            self.not_run = 0;
        }
        if self.not_run >= 3 {
            self.state = LockState::NotLocked;
        } else if clean && turn.abs() < LOCKED_HZ && se < 0.0007 {
            self.state = LockState::Locked;
        }
    }
}
