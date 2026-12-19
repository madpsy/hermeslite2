//! The RTTY receiver (built to WebAssembly for the browser, `crates/rttywasm`; tested here against [`crate::Tx`]).
//!
//! - **Front end:** each tone mixed to 0 Hz, decimated to about 1 kHz, then fldigi's raised-cosine filter (zero at
//!   1.4 × the baud rate, ±2 bits long) on I and Q: the tone's envelope, the other tone a shift away rejected.
//! - **Decision:** two soft values a sample, about −1..1, their size how sure: Kahn's optimum combiner ("optimal ATC",
//!   W7AY, as fldigi has it: each tone against its own peak and a shared noise floor, for selective fading) and the
//!   tones' normalised difference (fast flat fading, flutter). Framing uses whichever has made fewer start and stop
//!   errors lately.
//! - **Framing:** asynchronous, as a teleprinter. Hunting: on a mark-to-space edge the start bit, five data bits and
//!   the stop are each integrated over the middle half of the bit, the edge refined to where they integrate best;
//!   three frames in a row (not BLANK: LTRS diddles read the wrong way round) lock it. Locked: a flywheel, each
//!   character due where the last one's stop ends unless the line idles on mark, the clock pulled a little towards
//!   each; a frame that fails is dropped (its data used only if sure, or a shift or a space), and three in a row, or
//!   2 s without a frame, unlock it.
//! - **Polarity:** normal and reverse are framed side by side from the same front end (only the sign differs); Auto
//!   shows the first to lock, then whichever frames better.
//! - **Accuracy before output:** what the framing reads waits for the spectrum (every 170 ms at 12 kHz). A character
//!   is printed only if the tones' band then holds power over the noise beside it (none: dropped, and after half a
//!   second of none, unlocked), and only while the signal to noise is at least −11 dB in 3 kHz (under it a quarter or
//!   more would be wrong).
//! - **Tuning:** AFC follows a drifting station from the keyed tone's rotation at baseband, once a second, while
//!   locked; unlocked, a spectrum search finds the two tones near where it's set (and [`Rx::find`] near a click).
//! - **Signal to noise** ([`Rx::snr_db`]): the tones' band over the noise beside it, from the averaged spectrum, in
//!   3 kHz (as FT8's is in 2.5 kHz).

use crate::{FIGS, FIGURES, LETTERS, LTRS, SPACE};
use std::f64::consts::PI;

/// The front end's rate, about (Hz).
const FRONT_HZ: f64 = 1000.0;
/// The ATC's peaks fall over this many bits (they rise over a quarter of one).
const ATC_DECAY: f64 = 16.0;
/// The raised cosine's zero, × the baud rate (fldigi's, measured best).
const RC_FACTOR: f64 = 1.4;
/// Where each bit is read: from this far into it to 1 − this.
const READ_FROM: f64 = 0.25;
/// Frames in a row that lock the receiver.
const LOCK_FRAMES: u32 = 3;
/// The weakest bit a frame may have (soft value, mean over its middle), hunting and locked.
const Q_HUNT: f32 = 0.12;
const Q_LOCKED: f32 = 0.02;
/// Locked, the line is idling (no start where one was due) only if the start bit's middle reads at least this mark.
const IDLE_MARK: f32 = 0.15;
/// The bit clock's loop gain, locked: the share of a character's timing error taken.
const CLOCK_GAIN: f64 = 0.15;
/// A due frame failing its start or stop check is still printed if each data bit is this sure (a shift, always).
const DATA_SURE: f32 = 0.15;
/// Framing errors in a row that unlock it.
const UNLOCK_ERRORS: u32 = 3;
/// Unlocked after this long without a frame (s).
const QUIET_S: f64 = 2.0;
/// The spectrum's FFT and how often it runs.
const FFT_N: usize = 4096;
/// The median of the averaged spectrum's noise bins over their mean (chi-squared, about ten degrees of freedom).
const MEDIAN_BIAS: f64 = 0.935;
/// A station in a spectrum's window: the tones' band's power over the noise's there, at least this much again (noise
/// alone: 0, give or take 0.12; a signal at −12 dB in 3 kHz: about 0.65).
const PRESENT: f64 = 0.2;
/// The noise beside the tones is taken this far either side of them (Hz).
const FLANK_HZ: f64 = 400.0;
/// Under this signal to noise (dB in 3 kHz) what's read is not printed: a quarter or more of it would be wrong
/// (nonsense is worse than nothing). The receiver stays locked, and prints again as the station comes up.
const SQUELCH_DB: f64 = -11.0;
/// Spectra in a row without the station: no longer locked to it (about half a second).
const ABSENT_UNLOCK: u32 = 3;
/// A signal (state 1), dB in 3 kHz: noise alone stays near −23 at most.
/// A frame is judged cut short (`cut_short`) only when the station is this far over the noise (amplitudes, in the
/// bit filter: about 0 dB in 3 kHz); the bits it lost under this share of the station's level, and at the noise (no
/// more than this over its mean: a fading station's weak bits, still over it, are read).
const CUT_STRONG: f32 = 6.0;
const CUT_LOW: f32 = 0.3;
const CUT_NOISE: f32 = 2.5;
const SIGNAL_DB: f64 = -15.0;

/// Which polarity is read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Polarity {
    /// Whichever frames better.
    Auto,
    /// The mark the higher tone (as amateurs send, on USB).
    Normal,
    Reverse,
}

/// Where a frame is noise at the station's edges (`Rx::edge`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    No,
    End,
    Start,
}

#[derive(Clone, Copy, Debug)]
pub struct RxSettings {
    /// The higher tone, Hz in the audio (the mark, normally).
    pub hi_hz: f64,
    pub shift: f64,
    pub baud: f64,
    pub polarity: Polarity,
    /// Back to letters after a space (as most amateur software sends and expects).
    pub usos: bool,
    pub afc: bool,
}

