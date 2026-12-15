//! This computer's clock as its kernel reports it: whether it's synchronised, and its estimated error. Receive
//! audio is stamped by this clock, so its accuracy is the stamps' (a GPS-disciplined clock: microseconds; NTP over
//! the internet: around a millisecond; none: anything).

/// The kernel's view: synchronised (None: not known), and the estimated error in ms (None: not known).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HostClock {
    pub synced: Option<bool>,
    pub error_ms: Option<f64>,
}

/// `ntp_adjtime` (Linux, macOS): `TIME_ERROR` or `STA_UNSYNC` is unsynchronised; the estimated error is in µs. macOS
/// keeps 0.5 s there whatever its time daemon does, and Linux 16 s while unsynchronised: half a second or more is
/// read as not known.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn read() -> HostClock {
    const TIME_ERROR: libc::c_int = 5;
    const STA_UNSYNC: libc::c_int = 0x0040;
    // SAFETY: a zeroed timex with modes 0 only reads.
    let mut t: libc::timex = unsafe { std::mem::zeroed() };
    let state = unsafe { libc::ntp_adjtime(&raw mut t) };
    if state < 0 {
        return HostClock::default();
    }
    of(state == TIME_ERROR || (t.status as libc::c_int) & STA_UNSYNC != 0, t.esterror as i64)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn read() -> HostClock {
    HostClock::default()
}

/// From the kernel's answer: unsynchronised, and the estimated error (µs).
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn of(unsynced: bool, est_us: i64) -> HostClock {
    let known = !unsynced && (0..500_000).contains(&est_us);
    HostClock { synced: Some(!unsynced), error_ms: known.then(|| est_us as f64 / 1000.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernels_answer() {
        // pi5b on chrony over the internet; a GPS-disciplined clock; macOS's placeholder; Linux unsynchronised
        assert_eq!(of(false, 603), HostClock { synced: Some(true), error_ms: Some(0.603) });
        assert_eq!(of(false, 2), HostClock { synced: Some(true), error_ms: Some(0.002) });
        assert_eq!(of(false, 500_000), HostClock { synced: Some(true), error_ms: None });
        assert_eq!(of(true, 16_000_000), HostClock { synced: Some(false), error_ms: None });
    }

    #[test]
    fn reading_it_works_here() {
        let h = read();
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            assert!(h.synced.is_some(), "{h:?}");
        } else {
            assert_eq!(h, HostClock::default());
        }
    }
}
