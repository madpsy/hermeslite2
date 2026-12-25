use super::*;
use crate::tests::special::{SPECIAL, follow, frames, late, on_air, receive, rubbish, send, trimmed};
use crate::tests::{Gen, hashes, unhex};

const BOTH: [Modem; 2] = [Modem::Ruh4800, Modem::Ruh9600];

/// Plain, IL2P, IL2P with CRC, FX.25 (which the original hasn't got here).
fn sending(m: Modem, how: usize) -> tx::Settings {
    tx::Settings {
        il2p: if matches!(how, 1 | 2) { Il2p::Both } else { Il2p::Off },
        il2p_crc: how == 2,
        fx25: if how == 3 { Fx25::Both } else { Fx25::Off },
        ..tx::Settings::new(m)
    }
}

fn listening(m: Modem, how: usize) -> rx::Settings {
    let s = sending(m, how);
    rx::Settings { il2p: s.il2p, il2p_crc: s.il2p_crc, fx25: s.fx25, ..rx::Settings::new(m) }
}

#[test]
fn sends_the_original_samples() {
    let mut n = 0;
    for (what, len, want) in hashes(SPECIAL, "ruh-tx") {
        let (m, how) = (BOTH[what / 10], what % 10);
        let f = Gen::new((what * 10_000 + len) as u64).plain(len);
        let mut g = Gen::new(0);
        g.shorts(trimmed(&send(&sending(m, how), &[f])).iter().copied());
        assert_eq!(g.digest(), want, "{m:?}, {how}, {len} bytes");
        n += 1;
    }
    assert_eq!(n, 18);
}

/// How things stand after every block, and the frames where the original has them.
#[test]
fn receives_as_the_original() {
    let stages: Vec<_> = hashes(SPECIAL, "ruh-stages").collect();
    let mut n = 0;
    for (what, count, want) in hashes(SPECIAL, "ruh-rx") {
        let (m, how) = (BOTH[what / 10], what % 10);
        let (got, heard, stage) = follow(Receiver::new(&listening(m, how)), 2048, &noisy(m, how).1, Receiver::stage);
        assert_eq!((got.len(), heard), (count, want), "{m:?}, {how}");
        assert!(stages.contains(&(what, 0, stage)), "{m:?}, {how}: stages");
        n += 1;
    }
    assert_eq!((n, stages.len()), (6, 6));
}

/// (so much noise that some are lost)
fn noisy(m: Modem, how: usize) -> (Vec<Vec<u8>>, Vec<i16>) {
    let mut g = Gen::new(2000 + how as u64);
    let sent: Vec<_> = (0..12).map(|i| g.plain(20 + 17 * i)).collect();
    let x = on_air(&sending(m, how), &sent, 3300, &mut g);
    (sent, x)
}

#[test]
fn carries_every_length() {
    for m in BOTH {
        for (how, most) in [(0, 1023), (1, 355), (2, 355), (3, 1023)] {
            for len in [15, 16, 17, 100, most - 1, most] {
                let f = [Gen::new(len as u64).plain(len)];
                let mut x = send(&sending(m, how), &f);
                x.resize(x.len() + 4096, 0);
                assert_eq!(frames(receive(&listening(m, how), &x)), f, "{m:?}, {how}, {len} bytes");
            }
        }
    }
}

#[test]
fn receives_frames_back_to_back() {
    for m in BOTH {
        for how in 0..4 {
            let mut g = Gen::new(5);
            let sent: Vec<_> = (0..6).map(|i| g.plain(15 + 40 * i)).collect();
            let mut x = send(&sending(m, how), &sent);
            x.resize(x.len() + 4096, 0);
            assert_eq!(frames(receive(&listening(m, how), &x)), sent, "{m:?}, {how}");
            late(&sending(m, how));
            late(&tx::Settings { txtail_ms: 0, ..sending(m, how) });
            late(&tx::Settings { txtail_ms: 400, ..sending(m, how) });
        }
    }
}

