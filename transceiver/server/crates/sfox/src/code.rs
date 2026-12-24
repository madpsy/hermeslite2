//! SuperFox's error-correcting code: a polar code over GF(128), 50 information symbols of 7 bits in 128 positions, the
//! first of which is known (0) and never sent. The transform: seven stages of butterflies, the upper half of each block
//! the sum (exclusive or) of both halves.
//!
//! The decoder is successive cancellation keeping a list: the positions are decided from the last to the first, each
//! information symbol by keeping the `list` likeliest continuations of those kept so far, so a wrong turn at one symbol
//! is undone by a later one. A block whose positions are all fixed is decided at once, being zeros.

/// Positions of the code, and values of a symbol.
pub const N: usize = 128;
pub const Q: usize = 128;
/// Information symbols.
pub const K: usize = 50;

/// The 128 positions, the most reliable first: information symbol k goes in position `ORDER[k]`, and the other 78 (from
/// `ORDER[50]` on) carry the fixed value.
///
/// These numbers, and `FIXED`, are the definition of the (127,50) code over GF(128) that Nico Palermo, IV3NWV, designed
/// for WSJT-X's SuperFox. They are taken from WSJT-X's lib/superfox/qpc/qpc_n127k50q128.c, whose author reserves its
/// rights there; every SuperFox signal is made with them, so none can be read without them. Nothing else is from that
/// file.
#[rustfmt::skip]
pub const ORDER: [u8; N] = [
    1, 2, 3, 4, 5, 6, 8, 9, 10, 12, 16, 32, 17, 18, 64, 20,
    33, 34, 24, 7, 11, 36, 13, 19, 14, 65, 40, 21, 66, 22, 35, 68,
    25, 48, 37, 26, 72, 15, 38, 28, 41, 67, 23, 80, 42, 69, 49, 96,
    44, 27, 70, 50, 73, 39, 29, 52, 74, 30, 56, 81, 76, 43, 82, 84,
    97, 45, 71, 88, 98, 46, 100, 51, 104, 53, 75, 112, 54, 57, 99, 119,
    92, 77, 58, 117, 59, 83, 106, 31, 85, 108, 115, 116, 122, 125, 124, 91,
    61, 90, 89, 111, 78, 93, 94, 126, 86, 107, 110, 118, 121, 62, 120, 87,
    105, 55, 114, 60, 127, 63, 103, 101, 123, 95, 102, 47, 109, 79, 113, 0,
];
/// The value every position that carries no information has.
pub const FIXED: u8 = 0;

/// Which positions carry information, as bits.
const INFO: u128 = {
    let mut m = 0;
    let mut k = 0;
    while k < K {
        m |= 1 << ORDER[k];
        k += 1;
    }
    m
};

/// The 128 symbols of a word; the first is always `FIXED` and isn't sent.
pub fn encode(info: &[u8; K]) -> [u8; N] {
    let mut y = [FIXED; N];
    for (k, &v) in info.iter().enumerate() {
        y[ORDER[k] as usize] = v;
    }
    let mut half = 1;
    while half < N {
        for block in y.chunks_exact_mut(2 * half) {
            let (lo, hi) = block.split_at_mut(half);
            for (h, l) in hi.iter_mut().zip(lo) {
                *h ^= *l;
            }
        }
        half *= 2;
    }
    y
}

type Row = [f32; Q];

/// The Walsh-Hadamard transform, in place.
fn hadamard(x: &mut Row) {
    let mut half = 1;
    while half < Q {
        for block in x.chunks_exact_mut(2 * half) {
            let (a, b) = block.split_at_mut(half);
            for (a, b) in a.iter_mut().zip(b) {
                (*a, *b) = (*a + *b, *a - *b);
            }
        }
        half *= 2;
    }
}

/// So small that nothing more than rounding is lost, and no symbol is ever impossible.
const FLOOR: f32 = 1e-12;

fn normalise(p: &mut Row) {
    let sum: f32 = p.iter().sum();
    if sum > 0.0 && sum.is_finite() {
        let k = 1.0 / sum;
        for v in p.iter_mut() {
            *v = *v * k + FLOOR;
        }
    } else {
        *p = [1.0 / Q as f32; Q];
    }
}

/// The probabilities of the sum of two symbols from theirs (transformed: a product).
fn sum_of(at: &Row, bt: &Row) -> Row {
    let mut c = *at;
    for (c, b) in c.iter_mut().zip(bt) {
        *c *= b;
    }
    hadamard(&mut c);
    for v in c.iter_mut() {
        *v = v.max(0.0);
    }
    normalise(&mut c);
    c
}

/// A word the decoder ends with.
#[derive(Clone, Debug)]
pub struct Word {
    /// The information symbols.
    pub info: [u8; K],
    /// ln of how likely it is, against the others.
    pub score: f32,
}

/// One way a block may have gone, from the one of its inputs it came from.
struct Way {
    from: usize,
    score: f32,
    /// The block's symbols, and its positions' values.
    y: Vec<u8>,
    x: Vec<u8>,
}

