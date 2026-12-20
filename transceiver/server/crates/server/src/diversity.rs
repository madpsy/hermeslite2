//! Diversity in a session: a receiver on the page's radio (A) combined with a second HL2 on the same clock (B). The
//! session takes B as A's partner (station::take_partner: receive only, released with A), puts a tap receiver on
//! B's slice, and sets A's receiver's `DivSpec`; the two engines meet in the `DivLink` (see engine::receivers::div).
//! Here: which radio is the partner, whether the two clocks are locked as they should be, the slice both sides
//! use, the settings from the page's, and the state back to it.
//!
//! A receiver on an RSPduo's tuner takes the same device's other tuner as B: a tap receiver on that tuner, the two
//! on its one clock and lined up by the sample count they share (no pairing, no wiring, no clock to check).

use engine::{DivLink, DivSpec, Engine, ReceiverSpec};
use hl2::clock::RefIn;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wire::pb;

/// How often the coarse K (tick_B − tick_A from the two radios' clocks) is worked out again.
const COARSE_EVERY: Duration = Duration::from_secs(2);

/// Where the partner stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Partner {
    None,
    Starting,
    Running,
    Unavailable,
}

impl Partner {
    pub fn to_pb(self) -> pb::DivPartnerState {
        match self {
            Partner::None => pb::DivPartnerState::DivPartnerNone,
            Partner::Starting => pb::DivPartnerState::DivPartnerStarting,
            Partner::Running => pb::DivPartnerState::DivPartnerRunning,
            Partner::Unavailable => pb::DivPartnerState::DivPartnerUnavailable,
        }
    }
}

/// One receiver's diversity in the session.
pub struct DivRx {
    pub link: Arc<DivLink>,
    /// B's radio id (None: none could be chosen).
    pub partner_id: Option<u32>,
    pub partner_name: String,
    pub partner: Partner,
    pub problem: String,
    /// B's engine once it runs, and the tap receiver on it (its id, its sink).
    pub b: Option<Arc<Engine>>,
    pub tap: Option<(u32, Arc<engine::AudioSink>)>,
    /// The slice both sides use (None until the first spec).
    pub slice_hz: Option<f64>,
    /// B starting: its engine, or why not.
    pub starting: Option<tokio::sync::oneshot::Receiver<Result<Arc<Engine>, String>>>,
    pub last_coarse: Option<Instant>,
    pub clock_problem: String,
    /// When B was last asked for (tried again every 10 s while it can't be had).
    pub tried: Option<Instant>,
    /// The receiver's frequency as last set (the state's frequencies are given from it).
    pub freq_hz: f64,
    /// The two radios' receive filters (pins as written) and why they differ (empty: they match).
    pub rx_oc: (u32, u32),
    pub filter_problem: String,
    /// A receiver on a USB SDR: B's device key (the same RSPduo's other tuner) and the tap on it.
    pub usb_partner: Option<String>,
    pub usb_tap: Option<engine::usbsdr::UsbRx>,
}

impl DivRx {
    pub fn new() -> DivRx {
        DivRx {
            link: DivLink::new(),
            partner_id: None,
            partner_name: String::new(),
            partner: Partner::None,
            problem: String::new(),
            b: None,
            tap: None,
            slice_hz: None,
            starting: None,
            last_coarse: None,
            clock_problem: String::new(),
            tried: None,
            freq_hz: 0.0,
            rx_oc: (0, 0),
            filter_problem: String::new(),
            usb_partner: None,
            usb_tap: None,
        }
    }

    /// The tap receiver's spec on B, for the slice now.
    pub fn tap_spec(&self) -> Option<ReceiverSpec> {
        self.slice_hz.map(tap_spec)
    }

    /// The tap off B (B itself is the station's: released with A, or by `release_unused`).
    pub fn drop_tap(&mut self) {
        if let (Some(b), Some((id, _))) = (self.b.as_ref(), self.tap.take()) {
            b.delete_receiver(id);
        }
    }