/// An off-tune receiver's offset, weak and overdriven audio, the wrong way up.
#[test]
fn receives_audio_that_is_not_perfect() {
    for m in BOTH {
        let mut g = Gen::new(9);
        let sent: Vec<_> = (0..4).map(|i| g.plain(20 + 10 * i)).collect();
        let x = on_air(&sending(m, 0), &sent, 0, &mut g);
        for (over, by, offset) in
            [(1, 1, 0), (-1, 1, 0), (6, 1, 0), (1, 1, 9000), (1, 1, -20_000), (1, 300, 0), (-1, 100, 50)]
        {
            let x: Vec<i16> = x.iter().map(|&x| (x as i32 * over / by + offset).clamp(-32768, 32767) as i16).collect();
            assert_eq!(frames(receive(&listening(m, 0), &x)), sent, "{m:?}, {over}/{by} + {offset}");
        }
    }
}

/// A wrong bit on the air, one at a time: got only with bit recovery, and only as sent.
#[test]
fn recovers_from_one_wrong_bit() {
    for m in BOTH {
        let f = [Gen::new(1).plain(40)];
        let x = send(&sending(m, 0), &f);
        let samples = RATE as usize / bitrate(m) as usize;
        let last = trimmed(&x).len() / samples;
        let with = |bit_recovery| rx::Settings { bit_recovery, ..listening(m, 0) };
        let mut count = [0; 2];
        for bit in (last - 330..last - 40).step_by(29) {
            let mut x = x.clone();
            x[bit * samples..(bit + 1) * samples].iter_mut().for_each(|x| *x = -*x);
            x.resize(x.len() + 4096, 0);
            for (n, recovery) in count.iter_mut().zip([false, true]) {
                let heard = receive(&with(recovery), &x);
                assert!(heard.iter().all(|h| h.data == f[0] && (h.how == "$][RUH" || !recovery)), "{heard:?}");
                *n += heard.len();
            }
        }
        // (it takes with it a crossing the clock goes by)
        assert!(count[0] == 0 && count[1] >= 8, "{m:?}: {count:?}");
        assert_eq!(receive(&with(true), &[&x[..], &[0; 4096]].concat())[0].how, "+][RUH");
    }
}

#[test]
fn says_how_it_got_a_frame() {
    for (how, plain, damaged) in [(1, "+][IL2P", "F][IL2P-"), (3, "+][RUH", "F][FX25")] {
        let f = [Gen::new(1).plain(60)];
        let mut x = send(&sending(Modem::Ruh9600, how), &f);
        x.resize(x.len() + 4096, 0);
        let s = listening(Modem::Ruh9600, how);
        let heard = receive(&s, &x);
        assert!(heard.len() == 1 && heard[0].how == plain, "{heard:?}");
        // (behind TXDELAY, a tag or IL2P's header, and 20 bytes)
        x[13_120..13_130].iter_mut().for_each(|x| *x = -*x);
        let heard = receive(&s, &x);
        assert!(
            heard.len() == 1 && heard[0].how.starts_with(damaged) && heard[0].data == f[0],
            "{:?}",
            heard.iter().map(|h| &h.how).collect::<Vec<_>>()
        );
    }
}

#[test]
fn takes_txdelay_and_txtail() {
    for m in BOTH {
        let f = [Gen::new(1).plain(30)];
        let with = |txdelay_ms, txtail_ms| send(&tx::Settings { txdelay_ms, txtail_ms, ..sending(m, 0) }, &f);
        let length = |ms| trimmed(&with(ms, 0)).len() as isize;
        assert!((length(500) - length(100) - 400 * 48).abs() < 200, "{m:?}");
        let x = with(100, 500);
        assert!((24_000..24_200).contains(&(x.len() - trimmed(&x).len())), "{m:?}");
        for ms in [20, 100, 10_000, u16::MAX] {
            assert_eq!(receive(&listening(m, 0), &with(ms, 200)).len(), 1, "{m:?}, {ms} ms");
        }
    }
}

#[test]
fn rubbish_does_no_harm() {
    for m in BOTH {
        rubbish(&rx::Settings { bit_recovery: true, fx25: Fx25::Both, ..listening(m, 2) });
        rubbish(&rx::Settings { il2p: Il2p::Only, ..listening(m, 1) });
    }
}

