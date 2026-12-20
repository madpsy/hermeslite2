//! Over-the-horizon radar canceller.
//!
//! An OTH radar on HF is a buzz 10–20 kHz wide at its sweep rate: 40 a second for the Russian 29B6, 25 or 50 for the
//! British one on Cyprus, a handful of rates for the Chinese ones. In an SSB passband it is often 10 dB or more above
//! the station under it. It also repeats exactly, sweep after sweep, for as long as it dwells, because its own Doppler
//! processing needs it to: so it can be predicted from the sweeps either side and subtracted, which leaves what
//! doesn't repeat.
//!
//! One instance is one stream at one sample rate, of one of two kinds:
//!
//! - audio: demodulated (SSB, AM), mono, 8–24 kHz. One radar.
//! - IQ: the complex baseband, 8–400 kHz. Every radar in the band (up to three), each found and tracked on its own;
//!   and because the whole of each is seen, a steadier lock and more taken out than audio manages.
//!
//! Samples come out delayed by a fixed [`Othr::latency`] whether or not a radar is present, so locking and releasing
//! never glitch; with no radar the output is the input, delayed, sample for sample.
//!
//! A port of a C++ canceller (`othr.cpp`, GPL-3.0, by this project's author), step for step: [`Othr::with`] and
//! [`Othr::audio`] put out the reference's output bit for bit (the tests compare them). [`Othr::iq`] goes further in
//! one place: each radar's slice reaches to where its skirts meet the floor, which the reference left in.

mod core;
mod iq;
mod math;

use self::core::{AUDIO_EDGES, Core};
use self::iq::{Iq, NCH};
use self::math::{PI, pow2_at_least, sincos};

/// The most samples the reference takes in one call: [`Othr::process_iq`] and [`Othr::process_audio`] take any
/// number, as that many calls of this many (and the rest).
pub const MAX_BLOCK: usize = 4096;

/// The trade the reference offers: two passes (more taken out), or one (half the delay).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Quality {
    #[default]
    Best,
    Fast,
}

/// What is known of one radar being tracked.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Radar {
    /// Sweeps a second.
    pub rate_hz: f32,
    /// How radar-like, 0..1.
    pub score: f32,
    /// Seconds since the lock was made.
    pub locked_s: f32,
    /// IQ: where it is, from the centre of the stream (Hz).
    pub centre_hz: f32,
    /// IQ: how wide, 6 dB down; 0 when it fills a narrow stream edge to edge (or in audio).
    pub width_hz: f32,
}

/// Audio: the dry path, the Hilbert transformer and one core.
struct Audio {
    core: Box<Core>,
    x: Vec<f32>, // mirrored ring
    xsize: u32,
    xmask: u32,
    hd: i32,       // Hilbert delay
    hil: Vec<f32>, // 2·hd + 1
}

enum Kind {
    Unsupported,
    Audio(Box<Audio>),
    Iq(Box<Iq>),
}

pub struct Othr {
    fs: f64,
    iq: bool,
    latency: i32,
    t: i64,
    kind: Kind,
    // levels
    pin: f64,
    pout: f64,
    gain: f64,
    makeup: bool,
}

impl Othr {
    /// An audio instance at `fs` Hz (8–24 kHz; another rate passes the audio through, [`Othr::supported`] false).
    pub fn audio(fs: f32, quality: Quality) -> Othr {
        Othr::with(fs, false, 0.2, 1, 8, quality.passes())
    }

    /// An IQ instance at `fs` Hz (8–400 kHz; another rate passes the I/Q through), each radar's slice reaching to
    /// where its skirts meet the floor (not the reference's: [`Othr::with`] is it exactly).
    pub fn iq(fs: f32, quality: Quality) -> Othr {
        let mut o = Othr::with(fs, true, 0.2, 1, 8, quality.passes());
        if let Kind::Iq(q) = &mut o.kind {
            q.skirts = true;
        }
        o
    }