    /// Work the coarse K out again when due: B's tick less A's at one moment (a little in the past, where both
    /// radios' tick maps are placed).
    pub fn coarse(&mut self, a: &Engine, now: Instant) {
        let Some(b) = self.b.as_ref() else { return };
        if self.last_coarse.is_some_and(|t| now.duration_since(t) < COARSE_EVERY) {
            return;
        }
        let at = now - Duration::from_millis(200);
        if let (Some(ka), Some(kb)) = (a.tick_at(at), b.tick_at(at)) {
            *self.link.coarse_k.lock() = Some(kb - ka);
            self.last_coarse = Some(now);
        }
    }
}

impl Default for DivRx {
    fn default() -> Self {
        DivRx::new()
    }
}

/// B's tap: I/Q at 48 kHz on the slice, over the slice's whole passband, nothing after the channel (its sink's
/// `iq_tap` takes the channel's output).
pub fn tap_spec(slice_hz: f64) -> ReceiverSpec {
    let mut s = crate::iqrx::iq_spec(slice_hz, 48_000);
    s.low_hz = -engine::SLICE_PB;
    s.high_hz = engine::SLICE_PB;
    s
}

/// The partner for a receiver on the USB SDR `key`: the same RSPduo's other tuner ("sdrplay:<serial>:1" and ":2");
/// None: a device with no second tuner to pair.
pub fn usb_partner(key: &str) -> Option<String> {
    let (serial, tuner) = engine::usbsdr::rsp::parse_key(key)?;
    Some(engine::usbsdr::rsp::key(&serial, Some(3 - tuner?)))
}

/// Where B stands, from its tap's device: running once it streams, else starting or why not.
pub fn usb_partner_state(st: &engine::usbsdr::UsbStatus) -> (Partner, String) {
    use engine::kiwi::Phase;
    match st.phase {
        Phase::Live => (Partner::Running, String::new()),
        Phase::Connecting => (Partner::Starting, String::new()),
        _ if st.message.is_empty() => (Partner::Unavailable, format!("{} isn't streaming", st.device)),
        _ => (Partner::Unavailable, format!("{}: {}", st.device, st.message)),
    }
}

/// The partner for radio `a`: the one asked for (`want`, not 0), else the one paired with it. None: neither.
pub fn partner_for(pairs: &[(u32, u32, String)], a: u32, want: u32) -> Option<u32> {
    if want != 0 && want != a {
        return Some(want);
    }
    pairs.iter().find_map(|&(x, y, _)| {
        if x == a {
            Some(y)
        } else if y == a {
            Some(x)
        } else {
            None
        }
    })
}

/// A radio's clock as diversity needs to know it: its name, CL1's input as set, and its supervisor's status.
pub struct ClockOf<'a> {
    pub name: &'a str,
    pub ref_in: RefIn,
    pub status: &'a str,
    /// Wired to take its clock from outside (the other's CL2, or a reference).
    pub fed: bool,
}

/// Which of the two radios (A, B) the wiring confirmed feeds from outside: "hl2:<MAC>" that radio's CL2 into the
/// other's CL1 (the other fed); "gpsdo" a reference into both; "gpsdo:<MAC>" a reference into that one, its CL2 into
/// the other (both fed). None: not linked ("none"), or a wiring naming neither radio.
pub fn fed_by(wiring: &str, mac_a: station::Mac, mac_b: station::Mac) -> Option<(bool, bool)> {
    match wiring.split_once(':') {
        Some(("hl2", m)) => match station::parse_mac(m) {
            Some(m) if m == mac_a => Some((false, true)),
            Some(m) if m == mac_b => Some((true, false)),
            _ => None,
        },
        Some(("gpsdo", _)) => Some((true, true)),
        None if wiring == "gpsdo" => Some((true, true)),
        _ => None,
    }
}

