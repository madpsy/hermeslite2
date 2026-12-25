//! Reed-Solomon over GF(256) (x⁸+x⁴+x³+x²+1), blocks of 255: FX.25's (16, 32 or 64 check bytes) and MPSK's (8), whose
//! generators start at α¹, and IL2P's (2 to 16), which start at α⁰. The decoder is step for step the one all of them
//! come from (Karn's), so it corrects, and gives up on, the same blocks as the original.

/// A block's length, data and check bytes.
pub const N: usize = 255;

/// The logarithm of zero.
const A0: u8 = 255;

/// Powers of α (`EXP[255]` is zero, the power "minus infinity"), and their logarithms.
const TABLES: ([u8; 256], [u8; 256]) = {
    let (mut exp, mut log) = ([0u8; 256], [A0; 256]);
    let (mut i, mut x) = (0, 1u16);
    while i < 255 {
        exp[i] = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11d;
        }
        i += 1;
    }
    (exp, log)
};
const EXP: [u8; 256] = TABLES.0;
const LOG: [u8; 256] = TABLES.1;

/// α to a power given as a sum of logarithms.
fn exp(n: usize) -> u8 {
    EXP[n % N]
}

fn log(x: u8) -> usize {
    LOG[x as usize] as usize
}

const NONE: usize = A0 as usize;

/// The most check bytes any of the codes has.
pub const MAX_ROOTS: usize = 64;

/// One code: how many check bytes, and where its generator's roots start.
pub struct Rs {
    roots: usize,
    first: usize,
    /// The generator's coefficients, as logarithms.
    poly: [u8; MAX_ROOTS + 1],
}

impl Rs {
    /// The code with `roots` check bytes whose generator's roots are α^first onwards.
    const fn new(roots: usize, first: usize) -> Rs {
        let mut g = [0u8; MAX_ROOTS + 1];
        g[0] = 1;
        let mut i = 0;
        while i < roots {
            g[i + 1] = 1;
            let root = first + i;
            let mut j = i;
            while j > 0 {
                g[j] = if g[j] != 0 { g[j - 1] ^ EXP[(LOG[g[j] as usize] as usize + root) % N] } else { g[j - 1] };
                j -= 1;
            }
            g[0] = EXP[(LOG[g[0] as usize] as usize + root) % N];
            i += 1;
        }
        let mut i = 0;
        while i <= roots {
            g[i] = LOG[g[i] as usize];
            i += 1;
        }
        Rs { roots, first, poly: g }
    }

    /// How many check bytes.
    pub fn roots(&self) -> usize {
        self.roots
    }

    /// The check bytes for `data`: a block's data part, zeros in front of it understood when it is shorter than
    /// `N - roots`. `parity` is as long as the code has check bytes.
    pub fn encode(&self, data: &[u8], parity: &mut [u8]) {
        let r = self.roots;
        debug_assert!(data.len() <= N - r && parity.len() == r);
        parity.fill(0);
        for &d in data {
            let feedback = log(d ^ parity[0]);
            if feedback != NONE {
                for (j, p) in parity.iter_mut().enumerate().skip(1) {
                    *p ^= exp(feedback + self.poly[r - j] as usize);
                }
            }
            parity.copy_within(1.., 0);
            parity[r - 1] = if feedback != NONE { exp(feedback + self.poly[0] as usize) } else { 0 };
        }
    }

