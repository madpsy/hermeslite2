//! Windows: how an RSP is set to take in the spans the receivers need, ported step for step from ubersdr-skimmer's
//! `sdrplay::plan()` (`src/sdrplay.cpp`).
//!
//! An RSP gives one stream (an RSPduo one a tuner), centred where it is tuned, in one of three formats:
//!
//! - low IF: the ADC at 6 MS/s (14 bits), a 1.62 MHz IF, 2 MS/s out through a 1.536 MHz filter: no DC spike, 1.4
//!   MHz usable;
//! - 14 bits: 6 MS/s at zero IF through a 5 MHz filter, 4.8 MHz usable;
//! - 12 bits: 8 MS/s at zero IF through a 7 MHz filter, 6.5 MHz usable.
//!
//! The narrowest that holds the spans is taken. Never 10 or 8 bits (above 8 MS/s): too poor on these radios. Never
//! the API's own decimation either (as ubersdr-skimmer): its filter is a boxcar, or with `wideBandSignal` a boxcar
//! and a 108-tap FIR whose aliases are only 50 dB down, worse than this server's own filters on the full stream. A
//! zero-IF window's centre is put where no span has the DC spike (20 kHz clear), and where it can be, where no
//! span's mirror (2 x centre - f, some 50-60 dB down) falls on another's. Spans that fit none are refused. An
//! RSPduo in dual-tuner mode (both its tuners streaming) takes low IF only, on each tuner.
//!
//! One span ([`plan_model`]) too wide to keep the DC spike off it (wider than 2.38 MHz at 14 bits, 3.23 at 12) is
//! still taken, centred, the spike inside it at `dc_hz` (the API's DC correction takes most of it away): this
//! server's receivers are tuned anywhere in a span, as the skimmer's bands are not.

use crate::model::Model;

/// How the RSP is run for a window: the ADC's rate and bits, the IF and its filter, and what comes out.
#[derive(Debug, PartialEq)]
pub struct Format {
    /// "low IF", "14 bits", "12 bits".
    pub name: &'static str,
    /// The ADC's sample rate.
    pub fs: f64,
    /// The rate the API gives (after the low IF's down-conversion).
    pub rate: f64,
    /// The width the spans may take, centred.
    pub usable: f64,
    /// The IF filter (kHz, as `sdrplay_api_Bw_MHzT`).
    pub bw_khz: i32,
    /// The IF (kHz, as `sdrplay_api_If_kHzT`; 0 zero IF).
    pub if_khz: i32,
    pub bits: u8,
}

pub const LOW_IF: Format =
    Format { name: "low IF", fs: 6e6, rate: 2e6, usable: 1.4e6, bw_khz: 1536, if_khz: 1620, bits: 14 };
pub const WIDE14: Format =
    Format { name: "14 bits", fs: 6e6, rate: 6e6, usable: 4.8e6, bw_khz: 5000, if_khz: 0, bits: 14 };
pub const WIDE12: Format =
    Format { name: "12 bits", fs: 8e6, rate: 8e6, usable: 6.5e6, bw_khz: 7000, if_khz: 0, bits: 12 };
/// Low IF from an 8 MS/s ADC (2.048 MHz IF, 2 MS/s out): an RSPduo's tuner taken as a slave beside a master at 8
/// MS/s, which sets the ADC's rate for both.
pub const LOW_IF_8: Format =
    Format { name: "low IF", fs: 8e6, rate: 2e6, usable: 1.4e6, bw_khz: 1536, if_khz: 2048, bits: 12 };

/// Where a zero-IF window's DC spike stays clear of every span by, and each span's image of the others'.
pub const DC_GUARD_HZ: f64 = 20e3;
pub const IMAGE_GUARD_HZ: f64 = 10e3;

/// A span to take in, named for what is said of it ("20 m", "RX 2").
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub name: String,
    pub lo: f64,
    pub hi: f64,
}

impl Band {
    pub fn new(name: &str, lo: f64, hi: f64) -> Band {
        Band { name: name.into(), lo, hi }
    }
}

/// A window: where the RSP is tuned, the rate it gives there, what of it is usable, and where its DC spike is
/// (zero IF: the centre, kept off the spans it was planned for; low IF has none).
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub center_hz: f64,
    /// The exact output rate (the API's, from an exact ADC rate).
    pub rate: f64,
    pub usable_lo_hz: f64,
    pub usable_hi_hz: f64,
    pub dc_hz: Option<f64>,
    format: &'static Format,
}