/// Whether two radios can be combined, by their clocks as wired (`linked`: `fed_by`): each radio the wiring feeds
/// must be set to take that clock and have it locked, and one feeding the other locked too if it takes one itself
/// (a chain). Some(why) if not. None means the radios themselves show one clock: combining needn't wait to see it.
pub fn clock_problem(a: &ClockOf, b: &ClockOf, linked: bool) -> Option<String> {
    if !linked {
        return Some(format!(
            "{} and {} aren't on one clock, as wired: wire one's CL2 into the other's CL1 (or a reference into both) \
             and pair them again (Diversity: wiring)",
            a.name, b.name
        ));
    }
    for r in [a, b] {
        if r.fed && r.ref_in == RefIn::Crystal {
            return Some(format!(
                "{} runs on its own crystal, though wired to take its clock from outside: set it in Radios: Clock",
                r.name
            ));
        }
    }
    for r in [a, b] {
        if r.ref_in != RefIn::Crystal && !r.status.ends_with(": locked") {
            return Some(format!(
                "{}: {}",
                r.name,
                if r.status.is_empty() { "clock not checked yet" } else { r.status }
            ));
        }
    }
    None
}

/// The Diversity message's numbers within their limits (written back, so the page is told what runs).
pub fn normalise(d: &mut pb::Diversity) {
    let fin = |v: f32, lo: f32, hi: f32, dflt: f32| if v.is_finite() && v != 0.0 { v.clamp(lo, hi) } else { dflt };
    d.averaging_s = fin(d.averaging_s, 0.1, 2.0, 0.2);
    d.select_margin_db = fin(d.select_margin_db, 0.5, 10.0, 3.0);
    d.select_hold_s = fin(d.select_hold_s, 0.1, 5.0, 0.5);
    d.select_dwell_s = Some(d.select_dwell_s.filter(|v| v.is_finite()).unwrap_or(2.0).clamp(0.0, 10.0));
    d.manual_gain_db = if d.manual_gain_db.is_finite() { d.manual_gain_db.clamp(-60.0, 40.0) } else { 0.0 };
    d.manual_phase_deg =
        if d.manual_phase_deg.is_finite() { (d.manual_phase_deg + 180.0).rem_euclid(360.0) - 180.0 } else { 0.0 };
    if d.target_on {
        let (lo, hi) = (d.target_low_hz.min(d.target_high_hz), d.target_low_hz.max(d.target_high_hz));
        let lim = engine::SLICE_PB as i32 - 1000;
        d.target_low_hz = lo.clamp(-lim, lim);
        d.target_high_hz = hi.clamp(-lim, lim).max(d.target_low_hz + 50);
    }
}

/// A's spec with its diversity: the slice (kept while the receiver stays within it), the settings, the target.
/// I/Q runs at 48 kHz under diversity (the slice's rate).
pub fn apply(spec: &mut ReceiverSpec, d: &pb::Diversity, div: &mut DivRx) {
    if spec.mode == engine::Mode::Iq {
        spec.rate = 48_000;
        spec.low_hz = spec.low_hz.max(-engine::SLICE_PB + 1000.0);
        spec.high_hz = spec.high_hz.min(engine::SLICE_PB - 1000.0);
    }
    let (lo, hi) = engine::spec_range(spec);
    let slice = engine::slice_for(lo, hi, div.slice_hz);
    div.freq_hz = spec.freq_hz;
    div.slice_hz = Some(slice);
    spec.diversity = Some(DivSpec {
        link: div.link.clone(),
        slice_hz: slice,
        settings: settings(d),
        target: d.target_on.then_some((d.target_low_hz as f64, d.target_high_hz as f64)),
    });
}

