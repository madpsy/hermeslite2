//! The ADC tick to UTC map of a `KOT1` frame, and every sample's time from it.
//!
//! Sample k after a DDC's reset release (t_release: its marker group's 48-bit tick; SYNC groups keep k exact across
//! dropped groups) is the ADC's signal at tick
//!
//! ```text
//!     T = t_release + 2 R k + t_off_c0 + t_off_c1 R
//! ```
//!
//! (the CIC and FIR delay less the ADC's pipeline: 4.5 - 32.5 R on a KiwiSDR, 2.5 - 32.5 R on a FlyDog), and UTC at
//! tick T is `map_utc + (T - map_ticks) / adc_hz`, T - map_ticks taken as a signed 48-bit difference. adc_hz is the
//! GPS-measured ADC clock, so a slice's true rate is adc_hz / 2R. kbridge sends a frame when asked (op 9) and then
//! every second; the map itself is renewed after each GPS clock snapshot (about every 1.5 s).

use crate::wire::{KOT1, le32, le64, lef32, lef64};

/// Where the map's UTC comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeSource {
    /// No map yet: only adc_hz (nominal) and the offsets are valid.
    None,
    /// The Kiwi's system clock (chrony's, ~0.1 ms).
    SystemClock,
    /// GPS (sub-microsecond).
    Gps,
    Other(u32),
}

impl TimeSource {
    /// The `KOT1` code: 0 none, 1 system clock, 2 GPS.
    pub fn code(&self) -> u32 {
        match self {
            TimeSource::None => 0,
            TimeSource::SystemClock => 1,
            TimeSource::Gps => 2,
            TimeSource::Other(x) => *x,
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            TimeSource::None => "none",
            TimeSource::SystemClock => "system clock",
            TimeSource::Gps => "GPS",
            TimeSource::Other(_) => "unknown",
        }
    }
}

/// A `KOT1` frame's size.
pub const KOT1_LEN: usize = 48;

const MASK48: u64 = (1 << 48) - 1;

/// A `KOT1` frame: the ADC tick to UTC map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeMap {
    pub src: TimeSource,
    /// The 48-bit ADC tick of the mapping point.
    pub map_ticks: u64,
    /// UTC (Unix seconds) at `map_ticks`.
    pub map_utc: f64,
    /// The ADC clock: measured against GPS, nominal until it is.
    pub adc_hz: f64,
    /// Seconds since the map was renewed, when this frame was sent.
    pub age_s: f32,
    /// A sample's offset from its 2R k slot, in ADC ticks: t_off_c0 + t_off_c1 R.
    pub t_off_c0: f32,
    pub t_off_c1: f32,
    /// Map renewals counted (unchanged: the same map as the last frame).
    pub seq: u32,
}

/// A 48-bit tick difference a - b as a signed number.
fn diff48(a: u64, b: u64) -> i64 {
    let d = a.wrapping_sub(b) & MASK48;
    if d >= 1 << 47 { d as i64 - (1i64 << 48) } else { d as i64 }
}

impl TimeMap {
    pub fn parse(b: &[u8]) -> Option<TimeMap> {
        if b.len() < KOT1_LEN || le32(b, 0) != KOT1 {
            return None;
        }
        let src = match le32(b, 4) {
            0 => TimeSource::None,
            1 => TimeSource::SystemClock,
            2 => TimeSource::Gps,
            x => TimeSource::Other(x),
        };
        Some(TimeMap {
            src,
            map_ticks: le64(b, 8),
            map_utc: lef64(b, 16),
            adc_hz: lef64(b, 24),
            age_s: lef32(b, 32),
            t_off_c0: lef32(b, 36),
            t_off_c1: lef32(b, 40),
            seq: le32(b, 44),
        })
    }

    /// Whether it maps ticks to UTC at all (a frame with no source only gives the clock and the offsets).
    pub fn valid(&self) -> bool {
        !matches!(self.src, TimeSource::None) && self.adc_hz > 0.0
    }

    /// A slice's true sample rate at decimation `r`: the measured ADC clock over 2R.
    pub fn rate(&self, r: u32) -> f64 {
        self.adc_hz / (2.0 * r as f64)
    }

    /// The fractional part of a sample's tick, in ticks: t_off_c0 + t_off_c1 R (whole and half ticks in practice).
    fn offset(&self, r: u32) -> f64 {
        self.t_off_c0 as f64 + self.t_off_c1 as f64 * r as f64
    }

    /// The ADC tick (fractional, not wrapped) of sample `k` after a DDC's release at `t_release`, decimation `r`:
    /// the moment the ADC saw that sample's signal.
    pub fn sample_tick(&self, t_release: u64, r: u32, k: u64) -> f64 {
        t_release as f64 + 2.0 * r as f64 * k as f64 + self.offset(r)
    }

    /// UTC (Unix seconds) of an ADC tick, as kweb's `sample_utc`: the whole ticks as a signed 48-bit difference, plus
    /// the fraction.
    pub fn utc_of_tick(&self, tick: f64) -> Option<f64> {
        if !self.valid() {
            return None;
        }
        let whole = tick.floor();
        let d = diff48(whole as u64, self.map_ticks);
        Some(self.map_utc + (d as f64 + (tick - whole)) / self.adc_hz)
    }