impl Default for RxSettings {
    fn default() -> Self {
        RxSettings { hi_hz: 1585.0, shift: 170.0, baud: 45.45, polarity: Polarity::Auto, usos: true, afc: true }
    }
}

/// What the receiver says.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Event {
    /// A character and how sure (the frame's weakest bit, 0..1).
    Char(char, f32),
    /// Locked (in this polarity: true reverse), or lost.
    Locked(bool),
    Unlocked,
}

/// Biquad-free helpers: a windowed-sinc lowpass (Blackman), normalised to unity gain.
fn lowpass(n: usize, fc: f64) -> Vec<f32> {
    let mut h = vec![0f64; n];
    let m = (n - 1) as f64;
    for (k, v) in h.iter_mut().enumerate() {
        let t = k as f64 - m / 2.0;
        let sinc = if t == 0.0 { 2.0 * fc } else { (2.0 * PI * fc * t).sin() / (PI * t) };
        let w = 0.42 - 0.5 * (2.0 * PI * k as f64 / m).cos() + 0.08 * (4.0 * PI * k as f64 / m).cos();
        *v = sinc * w;
    }
    let s: f64 = h.iter().sum();
    h.iter().map(|v| (v / s) as f32).collect()
}

/// fldigi's raised cosine: cos² falling to zero at `w` Hz, ±`half` taps at `rate`, Hann-tapered, unity gain.
fn raised_cosine(w: f64, half: usize, rate: f64) -> Vec<f32> {
    let mut h = Vec::with_capacity(2 * half + 1);
    for k in -(half as i64)..=(half as i64) {
        let steps = 200;
        let mut acc = 0.0;
        for i in 0..=steps {
            let f = w * i as f64 / steps as f64;
            let c = (PI * f / (2.0 * w)).cos();
            let wt = if i == 0 || i == steps { 0.5 } else { 1.0 };
            acc += wt * c * c * (2.0 * PI * f * k as f64 / rate).cos();
        }
        acc *= 0.5 + 0.5 * (PI * k as f64 / (half as f64 + 1.0)).cos();
        h.push(acc);
    }
    let s: f64 = h.iter().sum();
    h.iter().map(|v| (v / s) as f32).collect()
}

/// A FIR over a ring of its last inputs (doubled, so a dot product never wraps).
struct Fir {
    h: Vec<f32>,
    buf: Vec<f32>,
    pos: usize,
}

impl Fir {
    fn new(h: Vec<f32>) -> Fir {
        let n = h.len();
        Fir { h, buf: vec![0.0; 2 * n], pos: 0 }
    }
    fn push(&mut self, x: f32) {
        let n = self.h.len();
        self.pos = (self.pos + 1) % n;
        self.buf[self.pos] = x;
        self.buf[self.pos + n] = x;
    }
    fn out(&self) -> f32 {
        let n = self.h.len();
        let b = &self.buf[self.pos + 1..self.pos + 1 + n];
        self.h.iter().zip(b).map(|(h, x)| h * x).sum()
    }
}

/// A complex oscillator, stepping by `step` (kept on the unit circle).
#[derive(Clone, Copy)]
struct Osc {
    re: f64,
    im: f64,
    sre: f64,
    sim: f64,
    n: u32,
}

impl Osc {
    fn new(hz: f64, rate: f64) -> Osc {
        let w = -2.0 * PI * hz / rate;
        Osc { re: 1.0, im: 0.0, sre: w.cos(), sim: w.sin(), n: 0 }
    }
    fn retune(&mut self, hz: f64, rate: f64) {
        let w = -2.0 * PI * hz / rate;
        self.sre = w.cos();
        self.sim = w.sin();
    }
    fn next(&mut self) -> (f32, f32) {
        let out = (self.re as f32, self.im as f32);
        let r = self.re * self.sre - self.im * self.sim;
        self.im = self.re * self.sim + self.im * self.sre;
        self.re = r;
        self.n += 1;
        if self.n & 1023 == 0 {
            let g = 1.0 / self.re.hypot(self.im);
            self.re *= g;
            self.im *= g;
        }
        out
    }
}

/// One polarity's framing.
struct Uart {
    /// +1: the higher tone is mark.
    pol: f32,
    locked: bool,
    /// Frames in a row while hunting, and where the last one started.
    chain: u32,
    last_start: f64,
    held: Vec<(u8, f32, f64)>,
    /// Where the next start may be (absolute front sample), and the scan position.
    scan: f64,
    bad_run: u32,
    last_good: f64,
    /// Locked: where the next character is due if sent straight after the last.
    due: Option<f64>,
    figs: bool,
    /// Framing's recent record: good frames less three times the bad ones, decayed each second.
    score: f64,
    good: u32,
    bad: u32,
}

impl Uart {
    fn new(pol: f32) -> Uart {
        Uart {
            pol,
            locked: false,
            chain: 0,
            last_start: f64::NEG_INFINITY,
            held: vec![],
            scan: 0.0,
            bad_run: 0,
            last_good: 0.0,
            due: None,
            figs: false,
            score: 0.0,
            good: 0,
            bad: 0,
        }
    }
}

