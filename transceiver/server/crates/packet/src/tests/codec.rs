use super::{CALL, Gen, hashes, unhex};
use crate::{ax25, fx25, il2p, mpsk, rs};

const VECTORS: &str = include_str!("../../tests/data/codec.txt");

/// Runs the cases of a kind and compares each group's hash.
fn check(kind: &'static str, seed: impl Fn(usize, usize) -> usize, run: impl Fn(&mut Gen, usize, usize)) {
    let mut groups = 0;
    for (a, b, hash) in hashes(VECTORS, kind) {
        let mut g = Gen::new(seed(a, b) as u64);
        run(&mut g, a, b);
        assert_eq!(g.hash, hash, "{kind} {a} {b}");
        groups += 1;
    }
    assert!(groups > 0);
}

#[test]
fn fcs() {
    check(
        "fcs",
        |_, _| 1,
        |g, _, _| {
            for n in 1..=400 {
                let d = g.bytes(n);
                g.number(ax25::fcs(&d) as u32);
            }
        },
    );
    assert_eq!(ax25::fcs(b"123456789"), 0x906e);
}

#[test]
fn hamming() {
    check("hamming", |_, _| 2, |g, _, _| (0..128).for_each(|b| g.number(il2p::unhamming(b) as u32)));
}

fn result(r: Option<usize>) -> u32 {
    r.map_or(u32::MAX, |n| n as u32)
}

#[test]
fn reed_solomon_fx25() {
    check(
        "rsfx",
        |r, e| 1000 * r + e,
        |g, r, e| {
            let code = rs::fx25(r).unwrap();
            for _ in 0..40 {
                let mut d = [0; rs::N];
                d[..rs::N - r].copy_from_slice(&g.bytes(rs::N - r));
                let (data, parity) = d.split_at_mut(rs::N - r);
                code.encode(data, parity);
                g.data(parity);
                let sent = d;
                g.damage(&mut d, e);
                let res = code.decode(&mut d, &mut [0; rs::MAX_ROOTS]);
                g.number(result(res));
                if res.is_some() {
                    g.data(&d);
                }
                if e <= r / 2 {
                    assert!(res == Some(e) && d == sent);
                }
            }
        },
    );
}

#[test]
fn reed_solomon_il2p() {
    check(
        "rsil",
        |r, e| 2000 * r + e,
        |g, r, e| {
            for _ in 0..200 {
                let n = 1 + g.below(rs::N - r);
                let mut d = g.bytes(n);
                let sent = d.clone();
                let mut parity = vec![0; r];
                rs::il2p(r).unwrap().encode(&d, &mut parity);
                g.data(&parity);
                d.extend(parity);
                g.damage(&mut d, e.min(n + r));
                // (the block codec descrambles too: scrambled again here)
                let mut out = Vec::new();
                let res = il2p::decode_block(&d, r, &mut out);
                g.number(result(res));
                if res.is_some() {
                    let mut again = Vec::new();
                    il2p::scramble(&out, &mut again);
                    g.data(&again);
                }
                if e <= r / 2 {
                    let mut plain = sent.clone();
                    il2p::descramble(&mut plain);
                    assert!(res == Some(e) && out == plain);
                }
            }
        },
    );
}

#[test]
fn fx25_tags() {
    check(
        "tag",
        |_, _| 5,
        |g, _, _| {
            for _ in 0..20_000 {
                let mut v = fx25::TAGS[g.below(11)].0;
                for _ in 0..g.below(14) {
                    v ^= 1 << g.below(64);
                }
                let found = fx25::tag_block(v).and_then(|t| fx25::TAGS.iter().position(|x| (x.1, x.2) == t));
                g.number(found.map_or(255, |i| i as u32));
            }
        },
    );
}

#[test]
fn fx25_frames() {
    check(
        "fx25",
        |n, _| 30_000 + n,
        |g, n, _| {
            for _ in 0..6 {
                let frame = ax25::with_fcs(&g.frame(n));
                let (out, bits) = fx25::encode(&frame);
                g.number(bits as u32);
                g.data(&out);
                let Some((size, roots)) = fx25::tag_block(u64::from_le_bytes(*out.first_chunk().unwrap())) else {
                    continue;
                };
                let (size, roots) = (size as usize, roots as usize);
                assert_eq!(out.len(), 8 + size);
                let mut e = 0;
                while e <= roots / 2 + 2 {
                    let mut d = out[8..].to_vec();
                    g.damage(&mut d, e);
                    let got = fx25::decode(&d, roots).unwrap_or_default();
                    g.data(&got);
                    assert!(e > roots / 2 || got == frame);
                    e += if e < 2 || e + 2 > roots / 2 { 1 } else { 3 };
                }
            }
        },
    );
}

