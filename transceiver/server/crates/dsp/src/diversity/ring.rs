//! B's samples as they came, kept by their place on B's tick count.

use num_complex::Complex32 as C32;

/// What a block of B's samples did to the stream.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pushed {
    /// It carried on where the last one ended (or was the first).
    Continued,
    /// Samples were missing before it (how many): they are kept as missing, and the ticks still count.
    Gap(u64),
    /// Its tick doesn't follow at all (backwards, off the sample grid, or further ahead than the ring holds): the
    /// counter started again. The ring starts afresh from it; `by` is its tick less the one expected (ticks).
    Jumped { by: f64 },
}

/// B's samples by absolute sample number (sample 0 at `tick0`, one every `tps` ticks), the last `cap` of them kept.
/// Stretches that never came are zeros, listed in `gaps`.
pub struct Ring {
    tps: f64,
    cap: usize,
    tick0: Option<u64>,
    buf: Vec<C32>,
    start: usize,
    /// The absolute sample number of `buf[start]`.
    lo: u64,
    /// Missing stretches [from, to) (absolute sample numbers), oldest first.
    gaps: Vec<(u64, u64)>,
}

impl Ring {
    pub fn new(tps: f64, cap: usize) -> Ring {
        Ring { tps, cap, tick0: None, buf: Vec::new(), start: 0, lo: 0, gaps: Vec::new() }
    }

    pub fn clear(&mut self) {
        self.tick0 = None;
        self.buf.clear();
        self.start = 0;
        self.lo = 0;
        self.gaps.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.tick0.is_none()
    }

    /// The tick of absolute sample 0 (None until the first block).
    pub fn tick0(&self) -> Option<u64> {
        self.tick0
    }

    /// The absolute sample number after the last held.
    pub fn hi(&self) -> u64 {
        self.lo + (self.buf.len() - self.start) as u64
    }

    pub fn push(&mut self, tick: u64, iq: &[C32]) -> Pushed {
        let Some(t0) = self.tick0 else {
            self.tick0 = Some(tick);
            self.append(iq);
            return Pushed::Continued;
        };
        let hi = self.hi();
        let at = (tick as i128 - t0 as i128) as f64 / self.tps;
        let idx = at.round();
        let expected = t0 as f64 + hi as f64 * self.tps;
        let jumped = |s: &mut Ring| {
            let by = tick as f64 - expected;
            s.clear();
            s.tick0 = Some(tick);
            s.append(iq);
            Pushed::Jumped { by }
        };
        // (off the sample grid by more than a tick: not this stream's count any more)
        if ((at - idx) * self.tps).abs() > 1.0 || idx < 0.0 {
            return jumped(self);
        }
        let idx = idx as u64;
        if idx == hi {
            self.append(iq);
            Pushed::Continued
        } else if idx > hi {
            let n = idx - hi;
            if n as usize > self.cap {
                return jumped(self);
            }
            self.buf.extend(std::iter::repeat_n(C32::new(0.0, 0.0), n as usize));
            self.gaps.push((hi, idx));
            self.append(iq);
            Pushed::Gap(n)
        } else {
            // (overlapping what came already: the new part only; further back is a restart)
            let back = hi - idx;
            if back as usize > iq.len() {
                return jumped(self);
            }
            self.append(&iq[back as usize..]);
            Pushed::Continued
        }
    }

    fn append(&mut self, iq: &[C32]) {
        self.buf.extend_from_slice(iq);
        let held = self.buf.len() - self.start;
        if held > self.cap {
            let drop = held - self.cap;
            self.start += drop;
            self.lo += drop as u64;
            self.gaps.retain(|g| g.1 > self.lo);
        }
        // (the dropped part is let go of now and then, not on every block)
        if self.start > self.cap {
            self.buf.drain(..self.start);
            self.start = 0;
        }
    }

    /// `len` samples from absolute sample `from`, if all of them are held and none was missing.
    #[inline]
    pub fn get(&self, from: i64, len: usize) -> Option<&[C32]> {
        if from < self.lo as i64 || from as u64 + len as u64 > self.hi() {
            return None;
        }
        let from = from as u64;
        if self.gaps.iter().any(|&(a, b)| a < from + len as u64 && b > from) {
            return None;
        }
        let i = self.start + (from - self.lo) as usize;
        Some(&self.buf[i..i + len])
    }
}