pub struct Rx {
    s: RxSettings,
    rate: f64,
    decim: usize,
    front_rate: f64,
    /// Samples per bit at the front rate.
    l: f64,
    /// The AFC's offset from where it's set (Hz).
    afc_hz: f64,
    osc_hi: Osc,
    osc_lo: Osc,
    dec: [Fir; 4],
    rc: [Fir; 4],
    count: usize,
    /// The soft values, from absolute front sample `base`.
    /// Two soft streams: [0] the optimal ATC (selective fading), [1] the tones' normalised difference (fast flat
    /// fading, flutter); framed on `sel`, the one making fewer start/stop errors lately (`serr`).
    soft: [Vec<f32>; 2],
    /// The keyed tone's amplitude (the stronger of the two), beside the soft values: an FSK station's is steady, so a
    /// character cut short shows (`cut_short`).
    lvl: Vec<f32>,
    /// The station's keyed amplitude, from its recent characters (0: none yet).
    sig: f32,
    /// The noise's amplitude in a tone's filter: the unkeyed tone's, averaged over a second.
    floor: f64,
    sel: usize,
    serr: [f64; 2],
    base: u64,
    /// The newest front sample's absolute index + 1.
    n: u64,
    // ATC
    mark_env: f64,
    space_env: f64,
    noise: f64,
    uarts: [Uart; 2],
    active: usize,
    events: Vec<Event>,
    /// What the frames gave, waiting for the spectrum to say a station was there (with when each frame ended, in
    /// front samples): then out to `events`, or (none there) dropped.
    queue: std::collections::VecDeque<(f64, Event)>,
    /// The recent spectra's windows (start, end, in the front end's samples) and whether a station was there.
    wins: std::collections::VecDeque<(f64, f64, bool)>,
    /// The character at the queue's head: where its frame ends, and whether it is noise at an edge (`edge`).
    judged: Option<(f64, Edge)>,
    /// Spectra in a row with no station in them.
    absent: u32,
    // AFC: the keyed tone's rotation, summed for a second
    afc_re: f64,
    afc_im: f64,
    prev: [(f32, f32); 2],
    afc_n: u32,
    // the spectrum: the input at `rate`, for finding the tones
    ring: Vec<f32>,
    ring_pos: usize,
    since_fft: usize,
    psd: Vec<f64>,
    psd_frames: u32,
    unlocked_s: f64,
    /// Smoothed signal-to-noise (dB) and the recent frames' quality.
    snr_db: f64,
    quality: f64,
    /// (diagnostics: every frame the shown polarity checks, and each spectrum's say, when on)
    pub trace: Option<Vec<String>>,
}

impl Rx {
    pub fn new(s: RxSettings, rate: u32) -> Rx {
        let rate = rate as f64;
        let decim = ((rate / FRONT_HZ).round() as usize).max(1);
        let front_rate = rate / decim as f64;
        // (decimating: flat to ±350 Hz at baseband, down by the new Nyquist's alias of 650)
        let tw = 300.0;
        let dn = (((5.5 * rate / tw).ceil() as usize) | 1).clamp(31, 511);
        let dh = lowpass(dn, 350.0 / rate);
        let l = front_rate / s.baud;
        let half = (2.0 * l).round() as usize;
        let rh = raised_cosine(RC_FACTOR * s.baud, half, front_rate);
        let mut uarts = [Uart::new(1.0), Uart::new(-1.0)];
        let active = if s.polarity == Polarity::Reverse { 1 } else { 0 };
        for u in &mut uarts {
            u.scan = 1.0;
        }
        Rx {
            s,
            rate,
            decim,
            front_rate,
            l,
            afc_hz: 0.0,
            osc_hi: Osc::new(s.hi_hz, rate),
            osc_lo: Osc::new(s.hi_hz - s.shift, rate),
            dec: std::array::from_fn(|_| Fir::new(dh.clone())),
            rc: std::array::from_fn(|_| Fir::new(rh.clone())),
            count: 0,
            soft: [Vec::new(), Vec::new()],
            lvl: Vec::new(),
            sig: 0.0,
            floor: 0.0,
            queue: Default::default(),
            wins: Default::default(),
            judged: None,
            absent: 0,
            sel: 0,
            serr: [0.0; 2],
            base: 0,
            n: 0,
            mark_env: 0.0,
            space_env: 0.0,
            noise: 0.0,
            uarts,
            active,
            events: Vec::new(),
            afc_re: 0.0,
            afc_im: 0.0,
            prev: [(0.0, 0.0); 2],
            afc_n: 0,
            ring: vec![0.0; FFT_N],
            ring_pos: 0,
            since_fft: 0,
            psd: vec![0.0; FFT_N / 2 + 1],
            psd_frames: 0,
            unlocked_s: 0.0,
            snr_db: -30.0,
            quality: 0.0,
            trace: None,
        }
    }

    pub fn settings(&self) -> RxSettings {
        self.s
    }

    /// New settings: a new speed or shift starts afresh; a new frequency, polarity or option keeps the framing.
    pub fn set(&mut self, s: RxSettings) {
        if (s.baud - self.s.baud).abs() > 1e-6 || (s.shift - self.s.shift).abs() > 1e-6 {
            let rate = self.rate as u32;
            let events = std::mem::take(&mut self.events);
            *self = Rx::new(s, rate);
            self.events = events;
            return;
        }
        let moved = (s.hi_hz - self.s.hi_hz).abs() > 0.01;
        self.s = s;
        if moved {
            self.afc_hz = 0.0;
        }
        if s.polarity == Polarity::Normal {
            self.active = 0;
        } else if s.polarity == Polarity::Reverse {
            self.active = 1;
        }
        self.retune();
    }

    fn retune(&mut self) {
        let hi = self.s.hi_hz + self.afc_hz;
        self.osc_hi.retune(hi, self.rate);
        self.osc_lo.retune(hi - self.s.shift, self.rate);
    }

    /// The higher tone as tuned now (where it's set plus the AFC's correction), Hz.
    pub fn hi_now(&self) -> f64 {
        self.s.hi_hz + self.afc_hz
    }

    /// 0 nothing heard, 1 hunting (a signal, not framed), 2 locked.
    pub fn state(&self) -> u32 {
        if self.uarts[self.active].locked {
            2
        } else if self.snr_db > SIGNAL_DB {
            1
        } else {
            0
        }
    }

