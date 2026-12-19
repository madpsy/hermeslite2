//! The EQ on the wire, receive and transmit alike.

use dsp::eq::{self, EqBand, EqKind};
use wire::pb;

pub fn to_pb(b: &[EqBand]) -> Vec<pb::EqBandSetting> {
    b.iter()
        .map(|b| pb::EqBandSetting {
            freq_hz: b.freq,
            gain_db: b.gain_db,
            q: b.q,
            kind: match b.kind {
                EqKind::Peak => pb::EqKind::EqPeak,
                EqKind::LowShelf => pb::EqKind::EqLowShelf,
                EqKind::HighShelf => pb::EqKind::EqHighShelf,
            } as i32,
        })
        .collect()
}

/// What a client sent, as it will run: parametric, at most ten bands within limits; graphic, the ten faders (by
/// position) as peaks at the graphic centres.
pub fn from_pb(b: &[pb::EqBandSetting], graphic: bool) -> Vec<EqBand> {
    if graphic {
        return faders(&b.iter().map(|x| x.gain_db).collect::<Vec<_>>());
    }
    let bands: Vec<EqBand> = b
        .iter()
        .map(|x| EqBand {
            kind: match pb::EqKind::try_from(x.kind).unwrap_or(pb::EqKind::EqPeak) {
                pb::EqKind::EqLowShelf => EqKind::LowShelf,
                pb::EqKind::EqHighShelf => EqKind::HighShelf,
                pb::EqKind::EqPeak => EqKind::Peak,
            },
            freq: x.freq_hz,
            gain_db: x.gain_db,
            q: x.q,
        })
        .collect();
    eq::clamp_bands(&bands)
}

/// Ten graphic faders as bands (missing ones flat).
pub fn faders(gains: &[f32]) -> Vec<EqBand> {
    eq::GRAPHIC_HZ
        .iter()
        .enumerate()
        .map(|(i, &f)| EqBand::peak(f, gains.get(i).copied().unwrap_or(0.0), eq::GRAPHIC_Q).clamped())
        .collect()
}

/// Bands for the other mode, when the client switches without sending any: graphic gets faders reading what the
/// parametric curve did at each centre (to the half dB); parametric starts flat.
pub fn convert(bands: &[EqBand], to_graphic: bool) -> Vec<EqBand> {
    if to_graphic {
        let mut e = eq::ParamEq::new(48e3, 1);
        e.set(true, bands);
        faders(&eq::GRAPHIC_HZ.iter().map(|&f| (e.response_db(f) * 2.0).round() / 2.0).collect::<Vec<_>>())
    } else {
        eq::parametric_flat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_limits() {
        let b = eq::parametric_flat();
        assert_eq!(from_pb(&to_pb(&b), false), b);
        let wild =
            vec![
                pb::EqBandSetting { freq_hz: 50_000.0, gain_db: -40.0, q: 0.0, kind: pb::EqKind::EqHighShelf as i32 };
                12
            ];
        let c = from_pb(&wild, false);
        assert_eq!(c.len(), 10);
        assert_eq!(c[0], EqBand::high_shelf(12_000.0, -18.0, 0.3));
    }

    #[test]
    fn graphic_takes_faders_by_position() {
        let g = from_pb(
            &[
                pb::EqBandSetting { gain_db: 6.0, freq_hz: 9.0, ..Default::default() },
                pb::EqBandSetting { gain_db: 30.0, ..Default::default() },
            ],
            true,
        );
        assert_eq!(g.len(), 10);
        assert_eq!((g[0].freq, g[0].gain_db), (63.0, 6.0));
        assert_eq!(g[1].gain_db, 18.0);
        assert!(g[2..].iter().all(|b| b.gain_db == 0.0));
    }

    #[test]
    fn switching_mode_keeps_the_sound() {
        let mut b = eq::parametric_flat();
        b[3].gain_db = 6.0; // 1.5 kHz
        let g = convert(&b, true);
        assert_eq!(g.len(), 10);
        let at_1600 = g[6].gain_db;
        assert!((4.0..=6.5).contains(&at_1600), "{at_1600}");
        assert!(g[0].gain_db.abs() < 0.6);
        assert_eq!(convert(&g, false), eq::parametric_flat());
    }
}
