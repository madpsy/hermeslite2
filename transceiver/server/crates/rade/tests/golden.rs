//! The transmitter against the pinned library as its own build makes it (tests/data/, from `vendor/update.sh vectors`,
//! tests/reference.cpp and reference_v2.cpp, on a Mac with Apple silicon): the same speech must give the same modem
//! frames and end-of-over frame, and the same callsign the same end-of-over bits (V1) or data symbols (V2).
//!
//! - On a Mac with Apple silicon, as the vectors were made, the samples must be the same bits: the same C, the same
//!   compiler, the same NEON kernels, nothing fused (build.rs and the reference both say -ffp-contract=off).
//! - On other 64-bit ARM (the Pi; gcc and glibc) the C library's maths functions round a last bit differently here and
//!   there: every frame within 120 dB of the reference's (about 145 dB, float rounding).
//! - On x86 Opus's kernels for the networks approximate tanh and the sigmoid differently from its NEON ones: each modem
//!   frame within 20 dB of the reference's and their mean within 40 dB (about 50 dB is usual; a frame where a pitch
//!   decision tips the other way comes nearer 26), the end-of-over frame (no network) within 100 dB.

const SPEECH: &[u8] = include_bytes!("data/speech.s16");
const MODEM: &[u8] = include_bytes!("data/modem.f32");
const EOO_BITS: &[u8] = include_bytes!("data/eoo_bits.f32");
const MODEM_V2: &[u8] = include_bytes!("data/modem_v2.f32");
const TEXT_V2: &[u8] = include_bytes!("data/text_v2.f32");

fn f32s(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

/// How near `got` is to `want`: want's power over the difference's, in dB.
fn snr(got: &[f32], want: &[f32]) -> f32 {
    let e: f32 = got.iter().zip(want).map(|(a, b)| (a - b) * (a - b)).sum();
    let p: f32 = want.iter().map(|b| b * b).sum();
    10.0 * (p / e.max(1e-30)).log10()
}

/// The speech, through a transmitter of `version` streaming or carrying K6AQ, compared with `want` as the file's head
/// says.
fn compare(version: rade::Version, want: &[u8]) {
    let speech: Vec<i16> = SPEECH
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    let want = f32s(want);
    let mut tx = rade::Tx::new(version).unwrap();
    tx.set_callsign("K6AQ").unwrap();
    let mut out = Vec::new();
    // In uneven pieces, as audio arrives.
    for piece in speech.chunks(333) {
        tx.push(piece, &mut out);
    }
    assert_eq!(tx.pending(), 0);
    let frames = out.len();
    tx.eoo(&mut out);
    let got: Vec<f32> = out.iter().flat_map(|s| [s[0], s[1]]).collect();
    assert_eq!(got.len(), want.len());
    assert_eq!(frames % tx.frame_len(), 0);

    if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
        let first = got.iter().zip(&want).position(|(a, b)| a.to_bits() != b.to_bits());
        assert_eq!(first, None, "first differing value at {first:?}");
        return;
    }
    let (gf, ge) = got.split_at(2 * frames);
    let (wf, we) = want.split_at(2 * frames);
    let n = 2 * tx.frame_len();
    let per: Vec<f32> = gf.chunks(n).zip(wf.chunks(n)).map(|(g, w)| snr(g, w)).collect();
    let mean = per.iter().sum::<f32>() / per.len() as f32;
    let worst = per.iter().cloned().fold(f32::INFINITY, f32::min);
    eprintln!(
        "{version:?} modem frames: mean {mean:.1} dB, worst {worst:.1} dB; end of over {:.1} dB",
        snr(ge, we)
    );
    if cfg!(target_arch = "aarch64") {
        assert!(worst > 120.0, "frames {per:?}");
    } else {
        assert!(worst > 20.0 && mean > 40.0, "frames {per:?}");
    }
    // (V1's end of over is its pilots alone: exact everywhere. V2's goes through the transmit filter, whose memory
    // holds the last frame: off aarch64 it carries the frames' differences, measured 62.7 dB on x86_64)
    if version == rade::Version::V2 && !cfg!(target_arch = "aarch64") {
        assert!(snr(ge, we) > 40.0);
    } else {
        assert!(snr(ge, we) > 100.0);
    }
}

#[test]
fn modem_matches_reference() {
    compare(rade::Version::V1, MODEM);
}

#[test]
fn v2_modem_matches_reference() {
    compare(rade::Version::V2, MODEM_V2);
}

#[test]
fn v2_callsign_symbols_match_reference() {
    let tx = rade::Tx::new(rade::Version::V2).unwrap();
    assert_eq!(tx.callsign_symbols("ve3/kg6aov/mm", 224).unwrap(), f32s(TEXT_V2));
}

#[test]
fn callsign_bits_match_reference() {
    let mut tx = rade::Tx::new(rade::Version::V1).unwrap();
    assert_eq!(tx.callsign_bits("k6aq").unwrap(), f32s(EOO_BITS));
}