impl Window {
    pub fn new(format: &'static Format, center_hz: f64) -> Window {
        Window {
            center_hz,
            rate: format.rate,
            usable_lo_hz: center_hz - format.usable / 2.0,
            usable_hi_hz: center_hz + format.usable / 2.0,
            dc_hz: if format.if_khz == 0 { Some(center_hz) } else { None },
            format,
        }
    }
    pub fn format(&self) -> &'static Format {
        self.format
    }
    /// Whether [lo, hi] lies within what is usable.
    pub fn covers(&self, lo: f64, hi: f64) -> bool {
        lo >= self.usable_lo_hz && hi <= self.usable_hi_hz
    }
    /// The same window, its format run from another ADC rate giving the same output (low IF at 8 MS/s for a slave).
    pub(crate) fn with_format(&self, format: &'static Format) -> Window {
        Window::new(format, self.center_hz)
    }
    pub fn is_low_if(&self) -> bool {
        self.format.if_khz != 0
    }
}

/// The spans' window, or why there is none.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub window: Option<Window>,
    /// "" when it fits.
    pub refused: String,
    /// Span images left falling on another span (zero IF), said.
    pub notes: Vec<String>,
}

fn overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    (a1.min(b1) - a0.max(b0)).max(0.0)
}

fn extent(bands: &[Band]) -> (f64, f64) {
    let mut lo = bands[0].lo;
    let mut hi = bands[0].hi;
    for b in bands {
        lo = lo.min(b.lo);
        hi = hi.max(b.hi);
    }
    (lo, hi)
}

/// A zero-IF window's centre for the spans: within reach of them all, its DC clear of each span, the spans' images
/// on each other's spans as little as can be, then as near their middle as can be; with the image overlap (Hz).
/// None if there is none.
fn place(bands: &[Band], f: &Format) -> Option<(f64, f64)> {
    let (lo, hi) = extent(bands);
    let a = ((hi - f.usable / 2.0) / 1e3).ceil() * 1e3;
    let z = ((lo + f.usable / 2.0) / 1e3).floor() * 1e3;
    let mid = (lo + hi) / 2.0;
    let mut best: Option<(f64, f64, f64)> = None; // centre, image, offset
    let mut c = a;
    while c <= z + 1.0 {
        let clear = bands.iter().all(|b| !(c > b.lo - DC_GUARD_HZ && c < b.hi + DC_GUARD_HZ));
        if clear {
            let mut img = 0.0;
            for b in bands {
                for o in bands {
                    img += overlap(2.0 * c - b.hi, 2.0 * c - b.lo, o.lo - IMAGE_GUARD_HZ, o.hi + IMAGE_GUARD_HZ);
                }
            }
            let off = (c - mid).abs();
            let better = match best {
                None => true,
                Some((_, bi, bo)) => img < bi - 1.0 || ((img - bi).abs() <= 1.0 && off < bo),
            };
            if better {
                best = Some((c, img, off));
            }
        }
        c += 1e3;
    }
    best.map(|(c, img, _)| (c, img))
}

fn short_name(n: &str) -> &str {
    n.strip_suffix(" m").filter(|s| !s.is_empty()).unwrap_or(n)
}

fn run_name(run: &[Band]) -> String {
    let metres = run.iter().all(|b| short_name(&b.name) != b.name);
    let mut s = String::new();
    for b in run {
        if !s.is_empty() {
            s += if metres { "+" } else { " + " };
        }
        s += if metres { short_name(&b.name) } else { &b.name };
    }
    if metres { s + " m" } else { s }
}

fn by_frequency(bands: &[Band]) -> Vec<Band> {
    let mut v = bands.to_vec();
    v.sort_by(|a, b| a.lo.total_cmp(&b.lo));
    v
}

/// The runs of the spans, in frequency order, that fit one window of `f`, each run as long as it can be.
pub fn runs(bands: &[Band], f: &Format) -> Vec<Vec<Band>> {
    let v = by_frequency(bands);
    let mut out = Vec::new();
    let mut last_end = 0;
    for i in 0..v.len() {
        let mut j = i;
        while j + 1 < v.len() {
            let run = &v[i..j + 2];
            if v[j + 1].hi - v[i].lo > f.usable || place(run, f).is_none() {
                break;
            }
            j += 1;
        }
        if j > i && j + 1 > last_end {
            out.push(v[i..=j].to_vec());
            last_end = j + 1;
        }
    }
    out
}

/// The same runs, named ("160+80+60 m").
pub fn groups(bands: &[Band], f: &Format) -> Vec<String> {
    runs(bands, f).iter().map(|r| run_name(r)).collect()
}

