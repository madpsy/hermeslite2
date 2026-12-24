//! The 21-bit check SuperFox puts on its 47 message symbols: the low bits of Bob Jenkins' lookup3 hash (in the public
//! domain) of them as bytes, from the starting value 571.

const START: u32 = 571;

/// The three symbols that carry the check of `msg`.
pub fn check(msg: &[u8]) -> [u8; 3] {
    let h = hash(msg, START);
    [(h >> 14) as u8 & 127, (h >> 7) as u8 & 127, h as u8 & 127]
}

fn hash(key: &[u8], start: u32) -> u32 {
    let mut s = [0xdead_beef_u32.wrapping_add(key.len() as u32).wrapping_add(start); 3];
    if key.is_empty() {
        return s[2];
    }
    let mut left = key;
    loop {
        // (twelve bytes at a time, the last of them padded with zeros)
        let take = left.len().min(12);
        for (i, &b) in left[..take].iter().enumerate() {
            s[i / 4] = s[i / 4].wrapping_add((b as u32) << (8 * (i % 4)));
        }
        left = &left[take..];
        if left.is_empty() {
            break;
        }
        for (i, r) in [4, 6, 8, 16, 19, 4].into_iter().enumerate() {
            let (a, b, c) = (i % 3, (i + 1) % 3, (i + 2) % 3);
            s[a] = s[a].wrapping_sub(s[c]) ^ s[c].rotate_left(r);
            s[c] = s[c].wrapping_add(s[b]);
        }
    }
    for (i, r) in [14, 11, 25, 16, 4, 14, 24].into_iter().enumerate() {
        let (to, from) = ((i + 2) % 3, (i + 1) % 3);
        s[to] = (s[to] ^ s[from]).wrapping_sub(s[from].rotate_left(r));
    }
    s[2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_of_its_authors_examples() {
        assert_eq!(hash(b"", 0), 0xdeadbeef);
        assert_eq!(hash(b"", 0xdeadbeef), 0xbd5b7dde);
        assert_eq!(hash(b"Four score and seven years ago", 0), 0x17770551);
        assert_eq!(hash(b"Four score and seven years ago", 1), 0xcd628161);
    }
}
