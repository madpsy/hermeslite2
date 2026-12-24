//! FT2, as Decodium has it: FT4 at twice the speed. A message is packed, coded and turned into tones as FT4's (77 bits
//! scrambled, CRC-14, LDPC(174,91), 87 data symbols between four 4-tone sync groups: [`ft`] does that); the symbols
//! last 24 ms instead of 48, so the tones are 41.7 Hz apart, a signal is 167 Hz wide and 2.52 s long, and the T/R
//! period is 3.75 s.
//!
//! ```
//! let p = ft2::pack(&mut ft::Packer::new(), "CQ K1ABC FN42").unwrap();
//! let audio = ft2::wave(&ft2::tones(&p.bits), 1500.0, 48000);
//! assert_eq!(audio.len(), 105 * 1152);
//! ```
//!
//! From Decodium 1.0.1053 (Modulator/FtxMessageEncoder.cpp: encodeFt2; FtxWaveformGenerator.cpp: generateFt2Wave, 288
//! samples per symbol at 12 kHz; DecodiumBridgeStartTx.cpp: the signal 0.3 s into its period), by IU8LMC, 9H1SR and
//! its contributors, on the work of Joe Taylor, K1JT, Steven Franke, K9AN, and the WSJT-X developers, under the GNU
//! GPL v3; and so is this. Checked against that program's own encoder, message by message and sample by sample
//! (tests/reference.rs).

pub use ft::{FT4_SYMBOLS as SYMBOLS, ft4_tones as tones};

/// Samples per symbol at 12 kHz (0.024 s symbols).
pub const NSPS: usize = ft::FT4_NSPS / 2;
/// Tone spacing, Hz (12000/288: 4 tones span 166.7 Hz).
pub const TONE_SPACING: f32 = 12000.0 / NSPS as f32;
/// The transmission, s (103 symbols and the two ramp symbols).
pub const DURATION: f32 = 2.52;
/// The T/R period, s.
pub const PERIOD: f32 = 3.75;
/// Where the signal starts in its period, s.
pub const START: f32 = 0.3;

/// A message packed as FT4's is, with two things as Decodium has them: a CQ from a compound or special call carries
/// zeros where a directed message has the other station's 12-bit hash (nobody reads it), and telemetry is shown
/// without its leading zeros. Spaces before, after and doubled don't count.
pub fn pack(packer: &mut ft::Packer, text: &str) -> Result<ft::Packed, ft::PackError> {
    let mut p = packer.pack_ft4(&text.split_whitespace().collect::<Vec<_>>().join(" "))?;
    if p.i3 == 4 && p.bits[73] == 1 {
        p.bits[..12].fill(0);
    }
    if (p.i3, p.n3) == (0, 5) {
        let t = p.sent.trim_start_matches('0');
        p.sent = if t.is_empty() { "0".into() } else { t.into() };
    }
    Ok(p)
}

/// Samples per symbol at a sample rate (288 at 12 kHz, 1152 at 48 kHz); None unless whole (the rate a multiple of
/// 250 Hz).
pub fn samples_per_symbol(sample_rate: u32) -> Option<usize> {
    (sample_rate > 0 && sample_rate.is_multiple_of(250)).then_some((sample_rate / 250 * 6) as usize)
}

/// The transmission of `tones` at `f0_hz` (the lowest tone): GFSK (BT 1) of peak 1, with a raised-cosine ramp symbol
/// at either end. The phase is kept in double precision, as Decodium keeps it.
///
/// Panics unless the sample rate gives a whole number of samples per symbol ([`samples_per_symbol`]).
pub fn wave(tones: &[u8; SYMBOLS], f0_hz: f32, sample_rate: u32) -> Vec<f32> {
    use std::f64::consts::{PI, TAU};
    let n = samples_per_symbol(sample_rate).expect("FT2 needs whole samples per symbol");
    // Each tone's frequency, spread over its symbol and the ones beside it.
    let mut step = vec![TAU * f0_hz as f64 / sample_rate as f64; (SYMBOLS + 2) * n];
    for (i, k) in (0..3 * n).map(|i| (i, ((i + 1) as f64 - 1.5 * n as f64) / n as f64)) {
        let p = TAU / n as f64 * ft::gfsk_pulse(ft::FT4_BT, k as f32) as f64;
        for (j, &t) in tones.iter().enumerate() {
            step[j * n + i] += p * t as f64;
        }
    }
    let mut phase = 0f64;
    let mut w: Vec<f32> = step
        .iter()
        .map(|d| {
            let v = phase.sin() as f32;
            phase = (phase + d) % TAU;
            v
        })
        .collect();
    let end = w.len() - n;
    for i in 0..n {
        let up = 0.5 - 0.5 * (PI * i as f64 / n as f64).cos();
        w[i] = (w[i] as f64 * up) as f32;
        w[end + i] = (w[end + i] as f64 * (1.0 - up)) as f32;
    }
    w
}