    /// The reference's `create`, with its knobs: seconds of look-ahead for the comb, frames of look-ahead for the
    /// weights, past sweeps in the template, passes.
    pub fn with(fsf: f32, iq: bool, lookahead_s: f32, weight_ahead: i32, past: i32, passes: i32) -> Othr {
        let fs = fsf as f64;
        let passes = if passes == 1 { 1 } else { 2 };
        let mut o =
            Othr { fs, iq, latency: 0, t: 0, kind: Kind::Unsupported, pin: 0.0, pout: 0.0, gain: 1.0, makeup: false };
        if iq {
            if (8000.0..=400000.0).contains(&fs) {
                let (q, latency) = Iq::new(fs, lookahead_s, weight_ahead, past, passes);
                o.latency = latency;
                o.kind = Kind::Iq(q);
            }
            return o;
        }
        if !(8000.0..=24000.0).contains(&fs) {
            return o;
        }
        let core = Core::new(fs, lookahead_s, weight_ahead, past, passes, &AUDIO_EDGES, false);
        // Hilbert transformer: odd taps of 2/(pi m), Blackman-windowed.
        let hd = (0.0106 * fs + 0.5) as i32;
        let mut hil = vec![0f32; (2 * hd + 1) as usize];
        for m in -hd..=hd {
            let mut v = 0.0;
            if m & 1 != 0 {
                let (_s1, c1) = sincos(PI * (m + hd) as f64 / hd as f64);
                let (_s2, c2) = sincos(2.0 * PI * (m + hd) as f64 / hd as f64);
                v = 2.0 / (PI * m as f64) * (0.42 - 0.5 * c1 + 0.08 * c2);
            }
            // stored reversed, so the filter is a plain dot product over x
            hil[(hd - m) as usize] = v as f32;
        }
        o.latency = hd + core.latency;
        let xsize = pow2_at_least((o.latency + 2 * hd + 8) as f64) as u32;
        o.kind =
            Kind::Audio(Box::new(Audio { core, x: vec![0.0; 2 * xsize as usize], xsize, xmask: xsize - 1, hd, hil }));
        o
    }

    /// Whether the rate is one it runs at (else it passes its input through, undelayed).
    pub fn supported(&self) -> bool {
        !matches!(self.kind, Kind::Unsupported)
    }

    pub fn is_iq(&self) -> bool {
        self.iq
    }

    pub fn rate(&self) -> f64 {
        self.fs
    }

    /// Samples of delay through the stage (0 when unsupported).
    pub fn latency(&self) -> usize {
        self.latency as usize
    }

    /// Audio: bring the cleaned audio back up to the input's level (for audio that has been through an AGC, which
    /// turned everything down for the radar).
    pub fn set_makeup(&mut self, on: bool) {
        self.makeup = on;
    }

    /// The make-up gain now (linear).
    pub fn makeup_gain(&self) -> f32 {
        self.gain as f32
    }

    /// Smoothed mean square in, and out (before make-up gain): about a second.
    pub fn powers(&self) -> (f32, f32) {
        (self.pin as f32, self.pout as f32)
    }

    /// Forget the radars (a retune): the trackers start again. Audio is not dropped: what is in the delay line goes
    /// on being combed with the radar it was locked to, and a radar back at the same rate is taken back at once.
    pub fn reset(&mut self) {
        match &mut self.kind {
            Kind::Unsupported => {}
            Kind::Audio(a) => a.core.reset(),
            Kind::Iq(q) => {
                for ch in q.ch.iter_mut() {
                    if let Some(c) = ch.core.as_mut() {
                        c.reset();
                    }
                }
            }
        }
    }

    /// The i-th radar's core being tracked, and its channel in IQ.
    fn radar_core(&self, mut i: usize) -> Option<(&Core, Option<&iq::Channel>)> {
        match &self.kind {
            Kind::Unsupported => None,
            Kind::Audio(a) => (i == 0 && a.core.locked != 0).then_some((&*a.core, None)),
            Kind::Iq(q) => {
                for ch in q.ch.iter().take(NCH) {
                    let Some(c) = ch.core.as_ref() else { continue };
                    if c.locked == 0 {
                        continue;
                    }
                    if i == 0 {
                        return Some((c, Some(ch)));
                    }
                    i -= 1;
                }
                None
            }
        }
    }

    /// The radars being tracked now (at most one in audio, three in IQ).
    pub fn radars(&self) -> Vec<Radar> {
        (0..).map_while(|i| self.radar(i)).collect()
    }

    /// Radar i, as the reference's `othr_radar` gives it.
    pub fn radar(&self, i: usize) -> Option<Radar> {
        let (c, ch) = self.radar_core(i)?;
        let p = c.period();
        Some(Radar {
            rate_hz: if p > 0.0 { (c.fs / p) as f32 } else { 0.0 },
            score: c.score as f32,
            locked_s: ((c.zn - c.lock_t) as f64 / c.fs) as f32,
            centre_hz: ch.map_or(0.0, |ch| (0.5 * (ch.lo + ch.hi)) as f32),
            width_hz: ch.map_or(0.0, |ch| ch.bw as f32),
        })
    }

