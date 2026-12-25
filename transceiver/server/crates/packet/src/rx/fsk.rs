//! AFSK: from the discriminator's output to frames (decode_stream_FSK).

use super::bits::{Bits, Memory};
use super::dcd::{Dcd, Sums};
use super::found::{FEC, Found, Kind, Marks, PLAIN};
use super::timing::Clock;
use super::{Framing, bits::How};

/// Raw bits kept of a frame, at most.
const ROOM: usize = 36873;

pub struct Fsk {
    clock: Clock,
    /// The signal in the middle of the bit.
    peak: f32,
    /// The two tones' levels, and the signal's, averaged.
    high: f32,
    low: f32,
    average: f32,
    was: bool,
    stream: u8,
    load: bool,
    raw: Bits,
    /// The same, the doubtful ones the other way.
    other: Bits,
    /// The bit ahead of them.
    ahead: bool,
    memory: Memory,
}

impl Fsk {
    pub fn new() -> Fsk {
        Fsk {
            clock: Clock::new(300.0 / 12000.0, 0.99, 40, true),
            peak: 0.0,
            high: 0.0,
            low: 0.0,
            average: 0.0,
            was: false,
            stream: 0,
            load: false,
            raw: Bits::default(),
            other: Bits::default(),
            ahead: false,
            memory: Memory::default(),
        }
    }

    pub fn block(
        &mut self,
        x: &[f32],
        f: &mut Framing,
        mut dcd: Option<&mut Dcd>,
        marks: &mut Marks,
        found: &mut Found,
    ) {
        for &x in x {
            if self.clock.sample(0.05 * x as f64 * x as f64) {
                self.peak = x;
            }
            let Some(middle) = self.clock.ends() else { continue };
            if let Some(d) = &mut dcd {
                d.middle(middle, Sums::F32);
            }

            // the bit: over half the average
            let mut amp = self.peak;
            let mut doubtful = amp > 0.0;
            let level = if amp > 0.0 { &mut self.high } else { &mut self.low };
            *level = *level * 0.9 + amp * 0.1;
            amp -= (self.high + self.low) * 0.5;
            self.average = self.average * 0.5 + amp * 0.5;
            let raw = amp > 0.5 * self.average;
            // (another way of seeing it, for turning over: over three quarters)
            let other = amp as f64 > 0.75 * self.average as f64;
            if raw != other {
                doubtful = other;
            }

            if let Some(i) = &mut f.il2p {
                i.bit(raw, None, marks, found);
                if f.only_il2p {
                    continue;
                }
            }
            let bit = raw == self.was;
            self.was = raw;
            self.stream = self.stream >> 1 | (bit as u8) << 7;
            if let Some(d) = &mut dcd {
                d.bit(bit);
            }
            if let Some(d) = f.fx25.as_mut().and_then(|d| d.push_bit(bit)) {
                marks.got(FEC);
                found.add(&d, Kind::Fx25);
            }

            // seven 1s: given up
            if matches!(self.stream, 0xff | 0x7f | 0xfe) {
                if self.load {
                    self.load = false;
                    self.start(raw);
                }
                continue;
            }
            let flag = self.stream & 0x7e == 0x7e;
            if flag && self.load {
                self.load = false;
                if self.raw.len() > 7 {
                    let got = self.memory.frame(&mut self.raw, &self.other, self.ahead, f.memory, f.recovery);
                    if let Some((d, how)) = got {
                        marks.got(match how {
                            How::Plain => PLAIN,
                            How::Memory => 2,
                            How::Single => 1,
                        });
                        found.add(&d, Kind::Ax25(how));
                    }
                }
            }
            if self.load && self.raw.len() < ROOM {
                self.raw.push(raw);
                self.other.push(doubtful);
            }
            if flag && !self.load {
                self.load = true;
                self.start(raw);
            }
        }
    }

    fn start(&mut self, ahead: bool) {
        self.raw.clear();
        self.other.clear();
        self.ahead = ahead;
    }

    #[cfg(test)]
    pub fn trace(&self, out: &mut dyn FnMut(u32)) {
        self.clock.trace(out);
        [self.stream as u32, self.load as u32].into_iter().for_each(&mut *out);
        [self.peak, self.high, self.low, self.average].into_iter().for_each(|x| out(x.to_bits()));
        [self.was as u32 * 128, if self.load { self.raw.len() as u32 } else { 0 }].into_iter().for_each(out);
    }
}
