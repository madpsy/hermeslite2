//! A CW decoder: a receiver's audio (a signal heard at the CW pitch) to text.
//!
//! The audio is mixed down from the pitch and low-passed (two poles at 150 Hz: about ±100 Hz around the pitch, fast
//! enough for 50 wpm), and its power taken in 4 ms frames. The decision is on a two-frame running mean, the signal's
//! level on a three-frame one (noise's own peaks are lower in them; a 50 wpm dit is six frames):
//! - The signal: a peak tracker, instant attack, falling 5 dB/s.
//! - The noise: the key-up frames' level averaged in dB over about 200 ms, each frame's pull capped (an element's
//!   edge, signal still in it, barely moves it), plus what a log average falls short of the mean by. It starts from
//!   the median of the first 100 ms (after any digital silence: a receiver's first samples can be zeros), and while
//!   the key is down it creeps up 2.5 dB/s.
//! - Key-down: above half-way between them, but no more than 3 dB under the signal when it stands 30 dB over the
//!   noise (half power: on the running mean, where a mark keeps its length) and 6 dB when under 20 dB (noise on a weak
//!   mark dips it), with hysteresis. Nothing is decoded while the signal stands less than 7 dB over the noise.
//! - A change must hold for two frames; a mark or gap much shorter than a dit is taken back into what it interrupted;
//!   a key-down over a second is no element (a carrier, or noise taken for one): it is dropped and the noise reset to
//!   its lowest level.
//!
//! Speed: the last 24 marks (those over five times the median left out), split into two clusters on a log scale. With
//! both present, the dit is the geometric mean of the short cluster and a third of the long one, and marks are told
//! apart at the geometric middle of the two; with one kind only (all dits or all dahs), the element gaps (one dit
//! each) say which. Elements are classified when their character ends (a gap over two dits), with the speed as it
//! stands then; a gap over five dits is a word space.
//!
//! Tested on synthetic CW: full copy from 10 dB SNR in 200 Hz, 12–45 wpm (the speed read within 8 %), ±20 % hand-sent
//! timing, weight 65, 80 Hz off the pitch, runs of one element kind; three minutes of noise alone gives nothing.

use rustfft::num_complex::Complex32 as C;
use std::collections::VecDeque;

const FRAME_MS: f32 = 4.0;
const HISTORY: usize = 24;
/// The signal's peak over the noise's mean below which nothing is decoded, dB.
const GATE_DB: f32 = 7.0;
const WARM_FRAMES: u32 = 25;
/// The mean of noise power over its average in dB (about 2 dB for a 4 ms frame of it).
const LOG_BIAS_DB: f32 = 2.0;
const STUCK_MS: f32 = 1000.0;
/// Most text held for the client between takes.
const OUT_MAX: usize = 4096;

/// The codes: letters, digits, punctuation and prosigns (written in angle brackets).
const CODES: &[(&str, &str)] = &[
    (".-", "A"),
    ("-...", "B"),
    ("-.-.", "C"),
    ("-..", "D"),
    (".", "E"),
    ("..-.", "F"),
    ("--.", "G"),
    ("....", "H"),
    ("..", "I"),
    (".---", "J"),
    ("-.-", "K"),
    (".-..", "L"),
    ("--", "M"),
    ("-.", "N"),
    ("---", "O"),
    (".--.", "P"),
    ("--.-", "Q"),
    (".-.", "R"),
    ("...", "S"),
    ("-", "T"),
    ("..-", "U"),
    ("...-", "V"),
    (".--", "W"),
    ("-..-", "X"),
    ("-.--", "Y"),
    ("--..", "Z"),
    ("-----", "0"),
    (".----", "1"),
    ("..---", "2"),
    ("...--", "3"),
    ("....-", "4"),
    (".....", "5"),
    ("-....", "6"),
    ("--...", "7"),
    ("---..", "8"),
    ("----.", "9"),
    (".-.-.-", "."),
    ("--..--", ","),
    ("..--..", "?"),
    ("-..-.", "/"),
    ("-....-", "-"),
    ("-.--.-", ")"),
    (".----.", "'"),
    ("-.-.--", "!"),
    ("---...", ":"),
    ("-.-.-.", ";"),
    (".-..-.", "\""),
    (".--.-.", "@"),
    (".-...", "&"),
    ("-...-", "="),
    (".-.-.", "<AR>"),
    ("...-.-", "<SK>"),
    ("-.--.", "<KN>"),
    ("........", "<HH>"),
];

