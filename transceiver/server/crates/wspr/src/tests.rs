use super::*;

/// Messages and their channel symbols as WSJT-X's wsprsim makes them (`wsprsim -c "<message>"`).
const VECTORS: &str = include_str!("wsprsim_vectors.txt");

#[test]
fn every_message_type_encodes_as_wsprsim_does() {
    for line in VECTORS.lines() {
        let (msg, want) = line.split_once('|').unwrap();
        let p = pack(msg).unwrap_or_else(|e| panic!("{msg}: {e}"));
        let got: String = symbols(&p.data).iter().map(|s| char::from(b'0' + s)).collect();
        assert_eq!(got, want, "{msg}");
    }
}

#[test]
fn the_kinds_and_what_goes_out() {
    let p = pack("  k1abc   fn42 37 ").unwrap();
    assert_eq!((p.kind, p.sent.as_str()), (1, "K1ABC FN42 37"));
    assert_eq!(pack("PJ4/K1ABC 37").unwrap().kind, 2);
    assert_eq!(pack("<PJ4/K1ABC> FK52UD 37").unwrap().kind, 3);
    // (the power to a level WSPR carries, as wqencode rounds it)
    assert_eq!(pack("K1ABC FN42 35").unwrap().sent, "K1ABC FN42 37");
    assert_eq!(pack("K1ABC FN42 99").unwrap().sent, "K1ABC FN42 60");
    assert_eq!(LEVELS.iter().map(|&d| level(d)).collect::<Vec<_>>(), LEVELS);
    for bad in [
        "",
        "K1ABC",
        "K1ABC FN42",
        "K1ABC ZZ42 37",
        "TOOLONGCALL FN42 37",
        "K1ABC FN42 x",
        "ABCDEF FN42 37",
        "<K1ABC> FN 37",
        "K1ABC/QRP/X 37",
    ] {
        assert!(pack(bad).is_err(), "{bad:?} packed");
    }
}

#[test]
fn the_hash_is_wsjtxs() {
    // (lookup3's own check value, before the 15-bit mask: hashlittle("Four score and seven years ago", 30, 0) =
    // 0x17770551)
    assert_eq!(nhash(b"Four score and seven years ago", 0), 0x17770551 & 32767);
}

#[test]
fn the_waveform_is_wsjtxs_modulator() {
    let s = symbols(&pack("K1ABC FN42 37").unwrap().data);
    let w = wave(&s, 1500.0, 12_000);
    assert_eq!(w.len(), SYMBOLS * NSPS);
    assert!((DURATION - 110.592).abs() < 1e-9);
    // Each symbol's tone where it should be: the phase advance over a symbol's middle.
    for (k, &sym) in s.iter().enumerate().step_by(17) {
        let mid = k * NSPS + NSPS / 2;
        let f = freq_at(&w, mid, 12_000.0);
        let want = 1500.0 + (sym as f64 - 1.5) * TONE_SPACING;
        assert!((f - want).abs() < 0.05, "symbol {k}: {f} Hz, want {want}");
    }
    // Continuous phase: no step anywhere bigger than the highest tone's.
    let max_step = std::f64::consts::TAU * (1500.0 + 1.5 * TONE_SPACING) / 12_000.0;
    for i in 1..w.len() - 600 {
        let d = (w[i] - w[i - 1]).abs() as f64;
        assert!(d <= max_step + 1e-4, "step {d} at {i}");
    }
    // The tail fades to nothing.
    assert!(w[w.len() - 1].abs() < 1e-3);
    // 48 kHz: four times the samples.
    assert_eq!(wave(&s, 1500.0, 48_000).len(), SYMBOLS * 32_768);
}

/// The frequency at sample `i` from the zero crossings over the 2,000 samples around it.
fn freq_at(w: &[f32], i: usize, rate: f64) -> f64 {
    let seg = &w[i - 1000..i + 1000];
    let ups: Vec<f64> = seg
        .windows(2)
        .enumerate()
        .filter(|(_, p)| p[0] < 0.0 && p[1] >= 0.0)
        .map(|(j, p)| j as f64 + (-p[0] / (p[1] - p[0])) as f64)
        .collect();
    (ups.len() - 1) as f64 * rate / (ups[ups.len() - 1] - ups[0])
}
