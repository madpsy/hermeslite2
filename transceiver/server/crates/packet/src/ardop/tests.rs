use super::*;
use crate::rx::Own as _;
use crate::tests::special::{SPECIAL, follow, frames, late, on_air, receive, rubbish, send, trimmed};
use crate::tests::{Gen, hashes};
use crate::{Modem, rx, tx};

fn sending(mode: usize) -> tx::Settings {
    tx::Settings { ardop_mode: mode as u8, ..tx::Settings::new(Modem::Ardop) }
}

fn listening() -> rx::Settings {
    rx::Settings::new(Modem::Ardop)
}

/// Every sample as the original's, in the modes it sends right, but for the first 2048, which it wipes itself: it lays
/// its first block out for two channels in the buffer the frame is in. (So its leader is 130 ms long, not 300.)
#[test]
fn sends_the_original_samples() {
    let mut n = 0;
    for (mode, len, want) in hashes(SPECIAL, "ardop-tx") {
        let f = Gen::new((mode * 10_000 + len) as u64).plain(len);
        let mut g = Gen::new(0);
        g.shorts(trimmed(&send(&sending(mode), &[f])[2048..]).iter().copied());
        assert_eq!(g.digest(), want, "mode {mode}, {len} bytes");
        n += 1;
    }
    assert_eq!(n, 28);
}

fn noisy(mode: usize) -> (Vec<Vec<u8>>, Vec<i16>) {
    let mut g = Gen::new(1000 + mode as u64);
    let frames: Vec<_> = (0..4).map(|i| g.plain(20 + 17 * i)).collect();
    let noise = if matches!(mode, 0 | 1 | 5) { 900 } else { 60 };
    let x = on_air(&sending(mode), &frames, noise, &mut g);
    (frames, x)
}

/// With the original's faults: how things stand after every block, and the frames where it has them, in all modes but
/// the one it can't receive.
#[test]
fn receives_as_the_original() {
    let stages: Vec<_> = hashes(SPECIAL, "ardop-stages").collect();
    let mut n = 0;
    for (mode, count, want) in hashes(SPECIAL, "ardop-rx") {
        let mut r = Receiver::new(&listening());
        r.as_original = true;
        let (got, heard, stage) = follow(r, 512, &noisy(mode).1, Receiver::stage);
        assert_eq!((got.len(), heard), (count, want), "mode {mode}");
        assert!(stages.contains(&(mode, 0, stage)), "mode {mode}'s stages");
        n += 1;
    }
    assert_eq!((n, stages.len()), (12, 12));
}

#[test]
fn receives_what_it_sends() {
    for mode in 0..13 {
        let (sent, x) = noisy(mode);
        let heard = receive(&listening(), &x);
        assert!(heard.iter().all(|h| h.how == "ARDOP"));
        assert_eq!(frames(heard), sent, "mode {mode}");
    }
}

/// The shortest and the longest frame, and some between, in every mode; one byte more is refused. The original dies of
/// more than a block's worth on a carrier, and its receiver has no room for the longest.
#[test]
fn carries_every_length() {
    for (mode, m) in MODES.iter().enumerate() {
        let most = longest(m.carriers);
        assert_eq!(most, [202, 202, 404, 404, 404, 404, 808, 808, 808, 808, 1023, 1023, 1023][mode]);
        for len in [15, 16, 17, most / 3 + mode, most - 1, most] {
            let f = [Gen::new(len as u64).plain(len)];
            let mut x = send(&sending(mode), &f);
            x.resize(x.len() + 2048, 0);
            assert_eq!(frames(receive(&listening(), &x)), f, "mode {mode}, {len} bytes");
        }
        let e = tx::Transmitter::new(sending(mode)).push(&vec![0x82; most + 1]).unwrap_err();
        assert!(e.contains(&most.to_string()), "{e}");
    }
}

/// Several in one transmission: each has a leader of its own.
#[test]
fn receives_frames_back_to_back() {
    for mode in [1, 3, 9, 12] {
        let mut g = Gen::new(5);
        let sent: Vec<_> = (0..4).map(|i| g.plain(30 + 20 * i)).collect();
        let mut x = send(&sending(mode), &sent);
        x.resize(x.len() + 2048, 0);
        assert_eq!(frames(receive(&listening(), &x)), sent, "mode {mode}");
        late(&sending(mode));
        late(&tx::Settings { txtail_ms: 0, ..sending(mode) });
        late(&tx::Settings { txtail_ms: 400, ..sending(mode) });
    }
}

