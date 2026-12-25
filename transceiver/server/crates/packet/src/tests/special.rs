//! What the tests of ARDOP packet and G3RUH share: audio made the same way each time, in whole numbers.

use super::{CALL, Gen};
use crate::{Modem, rx, tx};

/// Hashes of what the original did (its x86-64 build).
pub const SPECIAL: &str = include_str!("../../tests/data/special.txt");

impl Gen {
    pub fn digest(&self) -> u64 {
        self.hash
    }

    /// The hash alone of 16-bit samples, a shorter one: the original's harness prints it.
    pub fn shorts(&mut self, x: impl Iterator<Item = i16>) {
        self.number(x.flat_map(i16::to_le_bytes).fold(0x811c_9dc5, |h, b| (h ^ b as u32).wrapping_mul(16_777_619)));
    }

    /// An ordinary frame of `len` bytes. (One that isn't UI over 400: the original dies printing a long one's text.)
    pub fn plain(&mut self, len: usize) -> Vec<u8> {
        let mut f = Vec::new();
        for last in [0, 1] {
            f.extend((0..6).map(|_| CALL[self.below(36)] << 1));
            f.push(0x60 | (self.below(16) << 1) as u8 | if last == 0 { 0x80 } else { 1 });
        }
        f.push(if len > 400 { 1 } else { 3 });
        f.push(0xf0);
        f.truncate(len);
        let more = self.bytes(len - f.len());
        f.extend(more);
        f
    }

    /// Something like noise of a normal distribution, of `rms`.
    pub fn noise(&mut self, rms: i32) -> i32 {
        let sum: i32 = (0..12).map(|_| self.below(2001) as i32 - 1000).sum();
        sum * rms / 2000
    }
}

pub fn send(s: &tx::Settings, frames: &[Vec<u8>]) -> Vec<i16> {
    let mut t = tx::Transmitter::new(*s);
    frames.iter().for_each(|f| t.push(f).unwrap());
    drain(&mut t)
}

/// One transmission to its end.
pub fn drain(t: &mut tx::Transmitter) -> Vec<i16> {
    let (mut x, mut b) = (Vec::new(), [0f32; 777]);
    loop {
        let n = t.fill(&mut b);
        x.extend(b[..n].iter().map(|x| (x * 32768.0) as i16));
        if n < b.len() {
            return x;
        }
    }
}

/// Frames one by one with silence between and behind them, a quarter as loud, in noise.
pub fn on_air(s: &tx::Settings, frames: &[Vec<u8>], noise: i32, g: &mut Gen) -> Vec<i16> {
    let mut x = vec![0; 3000];
    for f in frames {
        x.extend(send(s, std::slice::from_ref(f)));
        let gap = 6000 + g.below(6000);
        x.resize(x.len() + gap * if s.modem == Modem::Ardop { 1 } else { 4 }, 0);
    }
    x.iter().map(|&x| (x as i32 / 4 + g.noise(noise)) as i16).collect()
}

pub fn receive(s: &rx::Settings, x: &[i16]) -> Vec<rx::Heard> {
    let mut r = rx::Receiver::new(*s);
    x.chunks(1000).for_each(|x| r.feed(&x.iter().map(|&x| x as f32 / 32768.0).collect::<Vec<_>>()));
    r.take()
}

/// The frames alone.
pub fn frames(heard: Vec<rx::Heard>) -> Vec<Vec<u8>> {
    heard.into_iter().map(|h| h.data).collect()
}

/// What is left without the silence at the end.
pub fn trimmed(x: &[i16]) -> &[i16] {
    &x[..x.iter().rposition(|&x| x != 0).map_or(0, |i| i + 1)]
}

/// A receiver after each block of audio, and the frames it got: two hashes to compare with the original's.
pub fn follow<R: rx::Own>(mut r: R, block: usize, x: &[i16], stage: impl Fn(&R, &mut Gen)) -> (Vec<Vec<u8>>, u64, u64) {
    let (mut heard, mut stages, mut out, mut got) = (Gen::new(0), Gen::new(0), Vec::new(), Vec::new());
    for (i, x) in x.chunks_exact(block).enumerate() {
        r.block(x, &mut out);
        for (f, _) in out.drain(..) {
            heard.number(((i + 1) * block) as u32);
            heard.data(&f);
            got.push(f);
        }
        stage(&r, &mut stages);
    }
    (got, heard.digest(), stages.digest())
}

/// Noise at every level, silence, the loudest there is, and what isn't a number, in all of which nothing may panic or
/// be heard.
pub fn rubbish(s: &rx::Settings) {
    let mut g = Gen::new(77);
    let mut r = rx::Receiver::new(*s);
    for round in 0..60 {
        let x: Vec<f32> = (0..4000)
            .map(|i| match round % 10 {
                0 => 0.0,
                1 => g.noise(20_000) as f32 / 32768.0,
                2 => g.noise(3) as f32 / 32768.0,
                3 => f32::NAN,
                4 => [f32::INFINITY, f32::NEG_INFINITY][i / 7 % 2],
                5 => [1.0, -1.0][i / 4 % 2],
                6 => f32::from_bits(g.next() as u32),
                7 => 1.0,
                8 => [1e30, -1e30][i / 40 % 2],
                _ => g.noise(1000) as f32 / 32768.0,
            })
            .collect();
        r.feed(&x);
        r.feed(&[]);
        r.busy();
    }
    assert_eq!(r.take(), []);
}

/// A frame pushed too late for a transmission is the next one's.
pub fn late(s: &tx::Settings) {
    let mut g = Gen::new(8);
    let f = [g.plain(20), g.plain(30), g.plain(40)];
    let mut t = tx::Transmitter::new(*s);
    assert!(t.open());
    t.push(&f[0]).unwrap();
    let mut x = Vec::new();
    while t.sent() == 0 {
        x.resize(x.len() + 1, 0f32);
        let i = x.len() - 1;
        assert_eq!(t.fill(&mut x[i..]), 1);
    }
    // still in time
    assert!(t.open());
    t.push(&f[1]).unwrap();
    let mut over = false;
    while t.open() && !over {
        x.resize(x.len() + 1, 0f32);
        let i = x.len() - 1;
        over = t.fill(&mut x[i..]) == 0;
    }
    assert_eq!(t.sent(), 2);
    t.push(&f[2]).unwrap();
    let mut x: Vec<i16> = x.iter().map(|x| (x * 32768.0) as i16).collect();
    if !over {
        x.extend(drain(&mut t));
        assert_eq!(t.sent(), 2);
    }
    let second = drain(&mut t);
    assert_eq!(t.sent(), 3);
    assert!(drain(&mut t).is_empty() && drain(&mut t).is_empty());
    let settings = rx::Settings { il2p: s.il2p, il2p_crc: s.il2p_crc, ..rx::Settings::new(s.modem) };
    x.resize(x.len() + 10_000, 0);
    assert_eq!(frames(receive(&settings, &x)), f[..2]);
    assert_eq!(frames(receive(&settings, &[&second[..], &[0; 10_000]].concat())), f[2..]);
    // and the second begins as any
    assert!(trimmed(&second).len().abs_diff(trimmed(&send(s, &f[2..])).len()) < 5);
}
