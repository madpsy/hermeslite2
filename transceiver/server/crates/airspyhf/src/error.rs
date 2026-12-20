use std::fmt;

use crate::plan::{FASTEST, USABLE, serial_text};

/// What another program holding an HF+, or the system refusing it, is called (the skimmer's IN_USE).
pub(crate) const IN_USE: &str =
    "it would not open: another program has it (SDR#, SDR++, SDR Console, a SpyServer): close that";

/// What went wrong, in a form a user can be shown (`Display` gives plain words, as the skimmer says them).
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// No HF+ with this serial (empty: none at all); `present` the serials that are there.
    NotFound { serial: String, present: Vec<String> },
    /// More than one HF+ and none named: which are there.
    Ambiguous(Vec<String>),
    /// It would not open: another program has it (its serial).
    InUse(String),
    /// libusb would not start, or could not list the USB devices.
    Usb(String),
    /// A library call that failed: which, and the code it gave.
    Library { call: &'static str, code: i32 },
    /// No rate of this HF+ holds a span this wide (Hz); `fastest` its fastest rate (S/s).
    TooWide { width_hz: f64, fastest: u32 },
    /// A span reaching past the HF+'s HF input (31 MHz): its top (Hz).
    BeyondHf { hi_hz: f64 },
    /// A rate the HF+ doesn't offer (S/s), and its fastest.
    RateNotOffered { rate: u32, fastest: u32 },
    /// A setting it cannot take (an attenuation not 0-48 dB in 6 dB steps, a window not from [`crate::plan`]).
    Settings(String),
    /// It opened but its stream didn't come, or stopped: why.
    Stream(String),
    /// The stream was closed.
    Closed,
}

impl Error {
    /// Trying again will not help: settings this HF+ cannot take, or a choice the program cannot make for the user
    /// (two HF+s and none named). The skimmer's `Refused`.
    pub fn refused(&self) -> bool {
        matches!(
            self,
            Error::Ambiguous(_)
                | Error::TooWide { .. }
                | Error::BeyondHf { .. }
                | Error::RateNotOffered { .. }
                | Error::Settings(_)
        )
    }
}

impl std::error::Error for Error {}

/// Why none of an HF+'s rates held a span `width` wide (the firmware's fastest, and what R6 gives): the skimmer's
/// too_wide().
pub(crate) fn too_wide(width: f64, fastest: u32) -> String {
    let mut s = format!(
        "the span takes {:.0} kHz; this HF+'s fastest rate, {} kS/s, holds {:.0} kHz",
        width / 1e3,
        fastest / 1000,
        USABLE * fastest as f64 / 1e3
    );
    if fastest < FASTEST {
        s += &format!(
            ": its firmware R6 (airspy.com/downloads, 1475 kS/s) holds {:.0} kHz; or a narrower span",
            USABLE * FASTEST as f64 / 1e3
        );
    } else {
        s += ": a narrower span";
    }
    s
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound { serial, .. } if serial.is_empty() => {
                f.write_str("no Airspy HF+ found (its check says why)")
            }
            Error::NotFound { serial, present } => {
                let there =
                    if present.is_empty() { "is none".to_string() } else { format!("are {}", present.join(", ")) };
                write!(f, "no HF+ {serial} found (there {there}; its check says why)")
            }
            Error::Ambiguous(all) => write!(f, "more than one HF+: name one: {}", all.join(", ")),
            Error::InUse(serial) => write!(f, "HF+ {serial}: {IN_USE}"),
            Error::Usb(m) => f.write_str(m),
            Error::Library { call, code } => write!(f, "libairspyhf's {call} failed ({code})"),
            Error::TooWide { width_hz, fastest } => f.write_str(&too_wide(*width_hz, *fastest)),
            Error::BeyondHf { hi_hz } => {
                write!(f, "{:.3} MHz is beyond the HF+'s 31 MHz (its HF input's top)", hi_hz / 1e6)
            }
            Error::RateNotOffered { rate, fastest } => {
                write!(f, "this HF+ doesn't offer {rate} S/s (its fastest is {} kS/s", fastest / 1000)?;
                if *rate > *fastest && *fastest < FASTEST {
                    f.write_str("; firmware R6, airspy.com/downloads, offers 1475 kS/s")?;
                }
                f.write_str(")")
            }
            Error::Settings(m) => f.write_str(m),
            Error::Stream(m) => f.write_str(m),
            Error::Closed => f.write_str("the HF+'s stream is closed"),
        }
    }
}

pub(crate) fn serials_text(v: &[u64]) -> Vec<String> {
    v.iter().map(|&s| serial_text(s)).collect()
}