/// The likeliest ways through a block starting at position `at`, for each of `inputs` (its symbols' probabilities and the
/// score so far); no more than `list` altogether.
fn block(at: usize, inputs: &[(Vec<Row>, f32)], list: usize) -> Vec<Way> {
    let n = inputs[0].0.len();
    let bits = if n == N { !0 } else { ((1u128 << n) - 1) << at };
    if INFO & bits == 0 {
        // (nothing but fixed values: all zeros, whatever it looks like)
        let score = |p: &Vec<Row>| p.iter().map(|r| r[FIXED as usize].ln()).sum::<f32>();
        return (inputs.iter().enumerate())
            .map(|(from, (p, s))| Way { from, score: s + score(p), y: vec![FIXED; n], x: vec![FIXED; n] })
            .collect();
    }
    if n == 1 {
        let mut all: Vec<(f32, usize, u8)> = Vec::with_capacity(inputs.len() * Q);
        for (from, (p, s)) in inputs.iter().enumerate() {
            all.extend(p[0].iter().enumerate().map(|(v, p)| (s + p.ln(), from, v as u8)));
        }
        if all.len() > list {
            all.select_nth_unstable_by(list, |a, b| b.0.total_cmp(&a.0));
            all.truncate(list);
        }
        all.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        return all.into_iter().map(|(score, from, v)| Way { from, score, y: vec![v], x: vec![v] }).collect();
    }
    let half = n / 2;
    // The upper half first: its own symbols are the sums of the two halves'.
    let up: Vec<(Vec<Row>, f32)> = (inputs.iter())
        .map(|(p, s)| {
            let rows = (0..half)
                .map(|i| {
                    let (mut a, mut b) = (p[i], p[half + i]);
                    hadamard(&mut a);
                    hadamard(&mut b);
                    sum_of(&a, &b)
                })
                .collect();
            (rows, *s)
        })
        .collect();
    let ups = block(at + half, &up, list);
    // The lower half, seen twice: as it is, and in the upper half's symbols with what they turned out to be taken off.
    let low: Vec<(Vec<Row>, f32)> = (ups.iter())
        .map(|w| {
            let p = &inputs[w.from].0;
            let rows = (0..half)
                .map(|i| {
                    let mut r = p[i];
                    let v = w.y[i] as usize;
                    for (k, r) in r.iter_mut().enumerate() {
                        *r *= p[half + i][k ^ v];
                    }
                    normalise(&mut r);
                    r
                })
                .collect();
            (rows, w.score)
        })
        .collect();
    (block(at, &low, list).into_iter())
        .map(|w| {
            let u = &ups[w.from];
            let mut y = w.y;
            for i in 0..half {
                y.push(y[i] ^ u.y[i]);
            }
            let mut x = w.x;
            x.extend_from_slice(&u.x);
            Way { from: u.from, score: w.score, y, x }
        })
        .collect()
}

/// The likeliest words, best first, from the probabilities of each symbol's values (the first position's are ignored: it
/// isn't sent).
pub fn decode(p: &[Row], list: usize) -> Vec<Word> {
    let mut rows: Vec<Row> = p[..N].to_vec();
    rows[0] = [0.0; Q];
    rows[0][FIXED as usize] = 1.0;
    for r in rows.iter_mut() {
        normalise(r);
    }
    let mut out: Vec<Word> = (block(0, &[(rows, 0.0)], list.max(1)).into_iter())
        .map(|w| Word { info: std::array::from_fn(|k| w.x[ORDER[k] as usize]), score: w.score })
        .collect();
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that look random, the same each time.
    pub fn noise(seed: u64) -> impl FnMut() -> u64 {
        let mut s = seed;
        move || {
            s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let z = (s ^ (s >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
    }

    #[test]
    fn the_order_names_every_position_once_and_the_unsent_one_last() {
        let mut seen = ORDER;
        seen.sort_unstable();
        assert!(seen.iter().enumerate().all(|(i, &v)| i == v as usize));
        assert_eq!((ORDER[N - 1], INFO.count_ones() as usize, INFO & 1), (0, K, 0));
    }

    #[test]
    fn a_clean_word_comes_back_and_a_quarter_of_it_lost_too() {
        let mut r = noise(1);
        for lost in [0, 32] {
            for _ in 0..5 {
                let info: [u8; K] = std::array::from_fn(|_| (r() % 128) as u8);
                let y = encode(&info);
                assert_eq!(y[0], FIXED);
                let mut p = vec![[1e-4; Q]; N];
                for (p, y) in p.iter_mut().zip(y) {
                    p[y as usize] = 1.0;
                }
                for _ in 0..lost {
                    p[1 + (r() % 127) as usize] = [1.0 / Q as f32; Q];
                }
                assert_eq!(decode(&p, 1)[0].info, info);
                assert_eq!(decode(&p, 4)[0].info, info);
            }
        }
    }

    #[test]
    fn nothing_known_or_nonsense_in_gives_no_panic() {
        assert!(!decode(&[[0.0; Q]; N], 4).is_empty());
        assert!(!decode(&[[f32::NAN; Q]; N], 4).is_empty());
        assert!(!decode(&[[f32::INFINITY; Q]; N], 4).is_empty());
    }
}