pub fn decode_symbol(sym: &str) -> &'static str {
    CODES.iter().find(|(c, _)| *c == sym).map_or("*", |(_, t)| t)
}

/// The code for a character (for tests and tools): `.`/`-`.
pub fn code_of(c: char) -> Option<&'static str> {
    let u = c.to_ascii_uppercase().to_string();
    CODES.iter().find(|(_, t)| *t == u).map(|(c, _)| *c)
}

pub struct CwDecoder {
    fs: f32,
    pitch: f32,
    ph: f32,
    a: f32,
    lp: [C; 2],
    frame_len: usize,
    acc: f32,
    n: usize,
    started: bool,
    warm: u32,
    warm_levels: Vec<f32>,
    /// The lowest level in the current key-down.
    run_min: f32,
    /// The last three frames' power (linear).
    recent: [f32; 3],
    sig: f32,
    noise: f32,
    on: bool,
    /// Frames the raw state has differed from `on`.
    differ: u32,
    /// Frames in the current state (debounced).
    run: u32,
    /// The gap before the current mark (frames), for taking back a mark too short to be one.
    gap_before: u32,
    marks: VecDeque<f32>,
    gaps: VecDeque<f32>,
    dit: f32,
    split: f32,
    /// The current character's marks (ms).
    cur: Vec<f32>,
    flushed: bool,
    spaced: bool,
    wrote: bool,
    out: String,
}

impl CwDecoder {
    pub fn new(fs: f32, pitch: f32) -> CwDecoder {
        let fc = 150.0;
        CwDecoder {
            fs,
            pitch,
            ph: 0.0,
            a: 1.0 - (-std::f32::consts::TAU * fc / fs).exp(),
            lp: [C::default(); 2],
            frame_len: ((fs * FRAME_MS / 1000.0).round() as usize).max(1),
            acc: 0.0,
            n: 0,
            started: false,
            warm: 0,
            warm_levels: Vec::with_capacity(WARM_FRAMES as usize),
            run_min: f32::MAX,
            recent: [0.0; 3],
            sig: -200.0,
            noise: -200.0,
            on: false,
            differ: 0,
            run: 0,
            gap_before: 0,
            marks: VecDeque::new(),
            gaps: VecDeque::new(),
            dit: 60.0,
            split: 120.0,
            cur: Vec::new(),
            flushed: true,
            spaced: true,
            wrote: false,
            out: String::new(),
        }
    }

    pub fn set_pitch(&mut self, hz: f32) {
        self.pitch = hz;
    }

    /// The speed now, words per minute (PARIS).
    pub fn wpm(&self) -> f32 {
        1200.0 / self.dit
    }

    /// Whether the key is down now (for a light).
    pub fn key(&self) -> bool {
        self.on
    }

    /// Text decoded since the last take.
    pub fn take(&mut self) -> String {
        std::mem::take(&mut self.out)
    }

    pub fn process(&mut self, x: &[f32]) {
        let dph = std::f32::consts::TAU * self.pitch / self.fs;
        for &v in x {
            let z = C::from_polar(v, -self.ph);
            self.ph += dph;
            if self.ph > std::f32::consts::TAU {
                self.ph -= std::f32::consts::TAU;
            }
            self.lp[0] += (z - self.lp[0]) * self.a;
            self.lp[1] += (self.lp[0] - self.lp[1]) * self.a;
            self.acc += self.lp[1].norm_sqr();
            self.n += 1;
            if self.n == self.frame_len {
                let p = 10.0 * (self.acc / self.n as f32 + 1e-20).log10();
                self.acc = 0.0;
                self.n = 0;
                self.frame(p);
            }
        }
    }