/// The spans' window: the narrowest format that holds them (dual: an RSPduo in dual-tuner mode, low IF only), or
/// refused, saying the groups of them that fit.
pub fn plan_spans(bands: &[Band], dual: bool) -> Plan {
    let mut p = Plan { window: None, refused: String::new(), notes: Vec::new() };
    if bands.is_empty() {
        p.refused = "no spans to receive".into();
        return p;
    }
    let (lo, hi) = extent(bands);
    let width = hi - lo;
    let v = by_frequency(bands);
    if width <= LOW_IF.usable {
        p.window = Some(Window::new(&LOW_IF, ((lo + hi) / 2.0).round()));
        return p;
    }
    if dual {
        p.refused = format!(
            "{}: {:.3}-{:.3} MHz, {:.2} MHz wide; in the RSPduo's dual-tuner mode each tuner takes {:.1} MHz: one \
             span a tuner, or one tuner alone (spans within {:.1} MHz at 14 bits, {:.1} MHz at 12)",
            run_name(&v),
            lo / 1e6,
            hi / 1e6,
            width / 1e6,
            LOW_IF.usable / 1e6,
            WIDE14.usable / 1e6,
            WIDE12.usable / 1e6
        );
        return p;
    }
    for f in [&WIDE14, &WIDE12] {
        if width > f.usable {
            continue;
        }
        if let Some((c, img)) = place(bands, f) {
            p.window = Some(Window::new(f, c));
            if img > 0.0 {
                for b in &v {
                    for o in &v {
                        let ov = overlap(2.0 * c - b.hi, 2.0 * c - b.lo, o.lo, o.hi);
                        if ov > 0.0 {
                            p.notes.push(format!(
                                "{}'s image (twice the centre, {:.3} MHz, less each frequency; 50-60 dB down) falls \
                                 on {:.1} kHz of {}",
                                b.name,
                                c / 1e6,
                                ov / 1e3,
                                o.name
                            ));
                        }
                    }
                }
            }
            return p;
        }
    }
    let g14 = groups(bands, &WIDE14);
    let g12 = groups(bands, &WIDE12);
    let mut fits = String::new();
    if !g14.is_empty() {
        fits += &format!("at 14 bits {}", g14.join(", "));
    }
    // Only the 12-bit groups that hold more than a 14-bit one does.
    let more: Vec<&String> = g12.iter().filter(|x| !g14.contains(x)).collect();
    if !more.is_empty() {
        fits += if fits.is_empty() { "at 12 bits " } else { "; at 12 bits " };
        fits += &more.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
    }
    p.refused = format!(
        "{}: {:.3}-{:.3} MHz, {:.2} MHz wide, more than one window of an RSP takes ({:.1} MHz at 14 bits, {:.1} MHz \
         at 12; never 10 or 8 bits). {}",
        run_name(&v),
        lo / 1e6,
        hi / 1e6,
        width / 1e6,
        WIDE14.usable / 1e6,
        WIDE12.usable / 1e6,
        if fits.is_empty() {
            "No two of them fit one: give it one of them (another RSP, or an RSPduo's other tuner, the others)"
                .to_string()
        } else {
            format!("Of these, one window holds {fits}; or any one span alone")
        }
    );
    p
}

/// The lowest frequency a model tunes to.
pub fn min_hz(m: Model) -> f64 {
    match m {
        Model::Rsp1a | Model::Rsp1b | Model::RspDx | Model::RspDxR2 => 1e3,
        _ => 10e3,
    }
}

/// The highest.
pub const MAX_HZ: f64 = 2e9;