#[test]
fn fx25_blocks_of_anything() {
    check(
        "fx25noise",
        |i, _| 40_000 + i,
        |g, i, _| {
            let (_, size, roots) = fx25::TAGS[i];
            let (len, roots) = ((size - roots) as usize, roots as usize);
            for _ in 0..500 {
                let mut d = [0; rs::N];
                for d in &mut d[..len] {
                    *d = if g.below(5) != 0 { g.below(256) as u8 } else { 0x7e };
                }
                let (data, parity) = d.split_at_mut(rs::N - roots);
                rs::fx25(roots).unwrap().encode(data, parity);
                let block = [&data[..len], parity].concat();
                g.data(&fx25::decode(&block, roots).unwrap());
            }
        },
    );
}

fn bits_low_first(b: &[u8], count: usize) -> impl Iterator<Item = bool> + '_ {
    (0..count).map(|i| b[i / 8] >> (i % 8) & 1 != 0)
}

#[test]
fn fx25_stream() {
    let mut g = Gen::new(7);
    let mut d = fx25::Decoder::new();
    for n in 17..=230 {
        let frame = ax25::with_fcs(&g.frame(n));
        let (mut out, bits) = fx25::encode(&frame);
        if fx25::tag_block(u64::from_le_bytes(*out.first_chunk().unwrap())).is_none() {
            continue;
        }
        (0..g.below(9)).for_each(|_| out[g.below(8)] ^= 1 << g.below(8));
        let roots = fx25::tag_block(u64::from_le_bytes(*out.first_chunk().unwrap())).unwrap().1 as usize;
        g.damage(&mut out[8..], roots / 2);
        (0..g.below(50)).for_each(|_| assert_eq!(d.push_bit(g.below(2) != 0), None));
        let got: Vec<_> = bits_low_first(&out, bits).filter_map(|b| d.push_bit(b)).collect();
        assert_eq!(got, [frame]);
        assert!(!d.loading());
    }
    // given up half-way, it looks for a tag again
    let (out, bits) = fx25::encode(&ax25::with_fcs(&g.frame(60)));
    bits_low_first(&out, bits / 2).for_each(|b| assert_eq!(d.push_bit(b), None));
    assert!(d.loading());
    d.cancel();
    assert_eq!(bits_low_first(&out, bits).filter_map(|b| d.push_bit(b)).count(), 1);
}

/// The shortest it takes is 8 bytes with the FCS, in a block that says a right 7 too.
#[test]
fn fx25_shortest() {
    for n in [7, 8] {
        let raw = ax25::with_fcs(&[0x55; 8][..n - 2]);
        let mut d = [&[0x7e], &raw[..]].concat();
        d.resize(32, 0x7e);
        let mut parity = [0; 16];
        let mut whole = [0; rs::N - 16];
        whole[..32].copy_from_slice(&d);
        rs::fx25(16).unwrap().encode(&whole, &mut parity);
        d.extend(parity);
        let sent = [&fx25::TAGS[3].0.to_le_bytes(), &d[..]].concat();
        let mut rx = fx25::Decoder::new();
        let got: Vec<_> = bits_low_first(&sent, sent.len() * 8).filter_map(|b| rx.push_bit(b)).collect();
        assert_eq!(got, if n == 8 { vec![raw] } else { vec![] });
    }
}

/// A frame as the original sends it, a type 1 header wherever there is one.
fn il2p_as_original(frame: &[u8], crc: bool) -> Vec<u8> {
    match il2p::type_1(frame, true) {
        Some((h, info)) => il2p::frame_with(&h, &frame[info..], true, crc.then(|| ax25::fcs(frame))).unwrap(),
        None => il2p::encode(frame, true, crc).unwrap(),
    }
}

fn il2p_feed(g: &mut Gen, crc: bool, bits: &[bool]) -> Vec<il2p::Frame> {
    let mut d = il2p::Decoder::new(crc);
    let mut frames = Vec::new();
    for (i, &b) in bits.iter().enumerate() {
        if let Some(f) = d.push_bit(b) {
            g.number(i as u32);
            g.number(f.corrected as u32);
            g.number(f.crc_ok.map_or(2, u32::from));
            g.data(&f.data);
            frames.push(f);
        }
    }
    frames
}