/// The DSP's settings from the page's (normalised).
pub fn settings(d: &pb::Diversity) -> dsp::diversity::Settings {
    use dsp::diversity::{Auto, Ref, Settings, Source};
    let source = match pb::DivSource::try_from(d.source).unwrap_or(pb::DivSource::DivCombined) {
        pb::DivSource::DivA => Source::A,
        pb::DivSource::DivB => Source::B,
        pb::DivSource::DivSelect => Source::Select,
        pb::DivSource::DivStereo => Source::Stereo,
        pb::DivSource::DivCombined => Source::Diversity,
    };
    let auto = match pb::DivAuto::try_from(d.auto).unwrap_or(pb::DivAuto::DivPeak) {
        pb::DivAuto::DivPeak => Auto::Peak,
        pb::DivAuto::DivNull => Auto::Null,
        pb::DivAuto::DivOff => Auto::Off,
    };
    let reference = match pb::DivRef::try_from(d.reference).unwrap_or(pb::DivRef::A) {
        pb::DivRef::A => Ref::A,
        pb::DivRef::B => Ref::B,
    };
    // (the page's weight is B against A; the DSP's the other radio against the reference: B's the reference, its
    // inverse)
    let manual = d.manual.then(|| {
        let g = 10f64.powf(d.manual_gain_db as f64 / 20.0);
        let w = num_complex::Complex64::from_polar(g, (d.manual_phase_deg as f64).to_radians());
        if reference == Ref::B { 1.0 / w } else { w }
    });
    Settings {
        source,
        auto,
        manual,
        averaging_s: d.averaging_s as f64,
        reference,
        hold: d.hold,
        select_margin_db: d.select_margin_db as f64,
        select_hold_s: d.select_hold_s as f64,
        select_dwell_s: d.select_dwell_s.unwrap_or(2.0) as f64,
        ..Default::default()
    }
}

/// Why two radios' receive filters differ (None: they match): B follows A's pins on the same kind of board.
pub fn filter_problem(a: (&str, engine::FilterBoard, u8), b: (&str, engine::FilterBoard, u8)) -> Option<String> {
    if a.1 != b.1 {
        return Some(format!(
            "{} and {} have different filter boards ({:?}, {:?}): their receive filters can't match",
            a.0, b.0, a.1, b.1
        ));
    }
    (a.2 != b.2).then(|| format!("{}'s receive filters are catching up with {}'s", b.0, a.0))
}

/// A weight (B against A) as the page draws it.
fn polar(w: num_complex::Complex64) -> pb::DivPolar {
    let g = w.norm();
    pb::DivPolar {
        gain_db: if g > 0.0 { (20.0 * g.log10()) as f32 } else { -200.0 },
        phase_deg: w.arg().to_degrees() as f32,
    }
}

/// The state for the page: the session's part (the partner, the clocks) always; the DSP's when there's one new.
pub fn state_pb(id: u32, dv: &DivRx, st: Option<(dsp::diversity::DivState, Vec<String>)>) -> pb::DiversityState {
    let mut m = pb::DiversityState {
        receiver_id: id,
        partner_radio_id: dv.partner_id.unwrap_or(0),
        partner_name: dv.partner_name.clone(),
        partner: dv.partner.to_pb() as i32,
        partner_problem: dv.problem.clone(),
        clock_problem: dv.clock_problem.clone(),
        filter_problem: dv.filter_problem.clone(),
        rx_oc_a: dv.rx_oc.0,
        rx_oc_b: dv.rx_oc.1,
        partner_key: dv.usb_partner.clone().unwrap_or_default(),
        one_device: dv.usb_partner.is_some(),
        ..Default::default()
    };
    let Some((s, log)) = st else { return m };
    use dsp::diversity::{AlignState, LockState};
    // (the DSP's frequencies are from the slice's centre; the page's from the receiver's)
    let shift = dv.slice_hz.unwrap_or(dv.freq_hz) - dv.freq_hz;
    m.lock = match s.lock {
        LockState::Checking => pb::DivLock::Checking,
        LockState::Locked => pb::DivLock::Locked,
        LockState::NotLocked => pb::DivLock::NotLocked,
    } as i32;
    m.turn_hz = s.turn_hz as f32;
    m.scatter_deg = s.scatter_deg as f32;
    m.align = match s.align {
        AlignState::Waiting => pb::DivAlign::Waiting,
        AlignState::Acquiring => pb::DivAlign::Acquiring,
        AlignState::Aligned => pb::DivAlign::Aligned,
    } as i32;
    m.k_ticks = s.k_ticks;
    m.residual_us = s.residual_us as f32;
    m.sd_us = s.sd_us as f32;
    m.combining = s.combining;
    m.stale = s.stale;
    m.level_a_dbm = s.level_a_db as f32;
    m.level_b_dbm = s.level_b_db as f32;
    m.level_out_dbm = s.level_out_db as f32;
    m.coherence = s.coherence as f32;
    m.snr_a_db = s.snr_a_db as f32;
    m.snr_b_db = s.snr_b_db as f32;
    m.snr_out_db = s.snr_out_db as f32;
    m.weight = Some(polar(s.weight));
    m.null_point = s.null_point.map(polar);
    m.peak_point = s.peak_point.map(polar);
    m.trail = s.trail.iter().map(|&w| polar(w)).collect();
    m.pad_aa = s.pad.aa;
    m.pad_bb = s.pad.bb;
    m.pad_ab_re = s.pad.ab.re;
    m.pad_ab_im = s.pad.ab.im;
    m.pad_floor = s.pad.floor;
    for &(hz, db, coh) in &s.profile {
        m.profile_hz.push((hz + shift) as f32);
        m.profile_db.push(db as f32);
        m.profile_coh.push(coh as f32);
    }
    m.b_late = s.b_late;
    m.b_gaps = s.b_gaps;
    m.target_low_hz = (s.target.0 + shift).round() as i32;
    m.target_high_hz = (s.target.1 + shift).round() as i32;
    m.selected_b = s.selected_b;
    m.switches = s.switches.min(u32::MAX as u64) as u32;
    m.since_switch_s = s.last_switch_s.unwrap_or(-1.0) as f32;
    if let Some(sp) = spectrum_bytes(&s.spectrum) {
        (m.spec_db_min, m.spec_a, m.spec_b, m.spec_out) = sp;
        m.spec_lo_hz = (s.spectrum.hz[0] + shift) as f32;
        m.spec_hi_hz = (s.spectrum.hz[s.spectrum.hz.len() - 1] + shift) as f32;
    }
    m.log = log;
    m
}