/// In use as long as something is sent; not in noise.
#[test]
fn tells_when_the_channel_is_in_use() {
    use crate::rx::Own as _;
    for m in BOTH {
        for how in 0..4 {
            let mut g = Gen::new(4);
            let f = [g.plain(300)];
            let start = 100_000;
            let mut x = vec![0; start];
            x.extend(send(&sending(m, how), &f));
            let end = trimmed(&x).len();
            x.resize(x.len() + 100_000, 0);
            let mut r = Receiver::new(&listening(m, how));
            let mut out = Vec::new();
            for (i, b) in x.as_chunks::<2048>().0.iter().enumerate() {
                let at = (i + 1) * 2048;
                // (without a signal FM's noise is as loud)
                let noise = |k| if (start..end + 500).contains(&(i * 2048 + k)) { 500 } else { 9000 };
                let b: Vec<i16> =
                    b.iter().enumerate().map(|(k, &x)| (x as i32 / 2 + g.noise(noise(k))) as i16).collect();
                r.block(&b, &mut out);
                if at < start || at > end + 6000 {
                    assert!(!r.busy(), "{m:?}, {how}: in use at {at}, sent {start} to {end}");
                } else if at > start + 9000 && at < end {
                    assert!(r.busy(), "{m:?}, {how}: not in use at {at}, sent {start} to {end}");
                }
            }
            assert_eq!(out.len(), 1, "{m:?}, {how}");
        }
    }
}

/// A bit turned over at a time, one in 65,536 has the right FCS by chance.
#[test]
fn a_recovered_frame_must_make_sense() {
    let address = |s: &str, end: u8| s.bytes().map(|c| c << 1).chain([0x60 | end]).collect::<Vec<u8>>();
    let frame = |a: &[(&str, u8)]| [a.iter().flat_map(|&(s, e)| address(s, e)).collect(), vec![3, 0xf0]].concat();
    assert!(sane(&frame(&[("M9PSY ", 0), ("G4ABC ", 1)])));
    assert!(sane(&frame(&[("CQ    ", 0), ("2E0ABC", 0), ("WIDE1 ", 1)])));
    for bad in [
        &[("M9PSY ", 1)][..],
        &[(" 9PSY ", 0), ("G4ABC ", 1)],
        &[("M9PSY ", 0), ("G4aBC ", 1)],
        &[("M9PSY ", 0), ("G4ABC ", 0)],
        &[("M9P/Y ", 0), ("G4ABC ", 1)],
        &[("M9PSY ", 0); 12],
    ] {
        assert!(!sane(&frame(bad)), "{bad:?}");
    }
    assert!(!sane(&[1]) && !sane(&[]));
}

/// The CRC, sent behind the frame, is wrong: the frame isn't given, though IL2P's own check found nothing.
#[test]
fn drops_il2p_with_a_wrong_crc() {
    let m = Modem::Ruh9600;
    let f = [Gen::new(1).plain(60)];
    let mut x = send(&sending(m, 2), &f);
    x.resize(x.len() + 4096, 0);
    assert_eq!(receive(&listening(m, 2), &x).len(), 1);
    let end = trimmed(&x).len();
    x[end - 32 * 5..end].iter_mut().for_each(|x| *x = -*x);
    assert_eq!(receive(&listening(m, 2), &x).len(), 0);
    assert_eq!(receive(&listening(m, 1), &x).len(), 1);
}

/// One frame several times within a block (43 ms) is taken for one, as the original does.
#[test]
fn gives_a_frame_once_in_a_block() {
    let f = unhex("9a72a0a6b240e08e688284864061ff");
    let mut x = send(&sending(Modem::Ruh9600, 0), &vec![f.clone(); 9]);
    x.resize(x.len() + 4096, 0);
    let heard = receive(&listening(Modem::Ruh9600, 0), &x);
    assert!(heard.iter().all(|h| h.data == f));
    assert_eq!(heard.len(), 4);
}