    /// Puts a block (data, then check bytes) right where it can: how many bytes it changed, None when there are too many
    /// errors. `at` gets where they were.
    ///
    /// Past the code's limit it may, rarely, "correct" a block into another that was never sent: whoever uses the data
    /// has a check of their own.
    pub fn decode(&self, block: &mut [u8; N], at: &mut [u8; MAX_ROOTS]) -> Option<usize> {
        let roots = self.roots;

        // the syndromes, zeros in front changing nothing
        let mut s = [0u8; MAX_ROOTS];
        let Some(start) = block.iter().position(|&b| b != 0) else {
            return Some(0);
        };
        let mut any = 0;
        for (i, s) in s[..roots].iter_mut().enumerate() {
            let (mut v, root) = (0u8, self.first + i);
            for &b in &block[start..] {
                v = if v == 0 { b } else { b ^ exp(log(v) + root) };
            }
            any |= v;
            *s = LOG[v as usize];
        }
        if any == 0 {
            return Some(0);
        }

        // the error locator, by Berlekamp and Massey
        let mut lambda = [0u8; MAX_ROOTS + 1];
        lambda[0] = 1;
        let mut b = [A0; MAX_ROOTS + 1];
        b[0] = 0;
        let mut el = 0;
        for r in 1..=roots {
            let mut d = 0;
            for i in 0..r {
                if lambda[i] != 0 && s[r - i - 1] != A0 {
                    d ^= exp(log(lambda[i]) + s[r - i - 1] as usize);
                }
            }
            let d = log(d);
            if d == NONE {
                b.copy_within(0..roots, 1);
                b[0] = A0;
                continue;
            }
            let mut t = lambda;
            for i in 0..roots {
                if b[i] != A0 {
                    t[i + 1] ^= exp(d + b[i] as usize);
                }
            }
            if 2 * el < r {
                el = r - el;
                for (b, &l) in b[..=roots].iter_mut().zip(&lambda) {
                    *b = if l == 0 { A0 } else { ((log(l) + N - d) % N) as u8 };
                }
            } else {
                b.copy_within(0..roots, 1);
                b[0] = A0;
            }
            lambda = t;
        }
        let mut degree = 0;
        for (i, l) in lambda[..=roots].iter_mut().enumerate() {
            *l = LOG[*l as usize];
            if *l != A0 {
                degree = i;
            }
        }

        // its roots, by Chien's search
        let mut reg = lambda;
        let mut root = [0u8; MAX_ROOTS];
        let mut count = 0;
        for i in 1..=N {
            let mut q = 1;
            for j in (1..=degree).rev() {
                if reg[j] != A0 {
                    reg[j] = ((reg[j] as usize + j) % N) as u8;
                    q ^= EXP[reg[j] as usize];
                }
            }
            if q == 0 {
                root[count] = i as u8;
                at[count] = (i - 1) as u8;
                count += 1;
                if count == degree {
                    break;
                }
            }
        }
        if count != degree {
            return None;
        }

        // the error evaluator
        let mut omega = [A0; MAX_ROOTS];
        let mut top = 0;
        // (FX.25's decoder in the original stops at the locator's degree: past it there is nothing in a block that can
        // be put right)
        let end = if self.first == 1 { degree } else { roots };
        for (i, o) in omega[..end].iter_mut().enumerate() {
            let mut v = 0;
            for j in 0..=i.min(degree) {
                if s[i - j] != A0 && lambda[j] != A0 {
                    v ^= exp(s[i - j] as usize + lambda[j] as usize);
                }
            }
            if v != 0 {
                top = i;
            }
            *o = LOG[v as usize];
        }

        // and the errors themselves (Forney)
        for j in (0..count).rev() {
            let root = root[j] as usize;
            let mut num = 0;
            for (i, &o) in omega[..=top].iter().enumerate() {
                if o != A0 {
                    num ^= exp(o as usize + i * root);
                }
            }
            let mut den = 0;
            for i in (0..=degree.min(roots - 1) & !1).step_by(2) {
                if lambda[i + 1] != A0 {
                    den ^= exp(lambda[i + 1] as usize + i * root);
                }
            }
            // (FX.25's decoder in the original goes on without a denominator, as if it were 1)
            if den == 0 && self.first == 0 {
                return None;
            }
            if num != 0 {
                // α^(root·(first − 1)): nothing for the codes that start at α¹
                let scale = if self.first == 0 { N - root } else { 0 };
                block[at[j] as usize] ^= exp(log(num) + scale + N - log(den));
            }
        }
        Some(count)
    }
}

static FX16: Rs = Rs::new(16, 1);
static FX32: Rs = Rs::new(32, 1);
static FX64: Rs = Rs::new(64, 1);
static MPSK8: Rs = Rs::new(8, 1);
static IL2: Rs = Rs::new(2, 0);
static IL4: Rs = Rs::new(4, 0);
static IL6: Rs = Rs::new(6, 0);
static IL8: Rs = Rs::new(8, 0);
static IL16: Rs = Rs::new(16, 0);

/// FX.25's code with 16, 32 or 64 check bytes.
pub fn fx25(roots: usize) -> Option<&'static Rs> {
    match roots {
        16 => Some(&FX16),
        32 => Some(&FX32),
        64 => Some(&FX64),
        _ => None,
    }
}

/// The 4×100 Bd modem's code (8 check bytes: four errors put right).
pub fn mpsk() -> &'static Rs {
    &MPSK8
}

/// IL2P's code with 2, 4, 6, 8 or 16 check bytes.
pub fn il2p(roots: usize) -> Option<&'static Rs> {
    match roots {
        2 => Some(&IL2),
        4 => Some(&IL4),
        6 => Some(&IL6),
        8 => Some(&IL8),
        16 => Some(&IL16),
        _ => None,
    }
}