/// The slice's spectra as the page takes them: one byte a bin, dB = min + v/2 (127.5 dB from the lowest; the lowest
/// value of the three a whole 10 dB under them). None without a spectrum.
pub fn spectrum_bytes(sp: &dsp::diversity::Spectrum) -> Option<(f32, Vec<u8>, Vec<u8>, Vec<u8>)> {
    if sp.hz.len() < 2 || [&sp.a_db, &sp.b_db, &sp.out_db].iter().any(|v| v.len() != sp.hz.len()) {
        return None;
    }
    let lowest = sp
        .a_db
        .iter()
        .chain(&sp.b_db)
        .chain(&sp.out_db)
        .copied()
        .filter(|v| v.is_finite())
        .fold(f32::INFINITY, f32::min);
    if !lowest.is_finite() {
        return None;
    }
    let min = (lowest / 10.0).floor() * 10.0;
    let enc = |v: &[f32]| {
        v.iter().map(|&d| if d.is_finite() { ((d - min) * 2.0).round().clamp(0.0, 255.0) as u8 } else { 0 }).collect()
    };
    Some((min, enc(&sp.a_db), enc(&sp.b_db), enc(&sp.out_db)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The partner: the one asked for, else the one paired with the radio (either way round), else none; never the
    /// radio itself.
    #[test]
    fn the_partner_is_the_one_asked_for_or_paired() {
        let pairs = vec![(3, 7, "gpsdo".to_string()), (9, 4, "none".to_string())];
        assert_eq!(partner_for(&pairs, 3, 0), Some(7));
        assert_eq!(partner_for(&pairs, 7, 0), Some(3));
        assert_eq!(partner_for(&pairs, 4, 0), Some(9));
        assert_eq!(partner_for(&pairs, 3, 5), Some(5), "asked for");
        assert_eq!(partner_for(&pairs, 3, 3), Some(7), "itself: the paired one");
        assert_eq!(partner_for(&pairs, 1, 0), None);
    }

    /// The clocks: two crystals never combine; a radio set to take a clock must have it locked; a crystal radio
    /// feeding the other is fine (its own crystal is the clock for both).
    #[test]
    fn combining_waits_for_locked_clocks() {
        let c = |name, ref_in, status, fed| ClockOf { name, ref_in, status, fed };
        // .67's CL2 into .70's CL1: .70 fed
        let a = c(".67", RefIn::Crystal, "crystal", false);
        let b_ok = c(".70", RefIn::Hl2, "76.8 MHz on CL1: locked", true);
        let b_checking = c(".70", RefIn::Hl2, "76.8 MHz on CL1: checking", true);
        let b_crystal = c(".70", RefIn::Crystal, "crystal", true);
        let b_failed =
            c(".70", RefIn::Hl2, "crystal (76.8 MHz on CL1 stopped the radio's data; retrying in 5 s)", true);
        assert_eq!(clock_problem(&a, &b_ok, true), None, "A's CL2 into B's CL1");
        assert_eq!(clock_problem(&b_ok, &a, true), None, "either way round");
        assert!(clock_problem(&a, &b_checking, true).unwrap().contains("checking"));
        assert!(clock_problem(&a, &b_crystal, true).unwrap().contains(".70 runs on its own crystal"));
        assert!(clock_problem(&a, &b_failed, true).unwrap().starts_with(".70: crystal ("));
        assert!(clock_problem(&a, &b_ok, false).unwrap().contains("aren't on one clock, as wired"));
        // (wired the other way: .70 feeding .67, which is on its crystal: not one clock, though .70 is locked)
        let a_fed_crystal = c(".67", RefIn::Crystal, "crystal", true);
        let b_feeds = c(".70", RefIn::Hl2, "76.8 MHz on CL1: locked", false);
        assert!(clock_problem(&a_fed_crystal, &b_feeds, true).unwrap().contains(".67 runs on its own crystal"));
        let g1 = c("A", RefIn::TenMhz, "10 MHz on CL1: locked", true);
        let g2 = c("B", RefIn::TenMhz, "10 MHz on CL1: locked", true);
        assert_eq!(clock_problem(&g1, &g2, true), None, "one reference into both");
        // (a reference into both, one of them left on its crystal)
        let g_crystal = c("B", RefIn::Crystal, "crystal", true);
        assert!(clock_problem(&g1, &g_crystal, true).unwrap().contains("B runs on its own crystal"));
        // A chain: .67 fed from elsewhere, its CL2 into .70's CL1; both locked combine, either not yet doesn't.
        let a_chain = c(".67", RefIn::Hl2, "76.8 MHz on CL1: locked", false);
        assert_eq!(clock_problem(&a_chain, &b_ok, true), None);
        let a_lost =
            c(".67", RefIn::Hl2, "crystal (76.8 MHz on CL1 gives an ADC clock of 76.799 MHz; retrying in 5 s)", false);
        assert!(clock_problem(&a_lost, &b_ok, true).unwrap().starts_with(".67: "));
        let g3 = c("B", RefIn::TenMhz, "", true);
        assert!(clock_problem(&g1, &g3, true).unwrap().contains("not checked yet"));
        // the wiring read: who feeds whom
        let (ma, mb) =
            (station::parse_mac("00:1c:c0:a2:3f:15").unwrap(), station::parse_mac("00:1c:c0:a2:3f:14").unwrap());
        assert_eq!(fed_by("hl2:00:1c:c0:a2:3f:15", ma, mb), Some((false, true)));
        assert_eq!(fed_by("hl2:00:1c:c0:a2:3f:14", ma, mb), Some((true, false)));
        assert_eq!(fed_by("hl2:00:1c:c0:00:00:01", ma, mb), None, "neither of them");
        assert_eq!(fed_by("gpsdo", ma, mb), Some((true, true)));
        assert_eq!(fed_by("gpsdo:00:1c:c0:a2:3f:15", ma, mb), Some((true, true)));
        assert_eq!(fed_by("none", ma, mb), None);
    }

    /// The filters: the same board and pins match; another board, or pins not yet followed, say so.
    #[test]
    fn the_receive_filters_must_match() {
        use engine::FilterBoard::{N2adr, None as NoBoard};
        assert_eq!(filter_problem((".67", N2adr, 0x04), (".70", N2adr, 0x04)), None);
        assert_eq!(filter_problem((".67", NoBoard, 0), (".70", NoBoard, 0)), None);
        assert!(filter_problem((".67", N2adr, 0x04), (".70", NoBoard, 0)).unwrap().contains("different filter boards"));
        assert!(filter_problem((".67", N2adr, 0x04), (".70", N2adr, 0x44)).unwrap().contains("catching up"));
    }

    /// The spectra in bytes: half-dB steps from a floor 10 dB-aligned under the lowest, clipped at 127.5 dB above it;
    /// none when the lengths disagree or there's nothing.
    #[test]
    fn the_spectrum_goes_in_half_db_bytes() {
        let sp = dsp::diversity::Spectrum {
            hz: vec![-1000.0, 0.0, 1000.0],
            a_db: vec![-123.4, -60.0, -200.0],
            b_db: vec![-110.0, -50.25, f32::NAN],
            out_db: vec![-125.0, -10.0, -100.0],
        };
        // (−200 is the lowest: the floor −200, and −10 is past 127.5 dB above it: clipped)
        let (min, a, b, o) = spectrum_bytes(&sp).unwrap();
        assert_eq!(min, -200.0);
        assert_eq!(a, [153, 255, 0]);
        assert_eq!(b, [180, 255, 0]);
        assert_eq!(o, [150, 255, 200]);
        let ok = dsp::diversity::Spectrum { a_db: vec![-123.4, -60.0, -100.0], ..sp.clone() };
        let (min, a, _, _) = spectrum_bytes(&ok).unwrap();
        assert_eq!(min, -130.0);
        assert!((min + a[0] as f32 / 2.0 - -123.4).abs() <= 0.25);
        assert!(spectrum_bytes(&dsp::diversity::Spectrum { hz: vec![0.0, 1.0], ..sp }).is_none());
        assert!(spectrum_bytes(&Default::default()).is_none());
    }

    /// The page's numbers kept within limits, defaults where unset.
    #[test]
    fn settings_are_kept_within_limits() {
        let mut d = pb::Diversity {
            on: true,
            averaging_s: 9.0,
            select_margin_db: f32::NAN,
            manual_gain_db: 100.0,
            manual_phase_deg: 270.0,
            target_on: true,
            target_low_hz: 30_000,
            target_high_hz: -40_000,
            ..Default::default()
        };
        normalise(&mut d);
        assert_eq!(d.averaging_s, 2.0);
        assert_eq!(d.select_margin_db, 3.0);
        assert_eq!(d.select_hold_s, 0.5);
        assert_eq!(d.select_dwell_s, Some(2.0));
        assert_eq!(d.manual_gain_db, 40.0);
        assert_eq!(d.manual_phase_deg, -90.0);
        assert_eq!((d.target_low_hz, d.target_high_hz), (-22_000, 22_000));
        let mut z = pb::Diversity::default();
        normalise(&mut z);
        assert_eq!((z.averaging_s, z.select_dwell_s), (0.2, Some(2.0)));
        let s = settings(&z);
        assert_eq!(s.source, dsp::diversity::Source::Diversity, "combined by default");
        assert_eq!(s.auto, dsp::diversity::Auto::Peak, "kept at Peak by default");
        assert_eq!(s.reference, dsp::diversity::Ref::A);
        assert!(s.manual.is_none() && !s.hold);
        d.manual = true;
        d.auto = pb::DivAuto::DivOff as i32;
        let m = settings(&d).manual.unwrap();
        assert!((m.norm() - 100.0).abs() < 1e-9 && (m.arg().to_degrees() + 90.0).abs() < 1e-9);
        // (B the reference: the DSP's weight is A against B, the inverse of the page's B against A)
        d.reference = pb::DivRef::B as i32;
        let m = settings(&d).manual.unwrap();
        assert!((m.norm() - 0.01).abs() < 1e-12 && (m.arg().to_degrees() - 90.0).abs() < 1e-9);
        let mut low = pb::Diversity { manual_gain_db: -80.0, ..Default::default() };
        normalise(&mut low);
        assert_eq!(low.manual_gain_db, -60.0, "the pad's centre");
    }

    /// A's spec: the slice placed and kept while the receiver stays within it; I/Q at the slice's rate; the target
    /// passed on; B's tap on the same slice over its whole passband.
    #[test]
    fn a_and_bs_tap_share_the_slice() {
        let mut spec = crate::iqrx::iq_spec(909e3, 48_000);
        spec.mode = engine::Mode::Am;
        spec.low_hz = -5000.0;
        spec.high_hz = 5000.0;
        spec.rate = 12_000;
        let mut div = DivRx::new();
        let d = pb::Diversity {
            on: true,
            target_on: true,
            target_low_hz: -3000,
            target_high_hz: 3000,
            ..Default::default()
        };
        apply(&mut spec, &d, &mut div);
        let ds = spec.diversity.clone().unwrap();
        assert_eq!(ds.slice_hz, 909e3);
        assert_eq!(ds.target, Some((-3000.0, 3000.0)));
        let tap = div.tap_spec().unwrap();
        assert_eq!((tap.freq_hz, tap.mode, tap.rate), (909e3, engine::Mode::Iq, 48_000));
        assert_eq!((tap.low_hz, tap.high_hz), (-engine::SLICE_PB, engine::SLICE_PB));
        assert!(tap.diversity.is_none() && !tap.raw && tap.notches.is_empty() && tap.nb.is_none());
        // 6 kHz up: still in the slice.
        spec.freq_hz = 915e3;
        apply(&mut spec, &d, &mut div);
        assert_eq!(spec.diversity.as_ref().unwrap().slice_hz, 909e3);
        // 810 kHz: a new slice, and B's tap follows.
        spec.freq_hz = 810e3;
        apply(&mut spec, &d, &mut div);
        assert_eq!(spec.diversity.as_ref().unwrap().slice_hz, 810e3);
        assert_eq!(div.tap_spec().unwrap().freq_hz, 810e3);
        // I/Q: 48 kHz, inside the slice.
        let mut iq = crate::iqrx::iq_spec(7.1e6, 192_000);
        iq.low_hz = -90_000.0;
        iq.high_hz = 90_000.0;
        apply(&mut iq, &d, &mut div);
        assert_eq!(iq.rate, 48_000);
        assert_eq!((iq.low_hz, iq.high_hz), (-22_000.0, 22_000.0));
    }

    /// An RSPduo's tuner's partner is its other tuner; a device with one tuner (an RSP1A, an Airspy) has none. B's
    /// state from its tap's device, and the page told the pair is one device's.
    #[test]
    fn a_usb_receivers_partner_is_the_rspduos_other_tuner() {
        assert_eq!(usb_partner("sdrplay:2234ABCD:1").as_deref(), Some("sdrplay:2234ABCD:2"));
        assert_eq!(usb_partner("sdrplay:2234ABCD:2").as_deref(), Some("sdrplay:2234ABCD:1"));
        assert_eq!(usb_partner("sdrplay:1A0001:0"), None);
        assert_eq!(usb_partner("airspyhf:3B5A1234"), None);
        use engine::kiwi::Phase;
        let st = |phase, message: &str| engine::usbsdr::UsbStatus {
            phase,
            message: message.into(),
            device: "RSPduo 2234ABCD tuner 2".into(),
            ..Default::default()
        };
        assert_eq!(usb_partner_state(&st(Phase::Live, "")), (Partner::Running, String::new()));
        assert_eq!(usb_partner_state(&st(Phase::Connecting, "")).0, Partner::Starting);
        let (p, why) = usb_partner_state(&st(Phase::Retrying, "in use by another program"));
        assert_eq!(p, Partner::Unavailable);
        assert_eq!(why, "RSPduo 2234ABCD tuner 2: in use by another program");
        let mut div = DivRx::new();
        div.usb_partner = Some("sdrplay:2234ABCD:2".into());
        div.partner_name = "RSPduo 2234ABCD tuner 2".into();
        let m = state_pb(3, &div, None);
        assert_eq!((m.partner_key.as_str(), m.one_device, m.partner_radio_id), ("sdrplay:2234ABCD:2", true, 0));
        assert!(!state_pb(3, &DivRx::new(), None).one_device);
    }
}