/// TXDELAY is the leader's length, and TXTAIL silence, no less than the original's.
#[test]
fn takes_txdelay_and_txtail() {
    let f = [Gen::new(1).plain(30)];
    let with = |txdelay_ms, txtail_ms| send(&tx::Settings { txdelay_ms, txtail_ms, ..sending(5) }, &f);
    let length = |x: &[i16]| trimmed(x).len();
    let least = length(&with(0, 0));
    assert_eq!(length(&with(300, 0)), least);
    assert_eq!(length(&with(700, 0)), least + 400 * 12);
    assert_eq!(length(&with(u16::MAX, 0)), least + 700 * 12);
    let tail = |x: &[i16]| x.len() - trimmed(x).len();
    assert!((6000..6100).contains(&tail(&with(0, 500))), "{}", tail(&with(0, 500)));
    for delay in [0, 990, 5000] {
        let x = [&[0; 700][..], &with(delay, 500)].concat();
        assert_eq!(receive(&listening(), &x).len(), 1, "{delay} ms");
    }
}

/// Moves a signal by so many Hz: a Hilbert transformer and a mixer.
fn tuned(x: &[i16], hz: f64) -> Vec<i16> {
    use std::f64::consts::{PI, TAU};
    let hilbert: Vec<(isize, f64)> = (-49..=49)
        .step_by(2)
        .map(|k| (k, 2.0 / (PI * k as f64) * (0.54 + 0.46 * (TAU * k as f64 / 101.0).cos())))
        .collect();
    let at = |i: usize, k: isize| i.checked_add_signed(-k).and_then(|j| x.get(j)).map_or(0.0, |&x| x as f64);
    (0..x.len())
        .map(|i| {
            let q: f64 = hilbert.iter().map(|&(k, h)| h * at(i, k)).sum();
            let phase = TAU * (hz * i as f64 / 12000.0).fract();
            (x[i] as f64 * phase.cos() - q * phase.sin()) as i16
        })
        .collect()
}

/// The original loses a station 15 to 40 Hz off its frequency, and any over 60 Hz.
#[test]
fn receives_a_station_off_its_frequency() {
    for mode in [1, 5, 10] {
        let (sent, x) = noisy(mode);
        for hz in [-100.0, -72.0, -25.0, 13.0, 25.0, 31.0, 50.0, 99.0] {
            assert_eq!(frames(receive(&listening(), &tuned(&x, hz))), sent, "mode {mode}, {hz} Hz");
        }
    }
}

/// The original hears nothing below about -45 dBFS.
#[test]
fn receives_weak_and_overdriven_audio() {
    for mode in [1, 2, 9] {
        let mut g = Gen::new(9);
        let sent: Vec<_> = (0..3).map(|i| g.plain(20 + 10 * i)).collect();
        let x = on_air(&sending(mode), &sent, 0, &mut g);
        for (over, by) in [(6, 1), (1, 1), (1, 30), (1, 300), (1, 1000)] {
            let x: Vec<i16> = x.iter().map(|&x| (x as i32 * over / by).clamp(-32768, 32767) as i16).collect();
            assert_eq!(frames(receive(&listening(), &x)), sent, "mode {mode}, {over}/{by}");
        }
    }
}

/// A header may say anything: 64 modes, up to 1023 bytes, more than a block holds.
#[test]
fn a_wrong_header_does_no_harm() {
    let mut g = Gen::new(3);
    let good = [g.plain(40)];
    for mode in 0..64u8 {
        for len in [0, 1, 14, 203, 700, 1023] {
            let mut x = super::tx::with_header([mode << 2 | (len >> 8) as u8, len as u8]);
            // (what it could be waiting for)
            let wait = match MODES.get(mode as usize) {
                Some(m) if block_len(share(len, m.carriers)) <= 255 => 1100 * SHORTEST,
                _ => 0,
            };
            x.resize(x.len() + 3000 + wait, 0);
            x.extend(send(&sending(5), &good));
            x.resize(x.len() + 2048, 0);
            x.iter_mut().for_each(|x| *x = (*x as i32 / 2 + g.below(9) as i32) as i16);
            assert_eq!(frames(receive(&listening(), &x)), good, "mode {mode}, {len} bytes");
        }
    }
}

