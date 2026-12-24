//! Against Decodium 1.0.1053's own encodeFt2 and generateFt2Wave: messages of every type (tests/data/messages.txt), and
//! sampled values of four transmissions at 12 and 48 kHz (tests/data/waves.txt; set FT2_WAVE_DIR to a directory of
//! whole ones, w<n>_<rate>.f32, for every sample).
//!
//! A message's line: `msg|sent|i3|n3|bits|tones`, bits as 20 hex digits (77 bits and three zeros), tones as the
//! FNV-1a 64 hash of their digits; `-` where the reference refuses it. A wave's: `rate|f0|msg|length|i:value ...`.
//! Left out: text that's no proper message, where the two guess differently (a report over 49 dB, a locator after free
//! text), and CQ CALL/R, which goes as WSJT-X sends it (a standard message, its R bit set; the reference: as a compound
//! call's).

use ft::Packer;

const BAD: &str = "*** bad message ***";

fn fnv(s: impl Iterator<Item = u8>) -> u64 {
    s.fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

#[test]
fn messages_bits_and_tones() {
    let (mut sent, mut refused) = (0, 0);
    for line in include_str!("data/messages.txt").lines() {
        let f: Vec<&str> = line.split('|').collect();
        let p = ft2::pack(&mut Packer::new(), f[0]);
        if f[1] == BAD {
            assert!(p.is_err(), "{line}");
            refused += 1;
            continue;
        }
        let p = p.unwrap_or_else(|e| panic!("{line}: {e}"));
        let bits = p.bits.iter().fold(0u128, |v, &b| v << 1 | b as u128) << 3;
        assert_eq!((p.sent.as_str(), format!("{bits:020x}").as_str()), (f[1], f[4]), "{line}");
        assert_eq!((p.i3.to_string(), p.n3.to_string()), (f[2].into(), f[3].into()), "{line}");
        assert_eq!(format!("{:016x}", fnv(ft2::tones(&p.bits).iter().map(|t| b'0' + t))), f[5], "{line}");
        sent += 1;
    }
    assert!(sent > 1_600 && refused > 40, "{sent} sent, {refused} refused");
}

/// The lines of waves.txt: rate, f0, message, and the rest.
fn waves() -> Vec<(u32, f32, &'static str, usize, &'static str)> {
    let line = |l: &'static str| {
        let f: Vec<&str> = l.split('|').collect();
        (f[0].parse().unwrap(), f[1].parse().unwrap(), f[2], f[3].parse().unwrap(), f[4])
    };
    include_str!("data/waves.txt").lines().map(line).collect()
}

fn wave(msg: &str, f0: f32, rate: u32) -> Vec<f32> {
    ft2::wave(&ft2::tones(&ft2::pack(&mut Packer::new(), msg).unwrap().bits), f0, rate)
}

/// Agreement with the reference (its pulse is in double precision, ours in single).
const TOL: f32 = 2e-6;

#[test]
fn sampled_waveforms() {
    let mut n = 0;
    for (rate, f0, msg, len, values) in waves() {
        let w = wave(msg, f0, rate);
        assert_eq!(w.len(), len);
        for iv in values.split(' ') {
            let (i, v) = iv.split_once(':').unwrap();
            let (i, v): (usize, f32) = (i.parse().unwrap(), v.parse().unwrap());
            assert!((w[i] - v).abs() < TOL, "{rate} {msg:?} [{i}]: {} (reference {v})", w[i]);
            n += 1;
        }
    }
    assert!(n > 2_000);
}

#[test]
fn whole_waveforms() {
    let Ok(dir) = std::env::var("FT2_WAVE_DIR") else { return };
    for (k, (rate, f0, msg, ..)) in waves().into_iter().enumerate() {
        let bytes = std::fs::read(format!("{dir}/w{}_{rate}.f32", k / 2)).unwrap();
        let r: Vec<f32> = bytes.chunks(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
        let w = wave(msg, f0, rate);
        assert_eq!(w.len(), r.len());
        let max = w.iter().zip(&r).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        let same = w.iter().zip(&r).filter(|(a, b)| a == b).count();
        eprintln!("{rate} {msg:?}: max error {max:.2e}, {:.1}% bit-equal", 100.0 * same as f64 / w.len() as f64);
        assert!(max < TOL);
    }
}

#[test]
fn its_numbers() {
    assert_eq!((ft2::NSPS, ft2::SYMBOLS), (288, 103));
    assert_eq!((ft2::samples_per_symbol(12_000), ft2::samples_per_symbol(48_000)), (Some(288), Some(1_152)));
    assert_eq!((ft2::samples_per_symbol(44_100), ft2::samples_per_symbol(12_001)), (None, None));
    assert_eq!(wave("CQ K1ABC FN42", 1_500.0, 48_000).len() as f32 / 48_000.0, ft2::DURATION);
    // It has to fit its period, with room for the other end's decoder
    assert!((ft2::START + ft2::DURATION - 2.82).abs() < 1e-6 && ft2::PERIOD == 3.75);
}

#[test]
fn a_constant_envelope_between_the_ramps() {
    let w = wave("CQ K1ABC FN42", 1_500.0, 48_000);
    let n = 1_152;
    let power = |s: &[f32]| s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32;
    assert!(w[n..w.len() - n].chunks_exact(n).all(|s| (power(s) - 0.5).abs() < 0.005));
    assert!((power(&w[..n]) - 0.1875).abs() < 0.01 && (power(&w[w.len() - n..]) - 0.1875).abs() < 0.01);
    assert!(w[0] == 0.0 && w[w.len() - 1].abs() < 1e-3);
}
