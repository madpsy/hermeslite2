//! Bits, and frames out of them.

use crate::ax25;

/// A row of bits, packed.
#[derive(Clone, Default, PartialEq)]
pub struct Bits {
    w: Vec<u64>,
    len: usize,
}

impl Bits {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn clear(&mut self) {
        self.w.clear();
        self.len = 0;
    }

    pub fn push(&mut self, b: bool) {
        if self.len.is_multiple_of(64) {
            self.w.push(0);
        }
        self.w[self.len / 64] |= (b as u64) << (self.len % 64);
        self.len += 1;
    }

    pub fn get(&self, i: usize) -> bool {
        self.w[i / 64] >> (i % 64) & 1 != 0
    }

    fn set(&mut self, i: usize, b: bool) {
        self.w[i / 64] = self.w[i / 64] & !(1 << (i % 64)) | (b as u64) << (i % 64);
    }

    /// The first `n`.
    pub fn truncate(&mut self, n: usize) {
        if n < self.len {
            self.len = n;
            self.w.truncate(n.div_ceil(64));
            if !n.is_multiple_of(64) {
                self.w[n / 64] &= (1 << (n % 64)) - 1;
            }
        }
    }

    /// Each bit whether it's as the one before it (`last` before the first): NRZI undone.
    fn nrzi(&self, last: bool) -> Bits {
        let mut was = last as u64;
        let mut out = self.clone();
        for w in &mut out.w {
            let v = *w;
            *w = !(v ^ (v << 1 | was));
            was = v >> 63;
        }
        if !self.len.is_multiple_of(64) {
            *out.w.last_mut().unwrap() &= (1 << (self.len % 64)) - 1;
        }
        out
    }
}

/// HDLC's bits into bytes: a 0 after five 1s is thrown away.
#[derive(Clone, Copy, Default)]
struct Unstuff {
    ones: u8,
    n: u8,
    sym: u8,
}

impl Unstuff {
    fn push(&mut self, bit: bool) -> Option<u8> {
        if self.ones < 5 {
            self.sym = self.sym >> 1 | (bit as u8) << 7;
            self.n += 1;
        }
        if self.ones == 5 || !bit {
            self.ones = 0;
        }
        if bit {
            self.ones += 1;
        }
        (self.n == 8).then(|| {
            self.n = 0;
            std::mem::take(&mut self.sym)
        })
    }
}

/// get_pkt_data.
fn unstuffed(bits: &Bits) -> Vec<u8> {
    let mut u = Unstuff::default();
    (0..bits.len()).filter_map(|i| u.push(bits.get(i))).collect()
}

/// The shortest frame looked at, with its FCS.
pub const SHORTEST: usize = 8;
/// Raw frames longer than this are neither kept nor repaired.
const LONGEST: usize = 2970;
/// Bits at a raw frame's end that must be the same for another to be a repeat of it.
const TAIL: usize = 18;

/// How a frame was got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Plain,
    Memory,
    Single,
}

/// Raw frames kept, whether they checked or not, to repair repeats of one another (memory ARQ).
#[derive(Default)]
pub struct Memory {
    kept: std::collections::VecDeque<Bits>,
}

impl Memory {
    /// make_rx_frame: `raw` as it was received, up to its closing flag, after a bit `last`; `other`: the same with the
    /// doubtful bits the other way. The frame with its FCS.
    pub fn frame(
        &mut self,
        raw: &mut Bits,
        other: &Bits,
        last: bool,
        keep: usize,
        recovery: bool,
    ) -> Option<(Vec<u8>, How)> {
        if raw.len() < 80 {
            return None;
        }
        // (the closing flag)
        raw.truncate(raw.len() - 6);
        let mut bits = raw.nrzi(last);
        let mut data = unstuffed(&bits);
        let len = data.len();
        if len < SHORTEST {
            return None;
        }
        if ax25::fcs_ok(&data) {
            self.keep(raw.len(), bits, keep);
            return Some((data, How::Plain));
        }
        if raw.len() > LONGEST {
            return None;
        }
        if keep > 0 {
            let fcs = [data[len - 2], data[len - 1]];
            // (the original counts this one among those kept, and lets the oldest go first)
            while self.kept.len() >= keep {
                self.kept.pop_front();
            }
            self.vote(&mut bits);
            data = unstuffed(&bits);
            self.keep(raw.len(), bits, keep);
            // The original: checked over the first's length, whatever this one's.
            if data.len() == len && ax25::fcs(&data[..len - 2]).to_le_bytes() == fcs {
                return Some((data, How::Memory));
            }
        }
        if !recovery {
            return None;
        }
        self.single(raw, other, last).map(|d| (d, How::Single))
    }