    /// How radar-like the input is, 0..1: in audio the tracker's score whether locked or not; in IQ the first
    /// radar's.
    pub fn score(&self) -> f32 {
        match &self.kind {
            Kind::Audio(a) => a.core.score as f32,
            _ => self.radar(0).map_or(0.0, |r| r.score),
        }
    }

    /// Locks made since it was made.
    pub fn locks(&self) -> u64 {
        match &self.kind {
            Kind::Unsupported => 0,
            Kind::Audio(a) => a.core.locks as u64,
            Kind::Iq(q) => q.ch.iter().filter_map(|c| c.core.as_ref()).map(|c| c.locks as u64).sum(),
        }
    }

    /// I/Q in, cleaned I/Q out (as long), `latency` samples behind. An audio instance passes it through.
    pub fn process_iq(&mut self, in_i: &[f32], in_q: &[f32], out_i: &mut [f32], out_q: &mut [f32]) {
        let n = in_i.len();
        assert!(in_q.len() == n && out_i.len() == n && out_q.len() == n);
        let Kind::Iq(q) = &mut self.kind else {
            out_i.copy_from_slice(in_i);
            out_q.copy_from_slice(in_q);
            return;
        };
        let mut done = 0;
        while done < n {
            let c = (n - done).min(MAX_BLOCK);
            let r = done..done + c;
            q.process(
                self.latency,
                &in_i[r.clone()],
                &in_q[r.clone()],
                &mut out_i[r.clone()],
                &mut out_q[r],
                &mut self.pin,
                &mut self.pout,
            );
            self.t = q.t;
            done += c;
        }
    }

    /// Audio in, cleaned audio out (as long), `latency` samples behind. An IQ instance passes it through.
    pub fn process_audio(&mut self, input: &[f32], out: &mut [f32]) {
        let n = input.len();
        assert_eq!(out.len(), n);
        if !matches!(self.kind, Kind::Audio(_)) {
            out.copy_from_slice(input);
            return;
        }
        let mut done = 0;
        while done < n {
            let c = (n - done).min(MAX_BLOCK);
            self.audio_block(&input[done..done + c], &mut out[done..done + c]);
            done += c;
        }
    }

    /// The reference's `othr_process` for an audio instance: one call of at most `MAX_BLOCK`.
    fn audio_block(&mut self, input: &[f32], out: &mut [f32]) {
        let Kind::Audio(au) = &mut self.kind else { return };
        let n = input.len();
        let a = 1.0 / self.fs; // one-second level smoothing
        let hop = au.core.hop() as usize;
        let mut done = 0;
        while done < n {
            let c = (n - done).min(hop);
            for &v in &input[done..done + c] {
                let k = (self.t as u32 & au.xmask) as usize;
                au.x[k] = v;
                au.x[k + au.xsize as usize] = v;
                self.t += 1;
                let zi = self.t - 1 - au.hd as i64; // the sample the filter is centred on
                if zi >= 0 {
                    let base = ((zi - au.hd as i64) as u32 & au.xmask) as usize;
                    let len = (2 * au.hd + 1) as usize;
                    let xs = &au.x[base..base + len];
                    let mut acc = 0f32;
                    for j in 0..len {
                        acc += au.hil[j] * xs[j];
                    }
                    au.core.push(xs[au.hd as usize], acc);
                }
            }
            au.core.run(c as i32);

            for i in 0..c {
                let idx = self.t - c as i64 + i as i64 - self.latency as i64;
                let (mut dry, mut y) = (0f32, 0f32);
                if idx >= 0 {
                    let (er, _ei) = au.core.estimate(idx);
                    dry = au.x[(idx as u32 & au.xmask) as usize];
                    y = dry - er;
                }
                self.pin += (dry as f64 * dry as f64 - self.pin) * a;
                self.pout += (y as f64 * y as f64 - self.pout) * a;
                if self.makeup {
                    let mut g = if self.pout > 1e-12 { (self.pin / self.pout).sqrt() } else { 1.0 };
                    g = g.clamp(1.0, 10.0);
                    self.gain += (g - self.gain) * a * 4.0;
                    y = (y as f64 * self.gain) as f32;
                } else {
                    self.gain = 1.0;
                }
                out[done + i] = y;
            }
            done += c;
        }
    }
}

impl Quality {
    fn passes(self) -> i32 {
        match self {
            Quality::Best => 2,
            Quality::Fast => 1,
        }
    }
}

#[cfg(test)]
mod tests;