    pub fn snr_db(&self) -> f64 {
        self.snr_db
    }

    /// The frames' recent quality, 0..1.
    pub fn quality(&self) -> f64 {
        self.quality
    }

    /// True: the polarity shown is reverse.
    pub fn reverse(&self) -> bool {
        self.active == 1
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Mono samples at the rate it was made with.
    pub fn process(&mut self, x: &[f32]) {
        for &v in x {
            self.ring[self.ring_pos] = v;
            self.ring_pos = (self.ring_pos + 1) % FFT_N;
            self.since_fft += 1;
            if self.since_fft >= FFT_N / 2 {
                self.since_fft = 0;
                self.spectrum();
            }
            let (hr, hi) = self.osc_hi.next();
            let (lr, li) = self.osc_lo.next();
            let ins = [v * hr, v * hi, v * lr, v * li];
            for (f, x) in self.dec.iter_mut().zip(ins) {
                f.push(x);
            }
            self.count += 1;
            if self.count < self.decim {
                continue;
            }
            self.count = 0;
            let mut out = [0f32; 4];
            for c in 0..4 {
                let y = self.dec[c].out();
                self.rc[c].push(y);
                out[c] = self.rc[c].out();
            }
            self.front(out);
        }
    }

    /// One front-end sample: the two tones at baseband (I, Q each).
    fn front(&mut self, z: [f32; 4]) {
        let m = 2.0 * (z[0] as f64).hypot(z[1] as f64);
        let s = 2.0 * (z[2] as f64).hypot(z[3] as f64);
        let l = self.l;
        let track = |avg: &mut f64, x: f64, w: f64| *avg += (x - *avg) / w.max(1.0);
        let (me, se) = (self.mark_env, self.space_env);
        let decay = ATC_DECAY;
        track(&mut self.mark_env, m, if m > me { l / 4.0 } else { l * decay });
        track(&mut self.space_env, s, if s > se { l / 4.0 } else { l * decay });
        let lo = m.min(s);
        let nz = self.noise;
        track(&mut self.noise, lo, if lo < nz { l / 4.0 } else { l * 48.0 });
        track(&mut self.floor, lo, self.front_rate.min(self.n as f64 + 1.0));
        let n = self.noise;
        let mc = m.min(self.mark_env) - n;
        let sc = s.min(self.space_env) - n;
        let mm = (self.mark_env - n).max(0.0);
        let ss = (self.space_env - n).max(0.0);
        let logic = mc * mm - sc * ss - 0.25 * (mm * mm - ss * ss);
        let va = (logic / (mm * mm + ss * ss + 1e-20)).clamp(-2.0, 2.0) as f32;
        let vr = ((m - s) / (m + s + 1e-20)) as f32;
        let v = if self.sel == 0 { va } else { vr };

        // AFC: the keyed tone's rotation, weighted by its power
        let k = if v > 0.0 { 0 } else { 1 };
        let (re, im) = (z[2 * k], z[2 * k + 1]);
        let (pr, pi) = self.prev[k];
        self.afc_re += (re * pr + im * pi) as f64;
        self.afc_im += (im * pr - re * pi) as f64;
        self.prev = [(z[0], z[1]), (z[2], z[3])];
        self.afc_n += 1;
        if self.afc_n as f64 >= self.front_rate {
            self.second();
        }

        if self.soft[0].len() as u64 + self.base != self.n {
            self.soft[0].clear();
            self.soft[1].clear();
            self.lvl.clear();
            self.base = self.n;
        }
        self.soft[0].push(va);
        self.soft[1].push(vr);
        self.lvl.push(m.max(s) as f32);
        self.n += 1;
        self.frame_all();
        // (kept: the last 4 s)
        let keep = (4.0 * self.front_rate) as usize;
        if self.soft[0].len() > 2 * keep {
            let drop = self.soft[0].len() - keep;
            self.soft[0].drain(..drop);
            self.soft[1].drain(..drop);
            self.lvl.drain(..drop);
            self.base += drop as u64;
        }
    }

    /// Once a second: the AFC's step, the polarity scores, the unlocked search.
    fn second(&mut self) {
        let e = self.afc_im.atan2(self.afc_re) * self.front_rate / (2.0 * PI);
        let w = self.afc_re.hypot(self.afc_im);
        self.afc_re = 0.0;
        self.afc_im = 0.0;
        self.afc_n = 0;
        let locked = self.uarts[self.active].locked;
        if self.s.afc && locked && w > 0.0 && e.abs() > 1.0 {
            let step = (e * 0.5).clamp(-self.s.shift / 10.0, self.s.shift / 10.0);
            self.afc_hz = (self.afc_hz + step).clamp(-self.s.shift / 2.0, self.s.shift / 2.0);
            self.retune();
        }
        for u in &mut self.uarts {
            u.score = u.score * 0.7 + u.good as f64 - 3.0 * u.bad as f64;
            u.good = 0;
            u.bad = 0;
        }
        if self.s.polarity == Polarity::Auto {
            let (a, b) = (self.active, 1 - self.active);
            if self.uarts[b].locked && self.uarts[b].score > self.uarts[a].score + 6.0 {
                self.active = b;
                let t = self.n as f64;
                self.emit(t, Event::Locked(b == 1));
            }
        }
        if locked {
            self.unlocked_s = 0.0;
        } else {
            self.unlocked_s += 1.0;
            // Unlocked a while: the two tones near where it's set, by the spectrum (the AFC's wide search).
            if self.s.afc
                && self.unlocked_s >= 2.0
                && let Some(hi) = self.find(self.s.hi_hz, self.s.shift / 2.0)
                && (hi - self.hi_now()).abs() > 4.0
            {
                self.afc_hz = hi - self.s.hi_hz;
                self.retune();
            }
        }
    }

    fn frame_all(&mut self) {
        for i in 0..2 {
            if self.s.polarity != Polarity::Auto && i != self.active {
                continue;
            }
            let shown = i == self.active;
            self.frame(i, shown);
        }
    }

    /// The soft value at absolute front sample `t` (0 outside what's kept).
    fn v(&self, t: i64) -> f32 {
        let i = t - self.base as i64;
        let s = &self.soft[self.sel];
        if i < 0 || i as usize >= s.len() { 0.0 } else { s[i as usize] }
    }

    /// The mean of the soft values over [a, b) (absolute, fractional), × polarity.
    fn mean(&self, a: f64, b: f64, pol: f32) -> f32 {
        let (a, b) = (a.round() as i64, b.round() as i64);
        if b <= a {
            return 0.0;
        }
        let mut s = 0.0;
        for t in a..b {
            s += self.v(t);
        }
        pol * s / (b - a) as f32
    }

    /// The keyed tone over the noise, its mean over [a, b) (absolute).
    fn presence(&self, a: f64, b: f64) -> f32 {
        let (a, b) = (a.round() as i64 - self.base as i64, b.round() as i64 - self.base as i64);
        let (a, b) = (a.max(0) as usize, (b.max(0) as usize).min(self.lvl.len()));
        if b <= a {
            return 0.0;
        }
        self.lvl[a..b].iter().sum::<f32>() / (b - a) as f32
    }

    /// A frame starting at `p`: its bits' means (start, five data, stop).
    fn bits_at(&self, p: f64, pol: f32) -> [f32; 7] {
        let l = self.l;
        let rf = READ_FROM;
        std::array::from_fn(|k| self.mean(p + (k as f64 + rf) * l, p + (k as f64 + 1.0 - rf) * l, pol))
    }

    /// The frame near `p0`: its start refined to where the bits integrate best (the bit clock, character by character).
    fn refine(&self, p0: f64, pol: f32) -> (f64, [f32; 7]) {
        let l = self.l;
        let mut best = (f32::MIN, p0, [0f32; 7]);
        let steps = (l / 4.0).round() as i64;
        for d in -steps..=steps {
            let q = p0 + d as f64;
            let b = self.bits_at(q, pol);
            let e: f32 = b.iter().map(|x| x.abs()).sum();
            if e > best.0 {
                best = (e, q, b);
            }
        }
        (best.1, best.2)
    }

    /// Hunting, a frame has passed at `p`: the best-framed start within a character of it (RYRY and the like frame
    /// passably a bit or two off; the true phase frames best). None: it's the best.
    fn best_near(&self, p: f64, b: &[f32; 7], pol: f32) -> Option<(f64, [f32; 7])> {
        let l = self.l;
        let weakest = |b: &[f32; 7]| b.iter().fold(f32::MAX, |a, x| a.min(x.abs()));
        let mut best = (weakest(b), None);
        let mut t = (p - 3.75 * l).round() as i64;
        let end = (p + 3.75 * l).round() as i64;
        if (end as f64) + 7.0 * l + l / 4.0 > self.n as f64 {
            return None;
        }
        while t <= end {
            if (t as f64 - p).abs() > l / 2.0 && pol * self.v(t - 1) > 0.0 && pol * self.v(t) <= 0.0 {
                let (q, c) = self.refine(t as f64, pol);
                let before = self.mean(q - 0.6 * l, q - 0.1 * l, pol);
                if c[0] < 0.0 && c[6] > 0.0 && before > 0.0 && weakest(&c) > best.0 {
                    best = (weakest(&c), Some((q, c)));
                }
            }
            t += 1;
        }
        best.1
    }

    /// A frame read where one was due: each soft stream's start and stop there checked, and the framing moved to the
    /// other stream if it has been clearly better lately.
    fn judge_streams(&mut self, p: f64, pol: f32) {
        let sel = self.sel;
        for k in 0..2 {
            self.sel = k;
            let b = self.bits_at(p, pol);
            let errs = (b[0] >= 0.0) as u32 + (b[6] <= 0.0) as u32;
            self.serr[k] += (errs as f64 - self.serr[k]) / 24.0;
        }
        self.sel = sel;
        let o = 1 - sel;
        if self.serr[o] < 0.7 * self.serr[sel] - 0.01 {
            self.sel = o;
        }
    }

    /// Hunt and read frames for one polarity, as far as the samples allow. Hunting: a mark-to-space edge, the frame
    /// there checked. Locked: the next character read where it's due (the flywheel: 1.5 stop bits after the last), or,
    /// if the line idled on mark there, at the next edge.
    fn frame(&mut self, i: usize, shown: bool) {
        let l = self.l;
        let newest = self.n as f64;
        loop {
            let u = &self.uarts[i];
            let pol = u.pol;
            let locked = u.locked;
            let due = u.due;
            let p = u.scan.max(self.base as f64 + l);
            if p + 7.0 * l + l / 4.0 > newest {
                return;
            }
            let at = match due {
                // Locked: nothing comes before the next character is due (a continuous sender's next start).
                Some(d) if p < d - l / 4.0 => {
                    self.uarts[i].scan = d - l / 4.0;
                    continue;
                }
                // Due: read there, unless the line is idling on mark (then the next start, wherever it is).
                Some(d) => {
                    self.uarts[i].due = None;
                    // (in noise a start bit can read a little mark: only a clear mark is the line idling)
                    if self.mean(d + 0.25 * l, d + 0.75 * l, pol) < IDLE_MARK {
                        Some(d)
                    } else {
                        self.uarts[i].scan = d - l / 4.0;
                        continue;
                    }
                }
                None => {
                    let t = p.round() as i64;
                    if pol * self.v(t - 1) > 0.0 && pol * self.v(t) <= 0.0 { Some(p) } else { None }
                }
            };
            let Some(p0) = at else {
                self.uarts[i].scan = p + 1.0;
                continue;
            };
            let (p, b) = self.refine(p0, pol);
            // Locked, at a character that was due: the clock moves only part way to this character's own timing (a
            // sender's clock is steady; one character's timing, in noise, isn't).
            let (p, b) = if locked && due == Some(p0) {
                let q = (p0 + CLOCK_GAIN * (p - p0)).round();
                (q, self.bits_at(q, pol))
            } else {
                (p, b)
            };
            let before = self.mean(p - 0.6 * l, p - 0.1 * l, pol);
            let weakest = b.iter().fold(f32::MAX, |a, x| a.min(x.abs()));
            // (the mark before the start: hunting, or a start not where it was due; when due, the last frame's stop
            // was it, already checked)
            let framed = b[0] < 0.0 && b[6] > 0.0 && (due == Some(p0) || before > 0.0);
            // (a frame where one was due: the clock's own, checked loosely; any other, at an edge, as when hunting)
            let was_due = due == Some(p0);
            if locked && was_due && i == self.active {
                self.judge_streams(p, pol);
            }
            let ok = framed && weakest >= if locked && was_due { Q_LOCKED } else { Q_HUNT };
            let pres = self.presence(p, p + 7.0 * l) / self.noise.max(1e-20) as f32;
            if let Some(t) = self.trace.as_mut()
                && i == self.active
            {
                let code = (1..6).fold(0u8, |c, k| c | (((b[k] > 0.0) as u8) << (k - 1)));
                t.push(format!(
                    "{:8.3}s {} ok={} due={} code={code:2} bits={:?} before={before:.2} pres={pres:.2}",
                    p / self.front_rate,
                    if locked { "L" } else { "h" },
                    ok as u8,
                    due == Some(p0),
                    b.map(|x| (x * 100.0).round() / 100.0)
                ));
            }
            let u = &mut self.uarts[i];
            if !ok {
                u.scan = p0 + 1.0;
                // A framing error where a character was due: dropped, and the flywheel keeps time (the next is due a
                // character on: one bad bit doesn't mean the sender stopped).
                if locked && was_due {
                    u.due = Some(p + 7.5 * l);
                    u.scan = p + 7.0 * l;
                    // Its data bits are used anyway, if its start or its stop is right, when they are sure, or when they
                    // are a shift or a space (a lost shift or space garbles what follows it more than a wrong one).
                    if b[0] < 0.0 || b[6] > 0.0 {
                        let code = (1..6).fold(0u8, |c, k| c | (((b[k] > 0.0) as u8) << (k - 1)));
                        let sure = (1..6).all(|k| b[k].abs() >= DATA_SURE);
                        if code == LTRS || code == FIGS || code == SPACE || sure {
                            u.last_start = p;
                            self.print(i, code, 0.0, shown, p + 7.0 * l);
                        }
                    }
                    let u = &mut self.uarts[i];
                    u.bad += 1;
                    u.bad_run += 1;
                    if u.bad_run >= UNLOCK_ERRORS {
                        u.locked = false;
                        u.due = None;
                        u.chain = 0;
                        u.held.clear();
                        if shown {
                            self.emit(p + 7.0 * l, Event::Unlocked);
                        }
                    }
                }
                continue;
            }
            // Hunting: the best phase near it, if better (and then what was before it is not this character's).
            let (p, b, weakest) = match (locked, self.best_near(p, &b, pol)) {
                (false, Some((q, c))) if q > p => (q, c, c.iter().fold(f32::MAX, |a, x| a.min(x.abs()))),
                (false, Some(_)) => {
                    // (the better one is before this: it will be found again from there)
                    self.uarts[i].scan = p0 + 1.0;
                    self.uarts[i].chain = 0;
                    continue;
                }
                _ => (p, b, weakest),
            };
            let u = &mut self.uarts[i];
            let code = (1..6).fold(0u8, |c, k| c | (((b[k] > 0.0) as u8) << (k - 1)));
            let q = weakest.min(1.0);
            u.good += 1;
            u.bad_run = 0;
            u.last_good = p;
            u.due = Some(p + 7.5 * l);
            u.scan = p + 7.0 * l;
            self.quality += (q as f64 - self.quality) * 0.1;
            if locked {
                u.last_start = p;
                self.print(i, code, q, shown, p + 7.0 * l);
                continue;
            }
            // (BLANK, all space, builds no lock: it's what LTRS diddles look like the other way round, and nobody sends
            // it; a station's own diddles lock the right way round)
            if code == 0 {
                u.chain = 0;
                u.held.clear();
                continue;
            }
            // (in a row: this one starts where the last one's stop ended, or not long after)
            u.chain = if u.chain > 0 && p - u.last_start <= 7.5 * l + 2.0 * l { u.chain + 1 } else { 1 };
            if u.chain == 1 {
                u.held.clear();
            }
            u.last_start = p;
            u.held.push((code, q, p + 7.0 * l));
            if u.chain < LOCK_FRAMES {
                continue;
            }
            u.locked = true;
            let held = std::mem::take(&mut u.held);
            // Auto: the first polarity to lock is shown (the other may lock on it too, rarely, and lose on score).
            let mut shown = shown;
            if self.s.polarity == Polarity::Auto && !shown && !self.uarts[self.active].locked {
                self.active = i;
                shown = true;
            }
            if shown {
                let t0 = held.first().map_or(p, |h| h.2);
                self.emit(t0, Event::Locked(i == 1));
            }
            for (c, q, t) in held {
                self.print(i, c, q, shown, t);
            }
        }
    }

    /// Out once the spectrum has seen the station through `t` (front samples).
    fn emit(&mut self, t: f64, e: Event) {
        self.queue.push_back((t, e));
    }

    fn print(&mut self, i: usize, code: u8, q: f32, shown: bool, t: f64) {
        let usos = self.s.usos;
        let u = &mut self.uarts[i];
        match code {
            LTRS => u.figs = false,
            FIGS => u.figs = true,
            0 => {}
            _ => {
                let c = if u.figs { FIGURES[code as usize] } else { LETTERS[code as usize] };
                if usos && code == SPACE {
                    u.figs = false;
                }
                if shown && c != '\0' && c != '\r' && c != '\x07' {
                    self.emit(t, Event::Char(c, q));
                }
            }
        }
    }

    /// Unlocked for long: dropped.
    pub fn tick(&mut self) {
        for (i, u) in self.uarts.iter_mut().enumerate() {
            if u.locked && (self.n as f64 - u.last_good) > QUIET_S * self.front_rate {
                u.locked = false;
                u.due = None;
                u.chain = 0;
                if i == self.active {
                    self.queue.push_back((self.n as f64, Event::Unlocked));
                }
            }
        }
    }

    // ---- the spectrum: finding the tones ----

    fn spectrum(&mut self) {
        let n = FFT_N;
        let mut re = vec![0f64; n];
        let mut im = vec![0f64; n];
        for i in 0..n {
            let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / (n - 1) as f64).cos();
            re[i] = self.ring[(self.ring_pos + i) % n] as f64 * w;
        }
        fft(&mut re, &mut im);
        let k = if self.psd_frames < 4 { 1.0 / (self.psd_frames as f64 + 1.0) } else { 0.25 };
        for b in 0..=n / 2 {
            let p = re[b] * re[b] + im[b] * im[b];
            self.psd[b] += (p - self.psd[b]) * k;
        }
        self.psd_frames += 1;
        self.snr_db = self.measure_snr();
        // Was a station there, this window? Its band's power over the noise, both from this spectrum alone (a
        // receiver's AGC lifts the noise as a station goes: a floor from earlier would take that for a signal).
        let bin = self.rate / FFT_N as f64;
        let hi = self.hi_now();
        let edge = self.s.baud * 1.5;
        let (a, b) = (
            ((hi - self.s.shift - edge) / bin).floor().max(1.0) as usize,
            (((hi + edge) / bin).ceil() as usize).min(n / 2),
        );
        let pw = |k: usize| re[k] * re[k] + im[k] * im[k];
        // (one spectrum's bins: exponential, the median ln 2 of the mean)
        let nb = (self.flanks(a, b, pw) / std::f64::consts::LN_2).max(1e-30);
        let excess: f64 = (a..=b).map(|k| pw(k) - nb).sum::<f64>() / (nb * (b - a + 1) as f64);
        let present = self.psd_frames >= 3 && excess >= PRESENT;
        if let Some(t) = self.trace.as_mut() {
            t.push(format!(
                "{:8.3}s SPEC excess={excess:.2} present={present} queued={}",
                self.n as f64 / self.front_rate,
                self.queue.len()
            ));
        }
        let end = self.n as f64;
        self.wins.push_back((end - FFT_N as f64 * self.front_rate / self.rate, end, present));
        while self.wins.len() > 24 {
            self.wins.pop_front();
        }
        self.decide(present);
        self.tick();
    }