    fn frame(&mut self, p: f32) {
        if !self.started {
            // (not from digital silence: a receiver's first samples can be zeros, far under its noise)
            if p < -140.0 {
                return;
            }
            self.started = true;
            self.sig = p;
            self.noise = p;
            self.recent = [10f32.powf(p / 10.0); 3];
        }
        // Warm-up (100 ms): the noise from the median frame (noise's, even with a signal being sent for part of the
        // time), and the signal's peak; then both are tracked.
        if self.warm < WARM_FRAMES {
            self.warm += 1;
            self.recent = [self.recent[1], self.recent[2], 10f32.powf(p / 10.0)];
            self.warm_levels.push(p);
            self.sig = self.sig.max(p);
            if self.warm == WARM_FRAMES {
                self.warm_levels.sort_by(f32::total_cmp);
                // (a frame of noise's median is 1.6 dB under its mean)
                self.noise = self.warm_levels[self.warm_levels.len() / 2] + 1.6;
            }
            return;
        }
        // Running means: the key decision over two frames, the signal's peak over three (noise's peaks are lower in
        // them, a mark's level the same: the shortest, at 50 wpm, is six frames).
        self.recent = [self.recent[1], self.recent[2], 10f32.powf(p / 10.0)];
        let db = |v: f32| 10.0 * (v + 1e-20).log10();
        let p2 = db((self.recent[1] + self.recent[2]) / 2.0);
        let p3 = db(self.recent.iter().sum::<f32>() / 3.0);
        self.sig = if p3 > self.sig { p3 } else { self.sig - 0.02 };
        let span = self.sig - self.noise;
        // Half-way, but at most 3 dB under the peak for a strong signal (half power: on the running mean, a box over
        // the edge, that's where a mark's length is kept) and 6 dB for a weak one (noise on the mark dips it).
        let cap = 6.0 - 3.0 * ((span - 20.0) / 10.0).clamp(0.0, 1.0);
        let thr = self.sig - (0.5 * span).min(cap);
        let h = (0.1 * span).min(1.5);
        let raw = span >= GATE_DB && if self.on { p2 > thr - h } else { p2 > thr + h };
        if self.on {
            self.run_min = self.run_min.min(p2);
            if self.run as f32 * FRAME_MS > STUCK_MS {
                // A key-down over a second is no CW element: a carrier, or noise taken for one. What's there is the
                // new noise; the "mark" is dropped.
                self.noise = self.run_min;
                self.sig = self.sig.min(p3);
                self.on = false;
                self.run = 0;
                self.differ = 0;
                self.cur.clear();
                self.flushed = true;
                return;
            }
        } else {
            self.run_min = f32::MAX;
        }
        if !raw {
            // The noise: the key-up frames' level averaged in dB, each frame's pull capped (an element's edge, signal
            // still in it, moves it little), plus what a log average falls short of the mean by.
            let at = self.noise - LOG_BIAS_DB;
            self.noise = at + 0.02 * (p - at).clamp(-20.0, 6.0) + LOG_BIAS_DB;
        } else {
            // Key-down creeps the noise up 2.5 dB/s: a dah moves it 0.3 dB, and a state stuck on (a carrier, or a
            // noise reference left too low) comes free.
            self.noise += 0.01;
        }
        self.run += 1;
        if raw != self.on {
            self.differ += 1;
            if self.differ >= 2 {
                let ended = self.run - self.differ;
                let fresh = self.differ;
                self.differ = 0;
                self.flip(ended, fresh);
            }
        } else {
            self.differ = 0;
        }
        if !self.on {
            self.in_gap();
        }
    }

