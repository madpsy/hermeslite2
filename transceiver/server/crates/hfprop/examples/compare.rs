//! For setting this crate against the reference program over many circuits: reads tests/reference.txt's circuits (all
//! before the |) and writes this crate's answers, in the file's order. `text` as the argument for the Recommendation's
//! own words.

use std::io::BufRead;

use hfprop::{Antenna, Circuit, Link, ManMade, Method, Month, Place};

fn main() {
    let method = if std::env::args().nth(1).as_deref() == Some("text") { Method::Text } else { Method::Program };
    let mut months: Vec<Month> = Vec::new();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let i: Vec<f64> = line.split('|').next().unwrap_or("").split_whitespace().flat_map(str::parse).collect();
        let [month, hour, r12, a, b, c, d, mhz, dbkw, bandwidth, wanted_snr, noise, long] = i[..] else { continue };
        let month = month as usize - 1;
        if !months.last().is_some_and(|m| m.month == month && m.r12 == r12) {
            months = vec![Month::new(month, r12)];
        }
        let circuit = Circuit::new(&months[0], Place::deg(a, b), Place::deg(c, d), long == 1.0, method);
        let man_made = [ManMade::City, ManMade::Residential, ManMade::Rural, ManMade::QuietRural][noise as usize];
        let (tx, rx) = (Antenna::Isotropic, Antenna::Isotropic);
        let link = Link { watts: 10f64.powf(dbkw / 10.0 + 3.0), tx, rx, man_made, bandwidth, wanted_snr };
        let h = circuit.hour(hour as usize + 1);
        let p = h.at(mhz, &link);
        let or_none = |x: Option<f64>| x.unwrap_or(-307.0);
        println!(
            "{} {} {} {} {} {} {} {} {} {} {}",
            h.muf,
            h.muf90,
            h.muf10,
            h.operational,
            or_none(p.field),
            or_none(p.power),
            p.noise.atmospheric.median,
            or_none(p.snr),
            p.snr_upper,
            p.snr_lower,
            p.reliability
        );
    }
}
