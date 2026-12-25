//! The demodulators: one, or several at offsets to either side of the middle, each with one pre-emphasis or all; and
//! what they share (runModems, Demodulator).

use super::dcd::Dcd;
use super::filter::{band_pass, fir, low_pass};
use super::found::{self, Found, Kind, Marks};
use super::fsk::Fsk;
use super::math::{PI_ISH, sin_cos};
use super::modes::{Keying, Mode};
use super::mpsk::Mpsk;
use super::psk::Psk;
use super::{BLOCK, Emphasis, Framing, Heard, Point, Settings};

/// The band-pass's taps, the low-pass's, and the smoothing's between the samples put in.
const BPF: usize = 256;
pub const LPF: usize = 128;
pub const SMOOTH: usize = 16;
/// Samples put in for each, at most.
const TIMES: usize = 8;
/// A frame is this long at least, with its FCS (analiz_frame).
const SHORTEST: usize = 15;
const RATE: f32 = 12000.0;

/// A filter's past, ahead of the block being worked on.
#[derive(Clone)]
pub struct Line<const TAPS: usize>([f32; TAPS]);

impl<const TAPS: usize> Line<TAPS> {
    fn new() -> Self {
        Line([0.0; TAPS])
    }

    /// `buf`, whose first `TAPS` are for the past and the rest new, filtered.
    fn run(&mut self, taps: &[f32], buf: &mut [f32], out: &mut [f32]) {
        let n = buf.len() - TAPS;
        buf[..TAPS].copy_from_slice(&self.0);
        fir(taps, buf, &mut out[..n]);
        self.0.copy_from_slice(&buf[n..]);
    }
}

pub enum Detector {
    Fsk {
        line: [Line<LPF>; 2],
        /// The arms' last two outputs, and the fast AGC.
        i: [f32; 2],
        q: [f32; 2],
        agc: f32,
        smooth: Line<SMOOTH>,
        read: Fsk,
    },
    Psk {
        line: [Line<LPF>; 2],
        smooth: [Line<SMOOTH>; 2],
        read: Psk,
    },
}

/// One demodulator, but for what it shares.
pub struct Demod {
    pub(super) emphasis: usize,
    /// The last sample into each of the pre-emphasis's differences.
    before: [f32; 2],
    pub(super) detector: Detector,
    framing: Framing,
}

/// A demodulator's place in the band, and what all its pre-emphases share.
pub struct Offset {
    hz: f32,
    taps: Vec<f32>,
    line: Line<BPF>,
    osc: f32,
    pub(super) demods: Vec<Demod>,
}

/// Room to work in, the same for every demodulator.
pub struct Work {
    src: Vec<f32>,
    pub(super) band: [f32; BLOCK],
    sin: [f32; BLOCK],
    cos: [f32; BLOCK],
    i: [f32; LPF + BLOCK],
    q: [f32; LPF + BLOCK],
    pub(super) fi: [f32; BLOCK],
    pub(super) fq: [f32; BLOCK],
    /// The discriminator's output.
    pub(super) turn: [f32; BLOCK],
    many: Vec<f32>,
    pub(super) si: Vec<f32>,
    sq: Vec<f32>,
}

pub struct Bank {
    pub(super) mode: Mode,
    low: Vec<f32>,
    smooth: Vec<f32>,
    pub(super) offsets: Vec<Offset>,
    mpsk: Vec<Mpsk>,
    pub(super) dcd: Dcd,
    pub busy: bool,
    marks: Vec<Vec<Marks>>,
    pub(super) found: Found,
    pub points: Vec<Point>,
    pub(super) w: Box<Work>,
    /// Each pre-emphasis on what the one before it left, as the original has it (to compare with it).
    #[cfg(test)]
    pub chained: bool,
}

