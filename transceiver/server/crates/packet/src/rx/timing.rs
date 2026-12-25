//! Finding each bit's middle: where in it the signal is strongest, over the last twenty or so.

/// A bit's samples, at most (40 to 45, and what the clock is off).
const ROOM: usize = 256;

/// The clock's pull: what it's moved by at most, of a bit (1 / round(32 · 12000 / 11025)).
const PULL: f32 = 1.0 / 35.0;

pub struct Clock {
    /// The strength at each sample of a bit, averaged.
    strength: [f32; ROOM],
    at: u8,
    /// How far through the bit it is, and how much a sample adds.
    phase: f32,
    step: f32,
    /// A bit ends when `phase` is this.
    full: f32,
    /// Samples a bit has at most.
    most: usize,
    /// Those it hadn't fade in `f32` (the original's FSK demodulator) or in `f64` (the others).
    fade32: bool,
    best: f32,
    best_at: u8,
}

/// The original's `pila`: up and down again, 0 to 1 to 0.
fn saw(x: f32) -> f64 {
    let r = (x as f64).fract();
    if r.is_nan() {
        return 0.0;
    }
    2.0 * if r > 0.5 { 1.0 - r } else { r }
}

impl Clock {
    pub fn new(step: f32, full: f32, most: usize, fade32: bool) -> Clock {
        Clock { strength: [0.0; ROOM], at: 0, phase: 0.0, step, full, most, fade32, best: 0.0, best_at: 0 }
    }

    /// This sample's strength (its own part of the average, already ×0.05). Whether it's the strongest of its bit yet.
    #[inline(always)]
    pub fn sample(&mut self, strength: f64) -> bool {
        let s = &mut self.strength[self.at as usize];
        *s = (0.95 * *s as f64 + strength) as f32;
        let best = *s > self.best;
        if best {
            self.best = *s;
            self.best_at = self.at;
        }
        self.at = self.at.wrapping_add(1);
        self.phase += self.step;
        best
    }

    /// Whether the bit ends here; then where its middle was. The next starts, sooner or later as that was off.
    #[inline(always)]
    pub fn ends(&mut self) -> Option<u8> {
        if self.phase < self.full {
            return None;
        }
        Some(self.end())
    }

    fn end(&mut self) -> u8 {
        // (what this bit had no samples for)
        for k in self.at as usize..=self.most {
            let s = &mut self.strength[k];
            *s = if self.fade32 { 0.95 * *s } else { (0.95 * *s as f64) as f32 };
        }
        let place = self.best_at as f32 / (self.at as i32 - 1) as f32;
        let pull = PULL * (saw(place) - 1.0) as f32;
        self.phase = if place > 0.5 { self.phase + pull } else { self.phase - pull };
        self.phase -= 1.0;
        self.best = 0.0;
        self.at = 0;
        self.best_at
    }

    #[cfg(test)]
    pub fn trace(&self, out: &mut dyn FnMut(u32)) {
        self.strength[..64].iter().for_each(|x| out(x.to_bits()));
        [self.at as u32, self.phase.to_bits(), self.best.to_bits(), self.best_at as u32].into_iter().for_each(out);
    }
}
