//! Whether the channel is in use: how steady the bits' timing is, or flags heard not long ago. One demodulator's
//! bits decide for all (the last the original runs).

/// Which sums the original does it with: they aren't the same in each of its demodulators.
#[derive(Clone, Copy, PartialEq)]
pub enum Sums {
    F32,
    F64,
    /// (its `abs` is C's for integers)
    F64Whole,
}

#[derive(Default)]
pub struct Dcd {
    threshold: f32,
    /// Where in the bit its middle was found, and how far that wanders, averaged.
    place: f32,
    wander: f32,
    /// Bits this block with a wandering middle less those with a steady one.
    loose: i32,
    header: u32,
    /// Bits until a flag heard is forgotten.
    held: u8,
    flagged: bool,
}

impl Dcd {
    pub fn new(threshold: u16) -> Dcd {
        Dcd { threshold: threshold as f32 * 0.11111, ..Dcd::default() }
    }

    /// Before each block's bits.
    pub fn block(&mut self) {
        if self.held == 0 {
            self.flagged = false;
        }
        self.loose = 0;
    }

    /// A bit's middle, in samples from its start.
    pub fn middle(&mut self, at: u8, sums: Sums) {
        let at = at as f32;
        (self.place, self.wander) = match sums {
            Sums::F32 => {
                let place = self.place * 0.96 + at * 0.04;
                (place, self.wander * 0.96 + (at - place).abs() * 0.04)
            }
            _ => {
                let place = (self.place as f64 * 0.96 + at as f64 * 0.04) as f32;
                let mut off = (at - place).abs();
                if sums == Sums::F64Whole {
                    off = off.trunc();
                }
                (place, (self.wander as f64 * 0.96 + off as f64 * 0.04) as f32)
            }
        };
        // (no wander at all: nothing there)
        let none = match sums {
            Sums::F64Whole => (self.wander as f64) < 0.00001,
            _ => self.wander < 0.00001f32,
        };
        self.loose += if self.wander >= self.threshold || none { 1 } else { -1 };
    }

    /// A bit, NRZI undone.
    pub fn bit(&mut self, bit: bool) {
        self.held = self.held.saturating_sub(1);
        self.header = self.header >> 1 | (bit as u32) << 31;
        if self.header & 0xffff_0000 == 0x7e7e_0000 || matches!(self.header & 0xffff_ff00, 0x7e00_0000 | 0) {
            self.held = 48;
            self.flagged = true;
        }
    }

    /// After a block (chk_dcd1).
    pub fn busy(&self) -> bool {
        self.loose <= 0 || self.flagged
    }

    #[cfg(test)]
    pub fn trace(&self, out: &mut dyn FnMut(u32)) {
        [self.place, self.wander].into_iter().for_each(|x| out(x.to_bits()));
        [self.loose as u32, self.header, self.held as u32, self.flagged as u32].into_iter().for_each(out);
    }
}