impl Bank {
    pub fn new(s: &Settings, mode: Mode) -> Bank {
        let pairs = s.pairs.min(8) as usize;
        let reach = pairs as i32 * s.pair_hz as i32;
        let hz = mode.hz(s.hz, reach);
        // The original runs all pre-emphases one after the other: the 6 dB, the 12, the flat.
        let emphases: &[usize] = match s.emphasis {
            Emphasis::None => &[0],
            Emphasis::Db6 => &[1],
            Emphasis::Db12 => &[2],
            Emphasis::All => &[1, 2, 0],
        };
        let mpsk = mode.keying == Keying::Mpsk;
        let offsets: Vec<Offset> = (0..=2 * pairs as i32)
            .map(|k| {
                let hz = hz + (k * s.pair_hz as i32 - reach) as f32;
                let edge = |f: f32| f.clamp(1.0, RATE / 2.0);
                Offset {
                    hz,
                    taps: band_pass(edge(hz - mode.band / 2.0), edge(hz + mode.band / 2.0), BPF, RATE),
                    line: Line::new(),
                    osc: 0.0,
                    demods: if mpsk { &[][..] } else { emphases }
                        .iter()
                        .map(|&emphasis| Demod {
                            emphasis,
                            before: [0.0; 2],
                            detector: match mode.keying {
                                Keying::Fsk => Detector::Fsk {
                                    line: [Line::new(), Line::new()],
                                    i: [0.0; 2],
                                    q: [0.0; 2],
                                    agc: 0.0,
                                    smooth: Line::new(),
                                    read: Fsk::new(),
                                },
                                _ => Detector::Psk {
                                    line: [Line::new(), Line::new()],
                                    smooth: [Line::new(), Line::new()],
                                    read: Psk::new(&mode),
                                },
                            },
                            framing: Framing::new(s, mode.keying),
                        })
                        .collect(),
                }
            })
            .collect();
        let all = if mpsk { 1 } else { emphases.len() };
        Bank {
            mode,
            low: low_pass(mode.low, LPF, RATE),
            smooth: low_pass(mode.smooth, SMOOTH, RATE),
            mpsk: if mpsk { offsets.iter().map(|o| Mpsk::new(o.hz, &mode)).collect() } else { Vec::new() },
            marks: vec![vec![Marks::default(); offsets.len()]; all],
            offsets,
            dcd: Dcd::new(s.dcd_threshold),
            busy: false,
            found: Found::default(),
            points: Vec::with_capacity(BLOCK),
            w: Box::new(Work {
                src: vec![0.0; BPF + BLOCK],
                band: [0.0; BLOCK],
                sin: [0.0; BLOCK],
                cos: [0.0; BLOCK],
                i: [0.0; LPF + BLOCK],
                q: [0.0; LPF + BLOCK],
                fi: [0.0; BLOCK],
                fq: [0.0; BLOCK],
                turn: [0.0; BLOCK],
                many: vec![0.0; SMOOTH + TIMES * BLOCK],
                si: vec![0.0; TIMES * BLOCK],
                sq: vec![0.0; TIMES * BLOCK],
            }),
            #[cfg(test)]
            chained: false,
        }
    }

    /// A block of the original's 16-bit samples. `at`: the receiver's samples up to its end.
    pub fn block(&mut self, x: &[f32; BLOCK], at: u64, heard: &mut Vec<Heard>) {
        let Bank { mode, low, smooth, offsets, mpsk, dcd, marks, found, points, w, .. } = self;
        #[cfg(test)]
        let chained = self.chained;
        let n = offsets.len();
        points.clear();
        dcd.block();
        found.by = 1;
        for (r, o) in offsets.iter_mut().enumerate() {
            w.src[BPF..].copy_from_slice(x);
            o.line.run(&o.taps, &mut w.src, &mut w.band);
            if let Some(m) = mpsk.get_mut(r) {
                let dcd = (r + 1 == n).then_some(&mut *dcd);
                let points = (r == n / 2).then_some(&mut *points);
                m.block(&w.band, dcd, &mut marks[0][r], found, points);
                found.by <<= 1;
                continue;
            }
            // (the same for all pre-emphases)
            let turn = 2.0 * PI_ISH;
            let step = o.hz * turn / RATE;
            for (s, c) in w.sin.iter_mut().zip(&mut w.cos) {
                o.osc += step;
                if o.osc > turn {
                    o.osc -= turn;
                }
                (*s, *c) = sin_cos(o.osc);
            }
            let all = o.demods.len();
            for (e, d) in o.demods.iter_mut().enumerate() {
                let last = e + 1 == all;
                let dcd = (last && r + 1 == n).then_some(&mut *dcd);
                let points = (last && r == n / 2).then_some(&mut *points);
                // (told apart by pre-emphasis in the report: flat, 6 dB, 12 dB)
                let marks = &mut marks[if all > 1 { d.emphasis } else { 0 }][r];
                d.block(
                    mode,
                    low,
                    smooth,
                    w,
                    dcd,
                    marks,
                    found,
                    points,
                    #[cfg(test)]
                    chained,
                );
                found.by <<= 1;
            }
        }
        self.end(at, heard);
    }