/// The window for one span [lo_hz, hi_hz] on a model (dual: an RSPduo tuner beside its other one, in dual-tuner
/// mode): the narrowest format whose usable span covers it, its DC (zero IF) off the span; None if none does, or the
/// span is outside what the model tunes.
pub fn plan_model(m: Model, lo_hz: f64, hi_hz: f64, dual: bool) -> Option<Window> {
    if !(lo_hz.is_finite() && hi_hz.is_finite()) || hi_hz < lo_hz || lo_hz < min_hz(m) || hi_hz > MAX_HZ {
        return None;
    }
    if let Some(w) = plan_spans(&[Band::new("span", lo_hz, hi_hz)], dual).window {
        return Some(w);
    }
    if dual {
        return None;
    }
    // Centred on the span (to 1 kHz), the narrowest zero-IF format that holds it.
    let mid = ((lo_hz + hi_hz) / 2.0 / 1e3).round() * 1e3;
    [&WIDE14, &WIDE12].into_iter().map(|f| Window::new(f, mid)).find(|w| w.covers(lo_hz, hi_hz))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The skimmed spans (band_spans()) of 160 to 10 m, as ubersdr-skimmer's tests have them.
    fn hf() -> Vec<Band> {
        vec![
            Band::new("160 m", 1.798e6, 1.890e6),
            Band::new("80 m", 3.498e6, 3.570e6),
            Band::new("60 m", 5.256e6, 5.358e6),
            Band::new("40 m", 6.998e6, 7.093e6),
            Band::new("30 m", 10.098e6, 10.130e6),
            Band::new("20 m", 13.998e6, 14.105e6),
            Band::new("17 m", 18.066e6, 18.115e6),
            Band::new("15 m", 20.998e6, 21.155e6),
            Band::new("12 m", 24.888e6, 24.935e6),
            Band::new("10 m", 27.998e6, 28.305e6),
        ]
    }

    fn pick(names: &[&str]) -> Vec<Band> {
        let all = hf();
        names.iter().map(|n| all.iter().find(|b| b.name == *n).unwrap().clone()).collect()
    }

    #[test]
    fn one_band_is_low_if_groups_14_bits_else_12_never_wider() {
        let one = plan_spans(&pick(&["10 m"]), false);
        assert!(one.refused.is_empty());
        let w = one.window.unwrap();
        assert_eq!(w.format(), &LOW_IF);
        assert_eq!(w.center_hz, 28.1515e6);
        assert_eq!(w.rate, 2e6);
        assert_eq!(w.dc_hz, None);
        assert_eq!((w.usable_lo_hz, w.usable_hi_hz), (28.1515e6 - 0.7e6, 28.1515e6 + 0.7e6));

        let low_bands = pick(&["160 m", "80 m", "60 m"]);
        let low = plan_spans(&low_bands, false);
        assert!(low.refused.is_empty());
        let w = low.window.unwrap();
        assert_eq!(w.format(), &WIDE14);
        // Its DC clear of every span.
        for b in &low_bands {
            assert!(w.center_hz < b.lo - DC_GUARD_HZ || w.center_hz > b.hi + DC_GUARD_HZ, "{}", b.name);
        }
        assert_eq!(w.dc_hz, Some(w.center_hz));
        assert!(w.usable_lo_hz <= 1.798e6);
        assert!(w.usable_hi_hz >= 5.358e6);

        let four = plan_spans(&pick(&["160 m", "80 m", "60 m", "40 m"]), false);
        assert!(four.refused.is_empty());
        assert_eq!(four.window.unwrap().format(), &WIDE12);

        let all = plan_spans(&hf(), false);
        assert!(all.window.is_none());
        assert!(all.refused.contains("160+80+60+40+30+20+17+15+12+10 m"), "{}", all.refused);
        assert!(all.refused.contains("never 10 or 8 bits"));
        assert!(
            all.refused
                .contains("at 14 bits 160+80+60 m, 80+60+40 m, 40+30 m, 30+20 m, 20+17 m, 17+15 m, 15+12 m, 12+10 m")
        );
        assert!(all.refused.contains("at 12 bits 160+80+60+40 m, 60+40+30 m"));
        assert!(all.refused.contains("or any one span"));

        assert!(!plan_spans(&pick(&["17 m", "15 m", "12 m"]), false).refused.is_empty());
        assert!(!plan_spans(&pick(&["40 m", "30 m", "20 m"]), false).refused.is_empty());
    }

    #[test]
    fn a_zero_if_window_keeps_each_bands_image_off_the_others() {
        // 20 and 17 m: centred in the middle, 20 m's image would be on 17 m.
        let p = plan_spans(&pick(&["20 m", "17 m"]), false);
        assert!(p.refused.is_empty());
        assert!(p.notes.is_empty());
        let c = p.window.unwrap().center_hz;
        let (img_lo, img_hi) = (2.0 * c - 14.105e6, 2.0 * c - 13.998e6);
        assert!(img_hi < 18.066e6 || img_lo > 18.115e6);
    }

    #[test]
    fn an_image_that_cannot_be_kept_off_is_said() {
        // Three spans packed so that no centre keeps every image off the others.
        let b = vec![Band::new("a", 10.0e6, 10.6e6), Band::new("b", 11.0e6, 11.6e6), Band::new("c", 12.0e6, 12.6e6)];
        let p = plan_spans(&b, false);
        let w = p.window.unwrap();
        assert_eq!(w.format(), &WIDE14);
        assert!(!p.notes.is_empty());
        assert!(p.notes[0].contains("'s image (twice the centre"), "{:?}", p.notes);
    }

    #[test]
    fn dual_tuner_mode_is_low_if_only() {
        assert!(plan_spans(&pick(&["20 m"]), true).refused.is_empty());
        assert!(plan_spans(&pick(&["20 m", "17 m"]), true).refused.contains("dual-tuner mode"));
        assert!(plan_spans(&[], false).refused.contains("no spans"));
    }

    #[test]
    fn groups_name_bands_in_metres_and_others_in_full() {
        assert_eq!(groups(&pick(&["20 m", "17 m"]), &WIDE14), ["20+17 m"]);
        let b = vec![Band::new("RX 1", 14.0e6, 14.1e6), Band::new("RX 2", 15.0e6, 15.1e6)];
        assert_eq!(groups(&b, &WIDE14), ["RX 1 + RX 2"]);
        assert!(groups(&pick(&["160 m", "10 m"]), &WIDE12).is_empty());
    }

    #[test]
    fn one_span_takes_the_narrowest_window_that_covers_it() {
        // 14.000-14.350 MHz: low IF, centred, no DC.
        let w = plan_model(Model::RspDuo, 14.0e6, 14.35e6, false).unwrap();
        assert_eq!(w.format(), &LOW_IF);
        assert_eq!(w.center_hz, 14.175e6);
        assert!(w.covers(14.0e6, 14.35e6));
        // Exactly 1.4 MHz still low IF; a hertz more is zero IF, its DC off the span.
        assert_eq!(plan_model(Model::Rsp1a, 7.0e6, 8.4e6, false).unwrap().format(), &LOW_IF);
        let w = plan_model(Model::Rsp1a, 7.0e6, 8.400_001e6, false).unwrap();
        assert_eq!(w.format(), &WIDE14);
        let dc = w.dc_hz.unwrap();
        assert!(!(dc > 7.0e6 - DC_GUARD_HZ && dc < 8.400_001e6 + DC_GUARD_HZ));
        assert!(w.covers(7.0e6, 8.400_001e6));
        assert_eq!(w.rate, 6e6);
        // One span wider than half a 14-bit window (its DC must be off it): 12 bits.
        let w = plan_model(Model::RspDx, 7.0e6, 9.5e6, false).unwrap();
        assert_eq!(w.format(), &WIDE12);
        assert_eq!(w.rate, 8e6);
        // Too wide for its DC to be kept off it: centred, the DC inside it, the narrowest format that holds it.
        let w = plan_model(Model::RspDx, 7.0e6, 10.3e6, false).unwrap();
        assert_eq!((w.format(), w.center_hz, w.dc_hz), (&WIDE14, 8.65e6, Some(8.65e6)));
        let w = plan_model(Model::Rsp1a, 14.0e6, 18.2e6, false).unwrap();
        assert_eq!((w.format(), w.center_hz), (&WIDE14, 16.1e6));
        let w = plan_model(Model::Rsp1a, 14.0e6, 18.81e6, false).unwrap();
        assert_eq!((w.format(), w.center_hz), (&WIDE12, 16.405e6));
        assert!(w.covers(14.0e6, 18.81e6));
        assert!(plan_model(Model::Rsp1a, 14.0e6, 20.5e6, false).is_some());
        assert!(plan_model(Model::Rsp1a, 14.0e6, 20.501e6, false).is_none());
        // Dual-tuner mode: low IF or nothing.
        assert_eq!(plan_model(Model::RspDuo, 14.0e6, 14.35e6, true).unwrap().format(), &LOW_IF);
        assert!(plan_model(Model::RspDuo, 14.0e6, 15.5e6, true).is_none());
        // Out of range, or backwards.
        assert!(plan_model(Model::RspDuo, 5e3, 50e3, false).is_none());
        assert!(plan_model(Model::Rsp1a, 5e3, 50e3, false).is_some());
        assert!(plan_model(Model::Rsp1a, 1.99e9, 2.01e9, false).is_none());
        assert!(plan_model(Model::Rsp1a, 14.2e6, 14.1e6, false).is_none());
        assert!(plan_model(Model::Rsp1a, f64::NAN, 14.1e6, false).is_none());
        // A single frequency.
        let w = plan_model(Model::Rsp1a, 14.074e6, 14.074e6, false).unwrap();
        assert_eq!(w.center_hz, 14.074e6);
    }

    #[test]
    fn a_slaves_low_if_from_8_mss_gives_the_same_window() {
        let w = plan_model(Model::RspDuo, 7.0e6, 7.2e6, true).unwrap();
        let s = w.with_format(&LOW_IF_8);
        assert_eq!(
            (s.center_hz, s.rate, s.usable_lo_hz, s.usable_hi_hz),
            (w.center_hz, 2e6, w.usable_lo_hz, w.usable_hi_hz)
        );
        assert_eq!(s.format().fs, 8e6);
        assert_eq!(s.format().if_khz, 2048);
        assert!(s.is_low_if());
    }
}