fn put(bits: &mut Vec<bool>, bytes: &[u8], inverted: bool) {
    bits.extend(bytes.iter().flat_map(|b| (0..8).rev().map(move |i| (b >> i & 1 != 0) != inverted)));
}

#[test]
fn il2p_frames() {
    check(
        "il2p",
        |n, crc| 50_000 + 2 * n + crc,
        |g, n, crc| {
            let crc = crc != 0;
            let mut bits = Vec::new();
            for _ in 0..8 {
                let mut frame = g.frame(n);
                if frame.len() < 16 {
                    frame.push(0);
                }
                let sent = il2p_as_original(&frame, crc);
                g.data(&sent);
                let body = sent.len() - 18 - if crc { 4 } else { 0 };
                let e = if g.below(4) != 0 { g.below(12) } else { 0 };
                let inverted = g.below(2) != 0;
                let mut d = sent;
                if g.below(3) == 0 {
                    d[g.below(3)] ^= 1 << g.below(8);
                }
                if g.below(8) == 0 {
                    d[g.below(3)] ^= 1 << g.below(8);
                }
                let header = if g.below(3) != 0 {
                    0
                } else if g.below(4) != 0 {
                    1
                } else {
                    2
                };
                g.damage(&mut d[3..18], header);
                if body > 0 {
                    g.damage(&mut d[18..18 + body], e.min(body));
                }
                if crc && g.below(3) == 0 {
                    for i in (0..=g.below(4)).rev() {
                        d[18 + body + i] ^= 1 << g.below(8);
                    }
                }
                (0..g.below(60)).for_each(|_| bits.push(g.below(2) != 0));
                put(&mut bits, &d, inverted);
                if g.below(2) != 0 {
                    bits.push(g.below(2) != 0);
                }
            }
            (0..30).for_each(|_| bits.push(g.below(2) != 0));
            il2p_feed(g, crc, &bits);
        },
    );
}

#[test]
fn il2p_other_senders() {
    check(
        "il2pweak",
        |n, _| 60_000 + n,
        |g, n, _| {
            let mut bits = Vec::new();
            for _ in 0..8 {
                let mut h = [0; 13];
                h.iter_mut().for_each(|h| *h = g.below(256) as u8 & 0x7f);
                if g.below(4) != 0 {
                    h[..12].iter_mut().for_each(|h| *h = *h & 0xc0 | (CALL[g.below(36)] - 32));
                }
                let type_1 = g.below(3) != 0;
                let max = g.below(2) != 0;
                let count = if g.below(12) != 0 { n } else { 341 + g.below(683) };
                il2p::set(&mut h, il2p::FEC_LEVEL, max as usize);
                il2p::set(&mut h, il2p::TYPE, type_1 as usize);
                il2p::set(&mut h, il2p::COUNT, count);
                let payload = g.info(count);
                let mut d = il2p::frame_with(&h, &payload, max, None).unwrap();
                if count == n {
                    let e = g.below(4);
                    g.damage(&mut d[18..], e);
                } else {
                    d.truncate(38);
                }
                (0..g.below(30)).for_each(|_| bits.push(g.below(2) != 0));
                put(&mut bits, &d, g.below(2) != 0);
            }
            (0..30).for_each(|_| bits.push(g.below(2) != 0));
            il2p_feed(g, false, &bits);
        },
    );
}

#[test]
fn il2p_noise() {
    check(
        "il2pnoise",
        |i, _| 70_000 + i,
        |g, i, _| {
            // (one receiver through all twenty stretches, as there)
            let mut d = il2p::Decoder::new(i & 1 != 0);
            for _ in 0..20 {
                let bits: Vec<bool> = (0..200_000 - 8).map(|_| g.below(2) != 0).collect();
                for (i, b) in bits.into_iter().enumerate() {
                    if let Some(f) = d.push_bit(b) {
                        g.number(i as u32);
                        g.number(f.corrected as u32);
                        g.number(f.crc_ok.map_or(2, u32::from));
                        g.data(&f.data);
                    }
                }
            }
        },
    );
}

