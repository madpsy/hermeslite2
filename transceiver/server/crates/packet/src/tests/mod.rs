//! The port against the original: cases made by the same random generator there and here, compared by a hash of
//! everything that came out (tests/data).

mod codec;
pub mod special;
mod trig;
mod tx;
mod words;

/// The generator the vectors were made with (SplitMix64), and the hash (FNV-1a).
pub struct Gen {
    seed: u64,
    hash: u64,
}

impl Gen {
    pub fn new(seed: u64) -> Gen {
        Gen { seed, hash: 0xcbf2_9ce4_8422_2325 }
    }

    pub fn next(&mut self) -> u64 {
        self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = self.seed;
        let z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ z >> 31
    }

    pub fn below(&mut self, n: usize) -> usize {
        // (a 32-bit result there, and n is always small)
        (self.next() % n as u64) as usize
    }

    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.below(256) as u8).collect()
    }

    pub fn number(&mut self, v: u32) {
        self.raw(&v.to_le_bytes());
    }

    fn raw(&mut self, b: &[u8]) {
        for &b in b {
            self.hash = (self.hash ^ b as u64).wrapping_mul(0x100_0000_01B3);
        }
    }

    pub fn data(&mut self, b: &[u8]) {
        self.number(b.len() as u32);
        self.raw(b);
    }

    /// Changes `errors` bytes, each another.
    pub fn damage(&mut self, p: &mut [u8], mut errors: usize) {
        let mut used = vec![false; p.len()];
        while errors > 0 && !p.is_empty() {
            let i = self.below(p.len());
            if !std::mem::replace(&mut used[i], true) {
                p[i] ^= 1 + self.below(255) as u8;
                errors -= 1;
            }
        }
    }

    pub fn info(&mut self, n: usize) -> Vec<u8> {
        let k = self.below(6);
        let mut one = || match k {
            0 => 0xff,
            1 => 0,
            2 => 32 + self.below(95) as u8,
            3 => 0x7e,
            _ => self.below(256) as u8,
        };
        (0..n).map(|_| one()).collect()
    }

    /// A frame, no FCS: ordinary ones, and ones an encoder must be careful with.
    pub fn frame(&mut self, len: usize) -> Vec<u8> {
        let odd = self.below(4) == 0;
        let n = if self.below(5) != 0 { 2 } else { 2 + self.below(9) };
        let c = if self.below(4) != 0 { 1 + self.below(2) } else { self.below(4) };
        let mut f = Vec::new();
        for a in 0..n {
            let k = 1 + self.below(6);
            for i in 0..6 {
                let mut ch = if i < k { CALL[self.below(36)] } else { b' ' };
                if odd && self.below(24) == 0 {
                    ch = self.below(128) as u8;
                }
                f.push(ch << 1);
            }
            let mut ssid = 0x60 | (self.below(16) << 1) as u8;
            if odd && self.below(8) == 0 {
                ssid ^= 0x20 << self.below(2);
            }
            if a == 0 && c & 1 != 0 || a == 1 && c & 2 != 0 {
                ssid |= 0x80;
            }
            f.push(ssid | (a == n - 1) as u8);
        }
        const CONTROLS: [u8; 16] = [0, 1, 5, 9, 13, 0x2f, 0x43, 0x0f, 0x63, 0x87, 3, 0xaf, 0xe3, 0x6f, 3, 0];
        let mut t = if self.below(8) != 0 { CONTROLS[self.below(16)] } else { self.below(256) as u8 };
        if t & 1 == 0 {
            t = self.below(256) as u8 & 0xfe;
        } else if t & 2 == 0 {
            t |= (self.below(16) << 4) as u8;
        } else if self.below(2) != 0 {
            t ^= 0x10;
        }
        f.push(t);
        const PIDS: [u8; 15] = [0xf0, 0xf0, 0xf0, 0xcf, 0xcc, 0xcd, 0xce, 1, 6, 7, 8, 0x20, 0x10, 0xff, 0];
        if t & 1 == 0 || t & 0xef == 3 {
            f.push(if self.below(16) != 0 { PIDS[self.below(15)] } else { self.below(256) as u8 });
        }
        if len > f.len() {
            f.extend(self.info(len - f.len()));
        }
        f
    }
}

pub const CALL: &[u8; 36] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// The hashes of one kind: its two numbers, and the hash.
pub fn hashes(file: &'static str, kind: &'static str) -> impl Iterator<Item = (usize, usize, u64)> {
    file.lines().filter_map(move |l| {
        let mut w = l.split(' ');
        (w.next()? == kind).then_some(())?;
        Some((w.next()?.parse().ok()?, w.next()?.parse().ok()?, u64::from_str_radix(w.next()?, 16).ok()?))
    })
}

pub fn unhex(s: &str) -> Vec<u8> {
    s.as_bytes().chunks(2).map(|h| u8::from_str_radix(str::from_utf8(h).unwrap(), 16).unwrap()).collect()
}