    fn keep(&mut self, raw: usize, bits: Bits, keep: usize) {
        if raw <= LONGEST && keep > 0 {
            while self.kept.len() >= keep {
                self.kept.pop_front();
            }
            self.kept.push_back(bits);
        }
    }

    /// memory_ARQ: each bit as most of the repeats have it, given two or more besides this one.
    fn vote(&self, bits: &mut Bits) {
        let n = bits.len();
        let tail = |b: &Bits| (n - TAIL..n).fold(0u32, |a, i| a << 1 | b.get(i) as u32);
        let mine = tail(bits);
        let same: Vec<&Bits> = self.kept.iter().filter(|b| b.len() == n && tail(b) == mine).collect();
        if same.len() < 2 {
            return;
        }
        for i in 0..n - TAIL {
            let ones = same.iter().filter(|b| b.get(i)).count() + bits.get(i) as usize;
            let all = same.len() + 1;
            bits.set(i, ones > all - ones);
        }
    }

    /// Each doubtful bit turned over, one at a time, until the frame checks.
    fn single(&self, raw: &Bits, other: &Bits, last: bool) -> Option<Vec<u8>> {
        // The original's room for a frame here.
        const ROOM: usize = 330;
        let mut start = (Unstuff::default(), last);
        let mut head: Vec<u8> = Vec::with_capacity(ROOM);
        let mut data = Vec::with_capacity(ROOM);
        for i in 0..raw.len() {
            if raw.get(i) != other.get(i) {
                let (mut u, mut was) = start;
                data.clear();
                data.extend_from_slice(&head);
                for k in i..raw.len() {
                    let b = raw.get(k) != (k == i);
                    let byte = u.push(b == was);
                    was = b;
                    if let Some(b) = byte
                        && data.len() < ROOM
                    {
                        data.push(b);
                    }
                }
                if data.len() > SHORTEST && ax25::fcs_ok(&data) {
                    return Some(data);
                }
            }
            let b = raw.get(i);
            if let Some(b) = start.0.push(b == start.1)
                && head.len() < ROOM
            {
                head.push(b);
            }
            start.1 = b;
        }
        None
    }
}

/// Bytes out of HDLC bits as they come (the PSK modems).
#[derive(Default)]
pub struct Hdlc {
    stream: u8,
    load: bool,
    ones: u8,
    n: u8,
    byte: u8,
    data: Vec<u8>,
}

const FLAG: u8 = 0x7e;

impl Hdlc {
    /// `end` is given a frame that ends here, with its FCS (not looked at yet), and how many bits were over.
    pub fn push(&mut self, bit: bool, mut end: impl FnMut(&[u8], u8)) {
        self.stream = self.stream >> 1 | (bit as u8) << 7;
        // seven 1s: given up
        if matches!(self.stream, 0xff | 0x7f | 0xfe) {
            if self.load {
                self.load = false;
                self.n = 0;
                self.ones = 0;
                self.data.clear();
            }
            return;
        }
        let flag = self.stream & FLAG == FLAG;
        if flag && self.load {
            self.load = false;
            end(&self.data, self.n);
        }
        if self.load {
            if self.ones == 5 {
                self.ones = 0;
            } else {
                self.ones = if bit { self.ones + 1 } else { 0 };
                self.byte = self.byte >> 1 | (bit as u8) << 7;
                self.n += 1;
            }
            if self.n == 8 {
                if self.data.len() < 4097 {
                    self.data.push(self.byte);
                }
                self.n = 0;
            }
        }
        if flag && !self.load {
            self.load = true;
            self.n = 0;
            self.ones = 0;
            self.data.clear();
        }
    }

    #[cfg(test)]
    pub fn state(&self) -> [u32; 3] {
        [self.stream as u32, self.load as u32, if self.load { self.data.len() as u32 } else { 0 }]
    }
}