    /// ProcessRXFrames.
    pub(super) fn end(&mut self, at: u64, heard: &mut Vec<Heard>) {
        if !self.found.frames.is_empty() {
            let n = self.offsets.len();
            // where those that got it are, on average
            let got = |r: &usize| self.marks.iter().any(|m| m[*r].best > 0);
            let (sum, count) = (0..n).filter(got).fold((0.0, 0), |(s, c), r| (s + self.offsets[r].hz, c + 1));
            let hz = (n > 1 && count > 0).then(|| sum / count as f32);
            for f in &self.found.frames {
                let again = self.found.again(f);
                #[cfg(test)]
                let again = again && !self.chained;
                if again {
                    continue;
                }
                let mut data = f.data.clone();
                // (IL2P sends no FCS)
                if !matches!(f.kind, Kind::Il2p { .. }) {
                    data.truncate(data.len() - 2);
                }
                // (less than two calls: noise)
                if data.len() + 2 < SHORTEST {
                    continue;
                }
                let how = found::report(&self.marks, f.kind(), hz);
                heard.push(Heard { data, how, at });
            }
            self.marks.iter_mut().flatten().for_each(|m| *m = Marks::default());
            // (one demodulator has the frame: the others' FX.25 needn't go on)
            for f in self.offsets.iter_mut().flat_map(|o| &mut o.demods).filter_map(|d| d.framing.fx25.as_mut()) {
                f.cancel();
            }
        }
        self.found.next();
        let loading = self.mpsk.first().is_some_and(|m| m.loading());
        self.busy = self.dcd.busy() || loading;
    }
}

impl Demod {
    #[allow(clippy::too_many_arguments)]
    fn block(
        &mut self,
        mode: &Mode,
        low: &[f32],
        smooth: &[f32],
        w: &mut Work,
        dcd: Option<&mut Dcd>,
        marks: &mut Marks,
        found: &mut Found,
        points: Option<&mut Vec<Point>>,
        #[cfg(test)] chained: bool,
    ) {
        // The original: with all pre-emphases, each worked on what the one before had left.
        let mut x = w.band;
        for b in &mut self.before[..self.emphasis] {
            for x in &mut x {
                (*x, *b) = (*b - *x, *x);
            }
        }
        #[cfg(test)]
        if chained {
            w.band = x;
        }
        for k in 0..BLOCK {
            w.i[LPF + k] = x[k] * w.sin[k];
            w.q[LPF + k] = x[k] * w.cos[k];
        }
        let times = mode.times;
        let end = times * BLOCK;
        match &mut self.detector {
            Detector::Fsk { line, i, q, agc, smooth: past, read } => {
                for (i, q) in w.i[LPF..].iter_mut().zip(&mut w.q[LPF..]) {
                    let mag = (*i * *i + *q * *q).sqrt();
                    *agc = 0.5 * *agc + 0.5 * mag;
                    if *agc > 1.0 {
                        *i /= *agc;
                        *q /= *agc;
                    }
                }
                line[0].run(low, &mut w.i, &mut w.fi);
                line[1].run(low, &mut w.q, &mut w.fq);
                // the discriminator
                let out = &mut w.turn;
                for ((o, &a), &b) in out.iter_mut().zip(&w.fi).zip(&w.fq) {
                    *o = (a - i[1]) * q[0] - (b - q[1]) * i[0];
                    *i = [a, i[0]];
                    *q = [b, q[0]];
                }
                let x = if times > 1 {
                    between(out, times, &mut w.many[..SMOOTH + end]);
                    past.run(smooth, &mut w.many[..SMOOTH + end], &mut w.si);
                    &w.si[..end]
                } else {
                    &out[..]
                };
                read.block(x, &mut self.framing, dcd, marks, found);
            }
            Detector::Psk { line, smooth: past, read } => {
                line[0].run(low, &mut w.i, &mut w.fi);
                line[1].run(low, &mut w.q, &mut w.fq);
                let (i, q) = if times > 1 {
                    between(&w.fi, times, &mut w.many[..SMOOTH + end]);
                    past[0].run(smooth, &mut w.many[..SMOOTH + end], &mut w.si);
                    between(&w.fq, times, &mut w.many[..SMOOTH + end]);
                    past[1].run(smooth, &mut w.many[..SMOOTH + end], &mut w.sq);
                    (&w.si[..end], &w.sq[..end])
                } else {
                    (&w.fi[..], &w.fq[..])
                };
                read.block(i, q, &mut self.framing, dcd, marks, found, points);
            }
        }
    }
}

/// Each sample `times` over, behind the smoothing filter's past.
fn between(x: &[f32; BLOCK], times: usize, out: &mut [f32]) {
    for (o, x) in out[SMOOTH..].chunks_exact_mut(times).zip(x) {
        o.fill(*x);
    }
}
