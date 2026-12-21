//! The radio's signal scan on its way to a page: what the engine's scanner found (voice, AM, carriers, wideband noise
//! in what the DDCs cover), each with its S-meter reading.

use wire::pb;

/// The S-meter's reading for a level (dBm): S0..S9, S9+n.
pub fn s_label(dbm: f32) -> String {
    if dbm >= -73.0 {
        let plus = (dbm + 73.0).ceil() as i32;
        return if plus > 0 { format!("S9+{plus}") } else { "S9".into() };
    }
    format!("S{}", (((dbm + 127.0) / 6.0).ceil() as i32).clamp(0, 9))
}

/// A page's bands as it sent them (Hz on the air), the nonsensical ones left out, at most 64.
pub fn bands(b: &[pb::FreqRange]) -> Vec<(f64, f64)> {
    b.iter()
        .filter(|r| r.low_hz.is_finite() && r.high_hz.is_finite() && r.low_hz >= 0.0 && r.low_hz < r.high_hz)
        .take(64)
        .map(|r| (r.low_hz, r.high_hz))
        .collect()
}

/// The report for a page: voice (single sideband and AM) only within its bands (none: everywhere), as the scan looks
/// for it within every page's together.
pub fn to_pb(r: &engine::ScanReport, bands: &[(f64, f64)]) -> pb::SignalScan {
    use engine::sigscan::Kind;
    pb::SignalScan {
        signals: r
            .signals
            .iter()
            .filter(|s| {
                !s.kind.is_voice() || bands.is_empty() || bands.iter().any(|&(lo, hi)| (lo..=hi).contains(&s.hz))
            })
            .map(|s| pb::ScanSignal {
                id: s.id,
                kind: match s.kind {
                    Kind::Voice => pb::scan_signal::Kind::Voice,
                    Kind::Am => pb::scan_signal::Kind::Am,
                    Kind::Carrier => pb::scan_signal::Kind::Carrier,
                    Kind::Wideband => pb::scan_signal::Kind::Wideband,
                    Kind::Steady => pb::scan_signal::Kind::Steady,
                } as i32,
                hz: s.hz,
                raw_hz: s.raw_hz,
                usb: s.usb,
                width_hz: s.width_hz as f32,
                level_dbm: s.level_dbm,
                snr_db: s.snr_db,
                first_ms: s.first_ms,
                last_ms: s.last_ms,
                held_ms: s.held_ms.clamp(0, u32::MAX as i64) as u32,
                best_held_ms: s.best_held_ms.clamp(0, u32::MAX as i64) as u32,
                label: s_label(s.level_dbm),
            })
            .collect(),
        covered: r.covered.iter().map(|&(low_hz, high_hz)| pb::FreqRange { low_hz, high_hz }).collect(),
        now_ms: r.now_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s_labels() {
        assert_eq!(
            [-127.0, -121.0, -100.0, -73.0, -72.5, -60.0].map(s_label),
            ["S0", "S1", "S5", "S9", "S9+1", "S9+13"]
        );
    }

    #[test]
    fn a_report_on_the_wire() {
        let sig = |kind, hz: f64, held: i64| engine::sigscan::Signal {
            id: 7,
            kind,
            hz,
            raw_hz: hz + 12.0,
            usb: true,
            width_hz: 2600.0,
            level_dbm: -79.0,
            snr_db: 21.0,
            first_ms: 1000,
            last_ms: 9000,
            confirmed: true,
            held_ms: held,
            best_held_ms: held,
        };
        let r = engine::ScanReport {
            signals: vec![
                sig(engine::sigscan::Kind::Voice, 14_200_000.0, 0),
                sig(engine::sigscan::Kind::Carrier, 14_180_000.0, 8000),
            ],
            covered: vec![(13.9e6, 14.5e6)],
            now_ms: 9500,
        };
        let p = to_pb(&r, &[]);
        assert_eq!(p.signals.len(), 2);
        assert_eq!(p.signals[0].kind, pb::scan_signal::Kind::Voice as i32);
        assert_eq!(
            (p.signals[0].hz, p.signals[0].raw_hz, p.signals[0].label.as_str()),
            (14_200_000.0, 14_200_012.0, "S8")
        );
        assert_eq!((p.signals[1].kind, p.signals[1].best_held_ms), (pb::scan_signal::Kind::Carrier as i32, 8000));
        assert_eq!(p.covered, [pb::FreqRange { low_hz: 13.9e6, high_hz: 14.5e6 }]);
        assert_eq!(p.now_ms, 9500);
        // (a page's bands: voice outside them left out, QRM kept)
        let p = to_pb(&r, &[(7.0e6, 7.2e6)]);
        assert_eq!(p.signals.iter().map(|s| s.kind).collect::<Vec<_>>(), [pb::scan_signal::Kind::Carrier as i32]);
        assert_eq!(to_pb(&r, &[(14.0e6, 14.35e6)]).signals.len(), 2);
        assert_eq!(
            bands(&[
                pb::FreqRange { low_hz: 7.0e6, high_hz: 7.2e6 },
                pb::FreqRange { low_hz: 5.0, high_hz: 1.0 },
                pb::FreqRange { low_hz: f64::NAN, high_hz: 1.0 }
            ]),
            [(7.0e6, 7.2e6)]
        );
    }
}
