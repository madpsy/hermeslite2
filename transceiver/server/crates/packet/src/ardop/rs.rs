//! ARDOP's Reed-Solomon code: over GF(256) (x⁸+x⁴+x³+x²+1), roots α¹…αⁿ, any even number of check bytes to 64, blocks
//! shortened to what they carry. The bytes go through backwards, the padding last, so it isn't FX.25's or IL2P's.

const N: usize = 255;
/// Room for the polynomials, twice the most check bytes.
const POLY: usize = 128;

struct Field {
    exp: [u8; 512],
    log: [u8; 256],
}

static F: Field = {
    let (mut exp, mut log) = ([0; 512], [0; 256]);
    let (mut x, mut i) = (1u16, 0);
    while i < N {
        (exp[i], exp[i + N]) = (x as u8, x as u8);
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11d;
        }
        i += 1;
    }
    exp[2 * N] = 1;
    Field { exp, log }
};

fn mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 { 0 } else { F.exp[F.log[a as usize] as usize + F.log[b as usize] as usize] }
}

/// 1 for 0: the original's logarithm of 0 is 0.
fn inv(a: u8) -> u8 {
    F.exp[N - F.log[a as usize] as usize]
}

/// The check bytes for `data`; together they are at most 255.
pub fn encode(data: &[u8], parity: &mut [u8]) {
    let n = parity.len();
    let mut g = vec![0; n + 1];
    g[0] = 1;
    for (i, &root) in F.exp[..=n].iter().enumerate().skip(1) {
        for j in (0..=i).rev() {
            g[j] = mul(g[j], root) ^ if j > 0 { g[j - 1] } else { 0 };
        }
    }
    parity.fill(0);
    let pad = N - n - data.len();
    for &d in data.iter().rev().chain(std::iter::repeat_n(&0, pad)) {
        let d = d ^ parity[n - 1];
        for j in (1..n).rev() {
            parity[j] = parity[j - 1] ^ mul(g[j], d);
        }
        parity[0] = mul(g[0], d);
    }
}

/// Puts a block (data and its `n` check bytes) right; how many bytes were wrong. None past repair, though by then
/// errors past what it can correct may have been taken for others: the CRC tells.
pub fn decode(block: &mut [u8], n: usize) -> Option<usize> {
    if block.len() > N || block.len() <= n || !(2..=POLY / 2).contains(&n) {
        return None;
    }
    let data = block.len() - n;
    // The whole code word: the data backwards, zeros, the check bytes backwards.
    let mut word = [0; N];
    for (w, b) in word.iter_mut().zip(block[..data].iter().rev()) {
        *w = *b;
    }
    for (w, b) in word.iter_mut().rev().zip(&block[data..]) {
        *w = *b;
    }
    let mut syndrome = [0; POLY];
    for (j, s) in syndrome[..n].iter_mut().enumerate() {
        *s = word.iter().fold(0, |s, &w| w ^ mul(F.exp[j + 1], s));
    }
    if syndrome.iter().all(|&s| s == 0) {
        return Some(0);
    }

    // The error locator (Berlekamp and Massey).
    let deg = 2 * n;
    let (mut lambda, mut d) = ([0u8; POLY], [0u8; POLY]);
    (lambda[0], d[1]) = (1, 1);
    let (mut k, mut l) = (-1i32, 0i32);
    for i in 0..n as i32 {
        let x = (0..=l).fold(0, |x, j| x ^ mul(lambda[j as usize], syndrome[(i - j) as usize]));
        if x != 0 {
            let mut next = lambda;
            for (p, &d) in next[..deg].iter_mut().zip(&d) {
                *p ^= mul(x, d);
            }
            if l < i - k {
                (l, k) = (i - k, i - l);
                for (d, &p) in d[..deg].iter_mut().zip(&lambda) {
                    *d = mul(p, inv(x));
                }
            }
            lambda = next;
        }
        d.copy_within(0..deg - 1, 1);
        d[0] = 0;
    }
    // The evaluator.
    let mut omega = [0; POLY];
    for (i, o) in omega[..n].iter_mut().enumerate() {
        *o = (0..=i).fold(0, |o, j| o ^ mul(lambda[j], syndrome[i - j]));
    }

    let mut at = [0usize; N];
    let mut errors = 0;
    for r in 1..=N {
        if (0..=n).fold(0, |s, k| s ^ mul(F.exp[k * r % N], lambda[k])) == 0 {
            at[errors] = N - r;
            errors += 1;
        }
    }
    if errors == 0 || errors > n / 2 {
        return None;
    }
    for &i in &at[..errors] {
        let x = N - i;
        let num = (0..deg).fold(0, |s, j| s ^ mul(omega[j], F.exp[x * j % N]));
        let denom = (1..deg).step_by(2).fold(0, |s, j| s ^ mul(lambda[j], F.exp[x * (j - 1) % N]));
        word[N - 1 - i] ^= mul(num, inv(denom));
    }
    for (b, w) in block[..data].iter_mut().rev().zip(&word) {
        *b = *w;
    }
    for (b, w) in block[data..].iter_mut().zip(word.iter().rev()) {
        *b = *w;
    }
    Some(errors)
}
