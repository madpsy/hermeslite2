//! BPSK, QPSK and 8PSK: from the two arms of the mixer to frames (decode_stream_BPSK, _QPSK and _8PSK, which are one but
//! for how a phase is read and for what they do in `f32` and what in `f64`).

use super::Point;
use super::bits::{Hdlc, SHORTEST};
use super::dcd::{Dcd, Sums};
use super::found::{FEC, Found, Kind, Marks, PLAIN};
use super::math::{self, PI_ISH as PI};
use super::modes::{Keying, Mode};
use super::timing::Clock;
use super::{Framing, bits::How};
use crate::ax25;

const PI5: f32 = 0.5 * PI;
const PI25: f32 = 0.25 * PI;
const PI75: f32 = 0.75 * PI;
const PI125: f32 = 0.125 * PI;
const PI375: f32 = 0.375 * PI;
const PI625: f32 = 0.625 * PI;
const PI875: f32 = 0.875 * PI;

pub struct Psk {
    keying: Keying,
    dibits: [u8; 4],
    clock: Clock,
    /// The level, averaged: quick up, slow down.
    agc: f32,
    /// The middle of this bit, and of the last.
    i: f32,
    q: f32,
    i1: f32,
    q1: f32,
    /// The steady turn from one symbol to the next (being off tune), taken off.
    turn: f32,
    was: bool,
    hdlc: Hdlc,
}