    /// What's queued, out (a station was there) or dropped (none: and then not locked to it any more). A character is
    /// judged by the first spectrum centred after its end: the station still there once it has gone (one cut short as
    /// the station stopped, its last bits noise, is mostly after the carrier in that window, and goes).
    fn decide(&mut self, present: bool) {
        let quiet = self.snr_db < SQUELCH_DB;
        // (the window's centre in the front end's samples; their content is a little older still, the filters' delay)
        let centre = self.n as f64 - FFT_N as f64 / 2.0 * self.front_rate / self.rate;
        let l = self.l;
        while let Some((t, e)) = self.queue.front() {
            let (t, char) = (*t, matches!(e, Event::Char(..)));
            if t > centre {
                break;
            }
            // Read at the station's end or start, noise there: a spectrum after it, or just before it, has no station
            // (a cut, or the flywheel past the end; the search before the start), or it is printed (a fade).
            let mut drop = false;
            if char && present && !quiet {
                let edge = match self.judged {
                    Some((at, e)) if at == t => e,
                    _ => {
                        let e = self.edge(t);
                        self.judged = Some((t, e));
                        e
                    }
                };
                match edge {
                    Edge::End => match self.wins.iter().find(|w| w.0 >= t + 0.5 * l) {
                        None => break,
                        Some(w) => drop = !w.2,
                    },
                    Edge::Start => {
                        drop = self.wins.iter().any(|w| !w.2 && w.1 >= t - 7.0 * l - 0.2 * self.front_rate && w.1 <= t)
                    }
                    Edge::No => {}
                }
            }
            let (_, e) = self.queue.pop_front().unwrap();
            match e {
                Event::Char(..) if !present || quiet || drop => {}
                e => self.events.push(e),
            }
        }
        self.absent = if present { 0 } else { self.absent + 1 };
        // (a fade empties a window now and then: the flywheel keeps time through it, what it reads dropped)
        if self.absent >= ABSENT_UNLOCK {
            let was = self.uarts[self.active].locked;
            self.sig = 0.0;
            for u in &mut self.uarts {
                if u.locked {
                    u.locked = false;
                    u.due = None;
                    u.chain = 0;
                    u.held.clear();
                }
            }
            if was && !matches!(self.events.last(), Some(Event::Unlocked)) {
                self.events.push(Event::Unlocked);
            }
        }
    }

