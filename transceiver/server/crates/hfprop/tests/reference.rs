//! This crate against the ITU's own program, and against nonsense.

use hfprop::{Antenna, Circuit, Link, ManMade, Method, Month, Place};

fn link(watts: f64, man_made: ManMade, bandwidth: f64, wanted_snr: f64) -> Link {
    Link { watts, tx: Antenna::Isotropic, rx: Antenna::Isotropic, man_made, bandwidth, wanted_snr }
}

/// Every circuit of a file: each figure's name, and how far from the program's it may be. How far each field was.
fn compare(file: &str, method: Method, allowed: &[(&str, f64)]) -> Vec<f64> {
    let mut months: Vec<Month> = Vec::new();
    let mut worst = vec![0.0f64; allowed.len()];
    let mut fields = Vec::new();
    for line in file.lines().filter(|l| !l.starts_with('#')) {
        let numbers = |s: &str| -> Vec<f64> { s.split_whitespace().map(|x| x.parse().unwrap()).collect() };
        let (asked, answer) = line.split_once('|').unwrap();
        let (i, wanted) = (numbers(asked), numbers(answer));
        let (month, r12) = (i[0] as usize - 1, i[2]);
        if !months.last().is_some_and(|m| m.month == month && m.r12 == r12) {
            months = vec![Month::new(month, r12)];
        }
        let circuit = Circuit::new(&months[0], Place::deg(i[3], i[4]), Place::deg(i[5], i[6]), i[12] == 1.0, method);
        let man_made = [ManMade::City, ManMade::Residential, ManMade::Rural, ManMade::QuietRural][i[11] as usize];
        let hour = circuit.hour(i[1] as usize + 1);
        let p = hour.at(i[7], &link(10f64.powf(i[8] / 10.0 + 3.0), man_made, i[9], i[10]));
        let none = -307.0;
        let ours = [
            circuit.route.km,
            hour.muf,
            hour.muf90,
            hour.muf10,
            hour.operational,
            p.field.unwrap_or(none),
            p.power.unwrap_or(none),
            p.noise.atmospheric.median,
            p.snr.unwrap_or(none),
            p.snr_upper,
            p.snr_lower,
            p.reliability,
        ];
        for (n, (name, most)) in allowed.iter().enumerate() {
            let off = (ours[n] - wanted[n]).abs();
            worst[n] = worst[n].max(off);
            assert!(off <= *most, "{name}: {} for {}, on {line}", ours[n], wanted[n]);
        }
        fields.push((ours[5] - wanted[5]).abs());
    }
    println!("{method:?}: {} circuits, at most off by {worst:.4?}", fields.len());
    assert!(fields.len() > 100);
    fields.sort_by(f64::total_cmp);
    fields
}

/// The program's answers, its departures from the text and all: short, medium and long circuits, over the poles and
/// the equator, near the antipode and the long way round, every month, few sunspots and many.
#[test]
fn agrees_with_the_itus_program() {
    let allowed = [
        ("km", 0.05),
        ("MUF", 0.002),
        ("MUF 90 %", 0.002),
        ("MUF 10 %", 0.002),
        ("operational MUF", 0.003),
        ("field", 0.02),
        ("power", 0.02),
        ("atmospheric noise", 0.001),
        ("SNR", 0.02),
        ("upper decile", 0.001),
        ("lower decile", 0.001),
        ("reliability", 0.03),
    ];
    compare(include_str!("reference.txt"), Method::Program, &allowed);
}

/// The same circuits by the text, against the program put right where it departs from it. (The sun is highest at noon
/// here, a rounded UTC hour's there: hundredths of a dB of absorption, more only on the lowest
/// bands where the sun is hardly up at noon.)
#[test]
fn agrees_with_the_text() {
    let allowed = [
        ("km", 0.05),
        ("MUF", 0.002),
        ("MUF 90 %", 0.002),
        ("MUF 10 %", 0.002),
        ("operational MUF", 0.003),
        ("field", 1.5),
        ("power", 1.5),
        ("atmospheric noise", 0.001),
        ("SNR", 1.5),
        ("upper decile", 0.001),
        ("lower decile", 0.001),
        ("reliability", 3.0),
    ];
    let fields = compare(include_str!("corrected.txt"), Method::Text, &allowed);
    let nearly_all = fields[fields.len() * 95 / 100];
    assert!(nearly_all < 0.05, "{nearly_all} dB");
}

/// Poles, the antipode, no distance at all, the date line, each hour, frequencies past both ends, absurd sunspot
/// numbers: always numbers, and a reliability of 0 to 100.
#[test]
fn never_anything_but_numbers() {
    let places = [
        (90.0, 0.0),
        (90.0, 123.0),
        (-90.0, 0.0),
        (89.999, 180.0),
        (0.0, 0.0),
        (0.0, 180.0),
        (0.0, -180.0),
        (0.0, 179.999),
        (51.5, -0.1),
        (-51.5, 179.9),
        (-51.5, 179.90001),
        (51.5, -0.1000001),
        (66.5, 25.0),
        (78.5, 291.0 - 360.0),
        (-78.5, 111.0),
    ];
    let mut seen = 0;
    for (month, r12) in [(0, 0.0), (5, 300.0), (11, 160.0), (8, -5.0), (3, f64::NAN)] {
        let maps = Month::new(month, r12);
        for a in places {
            for b in places {
                for (long, method) in [(false, Method::Text), (true, Method::Text), (false, Method::Program)] {
                    let circuit = Circuit::new(&maps, Place::deg(a.0, a.1), Place::deg(b.0, b.1), long, method);
                    assert!(circuit.route.km.is_finite() && circuit.route.bearing().is_finite());
                    for ut in [0, 6, 13, 23, 24, 1000] {
                        let hour = circuit.hour(ut);
                        let mufs = [hour.muf, hour.muf90, hour.muf10, hour.operational];
                        assert!(mufs.iter().all(|m| m.is_finite() && *m >= 0.0), "{a:?} {b:?} {ut} {mufs:?}");
                        for mhz in [1.6, 14.1, 30.0] {
                            for tx in [Antenna::Isotropic, Antenna::Wire(10.0), Antenna::Vertical] {
                                let link = Link { tx, ..link(100.0, ManMade::Residential, 2500.0, -21.0) };
                                let p = hour.at(mhz, &link);
                                let all = [p.field, p.power, p.snr].map(|x| x.unwrap_or(0.0));
                                let ok = all.iter().all(|x| x.is_finite())
                                    && p.snr_upper.is_finite()
                                    && p.snr_lower.is_finite()
                                    && (0.0..=100.0).contains(&p.reliability);
                                assert!(ok, "{a:?} {b:?} long {long} {ut} h {mhz} MHz: {p:?}");
                                seen += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(seen, 5 * 15 * 15 * 3 * 6 * 3 * 3);
}
