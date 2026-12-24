//! The encoder against WSJT-X's genfst4 and gen_fst4wave.

use fst4::{PackError, Packer, Period, Wave, tones, tones_wspr};

fn fnv(s: impl Iterator<Item = u8>) -> u64 {
    s.fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

#[test]
fn every_message_goes_out_as_wsjtx_sends_it() {
    // (genfst4's hash tables carry on from message to message, as one transmitter's: an FST4 one, then an FST4W one)
    let mut packers = [Packer::new(), Packer::new()];
    let mut done = [0; 3];
    for line in include_str!("data/messages.txt").lines().filter(|l| !l.starts_with('#')) {
        let (mode, rest) = line.split_once('|').unwrap();
        let f: Vec<&str> = rest.rsplitn(5, '|').collect();
        let [hash, bits, sent, code, msg] = f[..] else { panic!("{line}") };
        let mode = mode.parse::<usize>().unwrap();
        let r = if mode == 1 { packers[1].pack_wspr(msg) } else { packers[0].pack(msg) };
        match r {
            Ok(p) => {
                assert_eq!(p.sent, sent, "{msg:?}");
                assert_eq!(code, mode.to_string(), "{msg:?}");
                let t = if mode == 1 { tones_wspr(&p.bits) } else { tones(&p.bits) };
                assert_eq!(format!("{:016x}", fnv(t.iter().map(|t| b'0' + t))), hash, "{msg:?}");
                if mode == 1 {
                    let hex = u128::from_str_radix(bits, 16).unwrap() >> 3;
                    let mine = p.bits[..50].iter().fold(0u128, |v, &b| v << 1 | b as u128);
                    assert_eq!(hex >> 51, mine, "{msg:?}");
                }
                done[mode] += 1;
            }
            // A WSPR message asked of FST4: WSJT-X sends it in FST4W's code. Refused here.
            Err(PackError::Wspr) => assert_eq!((mode, code), (0, "1"), "{msg:?}"),
            Err(e) => {
                assert_eq!(sent, "", "{msg:?}: {e}");
                done[2] += 1;
            }
        }
    }
    assert!(done[0] > 500 && done[1] > 240 && done[2] > 40, "{done:?}");
}

#[test]
fn a_hashed_call_is_named_once_it_has_been_sent() {
    let mut p = Packer::new();
    assert_eq!(p.pack_wspr("<PJ4/K1ABC> FK52UD").unwrap().sent, "<PJ4/K1ABC> FK52UD");
    assert_eq!(p.pack("K1ABC FN42 37"), Err(PackError::Wspr));
    assert_eq!(p.pack_wspr("CQ K1ABC FN42"), Err(PackError::NotWspr));
}

#[test]
fn the_audio_is_wsjtxs() {
    // gen_fst4wave at 48 kHz (its real output, as its modulator plays it): samples through each period's transmission.
    // Its phase is a 32-bit sum, so over half an hour it wanders from the exact one kept here by half a radian.
    let p = Packer::new().pack("CQ K1ABC FN42").unwrap();
    let mut waves = 0;
    for line in include_str!("data/waves.txt").lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let period = Period::from_seconds(f[0].parse().unwrap()).unwrap();
        let mut w = Wave::new(tones(&p.bits), period, f[1].parse().unwrap(), 48_000);
        assert_eq!(w.len(), 160 * 4 * period.nsps());
        let near: f32 = f[2].parse().unwrap();
        let (mut one, mut worst) = ([0f32], 0f32);
        let mut buf = vec![0f32; 1 << 16];
        for s in &f[3..] {
            let (at, want) = s.split_once(':').unwrap();
            let (at, want): (usize, f32) = (at.parse().unwrap(), want.parse().unwrap());
            while w.position() < at {
                let n = (at - w.position()).min(buf.len());
                w.fill(&mut buf[..n]);
            }
            w.fill(&mut one);
            worst = worst.max((one[0] - want).abs());
        }
        assert!(worst < near, "{period:?}: {worst} off");
        waves += 1;
    }
    assert_eq!(waves, 7);
}

#[test]
fn the_audio_is_the_same_made_whole_or_in_pieces_and_stops() {
    let p = Packer::new().pack("K1ABC W9XYZ RR73").unwrap();
    let w = Wave::new(tones(&p.bits), Period::S15, 1_500.0, 12_000);
    let whole = w.clone().collect();
    assert_eq!(whole.len(), 160 * 720);
    let (mut w, mut pieces, mut buf) = (w, Vec::new(), [0f32; 1_009]);
    loop {
        let n = w.fill(&mut buf);
        pieces.extend_from_slice(&buf[..n]);
        if n < buf.len() {
            break;
        }
    }
    assert_eq!(whole, pieces);
    assert!(whole[0].abs() < 1e-6 && whole.last().unwrap().abs() < 1e-3);
    assert!(whole.iter().all(|v| v.abs() <= 1.0));
}