impl Psk {
    pub fn new(m: &Mode) -> Psk {
        // (12000 · 6 / 1600 is 45 samples; the original divides 1600 by 6 in integers, and its clock makes up for it)
        let rate = if m.baud == 1600 { 266.0f32 } else { 300.0 };
        Psk {
            keying: m.keying,
            dibits: m.dibits,
            clock: Clock::new(rate / 12000.0, 1.0, (12000.0 / rate).round() as usize + 1, false),
            agc: 0.0,
            i: 0.0,
            q: 0.0,
            i1: 0.0,
            q1: 0.0,
            turn: 0.0,
            was: false,
            hdlc: Hdlc::default(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn block(
        &mut self,
        i: &[f32],
        q: &[f32],
        f: &mut Framing,
        mut dcd: Option<&mut Dcd>,
        marks: &mut Marks,
        found: &mut Found,
        mut points: Option<&mut Vec<Point>>,
    ) {
        // The original leaves the last sample of each block out of BPSK; the clock makes up for that too.
        let n = if self.keying == Keying::Bpsk { i.len() - 1 } else { i.len() };
        for (&i, &q) in i[..n].iter().zip(&q[..n]) {
            let mut amp = (i * i + q * q).sqrt();
            const FAST: f32 = 0.01;
            const SLOW: f32 = FAST / 4.0;
            let k = if amp > self.agc { FAST } else { SLOW };
            self.agc = self.agc * (1.0 - k) + amp * k;
            let over = if self.agc > 1.0 { self.agc } else { 1.0 };
            amp /= over;
            if self.clock.sample(0.05 * amp as f64) {
                (self.i, self.q) = (i / over, q / over);
            }
            let Some(middle) = self.clock.ends() else { continue };
            if let Some(d) = &mut dcd {
                d.middle(
                    middle,
                    match self.keying {
                        Keying::Bpsk => Sums::F32,
                        Keying::Psk8 => Sums::F64Whole,
                        _ => Sums::F64,
                    },
                );
            }

            // the turn since the last symbol
            let re = self.i * self.i1 + self.q * self.q1;
            let im = self.q * self.i1 - self.i * self.q1;
            (self.i1, self.q1) = (self.i, self.q);
            let mut angle = math::atan2(im, re);
            let (bits, n) = match self.keying {
                Keying::Bpsk => self.half(&mut angle),
                Keying::Qpsk => self.quarter(&mut angle),
                Keying::Pi4Qpsk => self.quarter_and_eighth(&mut angle),
                _ => self.eighth(&mut angle),
            };
            if let Some(p) = &mut points {
                p.push(Point { phase: angle, mag: (self.i * self.i + self.q * self.q).sqrt() });
            }

            for k in (0..n).rev() {
                let raw = bits >> k & 1 != 0;
                if let Some(i) = &mut f.il2p {
                    i.bit(raw, Some(angle), marks, found);
                    if f.only_il2p {
                        continue;
                    }
                }
                // (BPSK's are the turns themselves)
                let bit = self.keying == Keying::Bpsk && raw || self.keying != Keying::Bpsk && raw == self.was;
                self.was = raw;
                if let Some(d) = &mut dcd {
                    d.bit(bit);
                }
                if let Some(d) = f.fx25.as_mut().and_then(|d| d.push_bit(bit)) {
                    marks.got(FEC);
                    found.add(&d, Kind::Fx25);
                }
                self.hdlc.push(bit, |d, over| {
                    if d.len() >= SHORTEST && (over == 6 || self.keying != Keying::Psk8) && ax25::fcs_ok(d) {
                        marks.got(PLAIN);
                        found.add(d, Kind::Ax25(How::Plain));
                    }
                });
            }
        }
    }

    fn half(&mut self, angle: &mut f32) -> (u8, u32) {
        let a = *angle;
        self.turn = if a.abs() < PI5 {
            self.turn * 0.95 - a * 0.05
        } else if a > 0.0 {
            self.turn * 0.95 + (PI - a) * 0.05
        } else {
            self.turn * 0.95 - (PI + a) * 0.05
        };
        *angle = a + self.turn;
        ((angle.abs() < PI5) as u8, 1)
    }

    fn quarter(&mut self, angle: &mut f32) -> (u8, u32) {
        let a = *angle;
        let off = if a.abs() > PI75 {
            if a > 0.0 { -PI + a } else { PI + a }
        } else if a >= PI25 {
            a - PI5
        } else if a <= -PI25 {
            a + PI5
        } else {
            a
        };
        self.turn = (self.turn as f64 * 0.95 - off as f64 * 0.05) as f32;
        let a = a + self.turn;
        *angle = a;
        let at = if a.abs() < PI25 {
            0
        } else if a.abs() > PI75 {
            2
        } else if a > 0.0 {
            1
        } else {
            3
        };
        (self.dibits[at], 2)
    }

    fn quarter_and_eighth(&mut self, angle: &mut f32) -> (u8, u32) {
        let a = *angle;
        let off = if a > PI5 {
            a - PI75
        } else if a >= 0.0 {
            a - PI25
        } else if a < -PI5 {
            a + PI75
        } else {
            a + PI25
        };
        self.turn = self.turn * 0.95 - off * 0.05;
        let a = a + self.turn;
        *angle = a;
        let at = if a > PI5 {
            1
        } else if a >= 0.0 {
            0
        } else if a < -PI5 {
            2
        } else {
            3
        };
        (self.dibits[at], 2)
    }

    fn eighth(&mut self, angle: &mut f32) -> (u8, u32) {
        let a = *angle;
        let mut off = 0.0;
        if a.abs() < PI125 {
            off = a;
        }
        if (PI125..=PI375).contains(&a) {
            off = a - PI25;
        }
        if (PI375..PI625).contains(&a) {
            off = a - PI5;
        }
        if (PI625..=PI875).contains(&a) {
            off = a - PI75;
        }
        if a <= -PI125 && a > -PI375 {
            off = a + PI25;
        }
        if a <= -PI375 && a > -PI625 {
            off = a + PI5;
        }
        if (-PI875..=-PI625).contains(&a) {
            off = a + PI75;
        }
        if a.abs() > PI875 {
            off = if a > 0.0 { a - PI } else { a + PI };
        }
        self.turn = (self.turn as f64 * 0.95 - off as f64 * 0.05) as f32;
        let a = a + self.turn;
        *angle = a;
        let bits = if a.abs() > PI875 {
            7
        } else if a >= PI625 {
            3
        } else if a >= PI375 {
            2
        } else if a >= PI125 {
            0
        } else if a > -PI125 {
            1
        } else if a > -PI375 {
            5
        } else if a > -PI625 {
            4
        } else {
            6
        };
        (bits, 3)
    }

    #[cfg(test)]
    pub fn trace(&self, out: &mut dyn FnMut(u32)) {
        self.clock.trace(out);
        let [stream, load, len] = self.hdlc.state();
        [stream, load].into_iter().for_each(&mut *out);
        [self.agc, self.i, self.q, self.i1, self.q1, self.turn].into_iter().for_each(|x| out(x.to_bits()));
        out(len);
    }
}