    /// UTC in nanoseconds since the Unix epoch of sample `k` after a DDC's release at `t_release` (its marker's
    /// tick), decimation `r`. The tick difference is counted in integers (48-bit wrap and all) and only the part
    /// below a second goes through floating point, so the result is the map's own value rounded to the nanosecond:
    /// map_utc's f64 (about 0.24 µs apart at today's dates) is the limit, not this arithmetic.
    pub fn sample_utc_ns(&self, t_release: u64, r: u32, k: u64) -> Option<i64> {
        if !self.valid() {
            return None;
        }
        let slot = t_release.wrapping_add((2 * r as u64).wrapping_mul(k));
        let d = diff48(slot, self.map_ticks) as f64 + self.offset(r);
        let secs = self.map_utc.floor();
        let frac = self.map_utc - secs; // (exact: the subtraction of its own floor)
        let ns = ((frac + d / self.adc_hz) * 1e9).round() as i64;
        Some(secs as i64 * 1_000_000_000 + ns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(map_ticks: u64, map_utc: f64, adc_hz: f64) -> TimeMap {
        TimeMap { src: TimeSource::Gps, map_ticks, map_utc, adc_hz, age_s: 0.0, t_off_c0: 4.5, t_off_c1: -32.5, seq: 1 }
    }

    /// The exact nanosecond by rational arithmetic: map_utc's f64 value exactly (a binary fraction), adc_hz an
    /// integer, the tick difference in half ticks.
    fn exact_ns(m: &TimeMap, t_release: u64, r: u32, k: u64) -> i64 {
        let secs = m.map_utc.floor();
        let frac = m.map_utc - secs;
        // frac = num / 2^24 exactly (at today's dates map_utc's f64 has 22 fraction bits)
        let den_f: i128 = 1 << 24;
        let num_f = (frac * den_f as f64) as i128;
        assert_eq!(num_f as f64 / den_f as f64, frac);
        let adc = m.adc_hz as i128;
        assert_eq!(adc as f64, m.adc_hz, "integer clocks only");
        let slot = t_release.wrapping_add(2 * r as u64 * k);
        let d2 = 2 * diff48(slot, m.map_ticks) as i128 + (2.0 * m.offset(r)) as i128; // half ticks
        // ns = 1e9 (num_f / den_f + d2 / (2 adc)), rounded half away from zero
        let den = den_f * 2 * adc;
        let num = 1_000_000_000i128 * (num_f * 2 * adc + d2 * den_f);
        let q = if num >= 0 { (2 * num + den) / (2 * den) } else { -((-2 * num + den) / (2 * den)) };
        secs as i64 * 1_000_000_000 + q as i64
    }

    #[test]
    fn sample_utc_exact_to_the_ns() {
        let cases = [
            (map(0x0000_1234_5000_0000, 1797710131.785, 66_666_368.0), 0x0000_1234_5678_9abc, 87, 0),
            (map(0x0000_1234_5000_0000, 1797710131.785, 66_666_368.0), 0x0000_1234_5678_9abc, 87, 123_456),
            (map(0x0000_1234_5000_0000, 1797710131.25, 66_666_600.0), 0x0000_1234_4000_0000, 256, 77),
            (map(0x0000_1234_5000_0000, 1797710131.5, 50_000_000.0), 0x0000_1234_5000_0000, 256, 0),
            // a release just before the 48-bit wrap, the map after it
            (map(0x0000_0000_0000_1000, 1797710200.125, 66_666_368.0), 0x0000_ffff_ffff_fff0, 133, 1_000_000),
            // the map before the wrap, the sample after it
            (map(0x0000_ffff_ff00_0000, 1797710200.0, 125_000_000.0), 0x0000_ffff_fff0_0000, 961, 70_000),
            // a sample before the map point
            (map(0x0000_2000_0000_0000, 1797710300.75, 66_666_368.0), 0x0000_1fff_f000_0000, 18, 5),
        ];
        for (m, t, r, k) in cases {
            assert_eq!(m.sample_utc_ns(t, r, k), Some(exact_ns(&m, t, r, k)), "t {t:#x} R {r} k {k}");
        }
        // by hand: 50 MHz, the release on the map point, R 256, k 0: T = map + 4.5 - 8320 ticks = -8315.5 ticks
        // = -166.31 µs
        let m = map(0x0000_1234_5000_0000, 1797710131.5, 50_000_000.0);
        assert_eq!(m.sample_utc_ns(0x0000_1234_5000_0000, 256, 0), Some(1_797_710_131_500_000_000 - 166_310));
        // k 1000 later: 512 000 ticks = 10.24 ms
        assert_eq!(
            m.sample_utc_ns(0x0000_1234_5000_0000, 256, 1000),
            Some(1_797_710_131_500_000_000 - 166_310 + 10_240_000)
        );
    }

    #[test]
    fn utc_of_tick_wraps_48_bits() {
        let mut m = map((1 << 48) - 10, 1000.0, 10.0);
        m.t_off_c0 = 0.0;
        m.t_off_c1 = 0.0;
        assert!((m.utc_of_tick(10.0).unwrap() - 1002.0).abs() < 1e-9); // 20 ticks later, across the wrap
        assert!((m.utc_of_tick(((1u64 << 48) - 20) as f64).unwrap() - 999.0).abs() < 1e-9);
        assert!((m.utc_of_tick(10.5).unwrap() - 1002.05).abs() < 1e-9);
    }

    #[test]
    fn the_tick_and_the_rate() {
        let m = map(0, 0.0, 66_666_368.2);
        assert_eq!(m.sample_tick(1000, 256, 3), 1000.0 + 1536.0 + 4.5 - 8320.0);
        assert!((m.rate(256) - 130_207.75).abs() < 0.01);
        let none = TimeMap { src: TimeSource::None, ..m };
        assert!(!none.valid());
        assert_eq!(none.sample_utc_ns(0, 256, 0), None);
        assert_eq!(none.utc_of_tick(0.0), None);
    }
}
