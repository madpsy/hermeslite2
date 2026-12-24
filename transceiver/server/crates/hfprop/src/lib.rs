//! HF circuit prediction: what a signal from one place will be at another, for a month, an hour and a frequency.
//!
//! Written from the Recommendations: ITU-R P.533-14 (the method), P.1239-4 (the ionosphere), P.1240-2 (operational
//! MUF), P.372 (noise) and P.842-5 (reliability). What comes out is a monthly median: half the month's days are
//! better and half worse, and a disturbed ionosphere isn't in it. Sporadic E isn't in the method at all.
//!
//! The ITU's Study Group 3 has a program of the same method, which this crate's tests compare with. In places it
//! doesn't do what the text says; `Method::Program` does what it does, so that all the rest can be checked to the last
//! digit, and `Method::Text` (what's used) what the text says. Where they part:
//!
//! - its sun is an hour behind its ionosphere (the solar angles for an hour, foF2 for the next);
//! - the MUF's deciles are looked up at UTC, not the local time;
//! - the high-latitude loss, west of Greenwich, is midnight's for any hour before 0 h UTC has come round;
//! - equation 14's G lacks its 90.47 xr term; May to July, foE takes the polar winter's equation for the night
//!   everywhere below 72.6° N; only the northern auroral zone widens the signal's spread (P.842, Table 2);
//! - other constants: Lz 9.14 dB for 8.72, Ly -0.17 for -0.14, and another loss above the MUF than equations 25, 26;
//! - the lowest foF2 of the control points (5.2.1) is looked for at R - 1000 km as well;
//! - atmospheric noise is interpolated from the start of each 4-hour block, not its middle;
//! - between the points of its maps' grid it goes the wrong way in the southern and the western hemispheres (the MUF
//!   there up to 7 MHz out, usually under 0.4).
//!
//! Both read section 3.5.1.2 as the program does: past dmax the lowest mode's MUF is that of its own hop length (the
//! text's words, "F2(dmax)MUF", would make two 2 050 km hops' MUF that of 4 000 km ones).
//!
//! Not here: sections 10.2 and 10.3 (digital modulation's time and frequency windows, equatorial scatter).

mod absorb;
pub mod antenna;
mod circuit;
pub mod geo;
mod mag;
mod maps;
pub mod noise;
mod sun;

pub use antenna::Antenna;
pub use circuit::{Circuit, Hour, Link, Prediction};
pub use geo::Place;
pub use maps::Month;
pub use noise::ManMade;
pub use sun::Sun;

/// The sunspot number past which the F2 layer changes no more.
pub const R12_MAX: f64 = 160.0;

/// Whose P.533 it is: the text's, or the ITU's program's (see above).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Method {
    Text,
    Program,
}
