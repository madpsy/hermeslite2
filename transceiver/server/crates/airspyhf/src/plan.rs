//! The stream for a span (the skimmer's window_for() and plan()), and serial numbers as text.

use crate::error::Error;
use serde::Serialize;

/// What is taken of it: its HF input, to 31 MHz.
pub const MAX_HZ: f64 = 31e6;
/// The share of a rate alias-free (firmware R6's 80%; 912 kS/s gave some 725 kHz before it).
pub const USABLE: f64 = 0.8;
/// The fastest rate there is (firmware R6).
pub const FASTEST: u32 = 1_475_000;
/// Where a zero-IF rate's DC spike stays clear of the span by.
pub const DC_GUARD_HZ: f64 = 20e3;

/// The HF+'s stream: where it is centred and its rate, the part of it alias-free, and its DC spike (zero IF).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Window {
    /// Where it is tuned: the stream's 0 Hz.
    pub center_hz: f64,
    /// Its rate, exactly (S/s): one the firmware offers.
    pub rate: f64,
    /// The alias-free part, `USABLE` of the rate about the centre.
    pub usable_lo_hz: f64,
    pub usable_hi_hz: f64,
    /// A zero-IF rate's DC spike (at the centre); none at a low-IF rate, whose DC the library shifts out of what it
    /// gives.
    pub dc_hz: Option<f64>,
    #[serde(skip)]
    sps: u32,
    #[serde(skip)]
    low_if: bool,
}

impl Window {
    /// A stream at `rate` (one the HF+ offers: [`crate::Device::rates`]), centred at `center_hz`.
    pub fn at(rate: u32, low_if: bool, center_hz: f64) -> Window {
        let half = USABLE * rate as f64 / 2.0;
        Window {
            center_hz,
            rate: rate as f64,
            usable_lo_hz: center_hz - half,
            usable_hi_hz: center_hz + half,
            dc_hz: if low_if { None } else { Some(center_hz) },
            sps: rate,
            low_if,
        }
    }
    /// The same rate, centred elsewhere.
    pub fn recentred(&self, center_hz: f64) -> Window {
        Window::at(self.sps, self.low_if, center_hz)
    }
    /// Its rate as the library takes it.
    pub fn sample_rate(&self) -> u32 {
        self.sps
    }
    pub fn low_if(&self) -> bool {
        self.low_if
    }
    /// lo-hi lies in its alias-free part (and, zero IF, clear of its DC spike by `DC_GUARD_HZ`).
    pub fn holds(&self, lo_hz: f64, hi_hz: f64) -> bool {
        let (lo, hi) = (lo_hz.min(hi_hz), lo_hz.max(hi_hz));
        let dc_clear = self.dc_hz.is_none_or(|dc| dc < lo - DC_GUARD_HZ || dc > hi + DC_GUARD_HZ);
        lo >= self.usable_lo_hz && hi <= self.usable_hi_hz && dc_clear
    }
}

/// The slowest of `rates` (S/s, each low IF or not) that holds lo-hi, and its centre: at a low-IF rate the span's
/// middle; at a zero-IF rate the nearest the middle, on a 1 kHz grid, with its DC spike `DC_GUARD_HZ` clear of each
/// of `spans`. Nothing if none does. The skimmer's window_for().
pub fn window_for(lo: f64, hi: f64, rates: &[(u32, bool)], spans: &[(f64, f64)]) -> Option<Window> {
    let mut rs = rates.to_vec();
    rs.sort_by_key(|r| r.0);
    let mid = (lo + hi) / 2.0;
    for &(rate, low_if) in &rs {
        let half = USABLE * rate as f64 / 2.0;
        if hi - lo > 2.0 * half {
            continue;
        }
        if low_if {
            // Its DC is outside what it gives: centred on the span.
            return Some(Window::at(rate, true, mid.round()));
        }
        // Zero IF: the centre (its DC spike) where no span is, the nearest the middle, on a 1 kHz grid.
        let clear = |c: f64| spans.iter().all(|&(slo, shi)| !(c >= slo - DC_GUARD_HZ && c <= shi + DC_GUARD_HZ));
        let from = ((hi - half) / 1e3).ceil() * 1e3;
        let to = ((lo + half) / 1e3).floor() * 1e3;
        let mut best: Option<f64> = None;
        let mut c = from;
        while c <= to {
            if clear(c) && best.is_none_or(|b| (c - mid).abs() < (b - mid).abs()) {
                best = Some(c);
            }
            c += 1e3;
        }
        if let Some(c) = best {
            return Some(Window::at(rate, false, c));
        }
    }
    None
}

/// The stream for the span lo_hz-hi_hz: [`window_for`] with the span itself as the one its DC spike must stay clear
/// of. None if it reaches beyond 31 MHz or no rate holds it ([`plan_why`] says which).
pub fn plan(rates: &[(u32, bool)], lo_hz: f64, hi_hz: f64) -> Option<Window> {
    plan_why(rates, lo_hz, hi_hz).ok()
}

/// [`plan`], saying why not: beyond its HF input, or too wide for its fastest rate (naming firmware R6 when that is
/// what would hold it).
pub fn plan_why(rates: &[(u32, bool)], lo_hz: f64, hi_hz: f64) -> Result<Window, Error> {
    let (lo, hi) = (lo_hz.min(hi_hz), lo_hz.max(hi_hz));
    if hi > MAX_HZ {
        return Err(Error::BeyondHf { hi_hz: hi });
    }
    window_for(lo, hi, rates, &[(lo, hi)])
        .ok_or(Error::TooWide { width_hz: hi - lo, fastest: rates.iter().map(|r| r.0).max().unwrap_or(0) })
}

/// "3652DC2D6A7ED4BD" (16 hex digits, "0x" before them or not, any case): its serial; "any" or "": 0, the only HF+
/// there is. Nothing if it is neither.
pub fn parse_serial(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() || s == "any" {
        return Some(0);
    }
    let s = s.strip_prefix("0x").unwrap_or(&s);
    if s.is_empty() || s.len() > 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match u64::from_str_radix(s, 16) {
        Ok(0) | Err(_) => None,
        Ok(v) => Some(v),
    }
}

/// A serial as 16 hex digits, capitals; 0 is "any".
pub fn serial_text(serial: u64) -> String {
    if serial == 0 { "any".into() } else { format!("{serial:016X}") }
}