    /// Whether the character whose frame ends (its stop's first bit) at `t` looks like noise at the station's end or
    /// start: cut short as it stopped, or read after (the flywheel); begun before it started, or read before (the
    /// search). The station strong enough to tell (its level from its recent frames, and the bits about this one); the
    /// frame at the noise from some bit on and for the five bits after, where the next start and more would be; or up
    /// to some data bit (or throughout) and for the three before. (A deep fade looks the same: `decide` asks the
    /// spectra.)
    fn edge(&mut self, t: f64) -> Edge {
        let l = self.l;
        let p = t - 7.0 * l;
        let (a, b) = ((p - 3.0 * l - self.base as f64).round(), (p + 13.5 * l - self.base as f64).round());
        if a < 0.0 || b > self.lvl.len() as f64 {
            return Edge::No;
        }
        let at = |k: f64| self.presence(p + (k + 0.2) * l, p + (k + 0.8) * l);
        // (start, five data, the stop's first bit; five bits from where the next start would be; three before)
        let bits: [f32; 7] = std::array::from_fn(|k| at(k as f64));
        let after: [f32; 5] = std::array::from_fn(|k| at(7.5 + k as f64));
        let before: [f32; 3] = std::array::from_fn(|k| at(k as f64 - 3.0));
        let peak = bits.iter().copied().fold(0.0, f32::max);
        // (about it: the middle of each side, not its peak, which a fading station's few bits can far exceed)
        let mid = |v: &[f32]| {
            let mut v = v.to_vec();
            v.sort_by(f32::total_cmp);
            v[v.len() / 2]
        };
        let reference = peak.max(self.sig).max(mid(&after)).max(mid(&before));
        self.sig = if self.sig == 0.0 { peak } else { self.sig + (peak - self.sig) * 0.3 };
        let floor = self.floor as f32;
        if reference < CUT_STRONG * floor {
            return Edge::No;
        }
        let low = |x: &f32| *x < reference * CUT_LOW && *x < floor * CUT_NOISE;
        if after.iter().all(low) && (0..=5).any(|k| bits[k..].iter().all(low)) {
            Edge::End
        } else if before.iter().all(low) && (2..=7).any(|k| bits[..k].iter().all(low)) {
            Edge::Start
        } else {
            Edge::No
        }
    }