/// A 100 Bd symbol's samples.
const SHORTEST: usize = 120;

#[test]
fn rubbish_does_no_harm() {
    rubbish(&listening());
}

/// Two at once, a block here and a block there.
#[test]
fn receivers_are_independent() {
    let (a, b) = (noisy(2), noisy(9));
    let mut r = [Receiver::new(&listening()), Receiver::new(&listening())];
    let mut out = [Vec::new(), Vec::new()];
    for i in 0..a.1.len().max(b.1.len()) / 512 {
        for (k, x) in [&a.1, &b.1].into_iter().enumerate() {
            if let Some(x) = x.as_chunks::<512>().0.get(i) {
                r[k].block(x, &mut out[k]);
            }
        }
    }
    assert_eq!(out.map(|o| o.into_iter().map(|f| f.0).collect::<Vec<_>>()), [a.0, b.0]);
}

/// The channel is in use while a frame is sent and for 0.3 s at most behind it, not in noise.
#[test]
fn tells_when_the_channel_is_in_use() {
    for mode in 0..13 {
        let mut g = Gen::new(4);
        let f = [g.plain(100)];
        let start = 24_000;
        let mut x = vec![0; start];
        x.extend(send(&sending(mode), &f));
        let end = trimmed(&x).len();
        x.resize(x.len() + 24_000, 0);
        let mut r = Receiver::new(&listening());
        let mut out = Vec::new();
        for (i, b) in x.as_chunks::<512>().0.iter().enumerate() {
            let b: Vec<i16> = b.iter().map(|&x| (x as i32 / 4 + g.noise(300)) as i16).collect();
            r.block(&b, &mut out);
            let at = (i + 1) * 512;
            if at < start || at > end + 3600 {
                assert!(!r.busy(), "mode {mode}: in use at {at}, sent {start} to {end}");
            } else if at > start + 4800 && at < end {
                assert!(r.busy(), "mode {mode}: not in use at {at}, sent {start} to {end}");
            }
        }
        assert_eq!(out.len(), 1, "mode {mode}");
    }
    // nor in noise with any threshold
    for dcd_threshold in [0, 10, 39, 41, 1000, u16::MAX] {
        let (mut g, mut out) = (Gen::new(4), Vec::new());
        let mut r = Receiver::new(&rx::Settings { dcd_threshold, ..listening() });
        let busy = (0..1000).filter(|_| {
            r.block(&std::array::from_fn::<_, 512, _>(|_| g.noise(300) as i16), &mut out);
            r.busy()
        });
        assert!(busy.count() < 30, "{dcd_threshold}");
    }
}

/// The check bytes put right as many errors as they can.
#[test]
fn reed_solomon_puts_errors_right() {
    let mut g = Gen::new(6);
    for check in [2, 4, 10, 32, 50] {
        for size in [3, 40, 255 - check] {
            for errors in 0..=check / 2 {
                let mut b = g.bytes(size);
                let mut p = vec![0; check];
                rs::encode(&b, &mut p);
                b.extend(p);
                let sent = b.clone();
                g.damage(&mut b, errors);
                assert!(rs::decode(&mut b, check).is_some(), "{size}+{check}, {errors}");
                assert_eq!(b, sent, "{size}+{check}, {errors}");
            }
            for _ in 0..50 {
                let mut b = g.bytes(size + check);
                let _ = rs::decode(&mut b, check);
            }
        }
    }
}

/// Where one symbol ends and the next begins, in thousandths of a radian: the original's limits.
#[test]
fn turns_become_the_right_bits() {
    let quarters = [(-3142, 2), (-2356, 2), (-2355, 3), (-786, 3), (-785, 0), (785, 0), (786, 1), (2355, 1), (2356, 2)];
    for (turn, bits) in quarters {
        assert_eq!(super::rx::quarter(turn), bits, "{turn}");
    }
    let eighths = [
        [(-3142, 4), (-2752, 4), (-2751, 5), (-1966, 5), (-1965, 6), (-1179, 6), (-1178, 7), (-393, 7), (-392, 0)],
        [(392, 0), (393, 1), (1178, 1), (1179, 2), (1964, 2), (1965, 3), (2750, 3), (2751, 4), (3142, 4)],
    ];
    for (turn, bits) in eighths.concat() {
        assert_eq!(super::rx::eighth(turn), bits, "{turn}");
    }
}