    /// The state changes: `ended` frames of the old one, `fresh` of the new one already.
    fn flip(&mut self, ended: u32, fresh: u32) {
        let ms = ended as f32 * FRAME_MS;
        let glitch = ms < (0.3 * self.dit).max(10.0);
        if self.on {
            // A mark ends.
            if glitch {
                // Noise, not a mark: the gap before it goes on.
                self.on = false;
                self.run = self.gap_before + ended + fresh;
                return;
            }
            self.on = false;
            self.run = fresh;
            self.cur.push(ms);
            push(&mut self.marks, ms);
            self.estimate();
        } else {
            // A gap ends.
            if glitch && !self.cur.is_empty() && !self.flushed {
                // A dropout inside a mark: the mark goes on.
                if let Some(last) = self.cur.pop() {
                    self.marks.pop_back();
                    self.on = true;
                    self.run = (last / FRAME_MS).round() as u32 + ended + fresh;
                    return;
                }
            }
            if !self.flushed && ended > 0 {
                push(&mut self.gaps, ms);
            }
            self.gap_before = ended;
            self.on = true;
            self.run = fresh;
        }
    }

    fn in_gap(&mut self) {
        let ms = self.run as f32 * FRAME_MS;
        if !self.flushed && ms > 2.0 * self.dit {
            self.flush();
        }
        if !self.spaced && self.wrote && ms > 5.0 * self.dit {
            self.write(" ");
            self.spaced = true;
        }
    }

    fn flush(&mut self) {
        self.flushed = true;
        if self.cur.is_empty() {
            return;
        }
        let sym: String = self.cur.iter().map(|&m| if m < self.split { '.' } else { '-' }).collect();
        self.cur.clear();
        self.write(decode_symbol(&sym));
        self.spaced = false;
        self.wrote = true;
    }

    fn write(&mut self, s: &str) {
        if self.out.len() + s.len() > OUT_MAX {
            let cut = self.out.len() + s.len() - OUT_MAX;
            let cut = (cut..self.out.len()).find(|&i| self.out.is_char_boundary(i)).unwrap_or(self.out.len());
            self.out.drain(..cut);
        }
        self.out.push_str(s);
    }

    fn estimate(&mut self) {
        // (the character being sent is open again)
        self.flushed = false;
        if self.marks.len() < 2 {
            // One mark: told by the speed as it stands.
            self.split = 2.0 * self.dit;
            return;
        }
        // Marks over five times the median aren't elements (a tune carrier, noise run in): left out.
        let mut sorted: Vec<f32> = self.marks.iter().copied().collect();
        sorted.sort_by(f32::total_cmp);
        let med = sorted[sorted.len() / 2];
        let logs: Vec<f32> = self.marks.iter().filter(|&&m| m <= 5.0 * med).map(|m| m.ln()).collect();
        if logs.len() < 2 {
            return;
        }
        let (lo, hi) = logs.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        let est = if hi - lo < 2f32.ln() {
            // One kind: dits if about an element gap long, dahs if about three.
            let mut ms: Vec<f32> = self.marks.iter().copied().filter(|&m| m <= 5.0 * med).collect();
            ms.sort_by(f32::total_cmp);
            let m = ms[ms.len() / 2];
            let g = if self.gaps.len() >= 2 {
                let mut gs: Vec<f32> = self.gaps.iter().copied().collect();
                gs.sort_by(f32::total_cmp);
                gs[gs.len() / 4]
            } else {
                self.dit
            };
            let d = if m > 2.0 * g { m / 3.0 } else { m };
            self.split = 2.0 * d;
            d
        } else {
            let (mut c1, mut c2) = (lo, hi);
            for _ in 0..8 {
                let (mut s1, mut n1, mut s2, mut n2) = (0.0, 0, 0.0, 0);
                for &v in &logs {
                    if (v - c1).abs() <= (v - c2).abs() {
                        s1 += v;
                        n1 += 1;
                    } else {
                        s2 += v;
                        n2 += 1;
                    }
                }
                if n1 > 0 {
                    c1 = s1 / n1 as f32;
                }
                if n2 > 0 {
                    c2 = s2 / n2 as f32;
                }
            }
            self.split = ((c1 + c2) / 2.0).exp();
            ((c1 + c2 - 3f32.ln()) / 2.0).exp()
        };
        let est = est.clamp(20.0, 240.0);
        self.dit = if self.marks.len() < 6 { est } else { self.dit + 0.3 * (est - self.dit) };
    }
}