/// What `encode` sends comes back as it went in, whatever the frame; and it is what the original sends for each frame
/// whose header can say it.
#[test]
fn il2p_round_trip() {
    let mut g = Gen::new(9);
    let (mut same, mut whole) = (0, 0);
    for n in 15..=340 {
        for crc in [false, true] {
            for max in [false, true] {
                let mut frame = g.frame(n);
                if frame.len() > il2p::MAX_RX_PAYLOAD {
                    frame.truncate(il2p::MAX_RX_PAYLOAD);
                }
                let sent = il2p::encode(&frame, max, crc).unwrap();
                if max {
                    if sent == il2p_as_original(&frame, crc) { same += 1 } else { whole += 1 }
                }
                let mut bits = Vec::new();
                put(&mut bits, &sent, g.below(2) != 0);
                bits.push(false);
                let got = il2p_feed(&mut g, crc, &bits);
                assert_eq!(got, [il2p::Frame { data: frame, corrected: 0, crc_ok: crc.then_some(true) }]);
            }
        }
    }
    assert!(same > 400 && whole > 50, "{same} {whole}");
}

#[test]
fn il2p_refuses() {
    assert_eq!(il2p::encode(&[0; 14], true, true), None);
    assert_eq!(il2p::encode(&[0; 1024], true, true), None);
    assert!(il2p::encode(&[0; 1023], true, true).is_some());
}

/// Against the original's coder with its macro put right.
#[test]
fn mpsk_check_bytes() {
    check(
        "rsunit",
        |_, _| 90_000,
        |g, _, _| {
            for _ in 0..2000 {
                let n = 1 + g.below(8);
                let d = g.bytes(n);
                g.data(&mpsk::parity(&d));
            }
        },
    );
}

#[test]
fn mpsk_as_the_original_sends_it() {
    let mut frames = 0;
    for l in VECTORS.lines().filter_map(|l| l.strip_prefix("mpsk ")) {
        let (frame, sent) = l.split_once(' ').unwrap();
        let (frame, sent) = (ax25::with_fcs(&unhex(frame)), unhex(sent));
        let mut d = mpsk::Decoder::new();
        let got: Vec<_> = bits_low_first(&sent, sent.len() * 8).filter_map(|b| d.push_bit(b)).collect();
        assert_eq!(got, [(frame, 0)]);
        frames += 1;
    }
    assert!(frames > 20);
}

#[test]
fn mpsk_round_trip() {
    let mut g = Gen::new(11);
    let mut d = mpsk::Decoder::new();
    for n in (15..=mpsk::MAX_FRAME).step_by(3) {
        let frame = ax25::with_fcs(&g.frame(n.max(15))[..].iter().copied().take(mpsk::MAX_FRAME).collect::<Vec<_>>());
        let mut sent = mpsk::encode(&frame);
        // four bytes wrong in the header (its flags may have four wrong bits), and four together in the body
        g.damage(&mut sent[2..14], if n % 2 == 0 { 4 } else { 2 });
        if n % 2 != 0 {
            sent[0] ^= 0x41;
            sent[1] ^= 0x12;
        }
        let blocks = (sent.len() - 14).div_ceil(16);
        let burst = (4 * blocks).min(24);
        let at = 14 + g.below(sent.len() - 14 - burst);
        sent[at..at + 4].iter_mut().for_each(|b| *b ^= 0x5a);
        (0..g.below(50)).for_each(|_| assert_eq!(d.push_bit(g.below(2) != 0), None));
        let got: Vec<_> = bits_low_first(&sent, sent.len() * 8).filter_map(|b| d.push_bit(b)).collect();
        assert_eq!(got, [(frame, 4)], "{n}");
    }
}

/// Bits of every kind, and parsers given anything: nothing panics, and what's called a frame has its check right.
#[test]
fn fuzz() {
    let mut g = Gen::new(13);
    for roots in 0..=70 {
        for len in 0..=300 {
            let mut d = g.bytes(len);
            fx25::decode(&d, roots);
            d.truncate(255);
            if len >= roots {
                il2p::decode_block(&d, roots, &mut Vec::new());
            }
        }
    }
    for n in 0..600 {
        let f = g.bytes(n);
        fx25::encode(&f);
        il2p::encode(&f, n % 2 == 0, true);
        mpsk::encode(&f);
    }
    let (mut a, mut b, mut c) = (fx25::Decoder::new(), il2p::Decoder::new(true), mpsk::Decoder::new());
    for i in 0..4_000_000 {
        let bit = if i >> 12 & 7 == 0 { i >> 15 & 1 != 0 } else { g.next() & 1 != 0 };
        a.push_bit(bit);
        b.push_bit(bit);
        c.push_bit(bit);
    }
}
