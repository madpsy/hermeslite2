//! Input NR (the transmit chain's stage 2a, after the mic gain, before the noise gate): a recurrent network that
//! hears speech and room noise apart (fans, computers, keyboards, traffic) and takes the noise out, between words
//! and under them, before anything raises it (the leveller, the compressor). The `inputnr` crate does the work;
//! this is its place in the chain.
//!
//! On, the audio is 20 ms late (`inputnr::LATENCY`), counted in the chain's delay; off, it passes untouched with
//! no delay and no work done. A change crossfades between the two over 10 ms, the network primed with the audio
//! just before (so it starts on the room it hears rather than on silence). Microphone audio only: a test tone is
//! steady, what the network takes for noise.

use inputnr::{Denoise, FRAME, LATENCY};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputNrParams {
    pub on: bool,
    /// How much of what the network finds to be noise goes, % (100: all of it; less mixes the input back in).
    pub strength_pct: f32,
}

impl Default for InputNrParams {
    fn default() -> Self {
        InputNrParams {
            on: true,
            strength_pct: 100.0,
        }
    }
}

impl InputNrParams {
    pub fn clamped(self) -> InputNrParams {
        InputNrParams {
            on: self.on,
            strength_pct: if self.strength_pct.is_finite() {
                self.strength_pct.clamp(0.0, 100.0)
            } else {
                100.0
            },
        }
    }
}

/// One block's reading.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InputNrMeter {
    /// The deepest reduction, dB (≤ 0; 0 while off).
    pub reduction_db: f32,
    /// The highest probability of voice, 0..1.
    pub voice: f32,
}

fn strength(p: &InputNrParams) -> f32 {
    p.strength_pct.clamp(0.0, 100.0) / 100.0
}

/// The crossfade between on and off, samples.
const FADE: usize = 480;
/// 16-bit scale (the network's) and back.
const SCALE: f32 = 32_768.0;

pub struct InputNr {
    nr: Option<Box<Denoise>>,
    /// The last `LATENCY` samples in (to prime the network when it comes on).
    hist: Vec<f32>,
    on: bool,
    /// Samples of crossfade left (from the other state to this one).
    fade: usize,
}

impl Default for InputNr {
    fn default() -> Self {
        Self::new()
    }
}

impl InputNr {
    pub fn new() -> InputNr {
        InputNr {
            nr: None,
            hist: vec![0.0; LATENCY],
            on: false,
            fade: 0,
        }
    }

    /// The delay while on, or off, samples.
    pub fn delay_for(on: bool) -> usize {
        if on { LATENCY } else { 0 }
    }

    /// A chain's, its state (on or off) taken from the start rather than faded into.
    pub fn starting(on: bool) -> InputNr {
        let mut n = InputNr::new();
        if on {
            n.nr = Some(Box::new(Denoise::new()));
            n.on = true;
        }
        n
    }

    /// A block in place (a whole number of 10 ms frames). `active`: the stage wanted (on, a voice mode, the mic).
    pub fn process(&mut self, x: &mut [f32], p: &InputNrParams, active: bool) -> InputNrMeter {
        assert_eq!(x.len() % FRAME, 0);
        let mut m = InputNrMeter::default();
        if active != self.on {
            self.on = active;
            self.fade = FADE;
            if active {
                // (primed on what came just before: its output the audio as it would have been, 20 ms back)
                let d = self.nr.get_or_insert_with(|| Box::new(Denoise::new()));
                d.reset();
                let mut out = [0.0f32; FRAME];
                for f in self.hist.as_chunks::<FRAME>().0 {
                    d.process(&mut out, &f.map(|v| v * SCALE), strength(p));
                }
            }
        }
        self.remember(x);
        if !self.on && self.fade == 0 {
            return m;
        }
        // The network's output (on, or fading out of on)
        let mut y = vec![0.0f32; x.len()];
        let d = self.nr.get_or_insert_with(|| Box::new(Denoise::new()));
        let (mut red, mut voice) = (0f32, 0f32);
        for (o, i) in y.as_chunks_mut::<FRAME>().0.iter_mut().zip(x.as_chunks::<FRAME>().0) {
            let mut out = [0.0f32; FRAME];
            let info = d.process(&mut out, &i.map(|v| v * SCALE), strength(p));
            *o = out.map(|v| v / SCALE);
            red = red.min(info.reduction_db);
            voice = voice.max(info.vad);
        }
        if self.on {
            m = InputNrMeter {
                reduction_db: red,
                voice,
            };
        }
        // Crossfade: from the input (coming on) or to it (going off)
        for (i, (v, &w)) in x.iter_mut().zip(&y).enumerate() {
            let t = if self.fade > i {
                (self.fade - i) as f32 / FADE as f32
            } else {
                0.0
            };
            let (now, before) = if self.on { (w, *v) } else { (*v, w) };
            *v = now * (1.0 - t) + before * t;
        }
        self.fade = self.fade.saturating_sub(x.len());
        m
    }

    /// The input's last `LATENCY` samples kept.
    fn remember(&mut self, x: &[f32]) {
        if x.len() >= LATENCY {
            self.hist.copy_from_slice(&x[x.len() - LATENCY..]);
        } else {
            self.hist.copy_within(x.len().., 0);
            let n = self.hist.len();
            self.hist[n - x.len()..].copy_from_slice(x);
        }
    }
}