fn push(q: &mut VecDeque<f32>, v: f32) {
    if q.len() == HISTORY {
        q.pop_front();
    }
    q.push_back(v);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keyed tone for `text` at `wpm` (5 ms raised-cosine edges), with `jitter` (fraction, element by element),
    /// `weight` (50 normal) and white noise of `noise` RMS. 12 kHz.
    fn keyed(text: &str, wpm: f32, pitch: f32, weight: f32, jitter: f32, noise: f32, seed: u32) -> Vec<f32> {
        let fs = 12_000.0;
        let dit = 1.2 / wpm * fs;
        let delta = dit * (weight - 50.0) / 50.0;
        let mut rng = seed.max(1);
        let mut rnd = move || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        let mut runs: Vec<(bool, f32)> = vec![(false, fs * 0.5)];
        for w in text.split(' ') {
            for (ci, c) in w.chars().enumerate() {
                if ci > 0 {
                    runs.push((false, 3.0 * dit - delta));
                }
                for (i, e) in code_of(c).unwrap().chars().enumerate() {
                    if i > 0 {
                        runs.push((false, dit - delta));
                    }
                    runs.push((true, if e == '.' { dit } else { 3.0 * dit } + delta));
                }
            }
            runs.push((false, 7.0 * dit - delta));
        }
        runs.push((false, fs * 0.5));
        let mut out = Vec::new();
        let mut ph = 0f32;
        let edge = (0.005 * fs) as usize;
        // (Each edge centred on its key edge, as the gateware shapes them: a mark is an edge longer, the gap after
        // it an edge shorter, so the half-amplitude points fall at the keying times.)
        for (down, n) in runs {
            let n = (n * (1.0 + jitter * rnd())).max(1.0) as usize;
            let n = if down { n + edge } else { n.saturating_sub(edge).max(1) };
            for i in 0..n {
                let env = if !down {
                    0.0
                } else if i < edge {
                    0.5 - 0.5 * (std::f32::consts::PI * i as f32 / edge as f32).cos()
                } else if n - i < edge {
                    0.5 - 0.5 * (std::f32::consts::PI * (n - i) as f32 / edge as f32).cos()
                } else {
                    1.0
                };
                ph += std::f32::consts::TAU * pitch / fs;
                out.push(0.3 * env * ph.sin());
            }
        }
        let mut g = || {
            // (roughly Gaussian: a sum of four)
            (rnd() + rnd() + rnd() + rnd()) * 0.866
        };
        // (a receiver's audio always has noise: −70 dB here when no more is asked for)
        let noise = noise.max(1e-4);
        for v in out.iter_mut() {
            *v += noise * g();
        }
        out
    }

    fn decode(x: &[f32], pitch: f32) -> (String, f32) {
        let mut d = CwDecoder::new(12_000.0, pitch);
        let mut s = String::new();
        for b in x.chunks(240) {
            d.process(b);
            s.push_str(&d.take());
        }
        (s.trim().to_string(), d.wpm())
    }

    const MSG: &str = "CQ CQ DE G4ABC G4ABC K PARIS PARIS 5NN 73";

    #[test]
    fn clean_cw_decodes_at_any_speed() {
        for wpm in [12.0, 20.0, 30.0, 45.0] {
            let (t, w) = decode(&keyed(MSG, wpm, 600.0, 50.0, 0.0, 0.0, 1), 600.0);
            // (the first word may go while the speed is learnt)
            assert!(t.ends_with("DE G4ABC G4ABC K PARIS PARIS 5NN 73"), "{wpm} wpm: {t}");
            assert!((w / wpm - 1.0).abs() < 0.08, "{wpm} wpm read as {w}");
        }
        // At the starting speed, from the first character.
        assert_eq!(decode(&keyed(MSG, 20.0, 600.0, 50.0, 0.0, 0.0, 1), 600.0).0, MSG);
    }

    #[test]
    fn noise_and_a_hand_on_the_key() {
        // Noise: the tone 20 dB over it in the decoder's ~200 Hz (−11 dB in the whole 6 kHz).
        let n = 0.3 / 2f32.sqrt() / 10f32.powf(20.0 / 20.0) * (6000.0f32 / 200.0).sqrt();
        let (t, _) = decode(&keyed(MSG, 22.0, 600.0, 50.0, 0.0, n, 7), 600.0);
        assert!(t.ends_with("PARIS PARIS 5NN 73"), "noise: {t}");
        // Hand-sent: every element and gap ±20 %.
        let (t, _) = decode(&keyed(MSG, 18.0, 600.0, 50.0, 0.2, 0.0, 3), 600.0);
        assert!(t.ends_with("PARIS PARIS 5NN 73"), "jitter: {t}");
        // Heavy keying (weight 65).
        let (t, _) = decode(&keyed(MSG, 25.0, 600.0, 65.0, 0.0, 0.0, 5), 600.0);
        assert!(t.ends_with("PARIS PARIS 5NN 73"), "weight: {t}");
    }

    #[test]
    fn off_the_pitch_and_runs_of_one_kind() {
        // 80 Hz off the pitch still decodes.
        let (t, _) = decode(&keyed(MSG, 20.0, 680.0, 50.0, 0.0, 0.0, 1), 600.0);
        assert!(t.ends_with("PARIS PARIS 5NN 73"), "{t}");
        // All dits, then all dahs, at 15 wpm (slower than the start): told apart by the gaps.
        let (t, w) = decode(&keyed("EEE SSS HHH 555 TTT MMM OOO", 15.0, 600.0, 50.0, 0.0, 0.0, 1), 600.0);
        assert!(t.ends_with("HHH 555 TTT MMM OOO"), "{t}");
        assert!((w - 15.0).abs() < 1.5, "{w}");
    }

    #[test]
    #[ignore]
    fn from_file() {
        let b = std::fs::read(std::env::var("CW_FILE").unwrap()).unwrap();
        let x: Vec<f32> = b.chunks(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let mut d = CwDecoder::new(48_000.0, 600.0);
        let mut s = String::new();
        for c in x.chunks(960) {
            d.process(c);
            s.push_str(&d.take());
        }
        eprintln!("text {s:?} wpm {} marks {:?} gaps {:?} sig {} noise {}", d.wpm(), d.marks, d.gaps, d.sig, d.noise);
    }

    #[test]
    #[ignore]
    fn snr_sweep() {
        for snr in [8.0f32, 10.0, 12.0, 14.0, 16.0, 18.0] {
            for seed in [7, 11] {
                let n = 0.3 / 2f32.sqrt() / 10f32.powf(snr / 20.0) * (6000.0f32 / 200.0).sqrt();
                let (t, _) = decode(&keyed(MSG, 22.0, 600.0, 50.0, 0.0, n, seed), 600.0);
                eprintln!("{snr} dB seed {seed}: {t}");
            }
        }
    }

    #[test]
    fn noise_alone_decodes_nothing() {
        // A minute of noise, three times over: not a character.
        for seed in [9, 21, 33] {
            let mut long = Vec::new();
            for k in 0..60 {
                long.extend_from_slice(&keyed("", 20.0, 600.0, 50.0, 0.0, 0.05, seed + k));
            }
            let (t, _) = decode(&long, 600.0);
            assert!(t.is_empty(), "seed {seed}: {t:?}");
        }
    }
}
