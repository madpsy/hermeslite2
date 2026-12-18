//! The transmitters' cost (V1, V2), with HL2_BENCH=1 (otherwise nothing): 20 s of speech encoded, as a share of one core in
//! real time. Run it optimised: `HL2_BENCH=1 cargo test --release -p rade --test bench -- --nocapture`.

#[test]
fn bench() {
    if std::env::var_os("HL2_BENCH").is_none() {
        return;
    }
    let speech: Vec<i16> = (0..20 * rade::SPEECH_RATE as usize)
        .map(|i| {
            let t = i as f32 / rade::SPEECH_RATE as f32;
            ((t * 2.0 * std::f32::consts::PI * 140.0).sin() * (t * 2.0 * std::f32::consts::PI * 3.0).sin() * 8000.0)
                as i16
        })
        .collect();
    for version in [rade::Version::V1, rade::Version::V2] {
        let mut tx = rade::Tx::new(version).unwrap();
        tx.set_callsign("M9PSY").unwrap();
        let mut out = Vec::with_capacity(speech.len());
        let t0 = std::time::Instant::now();
        for block in speech.chunks(320) {
            tx.push(block, &mut out);
        }
        tx.finish(&mut out);
        let secs = t0.elapsed().as_secs_f64();
        eprintln!(
            "RADE {version:?} transmitter: 20 s of speech in {:.3} s, {:.2} % of a core",
            secs,
            secs / 20.0 * 100.0
        );
    }
}