    /// The median of the bins either side of the band a..=b (FLANK_HZ each side): the noise there, as the receiver's
    /// passband shapes it (a median over the whole audio would sit under it where the passband rolls off).
    fn flanks(&self, a: usize, b: usize, p: impl Fn(usize) -> f64) -> f64 {
        let bin = self.rate / FFT_N as f64;
        let w = (FLANK_HZ / bin) as usize;
        let top = self.psd.len() - 1;
        let mut v: Vec<f64> = (a.saturating_sub(w).max(1)..a).chain(b + 1..(b + 1 + w).min(top)).map(p).collect();
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(|x, y| x.total_cmp(y));
        v[v.len() / 2]
    }

    /// The noise per bin: the median of 200..3200 Hz (a few signals there don't move it), unbiased (the median of an
    /// averaged power spectrum's bins is under their mean).
    fn noise_bin(&self) -> f64 {
        let bin = self.rate / FFT_N as f64;
        let (lo, hi) = ((200.0 / bin) as usize, ((3200.0 / bin) as usize).min(self.psd.len() - 1));
        let mut v: Vec<f64> = self.psd[lo..hi].to_vec();
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2].max(1e-30) / MEDIAN_BIAS
    }

    /// Signal to noise in 3 kHz, dB: the power above the noise from below the space tone to above the mark (the
    /// keyed spectrum's main lobes), over the noise in 3 kHz. About −30 with nothing there.
    fn measure_snr(&self) -> f64 {
        if self.psd_frames < 3 {
            return -30.0;
        }
        let bin = self.rate / FFT_N as f64;
        let hi = self.hi_now();
        let edge = self.s.baud * 1.5;
        let (a, b) = (
            ((hi - self.s.shift - edge) / bin).floor().max(1.0) as usize,
            (((hi + edge) / bin).ceil() as usize).min(self.psd.len() - 1),
        );
        let n = (self.flanks(a, b, |k| self.psd[k]) / MEDIAN_BIAS).max(1e-30);
        let sig: f64 = self.psd[a..=b].iter().map(|p| p - n).sum();
        let db = 10.0 * (sig.max(1e-30) / (n * 3000.0 / bin)).log10();
        db.max(-30.0)
    }

    /// The higher tone of an RTTY pair (this shift) within `range` Hz of `near` (the higher tone), by the spectrum:
    /// both tones clear of the noise, the pair strongest there. None: no such pair.
    pub fn find(&self, near: f64, range: f64) -> Option<f64> {
        if self.psd_frames < 2 {
            return None;
        }
        let bin = self.rate / FFT_N as f64;
        let at = |hz: f64| -> f64 {
            let b = hz / bin;
            let i = b.floor() as usize;
            if i + 1 >= self.psd.len() {
                return 0.0;
            }
            let f = b - i as f64;
            self.psd[i] * (1.0 - f) + self.psd[i + 1] * f
        };
        let noise = self.noise_bin() * MEDIAN_BIAS;
        let mut best: Option<(f64, f64)> = None;
        let step = bin / 4.0;
        let mut f = near - range;
        while f <= near + range {
            let (a, b) = (at(f), at(f - self.s.shift));
            if a > noise * 8.0 && b > noise * 8.0 {
                let sc = a.min(b);
                if best.is_none_or(|(s, _)| sc > s) {
                    best = Some((sc, f));
                }
            }
            f += step;
        }
        best.map(|(_, f)| f)
    }
}

/// An in-place radix-2 FFT (n a power of two).
pub(crate) fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for i in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let (tr, ti) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let t = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = t;
            }
        }
        len <<= 1;
    }
}
